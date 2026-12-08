<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.svg">
    <img alt="Auto-Mouse Helper: Auto-Mouse Layer and Drag Scroll with any trackball, for the Dygma Defy and the ZSA Voyager, no Navigator needed" src="docs/banner-light.svg" width="840">
  </picture>
</h1>

[![Latest release](https://img.shields.io/github/v/release/harnoldcodes/auto-mouse-helper?style=flat-square)](https://github.com/harnoldcodes/auto-mouse-helper/releases)
[![MIT Licensed](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=flat-square)](LICENSE)

A macOS menu bar app that gives a **Dygma Defy** or a **ZSA Voyager** the ZSA Navigator's **Auto-Mouse Layer** and **Drag Scroll**, with any trackball or mouse. Moving the ball turns on the keyboard's Auto-Mouse Layer, so mouse clicks and scroll keys sit under your other hand, and the idle timeout turns it off once the ball rests. Hold a trackball button or a scroll key for **Drag Scroll**, or tap one for **Toggle Scroll**: either way the ball scrolls smoothly in any direction.

**A Voyager doesn't need the Navigator.** Its auto-mouse comes with the Navigator attachment; this app brings it to any third-party trackball instead, such as a Kensington Slimblade or Expert Mouse, an Elecom, a Ploopy or a Sanwa. With a Navigator as well, both balls bring up the same layer, and one Drag Scroll key scrolls both.

## Requirements

- macOS 13 (Ventura) or later, on Apple silicon or Intel.
- One of these keyboards, connected to the Mac by USB:
  - **Dygma Defy**: wired, or wireless in RF mode with its Neuron plugged in.
  - **ZSA Voyager**, with or without a Navigator, running firmware built by Oryx (any layout you compile there). Keymapp can stay open. The **ZSA Moonlander** speaks the same protocol and should work too, but hasn't been tested.
- Any trackball or mouse. The default scroll button is the Kensington Slimblade's top-right one.

> [!IMPORTANT]
> The app turns the Auto-Mouse Layer on and off through the keyboard's own USB connection: Dygma's Focus API on the Defy's serial port, or Oryx's raw HID protocol (the one Keymapp uses) on a ZSA keyboard. A Defy on Bluetooth has no such connection, so its layer doesn't switch; Drag Scroll and Toggle Scroll with a trackball button still work.

## Installation

```sh
brew tap harnoldcodes/auto-mouse-helper https://github.com/harnoldcodes/auto-mouse-helper
brew trust harnoldcodes/auto-mouse-helper
brew install --cask auto-mouse-helper
```

Upgrading from 0.1.x, which had another name? See the [1.0.0 release notes](https://github.com/harnoldcodes/auto-mouse-helper/releases/tag/v1.0.0).

### From source

```sh
git clone https://github.com/harnoldcodes/auto-mouse-helper.git
cd auto-mouse-helper
./install.sh             # build, install and open a dev build
./install.sh --release   # put the Homebrew release back
./uninstall.sh           # remove it; --purge also deletes the settings, certificate, log and permissions
```

- Needs Apple's Command Line Tools (`xcode-select --install`), Rust (`brew install rust`, or [rustup](https://rustup.rs)) and CMake (`brew install cmake`). The first build also downloads and builds wxWidgets, which takes a few minutes.
- A dev build's version names its commit, such as `1.0.0-dev+dcbd184` (`.dirty` with uncommitted changes). The menu and the General tab mark it.
- With the Homebrew release installed, the dev build takes its place in `/Applications`, so there's one copy and your permissions carry over. Otherwise it goes in `~/Applications`.
- It's signed with a certificate made on your Mac the first time, kept in `~/.local/state/auto-mouse-helper/`, so later builds keep their permissions.

### Permissions

The app asks on its first start, and its window shows what's missing. Under **System Settings › Privacy & Security**, switch on **Auto-Mouse Helper** in:

- **Input Monitoring**, to read the trackball. The app restarts itself when you switch it on.
- **Accessibility**, for Drag Scroll and Toggle Scroll, to hold the pointer still and to catch the scroll keys.

macOS ties both to the app's certificate, so updates keep them. If they stop working after a reinstall, remove the app from both lists with **−** and switch it on again when it reappears.

## Configuration

Settings live in the app's window (menu bar icon › **Settings…**, tabs ⌘1 to ⌘5) and in `~/.config/auto-mouse-helper/config.json5`. The two stay in step: a change in either shows up in the other within a moment.

- **The keyboard** is chosen on the General tab: a Dygma Defy, a ZSA Voyager or a ZSA Moonlander.
- **Defaults:** the Slimblade's top-right button and F20 are the scroll button and scroll key, and layer 8 (Bazecor's *Layer 9*) is the Auto-Mouse Layer, with a 400 ms idle timeout.
- **The file** is [JSON5](https://json5.org): JSON with comments and trailing commas. [config.example.json5](config.example.json5) lists every setting with its default and what it does. The app rewrites the file in that form, so your own comments aren't kept.
- **Mistakes:** a setting that can't be used keeps its default, and the window says why. A file that isn't valid JSON5 is left alone until it's fixed. To check a file without the app:

  ```sh
  "/Applications/Auto-Mouse Helper.app/Contents/MacOS/auto-mouse-helper" --check-config [path]
  ```

- **Other Dygma keyboards** may work with `keyboard.productIds` (the Raise 2 is `[33, 35]`). Only the Defy is tested.

## Quick start

1. Open the app and switch on both permissions. On the General tab, choose your keyboard.
2. In **Scroll Button**, tick your trackball; its dot lights up while it moves. Click **Learn…** and press the button to use for Drag Scroll and Toggle Scroll. Use one macOS ignores: an ordinary button stops clicking on that trackball. Under **In Scroll Mode**, choose what its other buttons click while you scroll (left and right as back and forward, say), and a shortcut for each notch of its wheel up or down (a window manager's previous and next workspace, say): click the wheel's button and press the shortcut.

   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/scroll-button-dark.png">
     <img src="docs/screenshots/scroll-button.png" alt="The Scroll Button tab, with a Kensington Slimblade ticked, its top-right button as the scroll button, and what its buttons and wheel do in Scroll Mode" width="640">
   </picture>

3. In **Scroll Key**, pick the key for Drag Scroll and Toggle Scroll (F20 by default). **Choose…** it from every key, or **Record…** one; F13 to F20 type nothing on a Mac, so they make the best scroll keys. There can be separate keys for up and down and for sideways.

   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/scroll-key-dark.png">
     <img src="docs/screenshots/scroll-key.png" alt="The Scroll Key tab, with F20 as the scroll key" width="640">
   </picture>

4. Set up the Auto-Mouse Layer on your keyboard:
   - **Dygma Defy:** in **Auto-Mouse Layer**, click keys on the drawing to put mouse clicks (left, right, middle, back, forward) and the scroll key on the Auto-Mouse Layer, then **Write to Keyboard**. The whole keymap is backed up first. Keep Bazecor closed: only one app can talk to the keyboard at a time. To Drag Scroll without moving the ball first, put the scroll key on a base layer in Bazecor as well.

   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/auto-mouse-layer-dark.png">
     <img src="docs/screenshots/auto-mouse-layer.png" alt="The Auto-Mouse Layer tab, showing a Defy keymap with mouse clicks on the left half and the scroll key on a thumb key" width="760">
   </picture>

   - **ZSA Voyager:** build the Auto-Mouse Layer in Oryx, with the mouse clicks on it, and flash the layout. Then type its number in **Auto-Mouse Layer**, counting from 0 as the keyboard does (the base layer is 0). With a Navigator, use the auto-mouse layer it already has, so either ball brings up the same keys. For Drag Scroll from the keyboard, put a key on the Auto-Mouse Layer that holds a higher layer on, and list that layer under **Drag Scroll layers**: while you hold the key, the trackball scrolls. With a Navigator, list the layers Oryx makes it scroll on, and one key scrolls both balls.

   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/zsa-auto-mouse-layer-dark.png">
     <img src="docs/screenshots/zsa-auto-mouse-layer.png" alt="The Auto-Mouse Layer tab for a ZSA Voyager: layer 3 is the Auto-Mouse Layer, layer 4 a Drag Scroll layer, and the steps for using the two" width="640">
   </picture>

5. Move the ball. The keyboard turns on the Auto-Mouse Layer and the ring in the menu bar icon fills green. Hold the scroll button or the scroll key and roll for Drag Scroll; tap it for Toggle Scroll.
6. If the layer turns on too eagerly or too late, tune it in **Sensitivity**: how much ball movement, and how quickly, turns it on, the idle timeout, and the scroll speed and direction. *Right now* shows the layer going on and off as you roll.

   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/sensitivity-dark.png">
     <img src="docs/screenshots/sensitivity.png" alt="The Sensitivity tab, with sliders for the Auto-Mouse Layer and for scrolling" width="640">
   </picture>

On a Defy, if you change the scroll key later, every key that sent the old one is changed to match, and the window asks you to **Write to Keyboard** or **Discard**.

## What it does

| Do this | What happens |
|---|---|
| Move the ball | The keyboard turns on the **Auto-Mouse Layer** |
| Let the ball rest | The **idle timeout** turns the layer off |
| Hold a scroll button or key, and roll | **Drag Scroll**: Scroll Mode until you let go. The pointer stays put and the ball scrolls |
| Tap a scroll button or key | **Toggle Scroll**: Scroll Mode, and the layer, stay on until the next press |
| Click a trackball button in Scroll Mode | It clicks what **In Scroll Mode** says for that trackball |
| Turn a trackball's wheel in Scroll Mode | Each notch sends its shortcut, if it has one, instead of scrolling |
| Hold a key that turns on a Drag Scroll layer (ZSA) | **Drag Scroll** until you let go |
| Hold a mouse button | The layer stays on, so drags aren't cut short |
| Open Bazecor (Defy) | The app lets go of the keyboard until Bazecor quits |

### The menu bar icon

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/menu-bar-icons-dark.png">
  <img src="docs/screenshots/menu-bar-icons.png" alt="The menu bar icon in each state: normal, active, paused, Bazecor, warning and no keyboard" width="400">
</picture>

| Icon | Means |
|---|---|
| normal | Running, with the Auto-Mouse Layer off |
| active | The Auto-Mouse Layer is on |
| paused | Paused from the menu or the pause shortcut |
| Bazecor | Bazecor is open, so the app has let go of the Defy |
| warning | A permission is missing, or another app has the trackball to itself; the window says which |
| no keyboard | The chosen keyboard isn't on USB. It's picked up within a second of plugging it in |

## Troubleshooting

- **The log:** **Show Log** in the menu opens `~/Library/Logs/auto-mouse-helper.log`. **Detailed log** adds every layer change and button press.
- **The layer doesn't turn on:** the General tab shows whether the app has the keyboard. A Defy has to be on USB, not Bluetooth, with Bazecor closed. A ZSA keyboard needs firmware built by Oryx, which includes the connection the app uses; firmware built from QMK on its own doesn't.
- **A Voyager's Drag Scroll layer does nothing:** it needs a higher number than the Auto-Mouse Layer. The keyboard uses the highest layer that's on, so holding a lower one from the Auto-Mouse Layer changes nothing. The Auto-Mouse Layer tab warns about it.
- **Another app has the trackball to itself:** key remappers such as kanata (used by Mantle) and Karabiner-Elements take over every device they're set to remap, and then no other app can read it. Set yours to leave the trackball alone, or quit it. The helper picks the trackball up as soon as it's let go. A remapper that takes only the Defy doesn't get in the way.
- **The pointer doesn't move:** Toggle Scroll is on (the icon stays green). Press a scroll button or key once.
- **Bazecor can't find the keyboard:** the app lets go of it when Bazecor opens. For another app that needs it, add that app's bundle ID to `keyboard.pauseWhileRunning`, or pause the helper.
- **Talking to the keyboard by hand:** `tools/focus.py layer.state` sends a Focus command. Pause the helper first.

## Architecture

- **The app** is Rust (1.0 is a port of the Swift 0.1 releases): `crates/core` holds the settings, key tables and keymap decoding (no UI, no macOS calls), `crates/macos` wraps the macOS APIs, and `crates/app` is the menu bar app, with its settings window drawn by [wxDragon](https://github.com/AllenDang/wxDragon) (wxWidgets, native AppKit controls).
- **The trackball** is read directly (IOKit HID), so the app sees movement before macOS turns it into pointer motion, and buttons macOS ignores.
- **The Auto-Mouse Layer** on a Defy turns on and off with `layer.activate` and `layer.deactivate` over Dygma's Focus API ([command reference](https://github.com/Dygmalab/Bazecor/blob/development/FOCUS_API.md)), on the USB serial port Bazecor also uses. The layer editor uses `keymap.custom`. Bazecor can also send Focus commands over Bluetooth, in HID reports, which it calls experimental; this app doesn't yet.
- **On a ZSA keyboard** the app pairs over the raw HID interface of Oryx's firmware ([the `oryx` module](https://github.com/zsa/qmk_modules)), which Keymapp and Oryx's live training share. That protocol can only move the keyboard to a layer, turning the others off, so the app remembers the layer the keyboard was on and moves it back at idle. The keyboard reports each layer change and key press, which is how Drag Scroll layers and keys held on the layer work.
- **Scroll Mode** detaches the pointer from the ball and sends pixel scroll events with trackpad-style phases, so apps scroll smoothly in both directions at once.
- **The scroll keys** are caught by an event tap, so they never reach apps. Modifier keys can't be scroll keys.
- **Clicks and wheel turns** are traced to the trackball that made them, by the HID service macOS records as each event's sender, so other mice and the keyboard's mouse keys are left alone. In Scroll Mode the event tap changes a click into another button's, or swallows a wheel notch and posts its shortcut. Buttons macOS ignores, like the Slimblade's top ones, make no click to change, so the app posts one.
- **Starting at login** uses a login item, or a LaunchAgent if macOS refuses one.

## Testing

```sh
tests/run.sh [focus-dump.json]   # settings and keymap tests
tools/screenshots.sh --check     # the README's screenshots match what the code draws
./install.sh --build-only        # signed app in ./build, nothing installed
```

- `tests/run.sh` runs `cargo test` for every crate: the settings file, the keymap decoding and the Focus connection (against a pseudo-terminal). Given a Defy's `keymap.custom` and `superkeys.map` as JSON, it also checks that every key on that keyboard decodes.
- `tools/screenshots.sh` redraws the screenshots, light and dark, from a made-up keymap, layer names and devices.

## Releasing

1. Bump the version in `crates/app/Info.plist` and `Cargo.toml`, update this README, run `tools/screenshots.sh`, and commit.
2. Tag `vX.Y.Z` and push the tag.
3. Run `tools/release.sh vX.Y.Z [notes.md]`. It builds and signs the app from the tag (for Intel too, so Rust needs `rustup target add x86_64-apple-darwin`; Homebrew's Rust can't, so with it, `brew install rustup` as well, and `release.sh` uses that), publishes the GitHub release and updates the cask. Then commit and push the cask.

`release.sh` refuses a tag whose screenshots aren't what its code draws, or whose README hasn't changed since the last release (`--readme-unchanged` if nothing in it needed to).

## License

MIT; see [LICENSE](LICENSE). Not affiliated with Dygma, ZSA, Kensington or any other maker named here.
