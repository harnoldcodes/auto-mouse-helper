//! IOKit declarations (I/O Registry, notifications, HID). Crate-private.

use std::ffi::{c_char, c_void};

use crate::cf::{CFAllocatorRef, CFRunLoopMode, CFRunLoopRef, CFRunLoopSourceRef, CFStringRef, CFTypeRef};

pub(crate) type IOReturn = i32;
pub(crate) type KernReturn = i32;
pub(crate) type IOOptionBits = u32;
pub(crate) type IoObject = u32; // io_object_t / io_service_t / io_iterator_t (mach ports)
pub(crate) type IONotificationPortRef = *mut c_void;
pub(crate) type IOHIDManagerRef = *mut c_void;
pub(crate) type IOHIDDeviceRef = *mut c_void;
pub(crate) type IOHIDValueRef = *mut c_void;
pub(crate) type IOHIDElementRef = *mut c_void;

/// kIOMainPortDefault.
pub(crate) const MAIN_PORT_DEFAULT: u32 = 0;
pub(crate) const KERN_SUCCESS: KernReturn = 0;
/// kIOServicePlane.
pub(crate) const SERVICE_PLANE: &[u8] = b"IOService\0";
/// kIOGeneralInterest.
pub(crate) const GENERAL_INTEREST: &[u8] = b"IOGeneralInterest\0";
/// kIORegistryIterateRecursively | kIORegistryIterateParents.
pub(crate) const ITERATE_PARENTS_RECURSIVELY: IOOptionBits = 1 | 2;
/// kIOHIDOptionsTypeNone.
pub(crate) const HID_OPTIONS_NONE: IOOptionBits = 0;
/// kIOHIDReportTypeOutput.
pub(crate) const HID_REPORT_TYPE_OUTPUT: u32 = 1;

pub(crate) type IOHIDDeviceCallback =
    extern "C" fn(context: *mut c_void, result: IOReturn, sender: *mut c_void, device: IOHIDDeviceRef);
pub(crate) type IOHIDValueCallback =
    extern "C" fn(context: *mut c_void, result: IOReturn, sender: *mut c_void, value: IOHIDValueRef);
pub(crate) type IOHIDReportCallback = extern "C" fn(
    context: *mut c_void,
    result: IOReturn,
    sender: *mut c_void,
    report_type: u32,
    report_id: u32,
    report: *mut u8,
    report_length: isize,
);
pub(crate) type IOServiceInterestCallback =
    extern "C" fn(refcon: *mut c_void, service: IoObject, message_type: u32, argument: *mut c_void);

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    pub(crate) fn IOObjectRelease(object: IoObject) -> KernReturn;
    pub(crate) fn IOIteratorNext(iterator: IoObject) -> IoObject;
    pub(crate) fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    /// A matching dictionary (+1) for the registry entry with this ID.
    pub(crate) fn IORegistryEntryIDMatching(entry_id: u64) -> CFTypeRef;
    /// Consumes one reference to `matching`; returns a +1 service or 0.
    pub(crate) fn IOServiceGetMatchingService(main_port: u32, matching: CFTypeRef) -> IoObject;
    /// Consumes one reference to `matching`.
    pub(crate) fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: CFTypeRef,
        existing: *mut IoObject,
    ) -> KernReturn;
    pub(crate) fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: CFStringRef,
        alloc: CFAllocatorRef,
        options: IOOptionBits,
    ) -> CFTypeRef;
    pub(crate) fn IORegistryEntrySearchCFProperty(
        entry: IoObject,
        plane: *const c_char,
        key: CFStringRef,
        alloc: CFAllocatorRef,
        options: IOOptionBits,
    ) -> CFTypeRef;
    pub(crate) fn IORegistryEntryGetChildIterator(
        entry: IoObject,
        plane: *const c_char,
        iterator: *mut IoObject,
    ) -> KernReturn;

    pub(crate) fn IONotificationPortCreate(main_port: u32) -> IONotificationPortRef;
    pub(crate) fn IONotificationPortDestroy(port: IONotificationPortRef);
    pub(crate) fn IONotificationPortGetRunLoopSource(port: IONotificationPortRef) -> CFRunLoopSourceRef;
    pub(crate) fn IOServiceAddInterestNotification(
        port: IONotificationPortRef,
        service: IoObject,
        interest_type: *const c_char,
        callback: IOServiceInterestCallback,
        refcon: *mut c_void,
        notification: *mut IoObject,
    ) -> KernReturn;

    pub(crate) fn IOHIDManagerCreate(alloc: CFAllocatorRef, options: IOOptionBits) -> IOHIDManagerRef;
    pub(crate) fn IOHIDManagerSetDeviceMatchingMultiple(manager: IOHIDManagerRef, multiple: CFTypeRef);
    pub(crate) fn IOHIDManagerRegisterDeviceMatchingCallback(
        manager: IOHIDManagerRef,
        callback: Option<IOHIDDeviceCallback>,
        context: *mut c_void,
    );
    pub(crate) fn IOHIDManagerRegisterDeviceRemovalCallback(
        manager: IOHIDManagerRef,
        callback: Option<IOHIDDeviceCallback>,
        context: *mut c_void,
    );
    pub(crate) fn IOHIDManagerRegisterInputValueCallback(
        manager: IOHIDManagerRef,
        callback: Option<IOHIDValueCallback>,
        context: *mut c_void,
    );
    pub(crate) fn IOHIDManagerScheduleWithRunLoop(manager: IOHIDManagerRef, rl: CFRunLoopRef, mode: CFRunLoopMode);
    pub(crate) fn IOHIDManagerUnscheduleFromRunLoop(manager: IOHIDManagerRef, rl: CFRunLoopRef, mode: CFRunLoopMode);
    pub(crate) fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;
    pub(crate) fn IOHIDManagerClose(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;

    pub(crate) fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
    pub(crate) fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: IOOptionBits) -> IOReturn;
    pub(crate) fn IOHIDDeviceGetService(device: IOHIDDeviceRef) -> IoObject;
    /// Every element when `matching` is null; a +1 CFArray of IOHIDElementRef, or null.
    pub(crate) fn IOHIDDeviceCopyMatchingElements(
        device: IOHIDDeviceRef,
        matching: CFTypeRef,
        options: IOOptionBits,
    ) -> CFTypeRef;
    pub(crate) fn IOHIDDeviceRegisterInputReportCallback(
        device: IOHIDDeviceRef,
        report: *mut u8,
        report_length: isize,
        callback: Option<IOHIDReportCallback>,
        context: *mut c_void,
    );
    pub(crate) fn IOHIDDeviceSetReport(
        device: IOHIDDeviceRef,
        report_type: u32,
        report_id: isize,
        report: *const u8,
        report_length: isize,
    ) -> IOReturn;

    pub(crate) fn IOHIDValueGetElement(value: IOHIDValueRef) -> IOHIDElementRef;
    pub(crate) fn IOHIDValueGetIntegerValue(value: IOHIDValueRef) -> isize;
    pub(crate) fn IOHIDElementGetDevice(element: IOHIDElementRef) -> IOHIDDeviceRef;
    pub(crate) fn IOHIDElementGetUsagePage(element: IOHIDElementRef) -> u32;
    pub(crate) fn IOHIDElementGetUsage(element: IOHIDElementRef) -> u32;
    pub(crate) fn IOHIDElementGetType(element: IOHIDElementRef) -> u32;

    pub(crate) fn IOHIDCheckAccess(request: u32) -> u32;
    pub(crate) fn IOHIDRequestAccess(request: u32) -> bool;
}

/// Owns an I/O Kit object reference and releases it on drop. Zero means none.
pub(crate) struct Object(pub(crate) IoObject);

impl Drop for Object {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: self.0 is an object reference this value owns.
            unsafe { IOObjectRelease(self.0) };
        }
    }
}

/// The next object from an I/O Kit iterator, owned; None at the end.
pub(crate) fn next(iterator: &Object) -> Option<Object> {
    // SAFETY: the iterator is a valid io_iterator_t; the result is a +1 reference or 0.
    let o = unsafe { IOIteratorNext(iterator.0) };
    (o != 0).then_some(Object(o))
}
