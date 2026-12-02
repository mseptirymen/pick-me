# Pick Me Homebrew Packaging Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rename the app to `pick-me` and make it installable on macOS and Linux with `brew install mseptirymen/tap/pick-me`.

**Architecture:** A formula in this repo at `packaging/homebrew/pick-me.rb` builds from the `vX.Y.Z` tag tarball and installs the binary, desktop entry, and icon. A GitHub Actions workflow verifies that formula against the pushed tag and copies it into a separate tap repo. The tag is pushed first and the formula commit is the release event, because a tag-triggered job could never verify a checksum of a tarball the tag itself creates.

**Tech Stack:** Rust 1.99.1 with Rune (pinned git revision), Homebrew formula (Ruby), GitHub Actions, a Linux x86_64 development machine.

**Spec:** `docs/superpowers/specs/2026-12-01-homebrew-packaging-design.md`

> **Status:** Tasks 1-6 are implemented on `dist/homebrew`. Task 7 is pending a merge to
> `main` and the maintainer's go-ahead, because it creates the tap repository, tags the
> release, and publishes outside this repository.

## Global Constraints

- `src/main.rs` starts with `#![forbid(unsafe_code)]`. No test or helper may use `unsafe`, including `std::env::set_var`.
- Identity strings are exact: app id `dev.mich.pick-me`, desktop file `dev.mich.pick-me.desktop`, `StartupWMClass=dev.mich.pick-me`, portal action `open-picker`, socket `pick-me.sock`, binary `pick-me`, window title `Pick Me`.
- The shortcut stays `ctrl+alt+c` (`⌃⌥C` on macOS). Never change it (see `AGENTS.md`).
- Never use `KeyPolicy::Exclusive`. Unrelated to this work; do not touch it.
- Rust toolchain floor is 1.99 (`rust-version` in `Cargo.toml`).
- Commits are Conventional Commits, and only the files of that task are staged.
- Style iterations are edits only: do not run builds after a pure text change unless the task says to verify.

## Review Focus

These are the conditions most likely to bite a user, and where each is pinned:

1. `pick-me --version` while an instance is already running must print and exit, never open the panel and never reach the socket. Pinned by the argument test and the ordering in Task 4.
2. A stale `pick-me.sock` left by a crash must not stop `--toggle`: `try_send` returns false and a fresh instance starts. Survived by `serve` unlinking the path before binding (`src/ipc.rs`) plus `try_send` returning false on a dead connect; the Task 2 test only pins the filename, the manual check in Task 7 covers the behaviour.
3. An old `dev.mich.color-picker.desktop` left in `~/.local/share/applications` gives the portal a dead action. Handled in the release notes in Task 7.
4. `brew upgrade` on macOS can re-prompt for Screen Recording, because TCC keys off the Cellar path. Handled by the formula caveat in Task 7.
5. A version bump without a formula bump must fail CI instead of publishing the previous version. Handled by the `verify` job in Task 6.

---

### Task 1: Rename the crate and binary

**Files:**
- Modify: `Cargo.toml:2`, `Cargo.toml:11`
- Modify: `Cargo.lock` (regenerated)
- Modify: `src/main.rs:1` (module doc)

**Interfaces:**
- Consumes: nothing.
- Produces: package name `pick-me`, binary `target/debug/pick-me`, `env!("CARGO_PKG_NAME")` = `"pick-me"`, `env!("CARGO_PKG_VERSION")` = `"0.1.0"`.

- [ ] **Step 1: Rename the package and the binary**

In `Cargo.toml`, change both occurrences of `color-picker`:

```toml
[package]
name = "pick-me"
version = "0.1.0"
edition = "2024"
rust-version = "1.99"
license = "MIT"
publish = false
description = "A menubar color picker built with Rune"

[[bin]]
name = "pick-me"
path = "src/main.rs"
```

- [ ] **Step 2: Regenerate the lock file**

Run: `cargo build`

Expected: `Finished dev profile`, and `Cargo.lock` now contains `name = "pick-me"` where it had `name = "color-picker"`.

- [ ] **Step 3: Verify the old name is gone from the build metadata**

Run: `grep -rn "color-picker" Cargo.toml Cargo.lock`

Expected: no output.

- [ ] **Step 4: Run the test suite**

Run: `cargo test`

Expected: all tests pass, same count as before the rename.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock
git commit -m "refactor: rename the crate and binary to pick-me"
```

---

### Task 2: Rename the runtime identity

**Files:**
- Modify: `src/main.rs:1`, `src/main.rs:57`, `src/main.rs:82`, `src/main.rs:89`, `src/main.rs:95`, `src/main.rs:143-144`, `src/main.rs:159`, `src/main.rs:176`
- Modify: `src/ipc.rs:3`, `src/ipc.rs:85-90`
- Modify: `src/capture.rs:106`
- Modify: `src/picker.rs:189`
- Test: `src/ipc.rs` (new `mod tests`)

**Interfaces:**
- Consumes: the binary name from Task 1.
- Produces: `socket_path_in(dir: std::path::PathBuf) -> std::path::PathBuf` (unix only), returning `dir/pick-me.sock`. `socket_path()` keeps its signature and now delegates.

- [ ] **Step 1: Write the failing test for the socket name**

Append to `src/ipc.rs`:

```rust
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_socket_is_named_after_the_app() {
        let dir = std::path::PathBuf::from("/run/user/1000");
        assert_eq!(socket_path_in(dir.clone()), dir.join("pick-me.sock"));
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test the_socket_is_named_after_the_app`

Expected: FAIL — `cannot find function socket_path_in`.

- [ ] **Step 3: Split the path helper and rename the socket**

Replace the tail of `src/ipc.rs`:

```rust
#[cfg(unix)]
fn socket_path() -> std::path::PathBuf {
    socket_path_in(
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir),
    )
}

#[cfg(unix)]
fn socket_path_in(dir: std::path::PathBuf) -> std::path::PathBuf {
    dir.join("pick-me.sock")
}
```

- [ ] **Step 4: Rename the remaining identity strings in the source**

Apply exactly these replacements.

`src/main.rs`:

| Line | Before | After |
| --- | --- | --- |
| 1 | `//! Color Picker: a menubar color picker built with Rune.` | `//! Pick Me: a menubar color picker built with Rune.` |
| 57 | `rune::set_app_id("dev.mich.color-picker");` | `rune::set_app_id("dev.mich.pick-me");` |
| 82 | `AppSpec::new("Color Picker", PANEL_SIZE, Panel::default, picker::view)` | `AppSpec::new("Pick Me", PANEL_SIZE, Panel::default, picker::view)` |
| 89 | `AppSpec::new("Color Picker", (1.0, 1.0), Shell::default, shell_view)` | `AppSpec::new("Pick Me", (1.0, 1.0), Shell::default, shell_view)` |
| 95 | `"open-color-picker"` | `"open-picker"` |
| 143 | `TraySpec::new("dev.mich.color-picker", "Color Picker", tray_icon())` | `TraySpec::new("dev.mich.pick-me", "Pick Me", tray_icon())` |
| 144 | `.tooltip("Color Picker — open with the shortcut or this icon")` | `.tooltip("Pick Me — open with the shortcut or this icon")` |
| 159 | `eprintln!("color-picker: tray unavailable: {err}");` | `eprintln!("pick-me: tray unavailable: {err}");` |
| 176 | `TrayItem::action("open", "Open Color Picker"),` | `TrayItem::action("open", "Open Pick Me"),` |

`src/capture.rs:106`:

```rust
    std::env::temp_dir().join(format!("pick-me-{tag}-{}-{nanos}.png", std::process::id()))
```

`src/picker.rs:189`:

```rust
                eprintln!("pick-me: {err}");
```

`src/ipc.rs:3` (module doc):

```rust
//! The menubar app owns the tray and overlays. A second launch (`pick-me --toggle`, from a
```

- [ ] **Step 5: Run the tests**

Run: `cargo test`

Expected: PASS, including `the_socket_is_named_after_the_app`.

- [ ] **Step 6: Verify no old identity strings remain**

Run:

```sh
grep -rn "color-picker\|Color Picker\|color_picker" src Cargo.toml
```

Expected: no output.

- [ ] **Step 7: Commit**

```bash
git add src/main.rs src/ipc.rs src/capture.rs src/picker.rs
git commit -m "refactor: rename the app id, socket and titles to pick-me"
```

---

### Task 3: Rename the desktop entry and add the launcher icon

**Files:**
- Delete: `packaging/dev.mich.color-picker.desktop`
- Create: `packaging/dev.mich.pick-me.desktop`
- Create: `packaging/icon.py`
- Create: `assets/pick-me.svg` (generated by `packaging/icon.py`)

**Interfaces:**
- Consumes: the app id and binary name from Tasks 1 and 2.
- Produces: `packaging/dev.mich.pick-me.desktop` and `assets/pick-me.svg`, both installed by the formula in Task 7.

- [ ] **Step 1: Write the desktop entry**

Create `packaging/dev.mich.pick-me.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=Pick Me
Comment=Pick and copy colors, including from the screen
Exec=pick-me --toggle
Icon=pick-me
Terminal=false
Categories=Graphics;
Keywords=color;picker;eyedropper;hex;
StartupWMClass=dev.mich.pick-me
```

- [ ] **Step 2: Remove the old desktop entry**

```bash
git rm packaging/dev.mich.color-picker.desktop
```

- [ ] **Step 3: Add the icon generator**

Create `packaging/icon.py`. It draws the same hue wheel the tray builds in
`src/main.rs::tray_icon`, at the same geometry (44×44, white centre, hue ring):

```python
#!/usr/bin/env python3
"""Regenerate assets/pick-me.svg. Run from the repository root."""

import colorsys
import math
import pathlib

SIZE = 44.0
CENTRE = SIZE / 2
INNER, OUTER = 6.0, 19.5
SEGMENTS = 36
GAP_DEGREES = 0.35


def point(radius: float, angle: float) -> tuple[float, float]:
    return CENTRE + radius * math.cos(angle), CENTRE + radius * math.sin(angle)


def wedge(index: int) -> str:
    start = math.radians(360 * index / SEGMENTS + GAP_DEGREES)
    end = math.radians(360 * (index + 1) / SEGMENTS - GAP_DEGREES)
    hue = 360 * (index + 0.5) / SEGMENTS
    r, g, b = colorsys.hsv_to_rgb(hue / 360.0, 0.8, 1.0)
    fill = "#%02x%02x%02x" % (round(r * 255), round(g * 255), round(b * 255))
    x0, y0 = point(INNER, start)
    x1, y1 = point(OUTER, start)
    x2, y2 = point(OUTER, end)
    x3, y3 = point(INNER, end)
    path = (
        f"M{x0:.2f} {y0:.2f} L{x1:.2f} {y1:.2f} "
        f"A{OUTER:.2f} {OUTER:.2f} 0 0 1 {x2:.2f} {y2:.2f} "
        f"L{x3:.2f} {y3:.2f} A{INNER:.2f} {INNER:.2f} 0 0 0 {x0:.2f} {y0:.2f} Z"
    )
    return f'  <path fill="{fill}" d="{path}"/>'


def main() -> None:
    lines = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 44 44" width="44" height="44">']
    lines.extend(wedge(index) for index in range(SEGMENTS))
    lines.append('  <circle cx="22" cy="22" r="6" fill="#ffffff"/>')
    lines.append("</svg>")
    out = pathlib.Path("assets/pick-me.svg")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
```

- [ ] **Step 4: Generate the icon and check it**

```bash
python3 packaging/icon.py && head -2 assets/pick-me.svg && tail -2 assets/pick-me.svg
```

Expected: the first line is the `<svg …>` element with `viewBox="0 0 44 44"`, the last lines are the white centre circle and `</svg>`; `assets/pick-me.svg` is roughly 4 KB.

- [ ] **Step 5: Validate the SVG parses**

```bash
python3 -c "import xml.etree.ElementTree as E; E.parse('assets/pick-me.svg'); print('ok')"
```

Expected: `ok`.

- [ ] **Step 6: Commit**

```bash
git add packaging/dev.mich.pick-me.desktop packaging/icon.py assets/pick-me.svg
git commit -m "feat: ship the pick-me desktop entry and launcher icon"
```

---

### Task 4: Add `--version`

**Files:**
- Modify: `src/main.rs:56-61` (top of `main`), and append a `mod tests`

**Interfaces:**
- Consumes: `env!("CARGO_PKG_NAME")` and `env!("CARGO_PKG_VERSION")` from Task 1.
- Produces: `fn version_line() -> String` returning `"pick-me 0.1.0"`, and `fn asks_for_version(args: &[String]) -> bool`. `brew test` runs `pick-me --version` and matches the version substring.

- [ ] **Step 1: Write the failing tests**

Append to `src/main.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_line_names_the_app_and_its_version() {
        assert_eq!(version_line(), format!("pick-me {}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn only_the_version_flags_ask_for_a_version() {
        let args = |rest: &[&str]| {
            std::iter::once("pick-me".to_string())
                .chain(rest.iter().map(|arg| arg.to_string()))
                .collect::<Vec<_>>()
        };
        assert!(asks_for_version(&args(&["--version"])));
        assert!(asks_for_version(&args(&["-V"])));
        assert!(!asks_for_version(&args(&[])));
        assert!(!asks_for_version(&args(&["--toggle"])));
        // The version flag wins even when a command flag rides along.
        assert!(asks_for_version(&args(&["--version", "--toggle"])));
    }
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test version`

Expected: FAIL — `cannot find function version_line`.

- [ ] **Step 3: Implement both helpers and wire them into `main`**

At the top of `src/main.rs`, above `fn main()`:

```rust
/// The line `--version` prints. `brew test` matches the version inside it.
fn version_line() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

/// `--version` wins over every other flag, so asking for the version can never open a panel
/// or talk to a running instance.
fn asks_for_version(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--version" || arg == "-V")
}
```

Then, as the first statements of `main`, before `is_headless()` and before the socket probe:

```rust
fn main() {
    rune::set_app_id("dev.mich.pick-me");
    let args: Vec<String> = std::env::args().collect();
    if asks_for_version(&args) {
        println!("{}", version_line());
        return;
    }
    if is_headless() {
        preview();
        return;
    }
```

- [ ] **Step 4: Run the tests**

Run: `cargo test`

Expected: PASS, including both new tests.

- [ ] **Step 5: Check the binary**

```bash
cargo run --quiet -- --version
```

Expected: `pick-me 0.1.0`, and no window, tray, or panel appears.

- [ ] **Step 6: Commit**

```bash
git add src/main.rs
git commit -m "feat: add --version"
```

---

### Task 5: Prune the docs

**Files:**
- Rewrite: `README.md`
- Modify: `AGENTS.md` (rename only)
- Modify: `docs/spec.md` (rename only)

**Interfaces:**
- Consumes: the names and paths from Tasks 1–3.
- Produces: nothing code-facing.

- [ ] **Step 1: Rewrite the README**

Replace the whole of `README.md` with:

````markdown
# Pick Me

A menubar color picker built with [Rune](https://github.com/anomalyco/rune). It lives in the
tray/menu bar, opens from a global shortcut or a compositor key binding, and picks colors from
anywhere on screen.

- Saturation/value square, hue bar, and an editable hex field
- Copy HEX, RGB, or HSL with one click
- Screen eyedropper with a live magnifier loupe
- Follows the system light/dark theme
- Single instance: later launches drive the running app over a Unix socket

## Install

```sh
brew install mseptirymen/tap/pick-me
```

Open it with **Ctrl+Alt+C** (**⌃⌥C** — Control+Option+C — on macOS) or from the tray icon.
````

- [ ] **Step 2: Rename the paths in `AGENTS.md`**

Three replacements, keeping every sentence otherwise intact:

```sh
sed -i \
  -e 's|\./target/debug/color-picker --open|./target/debug/pick-me --open|' \
  -e 's|`color-picker --toggle`, `--open`, `--pick`|`pick-me --toggle`, `--open`, `--pick`|' \
  -e 's|/path/to/color-picker --toggle|/path/to/pick-me --toggle|' \
  AGENTS.md
```

- [ ] **Step 3: Rename the paths in `docs/spec.md`**

```sh
sed -i \
  -e 's|color-picker\.sock|pick-me.sock|g' \
  -e 's|color-picker --toggle|pick-me --toggle|g' \
  -e 's|color-picker --open|pick-me --open|g' \
  -e 's|color-picker --pick|pick-me --pick|g' \
  -e 's|dev\.mich\.color-picker|dev.mich.pick-me|g' \
  -e 's|/path/to/color-picker|/path/to/pick-me|g' \
  -e 's|^# Color Picker — design$|# Pick Me — design|' \
  docs/spec.md
```

- [ ] **Step 4: Verify nothing outside the formula and the spec doc still says color-picker**

Run:

```sh
grep -rn "color-picker\|Color Picker" --include=*.rs --include=*.toml --include=*.md --include=*.desktop --include=*.py . \
  | grep -v "^./target" | grep -v "docs/superpowers"
```

Expected: no output. Any hit is a missed rename in Tasks 1–3, not a docs problem.

- [ ] **Step 5: Commit**

```bash
git add README.md AGENTS.md docs/spec.md
git commit -m "docs: prune the readme to description and install"
```

---

### Task 6: Add the release workflow

**Files:**
- Create: `.github/workflows/release.yml`

**Interfaces:**
- Consumes: the tag naming convention from the spec, the formula path from Task 7.
- Produces: outputs `version` from the `verify` job; publishes `packaging/homebrew/pick-me.rb` to `mseptirymen/homebrew-tap` as `Formula/pick-me.rb`.

- [ ] **Step 1: Write the workflow**

Create `.github/workflows/release.yml`:

```yaml
name: release

on:
  push:
    branches: [main]
    paths:
      - packaging/homebrew/pick-me.rb
  workflow_dispatch:

permissions:
  contents: read

jobs:
  verify:
    runs-on: ubuntu-latest
    outputs:
      version: ${{ steps.check.outputs.version }}
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - id: check
        run: |
          set -euo pipefail
          formula=packaging/homebrew/pick-me.rb
          tag=$(grep -o 'refs/tags/v[0-9][0-9.]*' "$formula" | head -1 | sed 's|refs/tags/||')
          if [ -z "$tag" ]; then
            echo "no vX.Y.Z tag in the formula url"
            exit 1
          fi
          version=${tag#v}
          want=$(grep -o 'sha256 "[0-9a-f]\{64\}"' "$formula" | head -1 | tr -d '"' | cut -d' ' -f2)
          if [ -z "$want" ]; then
            echo "the formula has no sha256"
            exit 1
          fi
          if ! git ls-remote --exit-code --tags origin "refs/tags/${tag}" > /dev/null; then
            echo "tag ${tag} is not pushed"
            exit 1
          fi
          url="https://github.com/${GITHUB_REPOSITORY}/archive/refs/tags/${tag}.tar.gz"
          curl -fsSL "$url" -o /tmp/pick-me.tar.gz
          got=$(sha256sum /tmp/pick-me.tar.gz | cut -d' ' -f1)
          if [ "$got" != "$want" ]; then
            echo "sha256 mismatch: formula $want, tarball $got"
            exit 1
          fi
          cargo_version=$(tar -xOf /tmp/pick-me.tar.gz --wildcards '*/Cargo.toml' \
            | sed -n 's/^version = "\(.*\)"$/\1/p' | head -1)
          if [ "$cargo_version" != "$version" ]; then
            echo "the tag is ${version} but the tarball's Cargo.toml is ${cargo_version}"
            exit 1
          fi
          echo "version=${version}" >> "$GITHUB_OUTPUT"

  build:
    needs: verify
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, macos-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - name: System dependencies
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            pkg-config libwayland-dev libxkbcommon-dev libvulkan-dev \
            libx11-dev libxcursor-dev libxi-dev libxrandr-dev
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - run: cargo build --release --locked

  publish:
    needs: [verify, build]
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Copy the formula into the tap
        env:
          TAP_TOKEN: ${{ secrets.TAP_TOKEN }}
          VERSION: ${{ needs.verify.outputs.version }}
        run: |
          set -euo pipefail
          if [ -z "${TAP_TOKEN:-}" ]; then
            echo "the TAP_TOKEN secret is missing"
            exit 1
          fi
          git clone "https://x-access-token:${TAP_TOKEN}@github.com/mseptirymen/homebrew-tap.git" tap
          mkdir -p tap/Formula
          cp packaging/homebrew/pick-me.rb tap/Formula/pick-me.rb
          cd tap
          git config user.name "pick-me release"
          git config user.email "release@users.noreply.github.com"
          git add Formula/pick-me.rb
          if git diff --cached --quiet; then
            echo "the tap already has this formula"
            exit 0
          fi
          git commit -m "pick-me ${VERSION}"
          if ! git push origin HEAD:main; then
            git pull --rebase origin main
            git push origin HEAD:main
          fi
```

- [ ] **Step 2: Check the YAML parses**

```bash
python3 -c "import yaml,sys; yaml.safe_load(open('.github/workflows/release.yml')); print('ok')"
```

Expected: `ok`. If PyYAML is missing, `ruby -ryaml -e 'YAML.load_file(".github/workflows/release.yml"); puts "ok"'`.

- [ ] **Step 3: Dry-run the verify script locally against a stand-in formula**

Until Task 7 writes the real formula, prove the script's parsing with a temporary copy:

```bash
mkdir -p /tmp/opencode/verify && cat > /tmp/opencode/verify/pick-me.rb <<'RUBY'
class PickMe < Formula
  url "https://github.com/mseptirymen/pick-me/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"
end
RUBY
grep -o 'refs/tags/v[0-9][0-9.]*' /tmp/opencode/verify/pick-me.rb | head -1 | sed 's|refs/tags/||'
grep -o 'sha256 "[0-9a-f]\{64\}"' /tmp/opencode/verify/pick-me.rb | head -1 | tr -d '"' | cut -d' ' -f2
```

Expected: `v0.1.0` then the 64 zeroes. This proves the tag and sha extraction, which is the part that fails silently in CI.

- [ ] **Step 4: Commit**

```bash
git add .github/workflows/release.yml
git commit -m "ci: verify and publish the formula on release"
```

---

### Task 7: First release, tap, and install check

This task runs after the branch is merged to `main`, because the checksum only exists once the tag is pushed. It is gated on the user's go-ahead; do not push tags, create repositories, or set secrets without it.

**Files:**
- Create: `packaging/homebrew/pick-me.rb`
- Create (in the tap repo): `README.md`

**Interfaces:**
- Consumes: Task 6's workflow trigger on `packaging/homebrew/pick-me.rb`.
- Produces: the published `Formula/pick-me.rb` in `mseptirymen/homebrew-tap`, installable as `brew install mseptirymen/tap/pick-me`.

- [ ] **Step 1: Create the tap repository**

```bash
gh repo create mseptirymen/homebrew-tap --public \
  --description "Homebrew formulae for Pick Me"
```

Then write its `README.md`:

````markdown
# Homebrew tap for Pick Me

```sh
brew install mseptirymen/tap/pick-me
```

`Formula/pick-me.rb` is generated from
[mseptirymen/pick-me](https://github.com/mseptirymen/pick-me), where it lives at
`packaging/homebrew/pick-me.rb`. Edits made here are overwritten on the next release; change
it upstream instead.
````

Commit and push it.

- [ ] **Step 2: Add the tap token**

```bash
gh secret set TAP_TOKEN --repo mseptirymen/pick-me --body "$(gh auth token)"
```

This reuses the `gh` login, which expires. Note in the reply that a long-lived token should replace it before the first release after it expires.

- [ ] **Step 3: Tag the release**

```bash
git checkout main && git pull
git tag -a v0.1.0 -m "pick-me 0.1.0"
git push origin v0.1.0
```

- [ ] **Step 4: Record the tarball checksum**

```bash
curl -fsSL https://github.com/mseptirymen/pick-me/archive/refs/tags/v0.1.0.tar.gz | sha256sum
```

Copy the 64 hex characters into the formula you write in the next step.

- [ ] **Step 5: Write the formula**

Create `packaging/homebrew/pick-me.rb`, substituting the checksum from Step 4:

```ruby
class PickMe < Formula
  desc "Menubar color picker that picks colors from anywhere on screen"
  homepage "https://github.com/mseptirymen/pick-me"
  url "https://github.com/mseptirymen/pick-me/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "<the checksum from step 4>"
  license "MIT"

  livecheck do
    url :stable
    strategy :github_latest
  end

  depends_on "git" => :build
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
    linux = <<~EOS
      Screen capture needs a tool for your compositor: grim (wlroots and Hyprland) or
      spectacle (KDE) from your distribution, or ImageMagick's import on X11
      (brew install imagemagick).

      The tray needs a StatusNotifier host. If the app shows no icon, check that one is
      running.

      The desktop entry is installed now. Log out and back in, or restart the portal,
      so it is picked up and Ctrl+Alt+C is registered.

      Nothing starts at login. Start pick-me once, or bind it yourself, for example in
      Hyprland:

        hl.bind("CTRL + ALT + C", hl.dsp.exec_cmd("pick-me --toggle"))
    EOS
    macos = <<~EOS
      Screen capture needs Screen Recording permission, granted on first use.

      That permission is tied to the binary's path, so brew upgrade may ask again.

      Nothing starts at login. Add pick-me to Login Items to start it at login.
    EOS
    on_macos { puts macos }
    on_linux { puts linux }
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/pick-me --version")
  end
end
```

- [ ] **Step 6: Commit the formula, which is what publishes it**

```bash
git add packaging/homebrew/pick-me.rb
git commit -m "chore: add the homebrew formula for 0.1.0"
git push
```

- [ ] **Step 7: Watch the workflow**

```bash
gh run watch --repo mseptirymen/pick-me
```

Expected: `verify`, `build` (both platforms), then `publish` green, and `Formula/pick-me.rb` present in the tap:

```bash
gh api repos/mseptirymen/homebrew-tap/contents/Formula/pick-me.rb --jq .name
```

- [ ] **Step 8: Install from the tap on this machine**

```bash
brew tap mseptirymen/tap
brew install pick-me
pick-me --version
```

Expected: `pick-me 0.1.0`. The build takes several minutes; `rust` is installed as a build dependency.

- [ ] **Step 9: Verify the installed app**

```bash
ls "$(brew --prefix)/share/applications/dev.mich.pick-me.desktop"
ls "$(brew --prefix)/share/icons/hicolor/scalable/apps/pick-me.svg"
timeout 10 pick-me --open
pick-me --toggle
```

Expected: both files exist; the panel appears; `--toggle` reaches the running instance and closes it. If the binary cannot find Homebrew's `libxkbcommon` or `wayland` at startup, the formula needs `patchelf --set-rpath` on the installed binary — fix it in the formula and re-release.

- [ ] **Step 10: Verify the desktop entry and the portal action**

```bash
hyprctl globalshortcuts | grep pick-me
```

Expected: `dev.mich.pick-me:open-picker`. The launcher shows **Pick Me** with the hue-wheel icon.

- [ ] **Step 11: Run Homebrew's own checks**

```bash
brew test pick-me
brew audit --strict pick-me
```

Expected: both clean. Fix any audit complaint in `packaging/homebrew/pick-me.rb`, commit, and let the workflow republish.

- [ ] **Step 12: Write the release notes**

Tag `v0.1.0` on GitHub with:

````markdown
pick-me 0.1.0 — first release under the new name.

`brew install mseptirymen/tap/pick-me`

If you ran the old `color-picker` build: remove `~/.local/share/applications/dev.mich.color-picker.desktop`
and update any binding that points at `color-picker --toggle` to `pick-me --toggle`. The
socket is renamed too, so restart the app after upgrading.
````
