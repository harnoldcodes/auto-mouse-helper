//! The Auto-Mouse Layer, Drag Scroll and Toggle Scroll. Runs on the main thread: trackball
//! input arrives from Devices, the scroll key from the event tap.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use helper_core::config::{AppConfig, ScrollKeyRole, SidewaysRolling, TapSource};
use helper_core::keyboard_model::FocusStatus;
use helper_core::log::log;
use helper_macos::cg;

use crate::link::KeyboardLink;
use crate::vlog;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScrollState {
    Off,
    Drag,
    Toggle,
}

/// The directions scrolling moves in (a key for one direction scrolls only that way).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Axes {
    pub x: bool,
    pub y: bool,
}

impl Axes {
    pub const BOTH: Axes = Axes { x: true, y: true };
    pub const X: Axes = Axes { x: true, y: false };
    pub const Y: Axes = Axes { x: false, y: true };
    const NONE: Axes = Axes { x: false, y: false };
    fn union(self, o: Axes) -> Axes {
        Axes {
            x: self.x || o.x,
            y: self.y || o.y,
        }
    }
}

/// How the last press of a scroll button or key was counted, for trying out the tap settings.
#[derive(Clone, PartialEq, Debug)]
pub struct PressReport {
    pub source: TapSource,
    pub ms: i64,
    pub motion: i64,
    pub outcome: String,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Source {
    Key(ScrollKeyRole),
    /// A trackball's scroll button: its vendor:product key.
    Button(String),
    Toggle,
    /// A ZSA keyboard is on one of keyboard.dragScrollLayers.
    Layer,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Key(r) => write!(f, "key({r:?})"),
            Source::Button(d) => write!(f, "button({d})"),
            Source::Toggle => write!(f, "toggle"),
            Source::Layer => write!(f, "keyboard layer"),
        }
    }
}

/// A press of a scroll key or button: a tap is Toggle Scroll, a hold is Drag Scroll.
struct Press {
    at: f64,
    motion: i64,
    /// Nothing else was scrolling when it went down.
    started_scrolling: bool,
    /// It went down during Toggle Scroll: its release ends Scroll Mode.
    ends_toggle: bool,
}

/// Seconds on a monotonic clock (CACurrentMediaTime in the Swift app).
fn now() -> f64 {
    thread_local!(static START: Instant = Instant::now());
    START.with(|s| s.elapsed().as_secs_f64())
}

pub struct Engine {
    pub layer_active: bool,
    pub scroll: ScrollState,
    pub scroll_axes: Axes,
    /// Paused from the menu: the layer and scrolling are off and the keyboard is let go.
    pub user_paused: bool,
    /// An app from keyboard.pauseWhileRunning is running (Bazecor).
    pub external_pause: bool,
    pub last_press: Option<PressReport>,
    /// Where the pointer is held while scrolling.
    pub anchor: (f64, f64),

    sources: HashSet<Source>,
    toggle_axes: Axes,
    toggled_by: TapSource,
    presses: HashMap<Source, Press>,

    // layer activation
    accum: i64,
    last_motion: f64,
    last_activity: f64,
    /// The layer number that was switched on.
    active_layer: Option<i64>,

    // scroll emission
    pend_dx: i64,
    pend_dy: i64,
    flush_scheduled: bool,
    rem_x: f64,
    rem_y: f64,
    phase_began: bool,
    /// Called when movement is waiting to be sent: the app runs `flush` once the current
    /// burst of input has been handled (DispatchQueue.main.async in the Swift app).
    request_flush: Box<dyn Fn()>,
}

impl Engine {
    pub fn new(request_flush: Box<dyn Fn()>) -> Engine {
        Engine {
            layer_active: false,
            scroll: ScrollState::Off,
            scroll_axes: Axes::BOTH,
            user_paused: false,
            external_pause: false,
            last_press: None,
            anchor: (0.0, 0.0),
            sources: HashSet::new(),
            toggle_axes: Axes::BOTH,
            toggled_by: TapSource::Button,
            presses: HashMap::new(),
            accum: 0,
            last_motion: 0.0,
            last_activity: 0.0,
            active_layer: None,
            pend_dx: 0,
            pend_dy: 0,
            flush_scheduled: false,
            rem_x: 0.0,
            rem_y: 0.0,
            phase_began: false,
            request_flush,
        }
    }

    pub fn is_scrolling(&self) -> bool {
        !self.sources.is_empty()
    }

    fn toggled(&self) -> bool {
        self.sources.contains(&Source::Toggle)
    }

    fn axes(&self, s: &Source) -> Axes {
        match s {
            Source::Key(ScrollKeyRole::Vertical) => Axes::Y,
            Source::Key(ScrollKeyRole::Horizontal) => Axes::X,
            Source::Toggle => self.toggle_axes,
            _ => Axes::BOTH,
        }
    }

    fn active_axes(&self) -> Axes {
        self.sources.iter().fold(Axes::NONE, |a, s| a.union(self.axes(s)))
    }

    pub fn set_user_paused(&mut self, p: bool, cfg: &AppConfig, kb: &KeyboardLink) {
        if p == self.user_paused {
            return;
        }
        if p {
            self.stop_all("paused", cfg, kb);
        }
        self.user_paused = p;
        kb.set_paused(
            p || self.external_pause,
            if p { "paused from the menu" } else { "resumed" },
        );
        log(if p {
            "paused from the menu"
        } else {
            "resumed from the menu"
        });
    }

    /// An app from keyboard.pauseWhileRunning is running (Bazecor).
    pub fn set_external_pause(&mut self, p: bool, app: &str, cfg: &AppConfig, kb: &KeyboardLink) {
        if p == self.external_pause {
            return;
        }
        self.external_pause = p;
        if p {
            self.stop_all(&format!("{app} is open"), cfg, kb);
        }
        let reason = if p {
            format!("{app} launched")
        } else {
            format!("{app} quit")
        };
        kb.set_paused(p || self.user_paused, &reason);
    }

    /// Settings changed: let go of a layer that is no longer the Auto-Mouse Layer.
    pub fn config_changed(&mut self, old: &AppConfig, new: &AppConfig, kb: &KeyboardLink) {
        let other_keyboard =
            old.keyboard_vendor_id != new.keyboard_vendor_id || old.keyboard_product_ids != new.keyboard_product_ids;
        if old.auto_mouse_layer != new.auto_mouse_layer || other_keyboard {
            self.deactivate_auto_mouse("settings changed", kb);
        }
        if other_keyboard {
            kb.configure(new);
        }
        for d in &old.devices {
            let now = new
                .devices
                .iter()
                .find(|n| n.key() == d.key())
                .and_then(|n| n.scroll_button);
            if now != d.scroll_button {
                self.release(Source::Button(d.key()), new, kb);
                if self.toggled_by == TapSource::Button {
                    self.end_toggle_scroll("scroll button changed", new, kb);
                }
            }
        }
        for r in ScrollKeyRole::ALL {
            if r.get(old) != r.get(new) {
                self.release(Source::Key(r), new, kb);
            }
        }
        if old.button_tap.toggle_scroll && !new.button_tap.toggle_scroll && self.toggled_by == TapSource::Button {
            self.end_toggle_scroll("Toggle Scroll turned off for the buttons", new, kb);
        }
        if old.key_tap.toggle_scroll && !new.key_tap.toggle_scroll && self.toggled_by == TapSource::Key {
            self.end_toggle_scroll("Toggle Scroll turned off for the keys", new, kb);
        }
    }

    // MARK: layer

    fn activate_auto_mouse(&mut self, cfg: &AppConfig, kb: &KeyboardLink) {
        if self.active_layer.is_some() || self.user_paused || self.external_pause {
            return;
        }
        if self.sources.contains(&Source::Layer) {
            return; // the keyboard is on a Drag Scroll layer: moving it would end that
        }
        if !matches!(kb.status(), FocusStatus::Open(_)) {
            return;
        }
        let l = cfg.auto_mouse_layer as i64;
        if !kb.layer_on(l) {
            return; // a ZSA keyboard already on it (your doing), or it couldn't be sent
        }
        self.active_layer = Some(l);
        self.layer_active = true;
        vlog!("layer {l} on");
    }

    fn deactivate_auto_mouse(&mut self, why: &str, kb: &KeyboardLink) {
        let Some(l) = self.active_layer.take() else { return };
        self.layer_active = false;
        kb.layer_off(l);
        vlog!("layer {l} off ({why})");
    }

    /// A ZSA keyboard left the Auto-Mouse Layer by itself (a key moved it): nothing to turn
    /// off any more.
    pub fn keyboard_left_layer(&mut self, now: u8) {
        if let Some(l) = self.active_layer.take() {
            self.layer_active = false;
            vlog!("layer {l} left on the keyboard (now on layer {now})");
        }
    }

    /// The port closed (keyboard unplugged, Bazecor): the keyboard forgot the layer.
    pub fn port_closed(&mut self) {
        self.active_layer = None;
        self.layer_active = false;
    }

    // MARK: input from Devices / the event tap

    /// Trackball motion, in device counts.
    pub fn motion(&mut self, dx: i64, dy: i64, cfg: &AppConfig, kb: &KeyboardLink) {
        if self.user_paused {
            return;
        }
        let t = now();
        if self.is_scrolling() {
            for p in self.presses.values_mut() {
                p.motion += dx.abs() + dy.abs();
            }
            self.pend_dx += dx;
            self.pend_dy += dy;
            self.last_activity = t;
            self.activate_auto_mouse(cfg, kb); // brings the layer back if it was lost
            self.schedule_flush();
            return;
        }
        if self.active_layer.is_some() {
            self.last_activity = t;
            return;
        }
        if t - self.last_motion > cfg.activation_window_ms / 1000.0 {
            self.accum = 0;
        }
        self.last_motion = t;
        self.accum += dx.abs() + dy.abs();
        if self.accum >= cfg.activation_threshold as i64 {
            self.accum = 0;
            self.last_activity = t;
            self.activate_auto_mouse(cfg, kb);
        }
    }

    /// A click or wheel turn: keeps the layer on.
    pub fn activity(&mut self) {
        if self.active_layer.is_some() {
            self.last_activity = now();
        }
    }

    /// A scroll key on the keyboard (from the event tap).
    pub fn scroll_key(&mut self, role: ScrollKeyRole, down: bool, cfg: &AppConfig, kb: &KeyboardLink) {
        self.press(Source::Key(role), down, cfg, kb);
    }

    /// A trackball's scroll button (device: its vendor:product key).
    pub fn scroll_button(&mut self, device: &str, down: bool, cfg: &AppConfig, kb: &KeyboardLink) {
        self.press(Source::Button(device.to_string()), down, cfg, kb);
    }

    /// The scroll key and the scroll button work alike. Held: Drag Scroll, while down. Tapped
    /// outside Scroll Mode: Toggle Scroll, which stays on. Pressed during Toggle Scroll: the
    /// press takes over, so its release ends Scroll Mode whether it was a tap or a hold.
    fn press(&mut self, src: Source, down: bool, cfg: &AppConfig, kb: &KeyboardLink) {
        if self.user_paused {
            return;
        }
        if down {
            if self.sources.contains(&src) {
                return;
            }
            let p = Press {
                at: now(),
                motion: 0,
                started_scrolling: self.sources.is_empty(),
                ends_toggle: self.toggled(),
            };
            let ends_toggle = p.ends_toggle;
            self.presses.insert(src.clone(), p);
            self.set_scroll(src, true, cfg, kb);
            if ends_toggle {
                self.sources.remove(&Source::Toggle); // still active: the press holds it
            }
            return;
        }
        if !self.sources.contains(&src) {
            return;
        }
        if let (Some(p), Some(kind)) = (self.presses.remove(&src), tap_source(&src)) {
            let ms = (now() - p.at) * 1000.0;
            let t = kind.get(cfg).clone();
            let is_tap = ms < t.max_ms && p.motion <= t.max_motion as i64;
            let outcome = if p.ends_toggle {
                vlog!("Toggle Scroll off ({src})");
                "pressed during Toggle Scroll, so Scroll Mode ended".to_string()
            } else if !is_tap {
                if ms >= t.max_ms {
                    format!("Drag Scroll: held longer than {} ms", t.max_ms as i64)
                } else {
                    format!("Drag Scroll: the ball moved more than {}", t.max_motion)
                }
            } else if !t.toggle_scroll {
                "a tap, but Toggle Scroll is off".to_string()
            } else if !p.started_scrolling {
                "a tap, but Scroll Mode was already on".to_string()
            } else {
                self.toggle_axes = self.axes(&src);
                self.toggled_by = kind;
                self.sources.insert(Source::Toggle);
                vlog!("Toggle Scroll on ({src} tap: {ms:.0} ms, motion {})", p.motion);
                "a tap: Toggle Scroll".to_string()
            };
            self.last_press = Some(PressReport {
                source: kind,
                ms: ms.round() as i64,
                motion: p.motion,
                outcome,
            });
        }
        self.set_scroll(src, false, cfg, kb);
    }

    /// Let go of a press without starting Toggle Scroll (its key or button changed, or went away).
    fn release(&mut self, src: Source, cfg: &AppConfig, kb: &KeyboardLink) {
        self.presses.remove(&src);
        self.set_scroll(src, false, cfg, kb);
    }

    pub fn end_toggle_scroll(&mut self, why: &str, cfg: &AppConfig, kb: &KeyboardLink) {
        if !self.toggled() {
            return;
        }
        vlog!("Toggle Scroll off ({why})");
        self.set_scroll(Source::Toggle, false, cfg, kb);
    }

    /// Whether a ZSA keyboard is on one of keyboard.dragScrollLayers: the trackballs scroll
    /// while it is, as the Navigator does in ZSA's firmware.
    pub fn drag_scroll_layer(&mut self, on: bool, cfg: &AppConfig, kb: &KeyboardLink) {
        let on = on && !self.user_paused && !self.external_pause;
        if on == self.sources.contains(&Source::Layer) {
            return;
        }
        if on {
            self.set_scroll(Source::Layer, true, cfg, kb);
        } else {
            self.release(Source::Layer, cfg, kb);
        }
    }

    /// A trackball was unplugged.
    pub fn device_removed(&mut self, device: &str, cfg: &AppConfig, kb: &KeyboardLink) {
        self.release(Source::Button(device.to_string()), cfg, kb);
        self.end_toggle_scroll("trackball removed", cfg, kb);
    }

    // MARK: scrolling

    fn set_scroll(&mut self, src: Source, down: bool, cfg: &AppConfig, kb: &KeyboardLink) {
        let was = self.is_scrolling();
        if down {
            self.sources.insert(src.clone());
        } else {
            self.sources.remove(&src);
        }
        self.last_activity = now();
        if !was && self.is_scrolling() {
            self.begin_scroll(&src, cfg, kb);
        }
        if was && !self.is_scrolling() {
            self.end_scroll(cfg);
            // Leave the layer at once, unless a mouse button is held (a drag keeps it).
            if !cg::any_mouse_button_down() {
                self.deactivate_auto_mouse("Scroll Mode off", kb);
            }
        }
        self.publish_scroll();
    }

    fn publish_scroll(&mut self) {
        self.scroll = if !self.is_scrolling() {
            ScrollState::Off
        } else if self.sources.iter().any(|s| *s != Source::Toggle) {
            ScrollState::Drag
        } else {
            ScrollState::Toggle
        };
        self.scroll_axes = if self.is_scrolling() {
            self.active_axes()
        } else {
            Axes::BOTH
        };
    }

    fn begin_scroll(&mut self, src: &Source, cfg: &AppConfig, kb: &KeyboardLink) {
        self.activate_auto_mouse(cfg, kb); // the scroll button can start it from cold
        self.anchor = cg::cursor_location();
        cg::associate_mouse_and_cursor(false);
        self.pend_dx = 0;
        self.pend_dy = 0;
        self.rem_x = 0.0;
        self.rem_y = 0.0;
        self.phase_began = false;
        vlog!("Scroll Mode on ({src})");
    }

    fn end_scroll(&mut self, cfg: &AppConfig) {
        self.flush(cfg);
        if self.phase_began {
            cg::post_scroll(0, 0, 4, self.anchor); // kCGScrollPhaseEnded
        }
        self.phase_began = false;
        cg::associate_mouse_and_cursor(true);
        vlog!("Scroll Mode off");
    }

    fn schedule_flush(&mut self) {
        if self.flush_scheduled {
            return;
        }
        self.flush_scheduled = true;
        (self.request_flush)();
    }

    pub fn flush(&mut self, cfg: &AppConfig) {
        self.flush_scheduled = false;
        if self.pend_dx == 0 && self.pend_dy == 0 {
            return;
        }
        let mut dx = self.pend_dx as f64;
        let mut dy = self.pend_dy as f64;
        self.pend_dx = 0;
        self.pend_dy = 0;
        let a = self.active_axes();
        let mut invert_x = cfg.invert_x;
        // Only the sideways key is scrolling: it may turn rolling up and down into sideways.
        if a == Axes::X && cfg.horizontal_key_rolling != SidewaysRolling::Sideways {
            dx = if cfg.horizontal_key_rolling == SidewaysRolling::UpMovesLeft {
                dy
            } else {
                -dy
            };
            dy = 0.0;
            invert_x = false; // the setting gives the direction
        }
        // A direction that isn't scrolling drops its movement (the pointer stays put either way).
        if !a.y {
            dy = 0.0;
            self.rem_y = 0.0;
        }
        if !a.x {
            dx = 0.0;
            self.rem_x = 0.0;
        }
        // Natural: the content follows the ball. Ball up = HID dy < 0 = negative wheel1 = content
        // up; ball left = dx < 0 = negative wheel2 = content left.
        let sy = dy * cfg.gain_y * if cfg.invert_y { -1.0 } else { 1.0 } + self.rem_y;
        let sx = dx * cfg.gain_x * if invert_x { -1.0 } else { 1.0 } + self.rem_x;
        let iy = sy.trunc() as i32;
        let ix = sx.trunc() as i32;
        self.rem_y = sy - iy as f64;
        self.rem_x = sx - ix as f64;
        if iy == 0 && ix == 0 {
            return;
        }
        cg::post_scroll(iy, ix, if self.phase_began { 2 } else { 1 }, self.anchor);
        self.phase_began = true;
    }

    /// Every 50 ms: look for the keyboard, and turn the layer off after the idle timeout.
    pub fn tick(&mut self, cfg: &AppConfig, kb: &KeyboardLink) {
        kb.search_if_needed();
        if self.active_layer.is_none() {
            return;
        }
        if self.is_scrolling() || cg::any_mouse_button_down() {
            return; // kept on during Drag Scroll and Toggle Scroll
        }
        if now() - self.last_activity > cfg.idle_timeout_ms / 1000.0 {
            self.deactivate_auto_mouse("idle", kb);
        }
    }

    /// Scrolling off and the layer off (pause, Bazecor, quit).
    pub fn stop_all(&mut self, why: &str, cfg: &AppConfig, kb: &KeyboardLink) {
        self.presses.clear();
        if self.is_scrolling() {
            self.sources.clear();
            self.end_scroll(cfg);
            self.publish_scroll();
        }
        cg::associate_mouse_and_cursor(true);
        self.deactivate_auto_mouse(why, kb);
    }
}

fn tap_source(s: &Source) -> Option<TapSource> {
    match s {
        Source::Button(_) => Some(TapSource::Button),
        Source::Key(_) => Some(TapSource::Key),
        Source::Toggle | Source::Layer => None,
    }
}
