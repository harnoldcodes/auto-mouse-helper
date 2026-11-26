//! The Auto-Mouse Layer tab for a ZSA keyboard, whose keymap the helper can't read: the layer
//! the helper switches to, the layers it only watches for, and how the two work together.

use helper_core::config::AppConfig;
use wxdragon::prelude::*;

use super::kit::*;
use crate::app::act;
use crate::hbox;

const INTRO: &str = "A ZSA keyboard's layers are built in Oryx, and the helper can't read them. Tell it about \
                     two kinds of layer below, counting from 0 as the keyboard does: the base layer is 0, the \
                     next one in Oryx is 1.";

const DRAG_HELP: &str = "The helper never switches to these. It only watches for them: while a key you hold keeps \
                         the keyboard on one, the trackballs scroll instead of moving the pointer. With a Navigator, \
                         list the layers Oryx makes it scroll on, and one key scrolls both balls. Leave this empty to \
                         scroll with a scroll key or a trackball's scroll button instead (the Scroll Key and Scroll \
                         Button tabs). Separate several layers with commas.";

pub struct ZsaLayers {
    pub page: Page,
    spin: SpinCtrl,
    field: TextCtrl,
    auto_help: Wrapping,
    warning: Wrapping,
    steps: [Wrapping; 4],
    why: Wrapping,
}

impl ZsaLayers {
    pub fn new(parent: &Panel) -> ZsaLayers {
        let page = Page::with_margin(parent, 4);
        page.intro(INTRO);

        let s = page.section("Auto-Mouse Layer: the helper turns it on");
        let spin = SpinCtrl::builder(&s.boxed).with_min_value(0).with_max_value(31).build();
        spin.on_value_changed(|e| {
            let n = e.get_value();
            act(move |a| a.edit(|c| c.auto_mouse_layer = n.clamp(0, 31)))
        });
        s.row("Layer", &hbox!(0; &spin));
        let auto_help = page.help(&s.boxed, "", 40);
        s.attach(&auto_help.text);

        let s = page.section("Drag Scroll layers: you turn them on (optional)");
        let field = TextCtrl::builder(&s.boxed)
            .with_style(TextCtrlStyle::ProcessEnter)
            .build();
        field.set_min_size(Size::new(120, -1));
        let commit = move || {
            let layers = parse_layers(&field.get_value());
            act(move |a| a.edit(|c| c.drag_scroll_layers = layers))
        };
        field.on_text_enter(move |_| commit());
        field.on_kill_focus(move |e| {
            commit();
            e.skip(true);
        });
        s.row("Layers", &hbox!(0; &field));
        let drag_help = page.help(&s.boxed, DRAG_HELP, 40);
        s.attach(&drag_help.text);
        let warning = page.help(&s.boxed, "", 40);
        warning.text.set_foreground_color(orange());
        s.attach(&warning.text);

        let s = page.section("How they work together");
        let steps = [
            page.wrapping(&s.boxed, "", 40),
            page.wrapping(&s.boxed, "", 40),
            page.wrapping(&s.boxed, "", 40),
            page.wrapping(&s.boxed, "", 40),
        ];
        s.add(&steps[0].text);
        for step in &steps[1..] {
            s.attach(&step.text);
        }
        let why = page.help(&s.boxed, "", 40);
        s.attach(&why.text);

        ZsaLayers {
            page,
            spin,
            field,
            auto_help,
            warning,
            steps,
            why,
        }
    }

    pub fn refresh(&self, c: &AppConfig) {
        let a = c.auto_mouse_layer;
        let idle = c.idle_timeout_ms.round() as i64;
        let mut changed = false;
        if self.spin.value() != a {
            self.spin.set_value(a);
        }
        let layers = c
            .drag_scroll_layers
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        // Not while it's being typed in.
        if !self.field.has_focus() && self.field.get_value() != layers {
            self.field.change_value(&layers);
        }

        changed |= self.auto_help.set(&format!(
            "When a trackball moves, the helper switches the keyboard to this layer, and the ball moves the \
             pointer. Put your mouse clicks on it. When the ball has been still for {idle} ms, the keyboard goes \
             back to the layer it was on. With a Navigator, use its auto-mouse layer from Oryx, so either ball \
             brings up the same keys."
        ));

        let mut warnings = Vec::new();
        if c.drag_scroll_layers.contains(&a) {
            warnings.push(format!(
                "Layer {a} is the Auto-Mouse Layer, so the helper leaves it out here: the ball would start \
                 scrolling as soon as it moved, and could never move the pointer."
            ));
        }
        let lower: Vec<String> = c
            .drag_scroll_layers
            .iter()
            .filter(|&&l| l < a)
            .map(|l| l.to_string())
            .collect();
        if !lower.is_empty() {
            warnings.push(if lower.len() == 1 {
                let l = &lower[0];
                format!(
                    "Layer {l} is below the Auto-Mouse Layer, so holding it from layer {a} changes nothing: the \
                     keyboard uses the highest layer that's on. It only scrolls when you reach it from a lower \
                     layer, such as the base layer. Move it above layer {a} in Oryx."
                )
            } else {
                let ls = lower.join(", ");
                format!(
                    "Layers {ls} are below the Auto-Mouse Layer, so holding one from layer {a} changes nothing: \
                     the keyboard uses the highest layer that's on. They only scroll when you reach them from a \
                     lower layer, such as the base layer. Move them above layer {a} in Oryx."
                )
            });
        }
        let warning = warnings.join("\n\n");
        changed |= self.warning.set(&warning);
        changed |= shown(&self.warning.text, !warning.is_empty());

        // The steps, with this keyboard's layer numbers.
        let step_texts: Vec<String> = match c.drag_scroll_layers.iter().copied().find(|&l| l > a) {
            Some(d) => vec![
                format!("1. Move a trackball. The keyboard switches to layer {a}, and the ball moves the pointer."),
                format!("2. Hold a key on layer {a} that turns on layer {d}. The ball scrolls."),
                format!("3. Let go. The keyboard is back on layer {a}, and the ball moves the pointer again."),
                format!("4. Leave the ball still for {idle} ms. The keyboard goes back to the layer it was on."),
            ],
            None => vec![
                format!("1. Move a trackball. The keyboard switches to layer {a}, and the ball moves the pointer."),
                format!("2. Leave the ball still for {idle} ms. The keyboard goes back to the layer it was on."),
            ],
        };
        for (i, step) in self.steps.iter().enumerate() {
            let text = step_texts.get(i).map(String::as_str).unwrap_or("");
            changed |= step.set(text);
            changed |= shown(&step.text, !text.is_empty());
        }
        let why = if step_texts.len() == 4 {
            format!(
                "That's why they have to be two layers. The Auto-Mouse Layer comes on whenever the ball moves, so \
                 if it also made the ball scroll, the ball could never move the pointer. And the Drag Scroll layer \
                 needs the higher number: the keyboard uses the highest layer that's on, so holding a lower one \
                 from layer {a} changes nothing."
            )
        } else {
            String::new()
        };
        changed |= self.why.set(&why);
        changed |= shown(&self.why.text, !why.is_empty());

        if changed {
            self.page.relayout();
        }
    }
}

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
