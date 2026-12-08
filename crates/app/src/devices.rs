//! Finds every mouse and trackball (IOKit HID, so it sees raw movement and buttons macOS
//! ignores), and passes input from the ticked ones to the engine.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use helper_core::config::{AppConfig, DeviceRef, ScrollButton};
use helper_core::log::log;
use helper_macos::cg;
use helper_macos::hid::{self, HidDevice, HidManager};

use crate::engine::Engine;
use crate::link::KeyboardLink;
use crate::vlog;

const PAGE_GENERIC_DESKTOP: u32 = 0x01;
const PAGE_BUTTON: u32 = 0x09;
const USAGE_X: u32 = 0x30;
const USAGE_Y: u32 = 0x31;
const USAGE_WHEEL: u32 = 0x38;

/// A connected mouse or trackball, one row per model (vendor and product ID).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PointerDevice {
    pub vendor_id: i64,
    pub product_id: i64,
    pub name: String,
    pub manufacturer: String,
    pub transport: String,
    /// Another app has the device to itself, so the helper can't read it.
    pub held: bool,
    /// That app, when it's one the helper recognises (see known_holder).
    pub holder: Option<String>,
    /// The buttons whose click can change in Scroll Mode: the first five mouse buttons it has
    /// (left, right, middle, back, forward) and vendor buttons (the Slimblade's top two), in
    /// that order.
    pub buttons: Vec<ScrollButton>,
    /// It has a scroll wheel (or a ball that twists to scroll), whose notches can send a
    /// shortcut in Scroll Mode.
    pub wheel: bool,
}

impl PointerDevice {
    pub fn key(&self) -> String {
        DeviceRef::key_for(self.vendor_id as _, self.product_id as _)
    }
}

/// The buttons of [`PointerDevice::buttons`] among a device's HID buttons (usage page and
/// usage pairs), added to `into` in order: mouse buttons, then vendor ones.
pub fn scroll_mode_buttons(hid: &[(u32, u32)], into: &mut Vec<ScrollButton>) {
    for &(page, usage) in hid {
        if (page == PAGE_BUTTON && (1..=5).contains(&usage)) || page >= 0xff00 {
            let b = ScrollButton {
                usage_page: page as _,
                usage: usage as _,
            };
            if !into.contains(&b) {
                into.push(b);
            }
        }
    }
    into.sort_by_key(|b| (b.usage_page != PAGE_BUTTON as i32, b.usage_page, b.usage));
}

/// The app that has a device to itself, from the `IOUserClientCreator` strings of the device's
/// clients in the I/O Registry ("pid 1304, kanata_macos_arm"). The registry lists every app
/// that has the device open and doesn't mark the one that took it over, so only apps known to
/// take devices over count. None: none of those, or none that isn't this app.
pub fn known_holder(creators: &[String], own_pid: i32) -> Option<String> {
    const KNOWN: [(&str, &str); 4] = [
        ("kanata", "kanata (Mantle)"),
        ("karabiner", "Karabiner-Elements"),
        ("kensington", "KensingtonWorks"),
        ("overdrive", "USB Overdrive"),
    ];
    for creator in creators {
        let Some((pid, process)) = creator.split_once(',') else {
            continue;
        };
        let Some(pid) = pid.strip_prefix("pid ").and_then(|p| p.parse::<i32>().ok()) else {
            continue;
        };
        if pid == own_pid {
            continue;
        }
        let process = process.trim().to_lowercase();
        if let Some((_, name)) = KNOWN.iter().find(|(m, _)| process.contains(m)) {
            return Some(name.to_string());
        }
    }
    None
}

/// A scroll button learned for a device (its vendor:product key).
pub struct Learned {
    pub button: ScrollButton,
    pub device: String,
}

fn now() -> f64 {
    thread_local!(static START: Instant = Instant::now());
    START.with(|s| s.elapsed().as_secs_f64())
}

pub struct Devices {
    pub connected: Vec<PointerDevice>,
    /// Devices that moved in the last moment, for the "this one" dot in the list.
    pub recently_moved: HashSet<String>,
    /// Learn mode: the next button pressed on this device (vendor:product key) becomes its
    /// scroll button.
    pub learning: Option<String>,
    /// What learning said last, and for which device.
    pub learn_message: String,
    pub learn_message_for: Option<String>,
    pub opened: bool,
    /// Why the mice and trackballs can't be read, when it isn't the missing permission.
    pub open_failure: Option<String>,
    /// Bumped by every start and stop of learning, so a timeout only ends its own session.
    pub learn_generation: u64,

    manager: Option<HidManager>,
    devices: HashMap<usize, (PointerDevice, HidDevice)>,
    last_moved: HashMap<String, f64>,
    /// Vendor buttons (device key, button) held down whose press was posted as a click (that
    /// mouse button number), so their release is posted too.
    posted: HashMap<(String, ScrollButton), u32>,
}

impl Devices {
    pub fn new() -> Devices {
        Devices {
            connected: Vec::new(),
            recently_moved: HashSet::new(),
            learning: None,
            learn_message: String::new(),
            learn_message_for: None,
            opened: false,
            open_failure: None,
            learn_generation: 0,
            manager: None,
            devices: HashMap::new(),
            last_moved: HashMap::new(),
            posted: HashMap::new(),
        }
    }

    /// Start listening. Returns false when macOS refuses (Input Monitoring not granted yet).
    /// `handler` gets the manager's events; the app routes them back to `event`.
    pub fn start(&mut self, handler: Box<dyn FnMut(hid::HidEvent)>) -> bool {
        if self.opened {
            return true;
        }
        let m = HidManager::new(handler);
        let r = m.start();
        if r == hid::EXCLUSIVE_ACCESS {
            // Another app has one of the devices to itself (a key remapper takes the whole Defy,
            // its mouse interface included). The others are open and read; attached() works out
            // which device it is.
            log("devices: another app has one of the mice or trackballs to itself; reading the others");
        } else if r != hid::SUCCESS {
            let hint = if r == hid::NOT_PERMITTED {
                "; Input Monitoring?"
            } else {
                ""
            };
            log(&format!(
                "devices: can't open the mice and trackballs (0x{:08x}){hint}",
                r as u32
            ));
            // Not permitted is the missing permission, which the window already explains.
            self.open_failure = if r == hid::NOT_PERMITTED {
                None
            } else {
                Some(format!("macOS wouldn't open them (error 0x{:08x})", r as u32))
            };
            return false;
        }
        self.manager = Some(m);
        self.opened = true;
        self.open_failure = None;
        log("devices: listening");
        true
    }

    pub fn start_learning(&mut self, device: &str) {
        self.learning = Some(device.to_string());
        self.learn_message_for = Some(device.to_string());
        self.learn_message = "Press the button you want to scroll with.".into();
        self.learn_generation += 1;
    }

    pub fn stop_learning(&mut self, message: &str) {
        self.learning = None;
        self.learn_message = message.to_string();
        self.learn_generation += 1;
    }

    /// Lists these devices instead of the connected ones, without listening to any.
    #[allow(dead_code)]
    pub fn show_sample(&mut self, list: Vec<PointerDevice>, moved: HashSet<String>) {
        self.connected = list;
        self.recently_moved = moved;
    }

    // MARK: events

    fn describe(d: &HidDevice) -> PointerDevice {
        PointerDevice {
            vendor_id: d.vendor_id() as i64,
            product_id: d.product_id() as i64,
            name: Some(d.product())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Unnamed device".into()),
            manufacturer: d.manufacturer(),
            transport: d.transport(),
            held: false,
            holder: None,
            buttons: {
                let mut b = Vec::new();
                scroll_mode_buttons(&d.buttons(), &mut b);
                b
            },
            wheel: d.has_wheel(),
        }
    }

    pub fn attached(&mut self, d: HidDevice, cfg: &AppConfig, engine: &mut Engine, kb: &KeyboardLink) {
        let p = Devices::describe(&d);
        // The Defy's mouse keys: not used, so it doesn't matter if a key remapper has them.
        if p.vendor_id == cfg.keyboard_vendor_id as i64
            && cfg.keyboard_product_ids.iter().any(|&x| x as i64 == p.product_id)
        {
            return;
        }
        // The built-in keyboard and trackpad: the trackpad's movement never reaches IOKit HID
        // (macOS works out the pointer from touches), so it can't switch the layer.
        if d.built_in() {
            return;
        }
        // The manager opens every device but doesn't say which one failed; opening it here too
        // tells (and, if the manager hasn't got to it yet, opens it).
        let id = d.id();
        let r = d.open();
        if r != hid::SUCCESS && r != hid::EXCLUSIVE_ACCESS {
            log(&format!("devices: can't open {} (0x{:08x})", p.name, r as u32));
        }
        // Tells when another app takes the device for itself, or lets it go.
        if let Some(Err(e)) = self.manager.as_mut().map(|m| m.watch(&d)) {
            log(&format!(
                "devices: can't watch {} (0x{:08x}), so the helper won't notice another app holding it",
                p.name, e as u32
            ));
        }
        vlog!("devices: attached {} ({}, {})", p.name, p.key(), p.transport);
        if cfg.uses_device(p.vendor_id as _, p.product_id as _) {
            log(&format!("trackball connected: {}", p.name));
        }
        self.devices.insert(id, (p, d));
        if r == hid::EXCLUSIVE_ACCESS {
            self.set_held(id, true, cfg, engine, kb);
        } else {
            self.update_list();
        }
    }

    /// An app taking a device over first asks the device's other users to let go, and an app
    /// closing it says so. Opening the device again then tells whether it's held: the seize is
    /// already in place when the message arrives, and so is the release.
    pub fn message(&mut self, d: &HidDevice, kind: u32, cfg: &AppConfig, engine: &mut Engine, kb: &KeyboardLink) {
        let id = d.id();
        let Some((p, dev)) = self.devices.get(&id) else { return };
        if !(kind == hid::MSG_REQUESTING_CLOSE || (kind == hid::MSG_WAS_CLOSED && p.held)) {
            return;
        }
        let held = p.held;
        let r = dev.open();
        if r == hid::EXCLUSIVE_ACCESS && !held {
            self.set_held(id, true, cfg, engine, kb);
        }
        if r == hid::SUCCESS && held {
            self.set_held(id, false, cfg, engine, kb);
        }
    }

    /// Marks a device held by another app, or free again. A model can have several interfaces;
    /// the log and the engine hear about the model once.
    fn set_held(&mut self, id: usize, held: bool, cfg: &AppConfig, engine: &mut Engine, kb: &KeyboardLink) {
        let Some((p, d)) = self.devices.get(&id) else { return };
        let key = p.key();
        let was_held = self.devices.values().any(|(q, _)| q.held && q.key() == key);
        let holder = if held {
            known_holder(&d.holder_creators(), std::process::id() as i32)
        } else {
            None
        };
        let (p, _) = self.devices.get_mut(&id).expect("present");
        p.held = held;
        p.holder = holder;
        let p = p.clone();
        let now_held = self.devices.values().any(|(q, _)| q.held && q.key() == key);
        if now_held && !was_held {
            let who = p.holder.clone().unwrap_or_else(|| "another app".into());
            log(&format!(
                "devices: {who} has {} to itself, so the helper can't read it until it lets go",
                p.name
            ));
            // A scroll button held down on it would never come up.
            if cfg.uses_device(p.vendor_id as _, p.product_id as _) {
                engine.device_removed(&key, cfg, kb);
            }
        }
        if was_held && !now_held {
            log(&format!("devices: {} is free again; reading it", p.name));
        }
        self.update_list();
    }

    pub fn removed(&mut self, d: &HidDevice, cfg: &AppConfig, engine: &mut Engine, kb: &KeyboardLink) {
        let Some((p, _)) = self.devices.remove(&d.id()) else {
            return;
        };
        vlog!("devices: removed {}", p.name);
        // A click posted for one of its buttons would stay down.
        let key = p.key();
        let gone: Vec<(String, ScrollButton)> = self.posted.keys().filter(|(k, _)| *k == key).cloned().collect();
        for g in gone {
            if let Some(n) = self.posted.remove(&g) {
                cg::post_click(n, false, cg::cursor_location());
            }
        }
        if cfg.uses_device(p.vendor_id as _, p.product_id as _) {
            log(&format!("trackball disconnected: {}", p.name));
            engine.device_removed(&p.key(), cfg, kb);
        }
        self.update_list();
    }

    /// The ticked trackballs that another app has to itself.
    pub fn held(&self, cfg: &AppConfig) -> Vec<PointerDevice> {
        self.connected
            .iter()
            .filter(|d| d.held && cfg.uses_device(d.vendor_id as _, d.product_id as _))
            .cloned()
            .collect()
    }

    /// One row per model; a model with any of its interfaces held counts as held.
    fn update_list(&mut self) {
        let mut all: Vec<&PointerDevice> = self.devices.values().map(|(p, _)| p).collect();
        all.sort_by(|a, b| (&a.name, a.key()).cmp(&(&b.name, b.key())));
        let mut by_key: Vec<PointerDevice> = Vec::new();
        for p in all {
            if let Some(first) = by_key.iter_mut().find(|q| q.key() == p.key()) {
                if p.held && !first.held {
                    first.held = true;
                    first.holder = p.holder.clone();
                }
                let hid: Vec<(u32, u32)> = p
                    .buttons
                    .iter()
                    .map(|b| (b.usage_page as u32, b.usage as u32))
                    .collect();
                scroll_mode_buttons(&hid, &mut first.buttons);
                first.wheel |= p.wheel;
            } else {
                by_key.push(p.clone());
            }
        }
        if by_key != self.connected {
            self.connected = by_key;
        }
    }

    /// One input value. Returns a scroll button when learning caught one.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        d: &HidDevice,
        page: u32,
        usage: u32,
        v: i64,
        button_type: bool,
        cfg: &AppConfig,
        engine: &mut Engine,
        kb: &KeyboardLink,
    ) -> Option<Learned> {
        let p = &self.devices.get(&d.id())?.0;
        let key = p.key();
        let is_motion = page == PAGE_GENERIC_DESKTOP && (usage == USAGE_X || usage == USAGE_Y);
        if is_motion && v != 0 {
            self.last_moved.insert(key.clone(), now());
        }

        if let Some(target) = self.learning.clone() {
            if v != 0 && (page == PAGE_BUTTON || (page >= 0xff00 && button_type)) {
                if key != target {
                    let name = self
                        .connected
                        .iter()
                        .find(|c| c.key() == target)
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| "the device you're learning".into());
                    self.learn_message = format!("That was {}; press a button on {name}.", p.name);
                    return None;
                }
                if page == PAGE_BUTTON && usage <= 2 {
                    self.learn_message = "The left and right buttons can't scroll; press another button.".into();
                    return None;
                }
                let b = ScrollButton {
                    usage_page: page as _,
                    usage: usage as _,
                };
                let name = p.name.clone();
                self.stop_learning(&format!("Learned: {}.", b.description()));
                log(&format!("devices: learned scroll button {} on {name}", b.description()));
                return Some(Learned { button: b, device: key });
            }
        }

        let chosen = cfg.device(p.vendor_id as _, p.product_id as _)?;
        if let Some(b) = &chosen.scroll_button {
            if page as i64 == b.usage_page as i64 && usage as i64 == b.usage as i64 {
                vlog!("scroll button {} on {}", if v != 0 { "down" } else { "up" }, p.name);
                engine.scroll_button(&key, v != 0, cfg, kb);
                return None;
            }
        }
        // A vendor button macOS ignores (the Slimblade's top ones) with a click in Scroll Mode:
        // nothing reaches the event tap to change, so its press and release are posted.
        if page >= 0xff00 && button_type {
            let b = ScrollButton {
                usage_page: page as _,
                usage: usage as _,
            };
            if v != 0 {
                let click = chosen.scroll_mode_clicks.get(b).filter(|_| engine.is_scrolling());
                if let Some(c) = click {
                    vlog!("{} in Scroll Mode on {}: {}", b.description(), p.name, c.title());
                    cg::post_click(c.button_number(), true, cg::cursor_location());
                    self.posted.insert((key, b), c.button_number());
                    engine.activity();
                    return None;
                }
            } else if let Some(n) = self.posted.remove(&(key.clone(), b)) {
                cg::post_click(n, false, cg::cursor_location());
                engine.activity();
                return None;
            }
        }
        match (page, usage) {
            (PAGE_GENERIC_DESKTOP, USAGE_X) => {
                if v != 0 {
                    engine.motion(v, 0, cfg, kb)
                }
            }
            (PAGE_GENERIC_DESKTOP, USAGE_Y) => {
                if v != 0 {
                    engine.motion(0, v, cfg, kb)
                }
            }
            (PAGE_GENERIC_DESKTOP, USAGE_WHEEL) => {
                if v != 0 {
                    if engine.is_scrolling() {
                        vlog!("wheel {v} on {} in Scroll Mode", p.name);
                    }
                    engine.activity()
                }
            }
            (PAGE_BUTTON, _) => {
                vlog!("button {usage} {} on {}", if v != 0 { "down" } else { "up" }, p.name);
                engine.activity();
            }
            (0xff00..=0xffff, _) => {
                vlog!("vendor input page 0x{page:04x} usage {usage} = {v} on {}", p.name);
            }
            _ => {}
        }
        None
    }

    /// Every 0.15 s: which devices moved in the last moment. Returns whether that changed.
    pub fn refresh_moved(&mut self) -> bool {
        let t = now();
        let moved: HashSet<String> = self
            .last_moved
            .iter()
            .filter(|(_, &at)| t - at < 0.4)
            .map(|(k, _)| k.clone())
            .collect();
        if moved != self.recently_moved {
            self.recently_moved = moved;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::known_holder;

    fn v(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn names_the_app_that_holds_a_trackball() {
        assert_eq!(
            known_holder(&v(&["pid 1304, kanata_macos_arm", "pid 88, WindowServer"]), 50).as_deref(),
            Some("kanata (Mantle)")
        );
        assert_eq!(
            known_holder(&v(&["pid 88, WindowServer", "pid 412, Karabiner-Core-Service"]), 50).as_deref(),
            Some("Karabiner-Elements")
        );
        assert_eq!(known_holder(&v(&["pid 50, kanata"]), 50), None, "never this app");
        assert_eq!(
            known_holder(&v(&["pid 88, WindowServer", "pid 91, Discord"]), 50),
            None,
            "an app that only reads the device"
        );
        assert_eq!(
            known_holder(&v(&["garbage", "pid x, kanata", ""]), 50),
            None,
            "malformed entries are skipped"
        );
    }
}
