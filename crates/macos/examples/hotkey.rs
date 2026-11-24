//! Registers a hot key, then the same shortcut from a second HotKey, which macOS refuses.
//! Press the shortcut (Control-Option-Shift-Command-F19) within 5 seconds to see it fire,
//! if this process gets Carbon events from its run loop.
//!
//! cargo run -p helper-macos --example hotkey

use helper_macos::hotkey::{HotKey, EVENT_HOT_KEY_EXISTS_ERR};
use helper_macos::run_main_loop;

const KVK_F19: u16 = 0x50;

fn main() {
    let mut first = HotKey::new(Box::new(|| println!("pressed")));
    println!("first: {:?}", first.set(KVK_F19, true, true, true, true));
    let mut second = HotKey::new(Box::new(|| println!("second pressed")));
    let r = second.set(KVK_F19, true, true, true, true);
    println!("second, same shortcut: {r:?} (exists error is {EVENT_HOT_KEY_EXISTS_ERR})");
    run_main_loop(5.0);
    first.clear();
    println!("after clear, second: {:?}", second.set(KVK_F19, true, true, true, true));
}
