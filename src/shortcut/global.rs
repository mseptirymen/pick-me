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
    ids: std::collections::HashMap<u64, rune::ShortcutId>,
    next: u64,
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
        self.next += 1;
        self.ids.insert(self.next, id);
        Ok(self.next.to_string())
    }

    fn release(&mut self, id: String) {
        if let Ok(key) = id.parse::<u64>()
            && let Some(shortcut) = self.ids.remove(&key)
        {
            let _ = self.app.unregister_shortcut(shortcut);
        }
    }
}

/// Apply every change the window sends, announcing each outcome.
fn pump<R: Registrar>(registrar: &mut R, commands: mpsc::Receiver<Command>, mut current: Option<String>, mut emit: impl FnMut(ShortcutEvent)) {
    while let Ok(command) = commands.recv() {
        match command {
            Command::Set(next) => match apply(registrar, current.clone(), next.as_ref()) {
                Ok(id) => {
                    current = (!id.is_empty()).then_some(id);
                    emit(ShortcutEvent::Applied(next));
                }
                Err(err) => {
                    let message = rune_kit::shortcut_error_message(&err, next.as_ref());
                    emit(ShortcutEvent::Denied { message });
                }
            },
            Command::Suspend => {
                if let Some(id) = current.take() {
                    registrar.release(id);
                }
            }
            Command::Resume(chord) => {
                if current.is_none() {
                    match apply(registrar, None, chord.as_ref()) {
                        Ok(id) => current = (!id.is_empty()).then_some(id),
                        Err(err) => {
                            let message = rune_kit::shortcut_error_message(&err, chord.as_ref());
                            emit(ShortcutEvent::Denied { message });
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn run(app: AppHandle<Shell>, chord: Option<Shortcut>, commands: mpsc::Receiver<Command>) {
    let mut registrar = GlobalRegistrar { app: app.clone(), ids: Default::default(), next: 0 };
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
                app.update(move |shell, _| {
                    shell.on_shortcut_event(ShortcutEvent::Revoked(message))
                });
                break;
            }
        }
    }
    pump(&mut registrar, commands, current, |event| {
        app.update(move |shell, _| shell.on_shortcut_event(event));
    });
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
        /// Refuse the registration with this 1-based number.
        refuse_at: Option<usize>,
    }

    impl Registrar for Fake {
        fn register(&mut self, chord: Option<&Shortcut>) -> Result<String, ShortcutError> {
            if self.refuse_at == Some(self.registered.len() + 1) {
                return Err(ShortcutError::Conflict);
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
    fn an_accepted_change_is_announced() {
        let mut fake = Fake::default();
        let (tx, rx) = mpsc::channel();
        tx.send(Command::Set(Some(chord("ctrl+alt+k")))).unwrap();
        tx.send(Command::Set(Some(chord("super+j")))).unwrap();
        drop(tx);
        let mut events = Vec::new();
        pump(&mut fake, rx, None, |event| events.push(event));
        match &events[..] {
            [ShortcutEvent::Applied(Some(first)), ShortcutEvent::Applied(Some(second))] => {
                assert_eq!(first.to_string(), "ctrl+alt+k");
                assert_eq!(second.to_string(), "super+j");
            }
            other => panic!("expected two applied events, got {other:?}"),
        }
    }

    #[test]
    fn suspending_releases_the_chord_and_resuming_binds_it_again() {
        let mut fake = Fake::default();
        let (tx, rx) = mpsc::channel();
        tx.send(Command::Set(Some(chord("ctrl+alt+c")))).unwrap();
        tx.send(Command::Suspend).unwrap();
        tx.send(Command::Resume(Some(chord("ctrl+alt+c")))).unwrap();
        drop(tx);
        let mut events = Vec::new();
        pump(&mut fake, rx, None, |event| events.push(event));
        assert_eq!(fake.registered.len(), 2, "the chord is registered again after the suspend");
        assert_eq!(fake.released.len(), 1, "the recording released the chord");
        assert!(matches!(events[0], ShortcutEvent::Applied(_)));
        assert_eq!(events.len(), 1, "suspend and resume are window bookkeeping, not changes");
    }

    #[test]
    fn a_refused_change_is_reported_and_the_old_binding_stays() {
        let mut fake = Fake { refuse_at: Some(2), ..Fake::default() };
        let (tx, rx) = mpsc::channel();
        tx.send(Command::Set(Some(chord("ctrl+alt+k")))).unwrap();
        tx.send(Command::Set(Some(chord("super+j")))).unwrap();
        drop(tx);
        let mut events = Vec::new();
        pump(&mut fake, rx, None, |event| events.push(event));
        assert!(matches!(events[0], ShortcutEvent::Applied(_)));
        assert!(matches!(events[1], ShortcutEvent::Denied { .. }));
        assert_eq!(fake.released, Vec::<String>::new());
    }

    #[test]
    fn a_refused_chord_leaves_the_old_registration_alone() {
        let mut fake = Fake::default();
        let old = apply(&mut fake, None, Some(&chord("ctrl+alt+c"))).expect("binds");
        fake.refuse_at = Some(2);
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
