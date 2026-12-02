# Color Picker

A menubar color picker built with [Rune](https://github.com/anomalyco/rune). It lives in the
tray/menu bar, opens from a global shortcut or a compositor key binding, and picks colors from
anywhere on screen.

- Saturation/value square, hue bar, and an editable hex field
- Copy HEX, RGB, or HSL with one click
- Screen eyedropper with a live magnifier loupe
- Follows the system light/dark theme
- Single instance: later launches drive the running app over a Unix socket

## Requirements

- Rust 1.99.1 (the toolchain Rune's `dev` branch pins)
- A Vulkan, Metal, or Direct3D 12 capable GPU (Mesa's software Vulkan works for headless snapshots)
- For screen picking on Linux: `grim` (Wayland/wlroots), `spectacle` (KDE), or ImageMagick's
  `import` (X11)
- Optional: a StatusNotifier host for the tray icon (waybar, KDE's tray, GNOME's AppIndicator
  extension)

```sh
rustup toolchain install 1.99.1
```

## Build and run

```sh
cargo run --release
```

The app starts in the menu bar/tray with no window. Open the picker with **Ctrl+Alt+C**
(**⌃⌥C** — Control+Option+C — on macOS), or click the tray icon.

On Wayland, the GlobalShortcuts portal only accepts an app with a desktop entry. Install the
bundled one, pointing its `Exec` at the binary you run:

```sh
mkdir -p ~/.local/share/applications
sed "s|^Exec=.*|Exec=$PWD/target/debug/color-picker --toggle|" \
  packaging/dev.mich.color-picker.desktop \
  > ~/.local/share/applications/dev.mich.color-picker.desktop
```

Restart the app after installing it. The portal may still ask once for permission.

```sh
color-picker --toggle   # show/hide the panel in the running instance
color-picker --open     # show the panel
color-picker --pick     # start the screen eyedropper
```

`--toggle` etc. talk to the already-running instance over `$XDG_RUNTIME_DIR/color-picker.sock`, so
they are cheap to bind to a compositor shortcut. That is the reliable trigger on Wayland:

```lua
-- Hyprland 0.57+ (Lua). Use the absolute path to the binary you run.
hl.bind("CTRL + ALT + C", hl.dsp.exec_cmd("/home/mich/projects/color-picker/target/debug/color-picker --toggle"))
```

Hyprland's GlobalShortcuts portal registers the app's action but **ignores its preferred chord**, so
the built-in shortcut will not fire there until you bind it. While the app is running,
`hyprctl globalshortcuts` lists the action:

```
dev.mich.color-picker:open-color-picker -> Open the color picker
```

You can bind that action instead of `exec`:

```lua
hl.bind("CTRL + ALT + C", hl.dsp.global("dev.mich.color-picker:open-color-picker"))
```

KDE's portal dialog lets you choose the chord; on X11, Windows and macOS the native shortcut works
directly.

## Screen picking

Press **Pick from screen**. The panel hides, the screen is captured, and a full-screen overlay
appears with a crosshair, a magnifier, and the hex value under the pointer. Click to take the color,
or click **Cancel** to go back. The panel itself closes with **Escape** or a click outside.

On macOS the first capture asks for Screen Recording permission. On Wayland the capture tool must
support your compositor (`grim` on wlroots/Hyprland, `spectacle` on KDE). If nothing is available the
panel says so instead of failing silently. This version captures the primary display.

## Keyboard

The panel asks for the keyboard only while it has focus, and the eyedropper never takes it, so
neither overlay can hold Enter/Escape in other apps. See [AGENTS.md](AGENTS.md).

## Layout

```
src/color.rs       color maths and formatting
src/capture.rs     per-OS screen capture to RGBA
src/picker.rs      panel state, view and interactions
src/eyedropper.rs  full-screen picking overlay
src/ipc.rs         single-instance command socket
src/main.rs        app, tray, shortcut and overlay wiring
```

See [docs/spec.md](docs/spec.md) for the design.

## Headless checks

```sh
cargo run -- --snap target/panel.png --scene default
cargo run -- --tree target/tree.json --scene default
```

These render the panel view in a plain window; native overlays are not created headlessly.

## Notes

- Rune is pre-release. `Cargo.toml` pins a `dev` revision, and every `[patch.crates-io]` entry must
  use the same URL and revision.
