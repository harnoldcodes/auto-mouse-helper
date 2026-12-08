//! The settings, how config.json5 is read, and how it is written back. config.json5 is the
//! only place settings live: the app reads it at start, watches it for edits, and rewrites
//! it (with its explanatory comments) whenever a setting is changed in the app.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::ops::{BitOr, BitOrAssign, RangeInclusive};

use crate::json5::{self, Value};
use crate::keys::{key_info, key_info_named, key_name, KeyGroup, KeyInfo};
use crate::util::{c_format, g, swift_double, swift_string_array};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct DeviceRef {
    pub vendor_id: i32,
    pub product_id: i32,
    pub name: String,
    /// The button on this device that scrolls with the ball while held.
    pub scroll_button: Option<ScrollButton>,
    /// What this device's left and right buttons click in Scroll Mode.
    pub scroll_mode_clicks: ScrollModeClicks,
    /// What its wheel does in Scroll Mode.
    pub scroll_mode_wheel: ScrollModeWheel,
}

impl DeviceRef {
    pub fn new(vendor_id: i32, product_id: i32, name: impl Into<String>) -> Self {
        DeviceRef {
            vendor_id,
            product_id,
            name: name.into(),
            scroll_button: None,
            scroll_mode_clicks: ScrollModeClicks::default(),
            scroll_mode_wheel: ScrollModeWheel::default(),
        }
    }
    /// "047d:2041"
    pub fn key(&self) -> String {
        Self::key_for(self.vendor_id, self.product_id)
    }
    pub fn key_for(vendor_id: i32, product_id: i32) -> String {
        format!("{vendor_id:04x}:{product_id:04x}")
    }
}

/// A button on a mouse or trackball, as HID names it: a scroll button, or one whose click
/// changes in Scroll Mode.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ScrollButton {
    pub usage_page: i32,
    pub usage: i32,
}

impl ScrollButton {
    /// A mouse button: the HID Button page usage (1 left, 2 right, 3 middle, 4 back, 5 forward).
    pub const fn mouse(usage: i32) -> ScrollButton {
        ScrollButton {
            usage_page: 0x09,
            usage,
        }
    }
    /// The click macOS makes for it: the first five mouse buttons. None for the others, and
    /// for vendor buttons, which macOS ignores.
    pub fn click(&self) -> Option<Click> {
        if !self.is_mouse_button() {
            return None;
        }
        Click::ALL
            .into_iter()
            .find(|c| c.button_number() as i32 + 1 == self.usage)
    }
    /// An ordinary mouse button (HID page 9): the helper swallows its clicks.
    pub fn is_mouse_button(&self) -> bool {
        self.usage_page == 0x09
    }
    pub fn description(&self) -> String {
        if self.usage_page == 0x09 {
            return match self.usage {
                1 => "Left button".into(),
                2 => "Right button".into(),
                3 => "Middle button".into(),
                4 => "Button 4 (usually Back)".into(),
                5 => "Button 5 (usually Forward)".into(),
                u => format!("Button {u}"),
            };
        }
        if self.usage_page == 0xff00 && self.usage == 2 {
            return "Slimblade top-right button".into();
        }
        if self.usage_page == 0xff00 && self.usage == 1 {
            return "Slimblade top-left button".into();
        }
        format!("Vendor button (page 0x{:04x}, usage {})", self.usage_page, self.usage)
    }
}

/// A mouse click: what a trackball's button can click instead in Scroll Mode.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Click {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Click {
    pub const ALL: [Click; 5] = [Click::Left, Click::Right, Click::Middle, Click::Back, Click::Forward];

    /// The mouse button number macOS gives it (kCGMouseEventButtonNumber: the HID Button
    /// page usage minus one), as browsers and most apps read back and forward.
    pub fn button_number(self) -> u32 {
        match self {
            Click::Left => 0,
            Click::Right => 1,
            Click::Middle => 2,
            Click::Back => 3,
            Click::Forward => 4,
        }
    }
    /// The name config.json5 uses.
    pub fn raw_value(self) -> &'static str {
        match self {
            Click::Left => "left",
            Click::Right => "right",
            Click::Middle => "middle",
            Click::Back => "back",
            Click::Forward => "forward",
        }
    }
    pub fn from_raw(s: &str) -> Option<Click> {
        Self::ALL.into_iter().find(|c| c.raw_value() == s)
    }
    /// As the window lists it.
    pub fn title(self) -> &'static str {
        match self {
            Click::Left => "Left click",
            Click::Right => "Right click",
            Click::Middle => "Middle click",
            Click::Back => "Back (mouse 4)",
            Click::Forward => "Forward (mouse 5)",
        }
    }
}

/// What a trackball's buttons click in Scroll Mode, so the hand that holds a scroll button
/// can go back and forward, say, without letting go: pairs of a button on the device (as HID
/// names it, like a scroll button) and the click it makes instead, in button order. A button
/// left out clicks as itself, or does nothing if macOS ignores it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct ScrollModeClicks(Vec<(ScrollButton, Click)>);

impl ScrollModeClicks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (ScrollButton, Click)> + '_ {
        self.0.iter().copied()
    }
    /// What `button` clicks in Scroll Mode, if it was changed.
    pub fn get(&self, button: ScrollButton) -> Option<Click> {
        self.0.iter().find(|(b, _)| *b == button).map(|&(_, c)| c)
    }
    /// Sets what `button` clicks in Scroll Mode; None, or its own click, leaves it as it is.
    pub fn set(&mut self, button: ScrollButton, click: Option<Click>) {
        self.0.retain(|(b, _)| *b != button);
        if let Some(c) = click.filter(|&c| Some(c) != button.click()) {
            self.0.push((button, c));
            self.0.sort_by_key(|(b, _)| (b.usage_page, b.usage));
        }
    }
    /// "Left button → Back (mouse 4), Right button → Forward (mouse 5)", or "none".
    pub fn describe(&self) -> String {
        if self.0.is_empty() {
            return "none".into();
        }
        self.0
            .iter()
            .map(|(b, c)| format!("{} → {}", b.description(), c.title()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What a trackball's wheel does in Scroll Mode, while the ball scrolls: a keyboard shortcut
/// for each notch it turns up or down (switching workspaces, say), instead of scrolling. None
/// scrolls as usual.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ScrollModeWheel {
    pub up: Option<Shortcut>,
    pub down: Option<Shortcut>,
}

impl ScrollModeWheel {
    pub fn is_empty(&self) -> bool {
        self.up.is_none() && self.down.is_none()
    }
    /// The shortcut for a notch up (`up`) or down, if there is one.
    pub fn get(&self, up: bool) -> Option<Shortcut> {
        if up {
            self.up
        } else {
            self.down
        }
    }
    pub fn set(&mut self, up: bool, shortcut: Option<Shortcut>) {
        if up {
            self.up = shortcut
        } else {
            self.down = shortcut
        }
    }
    /// ["Wheel up → ⌥U", "Wheel down → ⌥I"], leaving out a direction that scrolls.
    pub fn describe(&self) -> Vec<String> {
        [("Wheel up", self.up), ("Wheel down", self.down)]
            .into_iter()
            .filter_map(|(name, s)| s.map(|s| format!("{name} → {}", s.display())))
            .collect()
    }
}

/// The modifiers held with a shortcut's key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Modifiers(pub u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const CONTROL: Modifiers = Modifiers(1);
    pub const OPTION: Modifiers = Modifiers(2);
    pub const SHIFT: Modifiers = Modifiers(4);
    pub const COMMAND: Modifiers = Modifiers(8);
    /// In the order macOS shows them, with their symbols and the names config.json5 uses.
    pub const ALL: [(Modifiers, &'static str, &'static str); 4] = [
        (Modifiers::CONTROL, "⌃", "Control"),
        (Modifiers::OPTION, "⌥", "Option"),
        (Modifiers::SHIFT, "⇧", "Shift"),
        (Modifiers::COMMAND, "⌘", "Command"),
    ];

    pub fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn insert(&mut self, other: Modifiers) {
        self.0 |= other.0;
    }
    pub fn remove(&mut self, other: Modifiers) {
        self.0 &= !other.0;
    }
}

impl BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, rhs: Modifiers) -> Modifiers {
        Modifiers(self.0 | rhs.0)
    }
}

impl BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, rhs: Modifiers) {
        self.0 |= rhs.0;
    }
}

/// A keyboard shortcut: a key and the modifiers held with it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Shortcut {
    /// macOS key code
    pub key: i32,
    pub modifiers: Modifiers,
}

impl Shortcut {
    /// Like a menu shows it: ⌃⌥P.
    pub fn display(&self) -> String {
        let mut s: String = Modifiers::ALL
            .iter()
            .filter(|m| self.modifiers.contains(m.0))
            .map(|m| m.1)
            .collect();
        s += &key_name(self.key);
        s
    }

    pub fn modifier_names(&self) -> Vec<&'static str> {
        Modifiers::ALL
            .iter()
            .filter(|m| self.modifiers.contains(m.0))
            .map(|m| m.2)
            .collect()
    }

    /// Why this can't be sent as a keystroke, if it can't: a modifier on its own.
    pub fn send_problem(&self) -> Option<String> {
        match key_info(self.key) {
            Some(k) if k.usable() => None,
            _ => Some("a modifier key on its own can't be sent".into()),
        }
    }

    /// Why this can't be a shortcut, if it can't.
    pub fn problem(&self, scroll_keys: &[i32]) -> Option<String> {
        let k = match key_info(self.key) {
            Some(k) if k.usable() => k,
            _ => return Some("a modifier key on its own can't be a shortcut".into()),
        };
        if scroll_keys.contains(&self.key) {
            return Some(format!(
                "{} is a scroll key, so the helper catches it before any shortcut",
                k.name
            ));
        }
        if self.modifiers.is_empty() && k.group != KeyGroup::Function && k.group != KeyGroup::Silent {
            return Some(format!(
                "use at least one of Control, Option, Shift and Command with {} (only F-keys work alone)",
                k.name
            ));
        }
        None
    }
}

/// Dygma's USB vendor ID: its keyboards are switched over Focus, their serial port.
pub const DYGMA_VENDOR_ID: i32 = 0x35ef;
/// ZSA's USB vendor ID: its keyboards are switched over Oryx's raw HID protocol.
pub const ZSA_VENDOR_ID: i32 = 0x3297;

/// Who made the keyboard, which says how the helper talks to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyboardMaker {
    /// Focus, over the keyboard's serial port (the connection Bazecor uses).
    Dygma,
    /// Oryx's raw HID protocol (the connection Keymapp and Oryx's live training use).
    Zsa,
}

/// A keyboard the settings window offers by name.
pub struct KnownKeyboard {
    pub name: &'static str,
    pub vendor_id: i32,
    pub product_ids: &'static [i32],
    /// The Auto-Mouse Layer to start from when switching to it.
    pub default_layer: i32,
}

pub const KNOWN_KEYBOARDS: &[KnownKeyboard] = &[
    KnownKeyboard {
        name: "Dygma Defy",
        vendor_id: DYGMA_VENDOR_ID,
        product_ids: &[0x0010, 0x0012],
        default_layer: 8,
    },
    KnownKeyboard {
        name: "ZSA Voyager",
        vendor_id: ZSA_VENDOR_ID,
        product_ids: &[0x1977],
        default_layer: 3,
    },
    KnownKeyboard {
        name: "ZSA Moonlander",
        vendor_id: ZSA_VENDOR_ID,
        product_ids: &[0x1969],
        default_layer: 3,
    },
];

#[derive(Clone, PartialEq, Debug)]
pub struct AppConfig {
    // general
    pub show_menu_bar_icon: bool,
    pub show_in_dock: bool,
    pub start_at_login: bool,
    /// Pauses and resumes the helper from anywhere.
    pub pause_shortcut: Option<Shortcut>,
    // keyboard
    pub keyboard_vendor_id: i32,
    pub keyboard_product_ids: Vec<i32>,
    pub auto_mouse_layer: i32,
    /// ZSA keyboards: layers that make the trackballs scroll while the keyboard is on one,
    /// like the Navigator's Drag Scroll layers in Oryx.
    pub drag_scroll_layers: Vec<i32>,
    pub pause_while_running: Vec<String>,
    // trackballs
    pub devices: Vec<DeviceRef>,
    // layer
    pub activation_threshold: i32,
    pub activation_window_ms: f64,
    pub idle_timeout_ms: f64,
    // scroll
    /// macOS key code; 90 = F20. Scrolls both ways.
    pub scroll_key: Option<i32>,
    /// Scrolls up and down only.
    pub vertical_scroll_key: Option<i32>,
    /// Scrolls sideways only.
    pub horizontal_scroll_key: Option<i32>,
    pub horizontal_key_rolling: SidewaysRolling,
    pub gain_x: f64,
    pub gain_y: f64,
    pub invert_x: bool,
    pub invert_y: bool,
    // Toggle Scroll, for the scroll buttons and the scroll keys
    pub button_tap: TapSettings,
    pub key_tap: TapSettings,
    /// The keys use the buttons' timing.
    pub same_tap_timing: bool,
    // log
    pub verbose: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            show_menu_bar_icon: true,
            show_in_dock: false,
            start_at_login: true,
            pause_shortcut: None,
            keyboard_vendor_id: DYGMA_VENDOR_ID,
            keyboard_product_ids: vec![0x0010, 0x0012], // Defy wired, Defy wireless
            auto_mouse_layer: 8,
            drag_scroll_layers: vec![],
            pause_while_running: vec!["com.dygmalab.bazecor".into()],
            devices: vec![DeviceRef {
                scroll_button: Some(ScrollButton {
                    usage_page: 0xff00,
                    usage: 2,
                }),
                ..DeviceRef::new(0x047d, 0x2041, "Kensington Slimblade")
            }],
            activation_threshold: 10,
            activation_window_ms: 250.0,
            idle_timeout_ms: 400.0,
            scroll_key: Some(90),
            vertical_scroll_key: None,
            horizontal_scroll_key: None,
            horizontal_key_rolling: SidewaysRolling::Sideways,
            gain_x: 3.0,
            gain_y: 3.0,
            invert_x: false,
            invert_y: false,
            button_tap: TapSettings::default(),
            key_tap: TapSettings::default(),
            same_tap_timing: true,
            verbose: false,
        }
    }
}

impl AppConfig {
    /// How to talk to the keyboard: ZSA's vendor ID means Oryx, any other Focus.
    pub fn keyboard_maker(&self) -> KeyboardMaker {
        if self.keyboard_vendor_id == ZSA_VENDOR_ID {
            KeyboardMaker::Zsa
        } else {
            KeyboardMaker::Dygma
        }
    }

    /// The known keyboard these IDs are (index into [`KNOWN_KEYBOARDS`]), if any.
    pub fn known_keyboard(&self) -> Option<usize> {
        KNOWN_KEYBOARDS
            .iter()
            .position(|k| k.vendor_id == self.keyboard_vendor_id && k.product_ids == self.keyboard_product_ids)
    }

    /// Switches to a known keyboard, with its usual Auto-Mouse Layer.
    pub fn set_known_keyboard(&mut self, index: usize) {
        let Some(k) = KNOWN_KEYBOARDS.get(index) else { return };
        if self.known_keyboard() == Some(index) {
            return;
        }
        self.keyboard_vendor_id = k.vendor_id;
        self.keyboard_product_ids = k.product_ids.to_vec();
        self.auto_mouse_layer = k.default_layer;
    }

    /// The keyboard's name for messages: a known one's, or the maker's.
    pub fn keyboard_name(&self) -> &'static str {
        match (self.known_keyboard(), self.keyboard_maker()) {
            (Some(i), _) => KNOWN_KEYBOARDS[i].name,
            (None, KeyboardMaker::Zsa) => "ZSA keyboard",
            (None, KeyboardMaker::Dygma) => "Dygma keyboard",
        }
    }

    pub fn uses_device(&self, vendor_id: i32, product_id: i32) -> bool {
        self.device(vendor_id, product_id).is_some()
    }

    /// The chosen device with these IDs, if it is chosen.
    pub fn device(&self, vendor_id: i32, product_id: i32) -> Option<&DeviceRef> {
        self.devices
            .iter()
            .find(|d| d.vendor_id == vendor_id && d.product_id == product_id)
    }

    /// Sets the scroll button of a chosen device, by its key ("047d:2041").
    pub fn set_scroll_button(&mut self, key: &str, button: Option<ScrollButton>) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.key() == key) {
            d.scroll_button = button;
        }
    }

    /// Sets what a button on a chosen device clicks in Scroll Mode, by the device's key.
    pub fn set_scroll_mode_click(&mut self, key: &str, button: ScrollButton, click: Option<Click>) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.key() == key) {
            d.scroll_mode_clicks.set(button, click);
        }
    }

    /// Sets the shortcut a chosen device's wheel sends in Scroll Mode for a notch up (`up`) or
    /// down, by the device's key; None scrolls.
    pub fn set_scroll_mode_wheel(&mut self, key: &str, up: bool, shortcut: Option<Shortcut>) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.key() == key) {
            d.scroll_mode_wheel.set(up, shortcut);
        }
    }

    /// Sets a tap timing; while the two share their timing, the other one's too.
    /// `set_tap_timing(TapSource::Key, |t| t.max_ms = 400.0)`
    pub fn set_tap_timing(&mut self, source: TapSource, set: impl Fn(&mut TapSettings)) {
        set(source.get_mut(self));
        if self.same_tap_timing {
            set(source.other().get_mut(self));
        }
    }

    /// Turns shared timing on or off. Turned on, the other one takes this one's timing.
    pub fn set_same_tap_timing(&mut self, on: bool, from: TapSource) {
        self.same_tap_timing = on;
        if on {
            let t = from.get(self).clone();
            let other = from.other().get_mut(self);
            other.max_ms = t.max_ms;
            other.max_motion = t.max_motion;
        }
    }

    /// The Defy keymap code of each scroll key that has one.
    pub fn scroll_key_hids(&self) -> BTreeMap<i32, ScrollKeyRole> {
        let mut m = BTreeMap::new();
        for r in ScrollKeyRole::ALL {
            if let Some(hid) = r.get(self).and_then(key_info).and_then(|k| k.hid) {
                m.insert(hid, r);
            }
        }
        m
    }

    /// The scroll keys' key codes.
    pub fn scroll_key_codes(&self) -> Vec<i32> {
        ScrollKeyRole::ALL.iter().filter_map(|r| r.get(self)).collect()
    }

    /// Which scroll key this macOS key code is, if any.
    pub fn scroll_key_role(&self, code: i32) -> Option<ScrollKeyRole> {
        ScrollKeyRole::ALL.into_iter().find(|r| r.get(self) == Some(code))
    }

    /// Sets one scroll key. A key is only ever one of them, so it is taken off the others.
    pub fn set_scroll_key(&mut self, role: ScrollKeyRole, code: Option<i32>) {
        if let Some(code) = code {
            for r in ScrollKeyRole::ALL {
                if r != role && r.get(self) == Some(code) {
                    r.set(self, None);
                }
            }
        }
        role.set(self, code);
    }

    /// Separate keys for up and down and for sideways, rather than one key for both.
    pub fn separate_scroll_keys(&self) -> bool {
        self.vertical_scroll_key.is_some() || self.horizontal_scroll_key.is_some()
    }
}

/// Toggle Scroll: a tap (a short press with little ball movement) keeps Scroll Mode on.
#[derive(Clone, PartialEq, Debug)]
pub struct TapSettings {
    pub toggle_scroll: bool,
    /// A press shorter than this...
    pub max_ms: f64,
    /// ...with at most this much ball movement is a tap.
    pub max_motion: i32,
}

impl Default for TapSettings {
    fn default() -> Self {
        TapSettings {
            toggle_scroll: true,
            max_ms: 250.0,
            max_motion: 10,
        }
    }
}

/// What was pressed to scroll: a trackball's scroll button or a keyboard scroll key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TapSource {
    Button,
    Key,
}

impl TapSource {
    pub fn get(self, c: &AppConfig) -> &TapSettings {
        match self {
            TapSource::Button => &c.button_tap,
            TapSource::Key => &c.key_tap,
        }
    }
    pub fn get_mut(self, c: &mut AppConfig) -> &mut TapSettings {
        match self {
            TapSource::Button => &mut c.button_tap,
            TapSource::Key => &mut c.key_tap,
        }
    }
    pub fn other(self) -> TapSource {
        match self {
            TapSource::Button => TapSource::Key,
            TapSource::Key => TapSource::Button,
        }
    }
}

/// Which way of rolling the ball the sideways scroll key turns into sideways scrolling.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SidewaysRolling {
    /// Rolling the ball sideways.
    Sideways,
    /// Rolling it up moves the page left, down moves it right.
    UpMovesLeft,
    /// Rolling it up moves the page right, down moves it left.
    UpMovesRight,
}

impl SidewaysRolling {
    pub const ALL: [SidewaysRolling; 3] = [
        SidewaysRolling::Sideways,
        SidewaysRolling::UpMovesLeft,
        SidewaysRolling::UpMovesRight,
    ];

    /// The name config.json5 uses.
    pub fn raw_value(self) -> &'static str {
        match self {
            SidewaysRolling::Sideways => "sideways",
            SidewaysRolling::UpMovesLeft => "upMovesLeft",
            SidewaysRolling::UpMovesRight => "upMovesRight",
        }
    }
    pub fn from_raw(s: &str) -> Option<SidewaysRolling> {
        Self::ALL.into_iter().find(|r| r.raw_value() == s)
    }
}

/// The keyboard keys that scroll with the ball while held: one for both directions, or one
/// for up and down and one for sideways (or all three).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum ScrollKeyRole {
    Both,
    Vertical,
    Horizontal,
}

impl ScrollKeyRole {
    pub const ALL: [ScrollKeyRole; 3] = [ScrollKeyRole::Both, ScrollKeyRole::Vertical, ScrollKeyRole::Horizontal];

    /// This role's key in the settings.
    pub fn get(self, c: &AppConfig) -> Option<i32> {
        match self {
            ScrollKeyRole::Both => c.scroll_key,
            ScrollKeyRole::Vertical => c.vertical_scroll_key,
            ScrollKeyRole::Horizontal => c.horizontal_scroll_key,
        }
    }
    /// Sets this role's key and nothing else (see [`AppConfig::set_scroll_key`]).
    pub fn set(self, c: &mut AppConfig, code: Option<i32>) {
        match self {
            ScrollKeyRole::Both => c.scroll_key = code,
            ScrollKeyRole::Vertical => c.vertical_scroll_key = code,
            ScrollKeyRole::Horizontal => c.horizontal_scroll_key = code,
        }
    }
    pub fn config_name(self) -> &'static str {
        match self {
            ScrollKeyRole::Both => "key",
            ScrollKeyRole::Vertical => "verticalKey",
            ScrollKeyRole::Horizontal => "horizontalKey",
        }
    }
    /// Above the key's name in the keyboard drawing.
    pub fn tag(self) -> &'static str {
        match self {
            ScrollKeyRole::Both => "scroll",
            ScrollKeyRole::Vertical => "scroll ↕",
            ScrollKeyRole::Horizontal => "scroll ↔",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            ScrollKeyRole::Both => "Scroll key",
            ScrollKeyRole::Vertical => "Up and down key",
            ScrollKeyRole::Horizontal => "Sideways key",
        }
    }
}

// MARK: - Reading

#[derive(Clone, PartialEq, Debug)]
pub struct ConfigParse {
    pub config: AppConfig,
    pub warnings: Vec<String>,
    /// false: the file isn't usable JSON5 at all
    pub valid: bool,
}

const SECTIONS: &[(&str, &[&str])] = &[
    (
        "general",
        &["showMenuBarIcon", "showInDock", "startAtLogin", "pauseShortcut"],
    ),
    (
        "keyboard",
        &[
            "vendorId",
            "productIds",
            "autoMouseLayer",
            "dragScrollLayers",
            "pauseWhileRunning",
        ],
    ),
    (
        "trackballs",
        &["devices", "tapToToggleScroll", "tapMaxMs", "tapMaxMotion"],
    ),
    (
        "layer",
        &[
            "activationThreshold",
            "activationWindowMs",
            "idleTimeoutMs",
            "dropWhenScrollEnds",
        ],
    ),
    (
        "scroll",
        &[
            "key",
            "verticalKey",
            "horizontalKey",
            "horizontalKeyRolling",
            "gainX",
            "gainY",
            "invertX",
            "invertY",
            "tapToToggleScroll",
            "sameTapTiming",
            "tapMaxMs",
            "tapMaxMotion",
        ],
    ),
    ("log", &["verbose"]),
];

/// A whole number in the range, as JSONSerialization's numbers give it (floats like 2.0
/// count; bools don't).
fn whole(v: &Value, r: RangeInclusive<i32>) -> Option<i32> {
    let x = v.as_f64()?;
    (x == x.round() && *r.start() as f64 <= x && x <= *r.end() as f64).then_some(x as i32)
}

/// A key by name, or by macOS key code.
fn key_value(v: &Value) -> Option<&'static KeyInfo> {
    v.as_str()
        .and_then(key_info_named)
        .or_else(|| whole(v, 0..=127).and_then(key_info))
}

struct Reader<'a> {
    values: HashMap<String, &'a Value>,
    warnings: Vec<String>,
}

impl<'a> Reader<'a> {
    fn get(&self, key: &str) -> Option<&'a Value> {
        self.values.get(key).copied()
    }
    fn warn(&mut self, w: String) {
        self.warnings.push(w);
    }
    fn int(&mut self, key: &str, r: RangeInclusive<i32>) -> Option<i32> {
        let v = self.get(key)?;
        if let Some(x) = whole(v, r.clone()) {
            return Some(x);
        }
        self.warn(format!(
            "{key}: expected a whole number from {} to {}, using the default",
            r.start(),
            r.end()
        ));
        None
    }
    fn double(&mut self, key: &str, r: RangeInclusive<f64>) -> Option<f64> {
        let v = self.get(key)?;
        if let Some(x) = v.as_f64().filter(|x| r.contains(x)) {
            return Some(x);
        }
        self.warn(format!(
            "{key}: expected a number from {} to {}, using the default",
            g(*r.start()),
            g(*r.end())
        ));
        None
    }
    fn bool(&mut self, key: &str) -> Option<bool> {
        let v = self.get(key)?;
        if let Some(b) = v.as_bool() {
            return Some(b);
        }
        self.warn(format!("{key}: expected true or false, using the default"));
        None
    }
    /// None: can't be used (with a warning); Some(None): null, no button.
    fn button(&mut self, v: &Value, key: &str, fallback: &str) -> Option<Option<ScrollButton>> {
        if v.is_null() {
            return Some(None);
        }
        if let Some(d) = v.as_object().filter(|d| d.len() == 2) {
            let p = d.get("usagePage").and_then(|v| whole(v, 1..=0xffff));
            let u = d.get("usage").and_then(|v| whole(v, 1..=0xffff));
            if let (Some(p), Some(u)) = (p, u) {
                if p == 0x09 && u <= 2 {
                    self.warn(format!(
                        "{key}: the left and right buttons can't be the scroll button, {fallback}"
                    ));
                    return None;
                }
                return Some(Some(ScrollButton {
                    usage_page: p,
                    usage: u,
                }));
            }
        }
        self.warn(format!(
            "{key}: expected {{ \"usagePage\": N, \"usage\": N }} or null, {fallback}"
        ));
        None
    }
    /// A device's scrollModeClicks: a list of { "usagePage": N, "usage": N, "click": "…" },
    /// or null for none. An entry that can't be used is left out.
    fn scroll_mode_clicks(&mut self, v: &Value, key: &str) -> ScrollModeClicks {
        let mut clicks = ScrollModeClicks::default();
        if v.is_null() {
            return clicks;
        }
        let Some(list) = v.as_array() else {
            self.warn(format!(
                "{key}: expected a list of {{ \"usagePage\": N, \"usage\": N, \"click\": \"…\" }}, so every button \
                 clicks as itself"
            ));
            return clicks;
        };
        for (i, item) in list.iter().enumerate() {
            let d = item.as_object().filter(|d| d.len() == 3);
            let p = d.and_then(|d| d.get("usagePage")).and_then(|v| whole(v, 1..=0xffff));
            let u = d.and_then(|d| d.get("usage")).and_then(|v| whole(v, 1..=0xffff));
            let c = d
                .and_then(|d| d.get("click"))
                .and_then(Value::as_str)
                .and_then(Click::from_raw);
            match (p, u, c) {
                (Some(p), Some(u), Some(c)) => {
                    let b = ScrollButton {
                        usage_page: p,
                        usage: u,
                    };
                    if clicks.get(b).is_none() {
                        clicks.set(b, Some(c));
                    }
                }
                _ => self.warn(format!(
                    "{key}[{i}]: expected {{ \"usagePage\": N, \"usage\": N, \"click\": \"left\", \"right\", \
                     \"middle\", \"back\" or \"forward\" }}, so it's left out"
                )),
            }
        }
        clicks
    }
    /// A device's scrollModeWheel: { "up": shortcut, "down": shortcut } (each one null to
    /// scroll), or null.
    fn scroll_mode_wheel(&mut self, v: &Value, key: &str) -> ScrollModeWheel {
        let mut wheel = ScrollModeWheel::default();
        if v.is_null() {
            return wheel;
        }
        let Some(d) = v.as_object() else {
            self.warn(format!(
                "{key}: expected {{ \"up\": …, \"down\": … }} or null, so the wheel scrolls"
            ));
            return wheel;
        };
        for (name, s) in d.iter() {
            let up = match name {
                "up" => true,
                "down" => false,
                _ => {
                    self.warn(format!("{key}.{name}: unknown setting, ignored"));
                    continue;
                }
            };
            if s.is_null() {
                continue;
            }
            match parse_shortcut(s) {
                Some(s) => match s.send_problem() {
                    Some(why) => self.warn(format!("{key}.{name}: {why}, so it scrolls")),
                    None => wheel.set(up, Some(s)),
                },
                None => self.warn(format!(
                    "{key}.{name}: expected {{ \"key\": \"U\", \"modifiers\": [\"Option\"] }} or null, so it scrolls"
                )),
            }
        }
        wheel
    }

    fn tap(&mut self, section: &str) -> TapSettings {
        let mut t = TapSettings::default();
        if let Some(v) = self.bool(&format!("{section}.tapToToggleScroll")) {
            t.toggle_scroll = v;
        }
        if let Some(v) = self.double(&format!("{section}.tapMaxMs"), 1.0..=2000.0) {
            t.max_ms = v;
        }
        if let Some(v) = self.int(&format!("{section}.tapMaxMotion"), 0..=10000) {
            t.max_motion = v;
        }
        t
    }
}

/// Parses config.json5: JSON5, so `//` and `/* */` comments, trailing commas, unquoted keys,
/// single quotes and hex numbers are allowed. Every setting is optional; a setting that can't
/// be used keeps its default and gets a warning.
pub fn parse_config(data: &[u8]) -> ConfigParse {
    let mut c = AppConfig::default();
    let root = match json5::parse(data) {
        Ok(Value::Object(o)) => o,
        Ok(_) => {
            return ConfigParse {
                config: c,
                warnings: vec!["the file must hold one { } object".into()],
                valid: false,
            }
        }
        Err(e) => {
            return ConfigParse {
                config: c,
                warnings: vec![format!("not valid JSON5: {e}")],
                valid: false,
            }
        }
    };

    let mut r = Reader {
        values: HashMap::new(),
        warnings: Vec::new(),
    };
    for (name, value) in root.iter() {
        let Some(&(_, keys)) = SECTIONS.iter().find(|s| s.0 == name) else {
            r.warn(format!("{name}: unknown section, ignored"));
            continue;
        };
        let Some(d) = value.as_object() else {
            r.warn(format!("{name}: expected {{ }}, ignored"));
            continue;
        };
        for (k, v) in d.iter() {
            if keys.contains(&k) {
                r.values.insert(format!("{name}.{k}"), v);
            } else {
                r.warn(format!("{name}.{k}: unknown setting, ignored"));
            }
        }
    }

    let id16 = 0..=0xffff;
    if let Some(v) = r.bool("general.showMenuBarIcon") {
        c.show_menu_bar_icon = v;
    }
    if let Some(v) = r.bool("general.showInDock") {
        c.show_in_dock = v;
    }
    if let Some(v) = r.bool("general.startAtLogin") {
        c.start_at_login = v;
    }

    if let Some(v) = r.int("keyboard.vendorId", id16.clone()) {
        c.keyboard_vendor_id = v;
    }
    if let Some(v) = r.get("keyboard.productIds") {
        let xs: Option<Vec<i32>> = v
            .as_array()
            .filter(|a| !a.is_empty())
            .and_then(|a| a.iter().map(|x| whole(x, id16.clone())).collect());
        match xs {
            Some(xs) => c.keyboard_product_ids = xs,
            None => r.warn(
                "keyboard.productIds: expected a list of whole numbers from 0 to 65535, using the default".into(),
            ),
        }
    }
    if let Some(v) = r.int("keyboard.autoMouseLayer", 0..=31) {
        c.auto_mouse_layer = v;
    }
    if let Some(v) = r.get("keyboard.dragScrollLayers") {
        let xs: Option<Vec<i32>> = v.as_array().and_then(|a| a.iter().map(|x| whole(x, 0..=31)).collect());
        match xs {
            Some(mut xs) => {
                xs.sort_unstable();
                xs.dedup();
                c.drag_scroll_layers = xs
            }
            None => r.warn(
                "keyboard.dragScrollLayers: expected a list of whole numbers from 0 to 31, using the default".into(),
            ),
        }
    }
    if let Some(v) = r.get("keyboard.pauseWhileRunning") {
        let s: Option<Vec<String>> = v
            .as_array()
            .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect());
        match s {
            Some(s) => c.pause_while_running = s,
            None => r.warn("keyboard.pauseWhileRunning: expected a list of strings, using the default".into()),
        }
    }

    if let Some(v) = r.get("trackballs.devices") {
        let mut list = Vec::new();
        let mut ok = v.as_array().is_some();
        for (i, item) in v.as_array().unwrap_or(&[]).iter().enumerate() {
            let d = item.as_object();
            let vid = d.and_then(|d| d.get("vendorId")).and_then(|v| whole(v, id16.clone()));
            let pid = d.and_then(|d| d.get("productId")).and_then(|v| whole(v, id16.clone()));
            match (d, vid, pid) {
                (Some(d), Some(vid), Some(pid)) => {
                    let name = d.get("name").and_then(Value::as_str).unwrap_or("");
                    let mut device = DeviceRef::new(vid, pid, name);
                    if let Some(b) = d.get("scrollButton") {
                        let key = format!("trackballs.devices[{i}].scrollButton");
                        device.scroll_button = r.button(b, &key, "so it has none").flatten();
                    }
                    if let Some(v) = d.get("scrollModeClicks") {
                        let key = format!("trackballs.devices[{i}].scrollModeClicks");
                        device.scroll_mode_clicks = r.scroll_mode_clicks(v, &key);
                    }
                    if let Some(v) = d.get("scrollModeWheel") {
                        let key = format!("trackballs.devices[{i}].scrollModeWheel");
                        device.scroll_mode_wheel = r.scroll_mode_wheel(v, &key);
                    }
                    list.push(device);
                }
                _ => ok = false,
            }
        }
        if ok {
            c.devices = list;
        } else {
            r.warn(
                "trackballs.devices: expected a list of { \"vendorId\": N, \"productId\": N, \"name\": \"…\", \
                 \"scrollButton\": … }, using the default"
                    .into(),
            );
        }
    }

    if let Some(v) = r.int("layer.activationThreshold", 1..=10000) {
        c.activation_threshold = v;
    }
    if let Some(v) = r.double("layer.activationWindowMs", 1.0..=10000.0) {
        c.activation_window_ms = v;
    }
    if let Some(v) = r.double("layer.idleTimeoutMs", 50.0..=60000.0) {
        c.idle_timeout_ms = v;
    }

    for role in ScrollKeyRole::ALL {
        let path = format!("scroll.{}", role.config_name());
        let Some(v) = r.get(&path) else { continue };
        if v.is_null() {
            role.set(&mut c, None);
        } else if let Some(k) = key_value(v) {
            if !k.usable() {
                r.warn(format!(
                    "{path}: {} is a modifier key, which can't scroll; using the default",
                    k.name
                ));
            } else if let Some(other) = c
                .scroll_key_role(k.code)
                .filter(|&o| o != role && r.get(&format!("scroll.{}", o.config_name())).is_some())
            {
                r.warn(format!(
                    "{path}: {} is already scroll.{}; ignored",
                    k.name,
                    other.config_name()
                ));
            } else {
                c.set_scroll_key(role, Some(k.code));
            }
        } else {
            r.warn(format!(
                "{path}: expected a key name such as \"F20\", a macOS key code (0-127) or null, using the default"
            ));
        }
    }
    if let Some(v) = r.get("scroll.horizontalKeyRolling") {
        match v.as_str().and_then(SidewaysRolling::from_raw) {
            Some(rolling) => c.horizontal_key_rolling = rolling,
            None => r.warn(
                "scroll.horizontalKeyRolling: expected \"sideways\", \"upMovesLeft\" or \"upMovesRight\", using the default"
                    .into(),
            ),
        }
    }
    if let Some(v) = r.double("scroll.gainX", 0.0..=100.0) {
        c.gain_x = v;
    }
    if let Some(v) = r.double("scroll.gainY", 0.0..=100.0) {
        c.gain_y = v;
    }
    if let Some(v) = r.bool("scroll.invertX") {
        c.invert_x = v;
    }
    if let Some(v) = r.bool("scroll.invertY") {
        c.invert_y = v;
    }
    c.key_tap = r.tap("scroll");
    c.button_tap = r.tap("trackballs");
    if let Some(v) = r.bool("scroll.sameTapTiming") {
        c.same_tap_timing = v;
    }
    if c.same_tap_timing {
        c.key_tap.max_ms = c.button_tap.max_ms;
        c.key_tap.max_motion = c.button_tap.max_motion;
    }
    // After the scroll keys: the shortcut can't use one.
    if let Some(v) = r.get("general.pauseShortcut").filter(|v| !v.is_null()) {
        match parse_shortcut(v) {
            Some(s) => match s.problem(&c.scroll_key_codes()) {
                Some(why) => r.warn(format!("general.pauseShortcut: {why}; ignored")),
                None => c.pause_shortcut = Some(s),
            },
            None => r.warn(
                "general.pauseShortcut: expected { \"key\": \"P\", \"modifiers\": [\"Control\", \"Option\"] } or null; ignored"
                    .into(),
            ),
        }
    }
    if let Some(v) = r.bool("log.verbose") {
        c.verbose = v;
    }
    // 0.1 settings that are now always on: accepted silently and dropped on the next save.
    let mut warnings = r.warnings;
    warnings.sort();
    ConfigParse {
        config: c,
        warnings,
        valid: true,
    }
}

/// A shortcut as config.json5 writes it: { "key": "P", "modifiers": ["Control", "Option"] }.
fn shortcut_json(s: &Shortcut) -> String {
    let k = key_info(s.key)
        .filter(|k| k.group != KeyGroup::Other)
        .map(|k| js(&k.name));
    format!(
        "{{ \"key\": {}, \"modifiers\": [{}] }}",
        k.unwrap_or_else(|| s.key.to_string()),
        s.modifier_names().iter().map(|n| js(n)).collect::<Vec<_>>().join(", ")
    )
}

/// { "key": "P", "modifiers": ["Control", "Option"] }; modifiers may be left out.
fn parse_shortcut(v: &Value) -> Option<Shortcut> {
    let d = v.as_object()?;
    let k = key_value(d.get("key")?)?;
    let mods: Vec<&str> = match d.get("modifiers") {
        None => vec![],
        Some(m) => m.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?,
    };
    let mut flags = Modifiers::NONE;
    for m in mods {
        flags |= modifier_named(&m.to_lowercase())?;
    }
    Some(Shortcut {
        key: k.code,
        modifiers: flags,
    })
}

fn modifier_named(lower: &str) -> Option<Modifiers> {
    Some(match lower {
        "control" | "ctrl" => Modifiers::CONTROL,
        "option" | "alt" | "opt" => Modifiers::OPTION,
        "shift" => Modifiers::SHIFT,
        "command" | "cmd" => Modifiers::COMMAND,
        _ => return None,
    })
}

// MARK: - Writing

/// A JSON string, as JSONSerialization writes one (slashes left alone).
fn js(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn ms(d: f64) -> String {
    if d == d.round() {
        (d as i64).to_string()
    } else {
        g(d)
    }
}

fn gain(d: f64) -> String {
    if d == d.round() {
        c_format(c"%.1f", d)
    } else {
        g(d)
    }
}

fn hex(v: i32) -> String {
    format!("0x{v:04x}")
}

/// config.json5 as the app writes it: every setting, each with a comment saying what it does.
pub fn render_config(c: &AppConfig) -> String {
    let products = c
        .keyboard_product_ids
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let products_hex = c
        .keyboard_product_ids
        .iter()
        .map(|&p| hex(p))
        .collect::<Vec<_>>()
        .join(", ");
    let button = |b: &Option<ScrollButton>| match b {
        None => "null,".to_string(),
        Some(b) => format!(
            "{{ \"usagePage\": {}, \"usage\": {} }},  // {}",
            b.usage_page,
            b.usage,
            b.description()
        ),
    };
    let clicks = |m: &ScrollModeClicks| {
        if m.is_empty() {
            return "[],".to_string();
        }
        let items: Vec<String> = m
            .iter()
            .map(|(b, c)| {
                format!(
                    "          {{ \"usagePage\": {}, \"usage\": {}, \"click\": {} }},  // {}",
                    b.usage_page,
                    b.usage,
                    js(c.raw_value()),
                    b.description()
                )
            })
            .collect();
        format!("[\n{}\n        ],", items.join("\n"))
    };
    let wheel = |w: &ScrollModeWheel| {
        if w.is_empty() {
            return "null,".to_string();
        }
        let line = |name: &str, s: Option<Shortcut>| match s {
            None => format!("          \"{name}\": null,"),
            Some(s) => format!("          \"{name}\": {},  // {}", shortcut_json(&s), s.display()),
        };
        format!("{{\n{}\n{}\n        }},", line("up", w.up), line("down", w.down))
    };
    let devices = if c.devices.is_empty() {
        "[]".to_string()
    } else {
        let items: Vec<String> = c
            .devices
            .iter()
            .map(|d| {
                format!(
                    "      {{\n        \"vendorId\": {}, \"productId\": {},  // {}\n        \"name\": {},\n        \"scrollButton\": {}\n        \"scrollModeClicks\": {}\n        \"scrollModeWheel\": {}\n      }},",
                    d.vendor_id,
                    d.product_id,
                    d.key(),
                    js(&d.name),
                    button(&d.scroll_button),
                    clicks(&d.scroll_mode_clicks),
                    wheel(&d.scroll_mode_wheel)
                )
            })
            .collect();
        format!("[\n{}\n    ]", items.join("\n"))
    };
    let shortcut = match &c.pause_shortcut {
        None => "null,".to_string(),
        Some(s) => format!("{},  // {}", shortcut_json(s), s.display()),
    };
    let key = |code: Option<i32>| match code {
        None => "null,".to_string(),
        Some(k) => match key_info(k).filter(|i| i.group != KeyGroup::Other) {
            Some(info) => js(&info.name) + ",",
            None => format!("{k},  // {}", key_name(k)),
        },
    };
    let pause_while_running = c
        .pause_while_running
        .iter()
        .map(|s| js(s))
        .collect::<Vec<_>>()
        .join(", ");

    format!(
        r#"// Auto-Mouse Helper settings. The app keeps this file up to date when you change a
// setting in its window, and picks up edits made here within a moment. Comments you add
// are not kept: the app rewrites the file in this form.
//
// JSON5: JSON with comments and trailing commas allowed. Every setting is optional; one
// that is missing or can't be used keeps its default, and the app's window lists why.
{{
  "general": {{
    // Show the helper's icon in the menu bar. The ring in its middle fills with green while the
    // Auto-Mouse Layer is on.
    "showMenuBarIcon": {show_menu_bar_icon},
    // Show the helper in the Dock and the app switcher while it runs.
    "showInDock": {show_in_dock},
    // Start the helper when you log in.
    "startAtLogin": {start_at_login},
    // A keyboard shortcut that pauses and resumes the helper from anywhere (null: none).
    // "key" is a key name or macOS key code; "modifiers" any of "Control", "Option",
    // "Shift" and "Command". F-keys work without modifiers.
    "pauseShortcut": {shortcut}
  }},

  "keyboard": {{
    // USB vendor ID of the keyboard ({vendor_hex}, {keyboard_name}). Dygma's is 13807 (0x35ef),
    // switched over Focus; ZSA's is 12951 (0x3297), switched over Oryx's protocol.
    "vendorId": {vendor},
    // USB product IDs to look for ({products_hex}). The Defy's are 16 (wired) and 18
    // (wireless), the Voyager's 6519 (0x1977) and the Moonlander's 6505 (0x1969).
    "productIds": [{products}],
    // The Auto-Mouse Layer, counted from 0 as the keyboard does: the base layer is 0{layer_note}.
    "autoMouseLayer": {layer},
    // ZSA keyboards, optional: layers the helper never switches to, but watches for. While
    // a layer key holds the keyboard on one, the trackballs scroll (Drag Scroll), as the
    // Navigator does on its Drag Scroll layers in Oryx. The Auto-Mouse Layer is left out.
    "dragScrollLayers": [{drag_scroll_layers}],
    // Apps that need the keyboard's connection; the helper lets go while one runs.
    "pauseWhileRunning": [{pause_while_running}],
  }},

  "trackballs": {{
    // The mice and trackballs whose movement turns on the Auto-Mouse Layer, and that can
    // scroll. Each one's scrollButton (null: none) is for Drag Scroll while held and Toggle
    // Scroll when tapped. An ordinary mouse button (usagePage 9) stops clicking on that
    // device; the left and right buttons can't be used. In Scroll Mode, its scrollModeClicks
    // turn its buttons (usagePage and usage, as for scrollButton) into other clicks: "left",
    // "right", "middle", "back" (mouse 4) or "forward" (mouse 5). The others click as usual.
    // Its scrollModeWheel sends a shortcut (as for pauseShortcut, but modifiers are optional)
    // for each notch the wheel turns "up" or "down" in Scroll Mode, instead of scrolling;
    // null scrolls.
    "devices": {devices},
    // Toggle Scroll: tap a scroll button to stay in Scroll Mode until the next press of a
    // scroll button or a scroll key.
    "tapToToggleScroll": {button_toggle},
    // A press shorter than this many milliseconds...
    "tapMaxMs": {button_max_ms},
    // ...with at most this much ball movement counts as a tap.
    "tapMaxMotion": {button_max_motion},
  }},

  "layer": {{
    // Ball movement (|x| + |y|, in device counts) that switches to the layer...
    "activationThreshold": {activation_threshold},
    // ...within this many milliseconds. Smaller bumps of the ball are ignored.
    "activationWindowMs": {activation_window_ms},
    // The idle timeout: leave the layer after this many milliseconds without ball
    // movement or clicks.
    "idleTimeoutMs": {idle_timeout_ms},
  }},

  "scroll": {{
    // The scroll key: Drag Scroll while held, Toggle Scroll when tapped. A key name such
    // as "F20" or "Page Down", a macOS key code (0-127), or null for none. F13 to F20 type
    // nothing on a Mac. The helper swallows the key, so apps never see it.
    "key": {scroll_key}
    // Keys that scroll in one direction only, instead of or as well as "key" (null: none).
    "verticalKey": {vertical_key}
    "horizontalKey": {horizontal_key}
    // What horizontalKey scrolls with: "sideways" (rolling the ball sideways),
    // "upMovesLeft" (rolling it up moves the page left, down moves it right) or
    // "upMovesRight". With either of the last two, invertX doesn't apply to it.
    "horizontalKeyRolling": {rolling},
    // Up and down: pixels scrolled per count of ball movement, and whether to reverse
    // (false: the content follows the ball, as on a trackpad).
    "gainY": {gain_y},
    "invertY": {invert_y},
    // Sideways, the same.
    "gainX": {gain_x},
    "invertX": {invert_x},
    // Toggle Scroll: tap a scroll key to stay in Scroll Mode until the next press of a
    // scroll key or a scroll button.
    "tapToToggleScroll": {key_toggle},
    // true: the keys use the scroll buttons' tapMaxMs and tapMaxMotion (in "trackballs"),
    // and the two below are kept the same as those.
    "sameTapTiming": {same_tap_timing},
    // A press shorter than this many milliseconds...
    "tapMaxMs": {key_max_ms},
    // ...with at most this much ball movement counts as a tap.
    "tapMaxMotion": {key_max_motion},
  }},

  "log": {{
    // Log every layer change, scroll change and trackball button press to
    // ~/Library/Logs/auto-mouse-helper.log.
    "verbose": {verbose},
  }},
}}
"#,
        show_menu_bar_icon = c.show_menu_bar_icon,
        show_in_dock = c.show_in_dock,
        start_at_login = c.start_at_login,
        vendor_hex = hex(c.keyboard_vendor_id),
        vendor = c.keyboard_vendor_id,
        keyboard_name = c.keyboard_name(),
        layer_note = match c.keyboard_maker() {
            KeyboardMaker::Dygma => format!(
                ".\n    // Bazecor counts from 1, so this is Bazecor's layer {}",
                c.auto_mouse_layer + 1
            ),
            KeyboardMaker::Zsa => String::new(),
        },
        layer = c.auto_mouse_layer,
        drag_scroll_layers = c
            .drag_scroll_layers
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        button_toggle = c.button_tap.toggle_scroll,
        button_max_ms = ms(c.button_tap.max_ms),
        button_max_motion = c.button_tap.max_motion,
        activation_threshold = c.activation_threshold,
        activation_window_ms = ms(c.activation_window_ms),
        idle_timeout_ms = ms(c.idle_timeout_ms),
        scroll_key = key(c.scroll_key),
        vertical_key = key(c.vertical_scroll_key),
        horizontal_key = key(c.horizontal_scroll_key),
        rolling = js(c.horizontal_key_rolling.raw_value()),
        gain_y = gain(c.gain_y),
        invert_y = c.invert_y,
        gain_x = gain(c.gain_x),
        invert_x = c.invert_x,
        key_toggle = c.key_tap.toggle_scroll,
        same_tap_timing = c.same_tap_timing,
        key_max_ms = ms(c.key_tap.max_ms),
        key_max_motion = c.key_tap.max_motion,
        verbose = c.verbose,
    )
}

/// One line per setting, for `--check-config` and the log.
pub fn describe_config(c: &AppConfig) -> Vec<String> {
    let trackballs = if c.devices.is_empty() {
        "none".to_string()
    } else {
        c.devices
            .iter()
            .map(|d| {
                format!(
                    "{} ({}, scroll button: {}{})",
                    if d.name.is_empty() { "?" } else { &d.name },
                    d.key(),
                    d.scroll_button
                        .map(|b| b.description())
                        .unwrap_or_else(|| "none".into()),
                    {
                        let mut s: Vec<String> = Vec::new();
                        if !d.scroll_mode_clicks.is_empty() {
                            s.push(d.scroll_mode_clicks.describe());
                        }
                        s.extend(d.scroll_mode_wheel.describe());
                        if s.is_empty() {
                            String::new()
                        } else {
                            format!(", in Scroll Mode {}", s.join(", "))
                        }
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    vec![
        format!(
            "general: menu bar icon {}, Dock {}, start at login {}, pause shortcut {}",
            c.show_menu_bar_icon,
            c.show_in_dock,
            c.start_at_login,
            c.pause_shortcut.map(|s| s.display()).unwrap_or_else(|| "none".into())
        ),
        format!(
            "keyboard: {} {:04x}:{}, layer {}, drag scroll layers {:?}, pause while running {}",
            c.keyboard_name(),
            c.keyboard_vendor_id,
            c.keyboard_product_ids
                .iter()
                .map(|p| format!("{p:04x}"))
                .collect::<Vec<_>>()
                .join("/"),
            c.auto_mouse_layer,
            c.drag_scroll_layers,
            swift_string_array(&c.pause_while_running)
        ),
        format!("trackballs: {trackballs}, {}", tap_text(&c.button_tap)),
        format!(
            "layer: threshold {}, window {} ms, idle {} ms",
            c.activation_threshold, c.activation_window_ms as i64, c.idle_timeout_ms as i64
        ),
        format!(
            "scroll: key {}, up/down key {}, sideways key {} ({}), gain {}/{}, invert {}/{}, {}{}",
            key_name(c.scroll_key),
            key_name(c.vertical_scroll_key),
            key_name(c.horizontal_scroll_key),
            c.horizontal_key_rolling.raw_value(),
            swift_double(c.gain_x),
            swift_double(c.gain_y),
            c.invert_x,
            c.invert_y,
            tap_text(&c.key_tap),
            if c.same_tap_timing { " (same timing)" } else { "" }
        ),
        format!("log: verbose {}", c.verbose),
    ]
}

fn tap_text(t: &TapSettings) -> String {
    format!(
        "Toggle Scroll {} (< {} ms, motion <= {})",
        t.toggle_scroll, t.max_ms as i64, t.max_motion
    )
}
