//! The app-owned pick shortcut: a command channel for the window, the window's state machine,
//! and the backends that bind the chord (a compositor's client-managed hotkeys, or Rune).

use std::sync::mpsc;

use rune::Shortcut;

use crate::Shell;

pub(crate) mod global;
pub(crate) mod hypr;
pub(crate) mod protocol;

/// What the shortcut does, shown in the desktop's own settings where it lists the action.
pub(crate) const DESCRIPTION: &str = "Pick a color from the screen";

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

/// Which backend binds the chord.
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
    Set(Option<Shortcut>),
    /// Release the binding while the recorder listens, so the chord reaches it.
    Suspend,
    /// Put `chord` back after recording ends.
    Resume(Option<Shortcut>),
}

/// The window's end of the controller.
#[derive(Clone)]
pub(crate) struct Link {
    tx: mpsc::Sender<Command>,
}

impl Link {
    pub(crate) fn set(&self, chord: Option<Shortcut>) {
        let _ = self.tx.send(Command::Set(chord));
    }

    pub(crate) fn suspend(&self) {
        let _ = self.tx.send(Command::Suspend);
    }

    pub(crate) fn resume(&self, chord: Option<Shortcut>) {
        let _ = self.tx.send(Command::Resume(chord));
    }
}

fn choose(available: bool) -> Backend {
    if available { Backend::Hypr } else { Backend::Rune }
}

/// Start the controller on its own thread and hand the window its link.
pub(crate) fn start(app: rune::AppHandle<Shell>, chord: Option<Shortcut>) {
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    std::thread::spawn(move || {
        let backend = choose(hypr::available());
        let link = Link { tx };
        let shown = chord.clone();
        handle.update(move |shell, _| shell.attach_shortcuts(link, shown));
        match backend {
            Backend::Hypr => hypr::run(handle, chord, rx),
            Backend::Rune => global::run(handle, chord, rx),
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
    Applied(Option<Shortcut>),
    Denied { message: String },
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
            message: "the compositor does not allow this key".into(),
        });

        assert_eq!(shell.shortcut_applied, Some(chord("ctrl+alt+c")), "the old chord stays");
        assert_eq!(shell.shortcut_recorder.shortcut(), Some(&chord("ctrl+alt+c")));
        assert_eq!(shell.shortcut_message.as_deref(), Some("the compositor does not allow this key"));
        assert!(!shell.shortcut_pending);
    }

    #[test]
    fn recording_releases_the_binding_and_restores_it_afterwards() {
        let (link, commands) = link_with_commands();
        let mut shell = Shell::default();
        shell.attach_shortcuts(link, Some(chord("ctrl+alt+c")));

        shell.shortcut_recorder.begin();
        shell.sync_shortcut_suspension();
        assert!(matches!(commands.try_recv(), Ok(Command::Suspend)), "recording releases the chord");

        shell.shortcut_recorder.cancel();
        shell.sync_shortcut_suspension();
        match commands.try_recv() {
            Ok(Command::Resume(Some(chord))) => assert_eq!(chord.to_string(), "ctrl+alt+c"),
            other => panic!("expected the chord back, got {other:?}"),
        }
    }

    #[test]
    fn nothing_is_restored_while_a_new_chord_is_applying() {
        let (link, commands) = link_with_commands();
        let mut shell = Shell::default();
        shell.attach_shortcuts(link, Some(chord("ctrl+alt+c")));
        shell.shortcut_recorder.begin();
        shell.sync_shortcut_suspension();
        assert!(matches!(commands.try_recv(), Ok(Command::Suspend)));

        // The recorder ended and a change is with the controller: the controller rebinds.
        shell.shortcut_recorder.cancel();
        shell.shortcut_pending = true;
        shell.sync_shortcut_suspension();
        assert!(commands.try_recv().is_err(), "no resume while applying");

        // The accepted change clears pending; the next sync restores the new chord.
        shell.shortcut_pending = false;
        shell.shortcut_applied = Some(chord("ctrl+alt+k"));
        shell.sync_shortcut_suspension();
        match commands.try_recv() {
            Ok(Command::Resume(Some(chord))) => assert_eq!(chord.to_string(), "ctrl+alt+k"),
            other => panic!("expected the new chord, got {other:?}"),
        }
    }

    #[test]
    fn a_chord_maps_to_a_keysym_and_protocol_modifiers() {
        assert_eq!(keysym(&chord("ctrl+alt+c")), Some((0x63, 2 | 4)));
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
        shell.attach_shortcuts(test_link(), Some(chord("ctrl+alt+c")));
        shell.on_shortcut_event(ShortcutEvent::Revoked("the compositor withdrew it".into()));
        assert_eq!(shell.shortcut_applied, Some(chord("ctrl+alt+c")));
        assert_eq!(shell.shortcut_message.as_deref(), Some("the compositor withdrew it"));
    }
}
