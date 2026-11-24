//! The Defy's keymap: what each key code means (Bazecor's numbering), and where each key
//! sits, for drawing a layer. Ported from the author's Defy web panel.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use crate::config::ScrollKeyRole;
use crate::keys::key_info;

pub const KEYS_PER_LAYER: usize = 80;
pub const TRANSPARENT: i32 = 65535;

// The click codes the app can put on a key.
pub const LEFT_CLICK: i32 = 20545;
pub const RIGHT_CLICK: i32 = 20546;
pub const MIDDLE_CLICK: i32 = 20548;
pub const BACK_CLICK: i32 = 20552;
pub const FORWARD_CLICK: i32 = 20560;
pub const CLICKS: [(i32, &str); 5] = [
    (LEFT_CLICK, "Left click"),
    (RIGHT_CLICK, "Right click"),
    (MIDDLE_CLICK, "Middle click"),
    (BACK_CLICK, "Back (mouse 4)"),
    (FORWARD_CLICK, "Forward (mouse 5)"),
];

/// The keymap code (a HID usage) that makes a Defy key send this macOS key code, so it can
/// act as the scroll key. None for modifiers and media keys.
pub fn hid_code_for_mac_key(k: i32) -> Option<i32> {
    key_info(k)?.hid
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyKind {
    None,
    Transparent,
    Plain,
    Mod,
    Superkey,
    Dual,
    Layer,
    Mouse,
    Other,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KeyLabel {
    pub main: String,
    pub top: String,
    pub sub: String,
    pub kind: KeyKind,
    pub desc: String,
}

impl KeyLabel {
    fn new(main: impl Into<String>, kind: KeyKind, desc: impl Into<String>) -> Self {
        KeyLabel {
            main: main.into(),
            top: String::new(),
            sub: String::new(),
            kind,
            desc: desc.into(),
        }
    }
    fn top(mut self, top: impl Into<String>) -> Self {
        self.top = top.into();
        self
    }
    fn sub(mut self, sub: impl Into<String>) -> Self {
        self.sub = sub.into();
        self
    }
}

// MARK: labels

fn short_names() -> &'static HashMap<i32, String> {
    static M: OnceLock<HashMap<i32, String>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m = HashMap::new();
        for i in 0..26 {
            m.insert(4 + i, char::from(b'A' + i as u8).to_string());
        }
        for (i, d) in "1234567890".chars().enumerate() {
            m.insert(30 + i as i32, d.to_string());
        }
        for i in 0..12 {
            m.insert(58 + i, format!("F{}", i + 1));
            m.insert(104 + i, format!("F{}", i + 13));
        }
        for i in 0..9 {
            m.insert(89 + i, format!("KP{}", i + 1));
        }
        let extra: &[(i32, &str)] = &[
            (40, "⏎"),
            (41, "Esc"),
            (42, "⌫"),
            (43, "Tab"),
            (44, "Space"),
            (45, "-"),
            (46, "="),
            (47, "["),
            (48, "]"),
            (49, "\\"),
            (50, "#"),
            (51, ";"),
            (52, "'"),
            (53, "`"),
            (54, ","),
            (55, "."),
            (56, "/"),
            (57, "Caps"),
            (70, "PrtSc"),
            (71, "ScrLk"),
            (72, "Pause"),
            (73, "Ins"),
            (74, "Home"),
            (75, "PgUp"),
            (76, "⌦"),
            (77, "End"),
            (78, "PgDn"),
            (79, "→"),
            (80, "←"),
            (81, "↓"),
            (82, "↑"),
            (83, "NumLk"),
            (84, "KP/"),
            (85, "KP*"),
            (86, "KP-"),
            (87, "KP+"),
            (88, "KP⏎"),
            (98, "KP0"),
            (99, "KP."),
            (100, "ISO\\"),
            (101, "Menu"),
            (102, "Power"),
            (103, "KP="),
            (127, "Mute"),
            (128, "Vol+"),
            (129, "Vol−"),
            (224, "⌃"),
            (225, "⇧"),
            (226, "⌥"),
            (227, "⌘"),
            (228, "R⌃"),
            (229, "R⇧"),
            (230, "R⌥"),
            (231, "R⌘"),
        ];
        for &(k, v) in extra {
            m.insert(k, v.to_string());
        }
        m
    })
}

fn long_name(k: i32) -> Option<&'static str> {
    Some(match k {
        40 => "Enter",
        41 => "Escape",
        42 => "Backspace",
        44 => "Space",
        57 => "Caps Lock",
        70 => "Print Screen",
        71 => "Scroll Lock",
        73 => "Insert",
        75 => "Page Up",
        76 => "Delete",
        78 => "Page Down",
        79 => "Right arrow",
        80 => "Left arrow",
        81 => "Down arrow",
        82 => "Up arrow",
        83 => "Num Lock",
        101 => "Menu",
        224 => "Left Control",
        225 => "Left Shift",
        226 => "Left Option",
        227 => "Left Command",
        228 => "Right Control",
        229 => "Right Shift",
        230 => "Right Option",
        231 => "Right Command",
        _ => return None,
    })
}

fn shifted(k: i32) -> Option<&'static str> {
    Some(match k {
        30 => "!",
        31 => "@",
        32 => "#",
        33 => "$",
        34 => "%",
        35 => "^",
        36 => "&",
        37 => "*",
        38 => "(",
        39 => ")",
        45 => "_",
        46 => "+",
        47 => "{",
        48 => "}",
        49 => "|",
        51 => ":",
        52 => "\"",
        53 => "~",
        54 => "<",
        55 => ">",
        56 => "?",
        _ => return None,
    })
}

fn s(k: i32) -> String {
    short_names().get(&k).cloned().unwrap_or_else(|| format!("0x{k:x}"))
}

fn l(k: i32) -> String {
    long_name(k)
        .map(str::to_string)
        .or_else(|| short_names().get(&k).cloned())
        .unwrap_or_else(|| format!("HID usage 0x{k:x}"))
}

const MODS: [(i32, &str, &str); 5] = [
    (1, "⌃", "Control"),
    (2, "⌥", "Option"),
    (4, "R⌥", "Right Option"),
    (8, "⇧", "Shift"),
    (16, "⌘", "Command"),
];

fn mod_sym(f: i32) -> String {
    match f {
        11 => "Meh ".into(),
        27 => "Hyper ".into(),
        _ => MODS.iter().filter(|m| f & m.0 != 0).map(|m| m.1).collect(),
    }
}

fn mod_long(f: i32) -> String {
    match f {
        11 => "Meh (Control+Option+Shift)".into(),
        27 => "Hyper (Control+Option+Shift+Command)".into(),
        _ => MODS
            .iter()
            .filter(|m| f & m.0 != 0)
            .map(|m| m.2)
            .collect::<Vec<_>>()
            .join("+"),
    }
}

fn media(c: i32) -> Option<(&'static str, &'static str)> {
    Some(match c {
        18552 => ("Cam", "Camera"),
        18834 => ("Calc", "Calculator"),
        19682 => ("Mute", "Mute"),
        22709 => ("⏭", "Next track"),
        22710 => ("⏮", "Previous track"),
        22711 => ("⏹", "Stop"),
        22712 => ("⏏", "Eject"),
        22713 => ("Shfl", "Shuffle"),
        22733 => ("⏯", "Play / pause"),
        23663 => ("☀+", "Brightness up"),
        23664 => ("☀−", "Brightness down"),
        23785 => ("Vol+", "Volume up"),
        23786 => ("Vol−", "Volume down"),
        _ => return None,
    })
}

fn mouse(c: i32) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match c {
        20481 => ("↑", "move", "Mouse up"),
        20482 => ("↓", "move", "Mouse down"),
        20484 => ("←", "move", "Mouse left"),
        20488 => ("→", "move", "Mouse right"),
        20497 => ("↑", "wheel", "Wheel up"),
        20498 => ("↓", "wheel", "Wheel down"),
        20500 => ("←", "wheel", "Wheel left"),
        20504 => ("→", "wheel", "Wheel right"),
        20545 => ("Left", "click", "Left click"),
        20546 => ("Right", "click", "Right click"),
        20548 => ("Mid", "click", "Middle click"),
        20552 => ("Back", "click", "Back button (mouse 4)"),
        20560 => ("Fwd", "click", "Forward button (mouse 5)"),
        20517 => ("↖", "warp", "Warp north-west"),
        20518 => ("↙", "warp", "Warp south-west"),
        20521 => ("↗", "warp", "Warp north-east"),
        20522 => ("↘", "warp", "Warp south-east"),
        20576 => ("End", "warp", "Warp end"),
        _ => return None,
    })
}

fn special(c: i32) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match c {
        17152 => ("Next", "LED", "Next LED effect"),
        17153 => ("Prev", "LED", "Previous LED effect"),
        17154 => ("On/Off", "LED", "Toggle LEDs"),
        20865 => ("Off", "power", "Shut down"),
        20866 => ("Sleep", "power", "Sleep"),
        54108 => ("Batt", "battery", "Battery level"),
        54109 => ("Pair", "Bluetooth", "Bluetooth pairing"),
        54111 => ("Energy", "status", "Energy status"),
        54112 => ("RF", "status", "RF status / layer lens"),
        54113 => ("Lens", "overlay", "Layer lens tap"),
        54114 => ("Lens", "overlay", "Layer lens hold"),
        _ => return None,
    })
}

const ONE_SHOT_MODS: [(&str, &str); 8] = [
    ("⌃", "Control"),
    ("⇧", "Shift"),
    ("⌥", "Option"),
    ("⌘", "Command"),
    ("R⌃", "Right Control"),
    ("R⇧", "Right Shift"),
    ("R⌥", "Right Option"),
    ("R⌘", "Right Command"),
];

const DUAL: [(i32, &str, &str); 5] = [
    (49169, "⌃", "Control"),
    (49425, "⇧", "Shift"),
    (49681, "⌥", "Option"),
    (49937, "⌘", "Command"),
    (50705, "R⌥", "Right Option"),
];

/// What a key code does, with a key that sends a scroll key marked as one. `superkeys` (from
/// superkeys.map) lets superkeys show their tap action.
pub fn label(c: i32, superkeys: &[Vec<i32>], layers: usize, scroll_keys: &BTreeMap<i32, ScrollKeyRole>) -> KeyLabel {
    let mut l = decode(c, superkeys, layers);
    if let Some(r) = scroll_keys.get(&c) {
        l.top = r.tag().into();
        l.kind = KeyKind::Mouse;
        l.desc = format!("{} ({})", r.title(), l.desc);
    }
    l
}

/// What a key code does. `superkeys` (from superkeys.map) lets superkeys show their actions;
/// `layers` is how many layers the keyboard has (the Swift default was 10).
pub fn decode(c: i32, superkeys: &[Vec<i32>], layers: usize) -> KeyLabel {
    match c {
        0 | 1 => return KeyLabel::new("", KeyKind::None, "No key (does nothing)"),
        65535 => return KeyLabel::new("▽", KeyKind::Transparent, "Transparent: the key from the layer below"),
        2..=255 => return KeyLabel::new(s(c), KeyKind::Plain, l(c)),
        2530 => return KeyLabel::new("Meh", KeyKind::Mod, "Meh (Control+Option+Shift)"),
        3043 => return KeyLabel::new("Hyper", KeyKind::Mod, "Hyper (Control+Option+Shift+Command)"),
        256..=8191 => {
            let (f, k) = (c >> 8, c & 255);
            if f == 8 {
                if let Some(sh) = shifted(k) {
                    return KeyLabel::new(sh, KeyKind::Mod, format!("{sh} (Shift+{})", l(k)));
                }
            }
            return KeyLabel::new(mod_sym(f) + &s(k), KeyKind::Mod, format!("{}+{}", mod_long(f), l(k)));
        }
        _ => {}
    }
    if let Some((m, t, d)) = special(c) {
        return KeyLabel::new(m, KeyKind::Other, d).top(t);
    }
    if (17408..=17417).contains(&c) {
        let n = c - 17408 + 1;
        return KeyLabel::new(format!("L{n}"), KeyKind::Layer, format!("Lock layer {n} on")).top("lock");
    }
    if (17450..=17459).contains(&c) {
        let n = c - 17450 + 1;
        return KeyLabel::new(format!("L{n}"), KeyKind::Layer, format!("Layer {n} while held")).top("hold");
    }
    if (17492..=17501).contains(&c) {
        let n = c - 17492 + 1;
        return KeyLabel::new(format!("L{n}"), KeyKind::Layer, format!("Move to layer {n}")).top("go to");
    }
    if let Some((m, d)) = media(c) {
        return KeyLabel::new(m, KeyKind::Other, d).top("media");
    }
    if let Some((m, t, d)) = mouse(c) {
        return KeyLabel::new(m, KeyKind::Mouse, d).top(t);
    }
    if (49153..=49160).contains(&c) {
        let (sym, n) = ONE_SHOT_MODS[(c - 49153) as usize];
        return KeyLabel::new(sym, KeyKind::Mod, format!("One-shot {n}")).top("one-shot");
    }
    if (49161..=49168).contains(&c) {
        let n = c - 49161 + 1;
        return KeyLabel::new(format!("L{n}"), KeyKind::Layer, format!("One-shot layer {n}")).top("one-shot");
    }
    for (base, sym, name) in DUAL {
        if c >= base && c < base + 256 {
            let k = c - base;
            return KeyLabel::new(s(k), KeyKind::Dual, format!("{} on tap, {name} on hold", l(k)))
                .sub(format!("hold {sym}"));
        }
    }
    if c >= 51218 && (c as i64) < 51218 + 256 * layers as i64 {
        let (n, k) = ((c - 51218) / 256, (c - 51218) % 256);
        return KeyLabel::new(
            s(k),
            KeyKind::Layer,
            format!("{} on tap, layer {} on hold", l(k), n + 1),
        )
        .sub(format!("hold L{}", n + 1));
    }
    if (53852..53980).contains(&c) {
        let n = c - 53852 + 1;
        return KeyLabel::new(format!("M{n}"), KeyKind::Other, format!("Macro {n}")).top("macro");
    }
    if (53980..54108).contains(&c) {
        let n = (c - 53980) as usize;
        let acts: &[i32] = superkeys.get(n).map(Vec::as_slice).unwrap_or(&[]);
        let valid = |a: i32| a != 0 && a != 1;
        let tap = acts.first().filter(|&&a| valid(a)).map(|&a| decode(a, &[], layers));
        let hold = acts.get(1).filter(|&&a| valid(a)).map(|&a| decode(a, &[], layers));
        let main = tap
            .as_ref()
            .or(hold.as_ref())
            .map(|l| l.main.clone())
            .unwrap_or_else(|| "SK".into());
        let sub = match (&tap, &hold) {
            (Some(_), Some(h)) => format!("hold {}", h.main),
            _ => String::new(),
        };
        let mut desc = format!("Superkey {}", n + 1);
        if let Some(t) = &tap {
            desc += &format!(": {} on tap", t.desc);
        }
        if let Some(h) = &hold {
            desc += &format!(", {} on hold", h.desc);
        }
        return KeyLabel::new(main, KeyKind::Superkey, desc)
            .top(format!("SK {}", n + 1))
            .sub(sub);
    }
    KeyLabel::new(format!("#{c}"), KeyKind::Other, format!("Code {c}"))
}

/// superkeys.map: up to 5 actions per superkey, each ended by 0, the list by 0 0.
pub fn split_superkeys(flat: &[i32]) -> Vec<Vec<i32>> {
    let mut groups = Vec::new();
    let mut cur = Vec::new();
    for &v in flat {
        if v == 0 {
            if cur.is_empty() {
                break;
            }
            groups.push(std::mem::take(&mut cur));
        } else {
            cur.push(v);
        }
    }
    groups
}

// MARK: geometry

/// Centre and size in key units, rotation in degrees.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct KeyGeometry {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rotation: f64,
    /// "left" or "right"
    pub side: &'static str,
}

/// Width of the drawing in key units; the right half mirrors the left at this width.
pub const WIDTH: f64 = 16.4;
pub const HEIGHT: f64 = 7.35;

/// Position of every Defy key (keymap index → geometry). Main keys: index = row * 16 +
/// column (left columns 0-6, right 9-15; row 3 has no inner key). Thumbs: 64-71 left,
/// 72-79 right (72 + k mirrors 71 - k).
pub fn geometry() -> &'static BTreeMap<usize, KeyGeometry> {
    static G: OnceLock<BTreeMap<usize, KeyGeometry>> = OnceLock::new();
    G.get_or_init(|| {
        let stagger = |col: usize| match col {
            0 | 1 | 14 | 15 => 0.6,
            2 | 4 | 5 | 10 | 11 | 13 => 0.25,
            6 | 9 => 0.75,
            _ => 0.0,
        };
        // index → (x, y, w, h, rotation)
        type Thumb = (usize, (f64, f64, f64, f64, f64));
        let thumbs: [Thumb; 8] = [
            (64, (3.7, 4.72, 1.2, 0.88, 2.0)),
            (65, (4.88, 4.76, 0.94, 0.88, 5.0)),
            (66, (5.92, 4.93, 0.98, 0.9, 14.0)),
            (67, (6.74, 5.38, 0.94, 0.9, 38.0)),
            (71, (3.74, 5.66, 1.16, 0.86, 4.0)),
            (70, (4.84, 5.72, 0.94, 0.86, 9.0)),
            (69, (5.84, 6.02, 0.94, 0.88, 25.0)),
            (68, (6.74, 6.68, 1.22, 0.9, 45.0)),
        ];
        let mut g = BTreeMap::new();
        for row in 0..4 {
            for col in (0..=15).filter(|&c| c != 7 && c != 8) {
                if row == 3 && (col == 6 || col == 9) {
                    continue;
                }
                let x = if col <= 6 { col as f64 } else { 9.4 + (col - 9) as f64 };
                g.insert(
                    row * 16 + col,
                    KeyGeometry {
                        x: x + 0.5,
                        y: row as f64 + stagger(col) + 0.5,
                        w: 0.92,
                        h: 0.92,
                        rotation: 0.0,
                        side: if col <= 6 { "left" } else { "right" },
                    },
                );
            }
        }
        // Drawn a little smaller than measured, so neighbours don't touch.
        for (i, t) in thumbs {
            let (w, h) = (t.2 * 0.92, t.3 * 0.92);
            g.insert(
                i,
                KeyGeometry {
                    x: t.0,
                    y: t.1,
                    w,
                    h,
                    rotation: t.4,
                    side: "left",
                },
            );
            g.insert(
                72 + (71 - i),
                KeyGeometry {
                    x: WIDTH - t.0,
                    y: t.1,
                    w,
                    h,
                    rotation: -t.4,
                    side: "right",
                },
            );
        }
        g
    })
}
