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
use crate::cg::{CGEventGetIntegerValueField, CGEventGetLocation, CGEventRef};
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
const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

const FIELD_MOUSE_BUTTON_NUMBER: u32 = 3; // kCGMouseEventButtonNumber
const FIELD_KEYBOARD_AUTOREPEAT: u32 = 8; // kCGKeyboardEventAutorepeat
const FIELD_KEYBOARD_KEYCODE: u32 = 9; // kCGKeyboardEventKeycode

const EVENT_TYPES: [u32; 12] = [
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
}

/// One event the tap saw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapEvent {
    /// What happened.
    pub kind: TapKind,
    /// The pointer position the event carries (global coordinates, top-left origin).
    pub location: (f64, f64),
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
            _ => return event,
        };
        // SAFETY: event is the valid event being delivered.
        let p = unsafe { CGEventGetLocation(event) };
        let ev = TapEvent {
            kind: tap_kind,
            location: (p.x, p.y),
        };
        // Busy (the handler caused an event that came straight back): let it through.
        let Ok(mut handler) = inner.handler.try_borrow_mut() else {
            return event;
        };
        match handler(ev) {
            TapAction::Pass => event,
            TapAction::Swallow => ptr::null_mut(),
        }
    })
}
