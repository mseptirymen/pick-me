# Color Picker — design

A menubar-resident color picker built with [Rune](https://github.com/anomalyco/rune).

## Intent

Pick a color, copy it in whatever format the moment needs, and sample colors straight off the
screen — without a browser tab or a document window. The app lives in the tray/menu bar, opens from
a global shortcut, and closes the moment it loses focus.

## Decisions

- **Shell:** one Rust binary. A windowless Rune app owns a tray item, a global shortcut, a hidden
  borderless panel window, and one full-screen native overlay for screen picking.
- **Trigger:** `mod+alt+c` (⌘⌥C on macOS, Ctrl+Alt+C elsewhere) and the tray item. The panel is a
  menubar-style drop-down: top edge of the display under the pointer, centred, 56 pt down.
- **Picker:** HSV is the model. A saturation/value square, a hue bar, and an editable hex field.
  Copy buttons for HEX, RGB and HSL. The panel follows the system light/dark theme.
- **Screen picking:** press *Pick from screen*, the panel hides, the primary display is captured to
  a PNG after a short settle delay, and a full-screen overlay shows the frozen screenshot. Pointer
  moves drive a crosshair, a magnifier loupe and a live hex chip; a click commits the pixel, Escape
  cancels. No global mouse hooks and no per-OS sampling API.
- **Capture backends** (shell out to the platform tool, decode with `image`):
  - Linux/Wayland: `grim` (per-output when the output name is known, else the full desktop cropped
    to the display). KDE: `spectacle`. X11: ImageMagick `import -window root`.
  - macOS: `screencapture -x -t png -R x,y,w,h`.
  - Windows: PowerShell `System.Drawing` `CopyFromScreen`.
- **Clipboard:** Rune's `Tx::copy`, so it goes through the OS clipboard on every platform.
- **No persistence** in v1: the panel remembers the current color while it runs; no saved palettes.

## Modules

| File | Responsibility |
| --- | --- |
| `src/color.rs` | `Rgb`/`Hsv`, hex parsing, HEX/RGB/HSL formatting, HSV↔RGB. Pure and unit-tested. |
| `src/capture.rs` | Primary-display target, per-OS PNG capture, crop/decode to RGBA, friendly errors. |
| `src/picker.rs` | Panel state, view, drag/hex/copy interactions, window options, poll/on_key. |
| `src/eyedropper.rs` | Full-screen overlay state/view, crosshair, loupe, pixel sampling, commit/cancel. |
| `src/main.rs` | Wiring: app lifecycle, tray, global shortcut, overlay creation, tray icon. |

## Flow

**Open.** Shortcut or tray → place the window on the display under the pointer → `open()` → focus the
hex field. Losing focus or Escape closes the window; the app keeps running.

**Adjust.** Dragging the SV square sets `s`/`v`; dragging the hue bar sets `h`; both rewrite the hex
field. Typing a valid hex updates the model live; submitting an invalid one marks the field. Copy
buttons write to the clipboard and flash "Copied" for 1.2 s (driven by `AppSpec::poll` +
`Tx::wake_after`).

**Pick from screen.** Hide panel → worker sleeps 240 ms → capture + decode → queue the capture onto
the overlay, which shows full-screen and requests keys. `on_pointer_move_local` updates the cursor;
the loupe crops the screenshot through `pixels_wrap`. Click samples the RGBA buffer, hides the
overlay, restores the panel with the new color. Failure keeps the panel open with an inline notice.

## Platform notes

- macOS: `accessory()` (no Dock icon), `WindowOptions::launcher_panel()` for a non-activating panel,
  coloured (non-template) status item.
- Linux/Wayland: window placement is compositor-controlled, so the panel may open compositor-placed
  rather than at the top edge; layer-shell overlays keep the eyedropper full-screen. Global shortcuts
  go through the GlobalShortcuts portal and may ask for consent once.
- Windows: borderless, transparent, always-on-top panel; capture uses the primary display bounds.
- Headless: `--snap`/`--tree` render the panel view. Screen capture is not exercised headlessly
  (there is no real desktop to capture), but the sampling maths is unit-tested.

## Testing

- Unit: hex parsing/formatting, HSV round-trips, HSL text, pixel sampling, crop maths.
- Runtime: panel drag interactions and copy state through `rune::Runtime`.
- Headless: `cargo run -- --snap target/panel.png --scene default` for visual checks.
- Manual: tray click, global shortcut, and a real screen pick.
