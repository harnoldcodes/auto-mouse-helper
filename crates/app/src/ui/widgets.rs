//! Custom pieces of the settings window: the coloured banners, the status pill, and the
//! number rows (slider and exact field).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wxdragon::prelude::*;

use super::kit::*;

/// A rounded, tinted box across the top of the window that explains a problem.
/// The icon on the left, the text column, and the buttons on the right.
pub struct Banner {
    pub panel: Panel,
    pub texts: BoxSizer,
    pub buttons: BoxSizer,
}

impl Banner {
    /// `fill` and `border` are drawn as given (use `faded` for a tint).
    pub fn new(
        parent: &impl WxWidget,
        icon: &str,
        icon_colour: Colour,
        fill: Colour,
        border: Option<Colour>,
    ) -> Banner {
        let panel = Panel::builder(parent).build();
        let p = panel;
        panel.on_paint(move |_| {
            let dc = PaintDC::new(&p);
            let s = p.get_client_size();
            dc.set_brush(fill, BrushStyle::Solid);
            match border {
                Some(b) => dc.set_pen(b, 1, PenStyle::Solid),
                None => dc.set_pen(fill, 0, PenStyle::Transparent),
            }
            dc.draw_rounded_rectangle(0, 0, s.width, s.height, 8.0);
        });
        let row = BoxSizer::builder(Orientation::Horizontal).build();
        let icon_text = Text::new(&panel, icon);
        if let Some(mut f) = icon_text.w.get_font() {
            f.set_point_size(f.get_point_size() + 6);
            icon_text.w.set_font(&f);
        }
        icon_text.colour(icon_colour);
        let texts = BoxSizer::builder(Orientation::Vertical).build();
        let buttons = BoxSizer::builder(Orientation::Vertical).build();
        row.add(&icon_text.w, 0, SizerFlag::Right, 10);
        row.add_sizer(&texts, 1, SizerFlag::Expand, 0);
        row.add_sizer(&buttons, 0, SizerFlag::Left | SizerFlag::AlignCentre, 10);
        let outer = BoxSizer::builder(Orientation::Vertical).build();
        outer.add_sizer(&row, 1, SizerFlag::Expand | SizerFlag::All, 12);
        panel.set_sizer(outer, true);
        Banner { panel, texts, buttons }
    }

    /// A line of text in the banner; bold for the headline.
    pub fn text(&self, s: &str, bold: bool, colour: Option<Colour>) -> Text {
        let t = Text::new(&self.panel, s);
        if bold {
            if let Some(f) = bold_font(&t.w) {
                t.w.set_font(&f);
            }
        }
        if let Some(c) = colour {
            t.colour(c);
        }
        self.texts.add(&t.w, 0, SizerFlag::Bottom | SizerFlag::Expand, 3);
        t
    }

    pub fn button(&self, label: &str) -> Button {
        let b = Button::builder(&self.panel).with_label(label).build();
        self.buttons.add(&b, 0, SizerFlag::Expand | SizerFlag::Bottom, 6);
        b
    }
}

/// The capsule that says what the helper is doing right now. Lit (filled with a colour,
/// white text) while the Auto-Mouse Layer is on.
#[derive(Clone)]
pub struct Pill {
    pub panel: Panel,
    state: Rc<RefCell<(String, Option<Colour>)>>,
}

impl Pill {
    pub fn new(parent: &impl WxWidget) -> Pill {
        let panel = Panel::builder(parent).build();
        let state: Rc<RefCell<(String, Option<Colour>)>> = Rc::new(RefCell::new((String::new(), None)));
        let p = panel;
        let s = state.clone();
        panel.on_paint(move |_| {
            let dc = PaintDC::new(&p);
            let size = p.get_client_size();
            let (text, lit) = &*s.borrow();
            let fill = lit.unwrap_or(faded(grey(), 0.14));
            dc.set_brush(fill, BrushStyle::Solid);
            dc.set_pen(fill, 0, PenStyle::Transparent);
            dc.draw_rounded_rectangle(0, 0, size.width, size.height, size.height as f64 / 2.0);
            if let Some(f) = p.get_font() {
                dc.set_font(&f);
            }
            dc.set_text_foreground(if lit.is_some() {
                Colour::rgb(255, 255, 255)
            } else {
                secondary()
            });
            let (tw, th) = dc.get_text_extent(text);
            dc.draw_text(text, (size.width - tw) / 2, (size.height - th) / 2);
        });
        if let Some(f) = bold_font(&panel) {
            panel.set_font(&f);
        }
        Pill { panel, state }
    }

    /// Returns whether its size changed.
    pub fn set(&self, text: &str, lit: Option<Colour>) -> bool {
        if self.state.borrow().0 == text && self.state.borrow().1 == lit {
            return false;
        }
        let resized = self.state.borrow().0 != text;
        *self.state.borrow_mut() = (text.to_string(), lit);
        if resized {
            let (w, h) = text_extent(&self.panel, text);
            let size = Size::new(w + 24, h + 8);
            self.panel.set_min_size(size);
            self.panel.set_size(size);
        }
        self.panel.refresh(true, None);
        resized
    }
}

/// How big `text` is in `w`'s font.
pub fn text_extent(w: &impl WxWidget, text: &str) -> (i32, i32) {
    let dc = ClientDC::new(w);
    if let Some(f) = w.get_font() {
        dc.set_font(&f);
    }
    dc.get_text_extent(text)
}

/// A number with a slider and an exact field. Values typed outside the range are clamped.
pub struct NumberRow {
    pub slider: Slider,
    pub field: TextCtrl,
    pub title: StaticText,
    step: f64,
    decimals: usize,
    /// What the slider and field show; forgotten after typing, so the field is set again.
    shown: Rc<Cell<Option<f64>>>,
}

impl NumberRow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        page: &Page,
        section: &Section,
        title: &str,
        help: &str,
        range: (f64, f64),
        step: f64,
        unit: &str,
        decimals: usize,
        on_change: impl Fn(f64) + Clone + 'static,
    ) -> NumberRow {
        let parent = &section.boxed;
        let title_text = StaticText::builder(parent).with_label(title).build();
        let field = TextCtrl::builder(parent)
            .with_style(TextCtrlStyle::Right | TextCtrlStyle::ProcessEnter)
            .build();
        field.set_min_size(Size::new(70, -1));
        let unit_text = StaticText::builder(parent).with_label(unit).build();
        unit_text.set_foreground_color(secondary());
        unit_text.set_min_size(Size::new(52, -1));
        let top = BoxSizer::builder(Orientation::Horizontal).build();
        top.add(&title_text, 0, SizerFlag::AlignCenterVertical, 0);
        top.add_stretch_spacer(1);
        top.add(&field, 0, SizerFlag::AlignCenterVertical, 0);
        top.add(&unit_text, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 8);
        let (lo, hi) = ((range.0 / step).round() as i32, (range.1 / step).round() as i32);
        let slider = Slider::builder(parent)
            .with_min_value(lo)
            .with_max_value(hi)
            .with_value(lo)
            .build();
        let help_text = page.help(parent, help, 60);
        let col = BoxSizer::builder(Orientation::Vertical).build();
        col.add_sizer(&top, 0, SizerFlag::Expand, 0);
        col.add(&slider, 0, SizerFlag::Expand | SizerFlag::Top, 4);
        col.add(&help_text.text, 0, SizerFlag::Top, 2);
        section
            .rows
            .add_sizer(&col, 0, SizerFlag::Expand | SizerFlag::Top | SizerFlag::Bottom, 4);

        let clamp = move |v: f64| v.clamp(range.0, range.1);
        let f = on_change.clone();
        slider.on_slider(move |e| {
            // Rounded to the step here: the slider works in steps.
            f(clamp(e.get_value() as f64 * step));
        });
        let shown = Rc::new(Cell::new(None));
        let commit = {
            let f = on_change.clone();
            let shown = shown.clone();
            move || {
                shown.set(None);
                let text = field.get_value().trim().replace(',', ".");
                if let Ok(v) = text.parse::<f64>() {
                    f(clamp(v));
                }
            }
        };
        let c = commit.clone();
        field.on_text_enter(move |_| c());
        let c = commit.clone();
        field.on_kill_focus(move |e| {
            c();
            e.skip(true);
        });
        NumberRow {
            slider,
            field,
            title: title_text,
            step,
            decimals,
            shown,
        }
    }

    pub fn set(&self, v: f64) {
        if self.shown.get() == Some(v) {
            return;
        }
        self.shown.set(Some(v));
        let i = (v / self.step).round() as i32;
        if self.slider.get_value() != i {
            self.slider.set_value(i);
        }
        // Not while the field is being typed in.
        if !self.field.has_focus() {
            self.field.change_value(&format!("{v:.*}", self.decimals));
        }
    }

    pub fn enable(&self, on: bool) {
        enabled(&self.slider, on);
        enabled(&self.field, on);
        enabled(&self.title, on);
    }
}

/// Whether the window is drawn dark: its text colour is light.
pub fn is_dark() -> bool {
    let c = primary();
    (c.r as u32 + c.g as u32 + c.b as u32) / 3 > 128
}

/// The settings window's tabs: a segmented bar of titles over a stack of pages, one shown at
/// a time. (wx's Notebook is AppKit's tab view, whose tab strip draws as a blank bar in the
/// window snapshots that the README's screenshots are made from.)
#[derive(Clone)]
pub struct Book {
    /// Holds the bar and the pages; the pages are its children.
    pub panel: Panel,
    bar: Panel,
    sizer: BoxSizer,
    pages: Rc<RefCell<Vec<Box<dyn WxWidget>>>>,
    selected: Rc<Cell<usize>>,
}

/// Where the bar's segments go across a bar this wide: (x, width) of each.
fn segments(bar: &Panel, titles: &[String], width: i32) -> Vec<(i32, i32)> {
    let widths: Vec<i32> = titles.iter().map(|t| text_extent(bar, t).0 + 28).collect();
    let total: i32 = widths.iter().sum();
    let mut x = ((width - total) / 2).max(0);
    widths
        .into_iter()
        .map(|w| {
            let s = (x, w);
            x += w;
            s
        })
        .collect()
}

impl Book {
    /// `on_change` runs when a click on the bar picks another page.
    pub fn new(parent: &impl WxWidget, titles: &[&str], on_change: impl Fn(usize) + 'static) -> Book {
        let panel = Panel::builder(parent).build();
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        let bar = Panel::builder(&panel).build();
        bar.set_min_size(Size::new(-1, 30));
        sizer.add(&bar, 0, SizerFlag::Expand | SizerFlag::Bottom, 6);
        panel.set_sizer(sizer, true);
        let titles: Rc<Vec<String>> = Rc::new(titles.iter().map(|t| t.to_string()).collect());
        let selected = Rc::new(Cell::new(0usize));
        let book = Book {
            panel,
            bar,
            sizer,
            pages: Rc::new(RefCell::new(Vec::new())),
            selected,
        };

        let (b, t, sel) = (bar, titles.clone(), book.selected.clone());
        bar.on_paint(move |_| {
            let dc = PaintDC::new(&b);
            let size = b.get_client_size();
            if let Some(f) = b.get_font() {
                dc.set_font(&f);
            }
            let segs = segments(&b, &t, size.width);
            let (Some(first), Some(last)) = (segs.first(), segs.last()) else {
                return;
            };
            let (x0, x1) = (first.0, last.0 + last.1);
            let (y, h) = (3, size.height - 6);
            let dark = is_dark();
            // The track, then the chosen segment raised on it, then the lines between the others.
            dc.set_pen(faded(grey(), 0.28), 1, PenStyle::Solid);
            dc.set_brush(faded(grey(), if dark { 0.22 } else { 0.12 }), BrushStyle::Solid);
            dc.draw_rounded_rectangle(x0, y, x1 - x0, h, 7.0);
            let s = sel.get();
            for (i, &(x, w)) in segs.iter().enumerate() {
                if i == s {
                    let fill = if dark {
                        Colour::rgb(0x6a, 0x6a, 0x6e)
                    } else {
                        Colour::rgb(0xff, 0xff, 0xff)
                    };
                    dc.set_pen(faded(grey(), 0.35), 1, PenStyle::Solid);
                    dc.set_brush(fill, BrushStyle::Solid);
                    dc.draw_rounded_rectangle(x + 1, y + 1, w - 2, h - 2, 6.0);
                } else if i > 0 && i != s + 1 {
                    dc.set_pen(faded(grey(), 0.35), 1, PenStyle::Solid);
                    dc.draw_line(x, y + 6, x, y + h - 6);
                }
            }
            dc.set_text_foreground(primary());
            for (i, &(x, w)) in segs.iter().enumerate() {
                let (tw, th) = dc.get_text_extent(&t[i]);
                dc.draw_text(&t[i], x + (w - tw) / 2, y + (h - th) / 2);
            }
        });
        let b = bar;
        bar.on_size(move |e| {
            b.refresh(true, None);
            e.skip(true);
        });
        let (b, t, me) = (bar, titles, book.clone());
        bar.on_mouse_left_down(move |e| {
            if let WindowEventData::MouseButton(m) = &e {
                if let Some(p) = m.get_position() {
                    let segs = segments(&b, &t, b.get_client_size().width);
                    if let Some(i) = segs.iter().position(|&(x, w)| p.x >= x && p.x < x + w) {
                        if i != me.selected() {
                            me.select(i);
                            on_change(i);
                        }
                    }
                }
            }
            e.skip(true);
        });
        book
    }

    /// Adds a page (a child of `panel`), shown only while it's the chosen one.
    pub fn add(&self, page: impl WxWidget + 'static) {
        let first = self.pages.borrow().is_empty();
        self.sizer.add(&page, 1, SizerFlag::Expand, 0);
        page.show(first);
        self.pages.borrow_mut().push(Box::new(page));
    }

    pub fn selected(&self) -> usize {
        self.selected.get()
    }

    /// Shows page `i` (without calling `on_change`).
    pub fn select(&self, i: usize) {
        if i >= self.pages.borrow().len() || i == self.selected.get() {
            return;
        }
        self.selected.set(i);
        for (n, p) in self.pages.borrow().iter().enumerate() {
            p.show(n == i);
        }
        self.panel.layout();
        self.bar.refresh(true, None);
    }
}
