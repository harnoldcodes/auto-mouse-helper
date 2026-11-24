//! Holds the settings and keeps them in step with config.json5, the only place they live.
//! Edits made in the app are written to the file (half a second after the last change);
//! edits made to the file are picked up within a moment. A file that isn't valid JSON5 is
//! never overwritten by the app on its own, and the previous settings stay in use.
//!
//! The store has no timers or threads of its own. The app owns it (on its main thread) and:
//! - calls [`ConfigStore::edit`] to change settings, and gets (old, new) back when they changed;
//! - calls [`ConfigStore::file_event`] when the [`Watcher`] reports a change to the file;
//! - calls [`ConfigStore::tick`] once [`ConfigStore::next_due`] has passed, which saves or
//!   reloads and returns (old, new) when a reload changed the settings;
//! - calls [`ConfigStore::flush`] on quit.

use std::fs;
use std::io;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::config::{parse_config, render_config, AppConfig};
use crate::log::{log, set_verbose, vlog};
use crate::util;

/// How long after the last change in the app the file is written.
pub const SAVE_DELAY: Duration = Duration::from_millis(500);
/// How long after the last file event the file is read again.
pub const RELOAD_DELAY: Duration = Duration::from_millis(200);

pub struct ConfigStore {
    path: PathBuf,
    config: AppConfig,
    warnings: Vec<String>,
    file_broken: bool,
    /// What the file held when last read or written.
    last_data: Option<Vec<u8>>,
    save_at: Option<Instant>,
    reload_at: Option<Instant>,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        ConfigStore {
            path: path.into(),
            config: AppConfig::default(),
            warnings: Vec::new(),
            file_broken: false,
            last_data: None,
            save_at: None,
            reload_at: None,
        }
    }

    /// ~/.config/dygma-auto-mouse-helper/config.json5
    pub fn default_path() -> PathBuf {
        util::expand_tilde("~/.config/dygma-auto-mouse-helper/config.json5")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The path as the window shows it, with ~ for the home folder ($HOME, so the README's
    /// screenshots can stand in a home folder of their own).
    pub fn display_path(&self) -> String {
        let path = self.path.to_string_lossy();
        let homes = [std::env::var_os("HOME").map(PathBuf::from), util::passwd_home()];
        for home in homes.into_iter().flatten() {
            let home = home.to_string_lossy().trim_end_matches('/').to_string();
            if home.is_empty() {
                continue;
            }
            if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
                return format!("~/{rest}");
            }
        }
        path.into_owned()
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Problems found in the file the last time it was read (or written).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The file couldn't be read as JSON5; the app is using the settings it had before.
    pub fn file_broken(&self) -> bool {
        self.file_broken
    }

    /// Reads the file, or writes the defaults if there is none.
    pub fn load(&mut self) {
        if let Some(dir) = self.path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        match fs::read(&self.path) {
            Ok(data) => {
                self.apply(&data, true);
                // Bring an older or partial file into the current form (every setting, with its
                // comment), unless something in it needs the user's attention first.
                if !self.file_broken && self.warnings.is_empty() && data != render_config(&self.config).as_bytes() {
                    log(&format!(
                        "config: rewriting {} in the current form",
                        self.path.display()
                    ));
                    self.write_now();
                }
            }
            Err(_) => {
                log(&format!(
                    "config: {} not found; writing the defaults",
                    self.path.display()
                ));
                self.config = AppConfig::default();
                self.write_now();
            }
        }
        set_verbose(self.config.verbose);
    }

    /// Changes settings from the app. Saved to the file shortly after the last change.
    /// Returns (old, new) when something changed.
    pub fn edit(&mut self, change: impl FnOnce(&mut AppConfig)) -> Option<(AppConfig, AppConfig)> {
        self.edit_at(Instant::now(), change)
    }

    /// [`ConfigStore::edit`] at a given moment (for tests).
    pub fn edit_at(&mut self, now: Instant, change: impl FnOnce(&mut AppConfig)) -> Option<(AppConfig, AppConfig)> {
        let mut c = self.config.clone();
        change(&mut c);
        if c == self.config {
            return None;
        }
        let old = std::mem::replace(&mut self.config, c);
        set_verbose(self.config.verbose);
        self.save_at = Some(now + SAVE_DELAY);
        Some((old, self.config.clone()))
    }

    /// Writes pending changes now (on quit).
    pub fn flush(&mut self) {
        if self.save_at.take().is_some() {
            self.write_now();
        }
    }

    /// When a change made in the app is due to be written, if one is waiting.
    pub fn save_due(&self) -> Option<Instant> {
        self.save_at
    }

    /// When the file is due to be read again after a file event, if one is waiting.
    pub fn reload_due(&self) -> Option<Instant> {
        self.reload_at
    }

    /// When [`ConfigStore::tick`] next has work: the earlier of the two above.
    pub fn next_due(&self) -> Option<Instant> {
        match (self.save_at, self.reload_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// The file or its folder changed (from the [`Watcher`]): read it again shortly, once
    /// the events stop.
    pub fn file_event(&mut self) {
        self.file_event_at(Instant::now());
    }

    /// [`ConfigStore::file_event`] at a given moment (for tests).
    pub fn file_event_at(&mut self, now: Instant) {
        self.reload_at = Some(now + RELOAD_DELAY);
    }

    /// Does what is due by `now`, in the order it fell due: a save, a reload, or both.
    /// Returns (old, new) when a reload changed the settings.
    pub fn tick(&mut self, now: Instant) -> Option<(AppConfig, AppConfig)> {
        let mut changed = None;
        loop {
            let save = self.save_at.filter(|&t| t <= now);
            let reload = self.reload_at.filter(|&t| t <= now);
            match (save, reload) {
                (None, None) => break,
                (Some(s), Some(r)) if r < s => changed = self.reload_from_disk().or(changed),
                (Some(_), _) => {
                    self.save_at = None;
                    self.write_now();
                }
                (None, Some(_)) => changed = self.reload_from_disk().or(changed),
            }
        }
        changed
    }

    fn write_now(&mut self) {
        let data = render_config(&self.config).into_bytes();
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        match fs::write(&tmp, &data).and_then(|_| fs::rename(&tmp, &self.path)) {
            Ok(()) => {
                self.last_data = Some(data);
                self.warnings.clear();
                self.file_broken = false;
                vlog(|| "config: saved".into());
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                log(&format!(
                    "config: couldn't write {}: {}",
                    self.path.display(),
                    describe(&e)
                ));
                self.warnings = vec![format!("couldn't save: {}", describe(&e))];
            }
        }
    }

    /// Takes in what the file holds. Returns (old, new) when a reload changed the settings.
    fn apply(&mut self, data: &[u8], initial: bool) -> Option<(AppConfig, AppConfig)> {
        self.last_data = Some(data.to_vec());
        let p = parse_config(data);
        if !p.valid {
            self.file_broken = true;
            self.warnings = p.warnings.clone();
            self.warnings.push(
                if initial {
                    "using the default settings until the file is fixed"
                } else {
                    "still using the previous settings until the file is fixed"
                }
                .into(),
            );
            log(&format!("config: {}", p.warnings.join("; ")));
            return None;
        }
        self.file_broken = false;
        self.warnings = p.warnings.clone();
        for w in &p.warnings {
            log(&format!("config warning: {w}"));
        }
        if p.config != self.config || initial {
            let old = std::mem::replace(&mut self.config, p.config);
            set_verbose(self.config.verbose);
            if !initial {
                log(&format!("config: reloaded {}", self.path.display()));
                return Some((old, self.config.clone()));
            }
        }
        None
    }

    fn reload_from_disk(&mut self) -> Option<(AppConfig, AppConfig)> {
        self.reload_at = None;
        if self.save_at.is_some() {
            return None; // our own change is about to be written
        }
        match fs::read(&self.path) {
            Err(_) => {
                if self.last_data.is_some() {
                    log(&format!(
                        "config: {} was removed; writing the current settings back",
                        self.path.display()
                    ));
                    self.write_now();
                }
                None
            }
            Ok(data) if self.last_data.as_deref() == Some(&data[..]) => None,
            Ok(data) => self.apply(&data, false),
        }
    }
}

/// An I/O error without Rust's "(os error N)" suffix.
fn describe(e: &io::Error) -> String {
    let s = e.to_string();
    match s.find(" (os error") {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

// MARK: - Watching

/// Watches the settings file's folder, for editors (and this app) that save by replacing the
/// file, and the file itself, for editors that write into it. `notify` is called on a
/// background thread after each change; pass it on to [`ConfigStore::file_event`] on the
/// thread that owns the store. Stops when dropped.
pub struct Watcher {
    kq: RawFd,
    thread: Option<JoinHandle<()>>,
}

const STOP: usize = 1;

impl Watcher {
    pub fn start(path: impl Into<PathBuf>, notify: impl Fn() + Send + 'static) -> Watcher {
        let path: PathBuf = path.into();
        let dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let kq = unsafe { libc::kqueue() };
        let dir_fd = open_evtonly(&dir);
        if kq < 0 || dir_fd < 0 {
            log(&format!("config: can't watch {}", dir.display()));
            if dir_fd >= 0 {
                unsafe { libc::close(dir_fd) };
            }
            if kq >= 0 {
                unsafe { libc::close(kq) };
            }
            return Watcher { kq: -1, thread: None };
        }
        let dir_flags = libc::NOTE_WRITE | libc::NOTE_RENAME | libc::NOTE_DELETE;
        register(
            kq,
            dir_fd as usize,
            libc::EVFILT_VNODE,
            libc::EV_ADD | libc::EV_CLEAR,
            dir_flags,
        );
        register(kq, STOP, libc::EVFILT_USER, libc::EV_ADD | libc::EV_CLEAR, 0);
        let thread = std::thread::Builder::new()
            .name("config-watcher".into())
            .spawn(move || run(kq, dir_fd, &path, notify))
            .ok();
        if thread.is_none() {
            unsafe { libc::close(dir_fd) };
        }
        Watcher { kq, thread }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            register(self.kq, STOP, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER);
            let _ = t.join();
        }
        if self.kq >= 0 {
            unsafe { libc::close(self.kq) };
        }
    }
}

fn open_evtonly(path: &Path) -> RawFd {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return -1;
    };
    unsafe { libc::open(c.as_ptr(), libc::O_EVTONLY) }
}

fn register(kq: RawFd, ident: usize, filter: i16, flags: u16, fflags: u32) {
    let ev = libc::kevent {
        ident,
        filter,
        flags,
        fflags,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    unsafe { libc::kevent(kq, &ev, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
}

fn run(kq: RawFd, dir_fd: RawFd, path: &Path, notify: impl Fn()) {
    let file_flags = libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_DELETE | libc::NOTE_RENAME;
    let watch_file = |old: RawFd| {
        if old >= 0 {
            unsafe { libc::close(old) }; // closing it also takes it out of the queue
        }
        let fd = open_evtonly(path);
        if fd >= 0 {
            register(
                kq,
                fd as usize,
                libc::EVFILT_VNODE,
                libc::EV_ADD | libc::EV_CLEAR,
                file_flags,
            );
        }
        fd
    };
    let mut file_fd = watch_file(-1);
    let mut events: [libc::kevent; 8] = unsafe { std::mem::zeroed() };
    loop {
        let n = unsafe {
            libc::kevent(
                kq,
                std::ptr::null(),
                0,
                events.as_mut_ptr(),
                events.len() as i32,
                std::ptr::null(),
            )
        };
        if n < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if events[..n as usize].iter().any(|e| e.filter == libc::EVFILT_USER) {
            break;
        }
        // The file may have been replaced, so watch whatever is at the path now.
        file_fd = watch_file(file_fd);
        notify();
    }
    if file_fd >= 0 {
        unsafe { libc::close(file_fd) };
    }
    unsafe { libc::close(dir_fd) };
}
