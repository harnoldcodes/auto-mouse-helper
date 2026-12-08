//! A session event tap: sees keys, clicks and pointer motion before apps do, and can
//! swallow them. Needs Accessibility.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;

use crate::callback::{assert_main_thread, guarded};
use crate::cf::{
    kCFRunLoopCommonModes, CFMachPortCreateRunLoopSource, CFMachPortInvalidate, CFMachPortRef, CFRelease,
    CFRunLoopAddSource, CFRunLoopGetMain, CFRunLoopRemoveSource, CFRunLoopSourceRef,
};
use crate::cg::{
    CGEventGetFlags, CGEventGetIntegerValueField, CGEventGetLocation, CGEventRef, CGEventSetIntegerValueField,
    POSTED_MARK,
};
use crate::log::log;

const SESSION_TAP: u32 = 1; // kCGSessionEventTap
const HEAD_INSERT: u32 = 0; // kCGHeadInsertEventTap
const OPTION_DEFAULT: u32 = 0; // kCGEventTapOptionDefault (active: may change or drop events)

const LEFT_MOUSE_DOWN: u32 = 1;
const LEFT_MOUSE_UP: u32 = 2;
const RIGHT_MOUSE_DOWN: u32 = 3;
const RIGHT_MOUSE_UP: u32 = 4;
const MOUSE_MOVED: u32 = 5;
const LEFT_MOUSE_DRAGGED: u32 = 6;
const RIGHT_MOUSE_DRAGGED: u32 = 7;
const KEY_DOWN: u32 = 10;
const KEY_UP: u32 = 11;
const OTHER_MOUSE_DOWN: u32 = 25;
const OTHER_MOUSE_UP: u32 = 26;
const OTHER_MOUSE_DRAGGED: u32 = 27;
const SCROLL_WHEEL: u32 = 22;
const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

const FIELD_MOUSE_BUTTON_NUMBER: u32 = 3; // kCGMouseEventButtonNumber
const FIELD_KEYBOARD_AUTOREPEAT: u32 = 8; // kCGKeyboardEventAutorepeat
const FIELD_KEYBOARD_KEYCODE: u32 = 9; // kCGKeyboardEventKeycode
/// Undocumented: the I/O Registry ID of the HID event service that sent the event (0 for one
/// an app posted). Long relied on by mouse utilities to tell devices apart.
const FIELD_SENDER_ID: u32 = 87;
const FIELD_SOURCE_USER_DATA: u32 = 42; // kCGEventSourceUserData
const FIELD_SCROLL_DELTA_Y: u32 = 11; // kCGScrollWheelEventDeltaAxis1 (lines)
const FIELD_SCROLL_FIXED_DELTA_Y: u32 = 93; // kCGScrollWheelEventFixedPtDeltaAxis1
const FIELD_SCROLL_POINT_DELTA_Y: u32 = 96; // kCGScrollWheelEventPointDeltaAxis1

const EVENT_TYPES: [u32; 13] = [
    KEY_DOWN,
    KEY_UP,
    MOUSE_MOVED,
    LEFT_MOUSE_DRAGGED,
    RIGHT_MOUSE_DRAGGED,
    OTHER_MOUSE_DRAGGED,
    LEFT_MOUSE_DOWN,
    LEFT_MOUSE_UP,
    RIGHT_MOUSE_DOWN,
    RIGHT_MOUSE_UP,
    OTHER_MOUSE_DOWN,
    OTHER_MOUSE_UP,
    SCROLL_WHEEL,
];

type TapCallback = extern "C" fn(proxy: *mut c_void, kind: u32, event: CGEventRef, info: *mut c_void) -> CGEventRef;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: TapCallback,
        info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventSetType(event: CGEventRef, kind: u32);
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapKind {
    /// A key went down (or repeated, while held).
    KeyDown {
        /// The virtual key code (kVK_*).
        code: u16,
        /// A repeat while the key is held, not a fresh press.
        autorepeat: bool,
    },
    /// A key came up.
    KeyUp {
        /// The virtual key code (kVK_*).
        code: u16,
        /// The event's autorepeat flag, as for [`TapKind::KeyDown`].
        autorepeat: bool,
    },
    /// Left button pressed.
    LeftMouseDown,
    /// Left button released.
    LeftMouseUp,
    /// Right button pressed.
    RightMouseDown,
    /// Right button released.
    RightMouseUp,
    /// Another button pressed (middle, back, forward, ...).
    OtherMouseDown {
        /// The mouse button number (2 = middle, 3 = back, 4 = forward, ...): the HID Button
        /// page usage minus one.
        button: u32,
    },
    /// Another button released.
    OtherMouseUp {
        /// As for [`TapKind::OtherMouseDown`].
        button: u32,
    },
    /// The pointer moved with another button held.
    OtherMouseDragged {
        /// As for [`TapKind::OtherMouseDown`].
        button: u32,
    },
    /// The pointer moved with no button held.
    MouseMoved,
    /// The pointer moved with the left button held.
    LeftMouseDragged,
    /// The pointer moved with the right button held.
    RightMouseDragged,
    /// A scroll: a wheel turned, a trackpad swiped, or an app posted one.
    ScrollWheel {
        /// Which way the device turned, before natural scrolling reverses it: Some(true) for a
        /// wheel rolled up (away from you), Some(false) for down, None when it didn't move up
        /// or down (sideways only).
        up: Option<bool>,
    },
}

/// One event the tap saw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapEvent {
    /// What happened.
    pub kind: TapKind,
    /// The pointer position the event carries (global coordinates, top-left origin).
    pub location: (f64, f64),
    /// Which device sent it: the I/O Registry ID of its HID event service, 0 for an event an
    /// app posted. [`crate::hid::sender_ids`] says which device that is.
    pub sender: u64,
    /// The modifier keys held, as CGEventFlags (see the cg::FLAG_* bits).
    pub flags: u64,
}

impl TapEvent {
    /// Pointer motion (moved or dragged with any button).
    pub fn is_motion(&self) -> bool {
        matches!(
            self.kind,
            TapKind::MouseMoved
                | TapKind::LeftMouseDragged
                | TapKind::RightMouseDragged
                | TapKind::OtherMouseDragged { .. }
        )
    }
}

/// What to do with an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapAction {
    /// Let it through unchanged.
    Pass,
    /// Drop it: no app sees it.
    Swallow,
    /// A mouse button's press, release or drag: make it the same event for another button
    /// (a mouse button number, as in [`TapKind::OtherMouseDown`]: 0 left, 1 right, 2 middle,
    /// 3 back, 4 forward). Changed in place, so it goes on to apps without coming back
    /// through this tap. Other events pass unchanged.
    Remap {
        /// The button the event is for now.
        button: u32,
    },
}

/// CGEventRef's type, for its Objective-C encoding.
#[repr(C)]
struct OpaqueCGEvent {
    _private: [u8; 0],
}

// SAFETY: CGEventRef is a pointer to the struct __CGEvent, as AppKit's method types say.
unsafe impl objc2::encode::RefEncode for OpaqueCGEvent {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__CGEvent", &[]));
}

/// Whether macOS reversed a scroll event from the way the device turned (natural
/// scrolling), as AppKit's NSEvent.isDirectionInvertedFromDevice says.
fn direction_inverted(event: CGEventRef) -> bool {
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    autoreleasepool(|_| {
        // SAFETY: event is a valid scroll event; eventWithCGEvent: copies what it needs and
        // returns an autoreleased NSEvent (or nil), retained here.
        let ns: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSEvent), eventWithCGEvent: event as *mut OpaqueCGEvent] };
        // SAFETY: ns is an NSEvent of type scroll wheel, for which the property is defined.
        ns.is_some_and(|ns| unsafe { msg_send![&*ns, isDirectionInvertedFromDevice] })
    })
}

/// The event type for `button` in the same phase (press, release, drag) as `kind`.
fn remapped_type(kind: u32, button: u32) -> Option<u32> {
    let phase = match kind {
        LEFT_MOUSE_DOWN | RIGHT_MOUSE_DOWN | OTHER_MOUSE_DOWN => [LEFT_MOUSE_DOWN, RIGHT_MOUSE_DOWN, OTHER_MOUSE_DOWN],
        LEFT_MOUSE_UP | RIGHT_MOUSE_UP | OTHER_MOUSE_UP => [LEFT_MOUSE_UP, RIGHT_MOUSE_UP, OTHER_MOUSE_UP],
        LEFT_MOUSE_DRAGGED | RIGHT_MOUSE_DRAGGED | OTHER_MOUSE_DRAGGED => {
            [LEFT_MOUSE_DRAGGED, RIGHT_MOUSE_DRAGGED, OTHER_MOUSE_DRAGGED]
        }
        _ => return None,
    };
    Some(phase[(button as usize).min(2)])
}

struct Inner {
    port: Cell<CFMachPortRef>,
    source: Cell<CFRunLoopSourceRef>,
    handler: RefCell<Box<dyn FnMut(TapEvent) -> TapAction>>,
}

/// A running session event tap. Dropping it removes the tap.
pub struct EventTap {
    inner: Box<Inner>,
}

impl EventTap {
    /// Creates the tap (session, inserted at the head, active) for keys, clicks and pointer
    /// motion, on the main run loop in its common modes. `handler` runs on the main thread
    /// for each event and says whether to let it through. When macOS turns the tap off
    /// (the handler was too slow, or secure input), it is turned back on and logged; the
    /// handler doesn't see that.
    ///
    /// Returns None when macOS refuses: Accessibility not granted, or granted after this
    /// process started. Call on the main thread.
    pub fn start(handler: Box<dyn FnMut(TapEvent) -> TapAction>) -> Option<EventTap> {
        assert_main_thread("EventTap");
        let inner = Box::new(Inner {
            port: Cell::new(ptr::null_mut()),
            source: Cell::new(ptr::null_mut()),
            handler: RefCell::new(handler),
        });
        let mask = EVENT_TYPES.iter().fold(0u64, |m, t| m | (1u64 << t));
        // SAFETY: the callback matches CGEventTapCallBack; info is the boxed Inner, which
        // lives as long as the tap (Drop invalidates the tap before freeing it).
        let port = unsafe {
            CGEventTapCreate(
                SESSION_TAP,
                HEAD_INSERT,
                OPTION_DEFAULT,
                mask,
                callback,
                &*inner as *const Inner as *mut _,
            )
        };
        if port.is_null() {
            log("event tap: can't create it (Accessibility?)");
            return None;
        }
        inner.port.set(port);
        // SAFETY: port is a valid mach port; the source (+1) is added to the main run loop.
        unsafe {
            let source = CFMachPortCreateRunLoopSource(ptr::null(), port, 0);
            inner.source.set(source);
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
            CGEventTapEnable(port, true);
        }
        log("event tap: running");
        Some(EventTap { inner })
    }
}

impl Drop for EventTap {
    fn drop(&mut self) {
        let port = self.inner.port.get();
        let source = self.inner.source.get();
        // SAFETY: port and source were created in start() and are owned here; the tap is
        // turned off and invalidated before Inner is freed.
        unsafe {
            CGEventTapEnable(port, false);
            if !source.is_null() {
                CFRunLoopRemoveSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
                CFRelease(source as *const c_void);
            }
            CFMachPortInvalidate(port);
            CFRelease(port as *const c_void);
        }
    }
}

extern "C" fn callback(_proxy: *mut c_void, kind: u32, event: CGEventRef, info: *mut c_void) -> CGEventRef {
    guarded("event tap", event, || {
        // SAFETY: info is the Inner registered in start(), alive while the tap exists.
        let Some(inner) = (unsafe { (info as *const Inner).as_ref() }) else {
            return event;
        };
        if kind == DISABLED_BY_TIMEOUT || kind == DISABLED_BY_USER_INPUT {
            log(&format!("event tap: disabled by macOS ({kind}); re-enabling"));
            let port = inner.port.get();
            if !port.is_null() {
                // SAFETY: port is the live tap.
                unsafe { CGEventTapEnable(port, true) };
            }
            return event;
        }
        if event.is_null() {
            return event;
        }
        // SAFETY: event is the valid event being delivered.
        let field = |f| unsafe { CGEventGetIntegerValueField(event, f) };
        if field(FIELD_SOURCE_USER_DATA) == POSTED_MARK {
            return event; // a click this app posted (cg::post_click)
        }
        let key = || {
            (
                field(FIELD_KEYBOARD_KEYCODE) as u16,
                field(FIELD_KEYBOARD_AUTOREPEAT) != 0,
            )
        };
        let button = || field(FIELD_MOUSE_BUTTON_NUMBER) as u32;
        let tap_kind = match kind {
            KEY_DOWN => {
                let (code, autorepeat) = key();
                TapKind::KeyDown { code, autorepeat }
            }
            KEY_UP => {
                let (code, autorepeat) = key();
                TapKind::KeyUp { code, autorepeat }
            }
            LEFT_MOUSE_DOWN => TapKind::LeftMouseDown,
            LEFT_MOUSE_UP => TapKind::LeftMouseUp,
            RIGHT_MOUSE_DOWN => TapKind::RightMouseDown,
            RIGHT_MOUSE_UP => TapKind::RightMouseUp,
            OTHER_MOUSE_DOWN => TapKind::OtherMouseDown { button: button() },
            OTHER_MOUSE_UP => TapKind::OtherMouseUp { button: button() },
            OTHER_MOUSE_DRAGGED => TapKind::OtherMouseDragged { button: button() },
            MOUSE_MOVED => TapKind::MouseMoved,
            LEFT_MOUSE_DRAGGED => TapKind::LeftMouseDragged,
            RIGHT_MOUSE_DRAGGED => TapKind::RightMouseDragged,
            SCROLL_WHEEL => {
                let dy = [
                    FIELD_SCROLL_DELTA_Y,
                    FIELD_SCROLL_FIXED_DELTA_Y,
                    FIELD_SCROLL_POINT_DELTA_Y,
                ]
                .into_iter()
                .map(field)
                .find(|&d| d != 0)
                .unwrap_or(0);
                let up = (dy != 0).then(|| (dy > 0) != direction_inverted(event));
                TapKind::ScrollWheel { up }
            }
            _ => return event,
        };
        // SAFETY: event is the valid event being delivered.
        let p = unsafe { CGEventGetLocation(event) };
        let ev = TapEvent {
            kind: tap_kind,
            location: (p.x, p.y),
            sender: field(FIELD_SENDER_ID) as u64,
            // SAFETY: event is the valid event being delivered.
            flags: unsafe { CGEventGetFlags(event) },
        };
        // Busy (the handler caused an event that came straight back): let it through.
        let Ok(mut handler) = inner.handler.try_borrow_mut() else {
            return event;
        };
        match handler(ev) {
            TapAction::Pass => event,
            TapAction::Swallow => ptr::null_mut(),
            TapAction::Remap { button } => {
                if let Some(t) = remapped_type(kind, button) {
                    // SAFETY: event is the valid event being delivered; a tap may change it.
                    unsafe {
                        CGEventSetType(event, t);
                        CGEventSetIntegerValueField(event, FIELD_MOUSE_BUTTON_NUMBER, button as i64);
                    }
                }
                event
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remapped_click_keeps_its_phase() {
        assert_eq!(
            remapped_type(LEFT_MOUSE_DOWN, 3),
            Some(OTHER_MOUSE_DOWN),
            "left press to back"
        );
        assert_eq!(
            remapped_type(RIGHT_MOUSE_UP, 4),
            Some(OTHER_MOUSE_UP),
            "right release to forward"
        );
        assert_eq!(remapped_type(LEFT_MOUSE_DRAGGED, 2), Some(OTHER_MOUSE_DRAGGED));
        assert_eq!(
            remapped_type(LEFT_MOUSE_DOWN, 1),
            Some(RIGHT_MOUSE_DOWN),
            "left to right"
        );
        assert_eq!(remapped_type(RIGHT_MOUSE_DRAGGED, 0), Some(LEFT_MOUSE_DRAGGED));
        assert_eq!(remapped_type(OTHER_MOUSE_UP, 0), Some(LEFT_MOUSE_UP));
        assert_eq!(remapped_type(KEY_DOWN, 3), None, "only mouse buttons");
        assert_eq!(remapped_type(MOUSE_MOVED, 3), None, "moving with no button held");
    }
}
