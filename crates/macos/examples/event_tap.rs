//! Tries to create the event tap (macOS refuses without Accessibility for this process) and,
//! if it works, counts events for 2 seconds while letting everything through. Also prints
//! the pointer position and whether a mouse button is down.
//!
//! cargo run -p helper-macos --example event_tap

use std::cell::Cell;
use std::rc::Rc;

use helper_macos::{cg, run_main_loop, EventTap, TapAction};

fn main() {
    println!(
        "pointer at {:?}, a button down: {}",
        cg::cursor_location(),
        cg::any_mouse_button_down()
    );
    let seen = Rc::new(Cell::new(0));
    let s = seen.clone();
    let tap = EventTap::start(Box::new(move |_| {
        s.set(s.get() + 1);
        TapAction::Pass
    }));
    match tap {
        None => println!("event tap: refused (no Accessibility for this process)"),
        Some(_) => {
            run_main_loop(2.0);
            println!("event tap: running; saw {} events in 2 s", seen.get());
        }
    }
}
