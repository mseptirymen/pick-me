# Agent notes

## Never grab the keyboard exclusively

Do not use `KeyPolicy::Exclusive` for either overlay. On Wayland it holds Enter, Escape and every
other key system-wide until the overlay releases them, and a hidden or stuck overlay leaves other
applications unable to type. Both overlays use `KeyPolicy::OnDemand` (keys only while focused):
the panel so Escape closes it, and the eyedropper so Escape aborts a pick and closes everything
(the visible Cancel button returns to the panel instead). `Panel::hide`, `Panel::cancel_pick` and
`Eyedropper::finish`/`abort` all release keys.

## Build and check

```sh
cargo build
cargo test
cargo run -- --snap target/panel.png --scene default   # headless, no overlays, no input grab
cargo run -- --tree target/tree.json --scene default
```

`--snap` and `--tree` run the preview app, which renders the panel view in a plain window. Native
overlays are not created headlessly.

## Live runs

A live run creates layer-shell overlays. Keep test runs short and kill the process afterwards:

```sh
timeout 10 ./target/debug/pick-me --open
```

The app also has a single-instance socket: `pick-me --toggle`, `--open`, `--pick` drive the
running instance instead of starting another copy.

On Wayland the global shortcut needs the desktop entry installed under
`~/.local/share/applications`; without it a desktop's shortcut portal declines the registration.
The installer writes it (via `--install-desktop-entry`); a source build needs to run that command
too.

## Shortcut safety

The shortcuts are the app's own. On Hyprland they are bound through the compositor's
`xx_hotkey_manager_v1` (client-managed hotkeys: the app commits each chord and the binding dies
with its connection); elsewhere through rune's global shortcut (the portal on GNOME/KDE, a real
grab on X11/macOS/Windows). The chords live in `settings.txt` as `shortcut=` (screen pick) and
`panel_shortcut=` (open panel), changed on the settings window's Shortcuts page. No compositor
configuration is written, and the chords do nothing while the app is not running. A compositor bind
that execs `pick-me --toggle` for the same chord fires twice now that the app owns it; remove it
(Hyprland's denial message names the conflicting bind).

The defaults are `ctrl+alt+c` for the screen pick and `ctrl+alt+p` for opening the panel
(Control+Option+C and Control+Option+P on macOS), literal Control chords on both platforms rather
than Cmd on macOS. Do not change either default to a Cmd/`mod` chord without checking macOS menu
conflicts. A user-chosen chord is theirs; the recorder requires a non-latching modifier.

The compositor matches a chord by keysym across every layout group, while Pick Me's chords are
physical US positions. On a non-US layout a chord can therefore land on the key that produces that
symbol, and a chord whose keysym no group produces stays bound without firing; the recorder accepts
the chord, so document it rather than promising a physical key.

The pick shortcut starts the screen eyedropper, not the panel: a click copies the picked HEX and
opens the panel with that color, a second press cancels a pick in progress. The panel shortcut
opens the panel directly (cancelling a pick in progress) and a second press closes it; it never
starts the eyedropper. While either recorder listens on the Shortcuts page, both global bindings
are released so the chord reaches the recorder. `--toggle` shares the pick path; `--open` opens
the panel directly (as the tray icon does).

## Updates

`src/update.rs` owns release checking and installation. The settings window's sidebar/footer (and
the narrow card footer) shows the version and a refresh button; opening settings checks GitHub
read-only, and an update is installed only after the user clicks **Update** and then **Update now**
in the modal (version, date, Markdown release notes in a nested card). After a successful install
the worker spawns the known executable path with no arguments and `PICK_ME_RESTART_AFTER=<old
pid>` in the environment, then quits; the new process waits for `/proc/<old pid>` to disappear so
the single-instance socket and overlays are released, and starts bare in the tray. Do not use
`Tx::relaunch` here: after the rename it resolves `/proc/self/exe` to the deleted old inode. An
install failure that happens while settings is closed keeps its modal state so reopening settings
shows the error, and the automatic check on open does not replace it.

Safety rules: no shell (`curl` and `tar` run with fixed argv via `Command`); `tag_name` must be
plain `MAJOR.MINOR.PATCH`; asset names are built from the validated version plus a hardcoded
target triple; curl is HTTPS-only with timeouts and a size limit; `SHA256SUMS` is parsed and
SHA-256 verified in Rust (exact filename line, fail closed); archive entries are allowlisted
(`<stem>/`, `<stem>/pick-me`, `<stem>/LICENSE`) with links/devices rejected and the extracted
binary checked as a regular file inside a private temp dir; the new binary is staged, then the
desktop entry is refreshed, then the binary is renamed into place, all without root. A read-only
install directory fails before touching the desktop entry, with the old binary intact. Release signing is a planned follow-up. `rune-kit`'s `markdown` feature is enabled
for the modal notes.

For manual testing without a GitHub release, debug builds honor `PICK_ME_MOCK_UPDATE_DIR`:
`SystemTools` reads `latest.json` and copies the named asset and `SHA256SUMS` from that directory
instead of calling `curl`; the rest of the update path runs for real. `scripts/mock-update.sh`
builds the current debug binary and a `0.4.0` fixture binary (`PICK_ME_VERSION_OVERRIDE`, debug
profile only, wired through `build.rs`), packages a tarball/checksums/`latest.json`, and prints the
command to run the old binary against the feed.

## Releases

Distribution is Linux-only, through GitHub releases. The tag push is the release event: bump
`Cargo.toml`, wait for CI on `main` to pass, then tag. `.github/workflows/binaries.yml` runs on
the tag itself and uploads tarballs, `SHA256SUMS` and `install.sh` to the release. See
`docs/RELEASING.md` for the whole cycle.

## Settings

Settings live in `$XDG_CONFIG_HOME/pick-me/settings.txt` (`theme`, `default_copy`,
`launch_on_startup`, `shortcut`, `panel_shortcut` as `key=value` lines; tolerant reader in
`src/settings.rs`). The gear button (top right of the panel) or the tray menu's **Settings** item
(above **Quit**) opens the settings window, hiding the picker first: the Shell's primary window,
shown on demand over the undimmed desktop like Hex's (`src/settings_dialog.rs`). At 560pt wide and up it is two-pane — a sidebar (General and
Shortcuts pages; the version sits at its bottom) beside the settings group — and narrower windows
fall back to the single card. Appearance
and default copy format are dropdowns: rune-kit `Select`s (inline in the wide layout, field in the
narrow) driven by an `open_menu` state on the host, mounted into a layer above the pane — Hex's
pattern. `Kit::neutral` derives from `rune::tok`, so kit components match the panel's tokens. The panel
stays the source of truth: choices are forwarded to it, it persists them, and pushes each result
back as the window's snapshot; theme changes also set the app color scheme so the window's native
chrome follows. Changes apply and save immediately; a failed save shows in the window footer
instead of failing silently, and a failed autostart write leaves the switch unchanged.

Launch on startup is an XDG autostart entry (`$XDG_CONFIG_HOME/autostart/dev.mich.pick-me.desktop`
with a bare `Exec`, so login lands in the tray). `main` refreshes it at startup when the setting is
on, so it always points at the running binary. The default copy format governs the automatic copies
(screen pick, the copy shortcut, tray and socket `copy`), the panel's top color preview, and the
eyedropper's live chip; previews label RGB and HSL as `RGB (...)` / `HSL (...)`, copied text
stays the plain value, and the per-row Copy chips stay literal.

Closing the window any way (native ×, Done, Escape) returns to the picker via `App::on_close`. The
headless preview has no Shell window to open, so its `settings` scene renders the same window
content from the panel instead.

Because every change reaches the window as a panel push (`AppHandle::update`), rune counts it as a
commit this window's input did not cause and lands it at once. `Shell::sync_settings` calls
`Tx::animated()` for that reason; without it the launch switch's knob jumps to its new side instead
of sliding. A headless `Runtime::update` hides this — reproduce it with an `AppSpec::poll` that
syncs, as `a_push_from_the_panel_slides_the_knob` does.

## Desktop entry

`pick-me --install-desktop-entry` writes `$XDG_DATA_HOME/applications/dev.mich.pick-me.desktop` and
the icon, with `Exec` pointing at the binary that ran it; `--remove-desktop-entry` undoes it. The app
owns this because a package manager cannot: a desktop file installed into a package prefix outside
`XDG_DATA_DIRS` is invisible to the launcher and the GlobalShortcuts portal. Never make a package
or an installer the only writer of that file.

Every `uses:` in `.github/workflows` is pinned to a full commit SHA with the version in a trailing
comment. Bump one deliberately, resolving the tag to its commit, and keep the comment accurate.
