//! Draws the settings window, the key list and the menu bar icon to PNGs, light and dark
//! (tests/render.sh runs it):
//!   --render <out dir> --docs                the README's screenshots, made-up data only
//!   --render <out dir> <focus dump .json>    every state, with your keymap: never publish
//!
//! The app is made as usual but never started: nothing listens to the devices (except with
//! a focus dump, which lists the real ones, paused so their input goes nowhere), the
//! keyboard's port stays closed, and the settings go to the file given with --config.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use helper_core::config::{
    DeviceRef, Modifiers, ScrollButton, ScrollKeyRole, Shortcut, SidewaysRolling, KNOWN_KEYBOARDS,
};
use helper_core::keyboard_model::bazecor_layer_names;
use helper_core::keymap::{self, split_superkeys, KEYS_PER_LAYER, TRANSPARENT};
use helper_core::log::log;
use helper_core::FocusStatus;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication};
use wxdragon::prelude::*;

use crate::app::{act, App, Args};
use crate::devices::PointerDevice;
use crate::status_item::{self, Badge, Icon};
use crate::{mainq, ui};

thread_local! {
  /// The keyboard's connection as the shots show it. (The real one is paused, and says so a
  /// moment after the app is made.)
  static SHOWN_FOCUS: std::cell::RefCell<FocusStatus> =
    std::cell::RefCell::new(FocusStatus::Open("/dev/cu.usbmodem1101".into()));
}

/// One thing to do, in order; shots wait for the window to settle first. A shot `fit`s when
/// its window grows to show the whole tab instead of a scroll bar.
enum Step {
    Do(Box<dyn FnOnce(&mut App)>),
    Shot {
        name: String,
        tab: usize,
        dark: bool,
        size: (i32, i32),
        banner: bool,
        fit: bool,
    },
    Picker {
        name: String,
        dark: bool,
    },
    Icons {
        name: String,
    },
}

fn shot(name: &str, tab: usize, dark: bool, size: (i32, i32)) -> Step {
    Step::Shot {
        name: name.into(),
        tab,
        dark,
        size,
        banner: false,
        fit: false,
    }
}

/// A README shot: as wide as given, as tall as the tab (at least the height given).
fn docs_shot(name: &str, tab: usize, dark: bool, size: (i32, i32)) -> Step {
    Step::Shot {
        name: name.into(),
        tab,
        dark,
        size,
        banner: false,
        fit: true,
    }
}

fn edit(f: impl FnOnce(&mut helper_core::config::AppConfig) + 'static) -> Step {
    Step::Do(Box::new(move |a| {
        a.edit(f);
    }))
}

// The tabs, as the window numbers them.
const GENERAL: usize = 0;
const SCROLL_BUTTON: usize = 1;
const SCROLL_KEY: usize = 2;
const LAYER: usize = 3;
const SENSITIVITY: usize = 4;

/// A made-up Defy keymap: QWERTY on layer 0 and an Auto-Mouse Layer on layer 8 (clicks under
/// the left hand, the scroll key on a thumb), everything else transparent.
fn sample_keymap() -> Vec<i32> {
    let mut k = vec![TRANSPARENT; 10 * KEYS_PER_LAYER];
    let rows: [[i32; 16]; 4] = [
        // columns 0-15 of rows 0-3 (7 and 8, and 6 and 9 on row 3, aren't keys)
        [41, 30, 31, 32, 33, 34, 35, 0, 0, 36, 37, 38, 39, 45, 46, 42],
        [43, 20, 26, 8, 21, 23, 47, 0, 0, 48, 28, 24, 12, 18, 19, 49],
        [57, 4, 22, 7, 9, 10, 74, 0, 0, 77, 11, 13, 14, 15, 51, 52],
        [225, 29, 27, 6, 25, 5, 0, 0, 0, 0, 17, 16, 54, 55, 56, 229],
    ];
    let geometry = keymap::geometry();
    for (r, row) in rows.iter().enumerate() {
        for (c, &code) in row.iter().enumerate() {
            if geometry.contains_key(&(r * 16 + c)) {
                k[r * 16 + c] = code;
            }
        }
    }
    let thumbs = [
        (64, 224),
        (65, 226),
        (66, 227),
        (67, 44),
        (68, 40),
        (69, 76),
        (70, 17451),
        (71, 41),
        (79, 228),
        (78, 230),
        (77, 231),
        (76, 44),
        (75, 42),
        (74, 76),
        (73, 17451),
        (72, 43),
    ];
    for (i, code) in thumbs {
        k[i] = code;
    }
    let nav = 8 * KEYS_PER_LAYER;
    for (i, code) in [
        (33, keymap::BACK_CLICK),
        (34, keymap::MIDDLE_CLICK),
        (35, keymap::RIGHT_CLICK),
        (36, keymap::LEFT_CLICK),
        (37, keymap::FORWARD_CLICK),
        (67, 111), // F20, the scroll key
    ] {
        k[nav + i] = code;
    }
    k
}

fn device(vendor_id: i64, product_id: i64, name: &str, manufacturer: &str, transport: &str) -> PointerDevice {
    PointerDevice {
        vendor_id,
        product_id,
        name: name.into(),
        manufacturer: manufacturer.into(),
        transport: transport.into(),
        held: false,
        holder: None,
        buttons: if vendor_id == 0x047d {
            // The Slimblade: left, right and its two top buttons, which macOS ignores.
            vec![
                ScrollButton::mouse(1),
                ScrollButton::mouse(2),
                ScrollButton {
                    usage_page: 0xff00,
                    usage: 1,
                },
                ScrollButton {
                    usage_page: 0xff00,
                    usage: 2,
                },
            ]
        } else {
            (1..=5).map(ScrollButton::mouse).collect()
        },
        wheel: true,
    }
}

/// The numbers in a focus dump's value ("1 2 3").
fn nums(v: Option<&str>) -> Vec<i32> {
    v.unwrap_or("")
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// A string value from a focus dump: a flat JSON object of strings.
fn dump_value(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = &json[at..];
    let start = rest.find('"')? + 1;
    let end = start + rest[start..].find('"')?;
    Some(rest[start..end].to_string())
}

/// Runs the renderer: makes the app, then the shots, then quits.
pub fn run(out: PathBuf, source: Option<PathBuf>, config: Option<PathBuf>) {
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("can't make {}: {e}", out.display());
        std::process::exit(1);
    }
    let docs = source.is_none();
    let args = Args {
        config,
        login: false,
        show_settings: false,
        after_grant: false,
    };
    let mut app = App::new(args, false);
    // The keyboard's port stays closed (nothing is sent to a keyboard).
    app.link.set_paused(true, "drawing screenshots");
    app.permissions.input_monitoring = true;
    app.permissions.accessibility = true;
    app.focus_status = FocusStatus::Open("/dev/cu.usbmodem1101".into());
    app.login_status = "On (login item)".into();
    let mut steps: Vec<Step> = Vec::new();
    match &source {
        None => {
            app.keyboard.set_data(
                sample_keymap(),
                Vec::new(),
                [
                    "Base",
                    "Symbols",
                    "Numbers",
                    "Navigation",
                    "Media",
                    "",
                    "",
                    "",
                    "Mouse",
                    "",
                ]
                .map(String::from)
                .to_vec(),
            );
            app.devices.show_sample(
                vec![
                    device(0x047d, 0x2041, "Kensington Slimblade Trackball", "Kensington", "USB"),
                    device(0x046d, 0xb034, "MX Master 3S", "Logitech", "Bluetooth Low Energy"),
                    device(0x056e, 0x010c, "HUGE TrackBall", "ELECOM", "USB"),
                ],
                HashSet::from([DeviceRef::key_for(0x047d, 0x2041)]),
            );
            app.devices.opened = true; // as if listening, so the status counts the sample devices
        }
        Some(dump) => {
            let json = std::fs::read_to_string(dump).unwrap_or_else(|e| {
                eprintln!("can't read {}: {e}", dump.display());
                std::process::exit(1);
            });
            let keymap = nums(dump_value(&json, "keymap.custom").as_deref());
            let superkeys = split_superkeys(&nums(dump_value(&json, "superkeys.map").as_deref()));
            app.keyboard.set_data(keymap, superkeys, bazecor_layer_names());
            app.keyboard.set_pending(8, 68, Some(keymap::MIDDLE_CLICK));
        }
    }
    App::install(app);
    if !docs {
        // Lists the real devices. Their input must not reach this engine: it would scroll and
        // hold the pointer alongside the real helper.
        act(|a| {
            a.set_user_paused(true);
            a.start_devices_only();
        });
    }

    steps.push(edit(|c| {
        c.pause_shortcut = Some(Shortcut {
            key: 35,
            modifiers: Modifiers::CONTROL | Modifiers::OPTION,
        })
    }));
    if docs {
        // The README's screenshots (docs/screenshots): one per tab, light and dark, then the icon.
        for dark in [false, true] {
            let sfx = if dark { "-dark" } else { "" };
            steps.push(docs_shot(
                &format!("scroll-button{sfx}"),
                SCROLL_BUTTON,
                dark,
                (760, 400),
            ));
            steps.push(docs_shot(&format!("scroll-key{sfx}"), SCROLL_KEY, dark, (760, 400)));
            steps.push(docs_shot(&format!("sensitivity{sfx}"), SENSITIVITY, dark, (760, 400)));
            steps.push(shot(&format!("auto-mouse-layer{sfx}"), LAYER, dark, (900, 645)));
        }
        steps.push(Step::Icons {
            name: "menu-bar-icons".into(),
        });
        // A ZSA Voyager, connected: its Auto-Mouse Layer tab (no keymap to show).
        steps.push(edit(|c| {
            if let Some(i) = KNOWN_KEYBOARDS.iter().position(|k| k.name == "ZSA Voyager") {
                c.set_known_keyboard(i);
            }
            c.auto_mouse_layer = 3;
            c.drag_scroll_layers = vec![4];
        }));
        steps.push(Step::Do(Box::new(|a| {
            a.keyboard.forget("", false);
            a.focus_status = FocusStatus::Open("ZSA Voyager".into());
        })));
        for dark in [false, true] {
            let sfx = if dark { "-dark" } else { "" };
            // The tab scrolls, so docs_shot can't measure it: as tall as it is.
            steps.push(shot(&format!("zsa-auto-mouse-layer{sfx}"), LAYER, dark, (760, 640)));
        }
    } else {
        steps.push(shot("1-general", GENERAL, false, (760, 760)));
        steps.push(edit(|c| c.devices.push(DeviceRef::new(0x046d, 0xb042, "MX Master 4"))));
        steps.push(shot("3-scroll-button", SCROLL_BUTTON, false, (760, 1000)));
        steps.push(shot("2-scroll-key", SCROLL_KEY, false, (820, 900)));
        steps.push(shot("4-sensitivity", SENSITIVITY, false, (760, 1050)));
        steps.push(shot("5-layer", LAYER, false, (820, 760)));
        steps.push(shot("5-layer-big-dark", LAYER, true, (1300, 1000)));
        steps.push(Step::Shot {
            name: "6-permissions".into(),
            tab: GENERAL,
            dark: false,
            size: (760, 760),
            banner: true,
            fit: false,
        });
        steps.push(Step::Do(Box::new(|a| a.paused_by = Some("Bazecor".into()))));
        steps.push(shot("7-bazecor", SCROLL_BUTTON, false, (760, 1000)));
        steps.push(shot("7-bazecor-dark", SCROLL_KEY, true, (820, 1000)));
        steps.push(Step::Do(Box::new(|a| a.paused_by = None)));
        steps.push(edit(|c| {
            c.same_tap_timing = false;
            c.key_tap.max_ms = 320.0;
        }));
        // Separate scroll keys (the settings go to the temporary file render.sh passes).
        steps.push(edit(|c| {
            c.set_scroll_key(ScrollKeyRole::Vertical, Some(90));
            c.set_scroll_key(ScrollKeyRole::Horizontal, Some(80));
            c.horizontal_key_rolling = SidewaysRolling::UpMovesLeft;
        }));
        steps.push(shot("2b-scroll-key-separate", SCROLL_KEY, true, (820, 1000)));
        steps.push(shot("4b-sensitivity-dark", SENSITIVITY, true, (760, 1050)));
        // A scroll key changed while the Defy still sends the old one. (The app follows the
        // change itself: with the keymap loaded, nothing is sent.)
        steps.push(edit(|c| c.set_scroll_key(ScrollKeyRole::Vertical, Some(79))));
        steps.push(shot("10-scroll-key-changed", SCROLL_KEY, false, (820, 1000)));
        steps.push(shot("10b-layer-changed", LAYER, true, (900, 1000)));
        steps.push(Step::Do(Box::new(|a| a.discard_keyboard_edits())));
        steps.push(Step::Do(Box::new(|_| {
            SHOWN_FOCUS.with(|f| *f.borrow_mut() = FocusStatus::NotFound)
        })));
        steps.push(shot("11-no-keyboard", GENERAL, false, (760, 560)));
        steps.push(shot("11b-no-keyboard-dark", GENERAL, true, (760, 560)));
        steps.push(Step::Picker {
            name: "8-key-picker".into(),
            dark: false,
        });
        steps.push(Step::Picker {
            name: "8-key-picker-dark".into(),
            dark: true,
        });
        steps.push(Step::Icons {
            name: "9-menu-bar-icons".into(),
        });
        // A ZSA keyboard: no keymap to show, the layer counted from 0, its Drag Scroll layers.
        steps.push(edit(|c| {
            if let Some(i) = KNOWN_KEYBOARDS.iter().position(|k| k.name == "ZSA Voyager") {
                c.set_known_keyboard(i);
            }
            c.auto_mouse_layer = 3;
            c.drag_scroll_layers = vec![4];
        }));
        steps.push(Step::Do(Box::new(|a| a.keyboard.forget("", false))));
        steps.push(shot("12-zsa-layer", LAYER, false, (820, 1000)));
        steps.push(shot("12b-zsa-layer-dark", LAYER, true, (820, 1000)));
        // Drag Scroll layers that can't work: the Auto-Mouse Layer, and one below it.
        steps.push(edit(|c| c.drag_scroll_layers = vec![2, 3, 4]));
        steps.push(shot("12c-zsa-layer-warnings", LAYER, false, (820, 1000)));
    }
    steps.reverse();
    next(steps, out);
}

/// Light or dark, for every window drawn from now on.
fn set_appearance(dark: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: the appearance names are AppKit constants.
    let name = unsafe {
        if dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    };
    let appearance = NSAppearance::appearanceNamed(name);
    NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
}

/// How long a window gets to lay itself out before it's drawn.
const SETTLE: Duration = Duration::from_millis(800);

fn next(mut steps: Vec<Step>, out: PathBuf) {
    let Some(step) = steps.pop() else {
        mainq::defer(App::quit);
        return;
    };
    match step {
        Step::Do(f) => {
            act(f);
            mainq::defer(move || next(steps, out));
        }
        Step::Shot {
            name,
            tab,
            dark,
            size,
            banner,
            fit,
        } => {
            act(move |a| {
                a.permissions.input_monitoring = !banner;
                a.focus_status = SHOWN_FOCUS.with(|f| f.borrow().clone());
                // A new window for each shot, so its colours are the appearance's.
                if let Some(w) = a.window.take() {
                    w.frame.destroy();
                }
                set_appearance(dark);
                a.show_settings_quietly();
                if let Some(w) = &a.window {
                    w.frame.set_client_size(Size::new(size.0, size.1));
                    w.select_tab(tab);
                }
                a.tab_changed();
                stay_inactive();
            });
            mainq::after(SETTLE, move || {
                // Grow the window to show the whole tab, then give it time to lay itself out again.
                let grown = fit
                    && crate::app::with(|a| {
                        let Some(w) = &a.window else { return false };
                        let more = w.overflow();
                        if more > 0 {
                            let s = w.frame.get_client_size();
                            w.frame.set_client_size(Size::new(s.width, s.height + more + 2));
                        }
                        more > 0
                    })
                    .unwrap_or(false);
                mainq::after(if grown { SETTLE } else { Duration::ZERO }, move || {
                    when_inactive(
                        Box::new(move || {
                            act(move |a| {
                                if let Some(w) = &a.window {
                                    let path = out.join(format!("{name}.png"));
                                    if ui::snapshot(&w.frame, &path) {
                                        println!("wrote {name}.png");
                                    } else {
                                        eprintln!("couldn't draw {name}.png");
                                    }
                                }
                                mainq::defer(move || next(steps, out));
                            })
                        }),
                        INACTIVE_TRIES,
                    )
                })
            });
        }
        Step::Picker { name, dark } => {
            set_appearance(dark);
            stay_inactive();
            ui::key_picker::open(
                None,
                Some(90),
                HashMap::from([(80, "Sideways key".to_string())]),
                |_| {},
            );
            if let Some(f) = ui::key_picker::frame() {
                keep_away(&f);
            }
            mainq::after(SETTLE, move || {
                when_inactive(
                    Box::new(move || {
                        let path = out.join(format!("{name}.png"));
                        if ui::key_picker::snapshot(&path) {
                            println!("wrote {name}.png");
                        } else {
                            eprintln!("couldn't draw {name}.png");
                        }
                        ui::key_picker::close();
                        mainq::defer(move || next(steps, out));
                    }),
                    INACTIVE_TRIES,
                )
            });
        }
        Step::Icons { name } => {
            for dark in [false, true] {
                let path = out.join(format!("{name}{}.png", if dark { "-dark" } else { "" }));
                if draw_icons(dark, &path) {
                    println!("wrote {}", path.file_name().unwrap_or_default().to_string_lossy());
                } else {
                    eprintln!("couldn't draw {}", path.display());
                }
            }
            mainq::defer(move || next(steps, out));
        }
    }
}

impl App {
    /// The settings window, made and refreshed but not brought to the front (the renderer
    /// shouldn't take the focus from the app you're using).
    pub fn show_settings_quietly(&mut self) {
        if self.window.is_none() {
            let w = ui::SettingsWindow::new();
            keep_away(&w.frame);
            self.window = Some(w);
        }
        let mut w = self.window.take().expect("just made");
        w.refresh(self);
        w.frame.show(true);
        self.window = Some(w);
    }
}

/// The shots show inactive windows, with grey controls. Started from a terminal, the renderer
/// sometimes becomes the active app anyway (even a moment after it starts), and its controls
/// would take the accent colour; so it steps back before each shot.
fn stay_inactive() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).deactivate();
    }
}

/// How many times [`when_inactive`] steps back before drawing anyway.
const INACTIVE_TRIES: u32 = 10;

/// Runs `f` once the app isn't the active one, stepping back and waiting a SETTLE each time
/// it still is (macOS takes a moment to deactivate it).
fn when_inactive(f: Box<dyn FnOnce()>, tries: u32) {
    let active = MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).isActive());
    if active && tries > 0 {
        stay_inactive();
        mainq::after(SETTLE, move || when_inactive(f, tries - 1));
    } else {
        f();
    }
}

/// Keeps a window the renderer draws off screen and away from window managers: a tiling one
/// would move it on screen and resize it to fit its layout. A borderless window isn't a
/// standard window, which is all they arrange. (The shots leave out the title bar anyway.)
fn keep_away(w: &impl WxWidget) {
    let view = w.get_handle() as *mut AnyObject;
    if view.is_null() {
        return;
    }
    // SAFETY: a wx window's handle is its NSView; these are NSWindow setters, on the main thread.
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return;
        }
        let content: objc2_foundation::NSRect = msg_send![window, contentRectForFrameRect: {
            let f: objc2_foundation::NSRect = msg_send![window, frame];
            f
        }];
        let _: () = msg_send![window, setStyleMask: 0usize]; // NSWindowStyleMaskBorderless
                                                             // Transient and IgnoresCycle: not in Mission Control or the window cycle.
        let _: () = msg_send![window, setCollectionBehavior: (1usize << 3) | (1usize << 6)];
        let at = objc2_foundation::NSRect::new(objc2_foundation::NSPoint::new(-20000.0, -20000.0), content.size);
        let _: () = msg_send![window, setFrame: at, display: false];
    }
}

/// The menu bar icon in each state, on a light or a dark bar, drawn at 4x.
fn draw_icons(dark: bool, path: &std::path::Path) -> bool {
    let states: [(&str, Icon); 6] = [
        (
            "normal",
            Icon {
                active: false,
                dimmed: false,
                badge: None,
            },
        ),
        (
            "active",
            Icon {
                active: true,
                dimmed: false,
                badge: None,
            },
        ),
        (
            "paused",
            Icon {
                active: false,
                dimmed: true,
                badge: Some(Badge::Paused),
            },
        ),
        (
            "Bazecor",
            Icon {
                active: false,
                dimmed: true,
                badge: Some(Badge::PausedBy),
            },
        ),
        (
            "warning",
            Icon {
                active: false,
                dimmed: true,
                badge: Some(Badge::Warning),
            },
        ),
        (
            "no keyboard",
            Icon {
                active: false,
                dimmed: true,
                badge: Some(Badge::NoKeyboard),
            },
        ),
    ];
    let (w, h, scale) = (400.0f64, 70.0f64, 4.0f64);
    set_appearance(dark);
    // Outside a view, colours such as labelColor resolve against the current appearance,
    // which is light unless set.
    // SAFETY: the appearance names are AppKit constants; setCurrentAppearance takes any.
    unsafe {
        let name = if dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        };
        let appearance = NSAppearance::appearanceNamed(name);
        let _: () = msg_send![objc2::class!(NSAppearance), setCurrentAppearance: appearance.as_deref()];
    }
    // SAFETY: plain AppKit drawing into a bitmap made here, on the main thread.
    unsafe {
        let alloc: Allocated<AnyObject> = msg_send![objc2::class!(NSBitmapImageRep), alloc];
        let rgb = objc2_foundation::NSString::from_str("NSDeviceRGBColorSpace");
        let rep: Option<Retained<AnyObject>> = msg_send![alloc,
      initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
      pixelsWide: (w * scale) as isize,
      pixelsHigh: (h * scale) as isize,
      bitsPerSample: 8isize,
      samplesPerPixel: 4isize,
      hasAlpha: true,
      isPlanar: false,
      colorSpaceName: &*rgb,
      bytesPerRow: 0isize,
      bitsPerPixel: 0isize];
        let Some(rep) = rep else { return false };
        let _: () = msg_send![&*rep, setSize: objc2_foundation::NSSize::new(w, h)];
        let ctx: Option<Retained<AnyObject>> =
            msg_send![objc2::class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*rep];
        let Some(ctx) = ctx else { return false };
        let _: () = msg_send![objc2::class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![objc2::class!(NSGraphicsContext), setCurrentContext: &*ctx];

        let bg: Retained<AnyObject> =
            msg_send![objc2::class!(NSColor), colorWithWhite: if dark { 0.12f64 } else { 0.9f64 }, alpha: 1.0f64];
        let _: () = msg_send![&*bg, setFill];
        let all = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(0.0, 0.0),
            objc2_foundation::NSSize::new(w, h),
        );
        let _: () = msg_send![objc2::class!(NSBezierPath), fillRect: all];

        let ink: Retained<AnyObject> =
            msg_send![objc2::class!(NSColor), colorWithWhite: if dark { 1.0f64 } else { 0.0f64 }, alpha: 1.0f64];
        let font: Retained<AnyObject> = msg_send![objc2::class!(NSFont), systemFontOfSize: 9.0f64];
        let keys = [
            objc2_foundation::NSString::from_str("NSFont"),
            objc2_foundation::NSString::from_str("NSColor"),
        ];
        let attrs = objc2_foundation::NSDictionary::<objc2_foundation::NSString, AnyObject>::from_slices(
            &[&*keys[0], &*keys[1]],
            &[&*font, &*ink],
        );
        let column = (w - 24.0) / states.len() as f64;
        for (i, (label, icon)) in states.iter().enumerate() {
            let cx = 12.0 + column * (i as f64 + 0.5);
            let image = status_item::image(*icon, "");
            let template: bool = msg_send![&*image, isTemplate];
            let dst = objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(cx - 9.0, 30.0),
                objc2_foundation::NSSize::new(18.0, 18.0),
            );
            let to_draw: Retained<objc2_app_kit::NSImage> = if template {
                // A template image is drawn in the menu bar's colour.
                let tinted: Retained<objc2_app_kit::NSImage> = msg_send![&*image, copy];
                let _: () = msg_send![&*tinted, setTemplate: false];
                let _: () = msg_send![&*tinted, lockFocus];
                let _: () = msg_send![&*ink, set];
                let r = objc2_foundation::NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), tinted.size());
                let _: () = msg_send![objc2::class!(NSBezierPath), fillRect: r];
                let _: () = msg_send![&*tinted, drawInRect: r, fromRect: objc2_foundation::NSRect::ZERO, operation: 9usize /* destinationIn */, fraction: 1.0f64];
                let _: () = msg_send![&*tinted, unlockFocus];
                tinted
            } else {
                image
            };
            let _: () = msg_send![&*to_draw, drawInRect: dst, fromRect: objc2_foundation::NSRect::ZERO, operation: 2usize /* sourceOver */, fraction: 1.0f64];
            let text = objc2_foundation::NSString::from_str(label);
            let size: objc2_foundation::NSSize = msg_send![&*text, sizeWithAttributes: &*attrs];
            let at = objc2_foundation::NSPoint::new(cx - size.width / 2.0, 12.0);
            let _: () = msg_send![&*text, drawAtPoint: at, withAttributes: &*attrs];
        }
        let _: () = msg_send![objc2::class!(NSGraphicsContext), restoreGraphicsState];
        let props = objc2_foundation::NSDictionary::<objc2_foundation::NSString, AnyObject>::new();
        let data: Option<Retained<objc2_foundation::NSData>> =
            msg_send![&*rep, representationUsingType: 4usize, properties: &*props];
        let Some(data) = data else { return false };
        let ok = std::fs::write(path, data.to_vec()).is_ok();
        if !ok {
            log(&format!("render: can't write {}", path.display()));
        }
        ok
    }
}
