//! CoreGraphics: posting scroll events, and reading, pinning and moving the pointer.

use std::ffi::c_void;
use std::ptr;

use crate::cf::CFRelease;

pub(crate) type CGEventRef = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGPoint {
    pub x: f64,
    pub y: f64,
}

const UNIT_PIXEL: u32 = 0; // kCGScrollEventUnitPixel
const HID_EVENT_TAP: u32 = 0; // kCGHIDEventTap
const COMBINED_SESSION_STATE: i32 = 0; // kCGEventSourceStateCombinedSessionState
const FIELD_SCROLL_IS_CONTINUOUS: u32 = 88; // kCGScrollWheelEventIsContinuous
const FIELD_SCROLL_PHASE: u32 = 99; // kCGScrollWheelEventScrollPhase

/// kCGScrollPhaseBegan.
pub const PHASE_BEGAN: i64 = 1;
/// kCGScrollPhaseChanged.
pub const PHASE_CHANGED: i64 = 2;
/// kCGScrollPhaseEnded.
pub const PHASE_ENDED: i64 = 4;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreate(source: *mut c_void) -> CGEventRef;
    fn CGEventCreateScrollWheelEvent2(
        source: *mut c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    pub(crate) fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventSetLocation(event: CGEventRef, location: CGPoint);
    pub(crate) fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGAssociateMouseAndMouseCursorPosition(connected: u32) -> i32;
    fn CGWarpMouseCursorPosition(point: CGPoint) -> i32;
    fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
}

/// Posts continuous pixel scrolling with a gesture phase, as a trackpad sends: `dy` on the
/// vertical wheel, `dx` on the horizontal one, `phase` a kCGScrollPhase value
/// ([`PHASE_BEGAN`], [`PHASE_CHANGED`], [`PHASE_ENDED`]), at screen point `at` (global
/// coordinates, top-left origin). Posted to the HID event tap, so apps see it like a real
/// device's.
pub fn post_scroll(dy: i32, dx: i32, phase: i64, at: (f64, f64)) {
    // SAFETY: no source; two wheels as declared; returns a +1 event or null.
    let e = unsafe { CGEventCreateScrollWheelEvent2(ptr::null_mut(), UNIT_PIXEL, 2, dy, dx, 0) };
    if e.is_null() {
        return;
    }
    // SAFETY: e is a valid event this function owns; released after posting.
    unsafe {
        CGEventSetIntegerValueField(e, FIELD_SCROLL_IS_CONTINUOUS, 1);
        CGEventSetIntegerValueField(e, FIELD_SCROLL_PHASE, phase);
        CGEventSetLocation(e, CGPoint { x: at.0, y: at.1 });
        CGEventPost(HID_EVENT_TAP, e);
        CFRelease(e as *const c_void);
    }
}

/// Where the pointer is (global coordinates, top-left origin); (0, 0) if macOS can't say.
pub fn cursor_location() -> (f64, f64) {
    // SAFETY: a null source makes an empty event at the current pointer position (+1).
    let e = unsafe { CGEventCreate(ptr::null_mut()) };
    if e.is_null() {
        return (0.0, 0.0);
    }
    // SAFETY: e is a valid event this function owns.
    let p = unsafe { CGEventGetLocation(e) };
    // SAFETY: balances CGEventCreate.
    unsafe { CFRelease(e as *const c_void) };
    (p.x, p.y)
}

/// Connects or disconnects the pointer from mouse movement. Disconnected, the pointer stays
/// put while the ball moves (scrolling), but devices still report their motion.
pub fn associate_mouse_and_cursor(connected: bool) {
    // SAFETY: plain CG call.
    unsafe { CGAssociateMouseAndMouseCursorPosition(connected as u32) };
}

/// Moves the pointer to (x, y) without posting a mouse event.
pub fn warp_cursor(x: f64, y: f64) {
    // SAFETY: plain CG call.
    unsafe { CGWarpMouseCursorPosition(CGPoint { x, y }) };
}

/// Whether any of mouse buttons 0 to 4 (left, right, middle, back, forward) is down, from
/// any device.
pub fn any_mouse_button_down() -> bool {
    // SAFETY: plain CG calls with a valid state ID.
    (0..5).any(|b| unsafe { CGEventSourceButtonState(COMBINED_SESSION_STATE, b) })
}
