//! Moves what the app kept under its old name (Dygma Auto-Mouse Helper, up to 0.1.1) to where
//! it keeps it now: the settings folder, the keymap backups and the log. It runs at startup,
//! before anything is read or logged. Each part moves only while nothing is at its new place,
//! so it never overwrites anything, and once moved there's nothing left to move.

use std::path::Path;

use crate::util::home_dir;

/// Each old place under the home folder, and the new one.
const MOVES: &[(&str, &str)] = &[
    (".config/dygma-auto-mouse-helper", ".config/auto-mouse-helper"),
    (
        ".local/state/dygma-auto-mouse-helper/backup",
        ".local/state/auto-mouse-helper/backup",
    ),
    (
        "Library/Logs/dygma-auto-mouse-helper.log",
        "Library/Logs/auto-mouse-helper.log",
    ),
    (
        "Library/Logs/dygma-auto-mouse-helper.old.log",
        "Library/Logs/auto-mouse-helper.old.log",
    ),
];

/// The old state folder: removed once the backups are out of it, if that leaves it empty (a
/// copy built from source also keeps its signing certificate there).
const OLD_STATE: &str = ".local/state/dygma-auto-mouse-helper";

/// The old name's bundle ID.
pub const OLD_BUNDLE_ID: &str = "io.github.harnoldcodes.dygma-auto-mouse-helper";

/// The LaunchAgent the old name started at login with, when macOS refused a login item.
pub const OLD_LOGIN_AGENT_LABEL: &str = "io.github.harnoldcodes.dygma-auto-mouse-helper.login";

/// Moves what's under the old name in the home folder. Returns a line for the log for each
/// move, or for each one that failed.
pub fn from_old_name() -> Vec<String> {
    from_old_name_in(&home_dir())
}

/// [`from_old_name`] for the home folder `home`.
pub fn from_old_name_in(home: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    for (old, new) in MOVES {
        let (from, to) = (home.join(old), home.join(new));
        if from.symlink_metadata().is_err() || to.symlink_metadata().is_ok() {
            continue;
        }
        let moved = to
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::rename(&from, &to));
        lines.push(match moved {
            Ok(()) => format!("moved ~/{old} to ~/{new} (the app's old name)"),
            Err(e) => format!("couldn't move ~/{old} to ~/{new}: {e}"),
        });
    }
    // remove_dir only removes an empty folder.
    let _ = std::fs::remove_dir(home.join(OLD_STATE));
    lines
}
