# Shortcuts page and an app-owned pick shortcut

## Goal

Move the "pick from screen" shortcut into the app:

- A **Shortcuts** page in the settings window, beside General, with a recorder for the chord
  that starts a screen pick (default `Ctrl+Alt+C`).
- The app owns the chord itself. No compositor config is written, no portal consent state is
  left behind, and the binding exists only while Pick Me runs: quit the app and the chord does
  nothing.
- Changing the chord applies immediately and is persisted in `settings.txt`.

## What the desktop actually allows

Wayland has no `XGrabKey`: only the compositor can consume a global key. Two routes exist, and
this design uses both:

1. **`xx_hotkey_manager_v1`** (Hyprland 0.57+, also exported under its old name
   `vicinae_hotkey_manager_v1`, which is not targeted: every release that ships the old name
   ships `xx` too). A client connects to the compositor, asks for a keysym plus
   modifiers, and gets `bound` or `denied`. Rebinding is another commit, a denied commit keeps
   the previous binding, and the binding dies with the client connection. The protocol's own
   description says "no out-of-band user configuration and no persisted compositor state". This
   is exactly the requested model. It is currently Hyprland-only.
2. **`org.freedesktop.portal.GlobalShortcuts`** through Rune, for everything else (GNOME, KDE,
   X11, macOS, Windows). The chord is a preference there: the desktop's dialog decides it
   (GNOME/KDE) or the app grabs it directly (X11/macOS/Windows). Registration lives only while
   the app runs.

Findings behind this (verified on this machine, Hyprland 0.57.2):

- XDPH's portal backend drops the requested chord outright: `registerShortcut` reads only
  `description` and calls `sendRegisterShortcut(id, appid, description, "")`. The journal shows
  `unknown shortcut data type preferred_trigger` per attempt, and `hyprctl globalshortcuts` lists
  `dev.mich.pick-me:open-picker` with no chord. So the current registration cannot work here.
- Hyprland exports `xx_hotkey_manager_v1` and `vicinae_hotkey_manager_v1`; `xx` is the newer one
  (supports buttons, exact modifier matching, `set_app_id`, and commit-based reconfiguration).
- `wayland-client`, `wayland-scanner`, `xkbcommon`, `calloop` and `calloop-wayland-source` are
  already in `Cargo.lock` through Rune/winit, so this adds direct dependencies but no new
  downloads.

## Design

### Backends

A controller in `src/shortcut.rs` picks one backend at startup and owns it for the app's
lifetime:

- **`hypr`** — the Wayland worker. Connects to `WAYLAND_DISPLAY`, binds
  `xx_hotkey_manager_v1` (or falls back to Rune when it is absent), calls `set_app_id`
  (`dev.mich.pick-me`, the desktop id), `create_hotkey`, `set_key_trigger`, `set_description`,
  then `commit`. On `triggered` it toggles the panel exactly like `open_shortcut` does today.
  On `denied`/`revoked` it reports the message to the window and keeps the old chord.
- **`rune`** — `AppHandle::register_shortcut_named` on the Shell, with retries while the app's
  event loop has not started (`ShortcutError::NotRunning`). Rebinding registers the new chord
  first and unregisters the old one only on success, as the kit recorder documents. This path
  is not started at all when the Hyprland worker found the protocol, so there is never a second
  action in the desktop's shortcut list.

Backend choice is by capability, not by desktop name: if the Wayland registry advertises the
hotkey manager, use it; otherwise ask Rune.

### Module layout

```
src/shortcut.rs          controller, command channel, backend selection, keysym mapping
src/shortcut/hypr.rs     Wayland connection, calloop loop, protocol handlers
src/shortcut/global.rs   runtime registration through AppHandle
src/shortcut/protocol/   the vendored xx-hotkey-v1.xml (MIT)
build.rs                 wayland-scanner codegen for the two protocols
```

The controller runs on its own thread with a `mpsc` command channel (`Set(Option<Shortcut>)`,
`Stop`). Events travel back through `AppHandle::update` on the Shell, so the UI thread never
blocks on the compositor. The recorder stays responsive while a chord is being applied.

The controller is testable through a small `Backend` trait (`bind`, `rebind`, `unbind`, events);
the real Hyprland client and the Rune path implement it, and tests use a fake. The wire code in
`hypr.rs` is thin and reviewed rather than integration-tested (no Hyprland in CI).

### Keysym mapping

`rune::Shortcut` exposes its canonical string and `Display` (`ctrl+alt+c`). A table maps that
key name to an XKB keysym name (`enter`→`Return`, `space`→`space`, `pageup`→`Prior`,
`f13`→`F13`, letters/digits/punctuation as themselves, and so on), and
`xkb::keysym_from_name(..., KEYSYM_CASE_INSENSITIVE)` resolves it. Modifiers become the protocol
bitmask (shift 1, ctrl 2, alt 4, super 8). A chord that cannot be mapped is refused in the
recorder with a sentence-case message rather than silently dropped.

### Settings

`Settings` gains `shortcut: Option<rune::Shortcut>`, persisted as `shortcut=ctrl+alt+c` and
`shortcut=none`. Missing key or unreadable value falls back to the default `Ctrl+Alt+C`;
`none` persists an empty binding. `Settings` drops `Copy` for `Clone`; the handful of sites that
copy it (`picker.rs` pushes, tests) take `.clone()`.

The panel stays the source of truth, as for the other settings: once the controller reports a chord
accepted, the window forwards it to the panel like the theme, and the panel persists it and pushes
the snapshot back. A denied chord is never persisted. The panel needs the value only to keep
`settings.txt` the single source; the tray and `--toggle` do not read it.

### UI

The sidebar gains **Shortcuts** under General, with a keycap icon, and a second pane built the
same way as General (`two_pane`/`centered`, header, footer). It holds one row:

- **Pick a color from the screen** — rune-kit `ShortcutRecorder` with the state kept on the
  Shell (`ShortcutRecorderState`), description "Starts the screen eyedropper from anywhere".
- Under the row: a status line. "Applying…" while the backend works, the backend's message in
  the footer style on denial, and on Hyprland a quiet hint that any compositor bind for the same
  chord should be removed (the app now owns it).

Recording a new chord calls the controller. The kit sets its own value on `Ok`, so a later
denial replaces the recorder state with a fresh one holding the old chord and shows the
message. Success stores the chord and persists; failure leaves the previous binding untouched.

Backspace clears the binding (`shortcut=none`): the app is then opened only from the tray or
the runner/`--toggle`.

The window holds these pieces on the Shell: the recorder state, the applied chord, the pending
chord, the last backend message, and an optional controller link (`mpsc` sender plus the backend
kind). The headless preview has no controller, so it renders the same pane read-only; the
settings-window tests inject a link backed by a fake backend.

### Lifecycle

- App start: controller starts, picks a backend, and binds the saved chord, or stays unbound when
  the file says `shortcut=none`.
- Chord change: controller rebinds; the old binding is released only after the new one is
  accepted.
- App quit: the Wayland connection closes (or the runtime registration drops), so the chord
  stops working. This is the requested guarantee and is inherent to both backends.
- The existing `global_shortcut_named` startup call is removed from `main`; the controller owns
  registration on every backend.

`--toggle` and the tray remain as they are. On Hyprland the user's existing
`hl.bind("CTRL + ALT + C", ... --toggle)` would double-fire when the app binds the same chord,
so the docs and `AGENTS.md` must say to remove that bind once the app owns the shortcut.

## Testing

- `settings`: round-trip of a chord, `shortcut=none`, and fallback on a corrupt value.
- keysym mapping: every named key the recorder can produce maps, and unknown names are refused.
- controller state machine with a fake backend: apply success persists; denial keeps the old
  chord and reports the message; rebind releases the old binding only after success; dropping
  the controller unbinds.
- view: the Shortcuts nav item switches panes in both layouts; the row shows the current chord;
  a recorded chord reaches the controller; a denial restores the shown chord.
- the existing settings-window tests keep passing with the new pane and the `Clone` change.

## Out of scope

- Multiple shortcuts, mouse-button triggers, per-action bindings.
- Writing compositor configuration (Hyprland Lua, KDE ini, GNOME dconf) or shelling out to
  `hyprctl`.
- Portal-side binding UI for GNOME/KDE beyond what their dialogs already offer.
- macOS menu-conflict analysis for user-chosen chords (the default stays a literal Control
  chord, per `AGENTS.md`).

## Risks

- `xx_hotkey_manager_v1` is experimental and may change; the vendored XML pins the version we
  were built against, and a compositor that stops advertising it falls back to Rune.
- If Hyprland revokes the binding (`revoked`), the app must not silently re-commit; the page
  shows the message and the user chooses again.
- The controller thread must not leak a second binding when a rebind is denied; the protocol's
  commit semantics already keep the previous binding, and the Rune path unregisters only after
  a successful registration.
