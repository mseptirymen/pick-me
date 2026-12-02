# Pick Me via Homebrew — design

Date: 2026-12-01
Status: approved for planning

## Intent

`brew install` should put a working Pick Me on a Mac and on a Linux box, with no `sed`, no
hand-written desktop entry, and no local Rust setup. The app is renamed `pick-me` so the
package, the binary, the desktop id, and the GitHub repo all carry one name.

Success: on a clean machine, `brew install mseptirymen/tap/pick-me` gives a `pick-me`
command, a launcher entry, and an app that starts, opens with the shortcut, and picks colors.

## Scope

In scope:

- Rename `color-picker` to `pick-me` throughout the source, packaging, and docs.
- A formula in this repo, published by CI into a separate tap repo.
- A `vX.Y.Z` tag as the only release trigger.
- Linux and macOS support from the same formula, building from source.

Out of scope:

- Prebuilt bottles. The CI workflow grows a compile matrix now so bottles can attach later;
  no bottle is produced or served in this change.
- Autostart. The formula installs nothing that runs on login or at boot.
- homebrew-core. It requires crates.io dependencies; Rune is a pinned git revision.
- Windows packaging.
- Compatibility with the old `color-picker` name.

## Identity rename

Clean break at 0.1.0. No shim answers to both names.

| Where | Now | After |
| --- | --- | --- |
| `Cargo.toml` package and `[[bin]]` | `color-picker` | `pick-me` |
| App id (`rune::set_app_id`) | `dev.mich.color-picker` | `dev.mich.pick-me` |
| Desktop file | `dev.mich.color-picker.desktop` | `dev.mich.pick-me.desktop` |
| `StartupWMClass` | `dev.mich.color-picker` | `dev.mich.pick-me` |
| Portal action | `open-color-picker` | `open-picker` |
| Portal action id | `dev.mich.color-picker:open-color-picker` | `dev.mich.pick-me:open-picker` |
| Single-instance socket | `color-picker.sock` | `pick-me.sock` |
| Capture temp files | `color-picker-<tag>-<pid>-<ns>.png` | `pick-me-<tag>-<pid>-<ns>.png` |
| Tray id | `dev.mich.color-picker` | `dev.mich.pick-me` |
| Tray and window titles | `Color Picker` | `Pick Me` |
| Icon name | `color-picker` | `pick-me` |

The `dev.mich.` prefix stays. Hyphens are legal in D-Bus well-known names, so
`dev.mich.pick-me` is a valid app id and desktop file id.

The socket rename means a running old instance does not answer a new `pick-me --toggle`.
That is intended: the old process exits, the new one starts once.

`pick-me --version` is added, printing `pick-me <version>` from `CARGO_PKG_VERSION`. It is
handled before the headless check and before the socket probe, so it can never start an
instance or open a panel. `brew test` depends on it.

## Versioning and releases

- Semver tags `vX.Y.Z` on `main`.
- The formula `url` is the tag tarball,
  `https://github.com/mseptirymen/pick-me/archive/refs/tags/vX.Y.Z.tar.gz`. A published tag
  tarball never changes, so its `sha256` is stable.
- A version bump is one commit touching `Cargo.toml`, `Cargo.lock`, and the formula's `url`
  and `sha256`.
- `brew livecheck` uses `:github_latest` so the tap reports updates.

## Repository layout

```
packaging/homebrew/pick-me.rb          the formula; source of truth
packaging/dev.mich.pick-me.desktop     installed by the formula
assets/pick-me.svg                     launcher icon, static
.github/workflows/release.yml          verifies the formula, publishes it to the tap
```

`mseptirymen/homebrew-tap` holds `Formula/pick-me.rb`, a copy written by CI, and a README
stating that the file is generated and hand edits are overwritten.

The formula lives here because it changes with the packaging files it installs; a tap-only
formula drifts every time the desktop entry or icon moves.

## Formula

```ruby
class PickMe < Formula
  desc "Menubar color picker that picks colors from anywhere on screen"
  homepage "https://github.com/mseptirymen/pick-me"
  url "https://github.com/mseptirymen/pick-me/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "..."
  license "MIT"

  livecheck do
    url :stable
    strategy :github_latest
  end

  depends_on "git" => :build      # cargo fetches the pinned Rune revision
  depends_on "pkgconf" => :build
  depends_on "rust" => :build

  on_linux do
    depends_on "fontconfig"
    depends_on "freetype"
    depends_on "libxkbcommon"
    depends_on "vulkan-loader"
    depends_on "wayland"
    depends_on "wayland-protocols"
  end

  def install
    system "cargo", "build", "--release", "--locked"
    bin.install "target/release/pick-me"
    (share/"applications").install "packaging/dev.mich.pick-me.desktop"
    (share/"icons/hicolor/scalable/apps").install "assets/pick-me.svg"
  end

  def caveats
    # platform-specific runtime notes, listed under Caveats below
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/pick-me --version")
  end
end
```

Build dependencies were checked against the Homebrew catalogue: `rust`, `git`, `pkgconf`,
`wayland`, `wayland-protocols`, `libxkbcommon`, `vulkan-loader`, `fontconfig`, `freetype`,
and `imagemagick` all publish Linux bottles. `pkg-config` is macOS-only in Homebrew, so
`pkgconf` is the build dependency.

The `sha256` is filled in when 0.1.0 is cut; the release workflow fails if it does not match
the tag tarball.

`mesa` is not a dependency. The GPU driver belongs to the system; only the headless snapshot
path wants software Vulkan, and that is a development concern.

### Caveats

Platform-conditional, and the only place runtime surprises are explained:

- Linux: screen capture needs `grim` (Wayland/wlroots), `spectacle` (KDE), or ImageMagick's
  `import` (X11). Neither `grim` nor `spectacle` exists in Homebrew, so the caveat names the
  distro package and mentions `brew install imagemagick` as the packaged option.
- Linux: the tray needs a StatusNotifier host; the desktop entry is installed by the formula,
  so the GlobalShortcuts portal can register the app without the old manual `sed` step.
- Linux: after install, log out and back in, or restart the portal, so the new desktop entry
  is seen.
- macOS: screen capture requires Screen Recording permission. TCC keys permission to the
  binary's path, so `brew upgrade` may prompt again; the caveat says so.
- Both: nothing starts at login by design. The caveat shows how to start it and how to bind
  `pick-me --toggle` in a compositor or retain it in Login Items.

## CI

`.github/workflows/release.yml`, triggered by a push to `main` that touches
`packaging/homebrew/pick-me.rb`, and by `workflow_dispatch`.

A tag cannot be the trigger. The formula carries the checksum of the tag tarball, and that
tarball only exists once the tag is pushed, so a tag-triggered check would fail for every new
version by construction. The formula commit is the release event instead.

Jobs:

1. `verify` — the tag named in the formula `url` exists on the remote; the downloaded
   tarball's `sha256` equals the formula's; the tarball's `Cargo.toml` version equals that
   tag. Any mismatch fails before the tap is touched.
2. `build` — compile matrix, Ubuntu and macOS, `cargo build --release --locked`. Proves both
   platforms build and is the seam where bottle jobs attach later.
3. `publish` — needs both, copies `packaging/homebrew/pick-me.rb` to
   `mseptirymen/homebrew-tap` as `Formula/pick-me.rb`, commits `pick-me X.Y.Z`, pushes with
   the `TAP_TOKEN` secret.

Release procedure: bump `Cargo.toml` and `Cargo.lock`, commit, push the `vX.Y.Z` tag, then
record the tarball's `sha256` in the formula and commit that. The formula commit publishes.
Bumping the version without updating the formula leaves the tap on the previous release,
which is visible rather than silently broken.

Failure behaviour: a missing `TAP_TOKEN` fails naming the secret. A tap push rejected because
the remote moved does one `pull --rebase` then fails with the branch state.

The formula is never generated. Generation would hide a forgotten version bump; verification
turns it into a red build.

## Docs

- `README.md` is pruned to: the name and a one-paragraph description, the feature line,
  `brew install mseptirymen/tap/pick-me`, and how to open the app (Ctrl+Alt+C or the tray).
  Removed: requirements, `cargo run`, the `sed` desktop-entry recipe, the Hyprland portal
  section, screen picking, keyboard, layout, and headless checks.
- `docs/spec.md` stays as the design record and takes the rename only.
- `AGENTS.md` takes the rename only: `./target/debug/pick-me`, `pick-me --toggle`, and the
  Hyprland bind example.
- An "upgrading from color-picker" note is not kept; the rename is a clean break at 0.1.0 and
  the release notes carry it.

## Risks

- **Tag tarballs are not immutable in every case.** GitHub generates source archives on
  demand and embeds the repository name in their top level, so renaming the repository
  changes the bytes and every install fails on a checksum mismatch until the formula is
  republished. That is why the repository is already named `pick-me`; rename it again and
  the next release must be cut to repair the tap.
- **RPATH on Linux.** A source-built binary linking Homebrew's `libxkbcommon` and `wayland`
  may lack an RPATH that finds them at runtime. If Homebrew's post-install `fix_elf` does not
  cover it, the formula needs an explicit `patchelf --set-rpath`. Verify before the first tag.
- **macOS is unproven locally.** No Mac in the development environment. The `build` matrix
  compiles on macOS CI, which catches breakage but does not exercise the tray, TCC, or the
  native shortcut.
- **Rune is a git revision.** `cargo build` clones it during the Homebrew build, so a source
  install needs network and GitHub availability. Bottles remove this.

## Verification

Acceptance, in order:

1. `cargo test` passes; `--snap` still renders after the rename.
2. `brew install --build-from-source ./packaging/homebrew/pick-me.rb` installs on this
   machine (CachyOS, x86_64 Linux).
3. `pick-me --version` prints the version; `pick-me --toggle` opens the panel in a running
   instance.
4. The launcher shows Pick Me with its icon; `hyprctl globalshortcuts` lists
   `dev.mich.pick-me:open-picker`.
5. `brew test pick-me` and `brew audit --strict pick-me` are clean.
6. The workflow's `verify` steps pass when run locally against the formula.
7. After the tag, `brew install mseptirymen/tap/pick-me` works on a clean machine.

## Rollout

1. Commit the rename.
2. Commit the formula, packaging files, icon, `--version`, the pruned README, and the
   release workflow.
3. Create `mseptirymen/homebrew-tap` (public) with its README, and add the `TAP_TOKEN`
   secret to this repository.
4. Push `v0.1.0`.
5. Record the tag tarball's `sha256` in the formula and commit; CI verifies and publishes.
6. Install from the tap on Linux, and on a Mac when one is available.
