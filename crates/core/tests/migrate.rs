// Moving the settings, keymap backups and log from the app's old name.

use std::fs;
use std::path::{Path, PathBuf};

use helper_core::migrate::from_old_name_in;

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("auto-mouse-helper-migrate-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn moves_everything_once() {
    let h = home("all");
    write(&h.join(".config/dygma-auto-mouse-helper/config.json5"), "{}");
    write(
        &h.join(".local/state/dygma-auto-mouse-helper/backup/keymap-1.json"),
        "[]",
    );
    write(&h.join("Library/Logs/dygma-auto-mouse-helper.log"), "new");
    write(&h.join("Library/Logs/dygma-auto-mouse-helper.old.log"), "old");

    let lines = from_old_name_in(&h);
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert!(lines.iter().all(|l| l.starts_with("moved ")), "{lines:?}");
    assert_eq!(
        fs::read_to_string(h.join(".config/auto-mouse-helper/config.json5")).unwrap(),
        "{}"
    );
    assert!(h.join(".local/state/auto-mouse-helper/backup/keymap-1.json").exists());
    assert_eq!(
        fs::read_to_string(h.join("Library/Logs/auto-mouse-helper.log")).unwrap(),
        "new"
    );
    assert_eq!(
        fs::read_to_string(h.join("Library/Logs/auto-mouse-helper.old.log")).unwrap(),
        "old"
    );
    assert!(!h.join(".config/dygma-auto-mouse-helper").exists());
    // The old state folder held only the backups, so it's gone too.
    assert!(!h.join(".local/state/dygma-auto-mouse-helper").exists());

    assert!(from_old_name_in(&h).is_empty());
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn never_overwrites() {
    let h = home("keep");
    write(&h.join(".config/dygma-auto-mouse-helper/config.json5"), "old");
    write(&h.join(".config/auto-mouse-helper/config.json5"), "new");
    // A signing certificate stays where it is, and so does its folder.
    write(&h.join(".local/state/dygma-auto-mouse-helper/signing.pass"), "x");
    write(
        &h.join(".local/state/dygma-auto-mouse-helper/backup/keymap-1.json"),
        "[]",
    );

    let lines = from_old_name_in(&h);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        fs::read_to_string(h.join(".config/auto-mouse-helper/config.json5")).unwrap(),
        "new"
    );
    assert_eq!(
        fs::read_to_string(h.join(".config/dygma-auto-mouse-helper/config.json5")).unwrap(),
        "old"
    );
    assert!(h.join(".local/state/auto-mouse-helper/backup/keymap-1.json").exists());
    assert!(h.join(".local/state/dygma-auto-mouse-helper/signing.pass").exists());
    let _ = fs::remove_dir_all(&h);
}
