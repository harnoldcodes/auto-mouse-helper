//! The menu bar icon and its menu. Native AppKit rather than wxWidgets: wxWidgets' status
//! item takes a plain bitmap, so the icon couldn't be a template image that follows the menu
//! bar's colour (dark mode, or a light bar over a dark desktop picture), and it rescales the
//! 18-point drawing to the bar's height.
//!
//! The icon: the ball held between up and down chevrons ("Scroll Lock"). Drawn in code, on an
//! 18-point grid, so it stays sharp at every scale.

use std::cell::RefCell;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBezierPath, NSColor, NSCompositingOperation,
    NSGraphicsContext, NSImage, NSLineCapStyle, NSLineJoinStyle, NSMenu, NSMenuDelegate, NSMenuItem,
    NSSquareStatusItemLength, NSStatusBar, NSStatusItem, NSWindingRule,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Badge {
    /// Paused from the menu: a pause mark knocked out of a solid dot.
    Paused,
    /// An app such as Bazecor has the keyboard: a red dot with a pause mark.
    PausedBy,
    /// Permissions missing or a trackball out of reach: an orange dot with an exclamation mark.
    Warning,
    /// No Dygma keyboard on USB: a cross knocked out of a solid dot.
    NoKeyboard,
}

/// What the icon shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Icon {
    /// The ball's ring filled with green: the Auto-Mouse Layer is on.
    pub active: bool,
    /// Drawn faint, under a badge.
    pub dimmed: bool,
    pub badge: Option<Badge>,
}

/// One line of the menu. The menu is built again each time it opens.
pub enum Entry {
    /// Greyed-out text (the status line, the version).
    Label(String),
    /// A command; `id` comes back through the action callback.
    Item {
        title: String,
        id: u32,
        key: &'static str,
        checked: bool,
    },
    Separator,
}

pub struct Ivars {
    build: Box<dyn Fn() -> Vec<Entry>>,
    act: Box<dyn Fn(u32)>,
}

define_class!(
  // SAFETY: NSObject has no subclassing requirements; this class only adds methods.
  #[unsafe(super(NSObject))]
  #[thread_kind = MainThreadOnly]
  #[name = "DAMHStatusMenuTarget"]
  #[ivars = Ivars]
  struct MenuTarget;

  unsafe impl NSObjectProtocol for MenuTarget {}

  unsafe impl NSMenuDelegate for MenuTarget {
    /// The menu is about to open: fill it from the app's current state.
    #[unsafe(method(menuNeedsUpdate:))]
    fn menu_needs_update(&self, menu: &NSMenu) {
      menu.removeAllItems();
      let mtm = self.mtm();
      let entries = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.ivars().build)())).unwrap_or_default();
      for e in entries {
        match e {
          Entry::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
          Entry::Label(text) => {
            // SAFETY: plain NSMenuItem creation with no action.
            let item = unsafe {
              NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&text),
                None,
                &NSString::from_str(""),
              )
            };
            item.setEnabled(false);
            menu.addItem(&item);
          }
          Entry::Item { title, id, key, checked } => {
            // SAFETY: the action is a method of this class, and the target outlives the menu.
            let item = unsafe {
              NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&title),
                Some(sel!(itemClicked:)),
                &NSString::from_str(key),
              )
            };
            // SAFETY: self is a valid target object for the item's action.
            unsafe { item.setTarget(Some(self)) };
            item.setTag(id as isize);
            item.setState(if checked { 1 } else { 0 });
            menu.addItem(&item);
          }
        }
      }
    }
  }

  impl MenuTarget {
    #[unsafe(method(itemClicked:))]
    fn item_clicked(&self, sender: &NSMenuItem) {
      let id = sender.tag() as u32;
      let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.ivars().act)(id)));
    }
  }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker, ivars: Ivars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

pub struct StatusItem {
    item: Retained<NSStatusItem>,
    _menu: Retained<NSMenu>,
    _target: Retained<MenuTarget>,
    shown: RefCell<Option<(Icon, String)>>,
}

impl StatusItem {
    /// Adds the icon to the menu bar. `build` lists the menu's lines each time it opens;
    /// `act` gets the id of the command chosen.
    pub fn new(mtm: MainThreadMarker, build: Box<dyn Fn() -> Vec<Entry>>, act: Box<dyn Fn(u32)>) -> StatusItem {
        let bar = NSStatusBar::systemStatusBar();
        // SAFETY: an AppKit constant.
        // SAFETY: reading an AppKit constant.
        let length = NSSquareStatusItemLength;
        let item = bar.statusItemWithLength(length);
        let target = MenuTarget::new(mtm, Ivars { build, act });
        let menu = NSMenu::new(mtm);
        menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        item.setMenu(Some(&menu));
        StatusItem {
            item,
            _menu: menu,
            _target: target,
            shown: RefCell::new(None),
        }
    }

    /// Shows `icon`, with `text` as its accessibility description and tooltip. Drawn again
    /// only when something changed.
    pub fn set(&self, icon: Icon, text: &str) {
        let key = (icon, text.to_string());
        if self.shown.borrow().as_ref() == Some(&key) {
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else { return };
        if let Some(button) = self.item.button(mtm) {
            let image = image(icon, text);
            button.setImage(Some(&image));
            button.setToolTip(Some(&NSString::from_str(&format!("Dygma Auto-Mouse Helper: {text}"))));
        }
        *self.shown.borrow_mut() = Some(key);
    }
}

impl StatusItem {
    /// Where the icon is on screen (bottom-left origin), for checking it in a screenshot.
    #[allow(dead_code)]
    pub fn screen_frame(&self) -> Option<NSRect> {
        let mtm = MainThreadMarker::new()?;
        Some(self.item.button(mtm)?.window()?.frame())
    }
}

impl Drop for StatusItem {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

fn circle(x: f64, y: f64, r: f64) -> NSRect {
    NSRect::new(NSPoint::new(x - r, y - r), NSSize::new(2.0 * r, 2.0 * r))
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// The app icon's green: its top colour on a dark menu bar, its middle one on a light bar.
fn green() -> Retained<NSColor> {
    // SAFETY: the appearance names are AppKit constants.
    let dark = unsafe {
        let names = NSArray::from_slice(&[NSAppearanceNameDarkAqua, NSAppearanceNameAqua]);
        NSAppearance::currentDrawingAppearance()
            .bestMatchFromAppearancesWithNames(&names)
            .is_some_and(|n| &*n == NSAppearanceNameDarkAqua)
    };
    if dark {
        NSColor::colorWithSRGBRed_green_blue_alpha(0x34 as f64 / 255.0, 0xd3 as f64 / 255.0, 0x99 as f64 / 255.0, 1.0)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(0x10 as f64 / 255.0, 0xb9 as f64 / 255.0, 0x81 as f64 / 255.0, 1.0)
    }
}

/// Draws the icon, as the Swift app did. Without colour the image is a template, so
/// macOS draws it in the menu bar's colour. With colour, the rest is drawn in labelColor,
/// which follows the menu bar too. (A status item ignores a tint colour, so colour has to be
/// in the image.)
pub fn image(icon: Icon, description: &str) -> Retained<NSImage> {
    let template = !icon.active && matches!(icon.badge, None | Some(Badge::Paused) | Some(Badge::NoKeyboard));
    let block = RcBlock::new(move |_dst: NSRect| -> Bool {
        let ink = if template {
            NSColor::blackColor()
        } else {
            NSColor::labelColor()
        };
        NSGraphicsContext::saveGraphicsState_class();
        if icon.badge.is_some() {
            // Leave a gap around the badge so it reads on any menu bar.
            let clip = NSBezierPath::bezierPathWithRect(rect(0.0, 0.0, 18.0, 18.0));
            clip.appendBezierPathWithOvalInRect(circle(14.25, 14.25, 4.85));
            clip.setWindingRule(NSWindingRule::EvenOdd);
            clip.addClip();
        }
        ink.colorWithAlphaComponent(if icon.dimmed { 0.45 } else { 1.0 }).set();
        let chevrons = NSBezierPath::bezierPath();
        chevrons.moveToPoint(NSPoint::new(5.75, 4.5));
        chevrons.lineToPoint(NSPoint::new(9.0, 1.75));
        chevrons.lineToPoint(NSPoint::new(12.25, 4.5));
        chevrons.moveToPoint(NSPoint::new(5.75, 13.5));
        chevrons.lineToPoint(NSPoint::new(9.0, 16.25));
        chevrons.lineToPoint(NSPoint::new(12.25, 13.5));
        chevrons.setLineWidth(1.5);
        chevrons.setLineCapStyle(NSLineCapStyle::Round);
        chevrons.setLineJoinStyle(NSLineJoinStyle::Round);
        chevrons.stroke();
        let ball = NSBezierPath::bezierPathWithOvalInRect(circle(9.0, 9.0, 3.4));
        if icon.active {
            // The ring stays; its inside fills green, as in the app icon.
            green().setFill();
            ball.fill();
        }
        ball.setLineWidth(1.5);
        ball.stroke();
        NSGraphicsContext::restoreGraphicsState_class();

        let Some(badge) = icon.badge else { return Bool::YES };
        let dot = NSBezierPath::bezierPathWithOvalInRect(circle(14.25, 14.25, 3.6));
        let mark = NSBezierPath::bezierPath();
        match badge {
            Badge::Paused | Badge::PausedBy => {
                mark.appendBezierPathWithRoundedRect_xRadius_yRadius(rect(12.75, 12.5, 1.15, 3.5), 0.5, 0.5);
                mark.appendBezierPathWithRoundedRect_xRadius_yRadius(rect(14.6, 12.5, 1.15, 3.5), 0.5, 0.5);
            }
            Badge::Warning => {
                mark.appendBezierPathWithRoundedRect_xRadius_yRadius(rect(13.7, 12.1, 1.1, 2.7), 0.5, 0.5);
                mark.appendBezierPathWithOvalInRect(circle(14.25, 16.0, 0.62));
            }
            Badge::NoKeyboard => {
                // Template: the cross is cleared out of the dot.
                NSColor::blackColor().setFill();
                dot.fill();
                let cross = NSBezierPath::bezierPath();
                cross.moveToPoint(NSPoint::new(12.85, 12.85));
                cross.lineToPoint(NSPoint::new(15.65, 15.65));
                cross.moveToPoint(NSPoint::new(15.65, 12.85));
                cross.lineToPoint(NSPoint::new(12.85, 15.65));
                cross.setLineWidth(1.15);
                cross.setLineCapStyle(NSLineCapStyle::Round);
                if let Some(ctx) = NSGraphicsContext::currentContext() {
                    ctx.setCompositingOperation(NSCompositingOperation::DestinationOut);
                    cross.stroke();
                    ctx.setCompositingOperation(NSCompositingOperation::SourceOver);
                }
                return Bool::YES;
            }
        }
        if badge == Badge::Paused {
            // Template: the mark is cut out of the dot.
            dot.appendBezierPath(&mark);
            dot.setWindingRule(NSWindingRule::EvenOdd);
            NSColor::blackColor().setFill();
            dot.fill();
        } else {
            let fill = if badge == Badge::PausedBy {
                NSColor::systemRedColor()
            } else {
                NSColor::systemOrangeColor()
            };
            fill.setFill();
            dot.fill();
            NSColor::whiteColor().setFill();
            mark.fill();
        }
        Bool::YES
    });
    let img = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(18.0, 18.0), true, &block);
    img.setTemplate(template);
    img.setAccessibilityDescription(Some(&NSString::from_str(description)));
    img
}
