# Color Picker

A menubar color picker built with [Rune](https://github.com/anomalyco/rune). It lives in the
tray/menu bar, opens from a global shortcut, and picks colors from anywhere on screen.

- Saturation/value square, hue bar, and an editable hex field
- Copy HEX, RGB, or HSL with one click
- Screen eyedropper with a live magnifier loupe
- Follows the system light/dark theme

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

The app starts in the menu bar/tray with no window. Open the picker with **⌘⌥C** on macOS or
**Ctrl+Alt+C** elsewhere, or click the tray icon. **Esc** closes it.

```sh
cargo run -- --open          # start with the panel open
cargo run -- --snap target/panel.png --scene default   # headless render
cargo run -- --tree --scene default                    # element tree
```

## Screen picking

Press **Pick from screen**. The panel hides, the screen is captured, and a full-screen overlay
appears with a crosshair, a magnifier, and the hex value under the pointer. Click to take the color,
or press **Esc** to cancel.

On macOS the first capture asks for Screen Recording permission. On Wayland the capture tool must
support your compositor (`grim` on wlroots/Hyprland, `spectacle` on KDE). If nothing is available the
panel says so instead of failing silently.

## Layout

```
src/color.rs       color maths and formatting
src/capture.rs     per-OS screen capture to RGBA
src/picker.rs      panel state, view and interactions
src/eyedropper.rs  full-screen picking overlay
src/main.rs        app, tray, shortcut and overlay wiring
```

See [docs/spec.md](docs/spec.md) for the design.

## Notes

- Rune is pre-release. `Cargo.toml` pins a `dev` revision, and every `[patch.crates-io]` entry must
  use the same URL and revision.
- The panel is a borderless window, so on Wayland the compositor chooses its position; the global
  shortcut and tray still work everywhere.
- Screen picking targets the primary display in this version.
