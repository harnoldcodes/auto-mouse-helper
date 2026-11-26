//! Appends to ~/Library/Logs/dygma-auto-mouse-helper.log. Lines from [`vlog`] only appear
//! when "log.verbose" is on. The file is moved to .old.log once it passes 2 MB. The tests set
//! DYGMA_AUTO_MOUSE_HELPER_LOG to log somewhere else.
//!
//! Lines are stamped when logged and written by a background thread, so callers (the event
//! tap among them) never wait for the disk. [`flush`] waits until every line so far is written.

use std::fs::{self, File, OpenOptions};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::time::SystemTime;

use crate::util;

static VERBOSE: AtomicBool = AtomicBool::new(false);
static ECHO: AtomicBool = AtomicBool::new(false);
const MAX_SIZE: u64 = 2_000_000;

enum Message {
    Line(String),
    Flush(Sender<()>),
}

static PATH: OnceLock<PathBuf> = OnceLock::new();

/// Logs to `path` instead of the usual file. Only before anything has been logged: false after.
pub fn set_log_path(path: PathBuf) -> bool {
    PATH.set(path).is_ok()
}

/// The log file: the one given to [`set_log_path`], else $DYGMA_AUTO_MOUSE_HELPER_LOG, else
/// ~/Library/Logs/dygma-auto-mouse-helper.log.
pub fn log_path() -> &'static Path {
    PATH.get_or_init(|| match std::env::var_os("DYGMA_AUTO_MOUSE_HELPER_LOG") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => util::expand_tilde("~/Library/Logs/dygma-auto-mouse-helper.log"),
    })
}

/// Turns the lines from [`vlog`] on or off.
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, Ordering::Relaxed);
}

pub fn is_verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// Also print each line to stdout (command-line use).
pub fn set_echo(on: bool) {
    ECHO.store(on, Ordering::Relaxed);
}

/// Logs a line.
pub fn log(s: &str) {
    let line = format!("{} {}\n", stamp(SystemTime::now()), s);
    if ECHO.load(Ordering::Relaxed) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(line.as_bytes());
        let _ = out.flush();
    }
    if let Some(tx) = writer() {
        let _ = tx.send(Message::Line(line));
    }
}

/// Logs a line only while verbose logging is on; the line is only made then.
pub fn vlog(s: impl FnOnce() -> String) {
    if is_verbose() {
        log(&s());
    }
}

/// Waits until every line logged so far is in the file (on quit).
pub fn flush() {
    let Some(tx) = writer() else { return };
    let (done, wait) = mpsc::channel();
    if tx.send(Message::Flush(done)).is_ok() {
        let _ = wait.recv();
    }
}

/// `log!("x {}", y)`: [`log`] with format arguments.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::log(&format!($($arg)*)) };
}

/// `vlog!("x {}", y)`: [`vlog`] with format arguments, formatted only while verbose.
#[macro_export]
macro_rules! vlog {
    ($($arg:tt)*) => { $crate::log::vlog(|| format!($($arg)*)) };
}

/// `yyyy-MM-dd HH:mm:ss.SSS` in local time.
fn stamp(t: SystemTime) -> String {
    let l = util::local_time(t);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        l.year, l.month, l.day, l.hour, l.minute, l.second, l.millis
    )
}

fn writer() -> Option<&'static Sender<Message>> {
    static TX: OnceLock<Option<Sender<Message>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("log".into())
            .spawn(move || run(rx))
            .ok()
            .map(|_| tx)
    })
    .as_ref()
}

fn run(rx: Receiver<Message>) {
    let path = log_path();
    let mut file: Option<File> = None;
    for m in rx {
        match m {
            Message::Line(line) => append(path, &mut file, &line),
            Message::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

fn append(path: &Path, file: &mut Option<File>, line: &str) {
    if file.is_none() {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        *file = OpenOptions::new().create(true).append(true).open(path).ok();
    }
    let Some(f) = file.as_mut() else { return };
    let _ = f.write_all(line.as_bytes());
    if f.stream_position().is_ok_and(|p| p > MAX_SIZE) {
        *file = None;
        let old = old_path(path);
        let _ = fs::remove_file(&old);
        let _ = fs::rename(path, &old);
    }
}

/// dygma-auto-mouse-helper.log → dygma-auto-mouse-helper.old.log
fn old_path(path: &Path) -> PathBuf {
    let mut s = path.with_extension("").into_os_string();
    s.push(".old.log");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_log_name() {
        assert_eq!(old_path(Path::new("/x/a.log")), Path::new("/x/a.old.log"));
        assert_eq!(old_path(Path::new("/x/a")), Path::new("/x/a.old.log"));
    }

    #[test]
    fn stamp_format() {
        let s = stamp(SystemTime::now());
        assert_eq!(s.len(), 23, "{s}");
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], " ");
        assert_eq!(&s[19..20], ".");
    }

    #[test]
    fn rotates_past_2_mb() {
        let dir = std::env::temp_dir().join(format!("helper-core-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("t.log");
        let mut file = None;
        let line = "x".repeat(999_999) + "\n";
        append(&path, &mut file, &line);
        append(&path, &mut file, &line);
        assert!(path.exists() && !dir.join("t.old.log").exists());
        append(&path, &mut file, "y\n");
        assert!(!path.exists() && dir.join("t.old.log").exists());
        append(&path, &mut file, "z\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "z\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
