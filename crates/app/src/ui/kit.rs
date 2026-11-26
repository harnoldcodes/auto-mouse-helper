//! Building blocks for the settings window, in the spirit of the Swift app's grouped forms:
//! a scrolling page of titled sections, each a box of rows with help text under it.

use std::cell::RefCell;
use std::rc::Rc;

use wxdragon::prelude::*;

/// Space around a page's content.
pub const MARGIN: i32 = 20;
/// Space above and below each row of a section, as in the Swift app's grouped forms (rows
/// about 37 points apart, a hairline between them).
const CELL_PAD: i32 = 10;
/// Space between a section and the next section's title.
const SECTION_GAP: i32 = 24;
/// How far a section's rows (and its title) are indented from the box's edges.
const INDENT: i32 = 10;

/// The secondary text colour, as macOS draws it.
pub fn secondary() -> Colour {
    SystemSettings::get_colour(SystemColour::GrayText)
}

pub fn orange() -> Colour {
    Colour::rgb(0xff, 0x95, 0x00)
}

pub fn red() -> Colour {
    Colour::rgb(0xff, 0x3b, 0x30)
}

pub fn small_font(w: &impl WxWidget) -> Option<Font> {
    let mut f = w.get_font()?;
    // 10 points next to the 13-point system font, as macOS's footnote style.
    f.set_point_size((f.get_point_size() - 3).max(9));
    Some(f)
}

pub fn bold_font(w: &impl WxWidget) -> Option<Font> {
    let mut f = w.get_font()?;
    f.make_bold();
    Some(f)
}

/// Text that wraps to the width of its page: StaticText only wraps when told a width, so
/// the page tells every one of these again when it is resized.
#[derive(Clone)]
pub struct Wrapping {
    pub text: StaticText,
    /// How much narrower than the page it is (its indent and the box around it).
    pub inset: i32,
    label: Rc<RefCell<String>>,
    /// The page width it was last wrapped to.
    width: Rc<std::cell::Cell<i32>>,
}

impl Wrapping {
    /// Returns whether it changed (the page then needs laying out again).
    pub fn set(&self, s: &str) -> bool {
        if *self.label.borrow() == s {
            return false;
        }
        *self.label.borrow_mut() = s.to_string();
        self.wrap(self.width.get());
        true
    }
    fn wrap(&self, page_width: i32) {
        self.width.set(page_width);
        rewrap(&self.text, &self.label.borrow(), (page_width - self.inset).max(120));
    }
}

/// A page of the settings window: a vertically scrolling list of sections.
pub struct Page {
    pub window: ScrolledWindow,
    pub sizer: BoxSizer,
    wrapping: Rc<RefCell<Vec<Wrapping>>>,
    /// Each section's rows, to keep the lines between them in step with what's shown.
    sections: Rc<RefCell<Vec<Cells>>>,
    /// Space around the page's content.
    margin: i32,
}

impl Page {
    pub fn new(parent: &impl WxWidget) -> Page {
        Page::with_margin(parent, MARGIN)
    }

    /// A page with `margin` around its content, for one inside a panel that has its own.
    pub fn with_margin(parent: &impl WxWidget, margin: i32) -> Page {
        let window = ScrolledWindow::builder(parent).build();
        window.set_scroll_rate(0, 10);
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        let wrapping: Rc<RefCell<Vec<Wrapping>>> = Rc::new(RefCell::new(Vec::new()));
        let w = wrapping.clone();
        let win = window;
        let fixing = Rc::new(std::cell::Cell::new(false));
        window.on_size(move |e| {
            let width = win.get_client_size().width;
            for t in w.borrow().iter() {
                t.wrap(width);
            }
            win.layout();
            e.skip(true);
            // The scroll bar can come or go after wx has fitted the scroll area to the page, which
            // leaves the content as wide as the page was without (or with) it. Fit it once more.
            if !fixing.get() {
                let (win, w, fixing) = (win, w.clone(), fixing.clone());
                crate::mainq::defer(move || {
                    if win.get_virtual_size().width != win.get_client_size().width {
                        fixing.set(true);
                        fit(&win, &w.borrow());
                        fixing.set(false);
                    }
                });
            }
        });
        let outer = BoxSizer::builder(Orientation::Vertical).build();
        outer.add_sizer(&sizer, 1, SizerFlag::Expand | SizerFlag::All, margin);
        window.set_sizer(outer, true);
        Page {
            window,
            sizer,
            wrapping,
            sections: Rc::new(RefCell::new(Vec::new())),
            margin,
        }
    }

    /// Wrapping text on this page, `inset` narrower than the page.
    pub fn wrapping(&self, parent: &impl WxWidget, text: &str, inset: i32) -> Wrapping {
        let t = StaticText::builder(parent).with_label(text).build();
        let w = Wrapping {
            text: t,
            inset: inset + 2 * self.margin,
            label: Rc::new(RefCell::new(text.to_string())),
            width: Rc::new(std::cell::Cell::new(0)),
        };
        // Until the page knows its width, one long line would make the page that wide, and
        // everything pushed to the right of a row would be cut off.
        w.wrap(self.window.get_client_size().width.max(480));
        self.wrapping.borrow_mut().push(w.clone());
        w
    }

    /// Small grey wrapping text, as under a section or a row.
    pub fn help(&self, parent: &impl WxWidget, text: &str, inset: i32) -> Wrapping {
        let w = self.wrapping(parent, text, inset);
        if let Some(f) = small_font(&w.text) {
            w.text.set_font(&f);
        }
        w.text.set_foreground_color(secondary());
        w
    }

    /// A section added to the page: a bold title over a box of rows.
    pub fn section(&self, title: &str) -> Section {
        if !self.sections.borrow().is_empty() {
            self.sizer.add_spacer(SECTION_GAP);
        }
        if !title.is_empty() {
            let t = StaticText::builder(&self.window).with_label(title).build();
            if let Some(f) = bold_font(&t) {
                t.set_font(&f);
            }
            self.sizer.add(&t, 0, SizerFlag::Left | SizerFlag::Bottom, INDENT);
        }
        // A rounded, tinted card, painted rather than a system box, whose own margins would
        // push the rows down and in. The tint is picked when it's drawn, so it follows the
        // appearance.
        let boxed = Panel::builder(&self.window).build();
        let b = boxed;
        boxed.on_paint(move |_| {
            let dc = PaintDC::new(&b);
            let size = b.get_client_size();
            let fill = if super::widgets::is_dark() {
                Colour::rgb(0x31, 0x31, 0x31)
            } else {
                Colour::rgb(0xf8, 0xf8, 0xf8)
            };
            dc.set_brush(fill, BrushStyle::Solid);
            dc.set_pen(fill, 0, PenStyle::Transparent);
            dc.draw_rounded_rectangle(0, 0, size.width, size.height, 10.0);
        });
        boxed.on_size(move |e| {
            b.refresh(true, None);
            e.skip(true);
        });
        let rows = BoxSizer::builder(Orientation::Vertical).build();
        let outer = BoxSizer::builder(Orientation::Vertical).build();
        outer.add_sizer(&rows, 1, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right, INDENT);
        outer.add_spacer(2);
        boxed.set_sizer(outer, true);
        self.sizer.add(&boxed, 0, SizerFlag::Expand, 0);
        let cells = Rc::new(RefCell::new(Vec::new()));
        self.sections.borrow_mut().push(cells.clone());
        Section { boxed, rows, cells }
    }

    /// A paragraph at the top of the page, above the sections.
    pub fn intro(&self, text: &str) -> Wrapping {
        let w = self.wrapping(&self.window, text, 2 * INDENT);
        self.sizer.add(&w.text, 0, SizerFlag::Left | SizerFlag::Right, INDENT);
        self.sizer.add_spacer(SECTION_GAP - INDENT);
        w
    }

    /// Help text under the last section.
    pub fn footer(&self, text: &str) -> Wrapping {
        let w = self.help(&self.window, text, 2 * INDENT);
        self.sizer
            .add(&w.text, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, INDENT);
        w
    }

    /// Lays the page out again after rows were shown, hidden or changed.
    pub fn relayout(&self) {
        for cells in self.sections.borrow().iter() {
            sync_lines(&cells.borrow());
        }
        fit(&self.window, &self.wrapping.borrow());
    }
}

/// Wraps a page's text to its width and fits its scroll area to the content.
fn fit(window: &ScrolledWindow, wrapping: &[Wrapping]) {
    {
        let width = window.get_client_size().width;
        for t in wrapping {
            t.wrap(width);
        }
        // Layout keeps a scrolled window's scroll area as it was; wx fits it to the content on
        // a size event (FitInside isn't exposed), so give it one, ending at the same size.
        let size = window.get_size();
        if size.width > 0 && size.height > 1 {
            window.set_size(Size::new(size.width, size.height - 1));
            window.set_size(size);
            // That can leave the scroll area as wide as the page without its scroll bar, so the
            // right edge would be under the bar: keep its height, and let its width follow the
            // page (no units across).
            let height = window.get_virtual_size().height;
            let (_, y) = window.get_view_start();
            window.set_scrollbars(wxdragon::widgets::scrolled_window::ScrollBarConfig {
                pixels_per_unit_x: 0,
                pixels_per_unit_y: 10,
                no_units_x: 0,
                no_units_y: (height + 9) / 10,
                x_pos: 0,
                y_pos: y,
                no_refresh: false,
            });
        }
        window.layout();
    }
}

/// A section's rows, shared with its page.
type Cells = Rc<RefCell<Vec<Cell>>>;

/// One row of a section, with the line above it (none above the first).
struct Cell {
    line: Option<StaticLine>,
    /// Shown while the row is (None: always).
    probe: Option<Box<dyn WxWidget>>,
    sizer: BoxSizer,
}

/// A line above each shown row except the first shown.
fn sync_lines(cells: &[Cell]) {
    let mut any_before = false;
    for c in cells {
        let visible = c.probe.as_ref().is_none_or(|p| p.is_shown());
        if let Some(l) = &c.line {
            shown(l, visible && any_before);
        }
        any_before |= visible;
    }
}

/// A box of rows under a title. Controls in it are children of `boxed`. Each row sits in a
/// cell of its own, with a hairline between cells; help text is attached to the row above.
#[derive(Clone)]
pub struct Section {
    pub boxed: Panel,
    pub rows: BoxSizer,
    cells: Cells,
}

impl Section {
    /// Starts a row, shown while `probe` is.
    fn cell(&self, probe: Option<Box<dyn WxWidget>>) -> BoxSizer {
        let mut cells = self.cells.borrow_mut();
        let line = (!cells.is_empty()).then(|| {
            let l = StaticLine::builder(&self.boxed).build();
            self.rows.add(&l, 0, SizerFlag::Expand, 0);
            l
        });
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        self.rows.add_sizer(
            &sizer,
            0,
            SizerFlag::Expand | SizerFlag::Top | SizerFlag::Bottom,
            CELL_PAD,
        );
        cells.push(Cell { line, probe, sizer });
        sizer
    }

    /// A row: a label on the left, then `right` (a sizer of controls) pushed to the right.
    pub fn row(&self, label: &str, right: &BoxSizer) -> (BoxSizer, StaticText) {
        let row = BoxSizer::builder(Orientation::Horizontal).build();
        let l = StaticText::builder(&self.boxed).with_label(label).build();
        row.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
        row.add_stretch_spacer(1);
        row.add_sizer(right, 0, SizerFlag::AlignCenterVertical, 0);
        self.cell(Some(Box::new(l))).add_sizer(&row, 0, SizerFlag::Expand, 0);
        (row, l)
    }

    /// A row with a label on the left and a switch on the right, as macOS settings have.
    pub fn switch(&self, label: &str, on_change: impl Fn(bool) + 'static) -> super::switch::Switch {
        let sw = super::switch::Switch::new(&self.boxed, label, on_change);
        let right = BoxSizer::builder(Orientation::Horizontal).build();
        right.add(&sw.panel, 0, SizerFlag::AlignCenterVertical, 0);
        self.row(label, &right);
        sw
    }

    /// A row of its own (hidden with `w`).
    pub fn add(&self, w: &(impl WxWidget + Clone + 'static)) {
        self.cell(Some(Box::new(w.clone()))).add(w, 0, SizerFlag::Expand, 0);
    }

    /// A row of its own, always shown.
    pub fn add_sizer(&self, s: &BoxSizer) {
        self.cell(None).add_sizer(s, 0, SizerFlag::Expand, 0);
    }

    /// A row whose controls are in `s`, shown while `probe` is.
    pub fn add_sizer_with(&self, s: &BoxSizer, probe: &(impl WxWidget + Clone + 'static)) {
        self.cell(Some(Box::new(probe.clone())))
            .add_sizer(s, 0, SizerFlag::Expand, 0);
    }

    /// Text (help, a status) under the row above, in the same cell.
    pub fn attach(&self, w: &impl WxWidget) {
        let last = self.cells.borrow().last().map(|c| c.sizer);
        match last {
            Some(s) => {
                s.add(w, 0, SizerFlag::Expand | SizerFlag::Top, 4);
            }
            None => {
                self.cell(None).add(w, 0, SizerFlag::Expand, 0);
            }
        }
    }
}

/// A horizontal sizer holding the widgets given, `gap` apart, centred vertically.
#[macro_export]
macro_rules! hbox {
  ($gap:expr; $first:expr $(, $rest:expr)* $(,)?) => {{
    use wxdragon::prelude::*;
    let s = BoxSizer::builder(Orientation::Horizontal).build();
    s.add($first, 0, SizerFlag::AlignCenterVertical, 0);
    $( s.add($rest, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, $gap); )*
    s
  }};
}

/// Sets `label` and wraps it to `width`. wx's Wrap does nothing when asked for the width it
/// last wrapped to, even after the label was set again (so the new label would stay one long
/// line, and widen the page to fit); wrapping to -1 (no wrapping) first makes it start over.
pub fn rewrap(t: &StaticText, label: &str, width: i32) {
    t.set_label(label);
    t.wrap(-1);
    t.wrap(width);
}

/// A label that is only touched when what it shows changes, so refreshing the window many
/// times a second costs nothing and doesn't flicker.
#[derive(Clone)]
pub struct Text {
    pub w: StaticText,
    label: Rc<RefCell<String>>,
    colour: Rc<std::cell::Cell<Option<Colour>>>,
}

impl Text {
    pub fn new(parent: &impl WxWidget, s: &str) -> Text {
        let w = StaticText::builder(parent).with_label(s).build();
        Text {
            w,
            label: Rc::new(RefCell::new(s.to_string())),
            colour: Rc::new(std::cell::Cell::new(None)),
        }
    }
    pub fn small(parent: &impl WxWidget, s: &str) -> Text {
        let t = Text::new(parent, s);
        if let Some(f) = small_font(&t.w) {
            t.w.set_font(&f);
        }
        t
    }
    /// Returns whether it changed (the page then needs laying out again).
    pub fn set(&self, s: &str) -> bool {
        if *self.label.borrow() == s {
            return false;
        }
        *self.label.borrow_mut() = s.to_string();
        self.w.set_label(s);
        true
    }
    /// Wraps it to `width`.
    pub fn wrap(&self, width: i32) {
        rewrap(&self.w, &self.label.borrow(), width);
    }
    pub fn colour(&self, c: Colour) {
        if self.colour.get() != Some(c) {
            self.colour.set(Some(c));
            self.w.set_foreground_color(c);
            self.w.refresh(true, None);
        }
    }
}

/// Shows or hides `w`; returns whether that changed.
pub fn shown(w: &dyn WxWidget, on: bool) -> bool {
    if w.is_shown() == on {
        return false;
    }
    w.show(on);
    true
}

/// Enables or disables `w` when that changes.
pub fn enabled(w: &dyn WxWidget, on: bool) {
    if w.is_enabled() != on {
        w.enable(on);
    }
}

pub fn button_label(b: &Button, s: &str) {
    if b.get_label() != s {
        b.set_label(s);
    }
}

/// macOS's accent colour (System Settings > Appearance).
pub fn accent() -> Colour {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    // SAFETY: class methods and component getters on NSColor; main thread.
    unsafe {
        let (Some(color_cls), Some(space_cls)) = (AnyClass::get(c"NSColor"), AnyClass::get(c"NSColorSpace")) else {
            return Colour::rgb(0x0a, 0x84, 0xff);
        };
        let c: Retained<AnyObject> = msg_send![color_cls, controlAccentColor];
        let space: Retained<AnyObject> = msg_send![space_cls, sRGBColorSpace];
        let Some(rgb): Option<Retained<AnyObject>> = msg_send![&*c, colorUsingColorSpace: &*space] else {
            return Colour::rgb(0x0a, 0x84, 0xff);
        };
        let r: f64 = msg_send![&*rgb, redComponent];
        let g: f64 = msg_send![&*rgb, greenComponent];
        let b: f64 = msg_send![&*rgb, blueComponent];
        Colour::rgb(
            (r * 255.0).round() as u8,
            (g * 255.0).round() as u8,
            (b * 255.0).round() as u8,
        )
    }
}

pub fn green() -> Colour {
    Colour::rgb(0x34, 0xc7, 0x59)
}

/// The primary text colour.
pub fn primary() -> Colour {
    SystemSettings::get_colour(SystemColour::WindowText)
}

/// `c` at `alpha` (0 to 1).
pub fn faded(c: Colour, alpha: f64) -> Colour {
    Colour::new(c.r, c.g, c.b, (alpha * 255.0).round() as u8)
}

/// A neutral grey that reads in both light and dark mode, for tints.
pub fn grey() -> Colour {
    Colour::rgb(0x80, 0x80, 0x86)
}
