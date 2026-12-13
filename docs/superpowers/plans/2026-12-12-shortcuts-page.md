# Shortcuts Page Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the settings window a Shortcuts page whose recorder sets an app-owned global pick shortcut, bound through Hyprland's `xx_hotkey_manager_v1` where available and through Rune's global shortcut elsewhere, so the chord works only while Pick Me runs.

**Architecture:** A controller thread owns one backend and a command channel. On Hyprland it runs a small Wayland client (calloop + `wayland-client`) that commits the chord to the compositor; elsewhere it registers through `AppHandle::register_shortcut_named`. Outcomes come back to the settings window as `ShortcutEvent`s that update the recorder, the snapshot and `settings.txt`. The window's new pane records with rune-kit's `ShortcutRecorder`.

**Tech Stack:** Rust 2024, rune + rune-kit (pinned rev `239089f`), `wayland-client` 0.31, `wayland-scanner` 0.31, `calloop` 0.13, `calloop-wayland-source` 0.3, `xkbcommon` 0.9.

**Spec:** `docs/superpowers/specs/2026-12-12-shortcuts-page-design.md`

## Global Constraints

- Never grab the keyboard exclusively: `KeyPolicy::OnDemand` everywhere (`AGENTS.md`).
- The default chord stays the literal Control chord `ctrl+alt+c` (not `mod`/Cmd on macOS).
- No compositor configuration is written and no `hyprctl` is shelled out to.
- The `Settings` struct stops being `Copy`; it becomes `Clone`.
- Persisted keys are `theme`, `default_copy`, `launch_on_startup`, `shortcut`.
- The app id for the compositor is `dev.mich.pick-me`; the shortcut description is `Pick a color from the screen`.
- Stage only the files a task touches; one commit per task at the end.

## Review Focus

- A chord the recorder accepts but the compositor's keymap cannot produce must be refused up front, not bound into silence. (Task 3, Task 5.)
- A denied rebind must leave the previous chord bound and shown; the window must not claim the new one. (Task 2, Task 5.)
- `shortcut=none` must survive a restart instead of falling back to the default. (Task 1.)
- While a chord is applying, further edits must not strand a binding; the old chord is released only after the new one is accepted. (Task 2, Task 4.)
- A revoked binding must not leave the window claiming a working chord, and must not be re-committed behind the user's back. (Task 5.)

---

### Task 1: Settings gain the shortcut

**Files:**
- Modify: `src/settings.rs`
- Modify: `src/picker.rs` (the `let settings = self.settings;` copies in `open_settings`/`push_settings_to_shell`)
- Test: `src/settings.rs` (inline `mod tests`)

**Interfaces:**
- Consumes: nothing new.
- Produces: `Settings.shortcut: Option<rune::Shortcut>`, `settings::default_shortcut() -> rune::Shortcut`; `Settings: Clone` (no longer `Copy`); `encode`/`decode` for `shortcut=<chord>` and `shortcut=none`.

- [ ] **Step 1: Write the failing tests**

Add to `src/settings.rs` tests:

```rust
#[test]
fn a_shortcut_round_trips_and_none_is_kept() {
    let chord: rune::Shortcut = "ctrl+alt+k".parse().unwrap();
    let settings = Settings { shortcut: Some(chord.clone()), ..Settings::default() };
    assert!(settings.encode().contains("shortcut=ctrl+alt+k"));
    assert_eq!(Settings::decode(&settings.encode()), settings);

    let cleared = Settings { shortcut: None, ..Settings::default() };
    assert!(cleared.encode().contains("shortcut=none"));
    assert_eq!(Settings::decode(&cleared.encode()).shortcut, None, "none survives a reload");
}

#[test]
fn a_missing_or_unreadable_shortcut_falls_back_to_the_default() {
    assert_eq!(Settings::decode("theme=dark\n").shortcut, Some(default_shortcut()));
    assert_eq!(Settings::decode("shortcut=not a chord\n").shortcut, Some(default_shortcut()));
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test settings::tests::a_shortcut_round_trips settings::tests::a_missing_or_unreadable_shortcut`
Expected: FAIL — `Settings` has no `shortcut` field.

- [ ] **Step 3: Implement the field and the codec**

In `src/settings.rs`:

```rust
use rune::Shortcut;

/// The built-in pick chord: a literal Control chord on every platform (`AGENTS.md`).
pub fn default_shortcut() -> Shortcut {
    "ctrl+alt+c".parse().expect("the built-in chord parses")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub theme: ThemeMode,
    pub default_copy: CopyKind,
    pub launch_on_startup: bool,
    pub shortcut: Option<Shortcut>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            default_copy: CopyKind::Hex,
            launch_on_startup: false,
            shortcut: Some(default_shortcut()),
        }
    }
}
```

`encode`:

```rust
let shortcut = match &self.shortcut {
    Some(chord) => chord.to_string(),
    None => "none".to_owned(),
};
format!(
    "theme={}\ndefault_copy={}\nlaunch_on_startup={}\nshortcut={}\n",
    self.theme.key(),
    self.default_copy.key(),
    self.launch_on_startup,
    shortcut
)
```

`decode`, inside the match:

```rust
"shortcut" => match value.trim() {
    "none" => settings.shortcut = None,
    text => {
        if let Ok(chord) = text.parse::<Shortcut>() {
            settings.shortcut = Some(chord);
        }
    }
},
```

- [ ] **Step 4: Fix the `Copy` sites**

`src/picker.rs`, in `open_settings` and `push_settings_to_shell`:

```rust
let settings = self.settings.clone();
```

Run `cargo build` and fix any remaining `cannot move out of ... which does not implement the Copy trait` errors with `.clone()`.

- [ ] **Step 5: Run the tests**

Run: `cargo test settings`
Expected: PASS, including the pre-existing settings tests.

- [ ] **Step 6: Commit**

```bash
git add src/settings.rs src/picker.rs
git commit -m "feat: persist a shortcut choice in settings"
```

---

### Task 2: The shortcut controller's state and events

**Files:**
- Create: `src/shortcut.rs`
- Modify: `src/main.rs` (register the module, `Shell` fields and helpers)
- Modify: `src/picker.rs` (`Panel::set_shortcut`)
- Modify: `src/settings_dialog.rs` (`sync_settings` keeps the recorder in step)
- Test: `src/shortcut.rs` (inline `mod tests`)

**Interfaces:**
- Consumes: `settings::Settings.shortcut`, `picker::persist_settings`.
- Produces:
  - `shortcut::Backend { Hypr, Rune }`
  - `shortcut::Command { Set(Option<rune::Shortcut>), Stop }`
  - `shortcut::Link { fn set(&self, Option<Shortcut>), backend: Backend }` (`Clone`)
  - `shortcut::ShortcutEvent { Applied(Option<Shortcut>), Denied { chord: Option<Shortcut>, message: String }, Revoked(String) }`
  - `Shell.shortcuts: Option<Link>`, `Shell.shortcut_applied: Option<Shortcut>`, `Shell.shortcut_pending: bool`, `Shell.shortcut_message: Option<String>`, `Shell.shortcut_recorder: rune_kit::ShortcutRecorderState`
  - `Shell::attach_shortcuts(link, chord)`, `Shell::on_shortcut_event(event)`
  - `Panel::set_shortcut(Option<Shortcut>)`

- [ ] **Step 1: Write the failing tests**

Create `src/shortcut.rs` with only this at first:

```rust
//! The app-owned pick shortcut: a command channel, the window's state machine, and the
//! backends that bind the chord (Wayland's client-managed hotkeys, or Rune elsewhere).

use std::sync::mpsc;

use rune::Shortcut;
use rune_kit::ShortcutRecorderState;

use crate::Shell;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::path::PathBuf;

    fn temp_config_home(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("pick-me-shortcut-{tag}-{}-{nanos}", std::process::id()))
    }

    fn chord(text: &str) -> Shortcut {
        text.parse().expect("a test chord")
    }

    #[test]
    fn an_applied_chord_becomes_the_shown_and_saved_one() {
        let config_home = temp_config_home("applied");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        shell.settings.shortcut = Some(chord("ctrl+alt+c"));
        shell.attach_shortcuts(test_link(), Some(chord("ctrl+alt+c")));

        shell.on_shortcut_event(ShortcutEvent::Applied(Some(chord("ctrl+alt+k"))));

        assert_eq!(shell.shortcut_applied, Some(chord("ctrl+alt+k")));
        assert_eq!(shell.shortcut_recorder.shortcut(), Some(&chord("ctrl+alt+k")));
        assert_eq!(Settings::load(&config_home).shortcut, Some(chord("ctrl+alt+k")));
        assert!(!shell.shortcut_pending);
        assert_eq!(shell.shortcut_message, None);
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn a_denied_chord_keeps_the_old_one_and_says_why() {
        let mut shell = Shell::default();
        shell.attach_shortcuts(test_link(), Some(chord("ctrl+alt+c")));
        shell.shortcut_pending = true;

        shell.on_shortcut_event(ShortcutEvent::Denied {
            chord: Some(chord("super+k")),
            message: "the compositor does not allow this key".into(),
        });

        assert_eq!(shell.shortcut_applied, Some(chord("ctrl+alt+c")), "the old chord stays");
        assert_eq!(shell.shortcut_recorder.shortcut(), Some(&chord("ctrl+alt+c")));
        assert_eq!(shell.shortcut_message.as_deref(), Some("the compositor does not allow this key"));
        assert!(!shell.shortcut_pending);
    }

    #[test]
    fn a_revoked_binding_is_reported_without_claiming_a_new_chord() {
        let mut shell = Shell::default();
        shell.attach_shortcuts(test_link(), Some(chord("ctrl+alt+c")));
        shell.on_shortcut_event(ShortcutEvent::Revoked("the compositor withdrew it".into()));
        assert_eq!(shell.shortcut_applied, Some(chord("ctrl+alt+c")));
        assert_eq!(shell.shortcut_message.as_deref(), Some("the compositor withdrew it"));
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test shortcut::tests`
Expected: FAIL — no `shortcut` module / `attach_shortcuts` / `on_shortcut_event`.

- [ ] **Step 3: Implement the controller types and the Shell state**

In `src/shortcut.rs`, above the tests:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    /// The compositor manages the binding (`xx_hotkey_manager_v1`).
    Hypr,
    /// Rune's global shortcut (portal, X11 grab, or native registration).
    Rune,
}

pub(crate) enum Command {
    Set(Option<Shortcut>),
    Stop,
}

#[derive(Clone)]
pub(crate) struct Link {
    tx: mpsc::Sender<Command>,
    pub(crate) backend: Backend,
}

impl Link {
    pub(crate) fn set(&self, chord: Option<Shortcut>) {
        let _ = self.tx.send(Command::Set(chord));
    }
}

#[cfg(test)]
pub(crate) fn test_link() -> Link {
    let (tx, _rx) = mpsc::channel();
    Link { tx, backend: Backend::Rune }
}

#[derive(Debug)]
pub(crate) enum ShortcutEvent {
    Applied(Option<Shortcut>),
    Denied { chord: Option<Shortcut>, message: String },
    Revoked(String),
}
```

In `src/main.rs`, register `mod shortcut;` and add to `Shell`:

```rust
/// The shortcut controller, once the app loop has handed it over.
pub(crate) shortcuts: Option<shortcut::Link>,
/// The chord the desktop currently has bound (what the recorder shows).
pub(crate) shortcut_applied: Option<rune::Shortcut>,
/// A change is with the controller.
pub(crate) shortcut_pending: bool,
/// Why the desktop refused or withdrew a chord, shown under the recorder.
pub(crate) shortcut_message: Option<String>,
pub(crate) shortcut_recorder: rune_kit::ShortcutRecorderState,
```

Add the helpers on `Shell` (in `src/main.rs`, next to `set_theme` in the `impl Shell` block):

```rust
/// Install the controller link and the chord it bound at startup.
pub(crate) fn attach_shortcuts(&mut self, link: crate::shortcut::Link, chord: Option<rune::Shortcut>) {
    self.shortcuts = Some(link);
    self.show_shortcut(chord);
}

fn show_shortcut(&mut self, chord: Option<rune::Shortcut>) {
    self.shortcut_applied = chord.clone();
    self.settings.shortcut = chord.clone();
    self.shortcut_recorder = rune_kit::ShortcutRecorderState::new(chord);
}

pub(crate) fn on_shortcut_event(&mut self, event: crate::shortcut::ShortcutEvent) {
    use crate::shortcut::ShortcutEvent;
    match event {
        ShortcutEvent::Applied(chord) => {
            self.shortcut_pending = false;
            self.shortcut_message = None;
            self.show_shortcut(chord.clone());
            self.set_shortcut(chord);
        }
        ShortcutEvent::Denied { chord: _, message } => {
            self.shortcut_pending = false;
            self.shortcut_message = Some(message);
            let applied = self.shortcut_applied.clone();
            self.show_shortcut(applied);
        }
        ShortcutEvent::Revoked(message) => {
            self.shortcut_message = Some(message);
        }
    }
}

/// Persist an accepted chord through the panel when one is attached, as the other settings do.
fn set_shortcut(&mut self, chord: Option<rune::Shortcut>) {
    match &self.panel {
        Some(panel) => {
            let panel = panel.clone();
            panel.update(move |panel, _| panel.set_shortcut(chord));
        }
        None => {
            crate::picker::persist_settings(&self.settings, &mut self.settings_error, &self.config_home);
        }
    }
}
```

In `src/picker.rs`, next to `set_default_copy`:

```rust
/// Apply the pick shortcut and save it. The controller has already bound it.
pub fn set_shortcut(&mut self, chord: Option<rune::Shortcut>) {
    self.settings.shortcut = chord;
    self.persist();
}
```

Add `use rune::Shortcut;` if needed.

In `src/settings_dialog.rs`, `sync_settings` must follow a pushed chord. Add at the end of `sync_settings`:

```rust
if !self.shortcut_recorder.is_recording() && self.shortcut_applied != settings.shortcut {
    let chord = settings.shortcut.clone();
    self.shortcut_applied = chord.clone();
    self.shortcut_recorder = rune_kit::ShortcutRecorderState::new(chord);
}
```

(`settings` is moved into `self.settings` first; take `let shortcut = settings.shortcut.clone();` before the assignment and compare with that.)

- [ ] **Step 4: Run the tests**

Run: `cargo test shortcut::tests`
Expected: PASS (3 tests). Then `cargo test` to make sure nothing else broke.

- [ ] **Step 5: Commit**

```bash
git add src/shortcut.rs src/main.rs src/picker.rs src/settings_dialog.rs
git commit -m "feat: hold the shortcut in the settings window and persist it"
```

---

### Task 3: Map a Rune chord to a keysym

**Files:**
- Modify: `src/shortcut.rs`
- Modify: `Cargo.toml` (add `xkbcommon = "0.9"`)
- Test: `src/shortcut.rs` (tests)

**Interfaces:**
- Consumes: `rune::Shortcut` (its `Display` gives `ctrl+alt+c`).
- Produces: `shortcut::keysym(chord: &Shortcut) -> Option<(u32, u32)>` — `(xkb keysym, protocol modifier mask)` with shift 1, ctrl 2, alt 4, super 8.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_chord_maps_to_a_keysym_and_protocol_modifiers() {
    assert_eq!(keysym(&chord("ctrl+alt+c")), Some((0x63, 2 | 4)));
    assert_eq!(keysym(&chord("shift+f13")), Some((0xffca, 1)), "f13 is XKB_KEY_F13");
    assert_eq!(keysym(&chord("super+bracketleft")), Some((0x5b, 8)));
    assert_eq!(keysym(&chord("ctrl+enter")), Some((0xff0d, 2)), "enter is XKB_KEY_Return");
    assert_eq!(keysym(&chord("alt+pageup")), Some((0xff55, 4)), "pageup is XKB_KEY_Prior");
}

#[test]
fn a_key_without_a_keysym_is_refused() {
    assert_eq!(keysym(&chord("ctrl+fnord")), None);
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test shortcut::tests::a_chord_maps`
Expected: FAIL — no `keysym` function.

- [ ] **Step 3: Implement the mapping**

Add to `Cargo.toml` under `[dependencies]`:

```toml
xkbcommon = "0.9"
```

Add to `src/shortcut.rs`:

```rust
/// The compositor's view of a chord: an XKB keysym plus the protocol's modifier bits
/// (shift 1, ctrl 2, alt 4, super 8).
pub(crate) fn keysym(chord: &Shortcut) -> Option<(u32, u32)> {
    let text = chord.to_string();
    let mut mods = 0;
    let mut key = None;
    for part in text.split('+') {
        let part = part.trim();
        match part {
            "ctrl" => mods |= 2,
            "alt" => mods |= 4,
            "shift" => mods |= 1,
            "super" => mods |= 8,
            other => {
                if key.is_some() {
                    return None;
                }
                key = Some(other);
            }
        }
    }
    let name = match key? {
        "enter" => "Return",
        "escape" => "Escape",
        "backspace" => "BackSpace",
        "pageup" => "Prior",
        "pagedown" => "Next",
        "printscreen" => "Print",
        "capslock" => "Caps_Lock",
        "numlock" => "Num_Lock",
        "scrolllock" => "Scroll_Lock",
        other => other,
    };
    let sym = xkbcommon::xkb::keysym_from_name(name, xkbcommon::xkb::KEYSYM_CASE_INSENSITIVE);
    (sym.raw() != 0).then_some((sym.raw(), mods))
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test shortcut::tests`
Expected: PASS. If a keysym value differs, print it with `{:#x}` and use the compositor's constant (`xkb_keysym_t` values: `c` 0x63, `Return` 0xff0d, `Prior` 0xff55, `F13` 0xffca, `bracketleft` 0x5b).

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock src/shortcut.rs
git commit -m "feat: map a shortcut chord to an XKB keysym"
```

---

### Task 4: Register through Rune, and start the controller

**Files:**
- Create: `src/shortcut/global.rs`
- Modify: `src/shortcut.rs` (`start`, backend selection, no Hypr yet)
- Modify: `src/main.rs` (remove `global_shortcut_named`; start the controller)
- Test: `src/shortcut/global.rs` (inline `mod tests`)

**Interfaces:**
- Consumes: `Link`, `Command`, `ShortcutEvent` from Task 2.
- Produces: `shortcut::start(app: AppHandle<Shell>, chord: Option<Shortcut>)`; `global::Registrar { fn register(&mut self, Option<&Shortcut>) -> Result<String, ShortcutError>, fn release(&mut self, id: String) }` with a fake for tests; `global::run(app, chord, commands) -> !`-style worker.

The module is `global`, not `rune`, so `use rune::…` keeps resolving to the crate inside `src/shortcut.rs`.

- [ ] **Step 1: Write the failing test**

The state machine worth testing is "register the new one first, release the old one only after success". In `src/shortcut/global.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Shortcut {
        text.parse().expect("a test chord")
    }

    #[derive(Default)]
    struct Fake {
        registered: Vec<String>,
        released: Vec<String>,
        refuse: Option<rune::ShortcutError>,
    }

    impl Registrar for Fake {
        fn register(&mut self, chord: Option<&Shortcut>) -> Result<String, rune::ShortcutError> {
            if let Some(err) = self.refuse.take() {
                return Err(err);
            }
            let id = chord.map(|c| c.to_string()).unwrap_or_else(|| "none".into());
            self.registered.push(id.clone());
            Ok(id)
        }
        fn release(&mut self, id: String) {
            self.released.push(id);
        }
    }

    #[test]
    fn a_refused_chord_leaves_the_old_registration_alone() {
        let mut fake = Fake::default();
        let old = apply(&mut fake, None, Some(&chord("ctrl+alt+c"))).expect("binds");
        fake.refuse = Some(rune::ShortcutError::Conflict);
        assert!(apply(&mut fake, Some(old.clone()), Some(&chord("super+k"))).is_err());
        assert_eq!(fake.released, Vec::<String>::new(), "nothing released on failure");
    }

    #[test]
    fn an_accepted_chord_releases_the_old_one_after_registering() {
        let mut fake = Fake::default();
        let old = apply(&mut fake, None, Some(&chord("ctrl+alt+c"))).expect("binds");
        let new = apply(&mut fake, Some(old.clone()), Some(&chord("ctrl+alt+k"))).expect("rebinds");
        assert_eq!(fake.registered.len(), 2);
        assert_eq!(fake.released, vec![old]);
        assert_eq!(new, "ctrl+alt+k");
    }
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test shortcut::global`
Expected: FAIL — no `Registrar`/`apply`.

- [ ] **Step 3: Implement the registrar and the worker**

In `src/shortcut/global.rs`:

```rust
//! The fallback backend: Rune's own global shortcut (portal, X11 grab, or native).

use std::sync::mpsc;
use std::time::Duration;

use rune::{AppHandle, Shortcut, ShortcutError, Tx};

use super::{Command, ShortcutEvent};
use crate::Shell;

pub(crate) trait Registrar {
    fn register(&mut self, chord: Option<&Shortcut>) -> Result<String, ShortcutError>;
    fn release(&mut self, id: String);
}

/// Register the requested chord, then release the previous one. A refusal keeps the old
/// binding, which is what the window shows.
pub(crate) fn apply(registrar: &mut dyn Registrar, current: Option<String>, chord: Option<&Shortcut>) -> Result<String, ShortcutError> {
    let id = registrar.register(chord)?;
    if let Some(old) = current {
        registrar.release(old);
    }
    Ok(id)
}

struct GlobalRegistrar {
    app: AppHandle<Shell>,
    ids: std::collections::HashMap<String, rune::ShortcutId>,
}

impl Registrar for GlobalRegistrar {
    fn register(&mut self, chord: Option<&Shortcut>) -> Result<String, ShortcutError> {
        let Some(chord) = chord else {
            return Ok(String::new());
        };
        let id = self.app.register_shortcut_named(
            chord.clone(),
            "open-picker",
            super::DESCRIPTION,
            move |shell: &mut Shell, tx: &mut Tx| crate::open_shortcut(shell, tx),
        )?;
        let key = chord.to_string();
        self.ids.insert(key.clone(), id);
        Ok(key)
    }

    fn release(&mut self, id: String) {
        if let Some(shortcut) = self.ids.remove(&id) {
            let _ = self.app.unregister_shortcut(shortcut);
        }
    }
}
```

The handler is a plain `fn` item (`crate::open_shortcut`), so it is `Fn + Send + Sync` with no captures.

```rust
pub(crate) fn run(app: AppHandle<Shell>, chord: Option<Shortcut>, commands: mpsc::Receiver<Command>) {
    let mut registrar = GlobalRegistrar { app: app.clone(), ids: Default::default() };
    let mut current = None;
    let mut wanted = chord;
    // The app loop may not be up yet; registration answers NotRunning until it is.
    loop {
        match apply(&mut registrar, current.clone(), wanted.as_ref()) {
            Ok(id) => {
                current = (!id.is_empty()).then_some(id);
                break;
            }
            Err(ShortcutError::NotRunning) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    while let Ok(command) = commands.recv() {
        match command {
            Command::Set(next) => match apply(&mut registrar, current.clone(), next.as_ref()) {
                Ok(id) => current = (!id.is_empty()).then_some(id),
                Err(err) => {
                    let message = rune_kit::shortcut_error_message(&err, next.as_ref());
                    let chord = next.clone();
                    app.update(move |shell, _| shell.on_shortcut_event(ShortcutEvent::Denied { chord, message }));
                }
            },
            Command::Stop => break,
        }
    }
}
```

- [ ] **Step 4: Add `start` to `src/shortcut.rs` and wire it in `main`**

```rust
pub(crate) const DESCRIPTION: &str = "Pick a color from the screen";

/// Start the controller on its own thread and hand the window its link.
pub(crate) fn start(app: rune::AppHandle<Shell>, chord: Option<Shortcut>) {
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    std::thread::spawn(move || {
        let link = Link { tx, backend: Backend::Rune };
        let shown = chord.clone();
        handle.update(move |shell, _| shell.attach_shortcuts(link, shown));
        global::run(handle, chord, rx);
    });
}
```

In `src/main.rs`:

- Delete `.global_shortcut_named("ctrl+alt+c", "open-picker", "Pick a color from the screen", open_shortcut);`
- Keep `open_shortcut` (it is the press handler).
- After `let mut app = ...;` and before the overlays are created, start the controller with the saved chord:

```rust
shortcut::start(app.handle(), saved.shortcut.clone());
```

- The old startup error drain (`take_shortcut_errors`) does not exist in this app; if the Rune backend refuses the startup chord, nothing is shown until the window opens. Add, at the end of `run()`, before `app.run()`:

```rust
let errors = app.handle().take_shortcut_errors();
for error in errors {
    eprintln!("pick-me: global shortcut: {error}");
}
```

- [ ] **Step 5: Run the tests**

Run: `cargo test shortcut`
Expected: PASS (Tasks 2–4 tests).

Run a live smoke check:

```bash
cargo build
timeout 5 ./target/debug/pick-me --open
```

Expected: no panic; `hyprctl globalshortcuts | grep pick-me` now shows no `open-picker` (Hyprland's portal would have ignored it anyway), and the chord is not bound yet — Task 5 adds the compositor path, and until then the Rune backend will not bind on Hyprland.

- [ ] **Step 6: Commit**

```bash
git add src/shortcut.rs src/shortcut/global.rs src/main.rs Cargo.toml Cargo.lock
git commit -m "feat: own the shortcut through Rune's global shortcut API"
```

---

### Task 5: Bind the chord through Hyprland's hotkey protocol

**Files:**
- Create: `src/shortcut/hypr.rs`
- Create: `src/shortcut/protocol.rs`
- Create: `protocols/xx-hotkey-v1.xml` (vendored from Hyprland, MIT header kept)
- Modify: `src/shortcut.rs` (`start` prefers the Hypr backend)
- Modify: `Cargo.toml` (`wayland-client`, `wayland-scanner`, `calloop`, `calloop-wayland-source`)
- Test: `src/shortcut.rs` (selection test)

**Interfaces:**
- Consumes: `keysym` (Task 3), `Link`/`Command`/`ShortcutEvent` (Task 2), `global::run` (Task 4).
- Produces: `hypr::available() -> bool`, `hypr::run(app, chord, commands: mpsc::Receiver<Command>)`.

- [ ] **Step 1: Vendor the protocol and generate bindings**

```bash
mkdir -p protocols
curl -s https://raw.githubusercontent.com/hyprwm/Hyprland/main/protocols/xx-hotkey-v1.xml -o protocols/xx-hotkey-v1.xml
head -5 protocols/xx-hotkey-v1.xml   # the MIT header with Aurelien Brabant's copyright stays
```

`src/shortcut/protocol.rs`:

```rust
//! The compositor's client-managed hotkeys (`xx_hotkey_manager_v1`), generated from the
//! vendored XML. Hyprland 0.57 also exports the same protocol as `vicinae_hotkey_manager_v1`;
//! every release that has the old name has this one too, so only this name is bound.

pub(crate) mod xx {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xx-hotkey-v1.xml");
    }

    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocols/xx-hotkey-v1.xml");
}
```

Add to `Cargo.toml` under `[dependencies]`:

```toml
wayland-client = "0.31"
wayland-scanner = "0.31"
calloop = "0.13"
calloop-wayland-source = "0.3"
```

- [ ] **Step 2: Write the selection test**

In `src/shortcut.rs` tests:

```rust
#[test]
fn the_hyprland_backend_is_chosen_only_when_the_compositor_offers_it() {
    assert_eq!(choose(true), Backend::Hypr);
    assert_eq!(choose(false), Backend::Rune);
}
```

Implementation target in `src/shortcut.rs`:

```rust
fn choose(available: bool) -> Backend {
    if available { Backend::Hypr } else { Backend::Rune }
}
```

- [ ] **Step 3: Implement the Wayland worker**

`src/shortcut/hypr.rs` in full:

```rust
//! Hyprland's client-managed hotkeys (`xx_hotkey_manager_v1`): the app commits its own chord
//! and the binding dies with this connection.

use std::sync::mpsc;
use std::time::Duration;

use calloop::channel::{channel, Event as ChannelEvent};
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use rune::Shortcut;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::protocol::xx::xx_hotkey_manager_v1::{self, XxHotkeyManagerV1};
use super::protocol::xx::xx_hotkey_v1::{self, XxHotkeyV1};
use super::{keysym, Command, ShortcutEvent};
use crate::Shell;

const INTERFACE: &str = "xx_hotkey_manager_v1";
const APP_ID: &str = "dev.mich.pick-me";

struct State {
    app: rune::AppHandle<Shell>,
    manager: XxHotkeyManagerV1,
    hotkey: Option<XxHotkeyV1>,
    qh: QueueHandle<State>,
    /// The chord a commit in flight asked for; `Bound` turns it into `Applied`.
    pending: Option<Option<Shortcut>>,
}

impl State {
    fn emit(&self, event: ShortcutEvent) {
        let app = self.app.clone();
        app.update(move |shell, _| shell.on_shortcut_event(event));
    }

    fn commit(&mut self, chord: Option<Shortcut>) {
        let Some(chord) = chord else {
            if let Some(hotkey) = self.hotkey.take() {
                hotkey.destroy();
            }
            self.pending = Some(None);
            self.emit(ShortcutEvent::Applied(None));
            return;
        };
        let Some((keysym, mods)) = keysym(&chord) else {
            self.emit(ShortcutEvent::Denied {
                chord: Some(chord),
                message: "This key cannot be bound on this desktop.".into(),
            });
            return;
        };
        let hotkey = match &self.hotkey {
            Some(hotkey) => hotkey.clone(),
            None => {
                let hotkey = self.manager.create_hotkey(&self.qh, ());
                hotkey.set_description(super::DESCRIPTION.into());
                self.hotkey = Some(hotkey.clone());
                hotkey
            }
        };
        self.pending = Some(Some(chord));
        hotkey.set_key_trigger(keysym, mods);
        hotkey.commit();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut State, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<State>) {}
}

impl Dispatch<XxHotkeyManagerV1, ()> for State {
    fn event(_: &mut State, _: &XxHotkeyManagerV1, _: xx_hotkey_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {}
}

impl Dispatch<XxHotkeyV1, ()> for State {
    fn event(state: &mut State, _: &XxHotkeyV1, event: xx_hotkey_v1::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            xx_hotkey_v1::Event::Bound => {
                if let Some(pending) = state.pending.take() {
                    state.emit(ShortcutEvent::Applied(pending));
                }
            }
            xx_hotkey_v1::Event::Denied { reason: _, message } => {
                let chord = state.pending.take().flatten();
                state.emit(ShortcutEvent::Denied {
                    chord,
                    message: if message.is_empty() {
                        "The desktop refused this shortcut.".into()
                    } else {
                        message
                    },
                });
            }
            xx_hotkey_v1::Event::Revoked { message } => {
                state.emit(ShortcutEvent::Revoked(if message.is_empty() {
                    "The desktop withdrew this shortcut.".into()
                } else {
                    message
                }));
            }
            xx_hotkey_v1::Event::Triggered { .. } => {
                let app = state.app.clone();
                app.update(|shell, tx| crate::open_shortcut(shell, tx));
            }
            _ => {}
        }
    }
}

/// Whether this session is a Wayland compositor offering the hotkey manager.
pub(crate) fn available() -> bool {
    let Ok(connection) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _queue)) = registry_queue_init::<State>(&connection) else {
        return false;
    };
    globals.contents().with_list(|list| list.iter().any(|global| global.interface == INTERFACE))
}

/// Bind `chord` and pump the command channel until the app quits. Call only when
/// [`available`] is true.
pub(crate) fn run(app: rune::AppHandle<Shell>, chord: Option<Shortcut>, commands: mpsc::Receiver<Command>) {
    let Ok(connection) = Connection::connect_to_env() else {
        return;
    };
    let Ok((globals, queue)) = registry_queue_init::<State>(&connection) else {
        return;
    };
    let qh = queue.handle();
    let Ok(manager) = globals.bind::<XxHotkeyManagerV1, State, ()>(&qh, 1..=1, ()) else {
        return;
    };
    manager.set_app_id(APP_ID.into());

    let mut event_loop = EventLoop::<State>::try_new().expect("an event loop");
    let handle = event_loop.handle();
    let signal = handle.get_signal();
    WaylandSource::new(connection, queue).insert(handle.clone()).expect("the wayland source");

    // The link speaks plain mpsc; hand its commands to a calloop source so the Wayland socket
    // and the commands are waited on together.
    let (loop_tx, loop_channel) = channel::<Command>();
    std::thread::spawn(move || {
        for command in commands {
            if loop_tx.send(command).is_err() {
                break;
            }
        }
    });
    handle
        .insert_source(loop_channel, move |event, _, state: &mut State| match event {
            ChannelEvent::Msg(Command::Set(next)) => state.commit(next),
            ChannelEvent::Msg(Command::Stop) | ChannelEvent::Closed => {
                if let Some(hotkey) = state.hotkey.take() {
                    hotkey.destroy();
                }
                signal.stop();
            }
            ChannelEvent::Msg(_) => {}
        })
        .expect("the command channel");

    let mut state = State { app, manager, hotkey: None, qh: qh.clone(), pending: None };
    state.commit(chord);
    let _ = event_loop.run(Duration::from_millis(500), &mut state, |_| {});
}
```

Implementation notes:

- `registry_queue_init::<State>` requires `State: Dispatch<wl_registry::WlRegistry, GlobalListContents>`; the empty impl above satisfies it.
- `GlobalList::bind` takes a version range and panics only if the range exceeds the generated XML version (1..=1 here).
- Generated event fields follow the XML: `Bound`, `Denied { reason, message }`, `Revoked { message }`, `Triggered { serial, time }`, `Released { serial, time }`.
- If the crate's generated `set_key_trigger` takes a `u32` bitfield, pass `mods` directly; if it takes a typed enum, use `mods.into()`.

- [ ] **Step 4: Prefer Hyprland in `start`**

In `src/shortcut.rs`:

```rust
pub(crate) fn start(app: rune::AppHandle<Shell>, chord: Option<Shortcut>) {
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    std::thread::spawn(move || {
        let backend = choose(hypr::available());
        let link = Link { tx, backend };
        let shown = chord.clone();
        handle.update(move |shell, _| shell.attach_shortcuts(link, shown));
        match backend {
            Backend::Hypr => hypr::run(handle, chord, rx),
            Backend::Rune => global::run(handle, chord, rx),
        }
    });
}
```

Add `mod global; mod hypr; mod protocol;` (with `#[path]` not needed; `src/shortcut/` is the module directory).

- [ ] **Step 5: Test what can be tested headlessly**

Run: `cargo test shortcut`
Expected: PASS. `hypr::available()` is false in the test environment, so the Rune path is chosen.

Run the live app:

```bash
cargo build
timeout 10 ./target/debug/pick-me --open
hyprctl globalshortcuts | grep pick-me
```

Expected while running: `dev.mich.pick-me:open-picker` is **absent** (no portal registration), and pressing `Ctrl+Alt+C` starts the eyedropper; after the app exits, it does nothing. Remove the `binds.lua` line first or it fires twice.

- [ ] **Step 6: Commit**

```bash
git add protocols src/shortcut.rs src/shortcut/hypr.rs src/shortcut/protocol.rs Cargo.toml Cargo.lock
git commit -m "feat: bind the pick shortcut through Hyprland's hotkey protocol"
```

---

### Task 6: The Shortcuts page

**Files:**
- Modify: `src/settings_dialog.rs` (nav, page state, pane, recorder, handlers, view signature)
- Modify: `src/main.rs` (`Shell.page`, `shell_page`, `shell_record_shortcut`)
- Modify: `src/picker.rs` (preview: `Panel.page`, `panel_page`, `panel_record_shortcut`, pass `ShortcutView`)
- Test: `src/settings_dialog.rs` (tests)

**Interfaces:**
- Consumes: `Shell.shortcut_recorder`, `Shell.shortcut_message`, `Shell.shortcut_pending`, `Shell.shortcuts`, `Shell.on_shortcut_event`, `shortcut::Backend`.
- Produces: `settings_dialog::Page { General, Shortcuts }`, `settings_dialog::ShortcutView<'a>`, nav keys `nav-general` / `nav-shortcuts` (wide) and `page-general` / `page-shortcuts` (narrow), recorder key `shortcut-recorder`.

- [ ] **Step 1: Write the failing tests**

In `src/settings_dialog.rs` tests:

```rust
#[test]
fn the_sidebar_switches_to_the_shortcuts_page() {
    let mut runtime = shell_runtime();
    runtime.frame(0.0);
    click(&mut runtime, "nav-shortcuts");
    runtime.frame(0.0);
    assert_eq!(runtime.state.page, Page::Shortcuts);
    assert!(runtime.presented("shortcut-recorder").is_some(), "the recorder is on the page");
    click(&mut runtime, "nav-general");
    runtime.frame(0.0);
    assert_eq!(runtime.state.page, Page::General);
    assert!(runtime.presented("shortcut-recorder").is_none());
}

#[test]
fn recording_a_chord_asks_the_controller_and_marks_it_pending() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| shell.attach_shortcuts(crate::shortcut::test_link(), Some("ctrl+alt+c".parse().unwrap())));
    runtime.update(|shell, tx| {
        let chord: rune::Shortcut = "ctrl+alt+k".parse().unwrap();
        assert!(shell_record_shortcut(shell, Some(&chord), tx).is_ok());
    });
    assert!(runtime.state.shortcut_pending);
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test settings_dialog::tests::the_sidebar_switches settings_dialog::tests::recording_a_chord`
Expected: FAIL — no `Page` / `shell_record_shortcut`.

- [ ] **Step 3: Add the page state and handlers**

In `src/main.rs`, extend `Shell`:

```rust
pub(crate) page: settings_dialog::Page,
```

Add handlers:

```rust
fn shell_page(shell: &mut Shell, _tx: &mut Tx, page: settings_dialog::Page) {
    shell.page = page;
}

fn shell_record_shortcut(shell: &mut Shell, chord: Option<&rune::Shortcut>, _tx: &mut Tx) -> Result<(), rune::ShortcutError> {
    if !shell.shortcut_pending {
        if let Some(link) = &shell.shortcuts {
            link.set(chord.cloned());
            shell.shortcut_pending = true;
            shell.shortcut_message = None;
        }
    }
    Ok(())
}
```

`Shell::default` gets `page: Page::General` automatically through `Default` on the enum (derive it).

In `src/settings_dialog.rs`:

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    General,
    Shortcuts,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Shortcuts => "Shortcuts",
        }
    }
}

pub(crate) struct ShortcutView<'a> {
    pub(crate) page: Page,
    pub(crate) recorder: &'a ShortcutRecorderState,
    pub(crate) message: Option<&'a str>,
    pub(crate) pending: bool,
    pub(crate) backend: Option<Backend>,
}
```

- [ ] **Step 4: Build the nav and the pane**

Sidebar (replace `sidebar(theme)`):

```rust
fn nav_item<S: 'static>(
    key: &'static str,
    label: &'static str,
    glyph: &'static Icon,
    selected: bool,
    theme: tok::Theme,
    go: fn(&mut S, &mut Tx, Page),
    page: Page,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("{label} settings"))
        .focusable(true)
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .radius(8.0)
        .fill(if selected { theme.control_track } else { Color::TRANSPARENT })
        .center_y()
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx| go(state, tx, page))
        .child(icon(glyph, 15.0).color(if selected { theme.text } else { theme.text_secondary }))
        .child(text(label).font(type_::BODY).color(if selected { theme.text } else { theme.text_secondary }))
}
```

The sidebar becomes `fn sidebar<S: 'static>(theme, page, go) -> El` with:

```rust
.child(nav_item("nav-general", "General", &SLIDERS_ICON, page == Page::General, theme, go, Page::General))
.child(nav_item("nav-shortcuts", "Shortcuts", &KEYBOARD_ICON, page == Page::Shortcuts, theme, go, Page::Shortcuts))
```

New icon:

```rust
static KEYBOARD_ICON: Icon = Icon {
    name: "settings-keyboard",
    view: 24.0,
    body: r#"<rect x="2" y="6" width="20" height="12" rx="3" fill="none" stroke="currentColor" stroke-width="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};
```

Pane content: rename `settings_group` to `general_page`, and add:

```rust
type RecorderAccessor<S> = fn(&mut S) -> &mut ShortcutRecorderState;

fn shortcuts_page<S: 'static>(
    kit: &Kit,
    theme: tok::Theme,
    view: &ShortcutView<'_>,
    wide: bool,
    record: fn(&mut S, Option<&rune::Shortcut>, &mut Tx) -> Result<(), rune::ShortcutError>,
    access: RecorderAccessor<S>,
) -> El {
    let recorder = ShortcutRecorder::new("shortcut-recorder", view.recorder, access)
        .label("Pick a color from the screen")
        .on_change(record)
        .build(kit);

    let mut group = col().w_full();
    group = if wide {
        group
            .child(wide_row(&KEYBOARD_ICON, "Pick a color from the screen", theme, recorder))
    } else {
        group
            .child(col().pt(14.0).pb(10.0).child(setting_row(&KEYBOARD_ICON, "Pick a color from the screen", Some("Start the screen eyedropper from anywhere"), theme)))
            .child(row().pb(14.0).child(recorder))
    };
    if let Some(message) = view.message {
        group = group.child(text(message.to_owned()).font(type_::LABEL).color(rune::oklch(0.68, 0.2, 25.0)).wrap());
    } else if view.pending {
        group = group.child(text("Applying…".to_owned()).font(type_::LABEL).color(theme.text_secondary));
    } else if view.backend == Some(Backend::Hypr) {
        group = group.child(text("Pick Me holds this shortcut while it runs. Remove any compositor bind for the same keys.".to_owned()).font(type_::LABEL).color(theme.text_secondary).wrap());
    }
    group
}
```

**Accessor:** `ShortcutRecorder` takes an accessor `for<'a> Fn(&'a mut S) -> &'a mut ShortcutRecorderState`. The generic `S` cannot name the field, so the accessor is another fn pointer threaded from `view()`/the preview down to `shortcuts_page`, which hands it to `ShortcutRecorder::new` unchanged. In `main.rs`:

```rust
fn shell_shortcut_recorder(shell: &mut Shell) -> &mut rune_kit::ShortcutRecorderState {
    &mut shell.shortcut_recorder
}
```

and in `picker.rs` the preview keeps its recorder in `Panel`:

```rust
fn panel_shortcut_recorder(panel: &mut Panel) -> &mut rune_kit::ShortcutRecorderState {
    &mut panel.shortcut_recorder
}
```

so `Panel` gains `shortcut_recorder: ShortcutRecorderState` (default) and `page: Page`.

Narrow navigation inside `centered`:

```rust
.child(
    row().gap(6.0)
        .child(page_chip("page-general", "General", view.page == Page::General, theme, go, Page::General))
        .child(page_chip("page-shortcuts", "Shortcuts", view.page == Page::Shortcuts, theme, go, Page::Shortcuts)),
)
```

`page_chip` mirrors `nav_item` with `h(26.0)`, `px(9.0)`, radius 7.

Wide/narrow headers use `view.page.title()`.

Thread the new parameters through `root`, `two_pane`, `centered`:

```
shortcut: ShortcutView<'_>,
go: fn(&mut S, &mut Tx, Page),
record: fn(&mut S, Option<&rune::Shortcut>, &mut Tx) -> Result<(), rune::ShortcutError>,
access: fn(&mut S) -> &mut ShortcutRecorderState,
```

`view()` builds `ShortcutView` from `shell`; the preview builds it from `panel` with `backend: None` and `&panel.shortcut_recorder` (a fresh state built at the top of `view` is also fine if borrowing is awkward: build `ShortcutRecorderState::new(panel.settings.shortcut.clone())` and pass `&state`).

- [ ] **Step 5: Run the tests**

Run: `cargo test settings_dialog`
Expected: PASS, including the new page tests and the existing suite (the narrow-layout tests must still find the version label and the close button).

- [ ] **Step 6: Commit**

```bash
git add src/settings_dialog.rs src/main.rs src/picker.rs
git commit -m "feat: a Shortcuts page with a shortcut recorder"
```

---

### Task 7: Docs, and the live check

**Files:**
- Modify: `AGENTS.md` (shortcut section)
- Test: the live smoke check below

**Interfaces:**
- Consumes: everything above.
- Produces: documentation that matches the new behaviour.

- [ ] **Step 1: Update `AGENTS.md`**

In the "Shortcut safety" section, replace the Hyprland paragraph with:

```markdown
The shortcut is the app's own: on Hyprland it is bound through the compositor's
`xx_hotkey_manager_v1` (client-managed, released when the app exits); elsewhere through rune's
global shortcut (the portal on GNOME/KDE, a real grab on X11/macOS/Windows). The chord is stored
in `settings.txt` as `shortcut=` and changed on the settings window's Shortcuts page; there is no
compositor configuration to write, and the app never grabs a key while it is not running. A
compositor bind that execs `pick-me --toggle` for the same chord would fire twice; remove it once
the app owns the shortcut.
```

- [ ] **Step 2: Live check**

```bash
cargo build
cargo test
timeout 15 ./target/debug/pick-me --open
```

While it runs, open the settings window (gear), record a new chord, quit, and start again: the
recorder still shows the new chord. With the app closed, the chord does nothing.

- [ ] **Step 3: Commit**

```bash
git add AGENTS.md
git commit -m "docs: describe the app-owned shortcut"
```

---

## Self-review notes

- Spec coverage: all sections are represented — settings (Task 1), controller + window state (Task 2), keysym mapping (Task 3), Rune fallback + registration (Task 4), Hyprland backend (Task 5), page (Task 6), docs (Task 7).
- Deviation from the spec: the deprecated `vicinae_hotkey_manager_v1` alias is not bound; every Hyprland release that ships it also ships `xx_hotkey_manager_v1` (0.57.2 exports both), so the fallback is Rune. Report this in the handoff.
- Review Focus items each have a test: unmappable key (Task 3), denied rebind keeps the old chord (Tasks 2 and 4), `shortcut=none` (Task 1), pending edits (Task 2's pending flag plus Task 6's handler test), revoked binding (Task 2).
