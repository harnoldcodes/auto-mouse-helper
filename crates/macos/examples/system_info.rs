//! Prints what the system module reports for this process, and checks the main-thread
//! plumbing: a distributed notification to itself and a task sent from another thread.
//!
//! cargo run -p helper-macos --example system_info

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use helper_macos::{hid, run_main_loop, system};

fn main() {
    println!("pid {}", system::pid());
    println!("bundle identifier: {:?}", system::bundle_identifier());
    println!("bundle path: {:?}", system::bundle_path());
    println!(
        "CFBundleShortVersionString: {:?}",
        system::bundle_info_string("CFBundleShortVersionString")
    );
    println!("executable: {}", system::executable_path().display());
    println!("Accessibility: {}", system::accessibility_trusted());
    println!("Input Monitoring: {}", hid::input_monitoring_granted());
    println!("login item: {:?}", system::login_item_status());
    println!("launched as login item: {}", system::launched_as_login_item());

    let apps = system::running_apps();
    println!("{} running apps, for example:", apps.len());
    for a in apps.iter().filter(|a| a.bundle_id.is_some()).take(5) {
        println!(
            "    {} {:?} {:?}",
            a.pid,
            a.bundle_id.as_deref().unwrap_or(""),
            a.name.as_deref().unwrap_or("")
        );
    }
    let finder = system::other_instances("com.apple.finder");
    println!(
        "Finder pids: {finder:?} (alive: {:?})",
        finder.iter().map(|&p| system::process_alive(p)).collect::<Vec<_>>()
    );
    println!(
        "other copies of this example: {:?}",
        system::other_instances("example.not-a-real-bundle-id")
    );

    let heard = Rc::new(Cell::new(0));
    let h = heard.clone();
    let _observer = system::observe_distributed("example.helper-macos.ping", Box::new(move || h.set(h.get() + 1)));
    system::post_distributed("example.helper-macos.ping");

    let ran = Arc::new(AtomicBool::new(false));
    let r = ran.clone();
    std::thread::spawn(move || helper_macos::on_main_thread(move || r.store(true, Ordering::SeqCst)));

    let _apps = system::AppWatcher::start(Box::new(|| println!("an app launched or quit")));
    run_main_loop(1.5);
    println!("distributed notification heard {} time(s)", heard.get());
    println!(
        "task from another thread ran on the main thread: {}",
        ran.load(Ordering::SeqCst)
    );
}
