//! A ZSA keyboard (Voyager, Moonlander) through Oryx's raw HID protocol: the connection
//! Oryx's live training and Keymapp use, in ZSA's firmware (the `oryx` module of
//! github.com/zsa/qmk_modules).
//!
//! Every report is 32 bytes on the keyboard's raw HID interface (usage page 0xff60, usage
//! 0x61); the first byte is the command or event. A host pairs with one command, which the
//! keyboard accepts at once. Paired, it can move the keyboard to a layer (every other layer
//! off) or turn a layer off; there is no command that turns a layer on beside the others.
//! The keyboard tells a paired host each change of its highest active layer, and each key
//! press and release by matrix position. The interface is shared: Keymapp can use it at the
//! same time.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::time::{Duration, Instant};

pub use helper_core::FocusStatus;

use crate::callback::{assert_main_thread, guarded};
use crate::cf::{self, kCFRunLoopDefaultMode, CFRunLoopGetMain};
use crate::iokit::*;
use crate::log::{log, vlog};

/// ZSA's USB vendor ID.
pub const ZSA_VENDOR_ID: u32 = 0x3297;

const REPORT_SIZE: usize = 32;
/// Room for the longest input report IOKit may deliver.
const BUFFER_SIZE: usize = 64;
const RAW_HID_USAGE_PAGE: i32 = 0xff60;
const RAW_HID_USAGE: i32 = 0x61;

// Commands (Oryx_Command_Code).
const CMD_PAIRING_INIT: u8 = 0x01;
const CMD_SET_LAYER: u8 = 0x04;
const CMD_GET_PROTOCOL_VERSION: u8 = 0xfe;
// Events (Oryx_Event_Code).
const EVT_PAIRING_SUCCESS: u8 = 0x04;
const EVT_LAYER: u8 = 0x05;
const EVT_KEYDOWN: u8 = 0x06;
const EVT_KEYUP: u8 = 0x07;
const EVT_PROTOCOL_VERSION: u8 = 0xfe;
const EVT_ERROR: u8 = 0xff;

/// A layer change this soon after the helper's own command is taken as the helper's doing.
const OWN_CHANGE_WINDOW: Duration = Duration::from_millis(150);

/// A key, by its place in the keyboard's matrix (column, row).
pub type KeyPosition = (u8, u8);

/// What an [`Oryx`] reports.
#[derive(Debug, Clone, PartialEq)]
pub enum OryxEvent {
    /// Connected ([`FocusStatus::Open`] with a description), gone, or let go (paused).
    Status(FocusStatus),
    /// The keyboard's highest active layer changed (and once more after each pairing).
    Layer(u8),
    /// A key went down or up.
    Key {
        /// Pressed (true) or released.
        down: bool,
    },
}

struct Inner {
    /// Null while stopped.
    manager: Cell<IOHIDManagerRef>,
    /// The keyboard's raw HID interface (retained), or null.
    device: Cell<IOHIDDeviceRef>,
    /// Where IOKit puts input reports; freed on drop.
    buffer: *mut u8,
    enabled: Cell<bool>,
    paused: Cell<bool>,
    vendor_id: Cell<u32>,
    product_ids: RefCell<Vec<u32>>,
    status: RefCell<FocusStatus>,
    /// The highest active layer the keyboard last reported.
    layer: Cell<Option<u8>>,
    /// Keys down now (as far as the keyboard has said since pairing).
    held: RefCell<Vec<KeyPosition>>,
    /// The last key event, if it was a press.
    last_down: Cell<Option<KeyPosition>>,
    /// The key whose press switched to the current layer.
    layer_key: Cell<Option<KeyPosition>>,
    /// Until when a layer change counts as the helper's own.
    own_change_until: Cell<Option<Instant>>,
    handler: RefCell<Box<dyn FnMut(OryxEvent)>>,
    queue: RefCell<VecDeque<OryxEvent>>,
    dispatching: Cell<bool>,
}

impl Inner {
    /// Hands an event to the handler, one at a time (see hid.rs's Inner::dispatch).
    fn dispatch(&self, event: OryxEvent) {
        self.queue.borrow_mut().push_back(event);
        if self.dispatching.replace(true) {
            return;
        }
        loop {
            let next = self.queue.borrow_mut().pop_front();
            let Some(event) = next else { break };
            guarded("oryx", (), || (self.handler.borrow_mut())(event));
        }
        self.dispatching.set(false);
    }

    fn set_status(&self, s: FocusStatus) {
        if *self.status.borrow() == s {
            return;
        }
        *self.status.borrow_mut() = s.clone();
        self.dispatch(OryxEvent::Status(s));
    }

    fn forget_keyboard_state(&self) {
        self.layer.set(None);
        self.held.borrow_mut().clear();
        self.last_down.set(None);
        self.layer_key.set(None);
        self.own_change_until.set(None);
    }

    fn start(&self) {
        if !self.manager.get().is_null() {
            return;
        }
        // SAFETY: default allocator, no options; returns a +1 manager.
        let manager = unsafe { IOHIDManagerCreate(ptr::null(), HID_OPTIONS_NONE) };
        if manager.is_null() {
            log("oryx: IOHIDManagerCreate failed");
            return;
        }
        let (k_vendor, k_product, k_page, k_usage) = (
            cf::string("VendorID"),
            cf::string("ProductID"),
            cf::string("PrimaryUsagePage"),
            cf::string("PrimaryUsage"),
        );
        let (vendor, page, usage) = (
            cf::number_i32(self.vendor_id.get() as i32),
            cf::number_i32(RAW_HID_USAGE_PAGE),
            cf::number_i32(RAW_HID_USAGE),
        );
        let products: Vec<cf::Owned> = self
            .product_ids
            .borrow()
            .iter()
            .map(|&p| cf::number_i32(p as i32))
            .collect();
        let dicts: Vec<cf::Owned> = products
            .iter()
            .map(|p| {
                cf::dictionary(&[
                    (&k_vendor, &vendor),
                    (&k_product, p),
                    (&k_page, &page),
                    (&k_usage, &usage),
                ])
            })
            .collect();
        let matching = cf::array(&dicts.iter().collect::<Vec<_>>());
        let ctx = self as *const Inner as *mut c_void;
        // SAFETY: valid manager and CFArray of dictionaries. The context is the boxed Inner,
        // which outlives the registrations (stop() clears them, and Drop calls stop()).
        unsafe {
            IOHIDManagerSetDeviceMatchingMultiple(manager, matching.get());
            IOHIDManagerRegisterDeviceMatchingCallback(manager, Some(attached), ctx);
            IOHIDManagerRegisterDeviceRemovalCallback(manager, Some(removed), ctx);
            IOHIDManagerScheduleWithRunLoop(manager, CFRunLoopGetMain(), kCFRunLoopDefaultMode);
        }
        self.manager.set(manager);
        // SAFETY: valid manager.
        let r = unsafe { IOHIDManagerOpen(manager, HID_OPTIONS_NONE) };
        if r != 0 {
            log(&format!("oryx: IOHIDManagerOpen returned {r:#x}"));
        }
    }

    fn stop(&self) {
        self.close_device();
        let manager = self.manager.replace(ptr::null_mut());
        if manager.is_null() {
            return;
        }
        // SAFETY: valid manager; the callbacks are cleared before it is released.
        unsafe {
            IOHIDManagerRegisterDeviceMatchingCallback(manager, None, ptr::null_mut());
            IOHIDManagerRegisterDeviceRemovalCallback(manager, None, ptr::null_mut());
            IOHIDManagerUnscheduleFromRunLoop(manager, CFRunLoopGetMain(), kCFRunLoopDefaultMode);
            IOHIDManagerClose(manager, HID_OPTIONS_NONE);
            cf::CFRelease(manager as cf::CFTypeRef);
        }
    }

    fn open_device(&self, device: IOHIDDeviceRef) {
        if !self.device.get().is_null() {
            return; // one keyboard at a time
        }
        // SAFETY: IOKit passed a valid device; retained while it's ours, and its input report
        // callback writes into `buffer`, which lives as long as self.
        unsafe {
            cf::CFRetain(device as cf::CFTypeRef);
            IOHIDDeviceRegisterInputReportCallback(
                device,
                self.buffer,
                BUFFER_SIZE as isize,
                Some(input_report),
                self as *const Inner as *mut c_void,
            );
        }
        self.device.set(device);
        self.forget_keyboard_state();
        let text = |key: &str| {
            let k = cf::string(key);
            // SAFETY: valid device and key; the property is owned by the device (Get rule).
            unsafe { cf::to_string(IOHIDDeviceGetProperty(device, k.get())) }.unwrap_or_default()
        };
        let (product, transport) = (text("Product"), text("Transport"));
        let name = if product.is_empty() {
            "ZSA keyboard".to_string()
        } else {
            product
        };
        log(&format!("oryx: opened {name} ({transport})"));
        self.set_status(FocusStatus::Open(if transport.is_empty() {
            name
        } else {
            format!("{name}, {transport}")
        }));
        self.send(&[CMD_GET_PROTOCOL_VERSION], "protocol version");
        self.send(&[CMD_PAIRING_INIT], "pair");
    }

    fn close_device(&self) {
        let device = self.device.replace(ptr::null_mut());
        if device.is_null() {
            return;
        }
        // SAFETY: the device is the one retained in open_device.
        unsafe {
            IOHIDDeviceRegisterInputReportCallback(device, self.buffer, BUFFER_SIZE as isize, None, ptr::null_mut());
            cf::CFRelease(device as cf::CFTypeRef);
        }
        self.forget_keyboard_state();
    }

    /// Sends one report (padded to 32 bytes); false if there's no keyboard or it failed.
    fn send(&self, bytes: &[u8], what: &str) -> bool {
        let device = self.device.get();
        if device.is_null() {
            return false;
        }
        let mut report = [0u8; REPORT_SIZE];
        report[..bytes.len()].copy_from_slice(bytes);
        let t = Instant::now();
        // SAFETY: valid device; the pointer and length describe `report`.
        let r =
            unsafe { IOHIDDeviceSetReport(device, HID_REPORT_TYPE_OUTPUT, 0, report.as_ptr(), REPORT_SIZE as isize) };
        if r != 0 {
            log(&format!("oryx: '{what}' not sent ({r:#x})"));
            return false;
        }
        vlog(|| format!("oryx: '{what}' sent in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0));
        true
    }

    fn report(&self, b: &[u8]) {
        let Some(&kind) = b.first() else { return };
        let arg = |i: usize| b.get(i).copied().unwrap_or(0);
        match kind {
            EVT_LAYER => {
                let l = arg(1);
                if self.layer.get() != Some(l) {
                    let own = self.own_change_until.take().is_some_and(|t| Instant::now() < t);
                    self.layer_key.set(if own { None } else { self.last_down.get() });
                }
                self.layer.set(Some(l));
                self.dispatch(OryxEvent::Layer(l));
            }
            EVT_KEYDOWN | EVT_KEYUP => {
                let k = (arg(1), arg(2));
                let down = kind == EVT_KEYDOWN;
                {
                    let mut held = self.held.borrow_mut();
                    held.retain(|&h| h != k);
                    if down {
                        held.push(k);
                    }
                }
                self.last_down.set(down.then_some(k));
                self.dispatch(OryxEvent::Key { down });
            }
            EVT_PAIRING_SUCCESS => vlog(|| "oryx: paired".into()),
            EVT_PROTOCOL_VERSION => log(&format!("oryx: protocol version {}", arg(1))),
            EVT_ERROR => log(&format!("oryx: the keyboard answered with error {}", arg(1))),
            _ => {}
        }
    }

    fn restart(&self) {
        self.stop();
        if self.enabled.get() && !self.paused.get() {
            self.set_status(FocusStatus::NotFound);
            self.start();
        } else {
            self.set_status(if self.enabled.get() {
                FocusStatus::Paused
            } else {
                FocusStatus::NotFound
            });
        }
    }
}

/// A ZSA keyboard's Oryx connection. Create and use it on the main thread; the handler runs
/// from the main run loop, one event at a time, and must not drop the `Oryx`.
pub struct Oryx {
    inner: Box<Inner>,
}

impl Oryx {
    /// Looks for nothing until [`configure`](Oryx::configure) enables it.
    pub fn new(handler: Box<dyn FnMut(OryxEvent)>) -> Oryx {
        assert_main_thread("Oryx");
        let buffer = Box::into_raw(Box::new([0u8; BUFFER_SIZE])) as *mut u8;
        Oryx {
            inner: Box::new(Inner {
                manager: Cell::new(ptr::null_mut()),
                device: Cell::new(ptr::null_mut()),
                buffer,
                enabled: Cell::new(false),
                paused: Cell::new(false),
                vendor_id: Cell::new(ZSA_VENDOR_ID),
                product_ids: RefCell::new(Vec::new()),
                status: RefCell::new(FocusStatus::NotFound),
                layer: Cell::new(None),
                held: RefCell::new(Vec::new()),
                last_down: Cell::new(None),
                layer_key: Cell::new(None),
                own_change_until: Cell::new(None),
                handler: RefCell::new(handler),
                queue: RefCell::new(VecDeque::new()),
                dispatching: Cell::new(false),
            }),
        }
    }

    /// Whether to look for a ZSA keyboard, and which. Changing anything starts over.
    pub fn configure(&self, enabled: bool, vendor_id: u32, product_ids: Vec<u32>) {
        let i = &*self.inner;
        let changed = enabled != i.enabled.get()
            || (enabled && (vendor_id != i.vendor_id.get() || product_ids != *i.product_ids.borrow()));
        if !changed {
            return;
        }
        i.enabled.set(enabled);
        i.vendor_id.set(vendor_id);
        *i.product_ids.borrow_mut() = product_ids;
        i.restart();
    }

    /// Lets go of the keyboard, or takes it back.
    pub fn set_paused(&self, paused: bool) {
        let i = &*self.inner;
        if i.paused.replace(paused) != paused {
            i.restart();
        }
    }

    /// Connected, not found, or let go.
    pub fn status(&self) -> FocusStatus {
        self.inner.status.borrow().clone()
    }

    /// The keyboard's highest active layer, as it last said.
    pub fn layer(&self) -> Option<u8> {
        self.inner.layer.get()
    }

    /// The key whose press switched the keyboard to its current layer, while it's still
    /// held (a layer key in use); None when no held key did (a layer moved to with a key
    /// that's been let go, or by the helper).
    pub fn layer_key(&self) -> Option<KeyPosition> {
        self.inner.layer_key.get().filter(|&k| self.is_held(k))
    }

    /// Whether the key is down now.
    pub fn is_held(&self, k: KeyPosition) -> bool {
        self.inner.held.borrow().contains(&k)
    }

    /// Moves the keyboard to `layer`: that layer on, every other layer off. Pairs first, in
    /// case the keyboard has forgotten the pairing. False if it couldn't be sent.
    pub fn move_to(&self, layer: u8) -> bool {
        self.set_layer(true, layer)
    }

    /// Turns `layer` off. False if it couldn't be sent.
    pub fn layer_off(&self, layer: u8) -> bool {
        self.set_layer(false, layer)
    }

    fn set_layer(&self, on: bool, layer: u8) -> bool {
        let i = &*self.inner;
        if !i.send(&[CMD_PAIRING_INIT], "pair") {
            return false;
        }
        i.own_change_until.set(Some(Instant::now() + OWN_CHANGE_WINDOW));
        let what = if on {
            format!("move to layer {layer}")
        } else {
            format!("layer {layer} off")
        };
        i.send(&[CMD_SET_LAYER, on as u8, layer], &what)
    }
}

impl Drop for Oryx {
    fn drop(&mut self) {
        self.inner.stop();
        // SAFETY: the buffer came from Box::into_raw in new(); stop() unregistered the only
        // callback that wrote into it.
        drop(unsafe { Box::from_raw(self.inner.buffer as *mut [u8; BUFFER_SIZE]) });
    }
}

/// The context of the callbacks.
///
/// # Safety
/// `ctx` must be the Inner registered in start() or open_device(), still alive.
unsafe fn owner<'a>(ctx: *mut c_void) -> Option<&'a Inner> {
    (ctx as *const Inner).as_ref()
}

extern "C" fn attached(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: IOHIDDeviceRef) {
    guarded("oryx attach", (), || {
        // SAFETY: registered with the live Inner as context.
        if let (Some(inner), false) = (unsafe { owner(ctx) }, device.is_null()) {
            inner.open_device(device);
        }
    })
}

extern "C" fn removed(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: IOHIDDeviceRef) {
    guarded("oryx removal", (), || {
        // SAFETY: registered with the live Inner as context.
        let Some(inner) = (unsafe { owner(ctx) }) else { return };
        if !device.is_null() && device == inner.device.get() {
            inner.close_device();
            log("oryx: keyboard gone");
            inner.set_status(FocusStatus::NotFound);
        }
    })
}

extern "C" fn input_report(
    ctx: *mut c_void,
    _result: IOReturn,
    _sender: *mut c_void,
    _report_type: u32,
    _report_id: u32,
    report: *mut u8,
    length: isize,
) {
    guarded("oryx report", (), || {
        // SAFETY: registered with the live Inner as context.
        let Some(inner) = (unsafe { owner(ctx) }) else { return };
        if report.is_null() || length <= 0 {
            return;
        }
        // SAFETY: IOKit passes the buffer it filled, `length` bytes long (at most its size).
        let bytes = unsafe { std::slice::from_raw_parts(report, (length as usize).min(BUFFER_SIZE)) };
        inner.report(bytes);
    })
}
