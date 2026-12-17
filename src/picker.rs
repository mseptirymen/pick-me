//! The picker panel: state, view and interactions. It runs as a native Rune overlay so it can
//! anchor under the menu bar and take keys without a window of its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rune::tok::{self, type_};
use rune::{
    AppHandle, Color, Cx, Drag, El, Icon, Key, KeyEvent, OverlayHandle, TextEdit, Tx, col, el, icon,
    row, spacer, text, text_input,
};
use rune_kit::{Keybind, KeybindMetrics, Kit};

use crate::capture;
use crate::color::{Hsv, Rgb};
use crate::eyedropper::Eyedropper;
use crate::Shell;
use crate::settings::{Settings, ThemeMode};
use crate::settings_dialog::{MenuKind, SegmentAction};

pub const PANEL_SIZE: (f32, f32) = (320.0, 581.0);
const INNER_WIDTH: f32 = PANEL_SIZE.0 - 28.0;
const SV_SIZE: f32 = INNER_WIDTH;
const CARD_GAP: f32 = 12.0;
/// The notice's label line joins the body after one card gap.
const NOTICE_ROW: f32 = CARD_GAP + 15.0;

fn default_color() -> Rgb {
    Rgb::new(79, 141, 247)
}

static EYEDROPPER_ICON: Icon = Icon {
    name: "eyedropper",
    view: 24.0,
    body: r#"<path d="M19.4 3.6a2.1 2.1 0 0 0-3 0l-2.1 2.1-1.5-1.5-1.5 1.5 1.5 1.5-7.6 7.6L4 19l1.1 1 4.2-1.2 7.6-7.6 1.5 1.5 1.5-1.5-1.5-1.5 2.1-2.1a2.1 2.1 0 0 0 0-3Z" fill="currentColor"/>"#,
};

/// Three sliders: the cog's teeth mush together at button size, sliders stay legible.
static GEAR_ICON: Icon = Icon {
    name: "settings-sliders",
    view: 24.0,
    body: r#"<path d="M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3M14 2v4M8 10v4M16 18v4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static COPY_ICON: Icon = Icon {
    name: "panel-copy",
    view: 24.0,
    body: r#"<rect x="8" y="8" width="14" height="14" rx="2" fill="none" stroke="currentColor" stroke-width="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static CHECK_ICON: Icon = Icon {
    name: "panel-check",
    view: 24.0,
    body: r#"<path d="M20 6 9 17l-5-5" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKind {
    Hex,
    Rgb,
    Hsl,
}

impl CopyKind {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Rgb => "rgb",
            Self::Hsl => "hsl",
        }
    }

    pub(crate) fn from_key(text: &str) -> Option<Self> {
        match text.trim() {
            "hex" => Some(Self::Hex),
            "rgb" => Some(Self::Rgb),
            "hsl" => Some(Self::Hsl),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
        }
    }

    /// The plain value copied to the clipboard.
    pub(crate) fn value(self, rgb: Rgb) -> String {
        match self {
            Self::Hex => rgb.hex(),
            Self::Rgb => rgb.rgb_text(),
            Self::Hsl => rgb.hsl_text(),
        }
    }

    /// The value as previews show it: RGB and HSL carry their format label so the readout has
    /// context; HEX already does with its leading `#`.
    pub(crate) fn preview(self, rgb: Rgb) -> String {
        match self {
            Self::Hex => rgb.hex(),
            Self::Rgb => format!("RGB ({})", rgb.rgb_text()),
            Self::Hsl => format!("HSL ({})", rgb.hsl_text()),
        }
    }
}

pub struct Panel {
    pub hsv: Hsv,
    pub hex: TextEdit,
    pub hex_invalid: bool,
    pub copied: Option<CopyKind>,
    copied_at: Option<Instant>,
    pub notice: Option<String>,
    pub picking: bool,
    pub settings: Settings,
    /// Preview only: render the settings window in the preview window. Live, settings are
    /// the Shell's primary window and this stays false.
    pub show_settings: bool,
    /// Why the last settings change could not be saved, shown in the settings footer.
    pub settings_error: Option<String>,
    /// Which dropdown is open, preview only (the live window is the Shell's).
    pub open_menu: Option<MenuKind>,
    /// Which settings page the preview shows (live, the Shell owns this).
    pub page: crate::settings_dialog::Page,
    /// The preview's recorder states (live, the Shell owns these).
    pub shortcut_recorder: rune_kit::ShortcutRecorderState,
    pub panel_shortcut_recorder: rune_kit::ShortcutRecorderState,
    shell_handle: Option<AppHandle<Shell>>,
    /// The XDG config home settings and the autostart entry live under. Injected so tests
    /// never touch the real config.
    config_home: PathBuf,
    visible: bool,
    reassert_keys: bool,
    /// A launch command waiting for the overlay loop's first poll. Updates queued before the
    /// loop is live are dropped, so `--toggle` applies itself once the panel runs.
    pending: Option<&'static str>,
    /// A pick hides the panel while the mouse button is still down. Show it only after the
    /// click's press and release are over, or the press is replayed on the new scrim and
    /// dismisses the picker immediately.
    pending_show: bool,
    handle: Option<OverlayHandle<Panel>>,
    eyedropper: Option<OverlayHandle<Eyedropper>>,
    /// Identifies the pick in flight. Shared with the eyedropper so a capture that finishes
    /// after the pick was cancelled is recognised as stale and dropped instead of shown.
    pick_counter: Arc<AtomicU64>,
}

impl Default for Panel {
    fn default() -> Self {
        let default = default_color();
        let settings = Settings::default();
        Self {
            hsv: default.hsv(),
            hex: TextEdit::new(default.hex()),
            hex_invalid: false,
            copied: None,
            copied_at: None,
            notice: None,
            picking: false,
            settings: settings.clone(),
            show_settings: false,
            settings_error: None,
            open_menu: None,
            page: crate::settings_dialog::Page::default(),
            shortcut_recorder: rune_kit::ShortcutRecorderState::new(settings.shortcut.clone()),
            panel_shortcut_recorder: rune_kit::ShortcutRecorderState::new(settings.panel_shortcut.clone()),
            shell_handle: None,
            config_home: crate::desktop::config_home(),
            visible: false,
            reassert_keys: false,
            pending: None,
            pending_show: false,
            handle: None,
            eyedropper: None,
            pick_counter: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl Panel {
    /// A panel that runs `command` (`open`, `pick` or `toggle`) on its first poll. A launch
    /// command cannot be queued as an update: the overlay loop is not live yet and drops it.
    #[cfg(test)]
    pub fn with_startup(command: Option<&'static str>) -> Self {
        Self { pending: command, ..Self::default() }
    }

    /// A panel with saved settings loaded from `config_home`.
    pub fn with_settings(settings: Settings, config_home: PathBuf, command: Option<&'static str>) -> Self {
        Self {
            shortcut_recorder: rune_kit::ShortcutRecorderState::new(settings.shortcut.clone()),
            panel_shortcut_recorder: rune_kit::ShortcutRecorderState::new(settings.panel_shortcut.clone()),
            settings,
            config_home,
            pending: command,
            ..Self::default()
        }
    }

    /// A panel with the settings saved on this machine. An autostart entry left behind by
    /// hand counts as enabled even if the settings file says otherwise.
    pub fn loaded() -> Self {
        let config_home = crate::desktop::config_home();
        let mut settings = Settings::load(&config_home);
        if crate::desktop::autostart_enabled(&config_home) {
            settings.launch_on_startup = true;
        }
        Self::with_settings(settings, config_home, None)
    }
}

impl Panel {
    pub fn rgb(&self) -> Rgb {
        self.hsv.to_rgb()
    }

    pub fn set_color(&mut self, rgb: Rgb) {
        self.hsv = rgb.hsv();
        self.hex.text = rgb.hex();
        self.hex_invalid = false;
    }

    pub fn set_handle(&mut self, handle: OverlayHandle<Panel>) {
        self.handle = Some(handle);
    }

    pub fn attach_eyedropper(&mut self, overlay: OverlayHandle<Eyedropper>) {
        let counter = self.pick_counter.clone();
        let copy = self.settings.default_copy;
        overlay.update(move |eyedropper, _| {
            eyedropper.share_pick_counter(counter);
            eyedropper.set_default_copy(copy);
        });
        self.eyedropper = Some(overlay);
    }

    pub fn attach_shell_handle(&mut self, handle: AppHandle<Shell>) {
        self.shell_handle = Some(handle);
    }

    /// Hide the picker and open the settings window with a snapshot of the settings.
    pub fn open_settings(&mut self) {
        self.hide();
        if let Some(shell) = &self.shell_handle {
            let settings = self.settings.clone();
            let settings_error = self.settings_error.clone();
            shell.update(move |shell, tx| {
                shell.sync_settings(tx, settings, settings_error);
                shell.start_update_check(false);
            });
            shell.open();
        }
    }

    /// Push the current settings to the settings window, if it is attached. Called after
    /// every change the panel persists, so the window never shows a stale snapshot.
    fn push_settings_to_shell(&self) {
        if let Some(shell) = &self.shell_handle {
            let settings = self.settings.clone();
            let settings_error = self.settings_error.clone();
            shell.update(move |shell, tx| shell.sync_settings(tx, settings, settings_error));
        }
    }

    /// Whether `generation` is still the pick in flight: started, not yet cancelled or shown
    /// over. Capture workers check this before showing anything.
    pub fn pick_is_current(&self, generation: u64) -> bool {
        self.picking && self.pick_counter.load(Ordering::SeqCst) == generation
    }

    fn invalidate_pick(&mut self) {
        self.pick_counter.fetch_add(1, Ordering::SeqCst);
    }

    pub fn show(&mut self, tx: &mut Tx) {
        if self.picking {
            self.invalidate_pick();
            if let Some(overlay) = &self.eyedropper {
                overlay.hide();
            }
            self.picking = false;
        }
        if let Some(handle) = &self.handle {
            handle.show();
            handle.request_keys();
        }
        self.visible = true;
        self.pending_show = false;
        self.reassert_keys = true;
        self.notice = None;
        self.show_settings = false;
        let end = self.hex.text.len();
        self.hex.set_selection(0, end);
        tx.focus_when_shown("hex", false);
        // A freshly mapped layer surface can commit its initial key policy before the explicit
        // request is applied; ask again once it is live.
        tx.wake_after(Duration::from_millis(150));
    }

    pub fn hide(&mut self) {
        self.pending_show = false;
        if let Some(handle) = &self.handle {
            handle.release_keys();
            handle.hide();
        }
        self.visible = false;
    }

    /// The app's main entry point (the global shortcut and `--toggle`): start a screen pick,
    /// or cancel one that is already in progress.
    pub fn toggle(&mut self, tx: &mut Tx) {
        if self.picking {
            self.cancel_pick();
        } else {
            self.start_eyedropper(tx);
        }
    }

    /// The panel shortcut: open the panel directly or close it when it is already showing.
    /// It never starts the eyedropper.
    pub fn open(&mut self, tx: &mut Tx) {
        if self.visible {
            self.hide();
        } else {
            self.show(tx);
        }
    }

    /// Return from the eyedropper with its result (or `None` on cancel). A real pick copies
    /// the default format before the picker opens; a cancel leaves the clipboard alone.
    pub fn restore_pick(&mut self, color: Option<Rgb>, tx: &mut Tx) {
        self.picking = false;
        if let Some(color) = color {
            self.set_color(color);
            let kind = self.settings.default_copy;
            self.copy(kind, tx);
        }
        if self.handle.is_some() {
            // Map the panel after the pick's click has finished, not in the middle of its press.
            self.pending_show = true;
            tx.wake_after(Duration::from_millis(200));
        } else {
            self.show(tx);
        }
    }

    /// Capture the primary display on a worker thread, then show the picking overlay. A capture
    /// that cannot start reopens the panel with the reason, so the shortcut never leaves the
    /// user with nothing on screen.
    pub fn start_eyedropper(&mut self, tx: &mut Tx) {
        if self.picking {
            return;
        }
        let Some(handle) = self.handle.clone() else { return };
        if self.eyedropper.is_none() {
            self.show_notice("Screen picking is unavailable.".into(), tx);
            return;
        }
        let Some(target) = capture::Target::primary() else {
            self.show_notice(capture::CaptureError::NoDisplay.message(), tx);
            return;
        };
        let generation = self.pick_counter.fetch_add(1, Ordering::SeqCst) + 1;
        self.picking = true;
        self.notice = None;
        let was_visible = self.visible;
        self.hide();
        // Freeze the screen only once the compositor has processed the hide, so the panel is
        // not in the capture. `after_hidden` waits for exactly that (a sync roundtrip on
        // Wayland, at once when already hidden). When the panel was up, the worker also
        // pauses briefly first: processing the destroy is not the same as having presented
        // a frame without the panel, and a screencopy taken in between can still freeze
        // the last presented frame, panel included.
        let panel_handle = handle.clone();
        handle.after_hidden(move |panel, _| {
            if !panel.pick_is_current(generation) {
                return;
            }
            std::thread::spawn(move || {
                if was_visible {
                    std::thread::sleep(Duration::from_millis(240));
                }
                match capture::capture(&target) {
                Ok(capture) => {
                    panel_handle.update(move |panel, _| {
                        if !panel.pick_is_current(generation) {
                            return;
                        }
                        if let Some(overlay) = panel.eyedropper.clone() {
                            overlay.update(move |eyedropper, tx| {
                                eyedropper.begin(capture, generation, tx);
                            });
                        }
                    });
                }
                Err(err) => {
                    eprintln!("pick-me: {err}");
                    let message = err.message();
                    panel_handle.update(move |panel, tx| {
                        if panel.pick_is_current(generation) {
                            panel.picking = false;
                            panel.show_notice(message, tx);
                        }
                    });
                }
                }
            });
        });
    }

    /// Open the panel with a notice. `show` clears stale notices, so set this one after it.
    fn show_notice(&mut self, message: String, tx: &mut Tx) {
        self.show(tx);
        self.notice = Some(message);
    }

    pub fn cancel_pick(&mut self) {
        self.invalidate_pick();
        if let Some(overlay) = &self.eyedropper {
            overlay.release_keys();
            overlay.hide();
        }
        self.picking = false;
    }

    fn set_sv(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.hsv.s = (x / width).clamp(0.0, 1.0);
        self.hsv.v = 1.0 - (y / height).clamp(0.0, 1.0);
        self.hex.text = self.rgb().hex();
        self.hex_invalid = false;
    }

    fn set_hue(&mut self, x: f32, width: f32) {
        self.hsv.h = (x / width).clamp(0.0, 1.0) * 360.0;
        self.hex.text = self.rgb().hex();
        self.hex_invalid = false;
    }

    fn on_hex_typed(&mut self) {
        self.hex_invalid = false;
        if let Some(rgb) = Rgb::parse(&self.hex.text) {
            self.hsv = rgb.hsv();
        }
    }

    fn on_hex_submit(&mut self) {
        match Rgb::parse(&self.hex.text) {
            Some(rgb) => self.set_color(rgb),
            None => self.hex_invalid = true,
        }
    }

    /// Apply a theme mode and save it. A failed save keeps the change in memory and is
    /// surfaced in the settings footer.
    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.settings.theme = theme;
        self.persist();
        // Keep the settings window's native chrome on the same theme.
        if let Some(shell) = &self.shell_handle {
            shell.set_color_scheme(theme.color_scheme());
        }
    }

    /// Apply the default copy format and save it, keeping the live eyedropper chip in sync.
    pub fn set_default_copy(&mut self, kind: CopyKind) {
        self.settings.default_copy = kind;
        if let Some(overlay) = &self.eyedropper {
            let overlay = overlay.clone();
            overlay.update(move |eyedropper, _| eyedropper.set_default_copy(kind));
        }
        self.persist();
    }

    /// Apply the pick shortcut and save it. The controller has already bound it.
    pub fn set_shortcut(&mut self, chord: Option<rune::Shortcut>) {
        self.settings.shortcut = chord;
        self.persist();
    }

    /// Apply the panel shortcut and save it. The controller has already bound it.
    pub fn set_panel_shortcut(&mut self, chord: Option<rune::Shortcut>) {
        self.settings.panel_shortcut = chord;
        self.persist();
    }

    /// Turn launch-on-startup on or off. The autostart entry is written first, so a failure
    /// leaves the switch where it was instead of claiming a start that will not happen.
    pub fn set_launch_on_startup(&mut self, enabled: bool) {
        if apply_launch_on_startup(&mut self.settings, &mut self.settings_error, &self.config_home, enabled) {
            self.persist();
        } else {
            self.push_settings_to_shell();
        }
    }

    fn persist(&mut self) {
        persist_settings(&self.settings, &mut self.settings_error, &self.config_home);
        self.push_settings_to_shell();
    }

    pub fn copy(&mut self, kind: CopyKind, tx: &mut Tx) {
        tx.copy(kind.value(self.rgb()));
        self.copied = Some(kind);
        self.copied_at = Some(Instant::now());
        tx.wake_after(Duration::from_millis(1200));
    }
}

/// Save `settings` under `config_home`, recording any failure in `settings_error` (cleared
/// on success). Shared with the settings dialog's unwired fallback.
pub(crate) fn persist_settings(settings: &Settings, settings_error: &mut Option<String>, config_home: &Path) {
    *settings_error = match settings.save(config_home) {
        Ok(_) => None,
        Err(err) => Some(format!("Could not save settings: {err}")),
    };
}

/// Write or remove the autostart entry and set `launch_on_startup` accordingly. Returns
/// whether the change took, so callers can leave the switch where it was on failure.
pub(crate) fn apply_launch_on_startup(
    settings: &mut Settings,
    settings_error: &mut Option<String>,
    config_home: &Path,
    enabled: bool,
) -> bool {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(err) => {
            *settings_error = Some(format!("Could not find the app executable: {err}"));
            return false;
        }
    };
    match crate::desktop::set_autostart(&exe, config_home, enabled) {
        Ok(()) => {
            settings.launch_on_startup = enabled;
            true
        }
        Err(err) => {
            *settings_error = Some(format!("Could not update the autostart entry: {err}"));
            false
        }
    }
}

/// Drive the panel from a launch or socket command.
pub fn run_command(panel: &mut Panel, command: &str, tx: &mut Tx) {
    match command {
        "open" => panel.show(tx),
        "pick" => panel.start_eyedropper(tx),
        "toggle" => panel.toggle(tx),
        _ => {}
    }
}

/// Run the launch command once an update reaches the live overlay loop. Returns whether a
/// command ran; the command runs at most once.
pub fn run_pending(panel: &mut Panel, tx: &mut Tx) -> bool {
    let Some(command) = panel.pending.take() else { return false };
    run_command(panel, command, tx);
    true
}

pub fn poll(panel: &mut Panel, _time: f64, tx: &mut Tx) -> bool {
    if run_pending(panel, tx) {
        return true;
    }
    if panel.pending_show {
        panel.show(tx);
        return true;
    }
    if panel.reassert_keys {
        panel.reassert_keys = false;
        if let Some(handle) = &panel.handle {
            handle.request_keys();
        }
    }
    if let Some(at) = panel.copied_at
        && at.elapsed() >= Duration::from_millis(1200)
    {
        panel.copied = None;
        panel.copied_at = None;
        return true;
    }
    false
}

pub fn on_key(panel: &mut Panel, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            if panel.show_settings {
                panel.show_settings = false;
            } else if panel.picking {
                panel.cancel_pick();
            } else {
                panel.hide();
            }
            true
        }
        Key::Command('c') if !tx.text_focused() => {
            let kind = panel.settings.default_copy;
            panel.copy(kind, tx);
            true
        }
        _ => false,
    }
}

fn danger() -> Color {
    rune::oklch(0.68, 0.2, 25.0)
}

fn copy_chip(panel: &Panel, kind: CopyKind, theme: tok::Theme) -> El {
    let copied = panel.copied == Some(kind);
    let (fill, ink, border) = if copied {
        (tok::accent(0, true), Color::WHITE, Color::TRANSPARENT)
    } else {
        (Color::TRANSPARENT, theme.text_secondary, theme.card_border)
    };
    let (glyph, glyph_key) = if copied {
        (&CHECK_ICON, format!("check-{}-icon", kind.key()))
    } else {
        (&COPY_ICON, format!("copy-{}-icon", kind.key()))
    };
    row()
        .key(format!("copy-{}", kind.key()))
        .role("button")
        .label(format!("{} {}", if copied { "Copied" } else { "Copy" }, kind.label()))
        .focusable(true)
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .fill(fill)
        .border(1.0, border)
        .hover(theme.hover)
        .on_press_tx(move |panel: &mut Panel, tx| panel.copy(kind, tx))
        .child(icon(glyph, 12.0).key(glyph_key).color(ink))
}

fn value_row(panel: &Panel, kind: CopyKind, value: String, theme: tok::Theme) -> El {
    row()
        .key(format!("row-{}", kind.key()))
        .h(34.0)
        .pl(10.0)
        .pr(5.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(theme.bg)
        .child(text(kind.label()).w(28.0).font(type_::LABEL).color(theme.text_secondary))
        .child(text(value).grow(1.0).font(type_::MONO_CAPTION).color(theme.text).truncate())
        .child(copy_chip(panel, kind, theme))
}

fn panel_toggle_menu(panel: &mut Panel, _tx: &mut Tx, kind: MenuKind) {
    panel.open_menu = if panel.open_menu == Some(kind) { None } else { Some(kind) };
}

fn panel_close_menu(panel: &mut Panel) {
    panel.open_menu = None;
}

fn panel_segment_action(panel: &mut Panel, _tx: &mut Tx, action: SegmentAction) {
    match action {
        SegmentAction::Theme(mode) => panel.set_theme(mode),
        SegmentAction::DefaultCopy(kind) => panel.set_default_copy(kind),
    }
}

fn panel_toggle_launch(panel: &mut Panel, _tx: &mut Tx) {
    let next = !panel.settings.launch_on_startup;
    panel.set_launch_on_startup(next);
}

fn panel_close_preview(panel: &mut Panel, _tx: &mut Tx) {
    panel.show_settings = false;
}

fn panel_check_updates(_panel: &mut Panel, _tx: &mut Tx) {}

fn panel_open_update(_panel: &mut Panel, _tx: &mut Tx) {}

fn panel_cancel_update(_panel: &mut Panel, _tx: &mut Tx) {}

fn panel_install_update(_panel: &mut Panel, _tx: &mut Tx) {}

fn panel_page(panel: &mut Panel, _tx: &mut Tx, page: crate::settings_dialog::Page) {
    panel.page = page;
}

fn panel_record_shortcut(
    _panel: &mut Panel,
    _action: crate::shortcut::Action,
    _chord: Option<&rune::Shortcut>,
    _tx: &mut Tx,
) -> Result<(), rune::ShortcutError> {
    Ok(())
}

fn panel_shortcut_recorder(
    panel: &mut Panel,
    action: crate::shortcut::Action,
) -> &mut rune_kit::ShortcutRecorderState {
    match action {
        crate::shortcut::Action::Pick => &mut panel.shortcut_recorder,
        crate::shortcut::Action::Panel => &mut panel.panel_shortcut_recorder,
    }
}

pub fn view(panel: &Panel, cx: &mut Cx<Panel>) -> El {
    // The headless preview has no second overlay, so its settings scene renders the dialog
    // in this window instead. Live, `show_settings` is always false.
    if panel.show_settings {
        let dark = panel.settings.theme.is_dark(cx.system_dark());
        let host = crate::settings_dialog::Host {
            apply: panel_segment_action,
            toggle: panel_toggle_launch,
            toggle_menu: panel_toggle_menu,
            close_menu: panel_close_menu,
            close: panel_close_preview,
            go: panel_page,
            record: panel_record_shortcut,
            access: panel_shortcut_recorder,
            check_updates: panel_check_updates,
            open_update: panel_open_update,
            cancel_update: panel_cancel_update,
            install_update: panel_install_update,
        };
        let idle = crate::update::UpdateState::Idle;
        let update = crate::settings_dialog::UpdateView { state: &idle, modal: false };
        let shortcut = crate::settings_dialog::ShortcutView {
            page: panel.page,
            pick: crate::settings_dialog::ShortcutRow {
                recorder: &panel.shortcut_recorder,
                message: None,
                pending: false,
            },
            panel: crate::settings_dialog::ShortcutRow {
                recorder: &panel.panel_shortcut_recorder,
                message: None,
                pending: false,
            },
            linked: false,
        };
        return crate::settings_dialog::root(
            cx,
            tok::theme(dark),
            dark,
            panel.settings.clone(),
            &panel.settings_error,
            panel.open_menu,
            update,
            shortcut,
            host,
        );
    }
    let dark = panel.settings.theme.is_dark(cx.system_dark());
    let theme = tok::theme(dark);
    let mut kit = Kit::neutral(dark);
    kit.metrics.keybind = Some(KeybindMetrics {
        height: 20.0,
        padding_x: 5.0,
        radius: 5.0,
        border_width: 1.0,
        label: type_::LABEL,
        ..KeybindMetrics::kit(&kit)
    });
    let rgb = panel.rgb();

    let header = row()
        .h(26.0)
        .gap(9.0)
        .center_y()
        .child(
            el()
                .key("swatch")
                .size(26.0, 26.0)
                .radius(7.0)
                .fill(rgb.to_rune())
                .border(1.0, Color::WHITE.alpha(0.25)),
        )
        .child(
            text(panel.settings.default_copy.preview(rgb))
                .key("color-preview")
                .font(type_::MONO_CAPTION)
                .color(theme.text),
        )
        .child(spacer())
        .child(
            row()
                .key("settings-button")
                .role("button")
                .label("Open settings")
                .focusable(true)
                .size(26.0, 26.0)
                .center()
                .radius(7.0)
                .hover(theme.hover)
                .on_press_tx(|panel: &mut Panel, _tx| panel.open_settings())
                .child(icon(&GEAR_ICON, 16.0).color(theme.text_secondary)),
        );

    let sv_cursor = el()
        .absolute(panel.hsv.s * INNER_WIDTH - 7.0, (1.0 - panel.hsv.v) * SV_SIZE - 7.0)
        .size(14.0, 14.0)
        .radius(7.0)
        .border(2.0, Color::WHITE)
        .shadow(0.0, 6.0, Color::BLACK.alpha(0.45));
    let sv = el()
        .key("sv")
        .w(INNER_WIDTH)
        .h(SV_SIZE)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(Hsv::pure(panel.hsv.h).to_rgb().to_rune())
        .linear_gradient(
            std::f32::consts::FRAC_PI_2,
            [(0.0, Color::WHITE), (1.0, Color::WHITE.alpha(0.0))],
        )
        .child(
            el()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .linear_gradient(
                    std::f32::consts::PI,
                    [(0.0, Color::BLACK.alpha(0.0)), (1.0, Color::BLACK)],
                ),
        )
        .child(sv_cursor)
        .role("slider")
        .label("Saturation and brightness")
        .on_press_tx(|panel: &mut Panel, tx| {
            if let Some(point) = tx.press_point() {
                panel.set_sv(point.x, point.y, INNER_WIDTH, SV_SIZE);
            }
        })
        .on_drag(|panel: &mut Panel, drag: &mut Drag, _| {
            panel.set_sv(drag.x, drag.y, drag.w.max(1.0), drag.h.max(1.0));
        });

    let hue_stops: Vec<(f32, Color)> =
        (0..=6).map(|i| (i as f32 / 6.0, Hsv::pure(i as f32 * 60.0).to_rgb().to_rune())).collect();
    let hue = el()
        .key("hue")
        .w(INNER_WIDTH)
        .h(12.0)
        .radius(6.0)
        .linear_gradient(std::f32::consts::FRAC_PI_2, &hue_stops)
        .child(
            el()
                .absolute(panel.hsv.h / 360.0 * INNER_WIDTH - 9.0, -3.0)
                .size(18.0, 18.0)
                .radius(9.0)
                .border(2.0, Color::WHITE)
                .fill(rgb.to_rune())
                .shadow(0.0, 4.0, Color::BLACK.alpha(0.5)),
        )
        .role("slider")
        .label("Hue")
        .on_press_tx(|panel: &mut Panel, tx| {
            if let Some(point) = tx.press_point() {
                panel.set_hue(point.x, INNER_WIDTH);
            }
        })
        .on_drag(|panel: &mut Panel, drag: &mut Drag, _| panel.set_hue(drag.x, drag.w.max(1.0)));

    let hex_field = text_input(&panel.hex, type_::MONO_CAPTION)
        .key("hex")
        .label("Hex color")
        .single_line()
        .grow(1.0)
        .color(theme.text)
        .placeholder("#4F8DF7", theme.text_secondary)
        .on_edit(|panel: &mut Panel| &mut panel.hex)
        .on_input_change(|panel: &mut Panel, _| panel.on_hex_typed())
        .on_input_key(|panel: &mut Panel, event: &KeyEvent, _| match event.key {
            Key::Escape => {
                panel.hide();
                true
            }
            _ => false,
        })
        .on_submit(|panel: &mut Panel, _| panel.on_hex_submit());
    let hex_row = row()
        .key("row-hex")
        .h(34.0)
        .w_full()
        .pl(10.0)
        .pr(5.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(theme.bg)
        .border(1.0, if panel.hex_invalid { danger() } else { theme.card_border })
        .child(text("HEX").w(28.0).font(type_::LABEL).color(theme.text_secondary))
        .child(hex_field)
        .child(copy_chip(panel, CopyKind::Hex, theme));

    let rgb_row = value_row(panel, CopyKind::Rgb, rgb.rgb_text(), theme);
    let hsl_row = value_row(panel, CopyKind::Hsl, rgb.hsl_text(), theme);

    let mut pick = row()
        .key("pick-screen")
        .role("button")
        .label("Pick a color from the screen")
        .h(36.0)
        .w_full()
        .pl(10.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .radius(9.0)
        .border(1.0, theme.card_border)
        .fill(theme.bg)
        .hover(theme.hover)
        .on_press_tx(|panel: &mut Panel, tx| panel.start_eyedropper(tx))
        .child(icon(&EYEDROPPER_ICON, 15.0).color(theme.text))
        .child(text("Pick from screen").font(type_::BODY).color(theme.text));
    if let Some(chord) = &panel.settings.shortcut {
        let caps = chord.keycaps();
        pick = pick
            .child(spacer())
            .child(Keybind::new(&caps).keep_case().build(&kit).key("pick-chord"));
    }

    let separator = el()
        .key("pick-separator")
        .h(1.0)
        .w_full()
        .fill(theme.separator);

    let mut picker_body = col()
        .gap(12.0)
        .child(sv)
        .child(hue)
        .child(hex_row)
        .child(rgb_row)
        .child(hsl_row)
        .child(separator)
        .child(pick);
    if let Some(notice) = &panel.notice {
        picker_body = picker_body.child(
            text(notice.clone())
                .key("panel-notice")
                .font(type_::LABEL)
                .color(danger())
                .truncate(),
        );
    }

    let card_height = if panel.notice.is_some() {
        PANEL_SIZE.1 + NOTICE_ROW
    } else {
        PANEL_SIZE.1
    };
    let card = col()
        .key("panel")
        .w(PANEL_SIZE.0)
        .h(card_height)
        .padding(14.0)
        .gap(CARD_GAP)
        .fill(theme.card)
        .border(1.0, if dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.06) })
        .radius(14.0)
        .clip_rounded(14.0)
        .shadow(10.0, 36.0, Color::BLACK.alpha(0.45))
        .child(header)
        .child(picker_body)
        .on_background_press_tx(|_: &mut Panel, _| {});

    // The overlay is display-sized: the card floats at the top centre and the transparent rest
    // is a scrim, so a click outside dismisses the picker. The headless preview window is exactly
    // the card's size, so it sits at the origin there.
    let (window_width, window_height) = cx.window_size();
    let floating = window_width > PANEL_SIZE.0 + 1.0;
    let x = if floating { (window_width - PANEL_SIZE.0) * 0.5 } else { 0.0 };
    let y = if floating { 64.0f32.min((window_height - card_height).max(0.0)) } else { 0.0 };
    el()
        .key("scrim")
        .w_full()
        .h_full()
        .on_background_press_tx(|panel: &mut Panel, _| panel.hide())
        .child(card.absolute(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    use rune::{App, AppSpec, Env, OverlaySpec, Runtime};

    fn state() -> Panel {
        Panel::default()
    }

    fn escape() -> KeyEvent {
        KeyEvent { key: Key::Escape, mods: rune::Mods::default() }
    }

    fn rect(runtime: &Runtime<Panel>, key: &str) -> [f32; 4] {
        runtime.presented(key).unwrap_or_else(|| panic!("{key} is drawn")).0
    }

    /// A runtime whose panel has real overlay handles, for the paths that show or hide an
    /// overlay. The app stays alive so the handles have a host.
    fn runtime_with_overlays(panel: Panel) -> (App<Panel>, Runtime<Panel>) {
        let spec = AppSpec::<Panel> { ..AppSpec::new("Pick Me", PANEL_SIZE, Panel::default, view) };
        let mut app = App::new(spec).windowless();
        let panel_overlay = app.overlay(OverlaySpec::new("panel", PANEL_SIZE, view), Panel::default());
        let eyedropper_overlay = app.overlay(
            OverlaySpec::new("eyedropper", (800.0, 600.0), crate::eyedropper::view),
            Eyedropper::preview(),
        );
        let mut panel = panel;
        panel.set_handle(panel_overlay);
        panel.attach_eyedropper(eyedropper_overlay);
        let runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        (app, runtime)
    }

    #[test]
    fn the_panel_does_not_show_a_shortcut_hint() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        assert!(
            runtime
                .elements()
                .into_iter()
                .all(|element| !element.text.as_deref().is_some_and(|text| text.ends_with(" opens"))),
            "the panel no longer prints the shortcut hint"
        );
    }

    #[test]
    fn the_pick_button_shows_the_chosen_shortcut_as_keycaps() {
        let label = |chord: &str| {
            chord.parse::<rune::Shortcut>().unwrap().keycaps().join(" ")
        };
        let chord = |runtime: &Runtime<Panel>| {
            runtime
                .elements()
                .into_iter()
                .find(|element| {
                    !element.exiting && element.key.as_deref() == Some("pick-chord")
                })
                .and_then(|element| element.label)
        };
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        assert_eq!(chord(&runtime), Some(label("ctrl+alt+c")), "the default chord is shown");
        assert!(runtime.presented("pick-chord").is_some(), "the keycaps are drawn");
        let [px, py, pw, ph] = rect(&runtime, "pick-screen");
        let [cx, cy, cw, ch] = rect(&runtime, "pick-chord");
        let top = cy - py;
        let bottom = py + ph - (cy + ch);
        let right = px + pw - (cx + cw);
        assert_eq!(top, bottom, "the keycaps are vertically centred");
        assert_eq!(right, top, "the keycaps right inset matches their top and bottom insets");

        runtime.update(|panel, _| {
            panel.settings.shortcut = Some("ctrl+alt+k".parse().unwrap());
        });
        runtime.frame(0.0);
        assert_eq!(chord(&runtime), Some(label("ctrl+alt+k")), "it follows the chosen chord");

        runtime.update(|panel, _| panel.settings.shortcut = None);
        runtime.frame(0.0);
        assert_eq!(chord(&runtime), None, "no chord is shown when cleared");
    }

    #[test]
    fn a_separator_sits_above_the_pick_button() {
        let mut runtime = Runtime::new(state(), view, (1000.0, 700.0), Env::new(true, 2.0));
        runtime.frame(0.0);
        let [_, sep_y, _, sep_h] = rect(&runtime, "pick-separator");
        let [_, pick_y, _, _] = rect(&runtime, "pick-screen");
        assert!(sep_h > 0.0, "the separator has a hairline height");
        assert!(sep_y + sep_h <= pick_y, "the separator sits above the pick button");
    }

    #[test]
    fn the_color_square_is_square_with_rounded_corners() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let [_, _, width, height] = rect(&runtime, "sv");
        assert_eq!((width, height), (292.0, 292.0), "the SV area is 1:1");
        let sv = runtime
            .elements()
            .into_iter()
            .find(|element| !element.exiting && element.key.as_deref() == Some("sv"))
            .expect("the SV area is drawn");
        assert_eq!(sv.radius, 10.0, "the corners stay rounded");
    }

    #[test]
    fn the_panel_height_matches_its_content() {
        let mut runtime = Runtime::new(state(), view, (1000.0, 700.0), Env::new(true, 2.0));
        runtime.frame(0.0);
        let [_, _, _, height] = rect(&runtime, "panel");
        assert_eq!(height, 581.0, "the panel ends just after the pick button");
    }

    #[test]
    fn a_notice_grows_the_card_to_fit_it() {
        let mut panel = state();
        panel.notice = Some("Screen capture unavailable.".into());
        let mut runtime = Runtime::new(panel, view, (1000.0, 700.0), Env::new(true, 2.0));
        runtime.frame(0.0);
        let [_, card_y, _, height] = rect(&runtime, "panel");
        assert_eq!(height, 608.0, "the card grows by the notice row");
        let [_, notice_y, _, notice_h] = rect(&runtime, "panel-notice");
        assert!(
            notice_y + notice_h <= card_y + height,
            "the notice fits inside the card: notice ends at {}, card at {}",
            notice_y + notice_h,
            card_y + height
        );
    }

    #[test]
    fn the_copy_buttons_are_icons_and_show_a_check_when_copied() {
        let shown = |runtime: &Runtime<Panel>, key: &str| {
            runtime
                .elements()
                .into_iter()
                .any(|element| !element.exiting && element.key.as_deref() == Some(key))
        };
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        assert!(shown(&runtime, "copy-hex-icon"), "the copy glyph is drawn");
        let icon = runtime.presented("copy-hex-icon").expect("the copy glyph has bounds").0;
        assert_eq!((icon[2], icon[3]), (12.0, 12.0), "the copy glyph is 12 points");
        assert!(!shown(&runtime, "check-hex-icon"), "no check before copying");
        assert!(
            runtime.elements().into_iter().all(|element| {
                element.exiting
                    || !matches!(element.text.as_deref(), Some("Copy" | "Copied"))
            }),
            "the copy buttons no longer use text labels"
        );

        runtime.update(|panel, tx| panel.copy(CopyKind::Hex, tx));
        runtime.frame(0.0);
        assert!(shown(&runtime, "check-hex-icon"), "a check marks the successful copy");
        assert!(!shown(&runtime, "copy-hex-icon"));
        let label = runtime
            .elements()
            .into_iter()
            .find(|element| !element.exiting && element.key.as_deref() == Some("copy-hex"))
            .and_then(|element| element.label);
        assert_eq!(label.as_deref(), Some("Copied HEX"));

        runtime.update(|panel, tx| panel.copy(CopyKind::Rgb, tx));
        runtime.frame(0.0);
        assert!(shown(&runtime, "check-rgb-icon"));
        assert!(
            shown(&runtime, "copy-hex-icon"),
            "the earlier chip returns to the copy glyph"
        );
    }

    #[test]
    fn the_copy_buttons_sit_evenly_inside_their_rows() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        for (row_key, button_key) in
            [("row-hex", "copy-hex"), ("row-rgb", "copy-rgb"), ("row-hsl", "copy-hsl")]
        {
            let [rx, ry, rw, rh] = rect(&runtime, row_key);
            assert_eq!(rh, 34.0, "{row_key}: the input row is taller");
            let [bx, by, bw, bh] = rect(&runtime, button_key);
            assert_eq!((bw, bh), (24.0, 24.0), "{row_key}: the copy button is 24 points");
            let top = by - ry;
            let bottom = ry + rh - (by + bh);
            let right = rx + rw - (bx + bw);
            assert_eq!(top, bottom, "{row_key}: the button is vertically centred");
            assert_eq!(right, top, "{row_key}: right inset matches top and bottom insets");
        }
    }

    #[test]
    fn clicking_the_hue_bar_moves_the_hue() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let [x, y, w, h] = rect(&runtime, "hue");
        runtime.pointer_down(x + w * 0.75, y + h * 0.5);
        runtime.pointer_up(x + w * 0.75, y + h * 0.5);
        runtime.frame(0.0);
        assert!((runtime.state.hsv.h - 270.0).abs() < 1.0, "hue = {}", runtime.state.hsv.h);
        assert_eq!(runtime.state.hex.text, runtime.state.rgb().hex());
    }

    #[test]
    fn clicking_the_square_sets_saturation_and_value() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let [x, y, w, h] = rect(&runtime, "sv");
        runtime.pointer_down(x + w * 0.25, y + h * 0.25);
        runtime.pointer_up(x + w * 0.25, y + h * 0.25);
        runtime.frame(0.0);
        assert!((runtime.state.hsv.s - 0.25).abs() < 0.02, "s = {}", runtime.state.hsv.s);
        assert!((runtime.state.hsv.v - 0.75).abs() < 0.02, "v = {}", runtime.state.hsv.v);
    }

    #[test]
    fn setting_a_colour_updates_the_hex_field() {
        let mut panel = state();
        panel.set_color(Rgb::new(255, 0, 0));
        assert_eq!((panel.hsv.h, panel.hsv.s, panel.hsv.v), (0.0, 1.0, 1.0));
        assert_eq!(panel.hex.text, "#FF0000");
    }

    #[test]
    fn a_bad_hex_is_marked_on_submit() {
        let mut panel = state();
        panel.hex.text = "nope".into();
        panel.on_hex_submit();
        assert!(panel.hex_invalid);
        assert_eq!(panel.rgb(), default_color());
    }

    #[test]
    fn a_startup_command_runs_on_the_first_poll() {
        let mut runtime =
            Runtime::new(Panel::with_startup(Some("open")), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        runtime.update(|panel, tx| {
            poll(panel, 0.0, tx);
        });
        runtime.frame(0.0);
        assert!(runtime.state.visible, "the launch command opens the panel");
        assert!(runtime.state.pending.is_none(), "the command runs once");
    }

    #[test]
    fn a_startup_toggle_starts_the_screen_pick() {
        let (_app, mut runtime) = runtime_with_overlays(Panel::with_startup(Some("toggle")));
        runtime.frame(0.0);
        runtime.update(|panel, tx| {
            poll(panel, 0.0, tx);
        });
        runtime.frame(0.0);
        assert_eq!(runtime.state.notice.as_deref(), Some("No display to capture."));
    }

    #[test]
    fn a_pick_copies_its_hex_and_opens_the_panel() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.restore_pick(Some(Rgb::new(255, 0, 0)), tx));
        runtime.frame(0.0);
        assert_eq!(runtime.copy_request.as_deref(), Some("#FF0000"));
        assert_eq!(runtime.state.rgb(), Rgb::new(255, 0, 0));
        assert_eq!(runtime.state.hex.text, "#FF0000");
        assert_eq!(runtime.state.copied, Some(CopyKind::Hex));
        assert!(runtime.state.visible, "the picker opens after a pick");
    }

    #[test]
    fn a_cancelled_pick_copies_nothing() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.restore_pick(None, tx));
        runtime.frame(0.0);
        assert!(runtime.copy_request.is_none(), "cancel keeps the clipboard alone");
        assert!(runtime.state.visible, "cancel still returns to the picker");
    }

    #[test]
    fn the_shortcut_starts_a_screen_pick_instead_of_the_picker() {
        let (_app, mut runtime) = runtime_with_overlays(state());
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.toggle(tx));
        runtime.frame(0.0);
        // No display is attached to a test process, so the pick fails at its first step; the
        // notice proves the shortcut went to the eyedropper rather than opening the picker.
        assert_eq!(runtime.state.notice.as_deref(), Some("No display to capture."));
        assert!(runtime.state.visible, "a failed pick surfaces the picker with the reason");
    }

    #[test]
    fn opening_the_panel_from_the_panel_shortcut_does_not_start_the_eyedropper() {
        let (_app, mut runtime) = runtime_with_overlays(state());
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.open(tx));
        runtime.frame(0.0);
        assert!(runtime.state.visible, "the panel opens");
        assert!(!runtime.state.picking, "no screen pick starts");
        assert_eq!(runtime.state.notice, None, "no capture failure is shown");
    }

    #[test]
    fn opening_the_panel_while_picking_cancels_the_pick() {
        let mut panel = state();
        panel.picking = true;
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.open(tx));
        runtime.frame(0.0);
        assert!(!runtime.state.picking, "the pick in progress is cancelled");
        assert!(runtime.state.visible, "the panel opens");
    }

    #[test]
    fn the_panel_shortcut_toggles_the_visible_panel_closed() {
        let (_app, mut runtime) = runtime_with_overlays(state());
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.open(tx));
        runtime.frame(0.0);
        assert!(runtime.state.visible, "the first press opens the panel");

        runtime.update(|panel, tx| panel.open(tx));
        runtime.frame(0.0);
        assert!(!runtime.state.visible, "pressing the chord again closes the panel");
    }

    #[test]
    fn a_pick_is_current_only_while_picking_at_its_generation() {
        let mut panel = state();
        panel.picking = true;
        panel.pick_counter.store(3, Ordering::SeqCst);
        assert!(panel.pick_is_current(3));
        assert!(!panel.pick_is_current(2), "a stale generation is not current");
        panel.picking = false;
        assert!(!panel.pick_is_current(3), "a finished pick is not current");
    }

    #[test]
    fn cancelling_a_pick_invalidates_its_generation() {
        let mut panel = state();
        panel.picking = true;
        panel.pick_counter.store(41, Ordering::SeqCst);
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.update(|panel, tx| panel.toggle(tx));
        assert!(!runtime.state.picking, "a second press cancels the pick");
        assert_eq!(runtime.state.pick_counter.load(Ordering::SeqCst), 42);
        assert!(!runtime.state.pick_is_current(41), "the cancelled pick stays cancelled");
    }

    #[test]
    fn the_shortcut_cancels_a_pick_in_progress() {
        let mut panel = state();
        panel.picking = true;
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.toggle(tx));
        runtime.frame(0.0);
        assert!(!runtime.state.picking, "a second press cancels the pick");
        assert!(!runtime.state.visible, "cancelling does not open the picker");
    }

    #[test]
    fn the_picker_opens_after_the_pick_click_finishes() {
        let (_app, mut runtime) = runtime_with_overlays(state());
        runtime.frame(0.0);
        runtime.update(|panel, tx| panel.restore_pick(Some(Rgb::new(255, 0, 0)), tx));
        assert!(runtime.state.pending_show, "the panel waits for the click to finish");
        assert!(!runtime.state.visible, "the panel is not mapped during the click");
        runtime.update(|panel, tx| {
            poll(panel, 0.0, tx);
        });
        runtime.frame(0.0);
        assert!(runtime.state.visible, "the picker opens after the click");
    }

    #[test]
    fn escape_closes_the_visible_panel() {
        let mut panel = state();
        panel.visible = true;
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.frame(0.0);
        let mut handled = false;
        runtime.update(|panel, tx| {
            handled = on_key(panel, &escape(), tx);
        });
        assert!(handled, "Escape is consumed");
        assert!(!runtime.state.visible, "Escape closes the panel");
    }

    #[test]
    fn escape_while_picking_cancels_and_stays_closed() {
        let mut panel = state();
        panel.picking = true;
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.frame(0.0);
        let mut handled = false;
        runtime.update(|panel, tx| {
            handled = on_key(panel, &escape(), tx);
        });
        assert!(handled, "Escape is consumed");
        assert!(!runtime.state.picking, "Escape cancels the pick");
        assert!(!runtime.state.visible, "cancelling a pick does not open the panel");
    }

    #[test]
    fn escape_in_the_hex_field_closes_the_panel() {
        let mut panel = state();
        panel.visible = true;
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.frame(0.0);
        runtime.update(|panel, _| panel.hex.focused = true);
        runtime.frame(0.0);
        runtime.key(escape());
        runtime.frame(0.0);
        assert!(!runtime.state.visible, "Escape in the hex field closes the panel");
    }

    fn temp_config_home(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("pick-me-panel-{tag}-{}-{nanos}", std::process::id()))
    }

    fn panel_with_config_home(tag: &str) -> Panel {
        let mut panel = state();
        panel.config_home = temp_config_home(tag);
        panel
    }

    fn click(runtime: &mut Runtime<Panel>, key: &str) {
        let [x, y, w, h] = rect(runtime, key);
        runtime.pointer_down(x + w * 0.5, y + h * 0.5);
        runtime.pointer_up(x + w * 0.5, y + h * 0.5);
        runtime.frame(0.0);
    }

    #[test]
    fn the_gear_button_hides_the_picker_to_open_the_settings_window() {
        // No Shell attached here: hiding is the panel's half of opening the window (the
        // Shell's open is exercised live; its snapshot sync has its own tests).
        let mut panel = state();
        panel.visible = true;
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "settings-button");
        assert!(!runtime.state.visible, "the gear hides the picker behind the settings window");
    }




    #[test]
    fn the_color_preview_follows_the_default_copy_format() {
        let mut panel = panel_with_config_home("preview");
        let config_home = panel.config_home.clone();
        panel.set_color(Rgb::new(79, 141, 247));
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let preview = |runtime: &Runtime<Panel>| {
            runtime
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some("color-preview"))
                .and_then(|element| element.text)
                .expect("the color preview is drawn")
        };
        assert_eq!(preview(&runtime), "#4F8DF7", "hex shows by default");

        runtime.update(|panel, _| panel.set_default_copy(CopyKind::Rgb));
        runtime.frame(0.0);
        assert_eq!(preview(&runtime), "RGB (79, 141, 247)", "the preview follows RGB");

        runtime.update(|panel, _| panel.set_default_copy(CopyKind::Hsl));
        runtime.frame(0.0);
        assert_eq!(preview(&runtime), "HSL (218°, 91%, 64%)", "the preview follows HSL");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn the_copy_shortcut_copies_the_default_format() {
        let mut panel = panel_with_config_home("shortcut-copy");
        let config_home = panel.config_home.clone();
        panel.set_default_copy(CopyKind::Rgb);
        panel.set_color(Rgb::new(255, 0, 0));
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let mut handled = false;
        runtime.update(|panel, tx| {
            handled = on_key(panel, &KeyEvent { key: Key::Command('c'), mods: rune::Mods::default() }, tx);
        });
        assert!(handled, "the copy shortcut is consumed");
        assert_eq!(runtime.copy_request.as_deref(), Some("255, 0, 0"));
        let _ = std::fs::remove_dir_all(&config_home);
    }


    #[test]
    fn a_failed_save_still_applies_the_theme_and_surfaces_the_error() {
        // Point the config home at a regular file so saving cannot create the directory.
        let dir = temp_config_home("blocked");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "not a directory").expect("write blocker");
        let mut panel = state();
        panel.config_home = blocker;
        panel.set_theme(crate::settings::ThemeMode::Dark);
        assert_eq!(panel.settings.theme, crate::settings::ThemeMode::Dark, "the theme applies in memory");
        assert!(panel.settings_error.is_some(), "the failure is surfaced: {:?}", panel.settings_error);
        let _ = std::fs::remove_dir_all(&dir);
    }


    #[test]
    fn clicking_the_scrim_dismisses_the_panel_but_the_card_does_not() {
        let mut panel = state();
        panel.visible = true;
        let mut runtime = Runtime::new(panel, view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);

        // The card sits at (340, 64, 320, 581); its padding is a non-control part of the card.
        runtime.pointer_down(345.0, 69.0);
        runtime.pointer_up(345.0, 69.0);
        runtime.frame(0.0);
        assert!(runtime.state.visible, "a press on the card keeps it open");

        runtime.pointer_down(20.0, 650.0);
        runtime.pointer_up(20.0, 650.0);
        runtime.frame(0.0);
        assert!(!runtime.state.visible, "a press on the scrim closes it");
    }
}
