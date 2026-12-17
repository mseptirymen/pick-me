//! Pick Me: a menubar color picker built with Rune.

#![forbid(unsafe_code)]

mod capture;
mod desktop;
mod color;
mod eyedropper;
mod ipc;
mod picker;
mod settings;
mod settings_dialog;
mod shortcut;
mod update;

use rune::{
    App, AppSpec, DisplayTarget, KeyPolicy, OverlayHandle, OverlayInput, OverlayOptions,
    OverlayPlacement, OverlaySpec, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx,
};

use crate::color::{Hsv, Rgb};
use crate::eyedropper::Eyedropper;
use crate::picker::{CopyKind, PANEL_SIZE, Panel};
use crate::settings::Settings;
use crate::update::UpdateState;

/// The window's state for one app-owned shortcut.
#[derive(Default)]
pub(crate) struct ShortcutSlot {
    /// The chord the desktop currently has bound (what the recorder shows).
    pub(crate) applied: Option<rune::Shortcut>,
    /// A change is with the controller.
    pub(crate) pending: bool,
    /// The binding is released because a recorder is listening.
    pub(crate) suspended: bool,
    /// Why the desktop refused or withdrew a chord, shown under the recorder.
    pub(crate) message: Option<String>,
    pub(crate) recorder: rune_kit::ShortcutRecorderState,
}

impl ShortcutSlot {
    fn show(&mut self, chord: Option<rune::Shortcut>) {
        self.applied = chord.clone();
        self.recorder = rune_kit::ShortcutRecorderState::new(chord);
    }
}

/// The windowless host app: it owns the tray and the global shortcuts, and the two overlays
/// do the visible work. Its primary window is the settings window, opened on demand.
#[derive(Default)]
pub(crate) struct Shell {
    pub(crate) panel: Option<OverlayHandle<Panel>>,
    /// The settings window's snapshot of the panel's settings (the panel is the source of
    /// truth and pushes after every change).
    pub(crate) settings: Settings,
    pub(crate) settings_error: Option<String>,
    /// Which dropdown is open in the settings window, if any.
    pub(crate) open_menu: Option<settings_dialog::MenuKind>,
    pub(crate) config_home: std::path::PathBuf,
    /// Set when the settings window last closed. Kept for tests and debugging.
    pub(crate) done: bool,
    /// The shortcut controller, once it has picked its backend.
    pub(crate) shortcuts: Option<shortcut::Link>,
    /// Per-action shortcut state: pick at index 0, panel at index 1.
    pub(crate) shortcut_slots: [ShortcutSlot; 2],
    /// Which settings page is showing.
    pub(crate) page: settings_dialog::Page,
    /// The app handle workers use to report update progress back to the UI thread.
    pub(crate) app_handle: Option<rune::AppHandle<Shell>>,
    pub(crate) update_state: UpdateState,
    pub(crate) update_modal: bool,
    pub(crate) update_generation: u64,
}

impl Shell {
    pub(crate) fn shortcut(&self, action: shortcut::Action) -> &ShortcutSlot {
        &self.shortcut_slots[action.index()]
    }

    pub(crate) fn shortcut_mut(&mut self, action: shortcut::Action) -> &mut ShortcutSlot {
        &mut self.shortcut_slots[action.index()]
    }

    /// Install the controller link and the chords it bound at startup.
    pub(crate) fn attach_shortcuts(&mut self, link: shortcut::Link, chords: shortcut::Chords) {
        self.shortcuts = Some(link);
        self.show_shortcut(shortcut::Action::Pick, chords.pick);
        self.show_shortcut(shortcut::Action::Panel, chords.panel);
    }

    fn show_shortcut(&mut self, action: shortcut::Action, chord: Option<rune::Shortcut>) {
        let for_settings = chord.clone();
        self.shortcut_mut(action).show(chord);
        match action {
            shortcut::Action::Pick => self.settings.shortcut = for_settings,
            shortcut::Action::Panel => self.settings.panel_shortcut = for_settings,
        }
    }

    pub(crate) fn on_shortcut_event(&mut self, event: shortcut::ShortcutEvent) {
        match event {
            shortcut::ShortcutEvent::Applied { action, chord } => {
                let changed = self.shortcut(action).applied != chord;
                {
                    let slot = self.shortcut_mut(action);
                    slot.pending = false;
                    slot.message = None;
                    slot.show(chord.clone());
                }
                if changed {
                    self.set_shortcut(action, chord);
                }
            }
            shortcut::ShortcutEvent::Denied { action, message } => {
                let slot = self.shortcut_mut(action);
                slot.pending = false;
                slot.message = Some(message);
                let applied = slot.applied.clone();
                slot.show(applied);
            }
            shortcut::ShortcutEvent::Revoked { action, message } => {
                let slot = self.shortcut_mut(action);
                slot.message = Some(message);
                // Nothing is bound now: let the same chord be recorded again.
                slot.recorder.mark_unregistered();
            }
        }
    }

    /// Take the panel's snapshot of one shortcut unless its recorder is busy and the chord
    /// actually changed.
    pub(crate) fn sync_shortcut_slot(&mut self, action: shortcut::Action, chord: Option<rune::Shortcut>) {
        let slot = self.shortcut_mut(action);
        if !slot.recorder.is_recording() && slot.applied != chord {
            slot.show(chord);
        }
    }

    /// Release both global chords while either recorder listens, so the chord being recorded
    /// reaches the field instead of firing, and put the current chords back once recording
    /// ends (unless a change for that action is on its way to the controller).
    pub(crate) fn sync_shortcut_suspension(&mut self) {
        let recording = shortcut::Action::ALL
            .iter()
            .any(|action| self.shortcut(*action).recorder.is_recording());
        let Some(link) = self.shortcuts.clone() else {
            return;
        };
        for action in shortcut::Action::ALL {
            let slot = self.shortcut_mut(action);
            if recording && !slot.suspended {
                link.suspend(action);
                slot.suspended = true;
            } else if !recording && slot.suspended && !slot.pending {
                link.resume(action, slot.applied.clone());
                slot.suspended = false;
            }
        }
    }

    fn next_update_generation(&mut self) -> u64 {
        self.update_generation = self.update_generation.wrapping_add(1);
        self.update_generation
    }

    pub(crate) fn start_update_check(&mut self, manual: bool) {
        if self.update_state.is_busy() || self.update_modal {
            return;
        }
        if !manual && matches!(self.update_state, UpdateState::Available(_) | UpdateState::UpToDate) {
            return;
        }
        let Some(handle) = self.app_handle.clone() else {
            self.update_state = if manual {
                UpdateState::Failed { message: "Could not check for updates.".into(), manual: true, release: None }
            } else {
                UpdateState::Idle
            };
            return;
        };
        let generation = self.next_update_generation();
        self.update_state = UpdateState::Checking { manual };
        std::thread::spawn(move || {
            let result = update::check_latest(&update::SystemTools::new());
            handle.update(move |shell, _| shell.on_update_check(generation, result));
        });
    }

    pub(crate) fn on_update_check(&mut self, generation: u64, result: Result<Option<update::Release>, String>) {
        if generation != self.update_generation {
            return;
        }
        let manual = matches!(self.update_state, UpdateState::Checking { manual: true });
        self.update_state = match result {
            Ok(Some(release)) => UpdateState::Available(release),
            Ok(None) if manual => UpdateState::UpToDate,
            Ok(None) => UpdateState::Idle,
            Err(message) if manual => UpdateState::Failed { message, manual: true, release: None },
            Err(_) => UpdateState::Idle,
        };
        self.update_modal &= self.update_state.release().is_some();
    }

    pub(crate) fn open_update_modal(&mut self) {
        if matches!(self.update_state, UpdateState::Available(_)) {
            self.update_modal = true;
        }
    }

    pub(crate) fn cancel_update_modal(&mut self) {
        if self.update_state.is_installing() {
            return;
        }
        self.update_modal = false;
        if let UpdateState::Failed { release: Some(release), .. } = &self.update_state {
            self.update_state = UpdateState::Available(release.clone());
        }
    }

    pub(crate) fn confirm_update(&mut self) {
        if self.update_state.is_busy() {
            return;
        }
        let release = match &self.update_state {
            UpdateState::Available(release) | UpdateState::Failed { release: Some(release), .. } => release.clone(),
            _ => return,
        };
        let Some(handle) = self.app_handle.clone() else {
            self.update_state = UpdateState::Failed {
                message: "Could not start the update.".into(),
                manual: true,
                release: Some(release),
            };
            self.update_modal = true;
            return;
        };
        let generation = self.next_update_generation();
        self.update_state = UpdateState::Downloading(release.clone());
        let Ok(exe) = std::env::current_exe() else {
            self.on_install_failed(generation, release, "Could not find the running executable.".into());
            return;
        };
        let data_home = desktop::data_home();
        std::thread::spawn(move || {
            let phase_handle = handle.clone();
            let phase_release = release.clone();
            let mut on_phase = move |phase: update::InstallPhase| {
                let handle = phase_handle.clone();
                let release = phase_release.clone();
                handle.update(move |shell, _| shell.on_install_phase(generation, &release, phase));
            };
            let result = update::install_with(
                &release,
                &update::SystemTools::new(),
                &exe,
                &data_home,
                &std::env::temp_dir(),
                &mut on_phase,
            );
            match result {
                Ok(()) => match update::spawn_restart(&exe) {
                    Ok(()) => handle.update(move |shell, tx| shell.on_install_done(generation, release, tx)),
                    Err(err) => {
                        let message = format!("The update was installed, but it could not restart: {err}. Quit Pick Me from the tray and start it again.");
                        handle.update(move |shell, _| shell.on_install_failed(generation, release, message));
                    }
                },
                Err(message) => handle.update(move |shell, _| shell.on_install_failed(generation, release, message)),
            }
        });
    }

    pub(crate) fn on_install_phase(&mut self, generation: u64, release: &update::Release, phase: update::InstallPhase) {
        if generation != self.update_generation {
            return;
        }
        self.update_state = match phase {
            update::InstallPhase::Downloading => UpdateState::Downloading(release.clone()),
            update::InstallPhase::Installing => UpdateState::Installing(release.clone()),
        };
    }

    pub(crate) fn on_install_done(&mut self, generation: u64, release: update::Release, tx: &mut Tx) {
        if generation != self.update_generation {
            return;
        }
        self.update_state = UpdateState::Restarting(release);
        tx.quit();
    }

    pub(crate) fn on_install_failed(&mut self, generation: u64, release: update::Release, message: String) {
        if generation != self.update_generation {
            return;
        }
        self.update_state = UpdateState::Failed { message, manual: true, release: Some(release) };
        self.update_modal = true;
    }

    /// Persist an accepted chord through the panel when one is attached, as the other
    /// settings do.
    fn set_shortcut(&mut self, action: shortcut::Action, chord: Option<rune::Shortcut>) {
        match &self.panel {
            Some(panel) => {
                let panel = panel.clone();
                panel.update(move |panel, _| match action {
                    shortcut::Action::Pick => panel.set_shortcut(chord),
                    shortcut::Action::Panel => panel.set_panel_shortcut(chord),
                });
            }
            None => {
                match action {
                    shortcut::Action::Pick => self.settings.shortcut = chord,
                    shortcut::Action::Panel => self.settings.panel_shortcut = chord,
                }
                picker::persist_settings(&self.settings, &mut self.settings_error, &self.config_home);
            }
        }
    }
}

fn noop(_: &mut Panel) {}

fn copied_scene(panel: &mut Panel) {
    panel.copied = Some(CopyKind::Hex);
}

fn error_scene(panel: &mut Panel) {
    panel.notice = Some("Screen capture unavailable — install grim, spectacle, or import.".into());
}

fn settings_scene(panel: &mut Panel) {
    panel.show_settings = true;
}

fn is_headless(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "--snap" | "--tree" | "--script" | "--list-scenes" | "--list-windows" | "--trace" | "--strip" | "--video" | "--html" | "--desktop"
        )
    })
}

pub(crate) fn shell_page(shell: &mut Shell, tx: &mut Tx, page: settings_dialog::Page) {
    shell.page = page;
    // A page switch is navigation, not a layout change to watch: land it in one frame.
    tx.instant();
    // A page switch is navigation, not a layout change to watch: land it in one frame.
}

pub(crate) fn shell_record_shortcut(
    shell: &mut Shell,
    action: shortcut::Action,
    chord: Option<&rune::Shortcut>,
    _tx: &mut Tx,
) -> Result<(), rune::ShortcutError> {
    if shell.shortcut(action).pending || shell.shortcuts.is_none() {
        return Err(rune::ShortcutError::NotRunning);
    }
    if let Some(link) = &shell.shortcuts {
        link.set(action, chord.cloned());
    }
    let slot = shell.shortcut_mut(action);
    slot.pending = true;
    slot.message = None;
    Ok(())
}

pub(crate) fn shell_shortcut_recorder(
    shell: &mut Shell,
    action: shortcut::Action,
) -> &mut rune_kit::ShortcutRecorderState {
    &mut shell.shortcut_mut(action).recorder
}

/// The settings window's poll: notice the recorder starting or ending, so the global chord is
/// out of the way while it captures and back afterwards.
fn settings_poll(shell: &mut Shell, _time: f64, _tx: &mut Tx) -> bool {
    shell.sync_shortcut_suspension();
    false
}

fn open_shortcut(shell: &mut Shell, _tx: &mut Tx) {
    if let Some(panel) = &shell.panel {
        panel.update(|panel, tx| panel.toggle(tx));
    }
}

/// The panel shortcut: open the panel directly, never the eyedropper.
pub(crate) fn open_panel(shell: &mut Shell, _tx: &mut Tx) {
    if let Some(panel) = &shell.panel {
        panel.update(|panel, tx| panel.open(tx));
    }
}

/// What a launch does before any window, tray, or socket exists. The order of the checks is the
/// contract: `--version` must never render a preview or open a panel.
#[derive(Debug, PartialEq, Eq)]
enum Startup {
    Version,
    InstallDesktopEntry,
    RemoveDesktopEntry,
    Headless,
    Interactive,
}

fn startup(args: &[String]) -> Startup {
    if asks_for_version(args) {
        Startup::Version
    } else if args.iter().any(|arg| arg == "--install-desktop-entry") {
        Startup::InstallDesktopEntry
    } else if args.iter().any(|arg| arg == "--remove-desktop-entry") {
        Startup::RemoveDesktopEntry
    } else if is_headless(args) {
        Startup::Headless
    } else {
        Startup::Interactive
    }
}

/// The line `--version` prints.
fn version_line() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("PICK_ME_VERSION"))
}

/// `--version` wins over every other flag, so asking for the version can never open a panel
/// or talk to a running instance.
fn asks_for_version(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--version" || arg == "-V")
}

fn main() {
    update::wait_for_restart_previous();
    rune::set_app_id("dev.mich.pick-me");
    let args: Vec<String> = std::env::args().collect();
    match startup(&args) {
        Startup::Version => {
            println!("{}", version_line());
            return;
        }
        Startup::InstallDesktopEntry => {
            let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("pick-me"));
            match desktop::install(&exe, &desktop::data_home()) {
                Ok(path) => println!("Installed {}", path.display()),
                Err(err) => {
                    eprintln!("pick-me: could not install the desktop entry: {err}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Startup::RemoveDesktopEntry => {
            match desktop::remove(&desktop::data_home()) {
                Ok(()) => println!("Removed the desktop entry"),
                Err(err) => {
                    eprintln!("pick-me: could not remove the desktop entry: {err}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Startup::Headless => {
            preview();
            return;
        }
        Startup::Interactive => {}
    }
    let command = ipc::command_from_args();
    if command.is_none() && ipc::try_send("ping") {
        // A menubar instance is already running.
        return;
    }
    if let Some(command) = command
        && ipc::try_send(command)
    {
        return;
    }
    run(command);
}

/// Headless runs render this preview window. Native overlays are not created in headless mode,
/// so the same view is hosted in an ordinary window for `--snap` and `--tree`.
fn preview() {
    let spec = AppSpec::<Panel> {
        poll: Some(picker::poll),
        on_key: Some(picker::on_key),
        scenes: &[("default", noop), ("copied", copied_scene), ("error", error_scene), ("settings", settings_scene)],
        ..AppSpec::new("Pick Me", PANEL_SIZE, Panel::loaded, picker::view)
    };
    rune::run(spec);
}

fn run(command: Option<&'static str>) {
    // Load the saved settings once, here: the panel starts from them, and a launch-on-startup
    // entry is refreshed so it points at the binary that is running now (an install location
    // can change between logins).
    let config_home = desktop::config_home();
    let mut saved = settings::Settings::load(&config_home);
    if desktop::autostart_enabled(&config_home) {
        saved.launch_on_startup = true;
    }
    if saved.launch_on_startup {
        match std::env::current_exe() {
            Ok(exe) => {
                if let Err(err) = desktop::set_autostart(&exe, &config_home, true) {
                    eprintln!("pick-me: could not refresh the autostart entry: {err}");
                }
            }
            Err(err) => eprintln!("pick-me: could not find the app executable: {err}"),
        }
    }

    // The Shell's primary window is the settings window: hidden while the app runs in the
    // tray, opened on demand from the panel's gear button.
    let spec = AppSpec::<Shell> {
        min_size: Some((420.0, 280.0)),
        on_key: Some(settings_dialog::on_key),
        poll: Some(settings_poll),
        ..AppSpec::new("Pick Me Settings", settings_dialog::DIALOG_SIZE, Shell::default, settings_dialog::view)
    };
    let mut app = App::new(spec)
        .windowless()
        .accessory()
        .keep_running()
        .float_on_open()
        .on_close(settings_dialog::on_close);
    app.handle().set_color_scheme(saved.theme.color_scheme());
    let shell_handle = app.handle();
    let for_shell = shell_handle.clone();
    shell_handle.update(move |shell, _| shell.app_handle = Some(for_shell));
    // The app owns the shortcut: the controller binds it while the app runs and releases it
    // when the process ends.
    shortcut::start(app.handle(), shortcut::Chords::from(&saved));

    let panel_overlay = app.overlay(
        OverlaySpec::new("panel", PANEL_SIZE, picker::view)
            .options(OverlayOptions {
                placement: Some(OverlayPlacement::FullScreen),
                display: DisplayTarget::UnderPointer,
                input: OverlayInput::All,
                keys: KeyPolicy::OnDemand,
                prewarm: true,
                exclude_from_capture: true,
                ..Default::default()
            })
            .on_key(picker::on_key)
            .poll(picker::poll),
        Panel::with_settings(saved, config_home, command),
    );

    let eyedropper = app.overlay(
        OverlaySpec::new("eyedropper", (800.0, 600.0), eyedropper::view)
            .options(OverlayOptions {
                placement: Some(OverlayPlacement::FullScreen),
                display: DisplayTarget::Primary,
                input: OverlayInput::All,
                keys: KeyPolicy::OnDemand,
                prewarm: true,
                exclude_from_capture: true,
                ..Default::default()
            })
            .on_key(eyedropper::on_key)
            .poll(eyedropper::poll),
        Eyedropper::new(panel_overlay.clone()),
    );

    let panel_state = panel_overlay.clone();
    panel_overlay.update(move |panel, _| panel.set_handle(panel_state.clone()));
    let eyedropper_state = eyedropper.clone();
    eyedropper.update(move |state, _| state.set_handle(eyedropper_state.clone()));
    let eyedropper_for_panel = eyedropper.clone();
    panel_overlay.update(move |panel, _| panel.attach_eyedropper(eyedropper_for_panel.clone()));

    let shell_for_panel = app.handle();
    panel_overlay.update(move |panel, _| panel.attach_shell_handle(shell_for_panel.clone()));

    let shell_panel = panel_overlay.clone();
    app.handle().update(move |shell, _| shell.panel = Some(shell_panel.clone()));

    let tray_app = app.handle();
    let tray_panel = panel_overlay.clone();
    let tray = Tray::new(
        TraySpec::new("dev.mich.pick-me", "Pick Me", tray_icon())
            .tooltip("Pick Me — open with the shortcut or this icon")
            .menu(tray_menu()),
        move |event| match event {
            TrayEvent::Activate { .. } => tray_panel.update(|panel, tx| panel.show(tx)),
            TrayEvent::Menu(id) => match id.as_str() {
                "open" => tray_panel.update(|panel, tx| panel.show(tx)),
                "pick" => tray_panel.update(|panel, tx| panel.start_eyedropper(tx)),
                "copy" => tray_panel.update(|panel, tx| {
                    let kind = panel.settings.default_copy;
                    panel.copy(kind, tx);
                }),
                "settings" => tray_panel.update(|panel, _| panel.open_settings()),
                "quit" => tray_app.quit(),
                _ => {}
            },
            _ => {}
        },
    );
    if let Err(err) = &tray {
        eprintln!("pick-me: tray unavailable: {err}");
    }

    ipc::serve(app.handle(), panel_overlay.clone());

    // Updates queued before `app.run()` are dropped: the overlay loop is not live yet, and a
    // fresh launch from the shortcut (or `--open`/`--pick`) would do nothing. Keep nudging the
    // panel until one update runs, then apply the launch command there.
    if command.is_some() {
        let panel = panel_overlay.clone();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        std::thread::spawn(move || {
            for _ in 0..200 {
                let probe = done.clone();
                panel.update(move |panel, tx| {
                    if picker::run_pending(panel, tx) {
                        probe.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                });
                if done.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
    }

    app.run();
    drop(tray);
}

fn tray_menu() -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", "Open Pick Me"),
        TrayItem::action("pick", "Pick from Screen"),
        TrayItem::Separator,
        TrayItem::action("copy", "Copy Current Color"),
        TrayItem::Separator,
        TrayItem::action("settings", "Settings"),
        TrayItem::action("quit", "Quit"),
    ]
}

/// A 44×44 colour wheel: a white centre and a hue ring.
fn tray_icon() -> TrayIcon {
    const SIZE: u32 = 44;
    let center = (SIZE as f32 - 1.0) * 0.5;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let radius = (dx * dx + dy * dy).sqrt();
            let alpha = if radius <= 6.0 {
                1.0
            } else if radius <= 19.5 {
                (19.5 - radius).min(radius - 6.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let rgb = if radius < 7.0 {
                Rgb::new(255, 255, 255)
            } else {
                Hsv { h: dy.atan2(dx).to_degrees().rem_euclid(360.0), s: 0.8, v: 1.0 }.to_rgb()
            };
            let index = ((y * SIZE + x) * 4) as usize;
            pixels[index..index + 4].copy_from_slice(&[rgb.r, rgb.g, rgb.b, (alpha * 255.0).round() as u8]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_menu_puts_settings_directly_above_quit() {
        let menu = tray_menu();
        let action_ids: Vec<Option<&str>> = menu
            .iter()
            .map(|item| match item {
                TrayItem::Action { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        let settings = action_ids
            .iter()
            .position(|id| *id == Some("settings"))
            .expect("the tray menu has a settings item");
        let quit = action_ids
            .iter()
            .position(|id| *id == Some("quit"))
            .expect("the tray menu has a quit item");
        assert_eq!(settings + 1, quit, "settings sits directly above quit");
        match &menu[settings] {
            TrayItem::Action { label, enabled, .. } => {
                assert_eq!(label, "Settings");
                assert!(*enabled);
            }
            other => panic!("expected an enabled action, got {other:?}"),
        }
    }

    #[test]
    fn the_version_line_names_the_app_and_its_version() {
        assert_eq!(version_line(), format!("pick-me {}", env!("PICK_ME_VERSION")));
    }

    #[test]
    fn only_the_version_flags_ask_for_a_version() {
        let args = |rest: &[&str]| {
            std::iter::once("pick-me".to_string())
                .chain(rest.iter().map(|arg| arg.to_string()))
                .collect::<Vec<_>>()
        };
        assert!(asks_for_version(&args(&["--version"])));
        assert!(asks_for_version(&args(&["-V"])));
        assert!(!asks_for_version(&args(&[])));
        assert!(!asks_for_version(&args(&["--toggle"])));
        // The version flag wins even when a command flag rides along.
        assert!(asks_for_version(&args(&["--version", "--toggle"])));
    }

    #[test]
    fn the_version_flag_wins_over_every_other_startup_mode() {
        let args = |rest: &[&str]| {
            std::iter::once("pick-me".to_string())
                .chain(rest.iter().map(|arg| arg.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(startup(&args(&["--version"])), Startup::Version);
        // A headless flag must not turn `--version` into a rendered preview.
        assert_eq!(startup(&args(&["--version", "--snap"])), Startup::Version);
        assert_eq!(startup(&args(&["--snap"])), Startup::Headless);
        assert_eq!(startup(&args(&["--toggle"])), Startup::Interactive);
        assert_eq!(startup(&args(&["--install-desktop-entry"])), Startup::InstallDesktopEntry);
        assert_eq!(startup(&args(&["--remove-desktop-entry"])), Startup::RemoveDesktopEntry);
        // The version flag still outranks a desktop-entry action.
        assert_eq!(startup(&args(&["--version", "--install-desktop-entry"])), Startup::Version);
        assert_eq!(startup(&args(&[])), Startup::Interactive);
    }

    use crate::update::UpdateState;

    fn release(version: &str) -> crate::update::Release {
        crate::update::Release { version: version.into(), date: "Dec 17, 2026".into(), notes: "## New\n- Faster".into() }
    }

    #[test]
    fn a_newer_check_result_is_offered_and_stale_results_are_ignored() {
        let mut shell = Shell::default();
        shell.update_state = UpdateState::Checking { manual: true };
        shell.update_generation = 2;
        shell.on_update_check(1, Ok(Some(release("9.9.9"))));
        assert_eq!(shell.update_state, UpdateState::Checking { manual: true }, "stale generation is dropped");
        shell.on_update_check(2, Ok(Some(release("0.4.0"))));
        assert_eq!(shell.update_state, UpdateState::Available(release("0.4.0")));
    }

    #[test]
    fn automatic_check_failures_are_quiet_but_manual_ones_are_shown() {
        let mut shell = Shell::default();
        shell.update_generation = 1;
        shell.update_state = UpdateState::Checking { manual: false };
        shell.on_update_check(1, Err("offline".into()));
        assert_eq!(shell.update_state, UpdateState::Idle);
        shell.update_generation = 2;
        shell.update_state = UpdateState::Checking { manual: true };
        shell.on_update_check(2, Err("offline".into()));
        assert!(matches!(shell.update_state, UpdateState::Failed { manual: true, release: None, .. }));
    }

    #[test]
    fn the_modal_only_opens_for_an_available_update_and_cancel_returns_to_it() {
        let mut shell = Shell::default();
        shell.open_update_modal();
        assert!(!shell.update_modal, "nothing available, no modal");
        shell.update_state = UpdateState::Available(release("0.4.0"));
        shell.open_update_modal();
        assert!(shell.update_modal);
        shell.cancel_update_modal();
        assert!(!shell.update_modal);
        assert!(matches!(shell.update_state, UpdateState::Available(_)), "cancel keeps the offer");
    }

    #[test]
    fn confirm_update_without_a_worker_reports_an_error_instead_of_hanging() {
        let mut shell = Shell::default();
        shell.update_state = UpdateState::Available(release("0.4.0"));
        shell.update_modal = true;
        shell.confirm_update();
        assert!(matches!(
            &shell.update_state,
            UpdateState::Failed { message, manual: true, release: Some(_) }
                if message.contains("Could not start the update")
        ));
        assert!(shell.update_modal);
        shell.cancel_update_modal();
        assert!(!shell.update_modal);
        assert_eq!(shell.update_state, UpdateState::Available(release("0.4.0")));
    }

    #[test]
    fn a_check_without_a_worker_does_not_stick_busy() {
        let mut shell = Shell::default();
        shell.start_update_check(false);
        assert_eq!(shell.update_state, UpdateState::Idle);
        shell.start_update_check(true);
        assert!(matches!(shell.update_state, UpdateState::Failed { manual: true, release: None, .. }));
    }

    #[test]
    fn a_reopen_check_does_not_erase_a_known_update_offer() {
        let mut shell = Shell::default();
        shell.update_state = UpdateState::Available(release("0.4.0"));
        shell.start_update_check(false);
        assert_eq!(shell.update_state, UpdateState::Available(release("0.4.0")));
        shell.update_state = UpdateState::UpToDate;
        shell.start_update_check(false);
        assert_eq!(shell.update_state, UpdateState::UpToDate);
    }

    #[test]
    fn a_failed_install_keeps_the_modal_open_and_cancel_returns_to_the_offer() {
        let mut shell = Shell::default();
        shell.update_state = UpdateState::Downloading(release("0.4.0"));
        shell.update_modal = true;
        shell.update_generation = 1;
        shell.on_install_failed(1, release("0.4.0"), "checksum mismatch".into());
        assert!(matches!(&shell.update_state, UpdateState::Failed { message, release: Some(_), .. } if message == "checksum mismatch"));
        assert!(shell.update_modal);
        shell.cancel_update_modal();
        assert!(!shell.update_modal);
        assert_eq!(shell.update_state, UpdateState::Available(release("0.4.0")));
    }

    #[test]
    fn an_installing_update_cannot_be_cancelled_by_closing_the_modal() {
        let mut shell = Shell::default();
        shell.update_state = UpdateState::Installing(release("0.4.0"));
        shell.update_modal = true;
        shell.cancel_update_modal();
        assert!(shell.update_modal, "install cannot be cancelled");
    }
}
