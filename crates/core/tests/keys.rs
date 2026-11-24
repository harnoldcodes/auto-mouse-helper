// The key table, names and search. Ported from the Swift app's tests.

use std::collections::{HashMap, HashSet};

use helper_core::keys::*;

fn names(keys: &[&KeyInfo]) -> Vec<String> {
    keys.iter().map(|k| k.name.clone()).collect()
}

#[test]
fn every_key_code_once() {
    let mut codes: Vec<i32> = all_keys().iter().map(|k| k.code).collect();
    codes.sort();
    assert_eq!(
        codes,
        (0..=127).collect::<Vec<_>>(),
        "every macOS key code 0-127, once each"
    );
}

#[test]
fn names_unique() {
    let all: Vec<String> = all_keys()
        .iter()
        .flat_map(|k| std::iter::once(k.name.as_str()).chain(k.aliases.iter().copied()))
        .map(str::to_lowercase)
        .collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for n in &all {
        *counts.entry(n).or_default() += 1;
    }
    let dups: Vec<_> = counts.into_iter().filter(|(_, c)| *c > 1).map(|(n, _)| n).collect();
    assert!(dups.is_empty(), "names and other names are unique: {dups:?}");
}

#[test]
fn keymap_codes_unique_and_plain() {
    let hids: Vec<i32> = all_keys().iter().filter_map(|k| k.hid).collect();
    let set: HashSet<_> = hids.iter().collect();
    assert!(set.len() == hids.len() && hids.iter().all(|h| (4..=255).contains(h)));
}

#[test]
fn lookups() {
    assert_eq!(key_info_named("page down").map(|k| k.code), Some(121));
    assert_eq!(key_info_named("ESC").map(|k| k.code), Some(53));
    assert_eq!(
        key_info_named("`").map(|k| k.code),
        Some(50),
        "names ignore case; other names and symbols work"
    );
    assert_eq!(
        key_info_named(" f20\t").map(|k| k.code),
        Some(90),
        "spaces and tabs around a name are ignored"
    );
    assert_eq!(key_name(90), "F20");
    assert_eq!(key_name(None), "None");
    assert_eq!(key_name(Some(52)), "Key code 52");
    assert_eq!(key_name(200), "Key code 200");
    assert_eq!(
        silent_keys(),
        vec![
            ("F13", 105),
            ("F14", 107),
            ("F15", 113),
            ("F16", 106),
            ("F17", 64),
            ("F18", 79),
            ("F19", 80),
            ("F20", 90)
        ]
    );
    assert_eq!(key_info(57).and_then(KeyInfo::note), Some("can't be used"));
    assert!(!key_info(57).unwrap().usable());
}

#[test]
fn search() {
    assert_eq!(
        search_keys("90").first().map(|k| k.name.as_str()),
        Some("F20"),
        "a key code finds its key"
    );
    assert_eq!(
        search_keys("0x5a").first().map(|k| k.name.as_str()),
        Some("F20"),
        "so does hex"
    );
    assert_eq!(names(&search_keys("1")[..2]), vec!["1", "S"], "a name beats a key code");
    let pag: HashSet<String> = names(&search_keys("pag")[..2]).into_iter().collect();
    assert_eq!(
        pag,
        HashSet::from(["Page Up".to_string(), "Page Down".to_string()]),
        "a prefix finds Page Up and Down"
    );
    assert_eq!(search_keys("arrow").len(), 4, "words match (4 arrows)");
    assert_eq!(
        search_keys("keypad").len(),
        19,
        "18 keypad keys and the JIS keypad comma"
    );
    assert!(search_keys("zzz").is_empty(), "no match");
    assert_eq!(search_keys("").len(), 128, "empty search lists every key");
    assert_eq!(search_keys("best").len(), 8, "a group's title finds its keys");
}
