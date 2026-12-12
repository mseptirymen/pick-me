//! The fallback backend: Rune's own global shortcut (the portal on Wayland desktops that
//! honour it, an X11 grab, or a native registration).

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
pub(crate) fn apply(
    registrar: &mut dyn Registrar,
    current: Option<String>,
    chord: Option<&Shortcut>,
) -> Result<String, ShortcutError> {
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

pub(crate) fn run(app: AppHandle<Shell>, chord: Option<Shortcut>, commands: mpsc::Receiver<Command>) {
    let mut registrar = GlobalRegistrar { app: app.clone(), ids: Default::default() };
    let mut current = None;
    // The app loop may not be up yet; registration answers NotRunning until it is.
    loop {
        match apply(&mut registrar, current.clone(), chord.as_ref()) {
            Ok(id) => {
                current = (!id.is_empty()).then_some(id);
                break;
            }
            Err(ShortcutError::NotRunning) => std::thread::sleep(Duration::from_millis(50)),
            Err(err) => {
                let message = rune_kit::shortcut_error_message(&err, chord.as_ref());
                let chord = chord.clone();
                app.update(move |shell, _| {
                    shell.on_shortcut_event(ShortcutEvent::Denied { chord, message })
                });
                break;
            }
        }
    }
    while let Ok(command) = commands.recv() {
        match command {
            Command::Set(next) => match apply(&mut registrar, current.clone(), next.as_ref()) {
                Ok(id) => current = (!id.is_empty()).then_some(id),
                Err(err) => {
                    let message = rune_kit::shortcut_error_message(&err, next.as_ref());
                    let chord = next.clone();
                    app.update(move |shell, _| {
                        shell.on_shortcut_event(ShortcutEvent::Denied { chord, message })
                    });
                }
            },
            Command::Stop => break,
        }
    }
    // Dropping the registrar releases the current registration (and its binding lives only
    // while this app runs).
    let _ = registrar;
}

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
        refuse: Option<ShortcutError>,
    }

    impl Registrar for Fake {
        fn register(&mut self, chord: Option<&Shortcut>) -> Result<String, ShortcutError> {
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
        fake.refuse = Some(ShortcutError::Conflict);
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
