//! The app: owns every part (settings, keyboard port, engine, devices, event tap, shortcut,
//! menu bar icon, settings window) and wires them together, as AppDelegate does in the
//! Swift app. It lives on the main thread in a thread-local; callbacks from AppKit, IOKit
//! and wx reach it through `with` and `act`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use helper_core::config::{
    describe_config, AppConfig, Click, DeviceRef, KeyboardMaker, Modifiers, ScrollButton, ScrollKeyRole, Shortcut,
};
use helper_core::keyboard_model::KeyboardModel;
use helper_core::log::{self, log};
use helper_core::store::{ConfigStore, Watcher};
use helper_core::FocusStatus;
use helper_macos::cg;
use helper_macos::event_tap::{EventTap, TapAction, TapEvent, TapKind};
use helper_macos::focus::Focus;
use helper_macos::hid::{self, HidEvent};
use helper_macos::hotkey::{HotKey, EVENT_HOT_KEY_EXISTS_ERR};
use helper_macos::oryx::{Oryx, OryxEvent};
use helper_macos::system::{self, AppWatcher, Observer};

use crate::devices::Devices;
use crate::engine::{Axes, Engine, ScrollState};
use crate::link::KeyboardLink;
use crate::mainq::{self, Timer};
use crate::status_item::{Badge, Entry, Icon, StatusItem};
use crate::ui::SettingsWindow;
use crate::vlog;

pub const SHOW_NOTIFICATION: &str = "io.github.harnoldcodes.auto-mouse-helper.show";
const LOGIN_AGENT_LABEL: &str = "io.github.harnoldcodes.auto-mouse-helper.login";

thread_local! {
  static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app, unless it is already in use further up the stack (a callback that
/// arrived while the app was busy): then returns None.
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            return None;
        };
        let app = slot.as_mut()?;
        let r = f(app);
        app.after_change();
        Some(r)
    })
}

/// Lets go of the app without dropping it, for when the process is about to exit: its
/// windows and system watchers would otherwise be torn down after wx and the thread-locals
/// they use are gone. will_terminate has already stopped what needs stopping.
pub fn forget() {
    APP.with(|a| {
        if let Ok(mut b) = a.try_borrow_mut() {
            if let Some(app) = b.take() {
                std::mem::forget(app);
            }
        }
    });
}

/// Runs `f` with the app now, or after the current event if the app is in use.
pub fn act(f: impl FnOnce(&mut App) + 'static) {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => {
            if let Some(app) = slot.as_mut() {
                f(app);
                app.after_change();
            }
        }
        Err(_) => mainq::defer(move || act(f)),
    })
}

/// The command line (see main.rs).
#[derive(Clone, Debug, Default)]
pub struct Args {
    pub config: Option<PathBuf>,
    pub login: bool,
    pub show_settings: bool,
    pub after_grant: bool,
}

/// Input Monitoring and Accessibility. macOS doesn't tell a running process when they are
/// granted, so the app checks every 2 seconds while one is missing. Input Monitoring is only
/// seen by a new process, so the check runs this app's own binary with --check-access, and
/// `granted_since_launch` turns true when that one sees a grant this process can't use yet.
#[derive(Default)]
pub struct Permissions {
    pub input_monitoring: bool,
    pub accessibility: bool,
    pub granted_since_launch: bool,
    checking: bool,
    timer: Option<Timer>,
}

impl Permissions {
    pub fn all_granted(&self) -> bool {
        self.input_monitoring && self.accessibility
    }
}

/// What the next key press is recorded for: a scroll key (from the event tap), or the pause
/// shortcut (from the settings window).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recording {
    ScrollKey(ScrollKeyRole),
    /// The shortcut a chosen trackball's wheel sends in Scroll Mode for a notch up (`up`) or
    /// down, from the event tap: other apps' hot keys (OmniWM's ⌥U, say) would take it before
    /// the window saw it.
    WheelShortcut {
        vendor_id: i32,
        product_id: i32,
        up: bool,
    },
}

/// A shortcut's modifiers as CGEventFlags bits.
fn cg_flags(m: Modifiers) -> u64 {
    [
        (Modifiers::CONTROL, cg::FLAG_CONTROL),
        (Modifiers::OPTION, cg::FLAG_OPTION),
        (Modifiers::SHIFT, cg::FLAG_SHIFT),
        (Modifiers::COMMAND, cg::FLAG_COMMAND),
    ]
    .into_iter()
    .filter(|&(m2, _)| m.contains(m2))
    .fold(0, |f, (_, bit)| f | bit)
}

/// The modifiers held, from an event's CGEventFlags.
fn modifiers_from(flags: u64) -> Modifiers {
    let mut m = Modifiers::NONE;
    for (m2, bit) in [
        (Modifiers::CONTROL, cg::FLAG_CONTROL),
        (Modifiers::OPTION, cg::FLAG_OPTION),
        (Modifiers::SHIFT, cg::FLAG_SHIFT),
        (Modifiers::COMMAND, cg::FLAG_COMMAND),
    ] {
        if flags & bit != 0 {
            m.insert(m2);
        }
    }
    m
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IconState {
    NeedsPermission,
    PausedBy,
    Paused,
    TrackballProblem,
    NoKeyboard,
    Idle,
    AutoMouseLayer,
    DragScroll,
    ToggleScroll,
}

pub struct App {
    pub args: Args,
    pub store: ConfigStore,
    /// The keyboard: a Dygma one over Focus or a ZSA one over Oryx (see link.rs).
    pub link: KeyboardLink,
    pub focus_status: FocusStatus,
    pub engine: Engine,
    pub devices: Devices,
    pub keyboard: KeyboardModel,
    pub permissions: Permissions,
    pub login_status: String,
    /// The app from keyboard.pauseWhileRunning that is open.
    pub paused_by: Option<String>,
    /// Why macOS refused the pause shortcut.
    pub shortcut_problem: Option<String>,
    pub recording: Option<Recording>,
    /// The pause shortcut is being learned in the window (its hot key is off meanwhile).
    pub learning_shortcut: bool,
    /// Why the last key pressed while learning the pause shortcut can't be used.
    pub shortcut_message: String,
    /// "Separate keys" picked on the Scroll Key tab, before a second key is chosen.
    pub separate_chosen: bool,
    /// Putting scroll keys back after a discard: the keyboard already sends them.
    pub discarding: bool,

    tap: Option<EventTap>,
    hotkey: HotKey,
    status_item: Option<StatusItem>,
    pub window: Option<SettingsWindow>,
    first_run: bool,
    launched_at_login: bool,

    _watcher: Option<Watcher>,
    _app_watcher: Option<AppWatcher>,
    _show_observer: Option<Observer>,
    ticker: Option<Timer>,
    ticks: u64,
    refresh_scheduled: bool,
    /// The device each event sender is (its vendor:product key), as looked up; None when the
    /// I/O Registry didn't say.
    senders: HashMap<u64, Option<String>>,
    /// Mouse buttons (by number) whose press was turned into another button's, and that one's
    /// number, until the release: the release and any drag in between are turned the same
    /// way, even if Scroll Mode ended meanwhile.
    held_clicks: HashMap<u32, u32>,
}

pub fn version() -> String {
    system::bundle_info_string("CFBundleShortVersionString").unwrap_or_else(|| plist_version().to_string())
}

/// The version in Info.plist, for a binary run outside the app bundle (tests, screenshots).
fn plist_version() -> &'static str {
    const PLIST: &str = include_str!("../Info.plist");
    PLIST
        .split("<key>CFBundleShortVersionString</key>")
        .nth(1)
        .and_then(|rest| rest.split("<string>").nth(1))
        .and_then(|rest| rest.split("</string>").next())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// A dev build's version names its commit (0.1.0-dev+e8a0d29), see install.sh.
pub fn is_dev_build() -> bool {
    version().contains("-dev+")
}

impl App {
    /// Creates the app and starts it (applicationDidFinishLaunching).
    pub fn start(args: Args) {
        let launched_at_login = args.login || system::launched_as_login_item();
        log(&format!(
            "Auto-Mouse Helper {} starting (pid {}{})",
            version(),
            std::process::id(),
            if launched_at_login { ", at login" } else { "" }
        ));
        let mut app = App::new(args, launched_at_login);
        for line in describe_config(app.store.config()) {
            log(&format!("  {line}"));
        }
        let path = app.store.path().to_path_buf();
        app._watcher = Some(Watcher::start(path, || {
            mainq::run_on_main(|| act(|a| a.store.file_event()))
        }));
        let cfg = app.store.config().clone();
        app.link.configure(&cfg);
        APP.with(|cell| *cell.borrow_mut() = Some(app));
        act(|a| a.finish_launching());
    }

    /// The app with its settings loaded, before anything is started: nothing listens to the
    /// devices, the keyboard's port stays closed, and no hot key or menu bar item is set up.
    /// `start` goes on from here; the screenshot renderer (render.rs) uses it as it is.
    pub fn new(args: Args, launched_at_login: bool) -> App {
        let path = args.config.clone().unwrap_or_else(ConfigStore::default_path);
        let first_run = !path.exists();
        let mut store = ConfigStore::new(path);
        store.load();

        let focus = Focus::new(Box::new(|_| {
            mainq::run_on_main(|| act(|a| a.keyboard_status_changed()))
        }));
        // Its events arrive on the main thread, maybe while the app is busy: handle them after.
        let oryx = Oryx::new(Box::new(|e| match e {
            OryxEvent::Status(_) => mainq::defer(|| act(|a| a.keyboard_status_changed())),
            OryxEvent::Layer(l) => mainq::defer(move || act(move |a| a.keyboard_layer(l))),
            OryxEvent::Key { .. } => mainq::defer(|| act(|a| a.engine.activity())),
        }));
        let engine = Engine::new(Box::new(|| {
            mainq::defer(|| {
                act(|a| {
                    let cfg = a.store.config().clone();
                    a.engine.flush(&cfg)
                })
            })
        }));
        let hotkey = HotKey::new(Box::new(|| {
            act(|a| {
                log("pause shortcut pressed");
                let p = !a.engine.user_paused;
                a.set_user_paused(p);
            })
        }));

        App {
            args,
            store,
            link: KeyboardLink::new(focus, oryx),
            focus_status: FocusStatus::NotFound,
            engine,
            devices: Devices::new(),
            keyboard: KeyboardModel::new(),
            permissions: Permissions::default(),
            login_status: String::new(),
            paused_by: None,
            shortcut_problem: None,
            recording: None,
            learning_shortcut: false,
            shortcut_message: String::new(),
            separate_chosen: false,
            discarding: false,
            tap: None,
            hotkey,
            status_item: None,
            window: None,
            first_run,
            launched_at_login,
            _watcher: None,
            _app_watcher: None,
            _show_observer: None,
            ticker: None,
            ticks: 0,
            refresh_scheduled: false,
            senders: HashMap::new(),
            held_clicks: HashMap::new(),
        }
    }

    /// Puts the app where `with` and `act` find it (render.rs, after `new`).
    pub fn install(app: App) {
        APP.with(|cell| *cell.borrow_mut() = Some(app));
    }

    fn finish_launching(&mut self) {
        // Every 50 ms: look for the keyboard, end the layer after the idle timeout, save or
        // reload the settings when due.
        self.ticker = Some(Timer::repeating(Duration::from_millis(50), || act(|a| a.tick())));

        self.refresh_permissions();
        if !self.permissions.all_granted() {
            log(&format!(
                "permissions: asking macOS (Input Monitoring {}, Accessibility {})",
                self.permissions.input_monitoring, self.permissions.accessibility
            ));
            if !self.permissions.input_monitoring {
                hid::request_input_monitoring();
            }
            if !self.permissions.accessibility {
                system::request_accessibility();
            }
        }
        self.start_input();

        self._app_watcher = Some(AppWatcher::start(Box::new(|| act(|a| a.check_pause_apps()))));
        self.check_pause_apps();
        self.apply_shortcut();
        self.apply_appearance();
        self.apply_login_item();

        self._show_observer = Some(system::observe_distributed(
            SHOW_NOTIFICATION,
            Box::new(|| act(|a| a.show_settings())),
        ));

        let c = self.store.config();
        let both_hidden = !c.show_menu_bar_icon && !c.show_in_dock;
        if self.args.show_settings
            || self.first_run
            || self.store.file_broken()
            || !self.permissions.all_granted()
            || (both_hidden && !self.launched_at_login)
        {
            self.show_settings();
        }
    }

    /// Quit: let go of the layer, save, and make sure the keyboard got the last command.
    pub fn will_terminate(&mut self) {
        self.engine.stop_all("quit", self.store.config(), &self.link);
        self.store.flush();
        self.link.wait_for_pending();
        log("quit");
        log::flush();
    }

    pub fn quit() {
        with(|a| a.will_terminate());
        forget();
        std::process::exit(0);
    }

    // MARK: ticks and refreshes

    fn tick(&mut self) {
        self.ticks += 1;
        let cfg = self.store.config().clone();
        self.engine.tick(&cfg, &self.link);
        if let Some((old, new)) = self.store.tick(Instant::now()) {
            self.config_changed(&old, &new);
        }
        // Every 0.15 s while the window shows: which trackball moved, for the dot by its name.
        if self.ticks.is_multiple_of(3) && self.window.as_ref().is_some_and(|w| w.is_shown()) {
            self.devices.refresh_moved();
        }
    }

    /// After anything that may have changed what the icon or the window shows: update them
    /// once the current event has been handled.
    fn after_change(&mut self) {
        if self.refresh_scheduled {
            return;
        }
        self.refresh_scheduled = true;
        mainq::defer(|| {
            APP.with(|cell| {
                let Ok(mut slot) = cell.try_borrow_mut() else {
                    // In use: it refreshes when that's done (after_change runs again).
                    return;
                };
                if let Some(a) = slot.as_mut() {
                    a.refresh_scheduled = false;
                    a.refresh();
                }
            })
        });
    }

    fn refresh(&mut self) {
        self.update_icon();
        if let Some(mut w) = self.window.take() {
            if w.is_shown() {
                w.refresh(self);
            }
            self.window = Some(w);
        }
    }

    // MARK: keyboard port

    /// The chosen keyboard's connection opened, closed or paused.
    fn keyboard_status_changed(&mut self) {
        let s = self.link.status();
        if s == self.focus_status {
            return;
        }
        self.focus_status = s.clone();
        if matches!(s, FocusStatus::Open(_)) {
            // A scroll key changed while the keymap couldn't be read: look now.
            if !self.keyboard.waiting_follows().is_empty() && !self.keyboard.busy() {
                self.read_keyboard();
            }
        } else {
            self.engine.port_closed();
            self.link.port_closed();
        }
        self.follow_drag_scroll_layer();
    }

    /// A ZSA keyboard reported its highest layer.
    fn keyboard_layer(&mut self, layer: u8) {
        if self.link.layer_reported(layer) {
            self.engine.keyboard_left_layer(layer);
        }
        self.follow_drag_scroll_layer();
    }

    /// Scrolls while a ZSA keyboard is on a Drag Scroll layer, and stops when it leaves.
    fn follow_drag_scroll_layer(&mut self) {
        let cfg = self.store.config().clone();
        let on = self.link.on_drag_scroll_layer(&cfg);
        self.engine.drag_scroll_layer(on, &cfg, &self.link);
    }

    // MARK: input

    /// Only lists the devices (the renderer, with a focus dump).
    pub fn start_devices_only(&mut self) {
        if !self.devices.opened {
            self.devices.start(Box::new(hid_event));
        }
    }

    fn start_input(&mut self) {
        if self.permissions.input_monitoring && !self.devices.opened {
            self.devices.start(Box::new(hid_event));
        }
        if self.permissions.accessibility && self.tap.is_none() {
            self.tap = EventTap::start(Box::new(tap_event)); // logs whether it's running
        }
    }

    pub fn tap_running(&self) -> bool {
        self.tap.is_some()
    }

    pub fn refresh_permissions(&mut self) {
        let im = hid::input_monitoring_granted();
        let ax = system::accessibility_trusted();
        let p = &mut self.permissions;
        let changed = im != p.input_monitoring || ax != p.accessibility;
        if changed {
            p.input_monitoring = im;
            p.accessibility = ax;
            log(&format!(
                "permissions: Input Monitoring {}, Accessibility {}",
                if im { "on" } else { "off" },
                if ax { "on" } else { "off" }
            ));
        }
        if !im {
            self.check_fresh_process();
        }
        let p = &mut self.permissions;
        if p.all_granted() {
            p.timer = None;
        } else if p.timer.is_none() {
            p.timer = Some(Timer::repeating(Duration::from_secs(2), || {
                act(|a| a.refresh_permissions())
            }));
        }
        if changed {
            self.permissions_changed();
        }
    }

    fn check_fresh_process(&mut self) {
        let p = &mut self.permissions;
        if p.checking || p.granted_since_launch {
            return;
        }
        p.checking = true;
        let exe = system::executable_path();
        std::thread::spawn(move || {
            let granted = std::process::Command::new(exe)
                .arg("--check-access")
                .stderr(std::process::Stdio::null())
                .output()
                .map(|o| o.stdout.starts_with(b"granted"))
                .unwrap_or(false);
            mainq::run_on_main(move || {
                act(move |a| {
                    a.permissions.checking = false;
                    if granted && !a.permissions.granted_since_launch {
                        log("permissions: Input Monitoring was granted; this process needs a restart to use it");
                        a.permissions.granted_since_launch = true;
                        a.permissions_changed();
                    }
                })
            });
        });
    }

    fn permissions_changed(&mut self) {
        self.start_input();
        if self.permissions.granted_since_launch && !self.permissions.input_monitoring && !self.devices.opened {
            // Granted in System Settings while running: only a new process can use it. Once only:
            // if the new process still can't, the window's Restart button is left to the user.
            if self.args.after_grant {
                log("permissions: still no Input Monitoring after restarting; not restarting again");
            } else {
                let shown = self.window.as_ref().is_some_and(|w| w.is_shown());
                self.relaunch(shown, true);
            }
        }
    }

    /// Quit and open the app again (a new process sees permissions granted since launch).
    pub fn relaunch(&mut self, show_settings: bool, after_grant: bool) {
        let mut args = vec![if show_settings {
            "--show-settings"
        } else {
            "--relaunched"
        }
        .to_string()];
        if after_grant {
            args.push("--after-grant".into());
        }
        if let Some(c) = &self.args.config {
            args.push("--config".into());
            args.push(c.to_string_lossy().into_owned());
        }
        system::relaunch(&args);
        mainq::defer(App::quit);
    }

    // MARK: config

    /// Changes the settings; the rest of the app follows when something changed.
    pub fn edit(&mut self, f: impl FnOnce(&mut AppConfig)) {
        if let Some((old, new)) = self.store.edit(f) {
            self.config_changed(&old, &new);
        }
    }

    fn config_changed(&mut self, old: &AppConfig, new: &AppConfig) {
        self.engine.config_changed(old, new, &self.link);
        if old.keyboard_vendor_id != new.keyboard_vendor_id || old.keyboard_product_ids != new.keyboard_product_ids {
            // Another keyboard: the keymap read from the last one doesn't apply.
            self.keyboard.forget("", false);
            self.keyboard_status_changed();
        }
        if old.drag_scroll_layers != new.drag_scroll_layers {
            self.follow_drag_scroll_layer();
        }
        if old.show_menu_bar_icon != new.show_menu_bar_icon || old.show_in_dock != new.show_in_dock {
            self.apply_appearance();
        }
        if old.start_at_login != new.start_at_login {
            self.apply_login_item();
        }
        if old.pause_while_running != new.pause_while_running {
            self.check_pause_apps();
        }
        if old.pause_shortcut != new.pause_shortcut {
            self.apply_shortcut();
        }
        // Keys on the Defy that send a scroll key follow it to its new key (written on request).
        if !self.discarding && self.link.maker() == KeyboardMaker::Dygma {
            for r in ScrollKeyRole::ALL {
                if r.get(old) != r.get(new) {
                    if let Some(cmd) = self.keyboard.follow(r, r.get(old), r.get(new)) {
                        self.send_keyboard_command(cmd);
                    }
                }
            }
        }
    }

    /// Makes macOS match "start at login". Only an app bundle can be a login item: a bare
    /// binary (a test build run from the terminal) leaves the login items alone.
    fn apply_login_item(&mut self) {
        if system::bundle_path().is_none() {
            self.login_status = "Only the app in Applications can start at login".into();
            return;
        }
        self.login_status = system::login_item_apply(self.store.config().start_at_login, LOGIN_AGENT_LABEL);
    }

    /// Registers the pause shortcut from the settings (or none).
    pub fn apply_shortcut(&mut self) {
        self.hotkey.clear();
        self.shortcut_problem = None;
        let Some(s) = self.store.config().pause_shortcut else {
            return;
        };
        let m = s.modifiers;
        if let Err(err) = self.hotkey.set(
            s.key as u16,
            m.contains(Modifiers::CONTROL),
            m.contains(Modifiers::OPTION),
            m.contains(Modifiers::SHIFT),
            m.contains(Modifiers::COMMAND),
        ) {
            let why = if err == EVENT_HOT_KEY_EXISTS_ERR {
                format!("another app already uses {}", s.display())
            } else {
                format!("macOS refused {} (error {err})", s.display())
            };
            log(&format!("pause shortcut: {why}"));
            self.shortcut_problem = Some(why);
        }
    }

    /// Learning the pause shortcut: its hot key is off meanwhile, so pressing the current
    /// shortcut is learned, not acted on.
    pub fn set_learning_shortcut(&mut self, on: bool) {
        if on == self.learning_shortcut {
            return;
        }
        self.learning_shortcut = on;
        if on {
            self.hotkey.clear();
        } else {
            self.apply_shortcut();
        }
    }

    pub fn set_user_paused(&mut self, p: bool) {
        let cfg = self.store.config().clone();
        self.engine.set_user_paused(p, &cfg, &self.link);
    }

    // MARK: apps that need the keyboard

    fn check_pause_apps(&mut self) {
        let ids = &self.store.config().pause_while_running;
        let app = system::running_apps()
            .into_iter()
            .find(|a| a.bundle_id.as_ref().is_some_and(|b| ids.contains(b)));
        let name = app.map(|a| a.name.or(a.bundle_id).unwrap_or_else(|| "an app".into()));
        if name != self.paused_by {
            self.paused_by = name.clone();
            match &name {
                Some(n) => log(&format!("{n} is open; letting go of the keyboard")),
                None => log("resuming"),
            }
        }
        let cfg = self.store.config().clone();
        self.engine
            .set_external_pause(name.is_some(), name.as_deref().unwrap_or(""), &cfg, &self.link);
    }

    // MARK: appearance

    fn apply_appearance(&mut self) {
        let c = self.store.config().clone();
        system::set_activation_policy_regular(c.show_in_dock);
        if c.show_menu_bar_icon {
            if self.status_item.is_none() {
                let mtm = objc2::MainThreadMarker::new().expect("the app runs on the main thread");
                self.status_item = Some(StatusItem::new(mtm, Box::new(menu_entries), Box::new(menu_action)));
            }
            self.update_icon();
        } else {
            self.status_item = None;
        }
        if self.window.as_ref().is_some_and(|w| w.is_shown()) {
            // Switching to accessory hides the app's windows; bring the settings back.
            mainq::defer(|| act(|a| a.show_settings()));
        }
    }

    fn icon_state(&self) -> IconState {
        if !self.permissions.all_granted() {
            return IconState::NeedsPermission;
        }
        if self.paused_by.is_some() {
            return IconState::PausedBy;
        }
        if self.engine.user_paused {
            return IconState::Paused;
        }
        if self.devices.open_failure.is_some() || !self.devices.held(self.store.config()).is_empty() {
            return IconState::TrackballProblem;
        }
        if !matches!(self.focus_status, FocusStatus::Open(_)) {
            return IconState::NoKeyboard;
        }
        match self.engine.scroll {
            ScrollState::Drag => IconState::DragScroll,
            ScrollState::Toggle => IconState::ToggleScroll,
            ScrollState::Off if self.engine.layer_active => IconState::AutoMouseLayer,
            ScrollState::Off => IconState::Idle,
        }
    }

    pub fn status_text(&self) -> String {
        match self.icon_state() {
            IconState::NeedsPermission => "Needs permissions (open Settings)".into(),
            IconState::PausedBy => {
                let app = self.paused_by.clone().unwrap_or_else(|| "Bazecor".into());
                format!("Turned off while {app} is open. Quit {app} to give control back.")
            }
            IconState::Paused => "Paused".into(),
            IconState::TrackballProblem => {
                let held = self.devices.held(self.store.config());
                match held.len() {
                    0 => "Can't read the mice and trackballs (open Settings)".into(),
                    1 => format!(
                        "{} has {} to itself (open Settings)",
                        held[0].holder.clone().unwrap_or_else(|| "Another app".into()),
                        held[0].name
                    ),
                    n => format!("Other apps have {n} of your trackballs to themselves (open Settings)"),
                }
            }
            IconState::NoKeyboard => format!("No {} connected by USB", self.store.config().keyboard_name()),
            IconState::Idle => "Ready".into(),
            IconState::AutoMouseLayer => "Auto-Mouse Layer on".into(),
            IconState::DragScroll => "Drag Scroll".into(),
            IconState::ToggleScroll => "Toggle Scroll (press a scroll button or key to stop)".into(),
        }
    }

    fn update_icon(&mut self) {
        let Some(item) = &self.status_item else { return };
        let dimmed = |badge| Icon {
            active: false,
            dimmed: true,
            badge: Some(badge),
        };
        let icon = match self.icon_state() {
            IconState::NeedsPermission | IconState::TrackballProblem => dimmed(Badge::Warning),
            IconState::PausedBy => dimmed(Badge::PausedBy),
            IconState::Paused => dimmed(Badge::Paused),
            IconState::NoKeyboard => dimmed(Badge::NoKeyboard),
            IconState::Idle => Icon {
                active: false,
                dimmed: false,
                badge: None,
            },
            IconState::AutoMouseLayer | IconState::DragScroll | IconState::ToggleScroll => Icon {
                active: true,
                dimmed: false,
                badge: None,
            },
        };
        item.set(icon, &self.status_text());
    }

    // MARK: files

    pub fn open_config(&mut self) {
        self.store.flush();
        let path = self.store.path().to_path_buf();
        // Few Macs have an app for .json5, so without one it opens in TextEdit.
        if system::has_app_for(&path) && system::open_path(&path) {
            return;
        }
        system::open_with(&path, std::path::Path::new("/System/Applications/TextEdit.app"), true);
    }

    pub fn open_log(&self) {
        system::open_with(
            log::log_path(),
            std::path::Path::new("/System/Applications/Utilities/Console.app"),
            false,
        );
    }

    // MARK: window

    pub fn show_settings(&mut self) {
        if self.window.is_none() {
            self.window = Some(SettingsWindow::new());
        }
        let mut w = self.window.take().expect("just made");
        w.refresh(self);
        system::activate_ignoring_other_apps();
        w.show();
        self.window = Some(w);
    }

    /// The settings window closed (it is only hidden, and kept for next time).
    pub fn window_closed(&mut self) {
        self.devices.stop_learning("");
        self.recording = None;
        self.set_learning_shortcut(false);
        self.store.flush();
    }

    // MARK: keyboard keymap (KeyboardModel over the Focus port; Dygma keyboards only)

    /// Reads the keymap from the keyboard (keymap.custom, then superkeys.map).
    pub fn read_keyboard(&mut self) {
        if self.link.maker() == KeyboardMaker::Zsa {
            return; // a ZSA keyboard's keymap can't be read over Oryx's protocol
        }
        if let Some(cmd) = self.keyboard.read() {
            self.send_keyboard_command(cmd);
        }
    }

    /// Writes the pending key changes to the keyboard.
    pub fn write_keyboard(&mut self) {
        if let Some(cmd) = self.keyboard.write() {
            self.send_keyboard_command(cmd);
        }
    }

    fn send_keyboard_command(&mut self, cmd: helper_core::keyboard_model::Command) {
        self.link.focus.query(
            &cmd.text,
            cmd.timeout_secs,
            Box::new(|reply| {
                mainq::run_on_main(move || {
                    act(move |a| {
                        let status = a.focus_status.clone();
                        let was_loaded = a.keyboard.loaded();
                        if let Some(next) = a.keyboard.on_reply(reply.as_deref(), &status) {
                            a.send_keyboard_command(next);
                        }
                        if !was_loaded && a.keyboard.loaded() {
                            vlog!("keymap: read {} layers from the keyboard", a.keyboard.layers());
                        }
                    })
                })
            }),
        );
    }
}

// MARK: callbacks

fn hid_event(e: HidEvent) {
    // Input arrives from the main run loop; if the app is busy (a nested run loop), handle
    // it after the current event instead of dropping it.
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => {
            if let Some(a) = slot.as_mut() {
                a.hid(e);
                a.after_change();
            }
        }
        Err(_) => mainq::defer(move || hid_event(e)),
    })
}

impl App {
    fn hid(&mut self, e: HidEvent) {
        let cfg = self.store.config().clone();
        match e {
            HidEvent::Attached(d) => self.devices.attached(d, &cfg, &mut self.engine, &self.link),
            HidEvent::Removed(d) => {
                self.senders.clear(); // a device that comes back has new registry IDs
                self.devices.removed(&d, &cfg, &mut self.engine, &self.link)
            }
            HidEvent::Message { device, kind } => {
                self.devices.message(&device, kind, &cfg, &mut self.engine, &self.link)
            }
            HidEvent::Input {
                device,
                page,
                usage,
                value,
                button_type,
            } => {
                if let Some(l) = self.devices.input(
                    &device,
                    page,
                    usage,
                    value,
                    button_type,
                    &cfg,
                    &mut self.engine,
                    &self.link,
                ) {
                    let (key, button) = (l.device, l.button);
                    self.edit(|c| c.set_scroll_button(&key, Some(button)));
                }
            }
        }
    }
}

/// The session event tap: catches the scroll key (so apps never see it), records a new
/// scroll key, swallows the scroll button's clicks when it is an ordinary mouse button, turns
/// a trackball's left and right clicks into its scrollModeClicks in Scroll Mode, and holds
/// the pointer still while scrolling.
fn tap_event(e: TapEvent) -> TapAction {
    APP.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            return TapAction::Pass;
        };
        let Some(a) = slot.as_mut() else { return TapAction::Pass };
        let r = a.tap(e);
        a.after_change();
        r
    })
}

impl App {
    fn swallow_motion(&self, e: &TapEvent) -> TapAction {
        // If detaching the pointer didn't hold, pin it back.
        let (ax, ay) = self.engine.anchor;
        if (e.location.0 - ax).hypot(e.location.1 - ay) > 1.0 {
            cg::warp_cursor(ax, ay);
        }
        TapAction::Swallow
    }

    /// The pointer moved with mouse button `button` held: held still while scrolling, and
    /// otherwise the drag of the button its press was turned into, if it was.
    fn dragged(&mut self, button: u32, e: &TapEvent) -> TapAction {
        if self.engine.is_scrolling() {
            return self.swallow_motion(e);
        }
        match self.held_clicks.get(&button) {
            Some(&to) => TapAction::Remap { button: to },
            None => TapAction::Pass,
        }
    }

    /// The device that sent an event (its vendor:product key), or None: posted by an app, or
    /// not found. Looked up once per sender, since that goes through the I/O Registry.
    fn sender_key(&mut self, sender: u64) -> Option<String> {
        if sender == 0 {
            return None;
        }
        self.senders
            .entry(sender)
            .or_insert_with(|| hid::sender_ids(sender).map(|(v, p)| DeviceRef::key_for(v as i32, p as i32)))
            .clone()
    }

    /// A mouse button's press or release (`button`: 0 left, 1 right, 2 middle, 3 back, 4
    /// forward, ...). In Scroll Mode, a press on a chosen trackball with a scrollModeClicks
    /// entry for that button becomes that click, and so does its release.
    fn mouse_button(&mut self, button: u32, down: bool, sender: u64, cfg: &AppConfig) -> TapAction {
        self.engine.activity(); // clicks keep the layer on
        if !down {
            return match self.held_clicks.remove(&button) {
                Some(to) => TapAction::Remap { button: to },
                None => TapAction::Pass,
            };
        }
        let source = ScrollButton::mouse(button as i32 + 1);
        let click: Option<Click> = if self.engine.is_scrolling() {
            self.sender_key(sender).and_then(|key| {
                cfg.devices
                    .iter()
                    .find(|d| d.key() == key && d.scroll_button != Some(source))
                    .and_then(|d| d.scroll_mode_clicks.get(source))
            })
        } else {
            None
        };
        match click {
            Some(c) => {
                vlog!("{} in Scroll Mode: {}", source.description(), c.title());
                self.held_clicks.insert(button, c.button_number());
                TapAction::Remap {
                    button: c.button_number(),
                }
            }
            None => {
                self.held_clicks.remove(&button);
                TapAction::Pass
            }
        }
    }

    fn tap(&mut self, e: TapEvent) -> TapAction {
        let cfg = self.store.config().clone();
        match e.kind {
            TapKind::KeyDown { code, autorepeat } | TapKind::KeyUp { code, autorepeat } => {
                let down = matches!(e.kind, TapKind::KeyDown { .. });
                if let Some(Recording::WheelShortcut {
                    vendor_id,
                    product_id,
                    up,
                }) = self.recording
                {
                    if down {
                        let mods = modifiers_from(e.flags);
                        let s = Shortcut {
                            key: code as i32,
                            modifiers: mods,
                        };
                        // Escape cancels; Delete makes the wheel scroll again.
                        let chosen = match code {
                            53 if mods.is_empty() => None,
                            51 | 117 if mods.is_empty() => Some(None),
                            _ if s.send_problem().is_none() => Some(Some(s)),
                            _ => return TapAction::Swallow, // a modifier on its own: wait for the key
                        };
                        self.recording = None;
                        if let Some(s) = chosen {
                            let k = DeviceRef::key_for(vendor_id, product_id);
                            mainq::defer(move || act(move |a| a.edit(|c| c.set_scroll_mode_wheel(&k, up, s))));
                        } else {
                            mainq::defer(|| act(|_| {}));
                        }
                    }
                    return TapAction::Swallow;
                }
                if let Some(Recording::ScrollKey(role)) = self.recording {
                    if down {
                        self.recording = None;
                        if code != 53 {
                            // Escape cancels.
                            let k = code as i32;
                            mainq::defer(move || act(move |a| a.edit(|c| c.set_scroll_key(role, Some(k)))));
                        }
                    }
                    return TapAction::Swallow;
                }
                if let Some(role) = cfg.scroll_key_role(code as i32) {
                    if !autorepeat {
                        self.engine.scroll_key(role, down, &cfg, &self.link);
                    }
                    return TapAction::Swallow; // scroll keys never reach apps
                }
                TapAction::Pass
            }
            TapKind::OtherMouseDown { button }
            | TapKind::OtherMouseUp { button }
            | TapKind::OtherMouseDragged { button } => {
                let dragged = matches!(e.kind, TapKind::OtherMouseDragged { .. });
                // An ordinary mouse button used as a scroll button doesn't click on its device; other
                // mice and the keyboard's mouse keys keep it. A click that can't be traced to a device
                // (posted by an app, or not found) is swallowed when any device scrolls with that button.
                let scrolls_with = |d: &DeviceRef| {
                    d.scroll_button
                        .as_ref()
                        .is_some_and(|b| b.is_mouse_button() && (b.usage as i64 - 1) == button as i64)
                };
                let is_scroll_button = match self.sender_key(e.sender) {
                    Some(key) => cfg.devices.iter().any(|d| d.key() == key && scrolls_with(d)),
                    None => cfg.devices.iter().any(scrolls_with),
                };
                if is_scroll_button {
                    return if dragged && self.engine.is_scrolling() {
                        self.swallow_motion(&e)
                    } else {
                        TapAction::Swallow
                    };
                }
                if dragged {
                    return self.dragged(button, &e);
                }
                let down = matches!(e.kind, TapKind::OtherMouseDown { .. });
                self.mouse_button(button, down, e.sender, &cfg)
            }
            TapKind::MouseMoved => {
                if self.engine.is_scrolling() {
                    return self.swallow_motion(&e);
                }
                TapAction::Pass
            }
            TapKind::ScrollWheel { up: Some(up) } if self.engine.is_scrolling() && e.sender != 0 => {
                // A wheel with a shortcut in Scroll Mode sends it for each notch instead.
                let shortcut = self.sender_key(e.sender).and_then(|key| {
                    cfg.devices
                        .iter()
                        .find(|d| d.key() == key)
                        .and_then(|d| d.scroll_mode_wheel.get(up))
                });
                let Some(s) = shortcut else {
                    return TapAction::Pass;
                };
                vlog!(
                    "wheel {} in Scroll Mode: {}",
                    if up { "up" } else { "down" },
                    s.display()
                );
                cg::post_key(s.key as u16, cg_flags(s.modifiers));
                self.engine.activity();
                TapAction::Swallow
            }
            TapKind::ScrollWheel { .. } => TapAction::Pass,
            TapKind::LeftMouseDragged => self.dragged(0, &e),
            TapKind::RightMouseDragged => self.dragged(1, &e),
            TapKind::LeftMouseDown => self.mouse_button(0, true, e.sender, &cfg),
            TapKind::LeftMouseUp => self.mouse_button(0, false, e.sender, &cfg),
            TapKind::RightMouseDown => self.mouse_button(1, true, e.sender, &cfg),
            TapKind::RightMouseUp => self.mouse_button(1, false, e.sender, &cfg),
        }
    }
}

// MARK: the menu bar icon's menu

const MENU_PAUSE: u32 = 1;
const MENU_SETTINGS: u32 = 2;
const MENU_OPEN_CONFIG: u32 = 3;
const MENU_SHOW_LOG: u32 = 4;
const MENU_QUIT: u32 = 5;

fn menu_entries() -> Vec<Entry> {
    let (text, paused) = with(|a| (a.status_text(), a.engine.user_paused)).unwrap_or_default();
    let item = |title: &str, id, key, checked| Entry::Item {
        title: title.into(),
        id,
        key,
        checked,
    };
    vec![
        Entry::Label(text),
        Entry::Separator,
        item("Pause", MENU_PAUSE, "", paused),
        Entry::Separator,
        item("Settings…", MENU_SETTINGS, ",", false),
        item("Open config.json5", MENU_OPEN_CONFIG, "", false),
        item("Show Log", MENU_SHOW_LOG, "", false),
        Entry::Separator,
        Entry::Label(format!(
            "Version {}{}",
            version(),
            if is_dev_build() { " (dev build)" } else { "" }
        )),
        item("Quit Auto-Mouse Helper", MENU_QUIT, "q", false),
    ]
}

fn menu_action(id: u32) {
    match id {
        MENU_PAUSE => act(|a| {
            let p = !a.engine.user_paused;
            a.set_user_paused(p)
        }),
        MENU_SETTINGS => act(|a| a.show_settings()),
        MENU_OPEN_CONFIG => act(|a| a.open_config()),
        MENU_SHOW_LOG => act(|a| a.open_log()),
        MENU_QUIT => mainq::defer(App::quit),
        _ => {}
    }
}

/// For the window: the scroll axes as words.
pub fn axes_words(a: Axes) -> &'static str {
    if a == Axes::Y {
        " up and down"
    } else if a == Axes::X {
        " sideways"
    } else {
        ""
    }
}

impl App {
    /// A test hook (AUTO_MOUSE_HELPER_SNAPSHOT_DIR): draws each tab of the settings
    /// window into `dir`/tab-N.png at the window's usual size, then quits.
    pub fn snapshot_tabs(&mut self, dir: &str) {
        self.show_settings();
        let tabs = crate::ui::window::TABS.len();
        fn step(i: usize, tabs: usize, dir: String) {
            act(move |a| {
                if i >= tabs {
                    mainq::defer(App::quit);
                    return;
                }
                if let Some(w) = &a.window {
                    use wxdragon::prelude::WxWidget;
                    w.frame.set_size(wxdragon::prelude::Size::new(820, 760));
                    w.select_tab(i);
                }
                a.tab_changed();
                let d = dir.clone();
                mainq::after(Duration::from_millis(700), move || {
                    act(move |a| {
                        if let Some(w) = &a.window {
                            let path = std::path::PathBuf::from(&d).join(format!("tab-{i}.png"));
                            let ok = crate::ui::snapshot(&w.frame, &path);
                            log(&format!(
                                "snapshot: {} {}",
                                path.display(),
                                if ok { "written" } else { "failed" }
                            ));
                        }
                        let d2 = d.clone();
                        mainq::defer(move || step(i + 1, tabs, d2));
                    })
                });
            });
        }
        step(0, tabs, dir.to_string());
    }
}
