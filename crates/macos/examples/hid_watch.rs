//! Watches the mice and trackballs for N seconds (default 12) and prints what the helper
//! would hear: attach/remove, the I/O Kit messages that say another app is taking a device
//! over or has let go (with whether the device is held after each one, as the app checks),
//! and a count of input values per device.
//!
//! cargo run -p helper-macos --example hid_watch -- 12

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use helper_macos::hid::{self, HidEvent, HidManager};
use helper_macos::run_main_loop;

fn main() {
    let secs: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(12.0);
    let inputs: Rc<RefCell<HashMap<String, usize>>> = Rc::default();
    let me: Rc<RefCell<Weak<HidManager>>> = Rc::default();
    let (i, m) = (inputs.clone(), me.clone());
    let manager = Rc::new(HidManager::new(Box::new(move |e| match e {
        HidEvent::Attached(d) => {
            let watched = m.borrow().upgrade().map(|mgr| mgr.watch(&d));
            println!("attached {d:?}: open {:#010x}, watch {watched:?}", d.open());
        }
        HidEvent::Removed(d) => println!("removed {d:?}"),
        HidEvent::Message { device, kind } => {
            // Only these two call for a fresh open, as the app does: every open sends each
            // watcher MSG_IS_ATTEMPTING_OPEN, so opening on any message would feed itself.
            if kind != hid::MSG_REQUESTING_CLOSE && kind != hid::MSG_WAS_CLOSED {
                return;
            }
            let name = if kind == hid::MSG_REQUESTING_CLOSE {
                "requesting close"
            } else {
                "was closed"
            };
            let open = device.open();
            let held = if open == hid::EXCLUSIVE_ACCESS { "held" } else { "free" };
            println!("message {kind:#010x} ({name}) for {device:?}: open now {open:#010x} ({held})");
            if open == hid::EXCLUSIVE_ACCESS {
                println!("    clients: {:?}", device.holder_creators());
            }
        }
        HidEvent::Input { device, .. } => {
            *i.borrow_mut().entry(format!("{device:?}")).or_default() += 1;
        }
    })));
    *me.borrow_mut() = Rc::downgrade(&manager);
    println!("start: {:#010x}", manager.start());
    run_main_loop(secs);
    for (d, n) in inputs.borrow().iter() {
        println!("{n} input values from {d}");
    }
}
