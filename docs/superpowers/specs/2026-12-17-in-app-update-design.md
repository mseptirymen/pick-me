# In-app updates from the settings window

## Goal

Let a user on an installed Pick Me update to the latest GitHub release from the settings window,
without typing the `install.sh` command again.

- Checking for a release happens when the settings window opens (read-only) and on demand from
  a small refresh icon in the sidebar footer (and the narrow layout's footer).
- An update is **never installed without an explicit user action**: the footer offers an Update
  action, which replaces the settings content with an update modal showing the version number,
  release date and release notes in a nested card. `Update now` starts the install; `Cancel`
  returns to the settings.
- After download, verification and install, the app restarts itself automatically into the new
  version.
- The process is Linux-only, matching distribution, and never opens a terminal window: child
  tools run with piped stdio and no shell.

## Flow and UI

The sidebar footer currently holds `Pick Me` and `v0.3.0`. It becomes the update surface, and
the narrow card footer (which shows the version today) mirrors the same controls so the feature
works without a sidebar.

- **Default:** app name, version, and a small refresh icon button labelled “Check for updates”.
- **Checking:** the refresh icon spins in place while a check is in flight (no status text, so the
  footer does not shift layout); the button is disabled.
- **Up to date:** a manual check shows “Up to date” next to the icon; the automatic check on open
  stays quiet.
- **Update available:** a compact `Update to 0.4.0` action appears with the version.
- **Modal:** clicking Update replaces the settings window content (not a second OS window) with a
  modal card: update number (`Pick Me 0.4.0`), formatted release date, and the release body
  rendered as Markdown with `rune_kit::Markdown` inside a nested scrollable card. Actions are
  **Update now** and **Cancel**. `Update now` runs download → verify → install → restart with
  status text (“Downloading 0.4.0…”, “Installing…”, “Restarting…”); Cancel returns to the
  settings panel unchanged.
- **Errors:** short user-readable messages in the footer or modal, styled like existing
  settings/shortcut errors. Automatic-check failures stay quiet; manual-check and install
  failures are shown until retried or dismissed. Once an install starts it runs to completion;
  closing the settings window while idle returns to the normal panel state and resets the modal.

## Update engine (`src/update.rs`)

No new crates. Downloading and unpacking use the same external tools the installer already
relies on: `curl` and `tar`.

### Check

- Runs a background thread that invokes
  `curl -fsSL https://api.github.com/repos/mseptirymen/pick-me/releases/latest`.
- Parses `tag_name`, `published_at` and `body` with a small tested JSON string/field reader.
  Release notes are unescaped properly (`\n`, `\"`, `\uXXXX`, etc.).
- Strips the leading `v`, requires a numeric `MAJOR.MINOR.PATCH` version, and compares semver
  components against `env!("CARGO_PKG_VERSION")`. Only a strictly newer version is offered.
- Results are pushed to `Shell` through an attached `AppHandle<Shell>` update. Only one
  operation runs at a time; a generation counter drops stale results from an earlier check.

### Download, verify and install

- On `Update now`, the worker picks the target triple from the host architecture
  (`x86_64-unknown-linux-gnu` or `aarch64-unknown-linux-gnu`, the names `install.sh` uses).
- Creates a unique private (`0700`) temp directory under the system temp dir with a cleanup
  guard.
- Downloads the tarball and the release's `SHA256SUMS` into it with `curl -fsSL` plus HTTPS-only,
  redirect, timeout and size limits.
- Verifies checksums in Rust: SHA-256 is implemented in-crate (tested against standard vectors);
  the `SHA256SUMS` line must match the exact expected filename and 64 hex characters, fail
  closed on missing, malformed or duplicate lines. A mismatch is an error.
- Extracts with `tar -xzf` and verifies the archive contains a regular `pick-me` file whose
  canonical path is inside the temp directory. Before extracting, the archive's member list is
  checked against the expected contents (`<name>/`, `<name>/pick-me`, `<name>/LICENSE`) so
  absolute paths, `..` and link/device entries are rejected.
- Stages the new binary beside the current executable as `.pick-me.new.<pid>` using
  `create_new` (does not follow an existing symlink) and sets mode 0755. Refuses to update and
  reports an error if the executable's directory is not writable — no `sudo` and no privilege
  escalation.
- Refreshes the desktop entry and icon in-process with `desktop::install`, keeping the current
  executable path, after staging and before the rename, so a desktop-entry failure removes the
  staging file and aborts with the old binary intact.
- Renames the staged binary over the current executable. The rename leaves the running process
  on its old inode, matching `install.sh`.
- On any failure the old binary and desktop entry remain intact; temp and staging files are
  removed.

### Restart

- After a successful install, the worker spawns the known installed executable path with no
  arguments and `PICK_ME_RESTART_AFTER=<old pid>` in the environment, then quits. The new process
  waits for `/proc/<old pid>` to disappear (up to 30 seconds) so the single-instance socket, tray
  and shortcuts are released before it starts.
- `Tx::relaunch` is not used: after the rename it resolves `/proc/self/exe` to the deleted old
  inode.
- The new process starts normally into the tray (without reopening the settings window), and
  shortcuts and tray come back from the normal startup path.

## Safety against injection

The updater treats network data as untrusted input:

- Never runs a shell. `curl` and `tar` are spawned via `Command::new` with fixed argument
  vectors; release fields are never parsed as shell words.
- `tag_name` must be digits and dots only before it is used anywhere. Asset names are built from
  that validated version plus a hardcoded target triple, never from API-provided asset lists.
  Paths containing `/`, `..`, whitespace or a leading `-` are rejected.
- URLs are constructed only from the fixed GitHub repository base plus validated components;
  curl gets `--proto =https --proto-redir =https`.
- Curl/tar invocations use explicit option ordering and `--` where needed; no raw stderr is
  shown in the UI.
- Temporary and staging paths use unpredictable per-run names and `create_new`/private
  directories to avoid symlink clobbering.
- The update path does not elevate privileges; system-wide installs fail with a message rather
  than prompting for root.

Trust boundary: `SHA256SUMS` comes from the same GitHub release, so it protects against
corruption, truncation and spoofed assets, not a compromised GitHub account or repository that
replaces both tarball and checksum. No auto-update (the user must click Update and then Update
now) limits that exposure. Signed releases (minisign/cosign in `binaries.yml`, embedded public
key verification in the updater) are a planned follow-up.

## Wiring and state

`Shell` holds update state (`Idle`, `Checking`, `UpToDate`, `Available(Release)`,
`Downloading`, `Installing`, `Restarting`, `Failed`) plus the modal state. The panel's
settings-open path and the tray Settings item trigger a check when the window opens; background
workers report events through `AppHandle::update`, so the UI thread never blocks. The
headless preview and tests can render states by setting the Shell state directly; no test
touches the network.

## Testing

- `update`: semver parsing/comparison, JSON field extraction and unescaping, SHA-256 test
  vectors, `SHA256SUMS` parsing (valid, missing, malformed, duplicate, mismatch), target/asset
  naming, archive member allowlist.
- An injected command runner/process helper lets install tests assert exact argv and drive the
  full verify/extract/stage/replace pipeline against fixture files in a temp prefix, including
  checksum mismatch, missing binary, forbidden archive entries, read-only target and cleanup.
- Settings window UI tests: footer version/check icon states, update-available action, clicking
  it opens the modal with version/date/notes, Cancel returns to settings, Update now triggers
  the install callback, error display, and narrow-layout fit inside the card.
- Existing tests keep passing; `cargo run -- --snap target/panel.png --scene settings` renders
  the settings preview; a short live run checks the settings footer without touching network
  unless clicked.

## Docs

Update `README.md` (the To update section mentions the settings window update flow; installer
remains for fresh installs), `AGENTS.md` (updater module and safety rules), and release notes
guidance if needed.

## Out of scope

- Release signing and key management (follow-up).
- Non-Linux platforms.
- Downgrades, prereleases, automatic/background installs, or channel selection.
- Uninstalling from the settings window.
- Changes to `install.sh` behavior.
