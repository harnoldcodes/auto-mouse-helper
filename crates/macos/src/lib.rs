//! The macOS APIs the helper uses, as small safe wrappers. No app logic lives here: the app
//! crate decides what to do with the devices, keys and ports these modules report.
//!
//! - [`hid`]: mice and trackballs through IOKit HID (input values, attach/remove, and the
//!   I/O Kit messages that say another app took a device over).
//! - [`focus`]: a Dygma keyboard's Focus serial port, on its own I/O thread.
//! - [`oryx`]: a ZSA keyboard's Oryx raw HID connection (layer switching).
//! - [`cg`]: CoreGraphics scrolling and pointer calls.
//! - [`event_tap`]: a session event tap (keys, clicks, pointer motion).
//! - [`hotkey`]: a global shortcut as a Carbon hot key.
//! - [`system`]: permissions, the login item, running apps, notifications, bundle info and
//!   NSWorkspace.
//!
//! Unless an item says otherwise, use it on the main thread: callbacks arrive through the
//! main run loop, which the app's UI toolkit runs.

#![cfg(target_os = "macos")]
#![warn(missing_docs)]

mod callback;
mod cf;
mod iokit;
mod log;

pub mod cg;
pub mod event_tap;
pub mod focus;
pub mod hid;
pub mod hotkey;
pub mod oryx;
pub mod system;

pub use callback::on_main_thread;
pub use cf::run_main_loop;
pub use event_tap::{EventTap, TapAction, TapEvent, TapKind};
pub use focus::{Focus, FocusStatus};
pub use hid::{HidDevice, HidEvent, HidManager};
pub use hotkey::HotKey;
pub use oryx::{Oryx, OryxEvent};
pub use system::{AppWatcher, LoginItemStatus, Observer, RunningApp};
