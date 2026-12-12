//! Hyprland's client-managed hotkeys (`xx_hotkey_manager_v1`): the app commits its own chord
//! and the binding dies with this connection, so the shortcut works only while Pick Me runs.

use std::sync::mpsc;
use std::time::Duration;

use calloop::channel::{channel, Event as ChannelEvent};
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use rune::Shortcut;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::protocol::xx::xx_hotkey_manager_v1::{self, Modifiers, XxHotkeyManagerV1};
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
    /// The chord the compositor currently has bound.
    current: Option<Shortcut>,
}

impl State {
    fn emit(&self, event: ShortcutEvent) {
        let app = self.app.clone();
        app.update(move |shell, _| shell.on_shortcut_event(event));
    }

    /// Release the binding while the recorder listens, without telling the window the
    /// shortcut was withdrawn.
    fn suspend(&mut self) {
        if let Some(hotkey) = self.hotkey.take() {
            hotkey.destroy();
        }
        self.current = None;
        self.pending = None;
    }

    fn resume(&mut self, chord: Option<Shortcut>) {
        if chord != self.current {
            self.commit(chord);
        }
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
            let _ = chord;
            self.emit(ShortcutEvent::Denied { message: "This key cannot be bound on this desktop.".into() });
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
        hotkey.set_key_trigger(keysym, Modifiers::from_bits_retain(mods));
        hotkey.commit();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut State,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
    }
}

impl Dispatch<XxHotkeyManagerV1, ()> for State {
    fn event(
        _: &mut State,
        _: &XxHotkeyManagerV1,
        _: xx_hotkey_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
    }
}

impl Dispatch<XxHotkeyV1, ()> for State {
    fn event(
        state: &mut State,
        _: &XxHotkeyV1,
        event: xx_hotkey_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match event {
            xx_hotkey_v1::Event::Bound => {
                if let Some(pending) = state.pending.take() {
                    state.current = pending.clone();
                    state.emit(ShortcutEvent::Applied(pending));
                }
            }
            xx_hotkey_v1::Event::Denied { reason: _, message } => {
                state.pending = None;
                state.emit(ShortcutEvent::Denied {
                    message: if message.is_empty() {
                        "The desktop refused this shortcut.".into()
                    } else {
                        message
                    },
                });
            }
            xx_hotkey_v1::Event::Revoked { message } => {
                // The protocol says a revoked object is finished; a new chord needs a new one.
                if let Some(hotkey) = state.hotkey.take() {
                    hotkey.destroy();
                }
                state.pending = None;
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
    globals
        .contents()
        .with_list(|list| list.iter().any(|global| global.interface == INTERFACE))
}

/// The connection or the manager disappeared before a binding existed: say so, so the window
/// does not claim a shortcut that is not active.
fn fail(app: &rune::AppHandle<Shell>, message: &str) {
    let app = app.clone();
    let message = message.to_owned();
    app.update(move |shell, _| shell.on_shortcut_event(ShortcutEvent::Revoked(message)));
}

/// Bind `chord` and pump the command channel until the app quits. Call only when
/// [`available`] is true.
pub(crate) fn run(
    app: rune::AppHandle<Shell>,
    chord: Option<Shortcut>,
    commands: mpsc::Receiver<Command>,
) {
    let Ok(connection) = Connection::connect_to_env() else {
        fail(&app, "No Wayland display is reachable; the shortcut is not bound.");
        return;
    };
    let Ok((globals, queue)) = registry_queue_init::<State>(&connection) else {
        fail(&app, "The compositor did not answer; the shortcut is not bound.");
        return;
    };
    let qh = queue.handle();
    let Ok(manager) = globals.bind::<XxHotkeyManagerV1, State, ()>(&qh, 1..=1, ()) else {
        fail(&app, "This compositor offers no client-managed hotkeys; the shortcut is not bound.");
        return;
    };
    manager.set_app_id(APP_ID.into());

    let mut event_loop = EventLoop::<State>::try_new().expect("an event loop");
    let handle = event_loop.handle();
    let signal = event_loop.get_signal();
    WaylandSource::new(connection, queue)
        .insert(handle.clone())
        .expect("the wayland source");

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
            ChannelEvent::Msg(Command::Suspend) => state.suspend(),
            ChannelEvent::Msg(Command::Resume(chord)) => state.resume(chord),
            ChannelEvent::Closed => {
                if let Some(hotkey) = state.hotkey.take() {
                    hotkey.destroy();
                }
                signal.stop();
            }
        })
        .expect("the command channel");

    let mut state = State { app, manager, hotkey: None, qh: qh.clone(), pending: None, current: None };
    state.commit(chord);
    let _ = event_loop.run(Duration::from_millis(500), &mut state, |_| {});
}
