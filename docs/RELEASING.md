# Releasing

Two pipelines do the work; three things are manual. This is the whole cycle.

## 1. Work on a branch

```sh
git checkout -b feat/whatever
```

Required checks before you commit:

```sh
cargo test                                          # 27 tests, no network
cargo run -- --snap target/panel.png --scene default # renders the panel headlessly
timeout 10 ./target/debug/pick-me --open             # live run; kill it after
```

Rules that are not up for discussion (see `AGENTS.md`): never `KeyPolicy::Exclusive`, never change
the shortcut away from `ctrl+alt+c`, always release keys when an overlay hides.

Commit with Conventional Commits, staging only the files you changed.

## 2. Let CI check the branch

Push it and open a PR. `.github/workflows/ci.yml` runs `cargo test` on Ubuntu and, on `main`, a
release guard that fails if `Cargo.toml` is ahead of the version the formula publishes. That guard is
the thing that stops a release from silently shipping the previous version.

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

Wait for that push's `ci` run to finish **green** before tagging. The release guard compares
`Cargo.toml` with the formula only once the tag exists, so a tag pushed while the bump's run is
still in flight makes the guard see the new tag and the old formula and fail. With the tag absent,
the guard has nothing to match and passes.

## 4. Tag it

Only after the version-bump run is green:

```sh
git tag -a v0.1.2 -m "pick-me 0.1.2"
git push origin v0.1.2
```

The tag starts `.github/workflows/binaries.yml`. It builds x86_64 and aarch64 Linux, packages
`pick-me-0.1.2-<target>.tar.gz`, writes per-artifact `.sha256` files, merges them into `SHA256SUMS`,
attaches `install.sh`, and creates the GitHub release with generated notes. This job never touches the
tap.

## 5. Publish the formula

The formula carries the checksum of the tag tarball, and that tarball only exists now that the tag is
pushed. That is why this step comes after step 4.

```sh
curl -fsSL https://github.com/mseptirymen/pick-me/archive/refs/tags/v0.1.2.tar.gz | sha256sum
```

Put that value and the new tag into `packaging/homebrew/pick-me.rb`, then:

```sh
git add packaging/homebrew/pick-me.rb && git commit -m "chore: publish 0.1.2 in the formula"
git push
```

`.github/workflows/release.yml` runs on that push. It checks that the tag exists, that the checksum
matches the tarball, and that the tarball's `Cargo.toml` says the same version. Then it compiles on
Ubuntu and macOS and copies the formula into `mseptirymen/homebrew-tap`. A mismatch fails before the
tap is touched.

## 6. Write real notes

The release exists with generated notes, which are just a commit list.

```sh
gh release edit v0.1.2 --notes "…"
```

Say what changed, and say loudly if an install has to be redone (`brew upgrade`, or re-run the
installer) or if anything about the app id, socket, or desktop entry moved.

## 7. Verify the installs

Both channels, because they fail differently. Re-running the installer *is* the Linux update path,
so this also proves upgrades work:

```sh
sh -c "$(curl -fsSL https://raw.githubusercontent.com/mseptirymen/pick-me/main/install.sh)"
brew upgrade pick-me
```

Then:

```sh
pick-me --version
pick-me --install-desktop-entry   # brew only; the installer does this for you
```

## What is automatic

| Step | Who |
| --- | --- |
| Version bump, tag, formula checksum, release notes | you |
| Linux binaries, checksums, installer upload | `binaries.yml` on the tag |
| Formula verification and publication to the tap | `release.yml` on the formula push |
| Dependency resolution, tests | `ci.yml` on every push |

## When it goes wrong

- **`verify` fails on the checksum** — the tag tarball changed, almost always because the repository
  was renamed. Recompute, or cut a new version; never edit the sha in the tap.
- **`verify` says the tarball's `Cargo.toml` disagrees with the tag** — the tag was cut on a commit
  where the version bump had not merged.
- **`publish` fails on `TAP_TOKEN`** — the fine-grained token expired or was revoked. Make a new one
  scoped to the tap with `Contents: Read and write`, then
  `gh secret set TAP_TOKEN --repo mseptirymen/pick-me`.
- **`release-guard` fails on `main`** — the formula lags `Cargo.toml`. Either finish the release or
  revert the bump.
- **A bad release is already published** — cut the next patch. Do not move a published tag: the
  checksum in the formula and every install depend on it.

## Things that are easy to forget

- **Queued for the next release:** drop the per-asset `.sha256` files. `SHA256SUMS` is the only
  checksum anyone consumes, so the `sums` job should download both tarballs and compute the
  checksums itself instead of merging the two intermediate files. That takes the release from six
  assets to four. A note is left at the step in `.github/workflows/binaries.yml`.
- The tap's `Formula/pick-me.rb` is generated. Change it here, never there.
- Actions are pinned to commit SHAs. Bump one deliberately and update the trailing comment.
- The app owns its desktop entry. Nothing else should write `dev.mich.pick-me.desktop`; a keg is
  outside `XDG_DATA_DIRS`, which is why `pick-me --install-desktop-entry` exists.
