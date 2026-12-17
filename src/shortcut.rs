//! The app-owned pick and panel shortcuts: a command channel for the window, the window's
//! state machine, and the backends that bind the chords (a compositor's client-managed
//! hotkeys, or Rune).

use std::sync::mpsc;

use rune::Shortcut;

use crate::Shell;

pub(crate) mod global;
pub(crate) mod hypr;
pub(crate) mod protocol;

/// Which app-owned shortcut a command or event belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Pick,
    Panel,
}

impl Action {
    pub(crate) const ALL: [Action; 2] = [Action::Pick, Action::Panel];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Pick => 0,
            Self::Panel => 1,
        }
    }

    /// What the shortcut does, shown in the desktop's own settings where it lists the action.
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Pick => "Pick a color from the screen",
            Self::Panel => "Open the Pick Me panel",
        }
    }

    /// Stable portal id for this action's registration.
    pub(crate) fn registration_name(self) -> &'static str {
        match self {
            Self::Pick => "open-picker",
            Self::Panel => "open-panel",
        }
    }
}

/// The pair of chords the app binds: the screen pick and opening the panel directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chords {
    pub(crate) pick: Option<Shortcut>,
    pub(crate) panel: Option<Shortcut>,
}

impl Chords {
    pub(crate) fn new(pick: Option<Shortcut>, panel: Option<Shortcut>) -> Self {
        Self { pick, panel }
    }

    pub(crate) fn get(&self, action: Action) -> Option<&Shortcut> {
        match action {
            Action::Pick => self.pick.as_ref(),
            Action::Panel => self.panel.as_ref(),
        }
    }
}

impl From<&crate::settings::Settings> for Chords {
    fn from(settings: &crate::settings::Settings) -> Self {
        Self::new(settings.shortcut.clone(), settings.panel_shortcut.clone())
    }
}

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
    keysym_for_name(key?).map(|sym| (sym, mods))
}

fn keysym_for_name(key: &str) -> Option<u32> {
    let name = match key {
        "enter" => "Return",
        "escape" => "Escape",
        "backspace" => "BackSpace",
        "pageup" => "Prior",
        "pagedown" => "Next",
        "printscreen" => "Print",
        "capslock" => "Caps_Lock",
        "numlock" => "Num_Lock",
        "scrolllock" => "Scroll_Lock",
        "quote" => "apostrophe",
        "backquote" => "grave",
        other => other,
    };
    let sym = xkbcommon::xkb::keysym_from_name(name, xkbcommon::xkb::KEYSYM_CASE_INSENSITIVE);
    (sym.raw() != 0).then_some(sym.raw())
}

/// Which backend binds the chords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    /// The compositor manages the binding (`xx_hotkey_manager_v1`).
    Hypr,
    /// Rune's global shortcut (portal, X11 grab, or native registration).
    Rune,
}

/// What the window asks the controller to do.
#[derive(Debug)]
pub(crate) enum Command {
    Set(Action, Option<Shortcut>),
    /// Release the bindings while a recorder listens, so the chord reaches it.
    Suspend(Action),
    /// Put `action`'s chord back after recording ends.
    Resume(Action, Option<Shortcut>),
}

/// The window's end of the controller.
#[derive(Clone)]
pub(crate) struct Link {
    tx: mpsc::Sender<Command>,
}

impl Link {
    pub(crate) fn set(&self, action: Action, chord: Option<Shortcut>) {
        let _ = self.tx.send(Command::Set(action, chord));
    }

    pub(crate) fn suspend(&self, action: Action) {
        let _ = self.tx.send(Command::Suspend(action));
    }

    pub(crate) fn resume(&self, action: Action, chord: Option<Shortcut>) {
        let _ = self.tx.send(Command::Resume(action, chord));
    }
}

fn choose(available: bool) -> Backend {
    if available { Backend::Hypr } else { Backend::Rune }
}

/// Start the controller on its own thread and hand the window its link.
pub(crate) fn start(app: rune::AppHandle<Shell>, chords: Chords) {
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    std::thread::spawn(move || {
        let backend = choose(hypr::available());
        let link = Link { tx };
        let shown = chords.clone();
        handle.update(move |shell, _| shell.attach_shortcuts(link, shown));
        match backend {
            Backend::Hypr => hypr::run(handle, chords, rx),
            Backend::Rune => global::run(handle, chords, rx),
        }
    });
}

/// A link whose commands go nowhere, for tests and the headless preview.
#[cfg(test)]
pub(crate) fn test_link() -> Link {
    link_with_commands().0
}

/// A link and the commands it sends, for tests that watch the controller traffic.
#[cfg(test)]
pub(crate) fn link_with_commands() -> (Link, mpsc::Receiver<Command>) {
    let (tx, rx) = mpsc::channel();
    (Link { tx }, rx)
}

/// How a binding attempt ended, sent back to the window by whichever backend ran it.
#[derive(Debug)]
pub(crate) enum ShortcutEvent {
    Applied { action: Action, chord: Option<Shortcut> },
    Denied { action: Action, message: String },
    Revoked { action: Action, message: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shell;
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

    fn chords() -> Chords {
        Chords::new(Some(chord("ctrl+alt+c")), Some(chord("ctrl+alt+p")))
    }

    #[test]
    fn an_applied_chord_becomes_the_shown_and_saved_one() {
        let config_home = temp_config_home("applied");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        shell.attach_shortcuts(test_link(), chords());

        shell.on_shortcut_event(ShortcutEvent::Applied {
            action: Action::Pick,
            chord: Some(chord("ctrl+alt+k")),
        });

        assert_eq!(shell.shortcut(Action::Pick).applied, Some(chord("ctrl+alt+k")));
        assert_eq!(
            shell.shortcut(Action::Pick).recorder.shortcut(),
            Some(&chord("ctrl+alt+k"))
        );
        assert_eq!(Settings::load(&config_home).shortcut, Some(chord("ctrl+alt+k")));
        assert!(!shell.shortcut(Action::Pick).pending);
        assert_eq!(shell.shortcut(Action::Pick).message, None);
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn a_panel_chord_is_saved_under_the_panel_shortcut() {
        let config_home = temp_config_home("panel");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        shell.attach_shortcuts(test_link(), chords());

        shell.on_shortcut_event(ShortcutEvent::Applied {
            action: Action::Panel,
            chord: Some(chord("ctrl+alt+o")),
        });

        let saved = Settings::load(&config_home);
        assert_eq!(saved.panel_shortcut, Some(chord("ctrl+alt+o")));
        assert_eq!(saved.shortcut, Some(chord("ctrl+alt+c")), "the pick chord is untouched");
        assert_eq!(
            shell.shortcut(Action::Panel).recorder.shortcut(),
            Some(&chord("ctrl+alt+o"))
        );
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn a_denied_chord_keeps_the_old_one_and_says_why() {
        let mut shell = Shell::default();
        shell.attach_shortcuts(test_link(), chords());
        shell.shortcut_mut(Action::Pick).pending = true;

        shell.on_shortcut_event(ShortcutEvent::Denied {
            action: Action::Pick,
            message: "the compositor does not allow this key".into(),
        });

        assert_eq!(
            shell.shortcut(Action::Pick).applied,
            Some(chord("ctrl+alt+c")),
            "the old chord stays"
        );
        assert_eq!(
            shell.shortcut(Action::Pick).recorder.shortcut(),
            Some(&chord("ctrl+alt+c"))
        );
        assert_eq!(
            shell.shortcut(Action::Pick).message.as_deref(),
            Some("the compositor does not allow this key")
        );
        assert!(!shell.shortcut(Action::Pick).pending);
    }

    #[test]
    fn a_denied_panel_chord_keeps_the_old_panel_shortcut() {
        let mut shell = Shell::default();
        shell.attach_shortcuts(test_link(), chords());
        shell.shortcut_mut(Action::Panel).pending = true;

        shell.on_shortcut_event(ShortcutEvent::Denied {
            action: Action::Panel,
            message: "already in use".into(),
        });

        assert_eq!(
            shell.shortcut(Action::Panel).applied,
            Some(chord("ctrl+alt+p")),
            "the pick shortcut is not disturbed"
        );
        assert_eq!(
            shell.shortcut(Action::Pick).applied,
            Some(chord("ctrl+alt+c"))
        );
        assert_eq!(
            shell.shortcut(Action::Panel).message.as_deref(),
            Some("already in use")
        );
        assert!(!shell.shortcut(Action::Panel).pending);
    }

    #[test]
    fn recording_releases_both_bindings_and_restores_them_afterwards() {
        let (link, commands) = link_with_commands();
        let mut shell = Shell::default();
        shell.attach_shortcuts(link, chords());

        shell.shortcut_mut(Action::Pick).recorder.begin();
        shell.sync_shortcut_suspension();
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Suspend(Action::Pick))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Suspend(Action::Panel))
        ));

        shell.shortcut_mut(Action::Pick).recorder.cancel();
        shell.sync_shortcut_suspension();
        match commands.try_recv() {
            Ok(Command::Resume(Action::Pick, Some(chord))) => {
                assert_eq!(chord.to_string(), "ctrl+alt+c")
            }
            other => panic!("expected the pick chord back, got {other:?}"),
        }
        match commands.try_recv() {
            Ok(Command::Resume(Action::Panel, Some(chord))) => {
                assert_eq!(chord.to_string(), "ctrl+alt+p")
            }
            other => panic!("expected the panel chord back, got {other:?}"),
        }
    }

    #[test]
    fn recording_the_panel_shortcut_releases_both_bindings() {
        let (link, commands) = link_with_commands();
        let mut shell = Shell::default();
        shell.attach_shortcuts(link, chords());

        shell.shortcut_mut(Action::Panel).recorder.begin();
        shell.sync_shortcut_suspension();
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Suspend(Action::Pick))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Suspend(Action::Panel))
        ));
    }

    #[test]
    fn nothing_is_restored_while_a_new_chord_is_applying() {
        let (link, commands) = link_with_commands();
        let mut shell = Shell::default();
        shell.attach_shortcuts(link, chords());
        shell.shortcut_mut(Action::Pick).recorder.begin();
        shell.sync_shortcut_suspension();
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Suspend(Action::Pick))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Suspend(Action::Panel))
        ));

        // The recorder ended and a change is with the controller: the controller rebinds.
        shell.shortcut_mut(Action::Pick).recorder.cancel();
        shell.shortcut_mut(Action::Pick).pending = true;
        shell.sync_shortcut_suspension();
        match commands.try_recv() {
            Ok(Command::Resume(Action::Panel, Some(chord))) => {
                assert_eq!(chord.to_string(), "ctrl+alt+p")
            }
            other => panic!("expected the untouched panel chord back, got {other:?}"),
        }
        assert!(
            commands.try_recv().is_err(),
            "no resume for the action still applying"
        );

        // The accepted change clears pending; the next sync restores the new chord.
        shell.shortcut_mut(Action::Pick).pending = false;
        shell.shortcut_mut(Action::Pick).applied = Some(chord("ctrl+alt+k"));
        shell.sync_shortcut_suspension();
        match commands.try_recv() {
            Ok(Command::Resume(Action::Pick, Some(chord))) => {
                assert_eq!(chord.to_string(), "ctrl+alt+k")
            }
            other => panic!("expected the new chord, got {other:?}"),
        }
    }

    #[test]
    fn a_chord_maps_to_a_keysym_and_protocol_modifiers() {
        assert_eq!(keysym(&chord("ctrl+alt+c")), Some((0x63, 2 | 4)));
        assert_eq!(keysym(&chord("ctrl+alt+p")), Some((0x70, 2 | 4)));
        assert_eq!(keysym(&chord("shift+f13")), Some((0xffca, 1)), "f13 is XKB_KEY_F13");
        assert_eq!(keysym(&chord("super+bracketleft")), Some((0x5b, 8)));
        assert_eq!(keysym(&chord("ctrl+enter")), Some((0xff0d, 2)), "enter is XKB_KEY_Return");
        assert_eq!(keysym(&chord("alt+pageup")), Some((0xff55, 4)), "pageup is XKB_KEY_Prior");
        assert_eq!(keysym(&chord("ctrl+quote")), Some((0x27, 2)), "quote is XKB_KEY_apostrophe");
        assert_eq!(keysym(&chord("ctrl+backquote")), Some((0x60, 2)), "backquote is XKB_KEY_grave");
    }

    #[test]
    fn the_hyprland_backend_is_chosen_only_when_the_compositor_offers_it() {
        assert_eq!(choose(true), Backend::Hypr);
        assert_eq!(choose(false), Backend::Rune);
    }

    #[test]
    fn a_key_without_a_keysym_is_refused() {
        assert_eq!(keysym_for_name("fnord"), None);
        assert_eq!(keysym_for_name("Return"), Some(0xff0d));
    }

    #[test]
    fn a_revoked_binding_is_reported_without_claiming_a_new_chord() {
        let mut shell = Shell::default();
        shell.attach_shortcuts(test_link(), chords());
        shell.on_shortcut_event(ShortcutEvent::Revoked {
            action: Action::Pick,
            message: "the compositor withdrew it".into(),
        });
        assert_eq!(shell.shortcut(Action::Pick).applied, Some(chord("ctrl+alt+c")));
        assert_eq!(
            shell.shortcut(Action::Pick).message.as_deref(),
            Some("the compositor withdrew it")
        );
    }
}
