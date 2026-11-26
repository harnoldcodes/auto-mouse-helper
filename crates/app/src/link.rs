//! The connection to the keyboard, whoever made it: a Dygma keyboard over Focus (its serial
//! port), or a ZSA keyboard over Oryx's raw HID protocol. The engine turns the Auto-Mouse
//! Layer on and off through it without knowing which. One keyboard at a time: the settings'
//! vendor ID says which.
//!
//! A Dygma keyboard can turn a layer on above the others and off again. Oryx's protocol can
//! only move a ZSA keyboard to a layer (every other layer off) or turn one off, so the link
//! remembers the layer the keyboard was on and moves it back afterwards. The ZSA keyboard
//! reports its layer changes, so the link also knows when you were already on the
//! Auto-Mouse Layer (then it's yours, and the helper leaves it alone) and when a key moved
//! the keyboard off it (then there's nothing to turn off), as ZSA's own auto-mouse does.
//! ZSA's auto-mouse stacks its layer under any higher one that's on (a layer key held), so
//! the link doesn't move the keyboard while it's on a layer above the Auto-Mouse Layer.

use std::cell::Cell;

use helper_core::config::{AppConfig, KeyboardMaker};
use helper_core::FocusStatus;
use helper_macos::focus::Focus;
use helper_macos::oryx::{KeyPosition, Oryx};

use crate::vlog;

/// Where a ZSA keyboard was when the helper moved it to the Auto-Mouse Layer.
#[derive(Clone, Copy, Debug)]
struct Before {
    layer: u8,
    /// The held key that had switched to `layer` (a layer key in use). `layer` is put back
    /// only while it's still held; let go, the keyboard would have left that layer.
    key: Option<KeyPosition>,
}

pub struct KeyboardLink {
    pub focus: Focus,
    pub oryx: Oryx,
    maker: Cell<KeyboardMaker>,
    paused: Cell<bool>,
    /// ZSA: the Auto-Mouse Layer, while the helper has the keyboard on it.
    zsa_layer: Cell<Option<u8>>,
    /// ZSA: the keyboard has reported that layer since the helper moved it there.
    zsa_confirmed: Cell<bool>,
    zsa_before: Cell<Option<Before>>,
}

impl KeyboardLink {
    /// Both connections, neither looking for a keyboard until [`configure`].
    ///
    /// [`configure`]: KeyboardLink::configure
    pub fn new(focus: Focus, oryx: Oryx) -> KeyboardLink {
        KeyboardLink {
            focus,
            oryx,
            maker: Cell::new(KeyboardMaker::Dygma),
            paused: Cell::new(false),
            zsa_layer: Cell::new(None),
            zsa_confirmed: Cell::new(false),
            zsa_before: Cell::new(None),
        }
    }

    pub fn maker(&self) -> KeyboardMaker {
        self.maker.get()
    }

    fn zsa(&self) -> bool {
        self.maker.get() == KeyboardMaker::Zsa
    }

    /// Which keyboard to look for, from the settings. The other connection lets go.
    pub fn configure(&self, cfg: &AppConfig) {
        self.maker.set(cfg.keyboard_maker());
        self.forget_zsa_layer();
        let vendor = cfg.keyboard_vendor_id as u32;
        let products: Vec<u32> = cfg.keyboard_product_ids.iter().map(|&p| p as u32).collect();
        self.focus.configure(vendor, products.clone());
        self.focus
            .set_paused(self.paused.get() || self.zsa(), self.focus_pause_reason());
        self.oryx.configure(self.zsa(), vendor, products);
    }

    fn focus_pause_reason(&self) -> &'static str {
        if self.zsa() {
            "a ZSA keyboard is chosen"
        } else if self.paused.get() {
            "paused"
        } else {
            "resumed"
        }
    }

    /// Lets go of the keyboard (paused, or an app that needs it is open), or takes it back.
    /// `reason` goes in the log.
    pub fn set_paused(&self, paused: bool, reason: &str) {
        self.paused.set(paused);
        if paused {
            self.forget_zsa_layer();
        }
        self.focus.set_paused(paused || self.zsa(), reason);
        self.oryx.set_paused(paused);
    }

    /// The chosen keyboard's connection.
    pub fn status(&self) -> FocusStatus {
        if self.zsa() {
            self.oryx.status()
        } else {
            self.focus.status()
        }
    }

    /// Looks for a Dygma keyboard if its port isn't open (a ZSA keyboard is found by IOKit
    /// as it's plugged in).
    pub fn search_if_needed(&self) {
        if !self.zsa() {
            self.focus.search_if_needed();
        }
    }

    /// Turns the Auto-Mouse Layer on. False when it wasn't: a ZSA keyboard is on it already
    /// (moved there with a key, so it's yours to leave) or on a layer above it (turned on
    /// underneath, the layer wouldn't show; moving there would turn that one off), or the
    /// command couldn't be sent.
    pub fn layer_on(&self, layer: i64) -> bool {
        if !self.zsa() {
            self.focus.send(&format!("layer.activate {layer}"));
            return true;
        }
        let l = layer as u8;
        let now = self.oryx.layer();
        if now.is_some_and(|n| n >= l) {
            return false;
        }
        let before = Before {
            layer: now.unwrap_or(0),
            key: self.oryx.layer_key(),
        };
        if !self.oryx.move_to(l) {
            return false;
        }
        self.zsa_layer.set(Some(l));
        self.zsa_confirmed.set(false);
        self.zsa_before.set(Some(before));
        true
    }

    /// Turns the Auto-Mouse Layer off. A ZSA keyboard goes back to the layer it was on, or
    /// is left alone if a key has moved it below the Auto-Mouse Layer since. On a layer above
    /// it (a layer key held), only the Auto-Mouse Layer underneath is turned off.
    pub fn layer_off(&self, layer: i64) {
        if !self.zsa() {
            self.focus.send(&format!("layer.deactivate {layer}"));
            return;
        }
        let (Some(ours), before) = (self.zsa_layer.take(), self.zsa_before.take()) else {
            return;
        };
        let now = self.oryx.layer();
        if self.zsa_confirmed.get() && now.is_some_and(|n| n < ours) {
            return;
        }
        if now.is_some_and(|n| n > ours) {
            self.oryx.layer_off(ours);
            return;
        }
        match before {
            Some(b) if b.layer != 0 && b.layer != ours && b.key.is_none_or(|k| self.oryx.is_held(k)) => {
                vlog!("keyboard: back to layer {}", b.layer);
                self.oryx.move_to(b.layer);
            }
            _ => {
                self.oryx.layer_off(ours);
            }
        }
    }

    /// A ZSA keyboard reported its layer. True when it has gone below the Auto-Mouse Layer
    /// the helper put it on (a key moved it): the layer isn't the helper's to turn off any
    /// more. A layer above it (a layer key held) leaves the Auto-Mouse Layer on underneath.
    pub fn layer_reported(&self, layer: u8) -> bool {
        let Some(ours) = self.zsa_layer.get() else { return false };
        if layer == ours {
            self.zsa_confirmed.set(true);
            return false;
        }
        if !self.zsa_confirmed.get() || layer > ours {
            return false; // from before the move (pairing reports the layer it's on), or above it
        }
        self.forget_zsa_layer();
        true
    }

    /// A ZSA keyboard is connected and on one of the settings' Drag Scroll layers. Not the
    /// Auto-Mouse Layer: moving the ball turns it on, so the ball would never move the pointer.
    pub fn on_drag_scroll_layer(&self, cfg: &AppConfig) -> bool {
        self.zsa()
            && matches!(self.oryx.status(), FocusStatus::Open(_))
            && self.oryx.layer().is_some_and(|l| {
                let l = l as i32;
                l != cfg.auto_mouse_layer && cfg.drag_scroll_layers.contains(&l)
            })
    }

    /// The keyboard went away or was let go: it has forgotten the layer.
    pub fn port_closed(&self) {
        self.forget_zsa_layer();
    }

    fn forget_zsa_layer(&self) {
        self.zsa_layer.set(None);
        self.zsa_before.set(None);
        self.zsa_confirmed.set(false);
    }

    /// Blocks until the last command has reached the keyboard (on quit). Oryx commands are
    /// sent before their call returns.
    pub fn wait_for_pending(&self) {
        self.focus.wait_for_pending();
    }
}
