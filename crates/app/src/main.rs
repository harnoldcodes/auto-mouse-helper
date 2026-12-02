//! Auto-Mouse Helper: a menu bar app that switches a keyboard (a Dygma Defy, or a ZSA Voyager
//! or Moonlander) to its Auto-Mouse Layer while a trackball moves, and scrolls with the
//! trackball while a scroll key or button is held or tapped.
//!
//! The app takes --config <path> to use another settings file. Command-line uses of its binary:
//!   --check-config [path]   read a config file, list what's wrong with it, print the settings
//!   --print-default-config  print config.json5 with every setting at its default
//!   --remove-login-item     stop starting at login (used by uninstall.sh)
//!   --check-access          print whether this app may read the mice and trackballs (used by
//!                           the app itself, from a new process: see app::Permissions)
//!   --render <dir> --docs|<focus dump>   draw the window to PNGs (see render.rs)

mod app;
mod devices;
mod engine;
mod link;
mod mainq;
mod render;
mod status_item;
mod ui;

use std::path::PathBuf;

use helper_core::config::{describe_config, parse_config, render_config, AppConfig};
use helper_core::store::ConfigStore;
use helper_macos::{hid, system};
use wxdragon::prelude::*;

/// `vlog!("x {}", y)`: a line for the detailed log, formatted only when it's on.
#[macro_export]
macro_rules! vlog {
  ($($arg:tt)*) => { helper_core::log::vlog(|| format!($($arg)*)) };
}

const LOGIN_AGENT_LABEL: &str = "io.github.harnoldcodes.auto-mouse-helper.login";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let after = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();

    if has("--print-default-config") {
        print!("{}", render_config(&AppConfig::default()));
        return;
    }
    if has("--remove-login-item") {
        system::login_item_apply(false, LOGIN_AGENT_LABEL);
        return;
    }
    if has("--check-access") {
        println!(
            "{}",
            if hid::input_monitoring_granted() {
                "granted"
            } else {
                "denied"
            }
        );
        return;
    }
    if has("--check-config") {
        let path = after("--check-config")
            .filter(|p| !p.starts_with("--"))
            .map(PathBuf::from)
            .unwrap_or_else(ConfigStore::default_path);
        let Ok(data) = std::fs::read(&path) else {
            println!(
                "{}: not found (the app writes the defaults there when it starts)",
                path.display()
            );
            std::process::exit(1);
        };
        let p = parse_config(&data);
        for w in &p.warnings {
            println!("warning: {w}");
        }
        if !p.valid {
            std::process::exit(1);
        }
        for line in describe_config(&p.config) {
            println!("{line}");
        }
        std::process::exit(if p.warnings.is_empty() { 0 } else { 2 });
    }

    let config = after("--config").map(|p| {
        if let Some(rest) = p.strip_prefix("~/") {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(rest)
        } else {
            PathBuf::from(p)
        }
    });

    if let Some(out) = after("--render") {
        // Drawing never touches the real settings or log: without --config it gets settings of
        // its own in a new folder (its steps change them), and it logs there unless told where.
        let scratch = std::env::temp_dir().join(format!("auto-mouse-helper-render-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&scratch);
        let config = config.or_else(|| Some(scratch.join("config.json5")));
        if std::env::var_os("AUTO_MOUSE_HELPER_LOG").is_none() {
            helper_core::log::set_log_path(scratch.join("render.log"));
        }
        let source = args
            .iter()
            .position(|a| a == "--render")
            .and_then(|i| args.get(i + 2))
            .filter(|s| *s != "--docs" && !s.starts_with("--"))
            .map(PathBuf::from);
        if source.is_none() && !has("--docs") {
            eprintln!("usage: --render <out dir> --docs | --render <out dir> <focus dump .json>");
            std::process::exit(2);
        }
        let _ = wxdragon::main(move |wx| {
            wx.set_exit_on_frame_delete(false);
            render::run(PathBuf::from(out), source, config);
        });
        app::forget();
        return;
    }

    // One copy at a time. Opening it again shows the running copy's settings instead.
    if let Some(id) = system::bundle_identifier() {
        let others = system::other_instances(&id);
        if !others.is_empty() {
            if has("--relaunched") || has("--show-settings") {
                // The copy that relaunched this one is quitting; wait for it.
                for _ in 0..50 {
                    if !others.iter().any(|&p| system::process_alive(p)) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            } else {
                if !has("--login") {
                    system::post_distributed(app::SHOW_NOTIFICATION);
                }
                return;
            }
        }
    }

    // Up to 0.1.1 the app was Dygma Auto-Mouse Helper: take over its settings, backups and log,
    // its LaunchAgent, and the keyboard from a copy of it that's still running.
    for line in helper_core::migrate::from_old_name() {
        helper_core::log::log(&line);
    }
    system::remove_login_agent(helper_core::migrate::OLD_LOGIN_AGENT_LABEL);
    if system::quit_app(helper_core::migrate::OLD_BUNDLE_ID) > 0 {
        helper_core::log::log("asked Dygma Auto-Mouse Helper (the app's old name) to quit");
    }

    let a = app::Args {
        config,
        login: has("--login"),
        show_settings: has("--show-settings"),
        after_grant: has("--after-grant"),
    };

    let _ = wxdragon::main(move |wx| {
        wx.set_app_display_name("Auto-Mouse Helper");
        // Closing the settings window keeps the app running in the menu bar.
        wx.set_exit_on_frame_delete(false);
        // One settings window: no Show Tab Bar and Show All Tabs in the View menu.
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);
        }
        wx.on_reopen_app(|| app::act(|a| a.show_settings()));
        // A quit from outside the app (AppleScript, the Dock, logging out, Homebrew): wx's own
        // answer asks every window to close first, and the settings window only hides, which
        // wx takes as "don't quit". The app always quits; will_terminate lets go of the layer.
        wx.on_should_terminate(|| true);
        wx.on_will_terminate(|| {
            app::with(|a| a.will_terminate());
        });
        // A test hook: draws the settings window's tabs into PNGs in this folder, then quits.
        if let Ok(dir) = std::env::var("AUTO_MOUSE_HELPER_SNAPSHOT_DIR") {
            app::App::start(a);
            mainq::after(std::time::Duration::from_millis(1500), move || {
                app::act(move |a| a.snapshot_tabs(&dir))
            });
            return;
        }
        app::App::start(a);
    });
    app::forget();
}
