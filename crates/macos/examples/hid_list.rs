//! Lists the mice and trackballs the helper would see, with their properties, whether this
//! process can open each one, and the apps the I/O Registry says have it open.
//!
//! cargo run -p helper-macos --example hid_list

use std::cell::RefCell;
use std::rc::Rc;

use helper_macos::hid::{self, HidEvent, HidManager};
use helper_macos::run_main_loop;

fn main() {
    println!("Input Monitoring granted: {}", hid::input_monitoring_granted());
    let found = Rc::new(RefCell::new(Vec::new()));
    let f = found.clone();
    let manager = HidManager::new(Box::new(move |e| {
        if let HidEvent::Attached(d) = e {
            f.borrow_mut().push(d);
        }
    }));
    let r = manager.start();
    println!("start: {r:#010x}{}", describe(r));
    // Attach events for the devices already present arrive from the run loop.
    run_main_loop(1.0);
    let mut devices = found.borrow().clone();
    devices.sort_by_key(|d| (d.product(), d.vendor_id(), d.product_id()));
    for d in &devices {
        println!(
            "{:04x}:{:04x} {:?} by {:?} over {:?}{}",
            d.vendor_id(),
            d.product_id(),
            d.product(),
            d.manufacturer(),
            d.transport(),
            if d.built_in() { " (built in)" } else { "" }
        );
        let open = d.open();
        println!("    open: {open:#010x}{}", describe(open));
        for c in d.holder_creators() {
            println!("    client: {c}");
        }
    }
    println!("{} device interfaces", devices.len());
}

fn describe(r: i32) -> &'static str {
    match r {
        hid::SUCCESS => " (success)",
        hid::EXCLUSIVE_ACCESS => " (exclusive access: another app has it)",
        hid::NOT_PERMITTED => " (not permitted: Input Monitoring?)",
        _ => "",
    }
}
