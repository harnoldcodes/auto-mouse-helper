//! An on/off switch: macOS's own NSSwitch, as the Swift app's toggles were, hosted in a wx
//! panel of its size. wx has no switch control, and a checkbox on the left of its label
//! isn't what a settings row on macOS looks like.

use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSSwitch, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use wxdragon::prelude::*;

pub struct Ivars {
    on_change: Box<dyn Fn(bool)>,
}

define_class!(
  // SAFETY: NSObject has no subclassing requirements; this class only adds a method.
  #[unsafe(super(NSObject))]
  #[thread_kind = MainThreadOnly]
  #[name = "DAMHSwitchTarget"]
  #[ivars = Ivars]
  struct Target;

  unsafe impl NSObjectProtocol for Target {}

  impl Target {
    #[unsafe(method(toggled:))]
    fn toggled(&self, sender: &NSSwitch) {
      let on = sender.state() == NSControlStateValueOn;
      let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.ivars().on_change)(on)));
    }
  }
);

impl Target {
    fn new(mtm: MainThreadMarker, on_change: Box<dyn Fn(bool)>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { on_change });
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

struct Native {
    switch: Retained<NSSwitch>,
    // The switch only holds its target weakly.
    _target: Retained<Target>,
}

/// A switch; `panel` goes in a sizer. Clicks call `on_change` with the new state; [`set`]
/// doesn't.
///
/// [`set`]: Switch::set
#[derive(Clone)]
pub struct Switch {
    pub panel: Panel,
    native: Option<Rc<Native>>,
}

impl Switch {
    /// `label` is what VoiceOver reads for it (the row's label).
    pub fn new(parent: &impl WxWidget, label: &str, on_change: impl Fn(bool) + 'static) -> Switch {
        let panel = Panel::builder(parent).build();
        let Some(mtm) = MainThreadMarker::new() else {
            return Switch { panel, native: None };
        };
        let host = panel.get_handle() as *mut AnyObject;
        if host.is_null() {
            return Switch { panel, native: None };
        }
        let switch = NSSwitch::new(mtm);
        switch.setControlSize(NSControlSize::Mini);
        // Its frame has room around the switch it draws, and its alignment insets don't say
        // how much; the panel is only as big as what's drawn, so that lines up with the
        // row's other controls.
        let full = switch.fittingSize();
        switch.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), full));
        let drawn = drawn_rect(&switch).unwrap_or(NSRect::new(NSPoint::new(0.0, 0.0), full));
        // SAFETY: a wx window's handle is its NSView, alive while the panel is.
        let host: &NSView = unsafe { &*(host as *const NSView) };
        // `drawn` is measured from the top; a host that isn't flipped counts from the bottom.
        let y = if host.isFlipped() {
            -drawn.origin.y
        } else {
            -(full.height - drawn.origin.y - drawn.size.height)
        };
        switch.setFrame(NSRect::new(NSPoint::new(-drawn.origin.x, y), full));
        // Let its shadow and focus ring show past the panel's edges.
        host.setClipsToBounds(false);
        switch.setAccessibilityLabel(Some(&NSString::from_str(label)));
        let target = Target::new(mtm, Box::new(on_change));
        // SAFETY: the action is a method of the target's class; the target lives as long as
        // this Switch, which the window keeps as long as the panel.
        unsafe {
            switch.setTarget(Some(&target));
            switch.setAction(Some(sel!(toggled:)));
        }
        host.addSubview(&switch);
        let s = Size::new(drawn.size.width.round() as i32, drawn.size.height.round() as i32);
        panel.set_min_size(s);
        panel.set_size(s);
        Switch {
            panel,
            native: Some(Rc::new(Native {
                switch,
                _target: target,
            })),
        }
    }

    pub fn get(&self) -> bool {
        self.native
            .as_ref()
            .is_some_and(|n| n.switch.state() == NSControlStateValueOn)
    }

    /// Shows `on` (without calling `on_change`).
    pub fn set(&self, on: bool) {
        if let Some(n) = &self.native {
            if self.get() != on {
                n.switch.setState(if on {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
        }
    }
}

thread_local! {
    static DRAWN: std::cell::Cell<Option<NSRect>> = const { std::cell::Cell::new(None) };
}

/// The part of the switch's frame it draws in (from the top left), measured once by drawing
/// one into a bitmap, switched on: then its track is solid (switched off, it's see-through).
/// What's left out is only faint shadow and empty room.
fn drawn_rect(switch: &NSSwitch) -> Option<NSRect> {
    if let Some(r) = DRAWN.with(|d| d.get()) {
        return Some(r);
    }
    let bounds = switch.bounds();
    let rep = switch.bitmapImageRepForCachingDisplayInRect(bounds)?;
    let was = switch.state();
    switch.setState(NSControlStateValueOn);
    switch.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    switch.setState(was);
    let (w, h) = (rep.pixelsWide(), rep.pixelsHigh());
    if w <= 0 || h <= 0 {
        return None;
    }
    let scale = w as f64 / bounds.size.width;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1, -1);
    for y in 0..h {
        for x in 0..w {
            let opaque = rep.colorAtX_y(x, y).is_some_and(|c| c.alphaComponent() > 0.5);
            if opaque {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < x0 {
        return None;
    }
    let r = NSRect::new(
        NSPoint::new(x0 as f64 / scale, y0 as f64 / scale),
        NSSize::new((x1 - x0 + 1) as f64 / scale, (y1 - y0 + 1) as f64 / scale),
    );
    DRAWN.with(|d| d.set(Some(r)));
    Some(r)
}
