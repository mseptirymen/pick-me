//! The app-owned pick shortcut: a command channel for the window, the window's state machine,
//! and the backends that bind the chord (a compositor's client-managed hotkeys, or Rune).

use std::sync::mpsc;

use rune::Shortcut;

/// Which backend binds the chord; the window uses it for the hint under the recorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    /// The compositor manages the binding (`xx_hotkey_manager_v1`).
    Hypr,
    /// Rune's global shortcut (portal, X11 grab, or native registration).
    Rune,
}

/// What the window asks the controller to do.
pub(crate) enum Command {
    Set(Option<Shortcut>),
    Stop,
}

/// The window's end of the controller.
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

/// A link whose commands go nowhere, for tests and the headless preview.
#[cfg(test)]
pub(crate) fn test_link() -> Link {
    let (tx, _rx) = mpsc::channel();
    Link { tx, backend: Backend::Rune }
}

/// How a binding attempt ended, sent back to the window by whichever backend ran it.
#[derive(Debug)]
pub(crate) enum ShortcutEvent {
    Applied(Option<Shortcut>),
    Denied { chord: Option<Shortcut>, message: String },
    Revoked(String),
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
