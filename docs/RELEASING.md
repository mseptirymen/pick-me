# Releasing

One pipeline does the work; three things are manual. This is the whole cycle.

## 1. Work on a branch

```sh
git checkout -b feat/whatever
```

Required checks before you commit:

```sh
cargo test                                          # tests, no network
cargo run -- --snap target/panel.png --scene default # renders the panel headlessly
timeout 10 ./target/debug/pick-me --open             # live run; kill it after
```

Rules that are not up for discussion (see `AGENTS.md`): never `KeyPolicy::Exclusive`, never change
the shortcut away from `ctrl+alt+c`, always release keys when an overlay hides.

Commit with Conventional Commits, staging only the files you changed.

## 2. Let CI check the branch

Push it and open a PR. `.github/workflows/ci.yml` runs `cargo test` on Ubuntu.

Merge however you like — a merge commit keeps the history readable.

## 3. Choose the version

Patch for fixes, minor for features, major when the app id, the socket, or the CLI change. The project
is pre-1.0, so breaking changes are allowed, but they are still a minor bump and belong in the notes.

```sh
# edit Cargo.toml, then let cargo update the lock
cargo build
git add Cargo.toml Cargo.lock && git commit -m "chore: release 0.1.2"
git push
```

Wait for that push's `ci` run to finish **green** before tagging, so the tag never points at a
commit CI has not checked.

## 4. Tag it

Only after the version-bump run is green:

```sh
git tag -a v0.1.2 -m "pick-me 0.1.2"
git push origin v0.1.2
```

The tag starts `.github/workflows/binaries.yml`. It builds x86_64 and aarch64 Linux, packages
`pick-me-0.1.2-<target>.tar.gz`, writes per-artifact `.sha256` files, merges them into `SHA256SUMS`,
attaches `install.sh`, and creates the GitHub release with generated notes.

## 5. Write real notes

The release exists with generated notes, which are just a commit list. Replace them with a
changelog split into **New**, **Changes**, and **Fixes** in that order; omit a section only when
it has no entries.

```sh
gh release edit v0.1.2 --notes "$(cat <<'EOF'
## New
- ...

## Changes
- ...

## Fixes
- ...
EOF
)"
```

Say what changed, and say loudly if an install has to be redone (re-run the installer) or if
anything about the app id, socket, or desktop entry moved. Preview the changelog in the pull
request body before the release is cut.

## 6. Verify the install

Re-running the installer still proves upgrades work:

```sh
curl -fsSL https://github.com/mseptirymen/pick-me/releases/latest/download/install.sh | sh
pick-me --version   # expect the version you just tagged; the installer also writes the desktop entry
```

Also check the in-app path once from an older installed copy: open Settings, confirm the footer
offers the new version, click **Update to x.y.z**, review the modal, choose **Update now**, and
confirm the restarted app is the new version (for example, `pick-me --version` prints the version
you just tagged).

## What is automatic

| Step | Who |
| --- | --- |
| Version bump, tag, release notes | you |
| Linux binaries, checksums, installer upload | `binaries.yml` on the tag |
| Dependency resolution, tests | `ci.yml` on every push |

## When it goes wrong

- **The release assets' `Cargo.toml` disagrees with the tag** — the tag was cut on a commit where
  the version bump had not merged. Cut a new version; do not move the tag.
- **A bad release is already published** — cut the next patch. Do not move a published tag: the
  checksum in `SHA256SUMS` and every install depend on it.

## Things that are easy to forget

- **Queued for the next release:** drop the per-asset `.sha256` files. `SHA256SUMS` is the only
  checksum anyone consumes, so the `sums` job should download both tarballs and compute the
  checksums itself instead of merging the two intermediate files. That takes the release from six
  assets to four. A note is left at the step in `.github/workflows/binaries.yml`.
- Actions are pinned to commit SHAs. Bump one deliberately and update the trailing comment.
- The app owns its desktop entry. Nothing else should write `dev.mich.pick-me.desktop`;
  `pick-me --install-desktop-entry` exists because a desktop file in a package prefix outside
  `XDG_DATA_DIRS` is invisible to the launcher and the portal.
