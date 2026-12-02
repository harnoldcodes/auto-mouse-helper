//! Settings, key tables and keymap decoding (no UI, no macOS APIs).
//!
//! - [`config`]: the settings, and how config.json5 is read and written
//! - [`store`]: keeps the settings in step with config.json5, plus a file [`store::Watcher`]
//! - [`keys`]: every macOS key code, with names and the Defy keymap code that sends it
//! - [`keymap`]: what each Defy keymap code means, and where each key sits
//! - [`keyboard_model`]: the keyboard's layers and the edits waiting to be written (sans I/O)
//! - [`log`]: the log file
//! - [`json5`]: the JSON5 reader config.json5 is parsed with
//! - [`migrate`]: moves the settings, backups and log from the app's old name

pub mod config;
pub mod json5;
pub mod keyboard_model;
pub mod keymap;
pub mod keys;
pub mod log;
pub mod migrate;
pub mod store;
mod util;

pub use keyboard_model::FocusStatus;
