//! The keyboard's layers as read over Focus, plus the click edits waiting to be written.
//!
//! The model never talks to the keyboard itself. [`KeyboardModel::read`],
//! [`KeyboardModel::write`] and [`KeyboardModel::follow`] may return a [`Command`]; the app
//! sends it over the Focus serial port and hands the reply (None: no port, or no reply) to
//! [`KeyboardModel::on_reply`], which may return the next command, until it returns None.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::{AppConfig, ScrollKeyRole};
use crate::json5::{self, Value};
use crate::keymap::{self, hid_code_for_mac_key, KEYS_PER_LAYER, TRANSPARENT};
use crate::keys::key_name;
use crate::log::log;
use crate::util;

/// The keyboard's Focus serial port, as the app last saw it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum FocusStatus {
    #[default]
    NotFound,
    /// Open, at this device path.
    Open(String),
    Paused,
}

/// A Focus command to send, and how long to wait for its reply.
#[derive(Clone, PartialEq, Debug)]
pub struct Command {
    pub text: String,
    pub timeout_secs: f64,
}

impl Command {
    fn new(text: impl Into<String>, timeout_secs: f64) -> Self {
        Command {
            text: text.into(),
            timeout_secs,
        }
    }
}

/// A scroll key change still to be written, for the banner.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FollowNotice {
    pub role: ScrollKeyRole,
    /// The macOS key the keyboard sends.
    pub was: i32,
    /// The macOS key the setting says.
    pub now: i32,
    /// Where the keys are, one entry per key.
    pub layers: Vec<usize>,
}

/// A scroll key change made before the keymap was read, applied once it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WaitingFollow {
    pub role: ScrollKeyRole,
    pub from: i32,
    pub to: i32,
}

/// A scroll key change waiting for the keymap to be read: the key the keyboard may still
/// send, and the setting now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WaitingNotice {
    pub role: ScrollKeyRole,
    pub was: i32,
    pub now: Option<i32>,
}

/// Where a read or write is.
#[derive(Clone, PartialEq, Debug)]
enum Step {
    Idle,
    ReadKeymap,
    ReadSuperkeys(Vec<i32>),
    Write {
        next: Vec<i32>,
        backup: PathBuf,
        edited: usize,
    },
    ReadBack {
        next: Vec<i32>,
        backup: PathBuf,
        edited: usize,
    },
}

#[derive(Clone, Debug)]
pub struct KeyboardModel {
    keymap: Vec<i32>,
    superkeys: Vec<Vec<i32>>,
    layer_names: Vec<String>,
    busy: bool,
    message: String,
    failed: bool,
    /// Edits not yet written: layer → key index → code.
    pub pending: BTreeMap<usize, BTreeMap<usize, i32>>,
    followed_from: BTreeMap<ScrollKeyRole, i32>,
    waiting_follows: Vec<WaitingFollow>,
    step: Step,
    backup_dir: PathBuf,
    bazecor_config: PathBuf,
}

impl Default for KeyboardModel {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyboardModel {
    pub fn new() -> Self {
        Self::with_paths(Self::backup_dir(), Self::bazecor_config_path())
    }

    /// A model that keeps its backups in `backup_dir` and reads layer names from
    /// `bazecor_config` (for tests).
    pub fn with_paths(backup_dir: impl Into<PathBuf>, bazecor_config: impl Into<PathBuf>) -> Self {
        KeyboardModel {
            keymap: Vec::new(),
            superkeys: Vec::new(),
            layer_names: Vec::new(),
            busy: false,
            message: String::new(),
            failed: false,
            pending: BTreeMap::new(),
            followed_from: BTreeMap::new(),
            waiting_follows: Vec::new(),
            step: Step::Idle,
            backup_dir: backup_dir.into(),
            bazecor_config: bazecor_config.into(),
        }
    }

    /// ~/.local/state/dygma-auto-mouse-helper/backup
    pub fn backup_dir() -> PathBuf {
        util::expand_tilde("~/.local/state/dygma-auto-mouse-helper/backup")
    }

    /// ~/Library/Application Support/Bazecor/config.json
    pub fn bazecor_config_path() -> PathBuf {
        util::expand_tilde("~/Library/Application Support/Bazecor/config.json")
    }

    pub fn keymap(&self) -> &[i32] {
        &self.keymap
    }
    pub fn superkeys(&self) -> &[Vec<i32>] {
        &self.superkeys
    }
    pub fn layer_names(&self) -> &[String] {
        &self.layer_names
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn message(&self) -> &str {
        &self.message
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
    /// Scroll keys changed on the Scroll Key tab while the keyboard still sends the old key:
    /// the role → the macOS key the keyboard sends. The keys that send it have pending edits
    /// to the new key. Cleared by a write or a discard.
    pub fn followed_from(&self) -> &BTreeMap<ScrollKeyRole, i32> {
        &self.followed_from
    }
    /// Scroll key changes made before the keymap was read, applied once it is.
    pub fn waiting_follows(&self) -> &[WaitingFollow] {
        &self.waiting_follows
    }

    pub fn layers(&self) -> usize {
        self.keymap.len() / KEYS_PER_LAYER
    }

    pub fn loaded(&self) -> bool {
        self.layers() > 0
    }

    pub fn layer_name(&self, n: usize) -> String {
        match self.layer_names.get(n) {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("Layer {}", n + 1),
        }
    }

    /// A layer's codes with the pending edits in place.
    pub fn codes(&self, layer: usize) -> Vec<i32> {
        if (layer + 1) * KEYS_PER_LAYER > self.keymap.len() {
            return Vec::new();
        }
        let mut c = self.keymap[layer * KEYS_PER_LAYER..(layer + 1) * KEYS_PER_LAYER].to_vec();
        if let Some(edits) = self.pending.get(&layer) {
            for (&i, &v) in edits {
                c[i] = v;
            }
        }
        c
    }

    pub fn is_empty(&self, layer: usize) -> bool {
        self.codes(layer).iter().all(|&c| c == TRANSPARENT || c == 0)
    }

    pub fn pending_count(&self) -> usize {
        self.pending.values().map(BTreeMap::len).sum()
    }

    /// Sets (or with None, or the code the keyboard has, drops) a pending edit.
    pub fn set_pending(&mut self, layer: usize, key: usize, code: Option<i32>) {
        let Some(&original) = self.keymap.get(layer * KEYS_PER_LAYER + key) else {
            return;
        };
        let l = self.pending.entry(layer).or_default();
        match code {
            Some(c) if c != original => {
                l.insert(key, c);
            }
            _ => {
                l.remove(&key);
            }
        }
        if l.is_empty() {
            self.pending.remove(&layer);
        }
    }

    // MARK: Scroll keys

    /// The scroll key for `role` changed from `from` to `to`: every key, on any layer, that
    /// sends `from` gets a pending edit to send `to`, so it still scrolls once written.
    /// Returns a command to send when the keymap has to be read first.
    pub fn follow(&mut self, role: ScrollKeyRole, from: Option<i32>, to: Option<i32>) -> Option<Command> {
        // A scroll key turned off (or moved to another role, as when switching to separate
        // keys) leaves the keyboard as it is.
        let (Some(from), Some(to)) = (from, to) else {
            return None;
        };
        if from == to {
            return None;
        }
        let (Some(from_hid), Some(to_hid)) = (hid_code_for_mac_key(from), hid_code_for_mac_key(to)) else {
            return None;
        };
        if !self.loaded() {
            self.waiting_follows.push(WaitingFollow { role, from, to });
            return if self.busy { None } else { self.read() };
        }
        // The keys to move: those that send the key the keyboard has for this role (while an
        // earlier change waits to be written, that is the key from before it), and keys set to
        // the scroll key here and not yet written. A key that already sent `from` for some other
        // reason, before a change passed through it, stays as it is.
        let base = self
            .followed_from
            .get(&role)
            .and_then(|&k| hid_code_for_mac_key(k))
            .unwrap_or(from_hid);
        let mut moved = 0;
        for layer in 0..self.layers() {
            for (i, c) in self.codes(layer).into_iter().enumerate() {
                let edited = self.pending.get(&layer).is_some_and(|l| l.contains_key(&i));
                if c == from_hid && (self.keymap[layer * KEYS_PER_LAYER + i] == base || edited) {
                    self.set_pending(layer, i, Some(to_hid));
                    moved += 1;
                }
            }
        }
        if moved > 0 {
            self.followed_from.entry(role).or_insert(from);
            log(&format!(
                "keymap: {moved} key(s) that send {} set to {}, not yet written",
                key_name(from),
                key_name(to)
            ));
        }
        if self.followed_from.get(&role) == Some(&to) {
            self.followed_from.remove(&role);
        }
        None
    }

    /// The scroll key changes still to be written, for the banner.
    pub fn follow_notices(&self, config: &AppConfig) -> Vec<FollowNotice> {
        let mut out = Vec::new();
        for role in ScrollKeyRole::ALL {
            let (Some(&was), Some(now)) = (self.followed_from.get(&role), role.get(config)) else {
                continue;
            };
            let (Some(was_hid), Some(now_hid)) = (hid_code_for_mac_key(was), hid_code_for_mac_key(now)) else {
                continue;
            };
            let mut layers = Vec::new();
            for layer in 0..self.layers() {
                let current = self.codes(layer);
                for (i, &c) in current.iter().enumerate() {
                    if self.keymap[layer * KEYS_PER_LAYER + i] == was_hid && c == now_hid {
                        layers.push(layer);
                    }
                }
            }
            if !layers.is_empty() {
                out.push(FollowNotice { role, was, now, layers });
            }
        }
        out
    }

    /// Scroll key changes waiting for the keymap to be read, leaving out any changed back since.
    pub fn waiting_notices(&self, config: &AppConfig) -> Vec<WaitingNotice> {
        ScrollKeyRole::ALL
            .into_iter()
            .filter_map(|role| {
                let first = self.waiting_follows.iter().find(|w| w.role == role)?;
                let now = role.get(config);
                (Some(first.from) != now).then_some(WaitingNotice {
                    role,
                    was: first.from,
                    now,
                })
            })
            .collect()
    }

    /// Drops every edit not yet written. Returns the scroll keys to put back, so the settings
    /// match the keyboard again: set each role to its key (with `ScrollKeyRole::set`), and
    /// don't pass those changes to [`KeyboardModel::follow`] (the keyboard already sends them).
    pub fn discard(&mut self, config: &AppConfig) -> Vec<(ScrollKeyRole, i32)> {
        let mut back = self.followed_from.clone();
        for w in self.waiting_notices(config) {
            back.insert(w.role, w.was);
        }
        self.waiting_follows.clear();
        self.pending.clear();
        self.followed_from.clear();
        back.into_iter().collect()
    }

    // MARK: Focus

    /// Starts reading the keymap. Returns the first command, or None when busy.
    pub fn read(&mut self) -> Option<Command> {
        if self.busy {
            return None;
        }
        self.busy = true;
        self.failed = false;
        self.message = "Reading the keyboard…".into();
        self.step = Step::ReadKeymap;
        Some(Command::new("keymap.custom", 5.0))
    }

    /// Forgets the keymap and any edits, with `message` saying why (another keyboard was
    /// chosen, or this one's keymap can't be read). `failed` colours the message as a problem.
    pub fn forget(&mut self, message: &str, failed: bool) {
        self.keymap.clear();
        self.superkeys.clear();
        self.layer_names.clear();
        self.pending.clear();
        self.followed_from.clear();
        self.waiting_follows.clear();
        self.step = Step::Idle;
        self.finish(failed, message.into());
    }

    /// Writes the pending edits: backs up the whole keymap, writes it with only the edited
    /// keys changed, reads it back and checks. Returns the first command, or None when there
    /// is nothing to do or the backup failed.
    pub fn write(&mut self) -> Option<Command> {
        if self.busy || !self.loaded() || self.pending_count() == 0 {
            return None;
        }
        self.busy = true;
        self.failed = false;
        self.message = "Writing…".into();
        let mut next = self.keymap.clone();
        for (&layer, keys) in &self.pending {
            for (&i, &c) in keys {
                next[layer * KEYS_PER_LAYER + i] = c;
            }
        }
        let backup = match self.save_backup() {
            Ok(path) => path,
            Err(e) => {
                self.finish(
                    true,
                    format!("Couldn't save a backup first, so nothing was written: {e}"),
                );
                return None;
            }
        };
        let text = format!("keymap.custom {}", join(&next, " "));
        self.step = Step::Write {
            next,
            backup,
            edited: self.pending_count(),
        };
        Some(Command::new(text, 10.0))
    }

    /// The reply to the last command (None: no port, or no reply), and the port's status now
    /// (for the message when there was no reply). Returns the next command to send, if any.
    pub fn on_reply(&mut self, reply: Option<&str>, status: &FocusStatus) -> Option<Command> {
        match std::mem::replace(&mut self.step, Step::Idle) {
            Step::Idle => None,
            Step::ReadKeymap => {
                let codes = reply.map(numbers).unwrap_or_default();
                if codes.is_empty() || !codes.len().is_multiple_of(KEYS_PER_LAYER) {
                    self.finish(true, unavailable_message(status).into());
                    return None;
                }
                self.step = Step::ReadSuperkeys(codes);
                Some(Command::new("superkeys.map", 5.0))
            }
            Step::ReadSuperkeys(codes) => {
                let flat = reply.map(numbers).unwrap_or_default();
                let names = bazecor_layer_names_at(&self.bazecor_config);
                self.set_data(codes, keymap::split_superkeys(&flat), names);
                self.finish(false, format!("Read {} layers at {}.", self.layers(), time_now()));
                for f in std::mem::take(&mut self.waiting_follows) {
                    self.follow(f.role, Some(f.from), Some(f.to));
                }
                None
            }
            Step::Write { next, backup, edited } => {
                if reply.is_none() {
                    self.finish(true, unavailable_message(status).into());
                    return None;
                }
                self.step = Step::ReadBack { next, backup, edited };
                Some(Command::new("keymap.custom", 5.0))
            }
            Step::ReadBack { next, backup, edited } => {
                let codes = reply.map(numbers).unwrap_or_default();
                if codes == next {
                    self.keymap = codes;
                    self.pending.clear();
                    self.followed_from.clear();
                    log(&format!("keymap: wrote {edited} key(s); backup {}", backup.display()));
                    let s = if edited == 1 { "" } else { "s" };
                    self.finish(
                        false,
                        format!("Wrote {edited} key{s} to the keyboard. Backup: {}", backup.display()),
                    );
                } else {
                    log(&format!(
                        "keymap: write didn't read back the same; backup {}",
                        backup.display()
                    ));
                    if !codes.is_empty() {
                        self.keymap = codes;
                    }
                    self.finish(
                        true,
                        format!(
                            "The keyboard didn't read back what was written. Your keymap before the write is in {}.",
                            backup.display()
                        ),
                    );
                }
                None
            }
        }
    }

    pub fn set_data(&mut self, keymap: Vec<i32>, superkeys: Vec<Vec<i32>>, layer_names: Vec<String>) {
        self.keymap = keymap;
        self.superkeys = superkeys;
        self.layer_names = layer_names;
    }

    fn finish(&mut self, failed: bool, message: String) {
        self.busy = false;
        self.failed = failed;
        self.message = message;
    }

    /// Writes the keymap as it is on the keyboard to keymap-yyyyMMdd-HHmmss.json.
    fn save_backup(&self) -> std::io::Result<PathBuf> {
        fs::create_dir_all(&self.backup_dir)?;
        let t = util::local_time(SystemTime::now());
        let name = format!(
            "keymap-{:04}{:02}{:02}-{:02}{:02}{:02}.json",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        );
        let path = self.backup_dir.join(name);
        fs::write(&path, format!("{{\"keymap.custom\":[{}]}}", join(&self.keymap, ",")))?;
        Ok(path)
    }
}

fn unavailable_message(status: &FocusStatus) -> &'static str {
    match status {
        FocusStatus::Paused => "The helper has let go of the keyboard (paused, or Bazecor is open).",
        FocusStatus::NotFound => "The keyboard isn't connected by USB.",
        FocusStatus::Open(_) => "The keyboard didn't answer. Try again.",
    }
}

/// The numbers in a Focus reply, which separates them with spaces and line breaks.
fn numbers(reply: &str) -> Vec<i32> {
    reply
        .split([' ', '\n', '\r'])
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect()
}

fn join(codes: &[i32], sep: &str) -> String {
    codes.iter().map(i32::to_string).collect::<Vec<_>>().join(sep)
}

/// HH:mm:ss
fn time_now() -> String {
    let t = util::local_time(SystemTime::now());
    format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)
}

/// Layer names live only in Bazecor's own settings, not on the keyboard.
pub fn bazecor_layer_names() -> Vec<String> {
    bazecor_layer_names_at(&KeyboardModel::bazecor_config_path())
}

/// The layer names in a Bazecor config.json: the first neuron's layers, in id order.
pub fn bazecor_layer_names_at(path: &Path) -> Vec<String> {
    let Ok(data) = fs::read(path) else { return Vec::new() };
    let Ok(Value::Object(root)) = json5::parse(&data) else {
        return Vec::new();
    };
    let objects = |v: Option<&Value>| -> Option<Vec<crate::json5::Object>> {
        v?.as_array()?.iter().map(|x| x.as_object().cloned()).collect()
    };
    let Some(neurons) = objects(root.get("neurons")) else {
        return Vec::new();
    };
    let Some(layers) = neurons.first().and_then(|n| objects(n.get("layers"))) else {
        return Vec::new();
    };
    let id = |l: &crate::json5::Object| -> i64 {
        match l.get("id") {
            Some(Value::Number(n)) if *n == n.trunc() && n.abs() < 9.2e18 => *n as i64,
            Some(Value::Bool(b)) => *b as i64,
            _ => 0,
        }
    };
    let mut sorted = layers;
    sorted.sort_by_key(|l| id(l));
    sorted
        .iter()
        .map(|l| util::trim_swift_whitespace(l.get("name").and_then(Value::as_str).unwrap_or("")).to_string())
        .collect()
}
