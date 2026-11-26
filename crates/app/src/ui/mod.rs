//! The settings window (wxDragon).
pub mod key_picker;
pub mod kit;
pub mod layer;
pub mod switch;
pub mod widgets;
pub mod window;
pub mod zsa_layers;

pub use window::SettingsWindow;

/// Draws a top-level window's content (without its title bar) into a PNG at `path`, at 2x
/// whatever the screen, without a screen capture: the window can be covered, tiled or off
/// screen. For the screenshots and tests; returns false if AppKit couldn't draw it.
pub fn snapshot(w: &impl wxdragon::prelude::WxWidget, path: &std::path::Path) -> bool {
    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSDictionary, NSRect, NSString};
    let view = w.get_handle() as *mut AnyObject;
    if view.is_null() {
        return false;
    }
    // SAFETY: the handle is the window's NSView; these are documented NSView/NSBitmapImageRep
    // calls on the main thread.
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return false;
        }
        // The frame view (the content view's superview) draws the window's background; the
        // content view alone is transparent. Only the content view's part of it is drawn.
        let inner: *mut AnyObject = msg_send![window, contentView];
        let frame_view: *mut AnyObject = msg_send![inner, superview];
        let (content, bounds): (*mut AnyObject, NSRect) = if frame_view.is_null() {
            (inner, msg_send![inner, bounds])
        } else {
            let b: NSRect = msg_send![inner, bounds];
            (frame_view, msg_send![inner, convertRect: b, toView: frame_view])
        };
        let _: () = msg_send![content, layoutSubtreeIfNeeded];
        // A bitmap at 2x of the area, so the shots are the same on a 1x or a Retina screen.
        let alloc: Allocated<AnyObject> = msg_send![objc2::class!(NSBitmapImageRep), alloc];
        let space = NSString::from_str("NSDeviceRGBColorSpace");
        let rep: Option<Retained<AnyObject>> = msg_send![alloc,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: (bounds.size.width * 2.0).round() as isize,
            pixelsHigh: (bounds.size.height * 2.0).round() as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: &*space,
            bytesPerRow: 0isize,
            bitsPerPixel: 0isize];
        let Some(rep) = rep else { return false };
        let _: () = msg_send![&*rep, setSize: bounds.size];
        let _: () = msg_send![content, cacheDisplayInRect: bounds, toBitmapImageRep: &*rep];
        let props = NSDictionary::<NSString, AnyObject>::new();
        // NSBitmapImageFileTypePNG = 4
        let data: Option<Retained<AnyObject>> = msg_send![&*rep, representationUsingType: 4usize, properties: &*props];
        let Some(data) = data else { return false };
        let p = NSString::from_str(&path.to_string_lossy());
        msg_send![&*data, writeToFile: &*p, atomically: true]
    }
}
