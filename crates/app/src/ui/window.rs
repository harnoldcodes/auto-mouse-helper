//! The settings window: banners for anything wrong, then five tabs in the order setting up
//! goes (General, Scroll Button, Scroll Key, Auto-Mouse Layer, Sensitivity). ⌘1 to ⌘5 pick
//! a tab. Closing it only hides it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use helper_core::config::{
    AppConfig, Click, DeviceRef, KeyboardMaker, Modifiers, ScrollButton, ScrollKeyRole, Shortcut, SidewaysRolling,
    TapSource, KNOWN_KEYBOARDS,
};
use helper_core::keys::{key_info, key_name, KeyGroup};
use helper_macos::focus::FocusStatus;
use helper_macos::system;
use wxdragon::prelude::*;

use super::kit::*;
use super::layer::LayerTab;
use super::switch::Switch;
use super::widgets::*;
use crate::app::{self, act, App, Recording};
use crate::engine::ScrollState;
use crate::hbox;

pub const TABS: [&str; 5] = [
    "General",
    "Scroll Button",
    "Scroll Key",
    "Auto-Mouse Layer",
    "Sensitivity",
];
const MENU_TAB_BASE: i32 = 6100;
const MENU_CLOSE: i32 = 6200;
const MENU_MINIMIZE: i32 = 6201;
// wx's stock IDs for the Edit menu, which its text fields answer to.
const ID_UNDO: i32 = 5007;
const ID_REDO: i32 = 5008;
const ID_CUT: i32 = 5031;
const ID_COPY: i32 = 5032;
const ID_PASTE: i32 = 5033;
const ID_SELECTALL: i32 = 5037;

pub struct SettingsWindow {
    pub frame: Frame,
    root: Panel,
    banners: Banners,
    book: Book,
    general: GeneralTab,
    button: ScrollButtonTab,
    key: ScrollKeyTab,
    pub layer: LayerTab,
    sens: SensitivityTab,
}

impl SettingsWindow {
    pub fn new() -> SettingsWindow {
        let frame = Frame::builder()
            .with_title("Auto-Mouse Helper")
            .with_size(Size::new(820, 760))
            .build();
        frame.set_min_size(Size::new(720, 640));
        let root = Panel::builder(&frame).build();
        let root_sizer = BoxSizer::builder(Orientation::Vertical).build();
        let banners = Banners::new(&root, &root_sizer);
        let book = Book::new(&root, &TABS, |_| act(|a| a.tab_changed()));
        let general = GeneralTab::new(&book.panel);
        let button = ScrollButtonTab::new(&book.panel);
        let key = ScrollKeyTab::new(&book.panel);
        let layer = LayerTab::new(&book.panel);
        let sens = SensitivityTab::new(&book.panel);
        book.add(general.page.window);
        book.add(button.page.window);
        book.add(key.page.window);
        book.add(layer.panel);
        book.add(sens.page.window);
        root_sizer.add(&book.panel, 1, SizerFlag::Expand | SizerFlag::All, 10);
        root.set_sizer(root_sizer, true);

        // Menus: ⌘1 to ⌘5 pick a tab; Edit makes ⌘C, ⌘V and the rest work in the fields.
        let edit = Menu::builder()
            .append_item(ID_UNDO, "Undo\tCtrl+Z", "")
            .append_item(ID_REDO, "Redo\tCtrl+Shift+Z", "")
            .append_separator()
            .append_item(ID_CUT, "Cut\tCtrl+X", "")
            .append_item(ID_COPY, "Copy\tCtrl+C", "")
            .append_item(ID_PASTE, "Paste\tCtrl+V", "")
            .append_item(ID_SELECTALL, "Select All\tCtrl+A", "")
            .build();
        let mut view = Menu::builder();
        for (i, t) in TABS.iter().enumerate() {
            view = view.append_item(MENU_TAB_BASE + i as i32, &format!("{t}\tCtrl+{}", i + 1), "");
        }
        let window_menu = Menu::builder()
            .append_item(MENU_MINIMIZE, "Minimize\tCtrl+M", "")
            .append_item(MENU_CLOSE, "Close\tCtrl+W", "")
            .build();
        let bar = MenuBar::builder()
            .append(edit, "Edit")
            .append(view.build(), "View")
            .append(window_menu, "Window")
            .build();
        frame.set_menu_bar(bar);
        let b = book.clone();
        let f = frame;
        frame.on_menu(move |e| {
            let id = e.get_id();
            if (MENU_TAB_BASE..MENU_TAB_BASE + 5).contains(&id) {
                b.select((id - MENU_TAB_BASE) as usize);
                act(|a| a.tab_changed());
            } else if id == MENU_CLOSE {
                f.close(false);
            } else if id == MENU_MINIMIZE {
                f.iconize(true);
            } else if id == ID_EXIT {
                crate::mainq::defer(App::quit);
            } else {
                e.skip(true);
            }
        });

        // Closing only hides it, ready for next time.
        let f = frame;
        frame.on_close(move |e| {
            if let WindowEventData::General(ev) = &e {
                ev.veto();
            }
            f.hide();
            act(|a| a.window_closed());
        });
        // The banners' text wraps to the window's width. (The root panel fills the frame, but
        // is only resized after this handler, so its own width is still the old one here.)
        let b = banners.wrapping.clone();
        let f = frame;
        frame.on_size(move |e| {
            let width = f.get_client_size().width;
            for t in b.borrow().iter() {
                t.wrap(width);
            }
            e.skip(true);
        });
        // Keys pressed while learning the pause shortcut.
        frame.on_char_hook(|e| {
            let learning = app::with(|a| a.learning_shortcut).unwrap_or(false);
            if !learning {
                e.skip(true);
                return;
            }
            let WindowEventData::Keyboard(k) = &e else {
                e.skip(true);
                return;
            };
            let (Some(code), Some(flags)) = (k.get_raw_key_code(), k.get_raw_key_flags()) else {
                e.skip(true);
                return;
            };
            act(move |a| a.shortcut_pressed(code as i32, flags));
        });

        frame.centre();
        SettingsWindow {
            frame,
            root,
            banners,
            book,
            general,
            button,
            key,
            layer,
            sens,
        }
    }

    pub fn is_shown(&self) -> bool {
        self.frame.is_shown()
    }

    pub fn show(&self) {
        self.frame.show(true);
        self.frame.raise();
    }

    pub fn selected_tab(&self) -> usize {
        self.book.selected()
    }

    pub fn select_tab(&self, i: usize) {
        self.book.select(i);
    }

    pub fn refresh(&mut self, a: &App) {
        if self.banners.refresh(a) {
            self.root.layout();
        }
        match self.selected_tab() {
            0 => self.general.refresh(a),
            1 => self.button.refresh(a),
            2 => self.key.refresh(a),
            3 => self.layer.refresh(a),
            _ => self.sens.refresh(a),
        }
    }

    /// For the screenshots: how much taller the chosen tab's content is than the space it has
    /// (0 when it fits, or for the Auto-Mouse Layer tab, which doesn't scroll).
    pub fn overflow(&self) -> i32 {
        let page = match self.selected_tab() {
            0 => &self.general.page,
            1 => &self.button.page,
            2 => &self.key.page,
            3 => return 0,
            _ => &self.sens.page,
        };
        (page.window.get_virtual_size().height - page.window.get_client_size().height).max(0)
    }
}

// MARK: - Banners

/// Text in a banner, which wraps to the window's width.
#[derive(Clone)]
struct BannerText {
    t: Text,
    inset: i32,
}

impl BannerText {
    fn wrap(&self, width: i32) {
        self.t.wrap((width - self.inset).max(200));
    }
}

struct Banners {
    root: Panel,
    wrapping: Rc<RefCell<Vec<BannerText>>>,
    paused_by: Banner,
    paused_by_title: Text,
    paused_by_body: Text,
    permission: Banner,
    perm_rows: [(Text, Button); 2],
    trackball: Banner,
    trackball_title: Text,
    trackball_body: Text,
    no_keyboard: Banner,
    no_keyboard_title: Text,
    no_keyboard_body: Text,
    warning: Banner,
    warning_title: Text,
    warning_lines: Text,
    warning_path: Text,
    pub write: super::layer::WriteBanner,
}

impl Banners {
    fn new(root: &Panel, sizer: &BoxSizer) -> Banners {
        let wrapping: Rc<RefCell<Vec<BannerText>>> = Rc::new(RefCell::new(Vec::new()));
        let wrap = |t: Text, inset: i32| {
            wrapping.borrow_mut().push(BannerText { t: t.clone(), inset });
            t
        };
        let white = Colour::rgb(255, 255, 255);
        let add = |b: &Banner| {
            sizer.add(
                &b.panel,
                0,
                SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
                16,
            );
            b.panel.hide();
        };

        let paused_by = Banner::new(root, "⏸", white, red(), None);
        let paused_by_title = paused_by.text("", true, Some(white));
        let paused_by_body = wrap(paused_by.text("", false, Some(white)), 100);
        add(&paused_by);

        let permission = Banner::new(root, "⚠︎", orange(), faded(orange(), 0.12), None);
        permission.text(
            "The helper needs two permissions before it can work",
            true,
            Some(orange()),
        );
        let mut perm_rows = Vec::new();
        for (name, why, url) in [
            (
                "Input Monitoring",
                "to read the trackball's movement and buttons",
                system::INPUT_MONITORING_SETTINGS_URL,
            ),
            (
                "Accessibility",
                "to catch the scroll key and scroll for you",
                system::ACCESSIBILITY_SETTINGS_URL,
            ),
        ] {
            let mark = Text::new(&permission.panel, "✗");
            let n = Text::new(&permission.panel, name);
            if let Some(f) = bold_font(&n.w) {
                n.w.set_font(&f);
            }
            let w = Text::new(&permission.panel, why);
            w.colour(secondary());
            let open = Button::builder(&permission.panel).with_label("Open Settings").build();
            open.on_click(move |_| {
                system::open_url(url);
            });
            let row = hbox!(8; &mark.w, &n.w, &w.w);
            row.add_stretch_spacer(1);
            row.add(&open, 0, SizerFlag::AlignCenterVertical, 0);
            permission
                .texts
                .add_sizer(&row, 0, SizerFlag::Expand | SizerFlag::Bottom, 6);
            perm_rows.push((mark, open));
        }
        let help = Text::small(
            &permission.panel,
            "Turn on Auto-Mouse Helper in both lists. If it isn't listed, add it with the + button (it's in your \
       Applications folder). The helper restarts itself once Input Monitoring is on.",
        );
        help.colour(secondary());
        let help = wrap(help, 260);
        let restart = Button::builder(&permission.panel).with_label("Restart Helper").build();
        restart.on_click(|_| act(|a| a.relaunch(true, true)));
        let row = hbox!(8; &help.w);
        row.add_stretch_spacer(1);
        row.add(&restart, 0, SizerFlag::AlignCenterVertical, 0);
        permission.texts.add_sizer(&row, 0, SizerFlag::Expand, 0);
        add(&permission);
        let [r0, r1]: [(Text, Button); 2] = perm_rows.try_into().unwrap_or_else(|_| unreachable!());

        let trackball = Banner::new(root, "⚠︎", orange(), faded(orange(), 0.12), Some(faded(orange(), 0.4)));
        let trackball_title = trackball.text("", true, None);
        let trackball_body = wrap(trackball.text("", false, Some(secondary())), 100);
        add(&trackball);

        let no_keyboard = Banner::new(root, "⌁", secondary(), faded(grey(), 0.12), Some(faded(grey(), 0.3)));
        let no_keyboard_title = no_keyboard.text("", true, None);
        let no_keyboard_body = wrap(no_keyboard.text("", false, Some(secondary())), 100);
        add(&no_keyboard);

        let warning = Banner::new(
            root,
            "⚠︎",
            Colour::rgb(0xcc, 0xa0, 0x00),
            faded(Colour::rgb(0xff, 0xcc, 0x00), 0.15),
            None,
        );
        let warning_title = warning.text("", true, None);
        let warning_lines = wrap(warning.text("", false, None), 100);
        let warning_path = warning.text("", false, Some(secondary()));
        add(&warning);

        let write = super::layer::WriteBanner::new(root);
        for t in write.wrapped() {
            wrap(t, 260);
        }
        add(&write.banner);

        Banners {
            root: *root,
            wrapping,
            paused_by,
            paused_by_title,
            paused_by_body,
            permission,
            perm_rows: [r0, r1],
            trackball,
            trackball_title,
            trackball_body,
            no_keyboard,
            no_keyboard_title,
            no_keyboard_body,
            warning,
            warning_title,
            warning_lines,
            warning_path,
            write,
        }
    }

    /// Returns whether the window needs laying out again.
    fn refresh(&mut self, a: &App) -> bool {
        let mut changed = false;
        let cfg = a.store.config();
        let width = self.root.get_client_size().width;
        let rewrap = |t: &Text, changed_text: bool, wrapping: &Rc<RefCell<Vec<BannerText>>>| {
            if changed_text {
                if let Some(b) = wrapping
                    .borrow()
                    .iter()
                    .find(|b| b.t.w.get_handle() == t.w.get_handle())
                {
                    b.wrap(width);
                }
            }
        };

        // Bazecor (or another app from keyboard.pauseWhileRunning) is open.
        changed |= shown(&self.paused_by.panel, a.paused_by.is_some());
        if let Some(app) = &a.paused_by {
            changed |= self
                .paused_by_title
                .set(&format!("{app} is open, so Auto-Mouse Helper is turned off for now"));
            let c = self.paused_by_body.set(&format!(
        "{app} and the helper can't both use the keyboard's connection, so the helper stepped aside when {app} started: \
         the ball only moves the pointer, and the Auto-Mouse Layer, Drag Scroll and Toggle Scroll are off. Quit {app} \
         to give control back to Auto-Mouse Helper."
      ));
            rewrap(&self.paused_by_body, c, &self.wrapping);
            changed |= c;
        }

        let p = &a.permissions;
        changed |= shown(&self.permission.panel, !p.all_granted());
        for ((mark, open), ok) in self.perm_rows.iter().zip([p.input_monitoring, p.accessibility]) {
            mark.set(if ok { "✓" } else { "✗" });
            mark.colour(if ok { green() } else { red() });
            changed |= shown(open, !ok);
        }

        // A ticked trackball that another app has to itself, or mice macOS won't open.
        let held = a.devices.held(cfg);
        changed |= shown(
            &self.trackball.panel,
            a.devices.open_failure.is_some() || !held.is_empty(),
        );
        if let Some(failure) = &a.devices.open_failure {
            changed |= self.trackball_title.set("Can't read the mice and trackballs");
            let c = self.trackball_body.set(&format!(
        "{failure}, so the helper can't see the ball move. Quit and reopen the helper; if it keeps happening, Show Log \
         (General tab) says more."
      ));
            rewrap(&self.trackball_body, c, &self.wrapping);
            changed |= c;
        } else if !held.is_empty() {
            let titles: Vec<String> = held
                .iter()
                .map(|d| {
                    format!(
                        "{} has {} to itself",
                        d.holder.clone().unwrap_or_else(|| "Another app".into()),
                        d.name
                    )
                })
                .collect();
            changed |= self.trackball_title.set(&titles.join("\n"));
            let c = self.trackball_body.set(
        "While it does, the helper can't see the ball move or its scroll button, so nothing switches the Auto-Mouse \
         Layer. Key remappers such as kanata (used by Mantle) and Karabiner-Elements take over every device they're set \
         to remap: set yours to leave the trackball alone, or quit it. The helper picks the trackball up as soon as \
         it's let go.",
      );
            rewrap(&self.trackball_body, c, &self.wrapping);
            changed |= c;
        }

        let no_keyboard = matches!(a.focus_status, FocusStatus::NotFound) && a.paused_by.is_none();
        changed |= shown(&self.no_keyboard.panel, no_keyboard);
        if no_keyboard {
            let cfg = a.store.config();
            changed |= self
                .no_keyboard_title
                .set(&format!("No {} connected", cfg.keyboard_name()));
            let body = match cfg.keyboard_maker() {
                KeyboardMaker::Dygma => {
                    "Connect your Defy by USB (a wireless Defy through its Neuron). Until then the helper can't switch \
                     the keyboard to the Auto-Mouse Layer; Drag Scroll and Toggle Scroll with a trackball button still \
                     work. A Defy on Bluetooth only can't be told to switch layers."
                }
                KeyboardMaker::Zsa => {
                    "Connect it by USB. Until then the helper can't switch the keyboard to the Auto-Mouse Layer; Drag \
                     Scroll and Toggle Scroll with a trackball button still work. The keyboard needs firmware built by \
                     Oryx, which includes the connection the helper uses."
                }
            };
            let c = self.no_keyboard_body.set(body);
            rewrap(&self.no_keyboard_body, c, &self.wrapping);
            changed |= c;
        }

        let warnings = a.store.warnings();
        changed |= shown(&self.warning.panel, !warnings.is_empty());
        if !warnings.is_empty() {
            changed |= self.warning_title.set(if a.store.file_broken() {
                "config.json5 can't be read"
            } else {
                "Some settings in config.json5 were ignored"
            });
            let lines: Vec<String> = warnings.iter().map(|w| format!("• {w}")).collect();
            let c = self.warning_lines.set(&lines.join("\n"));
            rewrap(&self.warning_lines, c, &self.wrapping);
            changed |= c;
            changed |= self.warning_path.set(&a.store.display_path());
        }

        let (c, rewrapped) = self.write.refresh(a);
        for t in rewrapped {
            rewrap(&t, true, &self.wrapping);
        }
        changed |= c;
        changed
    }
}

// MARK: - General

struct GeneralTab {
    page: Page,
    keyboard_choice: Choice,
    keyboard: Text,
    trackballs: Text,
    layer: Text,
    pause: Switch,
    shortcut_current: Text,
    shortcut_learn: Button,
    shortcut_none: Button,
    shortcut_note: Wrapping,
    show_icon: Switch,
    show_dock: Switch,
    both_hidden: Wrapping,
    login: Switch,
    login_status: Wrapping,
    verbose: Switch,
    path: Wrapping,
    version: Text,
    dev_badge: Pill,
}

impl GeneralTab {
    fn new(nb: &Panel) -> GeneralTab {
        let page = Page::new(nb);

        let s = page.section("Status");
        let keyboard_choice = Choice::builder(&s.boxed).build();
        for k in KNOWN_KEYBOARDS {
            keyboard_choice.append(k.name);
        }
        keyboard_choice.on_selection_changed(|e| {
            if let Some(i) = e.get_selection() {
                act(move |a| a.edit(|c| c.set_known_keyboard(i as usize)));
            }
        });
        let keyboard = Text::new(&s.boxed, "");
        let row = hbox!(10; &keyboard_choice);
        row.add(&keyboard.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 10);
        s.row("Keyboard", &row);
        let trackballs = Text::new(&s.boxed, "");
        s.row("Trackballs", &hbox!(0; &trackballs.w));
        let layer = Text::new(&s.boxed, "");
        s.row("Auto-Mouse Layer", &hbox!(0; &layer.w));
        let pause = s.switch("Pause the helper", |v| act(move |a| a.set_user_paused(v)));
        let h = page.help(
            &s.boxed,
            "While paused, the ball only moves the pointer and the helper lets go of the keyboard's connection.",
            40,
        );
        s.attach(&h.text);
        let shortcut_current = Text::new(&s.boxed, "None");
        let shortcut_learn = Button::builder(&s.boxed).with_label("Learn…").build();
        let shortcut_none = Button::builder(&s.boxed).with_label("None").build();
        s.row(
            "Pause shortcut",
            &hbox!(8; &shortcut_current.w, &shortcut_learn, &shortcut_none),
        );
        shortcut_learn.on_click(|_| act(|a| a.toggle_learning_shortcut()));
        shortcut_none.on_click(|_| {
            act(|a| {
                a.shortcut_message.clear();
                a.edit(|c| c.pause_shortcut = None)
            })
        });
        let shortcut_note = page.help(&s.boxed, "", 40);
        s.attach(&shortcut_note.text);

        let s = page.section("Appearance");
        let show_icon = s.switch("Show the icon in the menu bar", |v| {
            act(move |a| a.edit(|c| c.show_menu_bar_icon = v))
        });
        let h = page.help(
            &s.boxed,
            "The ring in the middle of the icon fills with green while the Auto-Mouse Layer is on.",
            40,
        );
        s.attach(&h.text);
        let show_dock = s.switch("Show in the Dock and the app switcher", |v| {
            act(move |a| a.edit(|c| c.show_in_dock = v))
        });
        let both_hidden = page.help(
            &s.boxed,
            "With both off, open Auto-Mouse Helper again (from Finder or Spotlight) to get back to this window.",
            40,
        );
        s.attach(&both_hidden.text);

        let s = page.section("Startup");
        let login = s.switch("Start at login", |v| act(move |a| a.edit(|c| c.start_at_login = v)));
        let login_status = page.help(&s.boxed, "", 40);
        s.attach(&login_status.text);

        let s = page.section("Settings file and log");
        let verbose = s.switch("Detailed log", |v| act(move |a| a.edit(|c| c.verbose = v)));
        let h = page.help(
            &s.boxed,
            "Logs every layer change, scroll change and trackball button press.",
            40,
        );
        s.attach(&h.text);
        let open = Button::builder(&s.boxed).with_label("Open config.json5").build();
        let reveal = Button::builder(&s.boxed).with_label("Show in Finder").build();
        let log = Button::builder(&s.boxed).with_label("Show Log").build();
        open.on_click(|_| act(|a| a.open_config()));
        reveal.on_click(|_| act(|a| system::reveal_in_finder(a.store.path())));
        log.on_click(|_| act(|a| a.open_log()));
        s.add_sizer(&hbox!(8; &open, &reveal, &log));
        let path = page.help(&s.boxed, "", 40);
        s.attach(&path.text);

        let s = page.section("");
        let version = Text::new(&s.boxed, "");
        version.colour(secondary());
        let dev_badge = Pill::new(&s.boxed);
        let quit = Button::builder(&s.boxed).with_label("Quit Auto-Mouse Helper").build();
        quit.on_click(|_| crate::mainq::defer(App::quit));
        let row = hbox!(8; &version.w, &dev_badge.panel);
        row.add_stretch_spacer(1);
        row.add(&quit, 0, SizerFlag::AlignCenterVertical, 0);
        s.add_sizer(&row);
        page.sizer.add_spacer(16);

        GeneralTab {
            page,
            keyboard_choice,
            keyboard,
            trackballs,
            layer,
            pause,
            shortcut_current,
            shortcut_learn,
            shortcut_none,
            shortcut_note,
            show_icon,
            show_dock,
            both_hidden,
            login,
            login_status,
            verbose,
            path,
            version,
            dev_badge,
        }
    }

    fn refresh(&self, a: &App) {
        let c = a.store.config();
        let mut changed = false;
        let open = matches!(a.focus_status, FocusStatus::Open(_));
        let keyboard = if let Some(app) = &a.paused_by {
            format!("let go while {app} is open (quit it to give control back)")
        } else {
            match &a.focus_status {
                FocusStatus::Open(path) => format!("connected ({path})"),
                FocusStatus::Paused => "let go (paused)".into(),
                FocusStatus::NotFound => "not connected by USB".into(),
            }
        };
        changed |= self.keyboard.set(&keyboard);
        self.keyboard.colour(if open { primary() } else { secondary() });
        // A keyboard set up only in the settings file is listed by its IDs, last.
        let known = c.known_keyboard();
        let custom = format!(
            "{:04x}:{} (settings file)",
            c.keyboard_vendor_id,
            c.keyboard_product_ids
                .iter()
                .map(|p| format!("{p:04x}"))
                .collect::<Vec<_>>()
                .join("/")
        );
        let want = KNOWN_KEYBOARDS.len() + usize::from(known.is_none());
        if self.keyboard_choice.get_count() as usize != want
            || (known.is_none()
                && self.keyboard_choice.get_string(KNOWN_KEYBOARDS.len() as u32).as_deref() != Some(custom.as_str()))
        {
            self.keyboard_choice.clear();
            for k in KNOWN_KEYBOARDS {
                self.keyboard_choice.append(k.name);
            }
            if known.is_none() {
                self.keyboard_choice.append(&custom);
            }
            changed = true;
        }
        let index = known.unwrap_or(KNOWN_KEYBOARDS.len()) as u32;
        if self.keyboard_choice.get_selection() != Some(index) {
            self.keyboard_choice.set_selection(index);
        }
        let held = a.devices.held(c);
        changed |= self.trackballs.set(&trackball_text(a));
        self.trackballs
            .colour(if held.is_empty() && a.devices.open_failure.is_none() {
                secondary()
            } else {
                orange()
            });
        changed |= self.layer.set(match a.engine.scroll {
            ScrollState::Toggle => "on, Toggle Scroll",
            ScrollState::Drag => "on, Drag Scroll",
            ScrollState::Off if a.engine.layer_active => "on",
            ScrollState::Off => "off",
        });
        self.pause.set(a.engine.user_paused);

        // The pause shortcut.
        let current = c.pause_shortcut.as_ref();
        if a.learning_shortcut {
            changed |= self.shortcut_current.set("Press the shortcut… (Esc cancels)");
            self.shortcut_current.colour(accent());
            button_label(&self.shortcut_learn, "Cancel");
            changed |= shown(&self.shortcut_none, false);
        } else {
            changed |= self
                .shortcut_current
                .set(&current.map(|s| s.display()).unwrap_or_else(|| "None".into()));
            self.shortcut_current
                .colour(if current.is_some() { primary() } else { secondary() });
            button_label(&self.shortcut_learn, "Learn…");
            changed |= shown(&self.shortcut_none, true);
            enabled(&self.shortcut_none, current.is_some());
        }
        let (note, warn) = if !a.shortcut_message.is_empty() {
            (format!("⚠︎ {}", a.shortcut_message), true)
        } else if let (Some(_), Some(problem)) = (current, &a.shortcut_problem) {
            (format!("⚠︎ It doesn't work: {problem}. Learn another."), true)
        } else {
            (
        "Press it anywhere to pause or resume the helper. Use Control, Option, Shift or Command with a key; F-keys \
         also work alone."
          .into(),
        false,
      )
        };
        changed |= self.shortcut_note.set(&note);
        self.shortcut_note
            .text
            .set_foreground_color(if warn { orange() } else { secondary() });

        self.show_icon.set(c.show_menu_bar_icon);
        self.show_dock.set(c.show_in_dock);
        changed |= shown(&self.both_hidden.text, !c.show_menu_bar_icon && !c.show_in_dock);
        self.login.set(c.start_at_login);
        changed |= shown(&self.login_status.text, !a.login_status.is_empty());
        changed |= self.login_status.set(&a.login_status);
        self.verbose.set(c.verbose);
        let path = format!(
            "All settings live in {}. Changes made here are saved there, and edits made there show up here.",
            a.store.display_path()
        );
        changed |= self.path.set(&path);
        changed |= self.version.set(&format!("Version {}", app::version()));
        let dev = app::is_dev_build();
        if dev {
            self.dev_badge.set("dev build", Some(orange()));
            self.version.w.set_tooltip(
                "A dev build, from this commit of the source. ./install.sh --release puts the release back.",
            );
        }
        changed |= shown(&self.dev_badge.panel, dev);
        if changed {
            self.page.relayout();
        }
    }
}

fn trackball_text(a: &App) -> String {
    let c = a.store.config();
    let chosen = &c.devices;
    if chosen.is_empty() {
        return "none chosen (see Scroll Button)".into();
    }
    let on = chosen
        .iter()
        .filter(|d| {
            a.devices
                .connected
                .iter()
                .any(|p| p.vendor_id == d.vendor_id as i64 && p.product_id == d.product_id as i64)
        })
        .count();
    if a.devices.open_failure.is_some() {
        return format!("{} chosen; macOS won't open them", chosen.len());
    }
    if !a.devices.opened {
        return format!("{} chosen; waiting for Input Monitoring", chosen.len());
    }
    let held = a.devices.held(c);
    if !held.is_empty() {
        return format!(
            "{on} of {} chosen connected; {} held by another app",
            chosen.len(),
            held.len()
        );
    }
    format!("{on} of {} chosen connected", chosen.len())
}

impl App {
    pub fn toggle_learning_shortcut(&mut self) {
        self.shortcut_message.clear();
        let on = !self.learning_shortcut;
        self.set_learning_shortcut(on);
    }

    /// A key pressed in the window while learning the pause shortcut. `flags` are AppKit's
    /// modifier flags.
    pub fn shortcut_pressed(&mut self, code: i32, flags: u32) {
        let mut mods = Modifiers::NONE;
        if flags & (1 << 18) != 0 {
            mods.insert(Modifiers::CONTROL);
        }
        if flags & (1 << 19) != 0 {
            mods.insert(Modifiers::OPTION);
        }
        if flags & (1 << 17) != 0 {
            mods.insert(Modifiers::SHIFT);
        }
        if flags & (1 << 20) != 0 {
            mods.insert(Modifiers::COMMAND);
        }
        // A modifier on its own: wait for the key.
        if matches!(code, 54..=63) {
            return;
        }
        if code == 53 && mods.is_empty() {
            // Escape
            self.set_learning_shortcut(false);
            return;
        }
        let s = Shortcut {
            key: code,
            modifiers: mods,
        };
        if let Some(why) = s.problem(&self.store.config().scroll_key_codes()) {
            self.shortcut_message = format!("{} can't be used: {why}. Press another.", s.display());
            return;
        }
        self.shortcut_message.clear();
        self.learning_shortcut = false;
        self.edit(|c| c.pause_shortcut = Some(s));
        self.apply_shortcut();
    }

    pub fn tab_changed(&mut self) {
        // Leaving a tab ends what it was doing.
        self.recording = None;
        if self.learning_shortcut {
            self.set_learning_shortcut(false);
        }
        if self.window.as_ref().is_some_and(|w| w.selected_tab() == 3) {
            self.layer_tab_shown();
        }
    }
}

// MARK: - Scroll Button

/// One row of the device list, and what it was built from.
#[derive(Clone, PartialEq, Debug)]
struct DeviceRow {
    r: DeviceRef,
    detail: String,
    connected: bool,
    held: bool,
    holder: Option<String>,
    chosen: Option<DeviceRef>,
    learning: bool,
    learn_message: Option<String>,
    can_learn: bool,
    /// The buttons whose click can change in Scroll Mode (see PointerDevice::buttons).
    buttons: Vec<ScrollButton>,
    /// It has a wheel, which can send shortcuts in Scroll Mode.
    wheel: bool,
    /// The wheel shortcut being recorded for it: up (true) or down.
    recording_wheel: Option<bool>,
}

/// A button's name in the In Scroll Mode list.
fn scroll_mode_button_name(b: ScrollButton) -> String {
    match (b.usage_page, b.usage) {
        (9, 4) => "Back button (4)".into(),
        (9, 5) => "Forward button (5)".into(),
        (0xff00, 1) => "Top-left button".into(),
        (0xff00, 2) => "Top-right button".into(),
        _ => b.description(),
    }
}

struct ScrollButtonTab {
    page: Page,
    section: Section,
    holder: BoxSizer,
    list: RefCell<Option<Panel>>,
    built: RefCell<Option<(bool, Vec<DeviceRow>)>>,
    dots: RefCell<HashMap<String, Dot>>,
    toggle: ToggleScrollSection,
}

impl ScrollButtonTab {
    fn new(nb: &Panel) -> ScrollButtonTab {
        let page = Page::new(nb);
        let section = page.section("Mice and trackballs");
        let holder = BoxSizer::builder(Orientation::Vertical).build();
        section.add_sizer(&holder);
        page.footer(
      "Tick the ones whose movement turns on the Auto-Mouse Layer, and that can scroll. The dot lights up while a \
       device moves, to tell them apart. Each ticked one can have its own scroll button: hold it for Drag Scroll, tap \
       it for Toggle Scroll. Click Learn, then press the button. Buttons that macOS doesn't use (like the Slimblade's \
       top-right one) work best; an ordinary button (middle, back, forward) stops clicking on that device. In Scroll \
       Mode, each of its buttons can click something else, such as back and forward, and its wheel can \
       send a shortcut for each notch.",
    );
        let toggle = ToggleScrollSection::new(&page, TapSource::Button);
        ScrollButtonTab {
            page,
            section,
            holder,
            list: RefCell::new(None),
            built: RefCell::new(None),
            dots: RefCell::new(HashMap::new()),
            toggle,
        }
    }

    fn rows(a: &App) -> Vec<DeviceRow> {
        let cfg = a.store.config();
        let d = &a.devices;
        let mut rows: Vec<DeviceRow> = d
            .connected
            .iter()
            .map(|p| {
                let r = DeviceRef::new(p.vendor_id as i32, p.product_id as i32, p.name.clone());
                let detail = [p.manufacturer.clone(), p.key(), p.transport.clone()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                DeviceRow {
                    detail,
                    connected: true,
                    held: p.held,
                    holder: p.holder.clone(),
                    chosen: cfg.device(r.vendor_id, r.product_id).cloned(),
                    learning: d.learning.as_deref() == Some(&r.key()),
                    learn_message: None,
                    can_learn: false,
                    buttons: p.buttons.clone(),
                    wheel: p.wheel,
                    recording_wheel: None,
                    r,
                }
            })
            .collect();
        for c in &cfg.devices {
            if !rows.iter().any(|r| r.r.key() == c.key()) {
                // Not connected, so its buttons aren't known: left, right and the ones it uses.
                let mut hid = vec![(9, 1), (9, 2)];
                hid.extend(c.scroll_button.iter().map(|b| (b.usage_page as u32, b.usage as u32)));
                hid.extend(
                    c.scroll_mode_clicks
                        .iter()
                        .map(|(b, _)| (b.usage_page as u32, b.usage as u32)),
                );
                let mut buttons = Vec::new();
                crate::devices::scroll_mode_buttons(&hid, &mut buttons);
                rows.push(DeviceRow {
                    buttons,
                    wheel: !c.scroll_mode_wheel.is_empty(),
                    recording_wheel: None,
                    r: c.clone(),
                    detail: format!("{} · not connected", c.key()),
                    connected: false,
                    held: false,
                    holder: None,
                    chosen: Some(c.clone()),
                    learning: false,
                    learn_message: None,
                    can_learn: false,
                });
            }
        }
        for row in &mut rows {
            row.recording_wheel = match a.recording {
                Some(Recording::WheelShortcut {
                    vendor_id,
                    product_id,
                    up,
                }) if DeviceRef::key_for(vendor_id, product_id) == row.r.key() => Some(up),
                _ => None,
            };
            row.can_learn = d.opened && row.connected && !row.held && d.learning.is_none();
            if d.learn_message_for.as_deref() == Some(&row.r.key()) && !d.learn_message.is_empty() {
                row.learn_message = Some(d.learn_message.clone());
            }
        }
        rows
    }

    fn refresh(&self, a: &App) {
        let rows = ScrollButtonTab::rows(a);
        let opened = a.devices.opened;
        let rebuild = self.built.borrow().as_ref() != Some(&(opened, rows.clone()));
        if rebuild {
            self.build(opened, &rows);
            *self.built.borrow_mut() = Some((opened, rows));
            self.page.relayout();
        }
        for (key, dot) in self.dots.borrow().iter() {
            dot.set(a.devices.recently_moved.contains(key));
        }
        self.toggle.refresh(a, &self.page);
    }

    fn build(&self, opened: bool, rows: &[DeviceRow]) {
        if let Some(old) = self.list.borrow_mut().take() {
            old.destroy();
        }
        self.dots.borrow_mut().clear();
        let parent = &self.section.boxed;
        let list = Panel::builder(parent).build();
        let v = BoxSizer::builder(Orientation::Vertical).build();
        let note = |s: &str| {
            let t = Text::small(&list, s);
            t.colour(secondary());
            v.add(&t.w, 0, SizerFlag::Bottom, 6);
        };
        if !opened {
            note("The list appears once the helper has Input Monitoring permission.");
        } else if rows.is_empty() {
            note("No mice or trackballs found.");
        }
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                let l = StaticLine::builder(&list).build();
                v.add(&l, 0, SizerFlag::Expand | SizerFlag::Top | SizerFlag::Bottom, 6);
            }
            let tick = CheckBox::builder(&list).build();
            tick.set_value(row.chosen.is_some());
            let r = row.r.clone();
            tick.on_toggled(move |e| {
                let on = e.is_checked();
                let r = r.clone();
                act(move |a| {
                    a.edit(|c| {
                        c.devices
                            .retain(|d| !(d.vendor_id == r.vendor_id && d.product_id == r.product_id));
                        if on {
                            c.devices.push(r);
                        }
                    })
                })
            });
            let dot = Dot::new(&list);
            self.dots.borrow_mut().insert(row.r.key(), dot.clone());
            let name = Text::new(
                &list,
                if row.r.name.is_empty() {
                    "Unnamed device"
                } else {
                    &row.r.name
                },
            );
            if !row.connected {
                name.colour(secondary());
            }
            let detail = Text::small(&list, &row.detail);
            detail.colour(secondary());
            let texts = BoxSizer::builder(Orientation::Vertical).build();
            texts.add(&name.w, 0, SizerFlag::AlignLeft, 0);
            texts.add(&detail.w, 0, SizerFlag::Top, 1);
            if row.held {
                let w = Text::small(
                    &list,
                    &format!(
                        "⚠︎ {} has it to itself, so the helper can't read it",
                        row.holder.as_deref().unwrap_or("Another app")
                    ),
                );
                w.colour(orange());
                texts.add(&w.w, 0, SizerFlag::Top, 1);
            }
            let line = hbox!(8; &tick, &dot.panel);
            line.add_sizer(&texts, 1, SizerFlag::AlignCenterVertical | SizerFlag::Left, 8);
            v.add_sizer(&line, 0, SizerFlag::Expand, 0);

            // A ticked device's scroll button: what it is, Learn and None.
            if let Some(chosen) = &row.chosen {
                let label = Text::new(&list, "Scroll button");
                label.colour(secondary());
                let b = hbox!(8; &label.w);
                let key = chosen.key();
                if row.learning {
                    let msg = Text::new(
                        &list,
                        row.learn_message
                            .as_deref()
                            .unwrap_or("Press the button you want to scroll with."),
                    );
                    msg.colour(accent());
                    b.add(&msg.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 8);
                    b.add_stretch_spacer(1);
                    let cancel = Button::builder(&list).with_label("Cancel").build();
                    cancel.on_click(|_| act(|a| a.devices.stop_learning("")));
                    b.add(&cancel, 0, SizerFlag::AlignCenterVertical, 0);
                } else {
                    let current = Text::new(
                        &list,
                        &chosen
                            .scroll_button
                            .as_ref()
                            .map(|s| s.description())
                            .unwrap_or_else(|| "None".into()),
                    );
                    if chosen.scroll_button.is_none() {
                        current.colour(secondary());
                    }
                    b.add(&current.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 8);
                    b.add_stretch_spacer(1);
                    let learn = Button::builder(&list).with_label("Learn…").build();
                    learn.enable(row.can_learn);
                    let k = key.clone();
                    learn.on_click(move |_| {
                        let k = k.clone();
                        act(move |a| a.start_learning(&k))
                    });
                    let none = Button::builder(&list).with_label("None").build();
                    none.enable(chosen.scroll_button.is_some());
                    let k = key.clone();
                    none.on_click(move |_| {
                        let k = k.clone();
                        act(move |a| a.edit(|c| c.set_scroll_button(&k, None)))
                    });
                    b.add(&learn, 0, SizerFlag::AlignCenterVertical, 0);
                    b.add(&none, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 8);
                }
                // Indented under the name (past the tick box and the dot).
                v.add_spacer(6);
                v.add_sizer(&b, 0, SizerFlag::Expand | SizerFlag::Left, 38);
                if let (false, Some(m)) = (row.learning, &row.learn_message) {
                    let h = Text::small(&list, m);
                    h.colour(secondary());
                    v.add_spacer(2);
                    v.add(&h.w, 0, SizerFlag::Left, 38);
                }

                // What its buttons click in Scroll Mode, two to a line. The scroll button is greyed
                // out: it's what turns Scroll Mode on.
                if !row.buttons.is_empty() {
                    let label = Text::new(&list, "In Scroll Mode");
                    label.colour(secondary());
                    v.add_spacer(8);
                    v.add(&label.w, 0, SizerFlag::Left, 38);
                    let grid = FlexGridSizer::builder(0, 4).with_vgap(6).with_hgap(8).build();
                    for (i, &button) in row.buttons.iter().enumerate() {
                        let name = Text::new(&list, &scroll_mode_button_name(button));
                        let choice = Choice::builder(&list).build();
                        // Its own click first (no change), or "No click" for one macOS ignores.
                        let own = button.click();
                        let options: Vec<Option<Click>> = match own {
                            Some(o) => std::iter::once(Some(o))
                                .chain(Click::ALL.into_iter().filter(|&c| c != o).map(Some))
                                .collect(),
                            None => std::iter::once(None).chain(Click::ALL.map(Some)).collect(),
                        };
                        if chosen.scroll_button == Some(button) {
                            choice.append("Scroll button");
                            choice.set_selection(0);
                            choice.enable(false);
                            name.colour(secondary());
                        } else {
                            for o in &options {
                                choice.append(o.map(Click::title).unwrap_or("No click"));
                            }
                            let now = chosen.scroll_mode_clicks.get(button).or(own);
                            let at = options.iter().position(|&o| o == now).unwrap_or(0);
                            choice.set_selection(at as u32);
                            let k = key.clone();
                            choice.on_selection_changed(move |e| {
                                let Some(&click) = e.get_selection().and_then(|i| options.get(i as usize)) else {
                                    return;
                                };
                                let k = k.clone();
                                act(move |a| a.edit(|c| c.set_scroll_mode_click(&k, button, click)))
                            });
                        }
                        let gap = if i % 2 == 1 { 16 } else { 0 };
                        grid.add(&name.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, gap);
                        grid.add(&choice, 0, SizerFlag::AlignCenterVertical | SizerFlag::Expand, 0);
                    }
                    // Its wheel, on a line of its own: a shortcut for each notch, or it scrolls.
                    if row.wheel {
                        if row.buttons.len() % 2 == 1 {
                            grid.add_spacer(1);
                            grid.add_spacer(1);
                        }
                        for up in [true, false] {
                            let name = Text::new(&list, if up { "Wheel up" } else { "Wheel down" });
                            let label = if row.recording_wheel == Some(up) {
                                "Press a shortcut…".to_string()
                            } else {
                                chosen
                                    .scroll_mode_wheel
                                    .get(up)
                                    .map(|s| s.display())
                                    .unwrap_or_else(|| "Scrolls".into())
                            };
                            let b = Button::builder(&list).with_label(&label).build();
                            let (vendor_id, product_id) = (row.r.vendor_id, row.r.product_id);
                            b.on_click(move |_| {
                                act(move |a| {
                                    let r = Recording::WheelShortcut {
                                        vendor_id,
                                        product_id,
                                        up,
                                    };
                                    a.recording = if a.recording == Some(r) { None } else { Some(r) };
                                })
                            });
                            let gap = if up { 0 } else { 16 };
                            grid.add(&name.w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, gap);
                            grid.add(&b, 0, SizerFlag::AlignCenterVertical | SizerFlag::Expand, 0);
                        }
                    }
                    grid.add_growable_col(1, 1);
                    grid.add_growable_col(3, 1);
                    v.add_spacer(6);
                    v.add_sizer(&grid, 0, SizerFlag::Expand | SizerFlag::Left, 54);
                    if let Some(up) = row.recording_wheel {
                        let hint = Text::new(
                            &list,
                            &format!(
                                "Press the shortcut to send for each notch {}. Delete: scroll as usual. Esc: cancel.",
                                if up { "up" } else { "down" }
                            ),
                        );
                        hint.colour(secondary());
                        v.add_spacer(6);
                        v.add(&hint.w, 0, SizerFlag::Left, 54);
                    }
                }
            }
        }
        list.set_sizer(v, true);
        self.holder.add(&list, 0, SizerFlag::Expand, 0);
        *self.list.borrow_mut() = Some(list);
    }
}

impl App {
    pub fn start_learning(&mut self, key: &str) {
        self.devices.start_learning(key);
        // Learning gives up after a while, so a forgotten Learn doesn't catch a later click.
        let generation = self.devices.learn_generation;
        crate::mainq::after(std::time::Duration::from_secs(15), move || {
            act(move |a| {
                if a.devices.learn_generation == generation && a.devices.learning.is_some() {
                    a.devices
                        .stop_learning("No button was pressed; click Learn to try again.");
                }
            })
        });
    }
}

/// The dot by a device's name that lights up while it moves.
#[derive(Clone)]
struct Dot {
    panel: Panel,
    lit: Rc<Cell<bool>>,
}

impl Dot {
    fn new(parent: &impl WxWidget) -> Dot {
        let panel = Panel::builder(parent).build();
        panel.set_min_size(Size::new(10, 10));
        let lit = Rc::new(Cell::new(false));
        let p = panel;
        let l = lit.clone();
        panel.on_paint(move |_| {
            let dc = PaintDC::new(&p);
            let c = if l.get() { green() } else { faded(grey(), 0.25) };
            dc.set_brush(c, BrushStyle::Solid);
            dc.set_pen(c, 0, PenStyle::Transparent);
            dc.draw_ellipse(1, 1, 8, 8);
        });
        Dot { panel, lit }
    }
    fn set(&self, on: bool) {
        if self.lit.get() != on {
            self.lit.set(on);
            self.panel.refresh(true, None);
        }
    }
}

/// Toggle Scroll for the scroll buttons or the scroll keys: on or off, the timing (which the
/// two can share), and a live read-out to try it with.
struct ToggleScrollSection {
    source: TapSource,
    on: Switch,
    same: Switch,
    max_ms: NumberRow,
    max_motion: NumberRow,
    pill: Pill,
    last: Text,
    footer: Wrapping,
}

impl ToggleScrollSection {
    fn new(page: &Page, source: TapSource) -> ToggleScrollSection {
        let what = if source == TapSource::Button {
            "scroll button"
        } else {
            "scroll key"
        };
        let s = page.section("Toggle Scroll");
        let on = s.switch(&format!("Tap a {what} for Toggle Scroll"), move |v| {
            act(move |a| a.edit(|c| source.get_mut(c).toggle_scroll = v))
        });
        let same = s.switch(
            "Use the same timing for the scroll buttons and the scroll keys",
            move |v| act(move |a| a.edit(|c| c.set_same_tap_timing(v, source))),
        );
        let max_ms = NumberRow::new(
            page,
            &s,
            "Longest tap",
            "A press shorter than this counts as a tap.",
            (50.0, 1000.0),
            10.0,
            "ms",
            0,
            move |v| act(move |a| a.edit(|c| c.set_tap_timing(source, |t| t.max_ms = v))),
        );
        let max_motion = NumberRow::new(
            page,
            &s,
            "Most movement in a tap",
            "A press that moves the ball more than this is a hold.",
            (0.0, 100.0),
            1.0,
            "counts",
            0,
            move |v| act(move |a| a.edit(|c| c.set_tap_timing(source, |t| t.max_motion = v.round() as i32))),
        );
        let pill = Pill::new(&s.boxed);
        s.row("Right now", &hbox!(0; &pill.panel));
        let last = Text::new(&s.boxed, "");
        s.row("Last press", &hbox!(0; &last.w));
        let footer = page.footer("");
        ToggleScrollSection {
            source,
            on,
            same,
            max_ms,
            max_motion,
            pill,
            last,
            footer,
        }
    }

    fn refresh(&self, a: &App, page: &Page) {
        let c = a.store.config();
        let t = self.source.get(c);
        let mut changed = false;
        self.on.set(t.toggle_scroll);
        self.same.set(c.same_tap_timing);
        self.max_ms.set(t.max_ms);
        self.max_motion.set(t.max_motion as f64);
        self.max_ms.enable(t.toggle_scroll);
        self.max_motion.enable(t.toggle_scroll);
        changed |= set_pill(&self.pill, a);
        let what = if self.source == TapSource::Button {
            "scroll button"
        } else {
            "scroll key"
        };
        match &a.engine.last_press {
            Some(p) if p.source == self.source => {
                changed |= self
                    .last
                    .set(&format!("{} ms, ball moved {}: {}", p.ms, p.motion, p.outcome));
                self.last.colour(primary());
            }
            _ => {
                changed |= self.last.set(&format!("Press a {what} to try it"));
                self.last.colour(secondary());
            }
        }
        let footer = format!(
      "A tap keeps Scroll Mode, and the Auto-Mouse Layer, on until the next press of a scroll button or a scroll key. \
       A hold is Drag Scroll, which ends when you let go. {}Tap and hold here to see how each press is counted. {}",
      if self.source == TapSource::Key { "A tap of a one-direction key scrolls in that direction only. " } else { "" },
      if c.same_tap_timing {
        format!(
          "The timing is shared with the {} tab.",
          if self.source == TapSource::Button { "Scroll Key" } else { "Scroll Button" }
        )
      } else {
        String::new()
      }
    );
        changed |= self.footer.set(&footer);
        if changed {
            page.relayout();
        }
    }
}

/// What the helper is doing right now. Lights up while the Auto-Mouse Layer is on, so the
/// settings can be tried out as they are changed. Returns whether the pill changed size.
pub fn set_pill(pill: &Pill, a: &App) -> bool {
    let (text, lit): (String, Option<Colour>) = if let Some(app) = &a.paused_by {
        (format!("Turned off while {app} is open"), Some(red()))
    } else if a.engine.user_paused {
        ("Paused".into(), None)
    } else if !matches!(a.focus_status, FocusStatus::Open(_)) {
        ("Keyboard not connected".into(), None)
    } else {
        let way = app::axes_words(a.engine.scroll_axes);
        match a.engine.scroll {
            ScrollState::Toggle => (format!("Auto-Mouse Layer on · Toggle Scroll{way}"), Some(orange())),
            ScrollState::Drag => (format!("Auto-Mouse Layer on · Drag Scroll{way}"), Some(accent())),
            ScrollState::Off if a.engine.layer_active => ("Auto-Mouse Layer on".into(), Some(accent())),
            ScrollState::Off => ("Auto-Mouse Layer off".into(), None),
        }
    };
    pill.set(&text, lit)
}

// MARK: - Scroll Key

struct KeyRow {
    panel: Panel,
    role: ScrollKeyRole,
    name: Text,
    code: Text,
    record: Button,
    none: Button,
    warning: Text,
}

impl KeyRow {
    fn new(page: &Page, s: &Section, role: ScrollKeyRole) -> KeyRow {
        let panel = Panel::builder(&s.boxed).build();
        let title = Text::new(&panel, role.title());
        let name = Text::new(&panel, "");
        let code = Text::small(&panel, "");
        code.colour(secondary());
        let choose = Button::builder(&panel).with_label("Choose…").build();
        let record = Button::builder(&panel).with_label("Record…").build();
        let none = Button::builder(&panel).with_label("None").build();
        choose.on_click(move |_| act(move |a| a.choose_scroll_key(role)));
        record.on_click(move |_| {
            act(move |a| {
                a.recording = if a.recording == Some(Recording::ScrollKey(role)) {
                    None
                } else {
                    Some(Recording::ScrollKey(role))
                }
            })
        });
        none.on_click(move |_| act(move |a| a.edit(|c| c.set_scroll_key(role, None))));
        let row = hbox!(8; &title.w);
        row.add_stretch_spacer(1);
        for w in [&name.w, &code.w] {
            row.add(w, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, 8);
        }
        for b in [&choose, &record, &none] {
            row.add(b, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left, 4);
        }
        let warning = Text::small(&panel, "");
        warning.colour(orange());
        let v = BoxSizer::builder(Orientation::Vertical).build();
        v.add_sizer(&row, 0, SizerFlag::Expand, 0);
        v.add(&warning.w, 0, SizerFlag::Top, 2);
        panel.set_sizer(v, true);
        s.add(&panel);
        let _ = page;
        KeyRow {
            panel,
            role,
            name,
            code,
            record,
            none,
            warning,
        }
    }

    /// Returns whether the row needs laying out again.
    fn refresh(&self, a: &App) -> bool {
        let code = self.role.get(a.store.config());
        let mut changed = false;
        if a.recording == Some(Recording::ScrollKey(self.role)) {
            changed |= self.name.set("Press a key… (Esc cancels)");
            self.name.colour(accent());
            changed |= self.code.set("");
            button_label(&self.record, "Cancel");
        } else {
            match code {
                Some(k) => {
                    changed |= self.name.set(&key_name(k));
                    self.name.colour(primary());
                    changed |= self.code.set(&format!("key code {k}"));
                }
                None => {
                    changed |= self.name.set("None");
                    self.name.colour(secondary());
                    changed |= self.code.set("");
                }
            }
            button_label(&self.record, "Record…");
        }
        enabled(&self.record, a.tap_running());
        enabled(&self.none, code.is_some());
        let warning = match code.and_then(key_info) {
            Some(info) if !info.silent() => format!(
                "⚠︎ {} can't be typed while the helper runs: it is caught and never reaches apps.{}",
                info.name,
                if info.group == KeyGroup::Media {
                    " Most keyboards send it as a media key, which the helper can't catch."
                } else {
                    ""
                }
            ),
            _ => String::new(),
        };
        changed |= self.warning.set(&warning);
        changed |= shown(&self.warning.w, !warning.is_empty());
        if changed {
            self.panel.layout();
        }
        changed
    }
}

struct ScrollKeyTab {
    page: Page,
    one: RadioButton,
    separate: RadioButton,
    vertical: KeyRow,
    horizontal: KeyRow,
    rolling_panel: Panel,
    rolling: [RadioButton; 3],
    both: KeyRow,
    toggle: ToggleScrollSection,
}

impl ScrollKeyTab {
    fn new(nb: &Panel) -> ScrollKeyTab {
        let page = Page::new(nb);
        let s = page.section("Scroll keys");
        let label = StaticText::builder(&s.boxed).with_label("Scroll with").build();
        let one = RadioButton::builder(&s.boxed)
            .with_label("One key for both directions")
            .with_style(RadioButtonStyle::GroupStart)
            .build();
        let separate = RadioButton::builder(&s.boxed)
            .with_label("Separate keys for up and down and for sideways")
            .build();
        one.on_selected(|_| act(|a| a.set_separate_scroll_keys(false)));
        separate.on_selected(|_| act(|a| a.set_separate_scroll_keys(true)));
        let radios = BoxSizer::builder(Orientation::Vertical).build();
        radios.add(&one, 0, SizerFlag::AlignLeft, 0);
        radios.add(&separate, 0, SizerFlag::Top, 4);
        let row = hbox!(12; &label);
        row.add_sizer(&radios, 0, SizerFlag::Left, 12);
        s.add_sizer(&row);
        let vertical = KeyRow::new(&page, &s, ScrollKeyRole::Vertical);
        let horizontal = KeyRow::new(&page, &s, ScrollKeyRole::Horizontal);

        let rolling_panel = Panel::builder(&s.boxed).build();
        let label = StaticText::builder(&rolling_panel)
            .with_label("The sideways key scrolls with")
            .build();
        let titles = [
            (SidewaysRolling::Sideways, "Rolling the ball sideways"),
            (
                SidewaysRolling::UpMovesLeft,
                "Rolling it up and down: up moves the page left",
            ),
            (
                SidewaysRolling::UpMovesRight,
                "Rolling it up and down: up moves the page right",
            ),
        ];
        let col = BoxSizer::builder(Orientation::Vertical).build();
        let mut rolling = Vec::new();
        for (i, (value, title)) in titles.into_iter().enumerate() {
            let mut b = RadioButton::builder(&rolling_panel).with_label(title);
            if i == 0 {
                b = b.with_style(RadioButtonStyle::GroupStart);
            }
            let r = b.build();
            r.on_selected(move |_| act(move |a| a.edit(|c| c.horizontal_key_rolling = value)));
            col.add(&r, 0, SizerFlag::Bottom, 4);
            rolling.push(r);
        }
        let row = hbox!(12; &label);
        row.add_sizer(&col, 0, SizerFlag::Left, 12);
        rolling_panel.set_sizer(row, true);
        s.add(&rolling_panel);
        let both = KeyRow::new(&page, &s, ScrollKeyRole::Both);
        page.footer(
            "Put the scroll key on a base layer to reach it straight away, or on a key of the Auto-Mouse Layer (the \
       Auto-Mouse Layer tab can do that): moving the ball turns that layer on, so the key is right under your fingers. \
       Either way, hold it for Drag Scroll, or tap it for Toggle Scroll (below). Choose a key from the list or press \
       Record and then the key. F13 to F20 type nothing on a Mac, so they make the best scroll keys. With separate \
       keys, each one scrolls in its own direction only.",
        );
        let toggle = ToggleScrollSection::new(&page, TapSource::Key);
        let rolling: [RadioButton; 3] = rolling.try_into().unwrap_or_else(|_| unreachable!());
        ScrollKeyTab {
            page,
            one,
            separate,
            vertical,
            horizontal,
            rolling_panel,
            rolling,
            both,
            toggle,
        }
    }

    fn refresh(&self, a: &App) {
        let c = a.store.config();
        let separate = c.separate_scroll_keys() || a.separate_chosen;
        let mut changed = false;
        // Only ever check one of a group (checking it unchecks the other). A new group starts
        // with neither checked.
        let chosen = if separate { &self.separate } else { &self.one };
        if !chosen.get_value() {
            chosen.set_value(true);
        }
        changed |= shown(&self.vertical.panel, separate);
        changed |= shown(&self.horizontal.panel, separate);
        changed |= shown(&self.rolling_panel, separate);
        changed |= shown(&self.both.panel, !separate || c.scroll_key.is_some());
        for (r, v) in self.rolling.iter().zip(SidewaysRolling::ALL) {
            if c.horizontal_key_rolling == v && !r.get_value() {
                r.set_value(true);
            }
        }
        for row in [&self.vertical, &self.horizontal, &self.both] {
            changed |= row.refresh(a);
        }
        if changed {
            self.page.relayout();
        }
        self.toggle.refresh(a, &self.page);
    }
}

impl App {
    pub fn set_separate_scroll_keys(&mut self, on: bool) {
        self.separate_chosen = on;
        self.edit(|c| {
            if on && !c.separate_scroll_keys() {
                // The one key becomes the up and down key; the sideways key is chosen next.
                c.vertical_scroll_key = c.scroll_key;
                c.scroll_key = None;
            } else if !on {
                if c.scroll_key.is_none() {
                    c.scroll_key = c.vertical_scroll_key.or(c.horizontal_scroll_key);
                }
                c.vertical_scroll_key = None;
                c.horizontal_scroll_key = None;
            }
        });
    }

    /// Opens the key list for a scroll key.
    pub fn choose_scroll_key(&mut self, role: ScrollKeyRole) {
        let cfg = self.store.config();
        let current = role.get(cfg);
        let others: HashMap<i32, String> = ScrollKeyRole::ALL
            .into_iter()
            .filter(|r| *r != role)
            .filter_map(|r| r.get(cfg).map(|k| (k, r.title().to_string())))
            .collect();
        let parent = self.window.as_ref().map(|w| w.frame);
        super::key_picker::open(parent.as_ref(), current, others, move |k| {
            act(move |a| a.edit(|c| c.set_scroll_key(role, Some(k))))
        });
    }
}

// MARK: - Sensitivity

struct SensitivityTab {
    page: Page,
    pill: Pill,
    threshold: NumberRow,
    window: NumberRow,
    idle: NumberRow,
    gain_y: NumberRow,
    invert_y: Switch,
    gain_x: NumberRow,
    invert_x: Switch,
    sideways_footer: Wrapping,
}

impl SensitivityTab {
    fn new(nb: &Panel) -> SensitivityTab {
        let page = Page::new(nb);
        let s = page.section("Auto-Mouse Layer");
        let pill = Pill::new(&s.boxed);
        s.row("Right now", &hbox!(0; &pill.panel));
        let threshold = NumberRow::new(
            &page,
            &s,
            "Movement to turn on",
            "Ball movement (sideways plus up and down, in counts) that turns on the Auto-Mouse Layer.",
            (1.0, 200.0),
            1.0,
            "counts",
            0,
            |v| act(move |a| a.edit(|c| c.activation_threshold = v.round() as i32)),
        );
        let window = NumberRow::new(
            &page,
            &s,
            "Within",
            "The movement has to come within this time. Smaller bumps are ignored.",
            (20.0, 1000.0),
            10.0,
            "ms",
            0,
            |v| act(move |a| a.edit(|c| c.activation_window_ms = v)),
        );
        let idle = NumberRow::new(
            &page,
            &s,
            "Idle timeout",
            "Turn the layer off after this long without ball movement or clicks.",
            (100.0, 3000.0),
            50.0,
            "ms",
            0,
            |v| act(move |a| a.edit(|c| c.idle_timeout_ms = v)),
        );
        page.footer(
      "Moving the ball this much within this time turns on the Auto-Mouse Layer, and the idle timeout turns it off \
       again (at once when Scroll Mode ends). Changes apply straight away: roll the ball and watch the light.",
    );

        let s = page.section("Scrolling up and down");
        let gain_y = NumberRow::new(
            &page,
            &s,
            "Speed",
            "Pixels scrolled per count of ball movement.",
            (0.25, 15.0),
            0.25,
            "px",
            2,
            |v| act(move |a| a.edit(|c| c.gain_y = v)),
        );
        let invert_y = s.switch("Reverse", |v| act(move |a| a.edit(|c| c.invert_y = v)));

        let s = page.section("Scrolling sideways");
        let gain_x = NumberRow::new(
            &page,
            &s,
            "Speed",
            "Pixels scrolled per count of ball movement.",
            (0.25, 15.0),
            0.25,
            "px",
            2,
            |v| act(move |a| a.edit(|c| c.gain_x = v)),
        );
        let invert_x = s.switch("Reverse", |v| act(move |a| a.edit(|c| c.invert_x = v)));
        let sideways_footer = page.footer("");
        SensitivityTab {
            page,
            pill,
            threshold,
            window,
            idle,
            gain_y,
            invert_y,
            gain_x,
            invert_x,
            sideways_footer,
        }
    }

    fn refresh(&self, a: &App) {
        let c: &AppConfig = a.store.config();
        let mut changed = set_pill(&self.pill, a);
        self.threshold.set(c.activation_threshold as f64);
        self.window.set(c.activation_window_ms);
        self.idle.set(c.idle_timeout_ms);
        self.gain_y.set(c.gain_y);
        self.invert_y.set(c.invert_y);
        self.gain_x.set(c.gain_x);
        self.invert_x.set(c.invert_x);
        let rolls = c.horizontal_scroll_key.is_some() && c.horizontal_key_rolling != SidewaysRolling::Sideways;
        let footer = format!(
            "Reverse off: the content follows the ball, as on a trackpad.{}",
            if rolls {
                " The sideways key scrolls with the ball's up and down movement, in the direction set on the Scroll Key tab; \
         Reverse doesn't change it."
            } else {
                ""
            }
        );
        changed |= self.sideways_footer.set(&footer);
        if changed {
            self.page.relayout();
        }
    }
}
