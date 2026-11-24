//! Every macOS virtual key code (0-127), with a name, a group for the key picker and the
//! Defy keymap code (a HID usage) that sends it.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::util;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum KeyGroup {
    Silent,
    Function,
    Letters,
    Digits,
    Punctuation,
    Editing,
    Keypad,
    Media,
    International,
    Modifiers,
    Other,
}

impl KeyGroup {
    pub const ALL: [KeyGroup; 11] = [
        KeyGroup::Silent,
        KeyGroup::Function,
        KeyGroup::Letters,
        KeyGroup::Digits,
        KeyGroup::Punctuation,
        KeyGroup::Editing,
        KeyGroup::Keypad,
        KeyGroup::Media,
        KeyGroup::International,
        KeyGroup::Modifiers,
        KeyGroup::Other,
    ];

    pub fn id(self) -> i32 {
        self as i32
    }

    pub fn title(self) -> &'static str {
        match self {
            KeyGroup::Silent => "Keys that type nothing on a Mac (best)",
            KeyGroup::Function => "Function keys",
            KeyGroup::Letters => "Letters",
            KeyGroup::Digits => "Numbers",
            KeyGroup::Punctuation => "Punctuation",
            KeyGroup::Editing => "Editing and navigation",
            KeyGroup::Keypad => "Keypad",
            KeyGroup::Media => "Media",
            KeyGroup::International => "Japanese keyboards",
            KeyGroup::Modifiers => "Modifiers (can't be used)",
            KeyGroup::Other => "Other key codes",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KeyInfo {
    /// macOS virtual key code
    pub code: i32,
    pub name: String,
    pub group: KeyGroup,
    pub aliases: Vec<&'static str>,
    /// The Defy keymap code that sends this key, if it has a plain one.
    pub hid: Option<i32>,
}

impl KeyInfo {
    pub fn id(&self) -> i32 {
        self.code
    }
    /// Modifier keys reach the app as flag changes, not presses, so they can't scroll.
    pub fn usable(&self) -> bool {
        self.group != KeyGroup::Modifiers
    }
    pub fn silent(&self) -> bool {
        self.group == KeyGroup::Silent
    }
    pub fn note(&self) -> Option<&'static str> {
        match self.group {
            KeyGroup::Silent => Some("types nothing"),
            KeyGroup::Modifiers => Some("can't be used"),
            KeyGroup::Media => Some("often sent as a media key"),
            KeyGroup::Other => Some("no standard key"),
            _ => None,
        }
    }
}

type Row = (&'static str, i32, Option<i32>, &'static [&'static str]);

const SILENT: &[Row] = &[
    ("F13", 105, Some(104), &[]),
    ("F14", 107, Some(105), &[]),
    ("F15", 113, Some(106), &[]),
    ("F16", 106, Some(107), &[]),
    ("F17", 64, Some(108), &[]),
    ("F18", 79, Some(109), &[]),
    ("F19", 80, Some(110), &[]),
    ("F20", 90, Some(111), &[]),
];

const FUNCTION: &[Row] = &[
    ("F1", 122, Some(58), &[]),
    ("F2", 120, Some(59), &[]),
    ("F3", 99, Some(60), &[]),
    ("F4", 118, Some(61), &[]),
    ("F5", 96, Some(62), &[]),
    ("F6", 97, Some(63), &[]),
    ("F7", 98, Some(64), &[]),
    ("F8", 100, Some(65), &[]),
    ("F9", 101, Some(66), &[]),
    ("F10", 109, Some(67), &[]),
    ("F11", 103, Some(68), &[]),
    ("F12", 111, Some(69), &[]),
];

/// Letters in alphabetical order, with their macOS key codes.
const LETTERS: &[(char, i32)] = &[
    ('A', 0),
    ('B', 11),
    ('C', 8),
    ('D', 2),
    ('E', 14),
    ('F', 3),
    ('G', 5),
    ('H', 4),
    ('I', 34),
    ('J', 38),
    ('K', 40),
    ('L', 37),
    ('M', 46),
    ('N', 45),
    ('O', 31),
    ('P', 35),
    ('Q', 12),
    ('R', 15),
    ('S', 1),
    ('T', 17),
    ('U', 32),
    ('V', 9),
    ('W', 13),
    ('X', 7),
    ('Y', 16),
    ('Z', 6),
];

const DIGITS: &[Row] = &[
    ("1", 18, Some(30), &[]),
    ("2", 19, Some(31), &[]),
    ("3", 20, Some(32), &[]),
    ("4", 21, Some(33), &[]),
    ("5", 23, Some(34), &[]),
    ("6", 22, Some(35), &[]),
    ("7", 26, Some(36), &[]),
    ("8", 28, Some(37), &[]),
    ("9", 25, Some(38), &[]),
    ("0", 29, Some(39), &[]),
];

const PUNCTUATION: &[Row] = &[
    ("Grave (`)", 50, Some(53), &["`", "Grave", "Backtick", "Tilde"]),
    ("Minus (-)", 27, Some(45), &["-", "Minus", "Hyphen"]),
    ("Equals (=)", 24, Some(46), &["=", "Equals"]),
    ("Left Bracket ([)", 33, Some(47), &["[", "Left Bracket"]),
    ("Right Bracket (])", 30, Some(48), &["]", "Right Bracket"]),
    ("Backslash (\\)", 42, Some(49), &["\\", "Backslash"]),
    ("Semicolon (;)", 41, Some(51), &[";", "Semicolon"]),
    ("Quote (')", 39, Some(52), &["'", "Quote", "Apostrophe"]),
    ("Comma (,)", 43, Some(54), &[",", "Comma"]),
    ("Period (.)", 47, Some(55), &[".", "Period", "Dot"]),
    ("Slash (/)", 44, Some(56), &["/", "Slash"]),
    ("Section (§)", 10, Some(100), &["§", "Section", "ISO Section"]),
];

const EDITING: &[Row] = &[
    ("Return", 36, Some(40), &["Enter"]),
    ("Tab", 48, Some(43), &[]),
    ("Space", 49, Some(44), &["Spacebar"]),
    ("Delete", 51, Some(42), &["Backspace"]),
    ("Forward Delete", 117, Some(76), &[]),
    ("Escape", 53, Some(41), &["Esc"]),
    ("Help", 114, Some(73), &["Insert"]),
    ("Home", 115, Some(74), &[]),
    ("End", 119, Some(77), &[]),
    ("Page Up", 116, Some(75), &["PgUp"]),
    ("Page Down", 121, Some(78), &["PgDn"]),
    ("Left Arrow", 123, Some(80), &["Left"]),
    ("Right Arrow", 124, Some(79), &["Right"]),
    ("Up Arrow", 126, Some(82), &["Up"]),
    ("Down Arrow", 125, Some(81), &["Down"]),
    ("Context Menu", 110, Some(101), &["Menu", "Application"]),
];

const KEYPAD: &[Row] = &[
    ("Keypad 0", 82, Some(98), &["KP0"]),
    ("Keypad 1", 83, Some(89), &["KP1"]),
    ("Keypad 2", 84, Some(90), &["KP2"]),
    ("Keypad 3", 85, Some(91), &["KP3"]),
    ("Keypad 4", 86, Some(92), &["KP4"]),
    ("Keypad 5", 87, Some(93), &["KP5"]),
    ("Keypad 6", 88, Some(94), &["KP6"]),
    ("Keypad 7", 89, Some(95), &["KP7"]),
    ("Keypad 8", 91, Some(96), &["KP8"]),
    ("Keypad 9", 92, Some(97), &["KP9"]),
    ("Keypad .", 65, Some(99), &["KP."]),
    ("Keypad *", 67, Some(85), &["KP*"]),
    ("Keypad +", 69, Some(87), &["KP+"]),
    ("Keypad -", 78, Some(86), &["KP-"]),
    ("Keypad /", 75, Some(84), &["KP/"]),
    ("Keypad =", 81, Some(103), &["KP="]),
    ("Keypad Enter", 76, Some(88), &["KP Enter"]),
    ("Keypad Clear", 71, Some(83), &["Num Lock"]),
];

const MEDIA: &[Row] = &[
    ("Volume Up", 72, None, &[]),
    ("Volume Down", 73, None, &[]),
    ("Mute", 74, None, &[]),
];

const INTERNATIONAL: &[Row] = &[
    ("JIS Yen (¥)", 93, Some(137), &["Yen"]),
    ("JIS Underscore (_)", 94, Some(135), &["Ro"]),
    ("JIS Keypad Comma", 95, Some(133), &[]),
    ("JIS Eisu", 102, Some(145), &["Eisu"]),
    ("JIS Kana", 104, Some(144), &["Kana"]),
];

const MODIFIERS: &[Row] = &[
    ("Command", 55, None, &["Left Command", "Cmd"]),
    ("Right Command", 54, None, &["Right Cmd"]),
    ("Shift", 56, None, &["Left Shift"]),
    ("Right Shift", 60, None, &[]),
    ("Option", 58, None, &["Left Option", "Alt"]),
    ("Right Option", 61, None, &["Right Alt"]),
    ("Control", 59, None, &["Left Control", "Ctrl"]),
    ("Right Control", 62, None, &["Right Ctrl"]),
    ("Fn", 63, None, &["Function", "Globe"]),
    ("Caps Lock", 57, None, &[]),
];

const OTHER: &[i32] = &[52, 66, 68, 70, 77, 108, 112, 127];

struct Table {
    keys: Vec<KeyInfo>,
    by_code: HashMap<i32, usize>,
    by_name: HashMap<String, usize>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        fn add(keys: &mut Vec<KeyInfo>, g: KeyGroup, rows: &[Row]) {
            for &(name, code, hid, aliases) in rows {
                keys.push(KeyInfo {
                    code,
                    name: name.into(),
                    group: g,
                    aliases: aliases.to_vec(),
                    hid,
                });
            }
        }
        let mut keys = Vec::with_capacity(128);
        add(&mut keys, KeyGroup::Silent, SILENT);
        add(&mut keys, KeyGroup::Function, FUNCTION);
        for &(c, code) in LETTERS {
            let hid = 4 + (c as i32 - 'A' as i32);
            keys.push(KeyInfo {
                code,
                name: c.to_string(),
                group: KeyGroup::Letters,
                aliases: vec![],
                hid: Some(hid),
            });
        }
        add(&mut keys, KeyGroup::Digits, DIGITS);
        add(&mut keys, KeyGroup::Punctuation, PUNCTUATION);
        add(&mut keys, KeyGroup::Editing, EDITING);
        add(&mut keys, KeyGroup::Keypad, KEYPAD);
        add(&mut keys, KeyGroup::Media, MEDIA);
        add(&mut keys, KeyGroup::International, INTERNATIONAL);
        add(&mut keys, KeyGroup::Modifiers, MODIFIERS);
        for &code in OTHER {
            keys.push(KeyInfo {
                code,
                name: format!("Key code {code}"),
                group: KeyGroup::Other,
                aliases: vec![],
                hid: None,
            });
        }
        let by_code = keys.iter().enumerate().map(|(i, k)| (k.code, i)).collect();
        let mut by_name = HashMap::new();
        for (i, k) in keys.iter().enumerate() {
            for n in std::iter::once(k.name.as_str()).chain(k.aliases.iter().copied()) {
                by_name.insert(n.to_lowercase(), i);
            }
        }
        Table { keys, by_code, by_name }
    })
}

/// Every key, in group order.
pub fn all_keys() -> &'static [KeyInfo] {
    &table().keys
}

pub fn key_info(code: i32) -> Option<&'static KeyInfo> {
    let t = table();
    t.by_code.get(&code).map(|&i| &t.keys[i])
}

/// A key by its name or one of its other names, ignoring case ("F20", "page down", "Esc").
pub fn key_info_named(name: &str) -> Option<&'static KeyInfo> {
    let t = table();
    t.by_name
        .get(&util::trim_swift_whitespace(name).to_lowercase())
        .map(|&i| &t.keys[i])
}

/// A key's name; "None" for no key. Takes a key code or an `Option` of one.
pub fn key_name(code: impl Into<Option<i32>>) -> String {
    match code.into() {
        None => "None".into(),
        Some(c) => key_info(c)
            .map(|k| k.name.clone())
            .unwrap_or_else(|| format!("Key code {c}")),
    }
}

/// F13-F20 type nothing on a Mac, so they make good scroll keys: (name, macOS key code).
pub fn silent_keys() -> Vec<(&'static str, i32)> {
    all_keys()
        .iter()
        .filter(|k| k.silent())
        .map(|k| (k.name.as_str(), k.code))
        .collect()
}

/// The keys matching a search, best first: the exact name, then the key code ("90" or
/// "0x5a"), then names that start with it, words that start with it, names containing it,
/// and last the group's title. An empty search gives every key, in group order.
pub fn search_keys(query: &str) -> Vec<&'static KeyInfo> {
    let q = util::trim_swift_whitespace(query).to_lowercase();
    if q.is_empty() {
        return all_keys().iter().collect();
    }
    let number = q
        .parse::<i64>()
        .ok()
        .or_else(|| q.strip_prefix("0x").and_then(|h| i64::from_str_radix(h, 16).ok()));
    let mut scored: Vec<(u8, usize, &'static KeyInfo)> = Vec::new();
    for (i, k) in all_keys().iter().enumerate() {
        let mut best = u8::MAX;
        if number == Some(k.code as i64) {
            best = 1;
        }
        for n in std::iter::once(k.name.as_str()).chain(k.aliases.iter().copied()) {
            let n = n.to_lowercase();
            if n == q {
                best = 0;
            } else if n.starts_with(&q) {
                best = best.min(2);
            } else if n
                .split([' ', '(', ')'])
                .filter(|w| !w.is_empty())
                .any(|w| w.starts_with(&q))
            {
                best = best.min(3);
            } else if n.contains(&q) {
                best = best.min(4);
            }
        }
        if best == u8::MAX && k.group.title().to_lowercase().contains(&q) {
            best = 5;
        }
        if best != u8::MAX {
            scored.push((best, i, k));
        }
    }
    scored.sort_by_key(|&(score, order, _)| (score, order));
    scored.into_iter().map(|(_, _, k)| k).collect()
}
