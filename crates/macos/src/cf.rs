//! The bits of CoreFoundation the other modules need: declarations, an owning reference and
//! conversions to Rust values. Crate-private.

use std::ffi::{c_char, c_void};
use std::ptr;

pub(crate) type CFTypeRef = *const c_void;
pub(crate) type CFStringRef = *const c_void;
pub(crate) type CFAllocatorRef = *const c_void;
pub(crate) type CFIndex = isize;
pub(crate) type CFTypeID = usize;
pub(crate) type CFRunLoopRef = *mut c_void;
pub(crate) type CFRunLoopSourceRef = *mut c_void;
pub(crate) type CFRunLoopMode = CFStringRef;
pub(crate) type CFMachPortRef = *mut c_void;

const UTF8: u32 = 0x0800_0100; // kCFStringEncodingUTF8
const NUMBER_SINT32: CFIndex = 3; // kCFNumberSInt32Type
const NUMBER_SINT64: CFIndex = 4; // kCFNumberSInt64Type

/// Opaque callback tables; only their addresses are passed.
#[repr(C)]
pub(crate) struct CallBacks {
    _private: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub(crate) static kCFRunLoopDefaultMode: CFRunLoopMode;
    pub(crate) static kCFRunLoopCommonModes: CFRunLoopMode;
    pub(crate) static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: CallBacks;
    static kCFTypeDictionaryValueCallBacks: CallBacks;
    static kCFTypeArrayCallBacks: CallBacks;

    pub(crate) fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub(crate) fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFNumberGetTypeID() -> CFTypeID;
    fn CFBooleanGetTypeID() -> CFTypeID;
    fn CFBooleanGetValue(b: CFTypeRef) -> u8;
    fn CFNumberGetValue(n: CFTypeRef, kind: CFIndex, out: *mut c_void) -> u8;
    fn CFNumberCreate(alloc: CFAllocatorRef, kind: CFIndex, value: *const c_void) -> CFTypeRef;
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: u32,
        external: u8,
    ) -> CFStringRef;
    fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(len: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(s: CFStringRef, buf: *mut c_char, size: CFIndex, encoding: u32) -> u8;
    fn CFDictionaryCreate(
        alloc: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: CFIndex,
        key_callbacks: *const CallBacks,
        value_callbacks: *const CallBacks,
    ) -> CFTypeRef;
    fn CFArrayCreate(
        alloc: CFAllocatorRef,
        values: *const CFTypeRef,
        count: CFIndex,
        callbacks: *const CallBacks,
    ) -> CFTypeRef;
    pub(crate) fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
    pub(crate) fn CFArrayGetValueAtIndex(array: CFTypeRef, index: CFIndex) -> CFTypeRef;

    pub(crate) fn CFRunLoopGetMain() -> CFRunLoopRef;
    pub(crate) fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFRunLoopMode);
    pub(crate) fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFRunLoopMode);
    fn CFRunLoopRunInMode(mode: CFRunLoopMode, seconds: f64, return_after_source_handled: u8) -> i32;
    pub(crate) fn CFMachPortCreateRunLoopSource(
        alloc: CFAllocatorRef,
        port: CFMachPortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
    pub(crate) fn CFMachPortInvalidate(port: CFMachPortRef);
}

/// An owned (+1) CoreFoundation reference, released on drop. Never null.
pub(crate) struct Owned(CFTypeRef);

impl Owned {
    /// Takes over a reference from a Create or Copy function; None for null.
    ///
    /// # Safety
    /// `r` must be null or a CF object the caller owns a reference to.
    pub(crate) unsafe fn from_create(r: CFTypeRef) -> Option<Owned> {
        if r.is_null() {
            None
        } else {
            Some(Owned(r))
        }
    }

    pub(crate) fn get(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: self.0 is a non-null reference this value owns.
        unsafe { CFRelease(self.0) }
    }
}

/// A new CFString.
pub(crate) fn string(s: &str) -> Owned {
    // SAFETY: the bytes are valid UTF-8 for the given length; the result is a +1 reference.
    let r = unsafe { CFStringCreateWithBytes(ptr::null(), s.as_ptr(), s.len() as CFIndex, UTF8, 0) };
    // SAFETY: Create rule; CFStringCreateWithBytes only fails on bad input or out of memory.
    unsafe { Owned::from_create(r) }.expect("CFStringCreateWithBytes failed")
}

/// A new CFNumber holding a 32-bit integer.
pub(crate) fn number_i32(v: i32) -> Owned {
    // SAFETY: `v` is an i32, matching kCFNumberSInt32Type.
    let r = unsafe { CFNumberCreate(ptr::null(), NUMBER_SINT32, &v as *const i32 as *const c_void) };
    // SAFETY: Create rule.
    unsafe { Owned::from_create(r) }.expect("CFNumberCreate failed")
}

/// A new CFDictionary of CF objects (retained by the dictionary).
pub(crate) fn dictionary(pairs: &[(&Owned, &Owned)]) -> Owned {
    let keys: Vec<CFTypeRef> = pairs.iter().map(|p| p.0.get()).collect();
    let values: Vec<CFTypeRef> = pairs.iter().map(|p| p.1.get()).collect();
    // SAFETY: both arrays hold `len` valid CF objects; the CFType callbacks retain them.
    let r = unsafe {
        CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as CFIndex,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )
    };
    // SAFETY: Create rule.
    unsafe { Owned::from_create(r) }.expect("CFDictionaryCreate failed")
}

/// A new CFArray of CF objects (retained by the array).
pub(crate) fn array(items: &[&Owned]) -> Owned {
    let values: Vec<CFTypeRef> = items.iter().map(|o| o.get()).collect();
    // SAFETY: the array holds `len` valid CF objects; the CFType callbacks retain them.
    let r = unsafe {
        CFArrayCreate(
            ptr::null(),
            values.as_ptr(),
            values.len() as CFIndex,
            &kCFTypeArrayCallBacks,
        )
    };
    // SAFETY: Create rule.
    unsafe { Owned::from_create(r) }.expect("CFArrayCreate failed")
}

/// A CFString's text; None when `r` is null or not a string.
///
/// # Safety
/// `r` must be null or a valid CF object.
pub(crate) unsafe fn to_string(r: CFTypeRef) -> Option<String> {
    if r.is_null() || CFGetTypeID(r) != CFStringGetTypeID() {
        return None;
    }
    let len = CFStringGetLength(r);
    let size = CFStringGetMaximumSizeForEncoding(len, UTF8) + 1;
    let mut buf = vec![0u8; size as usize];
    if CFStringGetCString(r, buf.as_mut_ptr() as *mut c_char, size, UTF8) == 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    buf.truncate(end);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// A CFNumber's value as an integer (or a CFBoolean as 0/1); None for anything else.
///
/// # Safety
/// `r` must be null or a valid CF object.
pub(crate) unsafe fn to_i64(r: CFTypeRef) -> Option<i64> {
    if r.is_null() {
        return None;
    }
    let t = CFGetTypeID(r);
    if t == CFNumberGetTypeID() {
        let mut v: i64 = 0;
        // A float converts with truncation (and returns false), which is fine for IDs.
        CFNumberGetValue(r, NUMBER_SINT64, &mut v as *mut i64 as *mut c_void);
        Some(v)
    } else if t == CFBooleanGetTypeID() {
        Some(CFBooleanGetValue(r) as i64)
    } else {
        None
    }
}

/// A CFBoolean, or a CFNumber read as nonzero; None for anything else.
///
/// # Safety
/// `r` must be null or a valid CF object.
pub(crate) unsafe fn to_bool(r: CFTypeRef) -> Option<bool> {
    to_i64(r).map(|v| v != 0)
}

/// Runs the main thread's run loop (default mode) for `seconds`, or until it has nothing
/// to wait on. For command-line tools and tests: in the app, the UI toolkit runs it.
/// Call it on the main thread.
pub fn run_main_loop(seconds: f64) {
    // SAFETY: plain CF call; the mode constant is a valid CFString.
    unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, 0) };
}
