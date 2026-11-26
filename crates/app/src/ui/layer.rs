//! The Auto-Mouse Layer tab (the Defy's keymap, drawn, with mouse clicks and scroll keys to
//! put on it), and the banner that asks to write a scroll key change to the keyboard.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use helper_core::config::{KeyboardMaker, ScrollKeyRole};
use helper_core::keyboard_model::FocusStatus;
use helper_core::keymap::{self, KeyKind, KeyLabel};
use helper_core::keys::key_name;
use wxdragon::prelude::*;

use super::kit::*;
use super::widgets::*;
use crate::app::{act, App};
use crate::engine::ScrollState;
use crate::hbox;

// MARK: - Keyboard drawing

/// What the drawing shows.
#[derive(Clone, PartialEq, Default)]
struct Drawn {
    labels: Vec<KeyLabel>,
    pending: BTreeSet<usize>,
    selected: Option<usize>,
    editable: bool,
    /// Lit while the Auto-Mouse Layer is on (orange during Toggle Scroll).
    glow: Option<Colour>,
}

/// One layer of the Defy, drawn to scale. Keys with unsaved edits are outlined in orange.
#[derive(Clone)]
pub struct KeyboardView {
    pub panel: Panel,
    state: Rc<RefCell<Drawn>>,
    hovered: Rc<Cell<Option<usize>>>,
}

/// Where the drawing goes in a panel this size: its scale (points per key unit) and origin.
fn fit(size: Size) -> (f64, f64, f64) {
    let pad = 12.0;
    let w = size.width as f64 - 2.0 * pad;
    let h = size.height as f64 - 2.0 * pad;
    let s = (w / keymap::WIDTH).min(h / keymap::HEIGHT).max(1.0);
    let x0 = pad + (w - s * keymap::WIDTH) / 2.0;
    (s, x0, pad)
}

/// The key under a point, if any.
fn key_at(size: Size, x: f64, y: f64) -> Option<usize> {
    let (s, x0, y0) = fit(size);
    for (&i, g) in keymap::geometry() {
        let (cx, cy) = (x0 + g.x * s, y0 + g.y * s);
        // Into the key's own (unrotated) frame.
        let t = -g.rotation.to_radians();
        let (dx, dy) = (x - cx, y - cy);
        let (u, v) = (dx * t.cos() - dy * t.sin(), dx * t.sin() + dy * t.cos());
        if u.abs() <= g.w * s / 2.0 && v.abs() <= g.h * s / 2.0 {
            return Some(i);
        }
    }
    None
}

impl KeyboardView {
    pub fn new(parent: &impl WxWidget, on_click: impl Fn(usize) + 'static) -> KeyboardView {
        let panel = Panel::builder(parent).build();
        panel.set_min_size(Size::new(400, 200));
        let state: Rc<RefCell<Drawn>> = Rc::new(RefCell::new(Drawn::default()));
        let hovered = Rc::new(Cell::new(None));
        let p = panel;
        let st = state.clone();
        panel.on_paint(move |_| {
            let dc = PaintDC::new(&p);
            draw(&dc, p.get_client_size(), &st.borrow(), &p);
        });
        let p = panel;
        let st = state.clone();
        panel.on_mouse_left_down(move |e| {
            if let Some(pt) = mouse_position(&e) {
                if let Some(i) = key_at(p.get_client_size(), pt.x as f64, pt.y as f64) {
                    if st.borrow().editable {
                        on_click(i);
                    }
                }
            }
            e.skip(true);
        });
        let p = panel;
        let st = state.clone();
        let h = hovered.clone();
        panel.on_mouse_motion(move |e| {
            if let Some(pt) = mouse_position(&e) {
                let k = key_at(p.get_client_size(), pt.x as f64, pt.y as f64);
                if k != h.get() {
                    h.set(k);
                    let tip = k
                        .and_then(|i| st.borrow().labels.get(i).map(|l| format!("Key {i}: {}", l.desc)))
                        .unwrap_or_default();
                    p.set_tooltip(&tip);
                }
            }
            e.skip(true);
        });
        let p = panel;
        panel.on_size(move |e| {
            p.refresh(true, None);
            e.skip(true);
        });
        KeyboardView { panel, state, hovered }
    }

    fn set(&self, d: Drawn) {
        if *self.state.borrow() != d {
            *self.state.borrow_mut() = d;
            self.hovered.set(None);
            self.panel.refresh(true, None);
        }
    }
}

fn mouse_position(e: &WindowEventData) -> Option<Point> {
    match e {
        WindowEventData::MouseButton(m) => m.get_position(),
        WindowEventData::MouseMotion(m) => m.get_position(),
        _ => None,
    }
}

fn kind_fill(kind: KeyKind) -> Colour {
    let purple = Colour::rgb(0xaf, 0x52, 0xde);
    let teal = Colour::rgb(0x30, 0xb0, 0xc7);
    let indigo = Colour::rgb(0x58, 0x56, 0xd6);
    match kind {
        KeyKind::None => faded(grey(), 0.05),
        KeyKind::Transparent => faded(grey(), 0.08),
        KeyKind::Mouse => faded(accent(), 0.28),
        KeyKind::Layer => faded(purple, 0.22),
        KeyKind::Superkey => faded(teal, 0.22),
        KeyKind::Dual => faded(indigo, 0.2),
        KeyKind::Mod => faded(grey(), 0.22),
        KeyKind::Plain | KeyKind::Other => faded(grey(), 0.16),
    }
}

fn font_of(w: &impl WxWidget, size: f64, bold: bool) -> Option<Font> {
    let mut f = w.get_font()?;
    f.set_point_size(size.round().max(6.0) as i32);
    if bold {
        f.make_bold();
    }
    Some(f)
}

fn draw(dc: &PaintDC, size: Size, d: &Drawn, w: &Panel) {
    // The frame around the drawing, lit while the layer is on.
    let frame_fill = d.glow.map(|g| faded(g, 0.12)).unwrap_or(Colour::new(0, 0, 0, 0));
    dc.set_brush(frame_fill, BrushStyle::Solid);
    match d.glow {
        Some(g) => dc.set_pen(g, 3, PenStyle::Solid),
        None => dc.set_pen(faded(grey(), 0.2), 1, PenStyle::Solid),
    }
    dc.draw_rounded_rectangle(1, 1, size.width - 2, size.height - 2, 14.0);

    let (s, x0, y0) = fit(size);
    for (&i, g) in keymap::geometry() {
        let label = d.labels.get(i).cloned().unwrap_or_else(|| KeyLabel {
            main: String::new(),
            top: String::new(),
            sub: String::new(),
            kind: KeyKind::None,
            desc: String::new(),
        });
        let selected = d.editable && d.selected == Some(i);
        let pending = d.pending.contains(&i);
        let (cx, cy) = (x0 + g.x * s, y0 + g.y * s);
        let (hw, hh) = (g.w * s / 2.0, g.h * s / 2.0);
        let fill = kind_fill(label.kind);
        dc.set_brush(fill, BrushStyle::Solid);
        let line = if selected || pending {
            (2.0f64).max(s * 0.06).round() as i32
        } else {
            1
        };
        let stroke = if selected {
            accent()
        } else if pending {
            orange()
        } else {
            faded(grey(), 0.3)
        };
        dc.set_pen(stroke, line, PenStyle::Solid);
        let t = g.rotation.to_radians();
        if g.rotation.abs() < 0.01 {
            dc.draw_rounded_rectangle(
                (cx - hw).round() as i32,
                (cy - hh).round() as i32,
                (2.0 * hw).round() as i32,
                (2.0 * hh).round() as i32,
                s * 0.14,
            );
        } else {
            // Rotated keys as polygons (the DC can't rotate a rounded rectangle).
            let corners = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
            let pts: Vec<wxdragon::dc::Point> = corners
                .iter()
                .map(|&(u, v)| {
                    let (x, y) = (cx + u * t.cos() - v * t.sin(), cy + u * t.sin() + v * t.cos());
                    wxdragon::dc::Point::new(x.round() as i32, y.round() as i32)
                })
                .collect::<Vec<_>>();
            dc.draw_polygon(&pts, 0, 0, wxdragon::dc::PolygonFillMode::OddEven);
        }

        // The labels: a small line above, the main one, a small line below.
        let dim = matches!(label.kind, KeyKind::Transparent | KeyKind::None);
        let main_size = s * if label.main.chars().count() > 4 { 0.2 } else { 0.28 };
        let mut lines: Vec<(&str, f64, bool, Colour)> = Vec::new();
        if !label.top.is_empty() {
            lines.push((&label.top, s * 0.15, false, secondary()));
        }
        lines.push((&label.main, main_size, true, if dim { secondary() } else { primary() }));
        if !label.sub.is_empty() {
            lines.push((&label.sub, s * 0.15, false, secondary()));
        }
        let mut measured = Vec::new();
        let mut total = 0;
        for (text, size, bold, colour) in &lines {
            if let Some(f) = font_of(w, *size, *bold) {
                dc.set_font(&f);
            }
            let (mut tw, th) = dc.get_text_extent(text);
            // Too long for the key: shrink it (the Swift app scales down to half).
            let room = (2.0 * hw - s * 0.08) as i32;
            let mut sz = *size;
            while tw > room && sz > size * 0.5 {
                sz *= 0.9;
                if let Some(f) = font_of(w, sz, *bold) {
                    dc.set_font(&f);
                }
                tw = dc.get_text_extent(text).0;
            }
            let th2 = dc.get_text_extent(text).1.min(th);
            measured.push((text.to_string(), sz, *bold, *colour, tw, th2));
            total += th2;
        }
        let mut y = -(total as f64) / 2.0;
        for (text, sz, bold, colour, tw, th) in measured {
            if let Some(f) = font_of(w, sz, bold) {
                dc.set_font(&f);
            }
            dc.set_text_foreground(colour);
            let (u, v) = (-(tw as f64) / 2.0, y);
            let (x, yy) = (cx + u * t.cos() - v * t.sin(), cy + u * t.sin() + v * t.cos());
            if g.rotation.abs() < 0.01 {
                dc.draw_text(&text, x.round() as i32, yy.round() as i32);
            } else {
                dc.draw_rotated_text(&text, x.round() as i32, yy.round() as i32, -g.rotation);
            }
            y += th as f64;
        }
    }
}

// MARK: - The tab

/// The Layer tab's opening paragraphs: the lead (bold), what goes on the layer, and where the
/// keymap comes from.
fn intro(zsa: bool) -> (&'static str, &'static str, &'static str) {
    if zsa {
        (
            "The Auto-Mouse Layer is the layer your keyboard switches to while you use the trackball:",
            "when you move the ball, or while you hold a scroll key. Put your mouse clicks on it, so they're under your \
             fingers whenever the ball is in use: left, right and middle click, back (mouse 4) and forward (mouse 5). \
             Give the layer its own LED colours in Oryx, and the keyboard's lights show at a glance when it's on.",
            "The helper switches a ZSA keyboard's layers through Oryx's protocol, the connection Keymapp uses. It can't \
             read the keymap that way: build the layer in Oryx, flash it, and choose its number below.",
        )
    } else {
        (
            "The Auto-Mouse Layer is the layer your Defy switches to while you use the trackball:",
            "when you move the ball, or while you hold a scroll key. Put your mouse clicks on it, so they're under your \
             fingers whenever the ball is in use: left, right and middle click, back (mouse 4) and forward (mouse 5). \
             Give the layer its own LED colours in Bazecor, and the keyboard's lights show at a glance when it's on.",
            "What you see here is your Defy's keymap as it is now, read straight from its Neuron. The helper reads and \
             writes it with Focus, the same connection Bazecor uses, so what you write here is saved on the keyboard \
             itself and shows in Bazecor too. Keep Bazecor closed while you use this tab: only one app can use the \
             connection at a time.",
        )
    }
}

/// What keyboard.dragScrollLayers does, under its field.
const DRAG_SCROLL_HELP: &str = "While the keyboard is on one of these layers, the trackballs scroll. List the \
                                layers Oryx has as the Navigator's Drag Scroll layers, separated by commas.";

/// Layer numbers from a field: every whole number from 0 to 31 in it, in order, once each.
fn parse_layers(text: &str) -> Vec<i32> {
    let mut layers: Vec<i32> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse::<i32>().ok())
        .filter(|n| (0..=31).contains(n))
        .collect();
    layers.sort_unstable();
    layers.dedup();
    layers
}

/// The Layer tab's hint before a Dygma keyboard's keymap is read.
const DYGMA_HOW: &str =
    "Read Keyboard shows the keyboard's layers here. The Defy has to be connected by USB, with Bazecor closed.";
/// The Layer tab's hint for a ZSA keyboard, whose keymap can't be read over Oryx's protocol.
const ZSA_HOW: &str = "Set up the Auto-Mouse Layer in Oryx, then choose its number here, counting from 0 (the \
                       base layer is 0).";

pub struct LayerTab {
    pub panel: Panel,
    intro: Vec<Text>,
    layer_choice: Choice,
    layer_titles: RefCell<Vec<String>>,
    is_layer: Text,
    use_layer: Button,
    message: Text,
    read: Button,
    view: KeyboardView,
    editor_holder: BoxSizer,
    editor: RefCell<Option<(Panel, EditorKey)>>,
    hint: Text,
    pending_row: Panel,
    pending_text: Text,
    write: Button,
    not_read: Panel,
    not_read_message: Text,
    /// The intro's three paragraphs, which name the keyboard's maker and its app.
    intro_texts: [Text; 3],
    how: Text,
    spin_label: Text,
    layer_spin: SpinCtrl,
    /// ZSA only: keyboard.dragScrollLayers, and what it does.
    drag_row: Panel,
    drag_field: TextCtrl,
    /// The not-read panel is set up for a ZSA keyboard (None: not set up yet).
    for_zsa: Cell<Option<bool>>,
    /// The layer shown (None: the Auto-Mouse Layer) and the key clicked in it.
    view_layer: Rc<Cell<Option<usize>>>,
    selected: Rc<Cell<Option<usize>>>,
    loaded_view: Cell<Option<bool>>,
}

/// What the key editor was built for.
#[derive(Clone, PartialEq)]
struct EditorKey {
    layer: usize,
    key: usize,
    current: i32,
    original: i32,
    scroll: Vec<(ScrollKeyRole, i32)>,
    desc: String,
    was: Option<String>,
}

impl LayerTab {
    pub fn new(nb: &Panel) -> LayerTab {
        let panel = Panel::builder(nb).build();
        let v = BoxSizer::builder(Orientation::Vertical).build();

        let (lead_text, rest_text, second_text) = intro(false);
        let lead = Text::new(&panel, lead_text);
        if let Some(f) = bold_font(&lead.w) {
            lead.w.set_font(&f);
        }
        let rest = Text::new(&panel, rest_text);
        let second = Text::new(&panel, second_text);
        second.colour(secondary());
        v.add(&lead.w, 0, SizerFlag::Bottom, 2);
        v.add(&rest.w, 0, SizerFlag::Bottom, 8);
        v.add(&second.w, 0, SizerFlag::Bottom, 2);

        let view_layer: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        let selected: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));

        // The toolbar: which layer, whether it's the Auto-Mouse Layer, and Read.
        let layer_choice = Choice::builder(&panel).build();
        layer_choice.set_min_size(Size::new(320, -1));
        let (vl, sel) = (view_layer.clone(), selected.clone());
        layer_choice.on_selection_changed(move |e| {
            if let Some(i) = e.get_selection() {
                vl.set(Some(i as usize));
                sel.set(None);
                act(|_| ());
            }
        });
        let is_layer = Text::new(&panel, "The Auto-Mouse Layer");
        is_layer.colour(accent());
        let use_layer = Button::builder(&panel)
            .with_label("Use as the Auto-Mouse Layer")
            .build();
        let vl = view_layer.clone();
        use_layer.on_click(move |_| {
            if let Some(l) = vl.get() {
                vl.set(None);
                act(move |a| a.edit(|c| c.auto_mouse_layer = l as i32));
            }
        });
        let message = Text::small(&panel, "");
        let read = Button::builder(&panel).with_label("Read Keyboard").build();
        read.on_click(|_| act(|a| a.read_keyboard()));
        let bar = hbox!(10; &layer_choice, &is_layer.w, &use_layer);
        bar.add_stretch_spacer(1);
        bar.add(&message.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, 10);
        bar.add(&read, 0, SizerFlag::AlignCenterVertical, 0);
        v.add_sizer(&bar, 0, SizerFlag::Expand | SizerFlag::Bottom | SizerFlag::Top, 6);

        // The drawing, or what to do when the keymap hasn't been read.
        let sel = selected.clone();
        let view = KeyboardView::new(&panel, move |i| {
            sel.set(if sel.get() == Some(i) { None } else { Some(i) });
            act(|_| ());
        });
        v.add(&view.panel, 1, SizerFlag::Expand | SizerFlag::Bottom, 8);

        let not_read = Panel::builder(&panel).build();
        let nv = BoxSizer::builder(Orientation::Vertical).build();
        let not_read_message = Text::new(&not_read, "");
        let how = Text::new(&not_read, DYGMA_HOW);
        how.colour(secondary());
        let spin_label = Text::new(&not_read, "Auto-Mouse Layer: Bazecor layer");
        let layer_spin = SpinCtrl::builder(&not_read)
            .with_min_value(1)
            .with_max_value(32)
            .build();
        layer_spin.on_value_changed(|e| {
            let n = e.get_value();
            act(move |a| {
                // Bazecor counts layers from 1; ZSA's keyboards (and the settings) from 0.
                let zsa = a.store.config().keyboard_maker() == KeyboardMaker::Zsa;
                a.edit(|c| c.auto_mouse_layer = (if zsa { n } else { n - 1 }).clamp(0, 31))
            })
        });
        nv.add_stretch_spacer(1);
        nv.add(&not_read_message.w, 0, SizerFlag::AlignCentre | SizerFlag::Bottom, 10);
        nv.add(&how.w, 0, SizerFlag::AlignCentre | SizerFlag::Bottom, 10);
        nv.add_sizer(&hbox!(8; &spin_label.w, &layer_spin), 0, SizerFlag::AlignCentre, 0);
        // ZSA: layers that make the trackballs scroll, as the Navigator does on its own.
        let drag_row = Panel::builder(&not_read).build();
        let drag_label = Text::new(&drag_row, "Drag Scroll layers:");
        let drag_field = TextCtrl::builder(&drag_row)
            .with_style(TextCtrlStyle::ProcessEnter)
            .build();
        drag_field.set_min_size(Size::new(90, -1));
        let commit = {
            let field = drag_field;
            move || {
                let layers = parse_layers(&field.get_value());
                act(move |a| a.edit(|c| c.drag_scroll_layers = layers))
            }
        };
        drag_field.on_text_enter(move |_| commit());
        drag_field.on_kill_focus(move |e| {
            commit();
            e.skip(true);
        });
        let drag_help = Text::new(&drag_row, DRAG_SCROLL_HELP);
        drag_help.colour(secondary());
        let dv = BoxSizer::builder(Orientation::Vertical).build();
        dv.add_sizer(&hbox!(8; &drag_label.w, &drag_field), 0, SizerFlag::AlignCentre, 0);
        dv.add(&drag_help.w, 0, SizerFlag::AlignCentre | SizerFlag::Top, 8);
        drag_row.set_sizer(dv, true);
        nv.add(&drag_row, 0, SizerFlag::AlignCentre | SizerFlag::Top, 16);
        nv.add_stretch_spacer(1);
        not_read.set_sizer(nv, true);
        v.add(&not_read, 1, SizerFlag::Expand | SizerFlag::Bottom, 8);

        // Under the drawing: the clicked key's editor, or a hint; then the edits waiting.
        let editor_holder = BoxSizer::builder(Orientation::Vertical).build();
        v.add_sizer(&editor_holder, 0, SizerFlag::Expand, 0);
        let hint = Text::small(&panel, "");
        hint.colour(secondary());
        v.add(&hint.w, 0, SizerFlag::Bottom, 6);
        let pending_row = Panel::builder(&panel).build();
        let pending_text = Text::new(&pending_row, "");
        pending_text.colour(orange());
        let discard = Button::builder(&pending_row).with_label("Discard").build();
        let sel = selected.clone();
        discard.on_click(move |_| {
            sel.set(None);
            act(|a| a.discard_keyboard_edits())
        });
        let write = Button::builder(&pending_row).with_label("Write to Keyboard").build();
        write.set_default();
        write.on_click(|_| act(|a| a.write_keyboard()));
        let pr = hbox!(8; &pending_text.w);
        pr.add_stretch_spacer(1);
        pr.add(&discard, 0, SizerFlag::AlignCenterVertical, 0);
        pr.add(&write, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 8);
        pending_row.set_sizer(pr, true);
        v.add(&pending_row, 0, SizerFlag::Expand, 0);

        let outer = BoxSizer::builder(Orientation::Vertical).build();
        outer.add_sizer(&v, 1, SizerFlag::Expand | SizerFlag::All, 16);
        panel.set_sizer(outer, true);

        // The intro (and the hint under the drawing) wraps to the tab's width.
        let intro = vec![
            lead.clone(),
            rest.clone(),
            second.clone(),
            how.clone(),
            drag_help,
            hint.clone(),
        ];
        let texts = intro.clone();
        let p = panel;
        panel.on_size(move |e| {
            let width = p.get_client_size().width - 40;
            for t in &texts {
                t.wrap(width.max(200));
            }
            p.layout();
            e.skip(true);
        });

        LayerTab {
            panel,
            intro,
            layer_choice,
            layer_titles: RefCell::new(Vec::new()),
            is_layer,
            use_layer,
            message,
            read,
            view,
            editor_holder,
            editor: RefCell::new(None),
            hint,
            pending_row,
            pending_text,
            write,
            not_read,
            not_read_message,
            intro_texts: [lead, rest, second],
            how,
            spin_label,
            layer_spin,
            drag_row,
            drag_field,
            for_zsa: Cell::new(None),
            view_layer,
            selected,
            loaded_view: Cell::new(None),
        }
    }

    fn layer_title(a: &App, n: usize) -> String {
        let k = &a.keyboard;
        let name = k.layer_name(n);
        let base = if name == format!("Layer {}", n + 1) {
            name
        } else {
            format!("{} · {name}", n + 1)
        };
        let mut tags = Vec::new();
        if n as i32 == a.store.config().auto_mouse_layer {
            tags.push("Auto-Mouse Layer");
        }
        if k.is_empty(n) {
            tags.push("empty");
        }
        if tags.is_empty() {
            base
        } else {
            format!("{base} ({})", tags.join(", "))
        }
    }

    pub fn refresh(&self, a: &App) {
        let k = &a.keyboard;
        let c = a.store.config();
        let mut changed = false;
        let loaded = k.loaded();
        if self.loaded_view.get() != Some(loaded) {
            self.loaded_view.set(Some(loaded));
            changed = true;
        }
        let aml = c.auto_mouse_layer.max(0) as usize;
        let shown_layer = self.view_layer.get().filter(|&l| l < k.layers()).unwrap_or(aml);
        let editable = shown_layer == aml;

        changed |= shown(&self.layer_choice, loaded);
        changed |= shown(&self.is_layer.w, loaded && editable);
        changed |= shown(&self.use_layer, loaded && !editable);
        changed |= shown(&self.view.panel, loaded);
        changed |= shown(&self.not_read, !loaded);
        if loaded {
            let titles: Vec<String> = (0..k.layers()).map(|n| LayerTab::layer_title(a, n)).collect();
            if *self.layer_titles.borrow() != titles {
                self.layer_choice.clear();
                for t in &titles {
                    self.layer_choice.append(t);
                }
                *self.layer_titles.borrow_mut() = titles;
            }
            if self.layer_choice.get_selection() != Some(shown_layer as u32) {
                self.layer_choice.set_selection(shown_layer as u32);
            }
        }
        changed |= self.message.set(if loaded { k.message() } else { "" });
        self.message.colour(if k.failed() { red() } else { secondary() });
        button_label(&self.read, if loaded { "Read Again" } else { "Read Keyboard" });
        changed |= shown(&self.read, c.keyboard_maker() == KeyboardMaker::Dygma);
        enabled(&self.read, !k.busy() && k.pending_count() == 0);

        let zsa = c.keyboard_maker() == KeyboardMaker::Zsa;
        if self.for_zsa.replace(Some(zsa)) != Some(zsa) {
            if zsa {
                self.layer_spin.set_range(0, 31);
            } else {
                self.layer_spin.set_range(1, 32);
            }
            changed |= self.how.set(if zsa { ZSA_HOW } else { DYGMA_HOW });
            changed |= self.spin_label.set(if zsa {
                "Auto-Mouse Layer: layer"
            } else {
                "Auto-Mouse Layer: Bazecor layer"
            });
            let (lead, rest, second) = intro(zsa);
            for (t, text) in self.intro_texts.iter().zip([lead, rest, second]) {
                changed |= t.set(text);
            }
        }
        if !loaded {
            changed |= self.not_read_message.set(k.message());
            self.not_read_message
                .colour(if k.failed() { red() } else { secondary() });
            changed |= shown(&self.not_read_message.w, !k.message().is_empty());
            let value = if zsa {
                c.auto_mouse_layer
            } else {
                c.auto_mouse_layer + 1
            };
            if self.layer_spin.value() != value {
                self.layer_spin.set_value(value);
            }
            changed |= shown(&self.drag_row, zsa);
            let layers = c
                .drag_scroll_layers
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            // Not while it's being typed in.
            if !self.drag_field.has_focus() && self.drag_field.get_value() != layers {
                self.drag_field.change_value(&layers);
            }
        }

        // The drawing.
        let hids = c.scroll_key_hids();
        let codes = if loaded { k.codes(shown_layer) } else { Vec::new() };
        let labels: Vec<KeyLabel> = codes
            .iter()
            .map(|&code| keymap::label(code, k.superkeys(), k.layers(), &hids))
            .collect();
        let glow = if editable && a.engine.layer_active {
            Some(if a.engine.scroll == ScrollState::Toggle {
                orange()
            } else {
                accent()
            })
        } else {
            None
        };
        let selected = self.selected.get().filter(|_| editable);
        self.view.set(Drawn {
            labels,
            pending: k
                .pending
                .get(&shown_layer)
                .map(|m| m.keys().copied().collect())
                .unwrap_or_default(),
            selected,
            editable,
            glow,
        });

        // The key editor.
        let want = match (loaded, selected) {
            (true, Some(key)) => {
                let current = codes.get(key).copied().unwrap_or(0);
                let original = k
                    .keymap()
                    .get(shown_layer * keymap::KEYS_PER_LAYER + key)
                    .copied()
                    .unwrap_or(current);
                let scroll: Vec<(ScrollKeyRole, i32)> = ScrollKeyRole::ALL
                    .into_iter()
                    .filter_map(|r| {
                        let mac = r.get(c)?;
                        keymap::hid_code_for_mac_key(mac).map(|_| (r, mac))
                    })
                    .collect();
                let desc = keymap::label(current, k.superkeys(), k.layers(), &hids).desc;
                let was = (current != original).then(|| keymap::label(original, k.superkeys(), k.layers(), &hids).desc);
                Some(EditorKey {
                    layer: shown_layer,
                    key,
                    current,
                    original,
                    scroll,
                    desc,
                    was,
                })
            }
            _ => None,
        };
        let have = self.editor.borrow().as_ref().map(|(_, e)| e.clone());
        if want != have {
            if let Some((p, _)) = self.editor.borrow_mut().take() {
                p.destroy();
            }
            if let Some(e) = want {
                let p = self.build_editor(&e);
                self.editor_holder.add(&p, 0, SizerFlag::Expand | SizerFlag::Bottom, 8);
                *self.editor.borrow_mut() = Some((p, e));
            }
            changed = true;
        }
        let hint = if !loaded || selected.is_some() {
            ""
        } else if editable {
            "Click a key to put a mouse click or a scroll key on it, then Write to Keyboard. Build the rest of the layer in \
       Bazecor, and leave keys you don't need transparent so they keep typing what the layer below types."
        } else {
            "Only the Auto-Mouse Layer can be edited here. Use as the Auto-Mouse Layer makes this one the Auto-Mouse Layer."
        };
        changed |= self.hint.set(hint);
        changed |= shown(&self.hint.w, !hint.is_empty());
        let n = k.pending_count();
        changed |= shown(&self.pending_row, loaded && n > 0);
        changed |= self.pending_text.set(&format!(
            "{n} key{} changed, not yet on the keyboard",
            if n == 1 { "" } else { "s" }
        ));
        enabled(&self.write, !k.busy());
        if changed {
            let width = self.panel.get_client_size().width - 40;
            for t in &self.intro {
                t.wrap(width.max(200));
            }
            self.panel.layout();
        }
    }

    fn build_editor(&self, e: &EditorKey) -> Panel {
        let p = Panel::builder(&self.panel).build();
        let fill = faded(grey(), 0.08);
        let pp = p;
        p.on_paint(move |_| {
            let dc = PaintDC::new(&pp);
            let s = pp.get_client_size();
            dc.set_brush(fill, BrushStyle::Solid);
            dc.set_pen(fill, 0, PenStyle::Transparent);
            dc.draw_rounded_rectangle(0, 0, s.width, s.height, 8.0);
        });
        let v = BoxSizer::builder(Orientation::Vertical).build();
        let title = Text::new(&p, &format!("Key {}:", e.key));
        if let Some(f) = bold_font(&title.w) {
            title.w.set_font(&f);
        }
        let desc = Text::new(&p, &e.desc);
        let top = hbox!(6; &title.w, &desc.w);
        if let Some(was) = &e.was {
            let w = Text::new(&p, &format!("(was: {was})"));
            w.colour(secondary());
            top.add(&w.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 6);
        }
        top.add_stretch_spacer(1);
        let close = Button::builder(&p)
            .with_label("✕")
            .with_style(ButtonStyle::ExactFit | ButtonStyle::BorderNone)
            .build();
        let sel = self.selected.clone();
        close.on_click(move |_| {
            sel.set(None);
            act(|_| ());
        });
        top.add(&close, 0, SizerFlag::AlignCenterVertical, 0);
        v.add_sizer(&top, 0, SizerFlag::Expand | SizerFlag::Bottom, 6);

        let (layer, key, current) = (e.layer, e.key, e.current);
        let choice = |parent: &Panel, title: &str, code: i32| {
            let b = Button::builder(parent).with_label(title).build();
            if code == current {
                b.enable(false);
            }
            b.on_click(move |_| act(move |a| a.keyboard.set_pending(layer, key, Some(code))));
            b
        };
        let clicks = BoxSizer::builder(Orientation::Horizontal).build();
        for (code, name) in keymap::CLICKS {
            clicks.add(&choice(&p, name, code), 0, SizerFlag::Right, 6);
        }
        v.add_sizer(&clicks, 0, SizerFlag::Bottom, 6);
        let more = BoxSizer::builder(Orientation::Horizontal).build();
        for (r, mac) in &e.scroll {
            if let Some(hid) = keymap::hid_code_for_mac_key(*mac) {
                more.add(
                    &choice(&p, &format!("{} ({})", r.title(), key_name(*mac)), hid),
                    0,
                    SizerFlag::Right,
                    6,
                );
            }
        }
        more.add(&choice(&p, "Transparent", keymap::TRANSPARENT), 0, SizerFlag::Right, 6);
        more.add(&choice(&p, "No key", 0), 0, SizerFlag::Right, 6);
        if e.current != e.original {
            let undo = Button::builder(&p).with_label("Undo").build();
            undo.on_click(move |_| act(move |a| a.keyboard.set_pending(layer, key, None)));
            more.add(&undo, 0, SizerFlag::Right, 6);
        }
        v.add_sizer(&more, 0, SizerFlag::AlignLeft, 0);
        let outer = BoxSizer::builder(Orientation::Vertical).build();
        outer.add_sizer(&v, 1, SizerFlag::Expand | SizerFlag::All, 10);
        p.set_sizer(outer, true);
        p
    }
}

impl App {
    /// The Auto-Mouse Layer tab opened: read the keymap if it hasn't been.
    pub fn layer_tab_shown(&mut self) {
        if !self.keyboard.loaded() && !self.keyboard.busy() && matches!(self.focus_status, FocusStatus::Open(_)) {
            self.read_keyboard();
        }
    }

    /// Drops the edits not yet written, and puts the scroll keys back to what the keyboard sends.
    pub fn discard_keyboard_edits(&mut self) {
        let back = self.keyboard.discard(self.store.config());
        if back.is_empty() {
            return;
        }
        self.discarding = true;
        self.edit(|c| {
            for (r, k) in back {
                r.set(c, Some(k));
            }
        });
        self.discarding = false;
    }
}

// MARK: - The write banner

/// A scroll key changed, and keys on the Defy still send the old one: write the change to
/// the keyboard, or discard it (which puts the scroll key back).
pub struct WriteBanner {
    pub banner: Banner,
    title: Text,
    body: Text,
    footer: Text,
    error: Text,
    read: Button,
    write: Button,
    discard: Button,
}

impl WriteBanner {
    pub fn new(root: &Panel) -> WriteBanner {
        let banner = Banner::new(root, "⚠︎", orange(), faded(orange(), 0.12), Some(faded(orange(), 0.45)));
        let title = banner.text("", true, None);
        let body = banner.text("", false, None);
        let footer = banner.text("", false, Some(secondary()));
        let error = banner.text("", false, Some(red()));
        let read = banner.button("Read Keyboard");
        let write = banner.button("Write to Keyboard");
        let discard = banner.button("Discard");
        discard.set_tooltip("Put the scroll key back to the key your Defy sends, and drop the changes not yet written");
        read.on_click(|_| act(|a| a.read_keyboard()));
        write.on_click(|_| act(|a| a.write_keyboard()));
        discard.on_click(|_| act(|a| a.discard_keyboard_edits()));
        WriteBanner {
            banner,
            title,
            body,
            footer,
            error,
            read,
            write,
            discard,
        }
    }

    pub fn wrapped(&self) -> Vec<Text> {
        vec![
            self.title.clone(),
            self.body.clone(),
            self.footer.clone(),
            self.error.clone(),
        ]
    }

    /// "the Auto-Mouse Layer", "2 keys on the Auto-Mouse Layer and Layer 1".
    fn where_(a: &App, layers: &[usize]) -> String {
        let mut names: Vec<String> = Vec::new();
        for &l in layers {
            let n = if l as i32 == a.store.config().auto_mouse_layer {
                "the Auto-Mouse Layer".to_string()
            } else {
                a.keyboard.layer_name(l)
            };
            if !names.contains(&n) {
                names.push(n);
            }
        }
        let list = match names.len() {
            0 => String::new(),
            1 => names[0].clone(),
            2 => format!("{} and {}", names[0], names[1]),
            _ => format!(
                "{}, and {}",
                names[..names.len() - 1].join(", "),
                names[names.len() - 1]
            ),
        };
        if layers.len() == 1 {
            format!("a key on {list}")
        } else {
            format!("{} keys on {list}", layers.len())
        }
    }

    /// Returns whether the window needs laying out again, and the texts that changed.
    pub fn refresh(&self, a: &App) -> (bool, Vec<Text>) {
        let k = &a.keyboard;
        let c = a.store.config();
        let notices = k.follow_notices(c);
        let waiting = k.waiting_notices(c);
        let mut changed = shown(&self.banner.panel, !notices.is_empty() || !waiting.is_empty());
        if notices.is_empty() && waiting.is_empty() {
            return (changed, Vec::new());
        }
        let connected = matches!(a.focus_status, FocusStatus::Open(_));
        let (title, body, footer) = if !notices.is_empty() {
            let title = if notices.len() == 1 {
                let n = &notices[0];
                let role = n.role.title();
                let role = format!("{}{}", role[..1].to_lowercase(), &role[1..]);
                format!(
                    "The {role} is now {}, but your Defy still sends {}",
                    key_name(n.now),
                    key_name(n.was)
                )
            } else {
                "The scroll keys changed, but your Defy still sends the old ones".into()
            };
            let body = if notices.len() > 1 {
                notices
                    .iter()
                    .map(|n| {
                        format!(
                            "• {}: {} → {}, {}",
                            n.role.title(),
                            key_name(n.was),
                            key_name(n.now),
                            WriteBanner::where_(a, &n.layers)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                let n = &notices[0];
                format!(
                    "Your Defy sends {} from {}, so {} won't scroll until you write the change.",
                    key_name(n.was),
                    WriteBanner::where_(a, &n.layers),
                    if n.layers.len() == 1 { "that key" } else { "those keys" }
                )
            };
            let followed: usize = notices.iter().map(|n| n.layers.len()).sum();
            let others = k.pending_count().saturating_sub(followed);
            let mut footer = format!(
                "Write to Keyboard saves it on the Defy. Discard puts {}.",
                if notices.len() == 1 {
                    format!("the key back to {}", key_name(notices[0].was))
                } else {
                    "the keys back".into()
                }
            );
            if others > 0 {
                footer += &format!(
                    " Both include the {others} other key{} changed on the Auto-Mouse Layer tab.",
                    if others == 1 { "" } else { "s" }
                );
            }
            (title, body, footer)
        } else {
            let w = &waiting[0];
            let reason = match &a.focus_status {
                FocusStatus::Paused => a
                    .paused_by
                    .as_ref()
                    .map(|p| format!("{p} is open"))
                    .unwrap_or("the helper is paused".into()),
                FocusStatus::NotFound => "it isn't connected by USB".into(),
                FocusStatus::Open(_) => "it didn't answer".into(),
            };
            let body = if k.busy() {
                format!("Reading the keyboard to find the keys that send {}…", key_name(w.was))
            } else {
                format!(
          "{} is now {}, but the helper couldn't read the keyboard to move keys that send {} to it ({reason}). It \
           reads it as soon as it can.",
          w.role.title(),
          key_name(w.now),
          key_name(w.was)
        )
            };
            (format!("Check your Defy for {}", key_name(w.was)), body, String::new())
        };
        let mut rewrapped = Vec::new();
        for (t, s) in [(&self.title, title), (&self.body, body), (&self.footer, footer)] {
            if t.set(&s) {
                rewrapped.push(t.clone());
                changed = true;
            }
            changed |= shown(&t.w, !s.is_empty());
        }
        let err = if k.failed() && !k.message().is_empty() {
            k.message().to_string()
        } else {
            String::new()
        };
        if self.error.set(&err) {
            rewrapped.push(self.error.clone());
            changed = true;
        }
        changed |= shown(&self.error.w, !err.is_empty());
        changed |= shown(&self.read, notices.is_empty());
        changed |= shown(&self.write, !notices.is_empty());
        enabled(&self.read, !k.busy() && connected);
        enabled(&self.write, !k.busy() && connected);
        enabled(&self.discard, !k.busy());
        if changed {
            self.banner.panel.layout();
        }
        (changed, rewrapped)
    }
}

#[allow(dead_code)]
fn _unused(_: BTreeMap<i32, i32>) {}
