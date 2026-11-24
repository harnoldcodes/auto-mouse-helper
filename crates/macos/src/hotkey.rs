//! A global keyboard shortcut, registered as a Carbon hot key. macOS matches hot keys after
//! every event tap, so modifiers that a tap adds (home-row mods from TapLayer or kanata)
//! count, and it needs no permission.

use std::cell::{Cell, RefCell};
use std::ffi::{c_ulong, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::callback::{assert_main_thread, guarded};

/// RegisterEventHotKey's error when another app (or this one) already has the shortcut.
pub const EVENT_HOT_KEY_EXISTS_ERR: i32 = -9878;

const NO_ERR: i32 = 0;
const EVENT_NOT_HANDLED_ERR: i32 = -9874;
const SIGNATURE: u32 = 0x4e56_4248; // 'NVBH'
const EVENT_CLASS_KEYBOARD: u32 = 0x6b65_7962; // 'keyb'
const EVENT_HOT_KEY_PRESSED: u32 = 5; // kEventHotKeyPressed
const PARAM_DIRECT_OBJECT: u32 = 0x2d2d_2d2d; // '----'
const TYPE_EVENT_HOT_KEY_ID: u32 = 0x686b_6964; // 'hkid'
const CMD_KEY: u32 = 1 << 8;
const SHIFT_KEY: u32 = 1 << 9;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;

type EventTargetRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventRef = *mut c_void;
type EventHandlerCallRef = *mut c_void;
type EventHandlerProc = extern "C" fn(call: EventHandlerCallRef, event: EventRef, user_data: *mut c_void) -> i32;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerProc,
        num_types: c_ulong,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> i32;
    fn RemoveEventHandler(handler: EventHandlerRef) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key: EventHotKeyRef) -> i32;
    fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: c_ulong,
        actual_size: *mut c_ulong,
        data: *mut c_void,
    ) -> i32;
}

/// Each HotKey gets its own ID, so its handler only answers its own presses. The first is 1.
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

struct Inner {
    id: EventHotKeyID,
    on_press: RefCell<Box<dyn FnMut()>>,
    hot_key: Cell<EventHotKeyRef>,
    handler: Cell<EventHandlerRef>,
}

/// One global shortcut (none until [`HotKey::set`]). Main thread only. Dropping it
/// unregisters the shortcut.
pub struct HotKey {
    inner: Box<Inner>,
}

impl HotKey {
    /// A hot key that calls `on_press` (on the main thread, from the Carbon event handler)
    /// each time its shortcut is pressed.
    pub fn new(on_press: Box<dyn FnMut()>) -> HotKey {
        assert_main_thread("HotKey");
        let id = EventHotKeyID {
            signature: SIGNATURE,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        };
        HotKey {
            inner: Box::new(Inner {
                id,
                on_press: RefCell::new(on_press),
                hot_key: Cell::new(ptr::null_mut()),
                handler: Cell::new(ptr::null_mut()),
            }),
        }
    }

    /// Registers `key_code` (a virtual key code, kVK_*) with these modifiers in place of the
    /// previous shortcut. Err is the OSStatus when macOS refuses it
    /// ([`EVENT_HOT_KEY_EXISTS_ERR`]: something else already uses it); there is no shortcut
    /// then.
    pub fn set(&mut self, key_code: u16, control: bool, option: bool, shift: bool, command: bool) -> Result<(), i32> {
        self.clear();
        self.install_handler();
        let mut mods = 0;
        if control {
            mods |= CONTROL_KEY;
        }
        if option {
            mods |= OPTION_KEY;
        }
        if shift {
            mods |= SHIFT_KEY;
        }
        if command {
            mods |= CMD_KEY;
        }
        let mut r: EventHotKeyRef = ptr::null_mut();
        // SAFETY: valid target and out pointer; the ID is plain data.
        let err = unsafe {
            RegisterEventHotKey(
                key_code as u32,
                mods,
                self.inner.id,
                GetApplicationEventTarget(),
                0,
                &mut r,
            )
        };
        if err != NO_ERR {
            return Err(err);
        }
        self.inner.hot_key.set(r);
        Ok(())
    }

    /// Unregisters the shortcut, if there is one.
    pub fn clear(&mut self) {
        let r = self.inner.hot_key.replace(ptr::null_mut());
        if !r.is_null() {
            // SAFETY: r came from RegisterEventHotKey and hasn't been unregistered.
            unsafe { UnregisterEventHotKey(r) };
        }
    }

    fn install_handler(&self) {
        if !self.inner.handler.get().is_null() {
            return;
        }
        let spec = EventTypeSpec {
            event_class: EVENT_CLASS_KEYBOARD,
            event_kind: EVENT_HOT_KEY_PRESSED,
        };
        let mut h: EventHandlerRef = ptr::null_mut();
        // SAFETY: one valid spec; user data is the boxed Inner, which outlives the handler
        // (Drop removes it first).
        let err = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                pressed,
                1,
                &spec,
                &*self.inner as *const Inner as *mut c_void,
                &mut h,
            )
        };
        if err == NO_ERR {
            self.inner.handler.set(h);
        }
    }
}

impl Drop for HotKey {
    fn drop(&mut self) {
        self.clear();
        let h = self.inner.handler.replace(ptr::null_mut());
        if !h.is_null() {
            // SAFETY: h came from InstallEventHandler and hasn't been removed.
            unsafe { RemoveEventHandler(h) };
        }
    }
}

extern "C" fn pressed(_call: EventHandlerCallRef, event: EventRef, user_data: *mut c_void) -> i32 {
    guarded("hot key", EVENT_NOT_HANDLED_ERR, || {
        // SAFETY: user_data is the Inner installed with the handler, alive until it's removed.
        let Some(inner) = (unsafe { (user_data as *const Inner).as_ref() }) else {
            return EVENT_NOT_HANDLED_ERR;
        };
        let mut id = EventHotKeyID::default();
        // SAFETY: reads the hot key ID into a buffer of exactly its size.
        let err = unsafe {
            GetEventParameter(
                event,
                PARAM_DIRECT_OBJECT,
                TYPE_EVENT_HOT_KEY_ID,
                ptr::null_mut(),
                std::mem::size_of::<EventHotKeyID>() as c_ulong,
                ptr::null_mut(),
                &mut id as *mut EventHotKeyID as *mut c_void,
            )
        };
        // Someone else's hot key: let their handler have it.
        if err != NO_ERR || id != inner.id {
            return EVENT_NOT_HANDLED_ERR;
        }
        if let Ok(mut f) = inner.on_press.try_borrow_mut() {
            f();
        }
        NO_ERR
    })
}
