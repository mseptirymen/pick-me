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

On Wayland the global shortcut needs the desktop entry in `packaging/` installed under
`~/.local/share/applications`; without it the portal declines the shortcut. The Homebrew formula
installs it, a source build needs it copied by hand.

On Hyprland 0.57+ the portal registers the action but ignores the preferred chord. Bind it in the
Lua config, or bind `--toggle`:

```lua
hl.bind("CTRL + ALT + C", hl.dsp.exec_cmd("/path/to/pick-me --toggle"))
```

## Shortcut safety

The shortcut is `ctrl+alt+c` (Control+Option+C on macOS), a literal Control chord on both platforms
rather than Cmd on macOS. Do not change it to a Cmd/`mod` chord without checking macOS menu conflicts.

The shortcut starts the screen eyedropper, not the panel: a click copies the picked HEX and opens the
panel with that color, and a second press cancels a pick in progress. `--toggle` shares that path;
`--open` is the way to open the panel directly (as the tray icon does).

## Releases

A tag alone publishes nothing. The formula carries the `sha256` of the tag tarball, and that
tarball only exists once the tag is pushed, so a tag-triggered job could never verify its own
checksum. The release event is a push to `main` that touches
`packaging/homebrew/pick-me.rb`: it checks the tag, the checksum and the tarball's `Cargo.toml`,
then copies the formula into the tap. Do not move that trigger back onto tags.

Linux binaries come from `.github/workflows/binaries.yml`, which runs on the tag itself and uploads
tarballs, `SHA256SUMS` and `install.sh` to the release. It never touches the tap.

## Desktop entry

`pick-me --install-desktop-entry` writes `$XDG_DATA_HOME/applications/dev.mich.pick-me.desktop` and
the icon, with `Exec` pointing at the binary that ran it; `--remove-desktop-entry` undoes it. The app
owns this because a package manager cannot: on Linux the Homebrew prefix is not in `XDG_DATA_DIRS`, so
a desktop file inside a keg is invisible to the launcher and the GlobalShortcuts portal. Never make a
formula or an installer the only writer of that file.

See `docs/superpowers/specs/2026-12-01-homebrew-packaging-design.md`.

Every `uses:` in `.github/workflows` is pinned to a full commit SHA with the version in a trailing
comment. Bump one deliberately, resolving the tag to its commit, and keep the comment accurate.
