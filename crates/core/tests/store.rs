// The settings file kept in step with the app: debounced saves and reloads driven with
// explicit times, then the file watcher with real file changes. The first test follows the
// "config file" part of the Swift app's tests.

mod common;

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use helper_core::config::{parse_config, render_config, AppConfig};
use helper_core::store::{ConfigStore, Watcher, RELOAD_DELAY, SAVE_DELAY};

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Writes a new file and moves it into place, as most editors save.
fn replace(path: &Path, text: &str) {
    let tmp = path.with_extension("edit");
    fs::write(&tmp, text).unwrap();
    fs::rename(&tmp, path).unwrap();
}

#[test]
fn kept_in_step_with_the_app() {
    common::setup();
    let _serial = common::serial();
    let dir = common::temp_dir("store");
    let path = dir.join("config.json5");
    fs::write(&path, r#"{"scroll": {"key": "F20"}}"#).unwrap(); // a partial file
    let mut store = ConfigStore::new(&path);
    store.load();
    assert_eq!(
        read(&path),
        render_config(store.config()),
        "a partial file is rewritten in the current form at start"
    );
    assert!(
        store.config().devices.len() == 1 && store.config().scroll_key == Some(90),
        "with its settings"
    );
    assert!(store.next_due().is_none());

    let t0 = Instant::now();
    let changed = store.edit_at(t0, |c| c.gain_y = 4.5);
    assert!(
        changed.is_some_and(|(old, new)| old.gain_y == 3.0 && new.gain_y == 4.5),
        "the change is reported"
    );
    assert!(
        store.edit_at(t0, |c| c.gain_y = 4.5).is_none(),
        "no change, nothing reported"
    );
    assert!(!read(&path).contains("\"gainY\": 4.5"), "an edit isn't written at once");
    assert_eq!(store.save_due(), Some(t0 + SAVE_DELAY));
    assert!(store.tick(t0 + ms(499)).is_none());
    assert!(!read(&path).contains("\"gainY\": 4.5"));
    // Our own write shows up as a file event; reading the file back changes nothing.
    store.file_event_at(t0 + ms(100));
    assert!(
        store.tick(t0 + ms(300)).is_none(),
        "a reload while our change waits is skipped"
    );
    assert!(!read(&path).contains("\"gainY\": 4.5"));
    let t1 = t0 + ms(400);
    store.edit_at(t1, |c| c.gain_x = 5.5).unwrap();
    assert!(store.tick(t0 + ms(600)).is_none());
    assert!(
        !read(&path).contains("\"gainY\": 4.5"),
        "each edit puts the save off again"
    );
    assert!(store.tick(t1 + SAVE_DELAY).is_none());
    assert!(
        read(&path).contains("\"gainY\": 4.5") && read(&path).contains("\"gainX\": 5.5"),
        "written half a second later"
    );
    store.file_event_at(t1 + ms(600));
    assert!(store.tick(t1 + ms(900)).is_none(), "our own write isn't a change");

    // Edit by hand, as an editor would: write a new file and move it into place.
    let hand = read(&path).replace("\"gainX\": 5.5", "\"gainX\": 7.25");
    replace(&path, &hand);
    let t2 = t1 + ms(1000);
    store.file_event_at(t2);
    assert!(store.tick(t2 + ms(100)).is_none(), "not yet: more events may follow");
    let (old, new) = store.tick(t2 + RELOAD_DELAY).expect("a hand edit is picked up");
    assert!(old.gain_x == 5.5 && new.gain_x == 7.25 && store.config().gain_x == 7.25);
    assert_eq!(read(&path), hand, "and the file is left as the user wrote it");

    // Edit in place, as VS Code and nano do.
    fs::write(&path, hand.replace("\"gainX\": 7.25", "\"gainX\": 6.5")).unwrap();
    let t3 = t2 + ms(1000);
    store.file_event_at(t3);
    assert!(
        store.tick(t3 + RELOAD_DELAY).is_some_and(|(_, new)| new.gain_x == 6.5),
        "an edit written into the file"
    );

    // A broken file keeps the previous settings and is not overwritten.
    let broken = read(&path) + "oops";
    replace(&path, &broken);
    let t4 = t3 + ms(1000);
    store.file_event_at(t4);
    assert!(store.tick(t4 + RELOAD_DELAY).is_none());
    assert!(
        store.file_broken() && store.config().gain_x == 6.5,
        "a broken file keeps the previous settings"
    );
    assert_eq!(
        store.warnings().last().map(String::as_str),
        Some("still using the previous settings until the file is fixed")
    );
    assert!(
        store.warnings()[0].starts_with("not valid JSON5: Garbage at end around line "),
        "{:?}",
        store.warnings()
    );
    assert_eq!(read(&path), broken, "and is not overwritten");

    // A change in the app writes a good file again.
    let t5 = t4 + ms(1000);
    store.edit_at(t5, |c| c.gain_x = 2.0).unwrap();
    store.tick(t5 + SAVE_DELAY);
    assert!(!store.file_broken() && store.warnings().is_empty());
    assert_eq!(parse_config(read(&path).as_bytes()).config.gain_x, 2.0);

    // A deleted file is written back.
    fs::remove_file(&path).unwrap();
    let t6 = t5 + ms(1000);
    store.file_event_at(t6);
    store.tick(t6 + RELOAD_DELAY);
    assert_eq!(
        &parse_config(read(&path).as_bytes()).config,
        store.config(),
        "a deleted file is written back"
    );

    // Pending changes are written by flush, at once.
    store.edit_at(t6 + ms(1000), |c| c.verbose = true).unwrap();
    store.flush();
    assert!(store.save_due().is_none() && parse_config(read(&path).as_bytes()).config.verbose);
    store.edit_at(t6 + ms(1100), |c| c.verbose = false).unwrap();
}

#[test]
fn save_and_reload_due_in_order() {
    common::setup();
    let _serial = common::serial();
    let dir = common::temp_dir("store-order");
    let path = dir.join("config.json5");
    let mut store = ConfigStore::new(&path);
    store.load();
    assert_eq!(
        read(&path),
        render_config(&AppConfig::default()),
        "no file: the defaults are written"
    );
    let t0 = Instant::now();
    store.edit_at(t0, |c| c.invert_x = true);
    store.file_event_at(t0 + ms(400));
    assert_eq!(store.next_due(), Some(t0 + SAVE_DELAY));
    assert_eq!(store.reload_due(), Some(t0 + ms(400) + RELOAD_DELAY));
    // Both due at once: the save first (it fell due first), then the reload finds our own file.
    assert!(store.tick(t0 + ms(2000)).is_none());
    assert!(store.next_due().is_none() && parse_config(read(&path).as_bytes()).config.invert_x);
}

#[test]
fn files_needing_attention_are_left_alone_at_start() {
    common::setup();
    let _serial = common::serial();
    let dir = common::temp_dir("store-start");
    let path = dir.join("config.json5");

    fs::write(&path, r#"{"scroll": {"gainX": "fast"}}"#).unwrap();
    let mut store = ConfigStore::new(&path);
    store.load();
    assert_eq!(
        read(&path),
        r#"{"scroll": {"gainX": "fast"}}"#,
        "a file with warnings isn't rewritten"
    );
    assert_eq!(
        store.warnings(),
        ["scroll.gainX: expected a number from 0 to 100, using the default"]
    );

    fs::write(&path, "{ oops").unwrap();
    let mut store = ConfigStore::new(&path);
    store.load();
    assert!(store.file_broken());
    assert_eq!(
        store.warnings().last().unwrap(),
        "using the default settings until the file is fixed"
    );
    assert_eq!(read(&path), "{ oops", "a broken file isn't rewritten");
    assert_eq!(store.config(), &AppConfig::default());

    fs::write(&path, r#"{"log": {"verbose": true}}"#).unwrap();
    let mut store = ConfigStore::new(&path);
    store.load();
    assert!(helper_core::log::is_verbose(), "the log follows log.verbose");
    store.edit(|c| c.verbose = false);
    assert!(!helper_core::log::is_verbose());
}

#[test]
fn display_path_uses_a_tilde() {
    let home = std::env::var("HOME").unwrap();
    let store = ConfigStore::new(format!("{home}/.config/x/config.json5"));
    assert_eq!(store.display_path(), "~/.config/x/config.json5");
    assert_eq!(
        ConfigStore::new("/elsewhere/config.json5").display_path(),
        "/elsewhere/config.json5"
    );
    assert!(ConfigStore::default_path().ends_with(".config/dygma-auto-mouse-helper/config.json5"));
}

#[test]
fn watcher_sees_replaced_and_written_files() {
    common::setup();
    let dir = common::temp_dir("watcher");
    let path = dir.join("config.json5");
    fs::write(&path, "{}").unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = Watcher::start(&path, move || {
        let _ = tx.send(());
    });
    let wait = |what: &str| {
        rx.recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("no event for {what}"));
        // Let the burst of events settle, then empty the queue.
        std::thread::sleep(ms(100));
        while rx.try_recv().is_ok() {}
    };
    replace(&path, "{\"a\": 1}");
    wait("a replaced file");
    fs::write(&path, "{\"a\": 2}").unwrap();
    wait("a file written in place (after it was replaced)");
    fs::remove_file(&path).unwrap();
    wait("a deleted file");
    fs::write(&path, "{}").unwrap();
    wait("a new file");
    fs::write(dir.join("other"), "x").unwrap();
    wait("another file in the folder");
    drop(watcher);
}

#[test]
fn watcher_on_a_missing_folder_does_nothing() {
    common::setup();
    let w = Watcher::start("/nonexistent-folder-for-a-test/config.json5", || panic!("no events"));
    drop(w);
}
