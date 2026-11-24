// The keyboard model: keys following a scroll key change, and the read and write steps,
// driven with made-up replies instead of a keyboard. The first part is ported from
// the Swift app's tests.

mod common;

use std::collections::BTreeMap;
use std::fs;

use helper_core::config::{AppConfig, ScrollKeyRole};
use helper_core::keyboard_model::{Command, FollowNotice, KeyboardModel};
use helper_core::keymap::{self, KEYS_PER_LAYER, TRANSPARENT};
use helper_core::FocusStatus;

fn pending(entries: &[(usize, &[(usize, i32)])]) -> BTreeMap<usize, BTreeMap<usize, i32>> {
    entries
        .iter()
        .map(|(l, keys)| (*l, keys.iter().copied().collect()))
        .collect()
}

/// A model whose backup folder and Bazecor config don't exist (these tests write neither).
fn model() -> KeyboardModel {
    let dir = std::env::temp_dir().join("helper-core-no-such-folder");
    KeyboardModel::with_paths(dir.join("backup"), dir.join("bazecor-config.json"))
}

/// Ten transparent layers with F20 on the Auto-Mouse Layer and on a base layer, and F18
/// already on the keyboard for something else.
fn sample_keymap() -> Vec<i32> {
    // macOS F20 = 90, F19 = 80, F18 = 79; Defy codes F20 = 111, F19 = 110, F18 = 109.
    let mut km = vec![TRANSPARENT; KEYS_PER_LAYER * 10];
    km[8 * 80 + 5] = 111;
    km[70] = 111;
    km[80 + 3] = 109;
    km
}

#[test]
fn keys_follow_a_scroll_key_change() {
    common::setup();
    let mut kb = model();
    kb.set_data(sample_keymap(), vec![], vec![]);
    let mut c = AppConfig {
        scroll_key: Some(79),
        ..AppConfig::default()
    };
    assert_eq!(kb.follow(ScrollKeyRole::Both, Some(90), Some(79)), None);
    assert_eq!(
        kb.pending,
        pending(&[(8, &[(5, 109)]), (0, &[(70, 109)])]),
        "every key that sent the old key sends the new one"
    );
    assert_eq!(
        kb.follow_notices(&c),
        vec![FollowNotice {
            role: ScrollKeyRole::Both,
            was: 90,
            now: 79,
            layers: vec![0, 8]
        }],
        "the banner names both layers"
    );

    c.scroll_key = Some(80);
    kb.follow(ScrollKeyRole::Both, Some(79), Some(80));
    assert_eq!(kb.pending, pending(&[(8, &[(5, 110)]), (0, &[(70, 110)])]));
    assert!(
        !kb.pending.contains_key(&1),
        "a second change moves them on, not the key that was F18 already"
    );
    assert_eq!(
        kb.follow_notices(&c)[0].was,
        90,
        "the banner still names what the keyboard sends"
    );

    c.scroll_key = Some(90);
    kb.follow(ScrollKeyRole::Both, Some(80), Some(90));
    assert!(
        kb.pending.is_empty() && kb.follow_notices(&c).is_empty() && kb.followed_from().is_empty(),
        "changing back leaves nothing to write"
    );
    kb.follow(ScrollKeyRole::Both, Some(90), None);
    assert!(
        kb.pending.is_empty(),
        "turning a scroll key off leaves the keyboard alone"
    );

    c.scroll_key = Some(79);
    kb.follow(ScrollKeyRole::Both, Some(90), Some(79));
    kb.set_pending(2, 1, Some(keymap::LEFT_CLICK));
    assert_eq!(kb.pending_count(), 3);
    let reverted = kb.discard(&c);
    assert_eq!(
        reverted,
        vec![(ScrollKeyRole::Both, 90)],
        "discard puts the scroll key back"
    );
    assert!(
        kb.pending.is_empty() && kb.followed_from().is_empty(),
        "discard drops every edit not yet written"
    );
}

#[test]
fn a_change_before_the_keymap_is_read_waits_for_it() {
    common::setup();
    let c = AppConfig {
        scroll_key: Some(79),
        ..AppConfig::default()
    };
    let mut kb = model();
    let cmd = kb.follow(ScrollKeyRole::Both, Some(90), Some(79));
    assert_eq!(
        cmd,
        Some(Command {
            text: "keymap.custom".into(),
            timeout_secs: 5.0
        }),
        "it reads the keymap"
    );
    assert!(kb.waiting_follows().len() == 1 && kb.busy());
    assert_eq!(kb.read(), None, "one read at a time");

    // The read fails: the helper has let go of the keyboard.
    assert_eq!(kb.on_reply(None, &FocusStatus::Paused), None);
    assert!(!kb.busy() && kb.failed());
    assert_eq!(
        kb.message(),
        "The helper has let go of the keyboard (paused, or Bazecor is open)."
    );
    assert_eq!(
        kb.waiting_notices(&c).len(),
        1,
        "a failed read keeps the change waiting"
    );
    let reverted = kb.discard(&c);
    assert!(
        reverted == vec![(ScrollKeyRole::Both, 90)] && kb.waiting_follows().is_empty(),
        "discard puts it back too"
    );
}

#[test]
fn a_waiting_change_is_applied_once_read() {
    common::setup();
    let mut kb = model();
    let c = AppConfig {
        scroll_key: Some(79),
        ..AppConfig::default()
    };
    let cmd = kb.follow(ScrollKeyRole::Both, Some(90), Some(79)).unwrap();
    assert_eq!(cmd.text, "keymap.custom");
    let reply = sample_keymap().iter().map(i32::to_string).collect::<Vec<_>>().join(" ");
    let next = kb.on_reply(Some(&reply), &FocusStatus::Open("port".into())).unwrap();
    assert_eq!(
        next,
        Command {
            text: "superkeys.map".into(),
            timeout_secs: 5.0
        }
    );
    assert_eq!(
        kb.on_reply(Some("4 0 5 225 0 0\r\n"), &FocusStatus::Open("port".into())),
        None
    );
    assert!(!kb.busy() && !kb.failed() && kb.layers() == 10);
    assert!(kb.message().starts_with("Read 10 layers at "), "{}", kb.message());
    assert_eq!(kb.superkeys(), &[vec![4], vec![5, 225]]);
    assert_eq!(
        kb.pending,
        pending(&[(8, &[(5, 109)]), (0, &[(70, 109)])]),
        "the waiting change was followed"
    );
    assert!(kb.waiting_follows().is_empty() && kb.waiting_notices(&c).is_empty());
    assert_eq!(kb.layer_name(3), "Layer 4", "no Bazecor names");
}

#[test]
fn a_bad_read_reports_why() {
    common::setup();
    let mut kb = model();
    kb.read().unwrap();
    assert!(kb.read().is_none(), "busy");
    kb.on_reply(Some("1 2 3"), &FocusStatus::Open("port".into()));
    assert!(kb.failed() && !kb.loaded());
    assert_eq!(kb.message(), "The keyboard didn't answer. Try again.");
    kb.read().unwrap();
    kb.on_reply(None, &FocusStatus::NotFound);
    assert_eq!(kb.message(), "The keyboard isn't connected by USB.");
}

#[test]
fn write_backs_up_writes_and_checks() {
    common::setup();
    let dir = common::temp_dir("write");
    let mut kb = KeyboardModel::with_paths(dir.join("backup"), dir.join("none.json"));
    assert!(kb.write().is_none(), "nothing to write before a read");
    let km = sample_keymap();
    kb.set_data(km.clone(), vec![], vec![]);
    assert!(kb.write().is_none(), "nothing pending");
    kb.set_pending(2, 1, Some(keymap::LEFT_CLICK));
    kb.set_pending(2, 2, Some(km[2 * 80 + 2]));
    assert_eq!(
        kb.pending_count(),
        1,
        "an edit back to what the keyboard has is no edit"
    );

    let cmd = kb.write().unwrap();
    let mut next = km.clone();
    next[2 * 80 + 1] = keymap::LEFT_CLICK;
    let text = format!(
        "keymap.custom {}",
        next.iter().map(i32::to_string).collect::<Vec<_>>().join(" ")
    );
    assert_eq!(
        cmd,
        Command {
            text,
            timeout_secs: 10.0
        }
    );
    assert!(kb.busy() && kb.message() == "Writing…");
    let backups: Vec<_> = fs::read_dir(dir.join("backup"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 1);
    let backup = fs::read_to_string(&backups[0]).unwrap();
    let expected = format!(
        "{{\"keymap.custom\":[{}]}}",
        km.iter().map(i32::to_string).collect::<Vec<_>>().join(",")
    );
    assert_eq!(
        backup, expected,
        "the keymap from before the write, as the Swift app saved it"
    );

    let status = FocusStatus::Open("port".into());
    let check = kb.on_reply(Some(""), &status).unwrap();
    assert_eq!(
        check,
        Command {
            text: "keymap.custom".into(),
            timeout_secs: 5.0
        },
        "reads back"
    );
    let reply = next.iter().map(i32::to_string).collect::<Vec<_>>().join(" ");
    assert_eq!(kb.on_reply(Some(&reply), &status), None);
    assert!(!kb.failed() && kb.pending.is_empty() && kb.keymap() == next.as_slice());
    let name = backups[0].display().to_string();
    assert_eq!(kb.message(), format!("Wrote 1 key to the keyboard. Backup: {name}"));

    // A read-back that differs keeps the edits and says where the backup is.
    kb.set_pending(3, 0, Some(keymap::RIGHT_CLICK));
    kb.write().unwrap();
    kb.on_reply(Some(""), &status).unwrap();
    let unchanged = km.iter().map(i32::to_string).collect::<Vec<_>>().join(" ");
    kb.on_reply(Some(&unchanged), &status);
    assert!(
        kb.failed() && kb.pending_count() == 1 && kb.keymap() == km.as_slice(),
        "the keymap as read back"
    );
    assert!(
        kb.message()
            .starts_with("The keyboard didn't read back what was written."),
        "{}",
        kb.message()
    );

    // No reply to the write itself.
    kb.write().unwrap();
    assert_eq!(kb.on_reply(None, &FocusStatus::Paused), None);
    assert!(kb.failed() && kb.pending_count() == 1);
}

#[test]
fn a_failed_backup_writes_nothing() {
    common::setup();
    let dir = common::temp_dir("no-backup");
    fs::write(dir.join("file"), "").unwrap();
    let mut kb = KeyboardModel::with_paths(dir.join("file").join("backup"), dir.join("none.json"));
    kb.set_data(sample_keymap(), vec![], vec![]);
    kb.set_pending(0, 0, Some(keymap::LEFT_CLICK));
    assert!(kb.write().is_none());
    assert!(kb.failed() && !kb.busy());
    assert!(
        kb.message()
            .starts_with("Couldn't save a backup first, so nothing was written: "),
        "{}",
        kb.message()
    );
}

#[test]
fn layer_names_from_bazecor() {
    common::setup();
    let dir = common::temp_dir("bazecor");
    let config = dir.join("config.json");
    fs::write(
        &config,
        r#"{"neurons": [{"layers": [{"id": 2, "name": " Mouse "}, {"id": 0, "name": "Base"}, {"id": 1}]}, {"layers": []}]}"#,
    )
    .unwrap();
    assert_eq!(
        helper_core::keyboard_model::bazecor_layer_names_at(&config),
        vec!["Base", "", "Mouse"]
    );
    let mut kb = KeyboardModel::with_paths(dir.join("backup"), &config);
    kb.read().unwrap();
    let reply = sample_keymap().iter().map(i32::to_string).collect::<Vec<_>>().join(" ");
    kb.on_reply(Some(&reply), &FocusStatus::Open("port".into())).unwrap();
    kb.on_reply(None, &FocusStatus::Open("port".into()));
    assert_eq!(
        (kb.layer_name(0), kb.layer_name(1), kb.layer_name(2)),
        ("Base".into(), "Layer 2".into(), "Mouse".into())
    );
    assert!(kb.superkeys().is_empty() && kb.is_empty(3) && !kb.is_empty(8));
    assert_eq!(kb.codes(99), Vec::<i32>::new());
}
