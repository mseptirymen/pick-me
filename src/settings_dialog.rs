//! The settings dialog: a separate overlay floating over a transparent backdrop while the
//! picker is hidden, like a window over the undimmed desktop. The panel stays the source
//! of truth for the settings — every choice here is
//! forwarded to it (which persists it and pushes the result back) — so cancelling out of the
//! dialog never loses a change, and the tray and the pick copy always see the same values.

use std::path::PathBuf;

use rune::tok::{self, type_};
use rune::{
    Color, Cx, El, Icon, Key, KeyEvent, OverlayHandle, Tx, col, el, icon, row, spacer, text,
};

use crate::picker::{CopyKind, Panel, apply_launch_on_startup, persist_settings};
use crate::settings::{Settings, ThemeMode};

/// The dialog card's size on a large display. Smaller windows clip it to fit.
pub const DIALOG_SIZE: (f32, f32) = (400.0, 400.0);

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

static CLOSE_ICON: Icon = Icon {
    name: "settings-close",
    view: 24.0,
    body: r#"<path d="M18 6 6 18M6 6l12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

/// A choice made in a segmented control, dispatched to whichever state hosts the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SegmentAction {
    Theme(ThemeMode),
    DefaultCopy(CopyKind),
}

pub struct SettingsDialog {
    pub settings: Settings,
    pub settings_error: Option<String>,
    config_home: PathBuf,
    panel: Option<OverlayHandle<Panel>>,
    handle: Option<OverlayHandle<SettingsDialog>>,
    reassert_keys: bool,
    /// Set when the dialog was last closed. Kept for tests and debugging, like the
    /// eyedropper's last pick.
    pub done: bool,
}

impl SettingsDialog {
    pub fn new(panel: OverlayHandle<Panel>) -> Self {
        Self { panel: Some(panel), ..Self::preview() }
    }

    /// A handle-free instance for tests. Choices then apply locally (and persist under
    /// `config_home`) instead of forwarding to a panel.
    pub fn preview() -> Self {
        Self {
            settings: Settings::default(),
            settings_error: None,
            config_home: crate::desktop::config_home(),
            panel: None,
            handle: None,
            reassert_keys: false,
            done: false,
        }
    }

    pub fn set_handle(&mut self, handle: OverlayHandle<SettingsDialog>) {
        self.handle = Some(handle);
    }

    #[cfg(test)]
    pub fn set_config_home(&mut self, config_home: PathBuf) {
        self.config_home = config_home;
    }

    /// Take the panel's current settings as the dialog's snapshot (and after every change
    /// the panel persists).
    pub fn sync(&mut self, settings: Settings, settings_error: Option<String>) {
        self.settings = settings;
        self.settings_error = settings_error;
    }

    /// Show the dialog with the panel's settings. The panel hides itself before asking.
    pub fn begin(&mut self, settings: Settings, settings_error: Option<String>, tx: &mut Tx) {
        self.sync(settings, settings_error);
        self.done = false;
        if let Some(handle) = &self.handle {
            handle.show();
            handle.request_keys();
        }
        self.reassert_keys = true;
        tx.wake_after(std::time::Duration::from_millis(150));
    }

    /// Close the dialog and return to the picker, which reclaims the keys.
    pub fn finish(&mut self) {
        self.done = true;
        if let Some(handle) = &self.handle {
            handle.release_keys();
            handle.hide();
        }
        if let Some(panel) = &self.panel {
            let panel = panel.clone();
            panel.update(|panel, tx| panel.show(tx));
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        match &self.panel {
            Some(panel) => {
                let panel = panel.clone();
                panel.update(move |panel, _| panel.set_theme(theme));
            }
            None => {
                self.settings.theme = theme;
                persist_settings(&self.settings, &mut self.settings_error, &self.config_home);
            }
        }
    }

    pub fn set_default_copy(&mut self, kind: CopyKind) {
        match &self.panel {
            Some(panel) => {
                let panel = panel.clone();
                panel.update(move |panel, _| panel.set_default_copy(kind));
            }
            None => {
                self.settings.default_copy = kind;
                persist_settings(&self.settings, &mut self.settings_error, &self.config_home);
            }
        }
    }

    pub fn set_launch_on_startup(&mut self, enabled: bool) {
        match &self.panel {
            Some(panel) => {
                let panel = panel.clone();
                panel.update(move |panel, _| panel.set_launch_on_startup(enabled));
            }
            None => {
                apply_launch_on_startup(
                    &mut self.settings,
                    &mut self.settings_error,
                    &self.config_home,
                    enabled,
                );
            }
        }
    }

    pub fn toggle_launch_on_startup(&mut self) {
        let next = !self.settings.launch_on_startup;
        self.set_launch_on_startup(next);
    }
}

fn dialog_segment_action(dialog: &mut SettingsDialog, _tx: &mut Tx, action: SegmentAction) {
    match action {
        SegmentAction::Theme(mode) => dialog.set_theme(mode),
        SegmentAction::DefaultCopy(kind) => dialog.set_default_copy(kind),
    }
}

fn dialog_toggle_launch(dialog: &mut SettingsDialog, _tx: &mut Tx) {
    dialog.toggle_launch_on_startup();
}

fn dialog_close(dialog: &mut SettingsDialog, _tx: &mut Tx) {
    dialog.finish();
}

pub fn on_key(dialog: &mut SettingsDialog, event: &KeyEvent, _tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            dialog.finish();
            true
        }
        _ => false,
    }
}

pub fn poll(dialog: &mut SettingsDialog, _time: f64, _tx: &mut Tx) -> bool {
    if dialog.reassert_keys {
        dialog.reassert_keys = false;
        if let Some(handle) = &dialog.handle {
            handle.request_keys();
        }
    }
    false
}

/// One option in a segmented control.
fn segment<S: 'static>(
    theme: tok::Theme,
    dark: bool,
    label: &'static str,
    key: &'static str,
    selected: bool,
    action: SegmentAction,
    apply: fn(&mut S, &mut Tx, SegmentAction),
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
        .on_press_tx(move |state: &mut S, tx| apply(state, tx, action))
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
fn startup_switch<S: 'static>(
    theme: tok::Theme,
    dark: bool,
    on: bool,
    toggle: fn(&mut S, &mut Tx),
) -> El {
    el()
        .key("launch-on-startup")
        .role("switch")
        .checked(on)
        .label("Launch on startup")
        .focusable(true)
        .size(40.0, 22.0)
        .radius(11.0)
        .fill(if on { tok::accent(0, dark) } else { theme.control_off })
        .on_press_tx(move |state: &mut S, tx| toggle(state, tx))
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
    row().px(16.0).child(el().h(1.0).grow(1.0).fill(theme.separator))
}

/// The grouped card of icon-led rows. Every control applies and saves immediately.
fn settings_group<S: 'static>(
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    apply: fn(&mut S, &mut Tx, SegmentAction),
    toggle: fn(&mut S, &mut Tx),
) -> El {
    col()
        .w_full()
        .fill(theme.bg)
        .border(1.0, theme.card_border)
        .radius(10.0)
        .clip_rounded(10.0)
        .child(
            col()
                .px(16.0)
                .pt(14.0)
                .pb(10.0)
                .child(setting_row(&APPEARANCE_ICON, "Appearance", "Light, dark, or your system", theme)),
        )
        .child(
            row()
                .px(16.0)
                .pb(14.0)
                .child(segmented(
                    theme,
                    theme.card,
                    vec![
                        segment(theme, dark, ThemeMode::System.label(), "theme-system", settings.theme == ThemeMode::System, SegmentAction::Theme(ThemeMode::System), apply),
                        segment(theme, dark, ThemeMode::Light.label(), "theme-light", settings.theme == ThemeMode::Light, SegmentAction::Theme(ThemeMode::Light), apply),
                        segment(theme, dark, ThemeMode::Dark.label(), "theme-dark", settings.theme == ThemeMode::Dark, SegmentAction::Theme(ThemeMode::Dark), apply),
                    ],
                )),
        )
        .child(hairline(theme))
        .child(
            row()
                .px(16.0)
                .py(14.0)
                .center_y()
                .child(setting_row(&POWER_ICON, "Launch on startup", "Start Pick Me when you log in", theme))
                .child(spacer())
                .child(startup_switch(theme, dark, settings.launch_on_startup, toggle)),
        )
        .child(hairline(theme))
        .child(
            col()
                .px(16.0)
                .pt(14.0)
                .pb(10.0)
                .child(setting_row(&COPY_ICON, "Default copy format", "For a pick or the copy shortcut", theme)),
        )
        .child(
            row()
                .px(16.0)
                .pb(14.0)
                .child(segmented(
                    theme,
                    theme.card,
                    vec![
                        segment(theme, dark, CopyKind::Hex.label(), "copy-hex", settings.default_copy == CopyKind::Hex, SegmentAction::DefaultCopy(CopyKind::Hex), apply),
                        segment(theme, dark, CopyKind::Rgb.label(), "copy-rgb", settings.default_copy == CopyKind::Rgb, SegmentAction::DefaultCopy(CopyKind::Rgb), apply),
                        segment(theme, dark, CopyKind::Hsl.label(), "copy-hsl", settings.default_copy == CopyKind::Hsl, SegmentAction::DefaultCopy(CopyKind::Hsl), apply),
                    ],
                )),
        )
}

fn swallow<S: 'static>(_: &mut S, _: &mut Tx) {}

/// The dialog over its transparent backdrop: a centered card clipped to the window. No
/// dimming — the desktop stays bright around the card, and a click outside it still
/// closes. Generic over the host state so the headless preview can render the same
/// dialog from the panel.
pub(crate) fn root<S: 'static>(
    cx: &mut Cx<S>,
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    settings_error: &Option<String>,
    apply: fn(&mut S, &mut Tx, SegmentAction),
    toggle: fn(&mut S, &mut Tx),
    close: fn(&mut S, &mut Tx),
) -> El {
    let (window_width, window_height) = cx.window_size();
    let card_width = DIALOG_SIZE.0.min(window_width);
    let card_height = DIALOG_SIZE.1.min(window_height);
    let x = ((window_width - card_width) * 0.5).max(0.0);
    let y = ((window_height - card_height) * 0.5).max(0.0);

    let footer_text = match settings_error {
        Some(error) => text(error.clone()).font(type_::LABEL).color(rune::oklch(0.68, 0.2, 25.0)).wrap(),
        None => text(format!("Pick Me {}", env!("CARGO_PKG_VERSION")))
            .font(type_::LABEL)
            .color(theme.text_secondary.alpha(0.8)),
    };

    let card = col()
        .key("settings-dialog")
        .w(card_width)
        .h(card_height)
        .padding(20.0)
        .gap(16.0)
        .fill(theme.card)
        .border(1.0, if dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.06) })
        .radius(14.0)
        .clip_rounded(14.0)
        .shadow(10.0, 36.0, Color::BLACK.alpha(0.45))
        .child(
            row()
                .h(26.0)
                .gap(9.0)
                .center_y()
                .child(text("Settings").font(type_::TITLE).color(theme.text))
                .child(spacer())
                .child(
                    row()
                        .key("settings-close")
                        .role("button")
                        .label("Close settings")
                        .focusable(true)
                        .size(26.0, 26.0)
                        .center()
                        .radius(7.0)
                        .hover(theme.hover)
                        .on_press_tx(move |state: &mut S, tx| close(state, tx))
                        .child(icon(&CLOSE_ICON, 15.0).color(theme.text_secondary)),
                ),
        )
        .child(settings_group(theme, dark, settings, apply, toggle))
        .child(
            row()
                .center_y()
                .child(footer_text)
                .child(spacer())
                .child(
                    row()
                        .key("settings-done")
                        .role("button")
                        .label("Done")
                        .focusable(true)
                        .h(32.0)
                        .px(16.0)
                        .center()
                        .radius(8.0)
                        .fill(tok::accent(0, dark))
                        .on_press_tx(move |state: &mut S, tx| close(state, tx))
                        .child(text("Done").font(type_::LABEL).color(Color::WHITE)),
                ),
        )
        .on_background_press_tx(swallow::<S>);

    el()
        .key("settings-scrim")
        .w_full()
        .h_full()
        .on_background_press_tx(move |state: &mut S, tx| close(state, tx))
        .child(card.absolute(x, y))
}

pub fn view(dialog: &SettingsDialog, cx: &mut Cx<SettingsDialog>) -> El {
    let dark = dialog.settings.theme.is_dark(cx.system_dark());
    root(
        cx,
        tok::theme(dark),
        dark,
        dialog.settings,
        &dialog.settings_error,
        dialog_segment_action,
        dialog_toggle_launch,
        dialog_close,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn temp_config_home(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("pick-me-dialog-{tag}-{}-{nanos}", std::process::id()))
    }

    fn dialog_with_config_home(tag: &str) -> SettingsDialog {
        let mut dialog = SettingsDialog::preview();
        dialog.set_config_home(temp_config_home(tag));
        dialog
    }

    fn rect(runtime: &Runtime<SettingsDialog>, key: &str) -> [f32; 4] {
        runtime.presented(key).unwrap_or_else(|| panic!("{key} is drawn")).0
    }

    fn click(runtime: &mut Runtime<SettingsDialog>, key: &str) {
        let [x, y, w, h] = rect(runtime, key);
        runtime.pointer_down(x + w * 0.5, y + h * 0.5);
        runtime.pointer_up(x + w * 0.5, y + h * 0.5);
        runtime.frame(0.0);
    }

    fn escape_event() -> KeyEvent {
        KeyEvent { key: Key::Escape, mods: rune::Mods::default() }
    }

    #[test]
    fn choosing_a_theme_applies_and_persists_it() {
        let config_home = temp_config_home("theme");
        let mut dialog = SettingsDialog::preview();
        dialog.set_config_home(config_home.clone());
        let mut runtime = Runtime::new(dialog, view, DIALOG_SIZE, Env::new(false, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "theme-dark");
        assert_eq!(runtime.state.settings.theme, ThemeMode::Dark);
        assert_eq!(Settings::load(&config_home).theme, ThemeMode::Dark, "the choice is saved");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn choosing_a_default_copy_format_updates_the_snapshot_and_the_file() {
        let config_home = temp_config_home("copy-format");
        let mut dialog = SettingsDialog::preview();
        dialog.set_config_home(config_home.clone());
        let mut runtime = Runtime::new(dialog, view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "copy-hsl");
        assert_eq!(runtime.state.settings.default_copy, CopyKind::Hsl);
        assert_eq!(Settings::load(&config_home).default_copy, CopyKind::Hsl);
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn the_launch_switch_writes_and_removes_the_autostart_entry() {
        let config_home = temp_config_home("launch");
        let mut dialog = SettingsDialog::preview();
        dialog.set_config_home(config_home.clone());
        let mut runtime = Runtime::new(dialog, view, DIALOG_SIZE, Env::new(true, 2.0));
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
        let dir = temp_config_home("blocked");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "not a directory").expect("write blocker");
        let mut dialog = dialog_with_config_home("unused");
        dialog.set_config_home(blocker);
        dialog.set_theme(ThemeMode::Dark);
        assert_eq!(dialog.settings.theme, ThemeMode::Dark, "the theme applies in memory");
        assert!(dialog.settings_error.is_some(), "the failure is surfaced: {:?}", dialog.settings_error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_closes_the_dialog() {
        let mut runtime =
            Runtime::new(SettingsDialog::preview(), view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let mut handled = false;
        runtime.update(|dialog, tx| {
            handled = on_key(dialog, &escape_event(), tx);
        });
        assert!(handled, "Escape is consumed");
        assert!(runtime.state.done, "Escape closes the dialog");
    }

    #[test]
    fn the_done_button_closes_the_dialog() {
        let mut runtime =
            Runtime::new(SettingsDialog::preview(), view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "settings-done");
        assert!(runtime.state.done, "Done closes the dialog");
    }

    #[test]
    fn a_click_on_the_backdrop_closes_the_dialog() {
        // A window larger than the card, as live: the card centres at (200, 100).
        let mut runtime =
            Runtime::new(SettingsDialog::preview(), view, (800.0, 600.0), Env::new(true, 2.0));
        runtime.frame(0.0);
        runtime.pointer_down(10.0, 10.0);
        runtime.pointer_up(10.0, 10.0);
        runtime.frame(0.0);
        assert!(runtime.state.done, "a press outside the card closes the dialog");
    }

    #[test]
    fn begin_takes_a_snapshot_of_the_panels_settings() {
        let mut runtime =
            Runtime::new(SettingsDialog::preview(), view, DIALOG_SIZE, Env::new(true, 2.0));
        let saved = Settings { theme: ThemeMode::Light, default_copy: CopyKind::Rgb, launch_on_startup: true };
        runtime.update(|dialog, tx| dialog.begin(saved, None, tx));
        assert_eq!(runtime.state.settings, saved);
        assert!(!runtime.state.done, "beginning reopens a closed dialog");
    }
}
