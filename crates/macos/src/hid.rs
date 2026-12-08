//! Mice and trackballs through IOKit HID, which sees raw movement and buttons macOS ignores.
//!
//! [`HidManager`] matches every mouse and pointer, delivers their input values, and tells
//! when they come and go. [`HidManager::watch`] also subscribes to a device's I/O Kit
//! messages, which say when another app takes the device over or lets go of it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::callback::{assert_main_thread, guarded};
use crate::cf::{self, kCFRunLoopDefaultMode, CFRunLoopAddSource, CFRunLoopGetMain, CFRunLoopRemoveSource};
use crate::iokit::*;

/// kIOReturnSuccess.
pub const SUCCESS: i32 = 0;
/// kIOReturnExclusiveAccess: another app has the device to itself.
pub const EXCLUSIVE_ACCESS: i32 = 0xe00002c5u32 as i32;
/// kIOReturnNotPermitted: usually Input Monitoring isn't granted.
pub const NOT_PERMITTED: i32 = 0xe00002e2u32 as i32;

/// kIOMessageServiceIsRequestingClose: another app is taking the device over.
pub const MSG_REQUESTING_CLOSE: u32 = 0xe0000100;
/// kIOMessageServiceWasClosed: someone closed the device.
pub const MSG_WAS_CLOSED: u32 = 0xe0000110;
/// kIOMessageServiceIsAttemptingOpen: someone is opening the device. Every open sends it,
/// [`HidDevice::open`] from this process included, so don't answer it by opening.
pub const MSG_IS_ATTEMPTING_OPEN: u32 = 0xe0000101;

/// kHIDPage_GenericDesktop.
pub const PAGE_GENERIC_DESKTOP: u32 = 0x01;
/// kHIDPage_Button.
pub const PAGE_BUTTON: u32 = 0x09;
/// The first vendor-defined usage page (kHIDPage_VendorDefinedStart); they run to 0xffff.
pub const PAGE_VENDOR_DEFINED_START: u32 = 0xff00;
/// kHIDUsage_GD_Pointer.
pub const USAGE_POINTER: u32 = 0x01;
/// kHIDUsage_GD_Mouse.
pub const USAGE_MOUSE: u32 = 0x02;
/// kHIDUsage_GD_X.
pub const USAGE_X: u32 = 0x30;
/// kHIDUsage_GD_Y.
pub const USAGE_Y: u32 = 0x31;
/// kHIDUsage_GD_Wheel.
pub const USAGE_WHEEL: u32 = 0x38;

const ELEMENT_TYPE_INPUT_MISC: u32 = 1; // kIOHIDElementTypeInput_Misc
const ELEMENT_TYPE_INPUT_BUTTON: u32 = 2; // kIOHIDElementTypeInput_Button
const REQUEST_LISTEN_EVENT: u32 = 1; // kIOHIDRequestTypeListenEvent
const ACCESS_GRANTED: u32 = 0; // kIOHIDAccessTypeGranted

/// Whether this process may read input devices (Input Monitoring). macOS decides this once
/// per process: a grant made while running is only seen by a new process.
pub fn input_monitoring_granted() -> bool {
    // SAFETY: plain IOKit call with a valid request type.
    unsafe { IOHIDCheckAccess(REQUEST_LISTEN_EVENT) == ACCESS_GRANTED }
}

/// Asks macOS to list the app under Input Monitoring (and show its prompt the first time).
/// Returns whether access is granted.
pub fn request_input_monitoring() -> bool {
    // SAFETY: plain IOKit call with a valid request type.
    unsafe { IOHIDRequestAccess(REQUEST_LISTEN_EVENT) }
}

/// The USB (or Bluetooth) vendor and product IDs of the device that sent an event, from its
/// sender ([`crate::TapEvent::sender`]): the I/O Registry entry with that ID (the device's HID
/// event service) and the first VendorID and ProductID found on it or above it. None for 0
/// (an event an app posted) or when the entry is gone or says nothing.
pub fn sender_ids(sender: u64) -> Option<(u32, u32)> {
    if sender == 0 {
        return None;
    }
    // SAFETY: returns a +1 matching dictionary or null.
    let matching = unsafe { IORegistryEntryIDMatching(sender) };
    if matching.is_null() {
        return None;
    }
    // SAFETY: consumes the dictionary reference; the result is a +1 service or 0.
    let service = Object(unsafe { IOServiceGetMatchingService(MAIN_PORT_DEFAULT, matching) });
    if service.0 == 0 {
        return None;
    }
    let search = |key: &str| {
        let k = cf::string(key);
        // SAFETY: valid entry, plane and key; the result is a +1 reference or null.
        let r = unsafe {
            IORegistryEntrySearchCFProperty(
                service.0,
                SERVICE_PLANE.as_ptr() as *const c_char,
                k.get(),
                ptr::null(),
                ITERATE_PARENTS_RECURSIVELY,
            )
        };
        // SAFETY: Create rule; the owned value is a valid CF object.
        unsafe { cf::Owned::from_create(r) }.and_then(|o| unsafe { cf::to_i64(o.get()) })
    };
    Some((search("VendorID")? as u32, search("ProductID")? as u32))
}

/// A HID device (one interface of a mouse or trackball). Cloning retains it. Two values are
/// equal when they are the same device object; [`HidDevice::id`] is that identity as a
/// number, for maps.
pub struct HidDevice(IOHIDDeviceRef);

impl HidDevice {
    /// Retains `r`.
    ///
    /// # Safety
    /// `r` must be a valid, non-null IOHIDDeviceRef.
    unsafe fn retain(r: IOHIDDeviceRef) -> HidDevice {
        cf::CFRetain(r as cf::CFTypeRef);
        HidDevice(r)
    }

    /// The device object's identity (its address), stable while the device is connected.
    pub fn id(&self) -> usize {
        self.0 as usize
    }

    /// A property (not retained: it lives as long as the device). Null when missing.
    fn property(&self, key: &str) -> cf::CFTypeRef {
        let k = cf::string(key);
        // SAFETY: self.0 is a valid device and k a valid CFString; Get rule (no ownership).
        unsafe { IOHIDDeviceGetProperty(self.0, k.get()) }
    }

    fn int_property(&self, key: &str) -> Option<i64> {
        // SAFETY: the property is null or a valid CF object owned by the device.
        unsafe { cf::to_i64(self.property(key)) }
    }

    fn string_property(&self, key: &str) -> String {
        // SAFETY: the property is null or a valid CF object owned by the device.
        unsafe { cf::to_string(self.property(key)) }.unwrap_or_default()
    }

    /// The USB or Bluetooth vendor ID (kIOHIDVendorIDKey); 0 when the device doesn't say.
    pub fn vendor_id(&self) -> u32 {
        self.int_property("VendorID").unwrap_or(0) as u32
    }

    /// The product ID (kIOHIDProductIDKey); 0 when the device doesn't say.
    pub fn product_id(&self) -> u32 {
        self.int_property("ProductID").unwrap_or(0) as u32
    }

    /// The product name (kIOHIDProductKey); empty when the device has none.
    pub fn product(&self) -> String {
        self.string_property("Product")
    }

    /// The manufacturer (kIOHIDManufacturerKey); empty when the device has none.
    pub fn manufacturer(&self) -> String {
        self.string_property("Manufacturer")
    }

    /// How it's connected (kIOHIDTransportKey: "USB", "Bluetooth", "SPI", ...); may be empty.
    pub fn transport(&self) -> String {
        self.string_property("Transport")
    }

    /// Its buttons, as HID usage page and usage pairs in the order the device lists them
    /// (mouse buttons are page 9; some devices add vendor pages, 0xff00 and up, or media keys).
    pub fn buttons(&self) -> Vec<(u32, u32)> {
        self.inputs(|kind| kind == ELEMENT_TYPE_INPUT_BUTTON)
    }

    /// Whether it has a scroll wheel (Generic Desktop Wheel), or a ball that twists to scroll
    /// like the Slimblade's.
    pub fn has_wheel(&self) -> bool {
        self.inputs(|kind| kind == ELEMENT_TYPE_INPUT_MISC || kind == ELEMENT_TYPE_INPUT_BUTTON)
            .contains(&(0x01, 0x38))
    }

    /// Its input elements of the types `kind` accepts, as (usage page, usage), once each.
    fn inputs(&self, kind: impl Fn(u32) -> bool) -> Vec<(u32, u32)> {
        // SAFETY: self.0 is a valid device; null matching asks for every element (+1 array).
        let r = unsafe { IOHIDDeviceCopyMatchingElements(self.0, ptr::null(), HID_OPTIONS_NONE) };
        // SAFETY: Create rule.
        let Some(array) = (unsafe { cf::Owned::from_create(r) }) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // SAFETY: array is a valid CFArray of IOHIDElementRef, alive while this runs.
        unsafe {
            for i in 0..cf::CFArrayGetCount(array.get()) {
                let e = cf::CFArrayGetValueAtIndex(array.get(), i) as IOHIDElementRef;
                if !e.is_null() && kind(IOHIDElementGetType(e)) {
                    let b = (IOHIDElementGetUsagePage(e), IOHIDElementGetUsage(e));
                    if !out.contains(&b) {
                        out.push(b);
                    }
                }
            }
        }
        out
    }

    /// Built into the Mac (kIOHIDBuiltInKey): the internal keyboard and trackpad.
    pub fn built_in(&self) -> bool {
        // SAFETY: the property is null or a valid CF object owned by the device.
        unsafe { cf::to_bool(self.property("Built-In")) }.unwrap_or(false)
    }

    /// Opens the device for this process, shared (IOHIDDeviceOpen, no options), and returns
    /// the IOReturn: [`SUCCESS`], [`EXCLUSIVE_ACCESS`] when another app has it to itself, or
    /// another error. Opening an open device again is harmless, which makes this the way to
    /// ask whether it's held. Each call sends watchers (this process too)
    /// [`MSG_IS_ATTEMPTING_OPEN`].
    pub fn open(&self) -> i32 {
        // SAFETY: self.0 is a valid device.
        unsafe { IOHIDDeviceOpen(self.0, HID_OPTIONS_NONE) }
    }

    /// The `IOUserClientCreator` strings of the device's clients in the I/O Registry, one per
    /// app that has it open ("pid 1304, kanata_macos_arm"). The registry doesn't mark which of
    /// them has the device to itself.
    pub fn holder_creators(&self) -> Vec<String> {
        let mut creators = Vec::new();
        // SAFETY: self.0 is a valid device; Get rule, so the service isn't released here.
        let service = unsafe { IOHIDDeviceGetService(self.0) };
        let mut it: IoObject = 0;
        // SAFETY: valid service and plane name; `it` receives a +1 iterator on success.
        if unsafe { IORegistryEntryGetChildIterator(service, SERVICE_PLANE.as_ptr() as *const c_char, &mut it) }
            != KERN_SUCCESS
        {
            return creators;
        }
        let it = Object(it);
        let key = cf::string("IOUserClientCreator");
        while let Some(client) = next(&it) {
            // SAFETY: valid registry entry and key; Create rule, so the result is owned.
            let value = unsafe { IORegistryEntryCreateCFProperty(client.0, key.get(), ptr::null(), 0) };
            // SAFETY: Create rule (a +1 reference or null).
            if let Some(v) = unsafe { cf::Owned::from_create(value) } {
                // SAFETY: v is a valid CF object.
                if let Some(s) = unsafe { cf::to_string(v.get()) } {
                    creators.push(s);
                }
            }
        }
        creators
    }
}

impl Clone for HidDevice {
    fn clone(&self) -> HidDevice {
        // SAFETY: self.0 is a valid device this value holds a reference to.
        unsafe { HidDevice::retain(self.0) }
    }
}

impl Drop for HidDevice {
    fn drop(&mut self) {
        // SAFETY: balances the retain in HidDevice::retain.
        unsafe { cf::CFRelease(self.0 as cf::CFTypeRef) }
    }
}

impl PartialEq for HidDevice {
    fn eq(&self, other: &HidDevice) -> bool {
        self.0 == other.0
    }
}

impl Eq for HidDevice {}

impl Hash for HidDevice {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state)
    }
}

impl fmt::Debug for HidDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "HidDevice({:#x} {:04x}:{:04x} {:?})",
            self.id(),
            self.vendor_id(),
            self.product_id(),
            self.product()
        )
    }
}

/// What a [`HidManager`] reports.
#[derive(Debug)]
pub enum HidEvent {
    /// A matching device appeared (also once for each device present when the manager
    /// starts).
    Attached(HidDevice),
    /// A device went away. Its message subscription (see [`HidManager::watch`]) is already
    /// gone.
    Removed(HidDevice),
    /// One input element changed value.
    Input {
        /// The device (interface) it came from.
        device: HidDevice,
        /// The element's usage page ([`PAGE_GENERIC_DESKTOP`], [`PAGE_BUTTON`], vendor pages).
        page: u32,
        /// The element's usage on that page ([`USAGE_X`], a button number, ...).
        usage: u32,
        /// The new value: relative motion for X, Y and the wheel; 1 or 0 for a button.
        value: i64,
        /// The element is a button (kIOHIDElementTypeInput_Button), which tells buttons on
        /// vendor-defined pages from other vendor inputs.
        button_type: bool,
    },
    /// An I/O Kit general-interest message about a watched device, such as
    /// [`MSG_REQUESTING_CLOSE`] or [`MSG_WAS_CLOSED`]. Others arrive too
    /// ([`MSG_IS_ATTEMPTING_OPEN`] on every open, this process's included): ignore them.
    Message {
        /// The watched device.
        device: HidDevice,
        /// The message type (kIOMessage*).
        kind: u32,
    },
}

/// Watched devices' message subscriptions, by key. The key (not a pointer) is the C
/// callback's refcon, so a message that was already queued when its subscription went away
/// finds nothing and is dropped. Main thread only, like every callback here.
struct WatchEntry {
    owner: *const Inner,
    device: HidDevice,
    note: IoObject,
}

thread_local! {
    static WATCHES: RefCell<HashMap<u64, WatchEntry>> = RefCell::new(HashMap::new());
}
static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);

struct Inner {
    manager: IOHIDManagerRef,
    port: IONotificationPortRef,
    handler: RefCell<Box<dyn FnMut(HidEvent)>>,
    /// Events that arrived while the handler was running; delivered after it returns.
    queue: RefCell<VecDeque<HidEvent>>,
    dispatching: Cell<bool>,
    scheduled: Cell<bool>,
    opened: Cell<bool>,
}

impl Inner {
    /// Hands an event to the handler. One at a time: an event raised while the handler runs
    /// (it opened a device, say) waits in the queue instead of re-entering it.
    fn dispatch(&self, event: HidEvent) {
        self.queue.borrow_mut().push_back(event);
        if self.dispatching.replace(true) {
            return;
        }
        loop {
            let next = self.queue.borrow_mut().pop_front();
            let Some(event) = next else { break };
            guarded("hid", (), || (self.handler.borrow_mut())(event));
        }
        self.dispatching.set(false);
    }

    fn schedule(&self) {
        if !self.scheduled.replace(true) {
            // SAFETY: valid manager; the main run loop and mode constant are valid.
            unsafe { IOHIDManagerScheduleWithRunLoop(self.manager, CFRunLoopGetMain(), kCFRunLoopDefaultMode) };
        }
    }

    fn unschedule(&self) {
        if self.scheduled.replace(false) {
            // SAFETY: valid manager, scheduled on this run loop and mode.
            unsafe { IOHIDManagerUnscheduleFromRunLoop(self.manager, CFRunLoopGetMain(), kCFRunLoopDefaultMode) };
        }
    }
}

/// Finds every mouse and pointer (Generic Desktop Mouse and Pointer usages) and reports
/// them through one handler.
///
/// Create and use it on the main thread. The handler runs from the main run loop (default
/// mode), one event at a time; it may call the manager's methods (through an `Rc`/`Weak`
/// the app keeps, say), but must not drop the manager. Events start once
/// [`HidManager::start`] has been called, and may arrive during that call.
pub struct HidManager {
    inner: Box<Inner>,
}

impl HidManager {
    /// A manager that will report to `handler`. Nothing is reported until [`start`].
    ///
    /// [`start`]: HidManager::start
    pub fn new(handler: Box<dyn FnMut(HidEvent)>) -> HidManager {
        assert_main_thread("HidManager");
        // SAFETY: default allocator, no options; returns a +1 manager.
        let manager = unsafe { IOHIDManagerCreate(ptr::null(), HID_OPTIONS_NONE) };
        assert!(!manager.is_null(), "IOHIDManagerCreate failed");
        // SAFETY: the default main port is always valid.
        let port = unsafe { IONotificationPortCreate(MAIN_PORT_DEFAULT) };
        if !port.is_null() {
            // SAFETY: valid port; its source (Get rule) is added to the main run loop.
            unsafe {
                CFRunLoopAddSource(
                    CFRunLoopGetMain(),
                    IONotificationPortGetRunLoopSource(port),
                    kCFRunLoopDefaultMode,
                )
            };
        }
        HidManager {
            inner: Box::new(Inner {
                manager,
                port,
                handler: RefCell::new(handler),
                queue: RefCell::new(VecDeque::new()),
                dispatching: Cell::new(false),
                scheduled: Cell::new(false),
                opened: Cell::new(false),
            }),
        }
    }

    /// Starts matching and reading, and returns IOHIDManagerOpen's IOReturn:
    /// - [`SUCCESS`] means listening.
    /// - [`EXCLUSIVE_ACCESS`] means listening, but another app has one of the devices to
    ///   itself (a key remapper takes the whole keyboard, its mouse interface included). The
    ///   others are open and read; [`HidDevice::open`] tells which one is held.
    /// - Anything else ([`NOT_PERMITTED`] is Input Monitoring) means not listening: the
    ///   manager is taken off the run loop again, and calling `start` later tries again.
    ///
    /// Once listening, further calls return [`SUCCESS`] and do nothing.
    pub fn start(&self) -> i32 {
        let inner = &*self.inner;
        if inner.opened.get() {
            return SUCCESS;
        }
        let page = cf::string("DeviceUsagePage");
        let usage = cf::string("DeviceUsage");
        let desktop = cf::number_i32(PAGE_GENERIC_DESKTOP as i32);
        let mouse = cf::number_i32(USAGE_MOUSE as i32);
        let pointer = cf::number_i32(USAGE_POINTER as i32);
        let matching = cf::array(&[
            &cf::dictionary(&[(&page, &desktop), (&usage, &mouse)]),
            &cf::dictionary(&[(&page, &desktop), (&usage, &pointer)]),
        ]);
        let ctx = inner as *const Inner as *mut c_void;
        // SAFETY: valid manager and CFArray of dictionaries. The context is the boxed Inner,
        // which outlives the registrations (Drop clears them before freeing it).
        unsafe {
            IOHIDManagerSetDeviceMatchingMultiple(inner.manager, matching.get());
            IOHIDManagerRegisterDeviceMatchingCallback(inner.manager, Some(attached), ctx);
            IOHIDManagerRegisterDeviceRemovalCallback(inner.manager, Some(removed), ctx);
            IOHIDManagerRegisterInputValueCallback(inner.manager, Some(input), ctx);
        }
        inner.schedule();
        // SAFETY: valid manager.
        let r = unsafe { IOHIDManagerOpen(inner.manager, HID_OPTIONS_NONE) };
        if r != SUCCESS && r != EXCLUSIVE_ACCESS {
            inner.unschedule();
            return r;
        }
        inner.opened.set(true);
        r
    }

    /// Whether [`start`](HidManager::start) has succeeded.
    pub fn is_open(&self) -> bool {
        self.inner.opened.get()
    }

    /// Subscribes to the device's I/O Kit general-interest messages; each arrives as
    /// [`HidEvent::Message`]. Watching a watched device again does nothing. Err is the
    /// kern_return_t from IOServiceAddInterestNotification.
    pub fn watch(&self, device: &HidDevice) -> Result<(), i32> {
        let inner = &*self.inner;
        if inner.port.is_null() {
            return Err(-1);
        }
        let owner = inner as *const Inner;
        let already = WATCHES.with(|w| w.borrow().values().any(|e| e.owner == owner && e.device == *device));
        if already {
            return Ok(());
        }
        let key = NEXT_WATCH.fetch_add(1, Ordering::Relaxed);
        let mut note: IoObject = 0;
        // SAFETY: valid port and service (Get rule); the refcon is a plain number, not a
        // pointer; `note` receives a +1 notification object on success.
        let r = unsafe {
            IOServiceAddInterestNotification(
                inner.port,
                IOHIDDeviceGetService(device.0),
                GENERAL_INTEREST.as_ptr() as *const c_char,
                message,
                key as usize as *mut c_void,
                &mut note,
            )
        };
        if r != KERN_SUCCESS {
            return Err(r);
        }
        WATCHES.with(|w| {
            w.borrow_mut().insert(
                key,
                WatchEntry {
                    owner,
                    device: device.clone(),
                    note,
                },
            )
        });
        Ok(())
    }

    /// Ends [`watch`](HidManager::watch)'s subscription for the device, if there is one.
    /// Done automatically before [`HidEvent::Removed`].
    pub fn unwatch(&self, device: &HidDevice) {
        unwatch(&*self.inner as *const Inner, |e| e.device == *device);
    }
}

/// Removes (and releases) the owner's watches that match.
fn unwatch(owner: *const Inner, matches: impl Fn(&WatchEntry) -> bool) {
    let gone: Vec<WatchEntry> = WATCHES.with(|w| {
        let mut w = w.borrow_mut();
        let keys: Vec<u64> = w
            .iter()
            .filter(|(_, e)| e.owner == owner && matches(e))
            .map(|(k, _)| *k)
            .collect();
        keys.iter().filter_map(|k| w.remove(k)).collect()
    });
    for e in gone {
        // SAFETY: the notification object is a +1 reference the entry owned.
        unsafe { IOObjectRelease(e.note) };
    }
}

impl Drop for HidManager {
    fn drop(&mut self) {
        let inner = &*self.inner;
        // SAFETY: valid manager; clearing the callbacks before the context is freed.
        unsafe {
            IOHIDManagerRegisterDeviceMatchingCallback(inner.manager, None, ptr::null_mut());
            IOHIDManagerRegisterDeviceRemovalCallback(inner.manager, None, ptr::null_mut());
            IOHIDManagerRegisterInputValueCallback(inner.manager, None, ptr::null_mut());
        }
        inner.unschedule();
        if inner.opened.get() {
            // SAFETY: valid, open manager.
            unsafe { IOHIDManagerClose(inner.manager, HID_OPTIONS_NONE) };
        }
        unwatch(inner as *const Inner, |_| true);
        if !inner.port.is_null() {
            // SAFETY: the port's source was added to the main run loop in new(); the port is
            // destroyed after it is removed.
            unsafe {
                CFRunLoopRemoveSource(
                    CFRunLoopGetMain(),
                    IONotificationPortGetRunLoopSource(inner.port),
                    kCFRunLoopDefaultMode,
                );
                IONotificationPortDestroy(inner.port);
            }
        }
        // SAFETY: balances IOHIDManagerCreate.
        unsafe { cf::CFRelease(inner.manager as cf::CFTypeRef) };
    }
}

/// The context of the manager callbacks.
///
/// # Safety
/// `ctx` must be the Inner registered in start(), still alive.
unsafe fn owner<'a>(ctx: *mut c_void) -> Option<&'a Inner> {
    (ctx as *const Inner).as_ref()
}

extern "C" fn attached(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: IOHIDDeviceRef) {
    guarded("hid attach", (), || {
        // SAFETY: registered with the live Inner as context; IOKit passes a valid device.
        if let (Some(inner), false) = (unsafe { owner(ctx) }, device.is_null()) {
            // SAFETY: device is valid (checked non-null above).
            inner.dispatch(HidEvent::Attached(unsafe { HidDevice::retain(device) }));
        }
    })
}

extern "C" fn removed(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: IOHIDDeviceRef) {
    guarded("hid removal", (), || {
        // SAFETY: registered with the live Inner as context.
        if let (Some(inner), false) = (unsafe { owner(ctx) }, device.is_null()) {
            // SAFETY: device is valid (checked non-null above).
            let d = unsafe { HidDevice::retain(device) };
            unwatch(inner as *const Inner, |e| e.device == d);
            inner.dispatch(HidEvent::Removed(d));
        }
    })
}

extern "C" fn input(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, value: IOHIDValueRef) {
    guarded("hid input", (), || {
        // SAFETY: registered with the live Inner as context.
        let Some(inner) = (unsafe { owner(ctx) }) else { return };
        if value.is_null() {
            return;
        }
        // SAFETY: value is a valid IOHIDValue for the duration of the callback; its element
        // and the element's device are owned by it (Get rule).
        let (device, page, usage, v, kind) = unsafe {
            let e = IOHIDValueGetElement(value);
            if e.is_null() {
                return;
            }
            let d = IOHIDElementGetDevice(e);
            if d.is_null() {
                return;
            }
            (
                HidDevice::retain(d),
                IOHIDElementGetUsagePage(e),
                IOHIDElementGetUsage(e),
                IOHIDValueGetIntegerValue(value) as i64,
                IOHIDElementGetType(e),
            )
        };
        inner.dispatch(HidEvent::Input {
            device,
            page,
            usage,
            value: v,
            button_type: kind == ELEMENT_TYPE_INPUT_BUTTON,
        });
    })
}

extern "C" fn message(refcon: *mut c_void, _service: IoObject, kind: u32, _argument: *mut c_void) {
    guarded("hid message", (), || {
        let key = refcon as usize as u64;
        let found = WATCHES.with(|w| w.borrow().get(&key).map(|e| (e.owner, e.device.clone())));
        // A subscription that has just been removed: nothing to say.
        let Some((owner, device)) = found else { return };
        // SAFETY: watch entries are removed before their manager is freed (Drop), so the
        // owner is alive while its entry exists.
        if let Some(inner) = unsafe { owner.as_ref() } {
            inner.dispatch(HidEvent::Message { device, kind });
        }
    })
}
