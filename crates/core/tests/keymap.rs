// Keymap decoding and geometry. With DYGMA_FOCUS_DUMP set to a focus dump from a real Defy
// (a JSON object with "keymap.custom" and "superkeys.map" as Focus returns them; tests/run.sh
// takes one), every code in it must decode too.

use std::collections::BTreeMap;

use helper_core::config::ScrollKeyRole;
use helper_core::keymap::{self, decode, KeyKind};

#[test]
fn decoding() {
    assert!(decode(111, &[], 10).main == "F20" && decode(keymap::LEFT_CLICK, &[], 10).desc == "Left click");
    assert_eq!(decode(542, &[], 10).desc, "Option+1");
    assert_eq!(decode((8 << 8) | 30, &[], 10).main, "!", "shifted 1");
    assert_eq!(
        keymap::split_superkeys(&[4, 0, 5, 225, 0, 0, 9, 0]),
        vec![vec![4], vec![5, 225]],
        "ends at 0 0"
    );
    assert_eq!(
        decode(53980 + 1, &[vec![4], vec![5, 225]], 10).desc,
        "Superkey 2: B on tap, Left Shift on hold"
    );
    assert!(decode(65535, &[], 10).kind == KeyKind::Transparent && decode(0, &[], 10).kind == KeyKind::None);
    assert_eq!(
        decode(51218 + 256 * 2 + 44, &[], 10).desc,
        "Space on tap, layer 3 on hold",
        "layer-tap"
    );
    assert_eq!(
        decode(49937 + 4, &[], 10).desc,
        "A on tap, Command on hold",
        "dual-function"
    );
    assert_eq!(decode(2530, &[], 10).main, "Meh");
    assert_eq!(decode(17451, &[], 10).desc, "Layer 2 while held");
    assert_eq!(keymap::hid_code_for_mac_key(90), Some(111), "F20 maps to HID 111");
    assert_eq!(
        decode(51218 + 256 * 2 + 44, &[], 2).main,
        "#51774",
        "layer-taps only up to the keyboard's layers"
    );
}

#[test]
fn labels_mark_scroll_keys() {
    let scroll = BTreeMap::from([(111, ScrollKeyRole::Both), (110, ScrollKeyRole::Vertical)]);
    let l = keymap::label(111, &[], 10, &scroll);
    assert!(l.top == "scroll" && l.kind == KeyKind::Mouse && l.desc == "Scroll key (F20)");
    let v = keymap::label(110, &[], 10, &scroll);
    assert_eq!(v.desc, "Up and down key (F19)");
    assert_eq!(keymap::label(4, &[], 10, &scroll), decode(4, &[], 10));
}

#[test]
fn geometry() {
    let g = keymap::geometry();
    assert_eq!(g.len(), 70, "70 keys, 35 a side; the other 10 of 80 slots aren't keys");
    assert!(g.keys().all(|&i| i < 80), "indices below 80");
    assert!(
        g.values().all(|k| k.x - k.w / 2.0 >= -0.1
            && k.x + k.w / 2.0 <= keymap::WIDTH + 0.1
            && k.y + k.h / 2.0 <= keymap::HEIGHT + 0.1),
        "inside the drawing"
    );
    assert_eq!(g.values().filter(|k| k.side == "left").count(), 35);
    let (l, r) = (g[&64], g[&79]);
    assert!(
        r.x == keymap::WIDTH - l.x && r.y == l.y && r.rotation == -l.rotation,
        "thumbs mirror"
    );
}

/// A string value from a focus dump (a flat JSON object of strings).
fn dump_value(json: &str, key: &str) -> String {
    let Some(at) = json.find(&format!("\"{key}\"")) else {
        return String::new();
    };
    let rest = &json[at + key.len() + 2..];
    let Some(start) = rest.find('"').map(|i| i + 1) else {
        return String::new();
    };
    rest[start..].split('"').next().unwrap_or("").to_string()
}

#[test]
fn real_keymap() {
    let Some(path) = std::env::var_os("DYGMA_FOCUS_DUMP") else {
        eprintln!("keymap: no DYGMA_FOCUS_DUMP, skipping the checks against a real keymap");
        return;
    };
    let json = std::fs::read_to_string(&path).expect("the focus dump");
    let nums = |k: &str| -> Vec<i32> {
        dump_value(&json, k)
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect()
    };
    let km = nums("keymap.custom");
    let sk = keymap::split_superkeys(&nums("superkeys.map"));
    assert!(
        !km.is_empty() && km.len() % keymap::KEYS_PER_LAYER == 0,
        "{} codes: not whole layers",
        km.len()
    );
    let layers = km.len() / keymap::KEYS_PER_LAYER;
    let mut unknown: Vec<i32> = km
        .iter()
        .copied()
        .filter(|&c| {
            let l = decode(c, &sk, layers);
            l.kind == KeyKind::Other && l.desc.starts_with("Code ")
        })
        .collect();
    unknown.sort();
    unknown.dedup();
    assert!(unknown.is_empty(), "codes that don't decode: {unknown:?}");
}
