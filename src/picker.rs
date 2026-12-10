//! The picker panel: state, view and interactions. It runs as a native Rune overlay so it can
//! anchor under the menu bar and take keys without a window of its own.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rune::tok::{self, type_};
use rune::{
    Color, Cx, Drag, El, Icon, Key, KeyEvent, OverlayHandle, TextEdit, Tx, col, el, icon, row,
    spacer, text, text_input,
};

use crate::capture;
use crate::color::{Hsv, Rgb};
use crate::eyedropper::Eyedropper;
use crate::settings::{Settings, ThemeMode};

pub const PANEL_SIZE: (f32, f32) = (320.0, 448.0);
/// The card's height with the settings page showing: the picker is taller than settings.
const SETTINGS_HEIGHT: f32 = 332.0;
const INNER_WIDTH: f32 = PANEL_SIZE.0 - 28.0;
const SV_HEIGHT: f32 = 150.0;
const SHORTCUT_LABEL: &str = if cfg!(target_os = "macos") { "⌃⌥C" } else { "Ctrl+Alt+C" };

fn default_color() -> Rgb {
    Rgb::new(79, 141, 247)
}

static EYEDROPPER_ICON: Icon = Icon {
    name: "eyedropper",
    view: 24.0,
    body: r#"<path d="M19.4 3.6a2.1 2.1 0 0 0-3 0l-2.1 2.1-1.5-1.5-1.5 1.5 1.5 1.5-7.6 7.6L4 19l1.1 1 4.2-1.2 7.6-7.6 1.5 1.5 1.5-1.5-1.5-1.5 2.1-2.1a2.1 2.1 0 0 0 0-3Z" fill="currentColor"/>"#,
};

static GEAR_ICON: Icon = Icon {
    name: "settings-gear",
    view: 24.0,
    body: r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0-.73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="2"/>"#,
};

static BACK_ICON: Icon = Icon {
    name: "settings-back",
    view: 24.0,
    body: r#"<path d="m15 18-6-6 6-6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static APPEARANCE_ICON: Icon = Icon {
    name: "settings-appearance",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" stroke-width="2"/><path d="M12 3a9 9 0 0 1 0 18z" fill="currentColor"/>"#,
};

static POWER_ICON: Icon = Icon {
    name: "settings-power",
    view: 24.0,
    body: r#"<path d="M12 2v10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><path d="M18.36 6.64a9 9 0 1 1-12.73 0" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static COPY_ICON: Icon = Icon {
    name: "settings-copy",
    view: 24.0,
    body: r#"<rect x="9" y="9" width="12" height="12" rx="2" fill="none" stroke="currentColor" stroke-width="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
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

    fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
        }
    }

    fn value(self, rgb: Rgb) -> String {
        match self {
            Self::Hex => rgb.hex(),
            Self::Rgb => rgb.rgb_text(),
            Self::Hsl => rgb.hsl_text(),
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
    /// Whether the card shows the settings page instead of the picker.
    pub show_settings: bool,
    /// Why the last settings change could not be saved, shown in the settings footer.
    pub settings_error: Option<String>,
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
        Self {
            hsv: default.hsv(),
            hex: TextEdit::new(default.hex()),
            hex_invalid: false,
            copied: None,
            copied_at: None,
            notice: None,
            picking: false,
            settings: Settings::default(),
            show_settings: false,
            settings_error: None,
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
        Self { settings, config_home, pending: command, ..Self::default() }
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
        overlay.update(move |eyedropper, _| eyedropper.share_pick_counter(counter));
        self.eyedropper = Some(overlay);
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
    }

    /// Apply the default copy format and save it.
    pub fn set_default_copy(&mut self, kind: CopyKind) {
        self.settings.default_copy = kind;
        self.persist();
    }

    /// Turn launch-on-startup on or off. The autostart entry is written first, so a failure
    /// leaves the switch where it was instead of claiming a start that will not happen.
    pub fn set_launch_on_startup(&mut self, enabled: bool) {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(err) => {
                self.settings_error = Some(format!("Could not find the app executable: {err}"));
                return;
            }
        };
        match crate::desktop::set_autostart(&exe, &self.config_home, enabled) {
            Ok(()) => {
                self.settings.launch_on_startup = enabled;
                self.persist();
            }
            Err(err) => self.settings_error = Some(format!("Could not update the autostart entry: {err}")),
        }
    }

    fn persist(&mut self) {
        self.settings_error = match self.settings.save(&self.config_home) {
            Ok(_) => None,
            Err(err) => Some(format!("Could not save settings: {err}")),
        };
    }

    pub fn copy(&mut self, kind: CopyKind, tx: &mut Tx) {
        tx.copy(kind.value(self.rgb()));
        self.copied = Some(kind);
        self.copied_at = Some(Instant::now());
        tx.wake_after(Duration::from_millis(1200));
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
    row()
        .key(format!("copy-{}", kind.key()))
        .role("button")
        .label(format!("Copy {}", kind.label()))
        .focusable(true)
        .h(22.0)
        .px(7.0)
        .radius(5.0)
        .center_y()
        .fill(fill)
        .border(1.0, border)
        .hover(theme.hover)
        .on_press_tx(move |panel: &mut Panel, tx| panel.copy(kind, tx))
        .child(text(if copied { "Copied" } else { "Copy" }).font(type_::LABEL).color(ink))
}

fn value_row(panel: &Panel, kind: CopyKind, value: String, theme: tok::Theme) -> El {
    row()
        .key(format!("row-{}", kind.key()))
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(theme.bg)
        .child(text(kind.label()).w(28.0).font(type_::LABEL).color(theme.text_secondary))
        .child(text(value).grow(1.0).font(type_::MONO_CAPTION).color(theme.text).truncate())
        .child(copy_chip(panel, kind, theme))
}

#[derive(Clone, Copy)]
enum SegmentAction {
    Theme(ThemeMode),
    DefaultCopy(CopyKind),
}

/// One option in a segmented control: the selected option wears the accent, like a copied chip.
fn segment(
    theme: tok::Theme,
    dark: bool,
    label: &'static str,
    key: &'static str,
    selected: bool,
    action: SegmentAction,
) -> El {
    row()
        .key(key)
        .role("radio")
        .checked(selected)
        .label(label)
        .focusable(true)
        .grow(1.0)
        .h_full()
        .center()
        .radius(6.0)
        .fill(if selected { tok::accent(0, dark) } else { Color::TRANSPARENT })
        .hover(if selected { Color::TRANSPARENT } else { theme.hover })
        .on_press_tx(move |panel: &mut Panel, _tx| match action {
            SegmentAction::Theme(mode) => panel.set_theme(mode),
            SegmentAction::DefaultCopy(kind) => panel.set_default_copy(kind),
        })
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if selected { Color::WHITE } else { theme.text_secondary }),
        )
}

fn segmented(theme: tok::Theme, track: Color, segments: Vec<El>) -> El {
    let mut control = row()
        .role("radiogroup")
        .h(30.0)
        .w_full()
        .px(3.0)
        .py(3.0)
        .gap(3.0)
        .radius(8.0)
        .fill(track)
        .border(1.0, theme.card_border);
    for segment in segments {
        control = control.child(segment);
    }
    control
}

/// The launch-on-startup switch: a sliding knob on an accent track when on.
fn startup_switch(panel: &Panel, theme: tok::Theme, dark: bool) -> El {
    let on = panel.settings.launch_on_startup;
    el()
        .key("launch-on-startup")
        .role("switch")
        .checked(on)
        .label("Launch on startup")
        .focusable(true)
        .size(40.0, 22.0)
        .radius(11.0)
        .fill(if on { tok::accent(0, dark) } else { theme.control_off })
        .on_press_tx(|panel: &mut Panel, _tx| {
            let next = !panel.settings.launch_on_startup;
            panel.set_launch_on_startup(next);
        })
        .child(
            el()
                .absolute(if on { 20.0 } else { 2.0 }, 2.0)
                .size(18.0, 18.0)
                .radius(9.0)
                .fill(Color::WHITE)
                .shadow(0.0, 1.0, Color::BLACK.alpha(0.25)),
        )
}

/// A settings row's leading block: a muted icon beside the title and its description.
fn setting_row(glyph: &'static Icon, title: &str, desc: &str, theme: tok::Theme) -> El {
    row()
        .gap(10.0)
        .center_y()
        .child(icon(glyph, 15.0).color(theme.text_secondary))
        .child(
            col()
                .gap(1.0)
                .child(text(title.to_owned()).font(type_::BODY).color(theme.text))
                .child(text(desc.to_owned()).font(type_::LABEL).color(theme.text_secondary)),
        )
}

/// A hairline between grouped rows, inset to the rows' padding.
fn hairline(theme: tok::Theme) -> El {
    row().px(12.0).child(el().h(1.0).grow(1.0).fill(theme.separator))
}

/// The settings page body: one grouped card of icon-led rows, in the manner of a settings
/// pane. Every control applies and saves immediately.
fn settings_body(panel: &Panel, theme: tok::Theme, dark: bool) -> El {
    let settings = panel.settings;
    let footer = match &panel.settings_error {
        Some(error) => text(error.clone()).font(type_::LABEL).color(danger()).wrap(),
        None => text(format!("Pick Me {}", env!("CARGO_PKG_VERSION")))
            .font(type_::LABEL)
            .color(theme.text_secondary.alpha(0.8)),
    };
    let group = col()
        .w_full()
        .fill(theme.bg)
        .border(1.0, theme.card_border)
        .radius(10.0)
        .clip_rounded(10.0)
        .child(
            col()
                .px(12.0)
                .pt(12.0)
                .pb(8.0)
                .child(setting_row(&APPEARANCE_ICON, "Appearance", "Light, dark, or your system", theme)),
        )
        .child(
            row()
                .px(12.0)
                .pb(12.0)
                .child(segmented(
                    theme,
                    theme.card,
                    vec![
                        segment(theme, dark, ThemeMode::System.label(), "theme-system", settings.theme == ThemeMode::System, SegmentAction::Theme(ThemeMode::System)),
                        segment(theme, dark, ThemeMode::Light.label(), "theme-light", settings.theme == ThemeMode::Light, SegmentAction::Theme(ThemeMode::Light)),
                        segment(theme, dark, ThemeMode::Dark.label(), "theme-dark", settings.theme == ThemeMode::Dark, SegmentAction::Theme(ThemeMode::Dark)),
                    ],
                )),
        )
        .child(hairline(theme))
        .child(
            row()
                .px(12.0)
                .py(12.0)
                .center_y()
                .child(setting_row(&POWER_ICON, "Launch on startup", "Start Pick Me when you log in", theme))
                .child(spacer())
                .child(startup_switch(panel, theme, dark)),
        )
        .child(hairline(theme))
        .child(
            col()
                .px(12.0)
                .pt(12.0)
                .pb(8.0)
                .child(setting_row(&COPY_ICON, "Default copy format", "For a pick or the copy shortcut", theme)),
        )
        .child(
            row()
                .px(12.0)
                .pb(12.0)
                .child(segmented(
                    theme,
                    theme.card,
                    vec![
                        segment(theme, dark, CopyKind::Hex.label(), "copy-hex", settings.default_copy == CopyKind::Hex, SegmentAction::DefaultCopy(CopyKind::Hex)),
                        segment(theme, dark, CopyKind::Rgb.label(), "copy-rgb", settings.default_copy == CopyKind::Rgb, SegmentAction::DefaultCopy(CopyKind::Rgb)),
                        segment(theme, dark, CopyKind::Hsl.label(), "copy-hsl", settings.default_copy == CopyKind::Hsl, SegmentAction::DefaultCopy(CopyKind::Hsl)),
                    ],
                )),
        );
    col().gap(12.0).child(group).child(footer)
}

pub fn view(panel: &Panel, cx: &mut Cx<Panel>) -> El {
    let dark = panel.settings.theme.is_dark(cx.system_dark());
    let theme = tok::theme(dark);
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
        .child(text(rgb.hex()).key("hex-label").font(type_::MONO_CAPTION).color(theme.text))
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
                .on_press_tx(|panel: &mut Panel, _tx| panel.show_settings = true)
                .child(icon(&GEAR_ICON, 16.0).color(theme.text_secondary)),
        );

    let settings_header = row()
        .h(26.0)
        .gap(9.0)
        .center_y()
        .child(
            row()
                .key("settings-back")
                .role("button")
                .label("Back to the picker")
                .focusable(true)
                .size(26.0, 26.0)
                .center()
                .radius(7.0)
                .hover(theme.hover)
                .on_press_tx(|panel: &mut Panel, _tx| panel.show_settings = false)
                .child(icon(&BACK_ICON, 16.0).color(theme.text_secondary)),
        )
        .child(text("Settings").font(type_::TITLE).color(theme.text))
        .child(spacer());

    let sv_cursor = el()
        .absolute(panel.hsv.s * INNER_WIDTH - 7.0, (1.0 - panel.hsv.v) * SV_HEIGHT - 7.0)
        .size(14.0, 14.0)
        .radius(7.0)
        .border(2.0, Color::WHITE)
        .shadow(0.0, 6.0, Color::BLACK.alpha(0.45));
    let sv = el()
        .key("sv")
        .w(INNER_WIDTH)
        .h(SV_HEIGHT)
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
                panel.set_sv(point.x, point.y, INNER_WIDTH, SV_HEIGHT);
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
        .h(34.0)
        .w_full()
        .px(10.0)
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

    let pick = row()
        .key("pick-screen")
        .role("button")
        .label("Pick a color from the screen")
        .h(36.0)
        .w_full()
        .center()
        .gap(8.0)
        .radius(9.0)
        .border(1.0, theme.card_border)
        .fill(theme.bg)
        .hover(theme.hover)
        .on_press_tx(|panel: &mut Panel, tx| panel.start_eyedropper(tx))
        .child(icon(&EYEDROPPER_ICON, 15.0).color(theme.text))
        .child(text("Pick from screen").font(type_::BODY).color(theme.text));

    let hint = match &panel.notice {
        Some(notice) => text(notice.clone()).font(type_::LABEL).color(danger()).truncate(),
        None => text(format!("{SHORTCUT_LABEL} opens"))
            .font(type_::LABEL)
            .color(theme.text_secondary.alpha(0.8)),
    };

    let picker_body = col()
        .gap(12.0)
        .child(sv)
        .child(hue)
        .child(hex_row)
        .child(rgb_row)
        .child(hsl_row)
        .child(pick)
        .child(hint);

    let (header, body, card_height) = if panel.show_settings {
        (settings_header, settings_body(panel, theme, dark), SETTINGS_HEIGHT)
    } else {
        (header, picker_body, PANEL_SIZE.1)
    };

    let card = col()
        .key("panel")
        .w(PANEL_SIZE.0)
        .h(card_height)
        .padding(14.0)
        .gap(12.0)
        .fill(theme.card)
        .border(1.0, if dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.06) })
        .radius(14.0)
        .clip_rounded(14.0)
        .shadow(10.0, 36.0, Color::BLACK.alpha(0.45))
        .child(header)
        .child(body)
        .on_background_press_tx(|_: &mut Panel, _| {});

    // The overlay is display-sized: the card floats at the top centre and the transparent rest
    // is a scrim, so a click outside dismisses the picker. The headless preview window is exactly
    // the card's size, so it sits at the origin there.
    let (window_width, window_height) = cx.window_size();
    let floating = window_width > PANEL_SIZE.0 + 1.0;
    let x = if floating { (window_width - PANEL_SIZE.0) * 0.5 } else { 0.0 };
    let y = if floating { 64.0f32.min((window_height - PANEL_SIZE.1).max(0.0)) } else { 0.0 };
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
    fn the_gear_button_opens_the_settings_page() {
        let mut runtime = Runtime::new(state(), view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "settings-button");
        assert!(runtime.state.show_settings, "the gear opens settings");
        rect(&runtime, "theme-light");
        rect(&runtime, "launch-on-startup");
        rect(&runtime, "copy-hsl");
    }

    #[test]
    fn the_back_button_returns_to_the_picker() {
        let mut panel = state();
        panel.show_settings = true;
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "settings-back");
        assert!(!runtime.state.show_settings, "back leaves settings");
        rect(&runtime, "sv");
    }

    #[test]
    fn choosing_a_theme_applies_and_persists_it() {
        let config_home = temp_config_home("theme");
        let mut panel = state();
        panel.config_home = config_home.clone();
        panel.show_settings = true;
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(false, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "theme-dark");
        assert_eq!(runtime.state.settings.theme, crate::settings::ThemeMode::Dark);
        assert_eq!(
            crate::settings::Settings::load(&config_home).theme,
            crate::settings::ThemeMode::Dark,
            "the choice is saved"
        );
        assert!(runtime.state.settings.theme.is_dark(false), "dark applies on a light system");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn choosing_a_default_copy_format_governs_the_pick_copy() {
        let config_home = temp_config_home("copy-format");
        let mut panel = state();
        panel.config_home = config_home.clone();
        panel.show_settings = true;
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "copy-hsl");
        assert_eq!(runtime.state.settings.default_copy, CopyKind::Hsl);
        runtime.update(|panel, tx| panel.restore_pick(Some(Rgb::new(255, 0, 0)), tx));
        runtime.frame(0.0);
        assert_eq!(runtime.copy_request.as_deref(), Some("0°, 100%, 50%"));
        assert_eq!(crate::settings::Settings::load(&config_home).default_copy, CopyKind::Hsl);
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
    fn the_launch_switch_writes_and_removes_the_autostart_entry() {
        let config_home = temp_config_home("launch");
        let mut panel = state();
        panel.config_home = config_home.clone();
        panel.show_settings = true;
        let mut runtime = Runtime::new(panel, view, PANEL_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "launch-on-startup");
        assert!(runtime.state.settings.launch_on_startup, "the switch turns on");
        assert!(crate::desktop::autostart_enabled(&config_home), "the autostart entry exists");
        click(&mut runtime, "launch-on-startup");
        assert!(!runtime.state.settings.launch_on_startup, "the switch turns off");
        assert!(!crate::desktop::autostart_enabled(&config_home), "the autostart entry is removed");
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
    fn escape_in_settings_returns_to_the_picker_before_closing() {
        let mut panel = state();
        panel.visible = true;
        panel.show_settings = true;
        let (_app, mut runtime) = runtime_with_overlays(panel);
        runtime.frame(0.0);
        runtime.update(|panel, tx| {
            on_key(panel, &escape(), tx);
        });
        assert!(runtime.state.visible, "the first Escape stays in the picker");
        assert!(!runtime.state.show_settings, "the first Escape leaves settings");
        runtime.update(|panel, tx| {
            on_key(panel, &escape(), tx);
        });
        assert!(!runtime.state.visible, "the second Escape closes the panel");
    }

    #[test]
    fn clicking_the_scrim_dismisses_the_panel_but_the_card_does_not() {
        let mut panel = state();
        panel.visible = true;
        let mut runtime = Runtime::new(panel, view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);

        // The card sits at (340, 64, 320, 448); its padding is a non-control part of the card.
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
