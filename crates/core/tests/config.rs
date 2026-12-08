// The settings: reading, writing and the helpers. Ported from the Swift app's tests, plus
// checks against what the Swift app wrote.

mod common;

use helper_core::config::*;
use helper_core::keys::{all_keys, silent_keys};

fn parse(s: &str) -> ConfigParse {
    parse_config(s.as_bytes())
}

fn clicks(list: &[(ScrollButton, Click)]) -> ScrollModeClicks {
    let mut m = ScrollModeClicks::default();
    for &(b, c) in list {
        m.set(b, Some(c));
    }
    m
}

/// Every setting changed from its default (the Swift tests' config).
fn every_setting() -> AppConfig {
    AppConfig {
        show_menu_bar_icon: false,
        show_in_dock: true,
        start_at_login: false,
        pause_shortcut: Some(Shortcut {
            key: 35,
            modifiers: Modifiers::CONTROL | Modifiers::OPTION | Modifiers::COMMAND,
        }),
        keyboard_vendor_id: 0x1234,
        keyboard_product_ids: vec![1, 2, 3],
        auto_mouse_layer: 3,
        drag_scroll_layers: vec![4, 5],
        pause_while_running: vec!["a.b".into(), "c \"quoted\" ü".into()],
        devices: vec![
            DeviceRef {
                scroll_button: Some(ScrollButton {
                    usage_page: 9,
                    usage: 4,
                }),
                scroll_mode_clicks: clicks(&[
                    (ScrollButton::mouse(1), Click::Back),
                    (ScrollButton::mouse(2), Click::Forward),
                ]),
                scroll_mode_wheel: ScrollModeWheel {
                    up: Some(Shortcut {
                        key: 32,
                        modifiers: Modifiers::OPTION,
                    }),
                    down: Some(Shortcut {
                        key: 121,
                        modifiers: Modifiers::NONE,
                    }),
                },
                ..DeviceRef::new(1, 2, "Ball \"X\" // not a comment")
            },
            DeviceRef::new(3, 4, ""),
            DeviceRef {
                scroll_button: Some(ScrollButton {
                    usage_page: 0xff07,
                    usage: 9,
                }),
                scroll_mode_clicks: clicks(&[
                    (
                        ScrollButton {
                            usage_page: 0xff00,
                            usage: 1,
                        },
                        Click::Middle,
                    ),
                    (ScrollButton::mouse(2), Click::Left),
                ]),
                ..DeviceRef::new(5, 6, "Odd")
            },
        ],
        activation_threshold: 25,
        activation_window_ms: 300.5,
        idle_timeout_ms: 1200.0,
        scroll_key: Some(0),
        vertical_scroll_key: Some(39),
        horizontal_scroll_key: Some(52),
        horizontal_key_rolling: SidewaysRolling::UpMovesRight,
        gain_x: 2.75,
        gain_y: 0.5,
        invert_x: true,
        invert_y: true,
        button_tap: TapSettings {
            toggle_scroll: false,
            max_ms: 180.0,
            max_motion: 4,
        },
        key_tap: TapSettings {
            toggle_scroll: true,
            max_ms: 320.5,
            max_motion: 7,
        },
        same_tap_timing: false,
        verbose: true,
    }
}

#[test]
fn defaults_render_as_the_swift_app_did() {
    // config.example.json5 is the app's --print-default-config.
    let example = include_str!("../../../config.example.json5");
    assert_eq!(render_config(&AppConfig::default()), example);
}

#[test]
fn every_setting_renders_and_describes_as_the_swift_app_did() {
    // Both written by the Swift sources for the same settings.
    let c = every_setting();
    assert_eq!(render_config(&c), include_str!("fixtures/every-setting.json5"));
    let describe: Vec<String> = include_str!("fixtures/every-setting.describe.txt")
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(describe_config(&c), describe);
}

#[test]
fn defaults_survive_a_write_and_a_read() {
    let d = AppConfig::default();
    let p = parse(&render_config(&d));
    assert!(p.valid && p.warnings.is_empty(), "no warnings: {:?}", p.warnings);
    assert_eq!(p.config, d);
}

#[test]
fn every_setting_survives_a_write_and_a_read() {
    let mut c = every_setting();
    let p = parse(&render_config(&c));
    assert!(p.valid && p.warnings.is_empty(), "no warnings: {:?}", p.warnings);
    assert_eq!(p.config, c);

    c.scroll_key = None;
    c.vertical_scroll_key = None;
    c.horizontal_scroll_key = None;
    c.devices = vec![];
    c.pause_while_running = vec![];
    c.pause_shortcut = None;
    let p = parse(&render_config(&c));
    assert!(
        p.config == c && p.warnings.is_empty(),
        "nulls and empty lists: {:?}",
        p.warnings
    );

    for (name, code) in silent_keys() {
        c.scroll_key = Some(code);
        let r = render_config(&c);
        assert!(r.contains(&format!("\"key\": \"{name}\"")), "{name} written by name");
        assert_eq!(parse(&r).config.scroll_key, Some(code), "{name} read back");
    }
    for k in all_keys().iter().filter(|k| k.usable()) {
        c.scroll_key = Some(k.code);
        let back = parse(&render_config(&c));
        assert!(
            back.config.scroll_key == Some(k.code) && back.warnings.is_empty(),
            "scroll key {} ({}): {:?}",
            k.name,
            k.code,
            back.warnings
        );
    }
}

#[test]
fn rendered_files_read_back_and_render_the_same() {
    let mut c = every_setting();
    c.devices[1].name = "tab\there, line\nbreak, ctl \u{1}\u{1f}\u{7f}, \u{8}\u{c} \\ / \u{2028} 😀".into();
    c.pause_while_running = vec!["\u{feff}".into(), "it's".into()];
    let r = render_config(&c);
    let p = parse(&r);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    // A leading byte order mark is dropped when read, as Foundation did.
    c.pause_while_running[0] = String::new();
    assert_eq!(p.config, c);
    assert_eq!(render_config(&p.config), render_config(&c));
}

#[test]
fn scroll_keys() {
    let m = parse(r#"{"scroll": {"key": "Right Option"}}"#);
    assert!(
        m.config.scroll_key == Some(90) && m.warnings.len() == 1,
        "a modifier is refused: {:?}",
        m.warnings
    );
    assert_eq!(
        m.warnings[0],
        "scroll.key: Right Option is a modifier key, which can't scroll; using the default"
    );

    let dup = parse(r#"{"scroll": {"key": "F20", "verticalKey": "F20", "horizontalKey": "f19"}}"#);
    assert!(
        dup.config.scroll_key == Some(90)
            && dup.config.vertical_scroll_key.is_none()
            && dup.config.horizontal_scroll_key == Some(80)
            && dup.warnings.len() == 1,
        "a key used twice is refused: {:?}",
        dup.warnings
    );
    assert_eq!(
        dup.warnings[0],
        "scroll.verticalKey: F20 is already scroll.key; ignored"
    );

    let moved = parse(r#"{"scroll": {"verticalKey": "F20"}}"#);
    assert!(
        moved.config.scroll_key.is_none() && moved.config.vertical_scroll_key == Some(90) && moved.warnings.is_empty(),
        "a key given another job leaves the default"
    );

    let mut sk = AppConfig::default();
    sk.set_scroll_key(ScrollKeyRole::Horizontal, Some(90));
    assert!(sk.scroll_key.is_none() && sk.horizontal_scroll_key == Some(90));
    assert_eq!(
        sk.scroll_key_role(90),
        Some(ScrollKeyRole::Horizontal),
        "setting a key takes it off the others"
    );
    assert!(sk.separate_scroll_keys());
    assert_eq!(sk.scroll_key_codes(), vec![90]);
    assert_eq!(
        sk.scroll_key_hids().into_iter().collect::<Vec<_>>(),
        vec![(111, ScrollKeyRole::Horizontal)]
    );

    let roll = parse(r#"{"scroll": {"horizontalKeyRolling": "diagonal"}}"#);
    assert!(
        roll.config.horizontal_key_rolling == SidewaysRolling::Sideways && roll.warnings.len() == 1,
        "bad horizontalKeyRolling"
    );
}

#[test]
fn pause_shortcut() {
    let ps = Shortcut {
        key: 35,
        modifiers: Modifiers::COMMAND | Modifiers::CONTROL | Modifiers::OPTION,
    };
    assert_eq!(ps.display(), "⌃⌥⌘P", "shown in macOS's order");
    assert_eq!(
        ps.modifier_names(),
        vec!["Control", "Option", "Command"],
        "written in macOS's order"
    );
    assert!(render_config(&AppConfig::default()).contains("\"pauseShortcut\": null,"));
    assert!(AppConfig::default().pause_shortcut.is_none(), "none by default");

    let psr = parse(r#"{"general": {"pauseShortcut": {"key": "page down", "modifiers": ["ctrl", "Shift"]}}}"#);
    assert!(psr.warnings.is_empty(), "{:?}", psr.warnings);
    assert_eq!(
        psr.config.pause_shortcut,
        Some(Shortcut {
            key: 121,
            modifiers: Modifiers::CONTROL | Modifiers::SHIFT
        }),
        "names and short modifier names read"
    );

    let f19 = parse(r#"{"general": {"pauseShortcut": {"key": "F19"}}}"#);
    assert!(f19.warnings.is_empty());
    assert_eq!(
        f19.config.pause_shortcut,
        Some(Shortcut {
            key: 80,
            modifiers: Modifiers::NONE
        }),
        "an F-key works alone"
    );

    let refused = [
        r#"{"general": {"pauseShortcut": {"key": "P"}}, "scroll": {"key": "F18"}}"#,
        r#"{"general": {"pauseShortcut": {"key": "F18", "modifiers": ["Option"]}}, "scroll": {"key": "F18"}}"#,
        r#"{"general": {"pauseShortcut": {"key": "P", "modifiers": ["Hyper"]}}}"#,
    ];
    let warnings: Vec<Vec<String>> = refused.iter().map(|s| parse(s).warnings).collect();
    for s in refused {
        let p = parse(s);
        assert!(
            p.config.pause_shortcut.is_none() && p.warnings.len() == 1,
            "refused: a letter alone, a scroll key, an unknown modifier: {warnings:?}"
        );
    }
    assert_eq!(
        warnings[0][0],
        "general.pauseShortcut: use at least one of Control, Option, Shift and Command with P (only F-keys work alone); ignored"
    );
    assert_eq!(
        warnings[1][0],
        "general.pauseShortcut: F18 is a scroll key, so the helper catches it before any shortcut; ignored"
    );
    assert_eq!(
        warnings[2][0],
        "general.pauseShortcut: expected { \"key\": \"P\", \"modifiers\": [\"Control\", \"Option\"] } or null; ignored"
    );
    let modifier = Shortcut {
        key: 56,
        modifiers: Modifiers::COMMAND,
    };
    assert_eq!(
        modifier.problem(&[]).as_deref(),
        Some("a modifier key on its own can't be a shortcut")
    );
}

#[test]
fn toggle_scroll() {
    let mut tl = AppConfig::default();
    tl.set_tap_timing(TapSource::Key, |t| t.max_ms = 400.0);
    assert!(
        tl.key_tap.max_ms == 400.0 && tl.button_tap.max_ms == 400.0,
        "shared timing: setting the keys' sets the buttons' too"
    );
    tl.same_tap_timing = false;
    tl.set_tap_timing(TapSource::Button, |t| t.max_motion = 3);
    assert!(
        tl.button_tap.max_motion == 3 && tl.key_tap.max_motion == 10,
        "separate timing: only the one set"
    );
    tl.set_same_tap_timing(true, TapSource::Button);
    assert!(
        tl.key_tap.max_motion == 3 && tl.key_tap.max_ms == 400.0,
        "sharing again: the other one takes this one's timing"
    );
    tl.button_tap.toggle_scroll = false;
    assert!(tl.key_tap.toggle_scroll, "the Toggle Scroll switches stay separate");

    let shared = parse(r#"{"trackballs": {"tapMaxMs": 300}, "scroll": {"tapMaxMs": 200, "tapToToggleScroll": false}}"#);
    assert_eq!(
        shared.config.key_tap,
        TapSettings {
            toggle_scroll: false,
            max_ms: 300.0,
            max_motion: 10
        }
    );
    assert!(
        shared.config.button_tap.max_ms == 300.0 && shared.config.button_tap.toggle_scroll,
        "sameTapTiming (default on): the keys take the buttons' timing, but not their switch"
    );
    let apart = parse(r#"{"trackballs": {"tapMaxMs": 300}, "scroll": {"tapMaxMs": 200, "sameTapTiming": false}}"#);
    assert!(
        apart.config.key_tap.max_ms == 200.0 && apart.config.button_tap.max_ms == 300.0 && apart.warnings.is_empty(),
        "sameTapTiming off: each its own"
    );
}

#[test]
fn scroll_buttons() {
    let bad = parse(
        r#"{"trackballs": {"devices": [{"vendorId": 1, "productId": 2, "scrollButton": {"usagePage": 9, "usage": 2}}]}}"#,
    );
    assert!(
        bad.config.devices[0].scroll_button.is_none() && bad.warnings.len() == 1,
        "a device's bad scroll button"
    );
    assert_eq!(
        bad.warnings[0],
        "trackballs.devices[0].scrollButton: the left and right buttons can't be the scroll button, so it has none"
    );
    let b = ScrollButton {
        usage_page: 0xff00,
        usage: 2,
    };
    assert_eq!(b.description(), "Slimblade top-right button");
    assert!(!b.is_mouse_button());
    assert_eq!(
        ScrollButton {
            usage_page: 9,
            usage: 7
        }
        .description(),
        "Button 7"
    );
    assert_eq!(
        ScrollButton {
            usage_page: 0xff07,
            usage: 9
        }
        .description(),
        "Vendor button (page 0xff07, usage 9)"
    );

    let mut c = AppConfig::default();
    assert!(c.uses_device(0x047d, 0x2041) && !c.uses_device(0x047d, 0x2042));
    assert_eq!(
        c.device(0x047d, 0x2041).map(DeviceRef::key).as_deref(),
        Some("047d:2041")
    );
    c.set_scroll_button("047d:2041", None);
    assert!(c.devices[0].scroll_button.is_none());
    c.set_scroll_button(
        "047d:2041",
        Some(ScrollButton {
            usage_page: 9,
            usage: 3,
        }),
    );
    assert_eq!(
        c.devices[0].scroll_button,
        Some(ScrollButton {
            usage_page: 9,
            usage: 3
        })
    );
}

#[test]
fn scroll_mode_wheel() {
    let device = |w: &str| {
        parse(&format!(
            r#"{{"trackballs": {{"devices": [{{"vendorId": 1, "productId": 2, "scrollModeWheel": {w}}}]}}}}"#
        ))
    };
    let opt = |key| Shortcut {
        key,
        modifiers: Modifiers::OPTION,
    };
    let p = device(r#"{"up": {"key": "U", "modifiers": ["Option"]}, "down": {"key": "I", "modifiers": ["opt"]}}"#);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let w = p.config.devices[0].scroll_mode_wheel;
    assert_eq!((w.get(true), w.get(false)), (Some(opt(32)), Some(opt(34))));
    assert_eq!(w.describe(), vec!["Wheel up → ⌥U", "Wheel down → ⌥I"]);
    let p = device(r#"{"down": {"key": "Page Down"}}"#);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let w = p.config.devices[0].scroll_mode_wheel;
    assert_eq!(w.up, None);
    assert_eq!(
        w.down,
        Some(Shortcut {
            key: 121,
            modifiers: Modifiers::NONE
        }),
        "no modifier needed"
    );
    for none in ["null", "{}", r#"{"up": null, "down": null}"#] {
        let p = device(none);
        assert!(
            p.warnings.is_empty() && p.config.devices[0].scroll_mode_wheel.is_empty(),
            "{none}"
        );
    }

    let p = device(r#"{"up": {"key": "Shift"}, "down": "I", "left": null}"#);
    assert!(p.config.devices[0].scroll_mode_wheel.is_empty());
    assert_eq!(
        p.warnings,
        vec![
            "trackballs.devices[0].scrollModeWheel.down: expected { \"key\": \"U\", \"modifiers\": [\"Option\"] } or \
             null, so it scrolls",
            "trackballs.devices[0].scrollModeWheel.left: unknown setting, ignored",
            "trackballs.devices[0].scrollModeWheel.up: a modifier key on its own can't be sent, so it scrolls",
        ]
    );
    let p = device(r#"["U"]"#);
    assert_eq!(
        p.warnings,
        vec![
            "trackballs.devices[0].scrollModeWheel: expected { \"up\": …, \"down\": … } or null, so the wheel scrolls"
        ]
    );

    let mut c = AppConfig::default();
    c.set_scroll_mode_wheel("047d:2041", true, Some(opt(32)));
    assert_eq!(c.devices[0].scroll_mode_wheel.up, Some(opt(32)));
    c.set_scroll_mode_wheel("047d:2041", true, None);
    assert!(c.devices[0].scroll_mode_wheel.is_empty());
}

#[test]
fn scroll_mode_clicks() {
    let device = |list: &str| {
        parse(&format!(
            r#"{{"trackballs": {{"devices": [{{"vendorId": 1, "productId": 2, "scrollModeClicks": {list}}}]}}}}"#
        ))
    };
    let top_left = ScrollButton {
        usage_page: 0xff00,
        usage: 1,
    };
    let p = device(
        r#"[{"usagePage": 9, "usage": 2, "click": "forward"}, {"usagePage": 9, "usage": 1, "click": "back"},
            {"usagePage": 65280, "usage": 1, "click": "middle"}, {"usagePage": 9, "usage": 5, "click": "left"}]"#,
    );
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let m = &p.config.devices[0].scroll_mode_clicks;
    assert_eq!(m.get(ScrollButton::mouse(1)), Some(Click::Back));
    assert_eq!(m.get(ScrollButton::mouse(2)), Some(Click::Forward));
    assert_eq!(m.get(ScrollButton::mouse(5)), Some(Click::Left), "mouse 5 too");
    assert_eq!(m.get(top_left), Some(Click::Middle), "a vendor button");
    assert_eq!(m.get(ScrollButton::mouse(4)), None);
    assert_eq!(
        m.describe(),
        "Left button → Back (mouse 4), Right button → Forward (mouse 5), Button 5 (usually Forward) → Left click, \
         Slimblade top-left button → Middle click",
        "in button order"
    );

    for none in ["null", "[]"] {
        let p = device(none);
        assert!(
            p.warnings.is_empty() && p.config.devices[0].scroll_mode_clicks.is_empty(),
            "{none}"
        );
    }
    let p = device(r#"[{"usagePage": 9, "usage": 4, "click": "back"}]"#);
    assert!(
        p.warnings.is_empty() && p.config.devices[0].scroll_mode_clicks.is_empty(),
        "a button set to its own click is no change"
    );

    let p = device(
        r#"[{"usagePage": 9, "usage": 1, "click": "back"}, {"usagePage": 9, "usage": 2, "click": "wheel"},
            {"usagePage": 9, "usage": 3}, {"usagePage": 9, "usage": 1, "click": "forward"}]"#,
    );
    assert_eq!(
        p.config.devices[0].scroll_mode_clicks.get(ScrollButton::mouse(1)),
        Some(Click::Back),
        "of two entries for a button, the first counts"
    );
    let bad = |i| {
        format!(
            "trackballs.devices[0].scrollModeClicks[{i}]: expected {{ \"usagePage\": N, \"usage\": N, \"click\": \
             \"left\", \"right\", \"middle\", \"back\" or \"forward\" }}, so it's left out"
        )
    };
    assert_eq!(p.warnings, vec![bad(1), bad(2)]);
    let p = device(r#"{"left": "back"}"#);
    assert!(p.config.devices[0].scroll_mode_clicks.is_empty());
    assert_eq!(
        p.warnings,
        vec![
            "trackballs.devices[0].scrollModeClicks: expected a list of { \"usagePage\": N, \"usage\": N, \"click\": \
             \"…\" }, so every button clicks as itself"
        ]
    );

    let mut c = AppConfig::default();
    c.set_scroll_mode_click("047d:2041", ScrollButton::mouse(2), Some(Click::Forward));
    c.set_scroll_mode_click("047d:2041", ScrollButton::mouse(1), Some(Click::Left));
    c.set_scroll_mode_click("047d:2041", top_left, Some(Click::Back));
    assert_eq!(
        c.devices[0].scroll_mode_clicks.get(ScrollButton::mouse(1)),
        None,
        "itself: no change"
    );
    assert_eq!(c.devices[0].scroll_mode_clicks.get(top_left), Some(Click::Back));
    c.set_scroll_mode_click("047d:2041", ScrollButton::mouse(2), None);
    c.set_scroll_mode_click("047d:2041", top_left, None);
    assert!(c.devices[0].scroll_mode_clicks.is_empty());

    assert_eq!(
        Click::ALL.map(Click::button_number),
        [0, 1, 2, 3, 4],
        "macOS's button numbers: back is 3, forward 4"
    );
    assert_eq!(ScrollButton::mouse(4).click(), Some(Click::Back));
    assert_eq!(ScrollButton::mouse(6).click(), None);
    assert_eq!(top_left.click(), None, "macOS ignores vendor buttons");
    assert_eq!(ScrollButton::mouse(1).description(), "Left button");
}

#[test]
fn bad_files_and_values() {
    let bad = parse("{ \"scroll\": { \"gainX\": } }");
    assert!(!bad.valid, "broken JSON is refused");
    assert_eq!(
        bad.warnings,
        vec!["not valid JSON5: Invalid value around line 1, column 23."]
    );
    let list = parse("[1]");
    assert!(!list.valid, "a list instead of an object is refused");
    assert_eq!(list.warnings, vec!["the file must hold one { } object"]);

    let vals = parse(
        r#"{ "scroll": { "gainX": "fast", "key": "F21", "tapMaxMs": -1, "invertX": 1 },
  "layer": { "activationThreshold": 2.5 }, "keyboard": { "autoMouseLayer": 40, "productIds": [] },
  "trackballs": { "scrollButton": { "usagePage": 9, "usage": 1 }, "devices": [ { "vendorId": 1 } ] },
  "general": { "showInDock": "yes" }, "extra": {}, "log": { "verbos": true } }"#,
    );
    assert!(vals.valid, "readable");
    assert_eq!(vals.config, AppConfig::default(), "every bad value keeps its default");
    assert_eq!(
        vals.warnings,
        vec![
            "extra: unknown section, ignored",
            "general.showInDock: expected true or false, using the default",
            "keyboard.autoMouseLayer: expected a whole number from 0 to 31, using the default",
            "keyboard.productIds: expected a list of whole numbers from 0 to 65535, using the default",
            "layer.activationThreshold: expected a whole number from 1 to 10000, using the default",
            "log.verbos: unknown setting, ignored",
            "scroll.gainX: expected a number from 0 to 100, using the default",
            "scroll.invertX: expected true or false, using the default",
            "scroll.key: expected a key name such as \"F20\", a macOS key code (0-127) or null, using the default",
            "scroll.tapMaxMs: expected a number from 1 to 2000, using the default",
            "trackballs.devices: expected a list of { \"vendorId\": N, \"productId\": N, \"name\": \"…\", \"scrollButton\": … }, using the default",
            "trackballs.scrollButton: unknown setting, ignored",
        ],
        "one warning each, sorted"
    );

    let hex = parse("{ // comment\n \"keyboard\": { \"vendorId\": 0x35ef, /* c */ }, }");
    assert!(
        hex.valid && hex.warnings.is_empty() && hex.config.keyboard_vendor_id == 0x35ef,
        "comments, trailing commas and hex"
    );
}

#[test]
fn numbers_as_written() {
    let mut c = AppConfig {
        gain_x: 2.0,
        gain_y: 0.00001,
        activation_window_ms: 99.99999,
        ..AppConfig::default()
    };
    c.button_tap.max_ms = 1.5;
    let r = render_config(&c);
    assert!(r.contains("\"gainX\": 2.0,"), "whole gains keep a .0");
    assert!(r.contains("\"gainY\": 1e-05,"), "others as printf's %g");
    assert!(
        r.contains("\"activationWindowMs\": 100,"),
        "%g keeps 6 digits, as the Swift app's did"
    );
    assert!(r.contains("\"tapMaxMs\": 1.5,"));
    let d = describe_config(&c);
    assert!(
        d[4].contains("gain 2.0/1e-05"),
        "describe uses Swift's number text: {}",
        d[4]
    );
}

#[test]
fn describe_defaults() {
    assert_eq!(
        describe_config(&AppConfig::default()),
        vec![
            "general: menu bar icon true, Dock false, start at login true, pause shortcut none",
            "keyboard: Dygma Defy 35ef:0010/0012, layer 8, drag scroll layers [], pause while running [\"com.dygmalab.bazecor\"]",
            "trackballs: Kensington Slimblade (047d:2041, scroll button: Slimblade top-right button), Toggle Scroll true (< 250 ms, motion <= 10)",
            "layer: threshold 10, window 250 ms, idle 400 ms",
            "scroll: key F20, up/down key None, sideways key None (sideways), gain 3.0/3.0, invert false/false, Toggle Scroll true (< 250 ms, motion <= 10) (same timing)",
            "log: verbose false",
        ]
    );
}
