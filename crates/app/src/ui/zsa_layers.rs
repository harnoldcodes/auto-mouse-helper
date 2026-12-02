//! The Auto-Mouse Layer tab for a ZSA keyboard, whose keymap the helper can't read: the layer
//! the helper switches to, the layers it only watches for, and how the two work together.

use helper_core::config::AppConfig;
use wxdragon::prelude::*;

use super::kit::*;
use crate::app::act;
use crate::hbox;

const INTRO: &str = "A ZSA keyboard's layers are built in Oryx, and the helper can't read them. Tell it about \
                     two kinds of layer below, counting from 0 as the keyboard does: the base layer is 0, the \
                     next one in Oryx is 1, and the highest a ZSA keyboard can have is 31.";

const DRAG_HELP: &str = "The helper never switches to these. It only watches for them: while a key you hold keeps \
                         the keyboard on one, the trackballs scroll instead of moving the pointer. With a Navigator, \
                         list the layers Oryx makes it scroll on, and one key scrolls both balls. Leave this empty to \
                         scroll with a scroll key or a trackball's scroll button instead (the Scroll Key and Scroll \
                         Button tabs). Separate several layers with commas.";

pub struct ZsaLayers {
    pub page: Page,
    layer: TextCtrl,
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
        let layer = layer_field(&s.boxed);
        on_commit(layer, move || {
            let text = layer.get_value();
            act(move |a| {
                if let Some(n) = parse_layer(&text) {
                    a.edit(|c| c.auto_mouse_layer = n);
                }
                // What was taken, or the layer as it was if the text wasn't one.
                show(layer, &a.store.config().auto_mouse_layer.to_string());
            })
        });
        s.row("Layer", &hbox!(0; &layer));
        let auto_help = page.help(&s.boxed, "", 40);
        s.attach(&auto_help.text);

        let s = page.section("Drag Scroll layers: you turn them on (optional)");
        let field = layer_field(&s.boxed);
        on_commit(field, move || {
            let layers = parse_layers(&field.get_value());
            act(move |a| {
                a.edit(|c| c.drag_scroll_layers = layers);
                show(field, &join(&a.store.config().drag_scroll_layers));
            })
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
            layer,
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
        // Not while they're being typed in.
        if !self.layer.has_focus() {
            show(self.layer, &a.to_string());
        }
        if !self.field.has_focus() {
            show(self.field, &join(&c.drag_scroll_layers));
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

/// A field for layer numbers. Both of the tab's look the same and sit in the same place.
fn layer_field(parent: &Panel) -> TextCtrl {
    let field = TextCtrl::builder(parent)
        .with_style(TextCtrlStyle::ProcessEnter)
        .build();
    field.set_min_size(Size::new(120, -1));
    field
}

/// Runs `commit` on Return and when the field loses focus.
fn on_commit(field: TextCtrl, commit: impl Fn() + Copy + 'static) {
    field.on_text_enter(move |_| commit());
    field.on_kill_focus(move |e| {
        commit();
        e.skip(true);
    });
}

/// Puts `text` in the field unless it's there already.
fn show(field: TextCtrl, text: &str) {
    if field.get_value() != text {
        field.change_value(text);
    }
}

fn join(layers: &[i32]) -> String {
    layers.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(", ")
}

/// One layer number, from 0 to 31, and nothing else.
fn parse_layer(text: &str) -> Option<i32> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<i32>().ok().filter(|n| (0..=31).contains(n))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_layer() {
        assert_eq!(parse_layer("3"), Some(3));
        assert_eq!(parse_layer(" 31 "), Some(31));
        assert_eq!(parse_layer("0"), Some(0));
        assert_eq!(parse_layer("32"), None);
        assert_eq!(parse_layer(""), None);
        assert_eq!(parse_layer("-1"), None);
        assert_eq!(parse_layer("3, 4"), None);
        assert_eq!(parse_layer("x"), None);
    }

    #[test]
    fn several_layers() {
        assert_eq!(parse_layers("6, 4,4 x 40"), vec![4, 6]);
        assert_eq!(parse_layers(""), Vec::<i32>::new());
        assert_eq!(join(&[4, 6]), "4, 6");
    }
}
