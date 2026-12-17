# Pick Me — design

A menubar-resident color picker built with [Rune](https://github.com/anomalyco/rune).

## Intent

Pick a color, copy it in whatever format the moment needs, and sample colors straight off the
screen — without a browser tab or a document window. The app lives in the tray/menu bar. The global
shortcut (or a compositor key binding) goes straight to picking from the screen; the tray item opens
the picker directly. The panel dismisses when Escape is pressed or the scrim is clicked. It does not
close on a keyboard-focus loss: a Wayland compositor hands focus back to the previous window a moment
after an OnDemand layer surface maps, which would otherwise close the picker right after a pick.

## Shell

- One windowless Rune app owns the tray item, the global shortcut, and two native overlays.
- The **panel** is a full-screen transparent layer-shell overlay. A 320×581 card floats at the top
  centre with a shadow; the transparent rest is a scrim. Clicking the scrim dismisses the panel.
  A full-screen overlay gives the card proper placement on Wayland and lets clicks and keys work
  without owning a toplevel window.
- The **eyedropper** is a second full-screen layer-shell overlay that shows a frozen screenshot.
- On macOS the app is an accessory app (no Dock icon) with a coloured status item.

## Keyboard safety

This is a hard rule. Neither overlay uses `KeyPolicy::Exclusive`; it can hold Enter/Escape
system-wide and leave other apps unable to type.

- Panel: `KeyPolicy::OnDemand`. It requests keys when shown and releases them when hidden; the
  compositor can take them back when another surface is focused.
- Eyedropper: `KeyPolicy::OnDemand`, like the panel. It requests keys while picking so Escape
  aborts the pick and closes the picker entirely; the visible **Cancel** button instead returns
  to the panel. Keys are released as soon as the pick ends, by click, button, or Escape.

While the panel has focus, typing a hex replaces the selected value. Escape closes it, and a click
outside the card dismisses it. A focus change alone does not close it: the compositor may take keys
back shortly after the panel maps, and the picker must stay visible. The panel requests keys again
once it is live, because a freshly mapped layer surface can commit its first key policy before an
explicit request lands.

## Single instance and triggers

The first launch starts the menubar app. Later launches talk to it over
`$XDG_RUNTIME_DIR/pick-me.sock` (mode 0600):

```sh
pick-me --toggle   # start a screen pick, or cancel one in progress
pick-me --open     # show the panel
pick-me --pick     # start the screen eyedropper
```

These remain the manual fallbacks, but the app now owns its shortcuts and is bound to
`ctrl+alt+c` (screen pick) and `ctrl+alt+p` (open the panel) by default, changeable on the
settings window's **Shortcuts** page (`shortcut=` and `panel_shortcut=` in `settings.txt`). On
Hyprland 0.57+ the app binds both through the compositor's client-managed hotkeys
(`xx_hotkey_manager_v1`): each chord is committed by the app, a denied commit leaves the previous
chord bound, and the bindings are released when the app exits — so the shortcuts do nothing while
Pick Me is not running and no compositor configuration is written. A compositor bind that execs
`pick-me --toggle` for the same chord would fire twice; remove it, and Hyprland's denial message
then names the conflicting bind.

Elsewhere the chord goes through rune's global shortcut: the GlobalShortcuts portal on Wayland
desktops that honour it (which needs the bundled `packaging/dev.mich.pick-me.desktop` installed),
a direct grab on X11/macOS/Windows. The app sets its desktop id with `rune::set_app_id`. If a
desktop still declines the chord, the tray and the IPC commands above work.

## Picker

HSV is the model. A saturation/value square, a hue bar, and an editable hex field. The panel's
top color preview shows the value in the default copy format — RGB and HSL carry their label as
`RGB (...)` / `HSL (...)` — and each row has its own copy icon button (a checkmark for 1.2 s after
copying). A hairline separates the value rows from the **Pick from screen** button, which shows
the chosen pick chord as keycaps at its right (nothing when the shortcut is cleared). The panel
follows the system light/dark theme. Copy feedback lasts 1.2 s, driven by
`AppSpec::poll` and `Tx::wake_after`. There is no persistence in v1: the current color lives while
the app runs.

## Screen picking

The pick shortcut starts a screen pick directly, as does **Pick from screen** or
`pick-me --pick`. The panel shortcut opens the panel directly without starting the eyedropper
(cancelling a pick in progress), and pressing it again closes the panel. The panel hides, and once the compositor has processed the hide a worker
captures the primary display and decodes it to RGBA; when the pick starts from the open panel
the worker pauses briefly first, so a post-hide frame has presented and the panel is not frozen
into the screenshot. The eyedropper overlay then shows the
frozen frame. A pick cancelled while its capture is still running drops that capture instead
of showing it late.

- Pointer moves drive a crosshair, a magnifier loupe (a cropped `pixels_wrap`) and a live color
  chip showing the default copy format (`RGB (...)` / `HSL (...)` label included).
- A click samples the RGBA buffer, copies the picked HEX to the clipboard, hides the overlay and
  opens the panel with that color.
- Pressing the shortcut again cancels a pick in progress, and so does Escape — both close the
  picker entirely, with the panel staying hidden. The **Cancel** button returns to the panel
  without changing the color or touching the clipboard.
- A capture that cannot start or fails reopens the panel with a short inline notice below the
  pick button; the card grows by one row when a notice is present so the message stays inside
  it. The real error goes to stderr.

### Capture backends

Each platform shells out to the tool that already exists there; the PNG is decoded in-process with
the `image` crate.

| Platform | Tool |
| --- | --- |
| Linux/Wayland | `grim` (per-output when the name is known, else the desktop cropped to the display); KDE falls back to `spectacle` |
| Linux/X11 | ImageMagick `import -window root` |
| macOS | `screencapture -x -t png -R x,y,w,h` |
| Windows | PowerShell `System.Drawing` `CopyFromScreen` |

Screen picking targets the primary display in v1. The frozen-frame design needs no global mouse
hooks and no per-OS sampling API.

## Modules

| File | Responsibility |
| --- | --- |
| `src/color.rs` | `Rgb`/`Hsv`, hex parsing, HEX/RGB/HSL formatting, HSV↔RGB. |
| `src/capture.rs` | Display target, per-OS capture, crop/decode to RGBA, friendly errors. |
| `src/picker.rs` | Panel state/view, drag/hex/copy interactions, key/focus policy. |
| `src/eyedropper.rs` | Picking overlay state/view, crosshair, loupe, sampling, commit/cancel. |
| `src/ipc.rs` | Single-instance Unix socket and command dispatch. |
| `src/main.rs` | App/tray/shortcut wiring, overlay creation, tray icon, headless preview. |

## Testing

- Unit: hex parsing/formatting, HSV round-trips, HSL text, pixel sampling, crop maths.
- Runtime: panel drag interactions, hex submit, copy state through `rune::Runtime`.
- Headless: `cargo run -- --snap target/panel.png --scene default` (the preview window renders the
  panel view; native overlays are not created).
- Manual: tray/toggle, typing a hex, Escape, click-outside, and a real screen pick.

## Known limits

- Wayland window placement is compositor-controlled; the overlay path is what makes the card anchor
  at the top. A desktop that honours neither the client-managed hotkey protocol nor the
  GlobalShortcuts portal declines the shortcut; the tray and the IPC commands still work.
- Capture tool availability varies: `grim` on wlroots/Hyprland, `spectacle` on KDE, ImageMagick on
  X11. macOS needs Screen Recording permission.
- One display (the primary) is captured.
