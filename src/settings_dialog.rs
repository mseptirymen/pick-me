//! The settings window: the app's primary window, opened on demand over the undimmed
//! desktop while the picker is hidden (the pattern Hex uses for its settings window).
//!
//! The panel stays the source of truth for the settings — every choice here is forwarded
//! to it (which persists it and pushes the result back) — so closing the window by any
//! route never loses a change, and the tray and the pick copy always see the same values.

use rune::tok::{self, type_};
use rune::{
    Color, Cx, El, Icon, Key, KeyEvent, Shortcut, ShortcutError, Tx, col, el, icon, row,
    spacer, text,
};
use rune_kit::{
    BySize, Kit, Markdown, Select, SelectAppearance, ShortcutRecorder, ShortcutRecorderState,
    Switch, SwitchMetrics,
};


use crate::{Shell, shell_page, shell_record_shortcut, shell_shortcut_recorder};
use crate::picker::{CopyKind, apply_launch_on_startup, persist_settings};
use crate::shortcut::Action;
use crate::settings::{Settings, ThemeMode};
use crate::update::{Release, UpdateState};

/// The settings window's size: a sidebar plus the General pane.
pub const DIALOG_SIZE: (f32, f32) = (648.0, 420.0);

const SIDEBAR_WIDTH: f32 = 184.0;
/// Below this window width the sidebar gives way to the single-pane card.
const TWO_PANE_WIDTH: f32 = 560.0;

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

static SLIDERS_ICON: Icon = Icon {
    name: "settings-nav-sliders",
    view: 24.0,
    body: r#"<path d="M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3M14 2v4M8 10v4M16 18v4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static KEYBOARD_ICON: Icon = Icon {
    name: "settings-keyboard",
    view: 24.0,
    body: r#"<rect x="2" y="6" width="20" height="12" rx="3" fill="none" stroke="currentColor" stroke-width="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static PANEL_ICON: Icon = Icon {
    name: "settings-panel",
    view: 24.0,
    body: r#"<rect x="3" y="4" width="18" height="16" rx="3" fill="none" stroke="currentColor" stroke-width="2"/><path d="M7 9h6M7 13h10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static CLOSE_ICON: Icon = Icon {
    name: "settings-close",
    view: 24.0,
    body: r#"<path d="M18 6 6 18M6 6l12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

static REFRESH_ICON: Icon = Icon {
    name: "settings-refresh",
    view: 24.0,
    body: r#"<path d="M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Which settings page the window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    General,
    Shortcuts,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Shortcuts => "Shortcuts",
        }
    }
}

/// One shortcut row's recorder and outcome, on the Shortcuts page.
pub(crate) struct ShortcutRow<'a> {
    pub(crate) recorder: &'a ShortcutRecorderState,
    pub(crate) message: Option<&'a str>,
    pub(crate) pending: bool,
}

/// What the Shortcuts page needs from the host: both rows and whether a controller is linked.
pub(crate) struct ShortcutView<'a> {
    pub(crate) page: Page,
    pub(crate) pick: ShortcutRow<'a>,
    pub(crate) panel: ShortcutRow<'a>,
    /// The window has a controller to send changes to.
    pub(crate) linked: bool,
}

/// What the footer's update controls need from the window's state.
#[derive(Clone, Copy)]
pub(crate) struct UpdateView<'a> {
    pub(crate) state: &'a UpdateState,
    pub(crate) modal: bool,
}

/// The window's callbacks, grouped so the page functions stay readable.
pub(crate) struct Host<S> {
    pub(crate) apply: fn(&mut S, &mut Tx, SegmentAction),
    pub(crate) toggle: fn(&mut S, &mut Tx),
    pub(crate) toggle_menu: fn(&mut S, &mut Tx, MenuKind),
    pub(crate) close_menu: fn(&mut S),
    pub(crate) close: fn(&mut S, &mut Tx),
    pub(crate) go: fn(&mut S, &mut Tx, Page),
    pub(crate) record: fn(&mut S, Action, Option<&Shortcut>, &mut Tx) -> Result<(), ShortcutError>,
    pub(crate) access: fn(&mut S, Action) -> &mut ShortcutRecorderState,
    pub(crate) check_updates: fn(&mut S, &mut Tx),
    pub(crate) open_update: fn(&mut S, &mut Tx),
    pub(crate) cancel_update: fn(&mut S, &mut Tx),
    pub(crate) install_update: fn(&mut S, &mut Tx),
}

// fn pointers are Copy whatever the state type is, so the host is too.
impl<S> Clone for Host<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S> Copy for Host<S> {}

/// A choice made in a segmented control, dispatched to whichever state hosts the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SegmentAction {
    Theme(ThemeMode),
    DefaultCopy(CopyKind),
}

impl Shell {
    /// Take the panel's current settings as the window's snapshot (sent on open and after
    /// every change the panel persists).
    ///
    /// The change arrives from the panel's update, not from input in this window, and the
    /// runtime lands such a commit at once unless the handler asks for motion. Ask, so the
    /// launch switch's knob still slides to its new side.
    pub(crate) fn sync_settings(&mut self, tx: &mut Tx, settings: Settings, settings_error: Option<String>) {
        let pick = settings.shortcut.clone();
        let panel = settings.panel_shortcut.clone();
        self.settings = settings;
        self.settings_error = settings_error;
        self.sync_shortcut_slot(Action::Pick, pick);
        self.sync_shortcut_slot(Action::Panel, panel);
        tx.animated();
    }

    fn set_theme(&mut self, theme: ThemeMode) {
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

    fn set_default_copy(&mut self, kind: CopyKind) {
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

    fn set_launch_on_startup(&mut self, enabled: bool) {
        match &self.panel {
            Some(panel) => {
                let panel = panel.clone();
                panel.update(move |panel, _| panel.set_launch_on_startup(enabled));
            }
            None => {
                apply_launch_on_startup(&mut self.settings, &mut self.settings_error, &self.config_home, enabled);
            }
        }
    }
}

fn shell_segment_action(shell: &mut Shell, _tx: &mut Tx, action: SegmentAction) {
    match action {
        SegmentAction::Theme(mode) => shell.set_theme(mode),
        SegmentAction::DefaultCopy(kind) => shell.set_default_copy(kind),
    }
}

fn shell_toggle_launch(shell: &mut Shell, _tx: &mut Tx) {
    let next = !shell.settings.launch_on_startup;
    shell.set_launch_on_startup(next);
}

fn shell_close(shell: &mut Shell, tx: &mut Tx) {
    shell.done = true;
    tx.close_window();
}

fn shell_toggle_menu(shell: &mut Shell, _tx: &mut Tx, kind: MenuKind) {
    shell.open_menu = if shell.open_menu == Some(kind) { None } else { Some(kind) };
}

fn shell_close_menu(shell: &mut Shell) {
    shell.open_menu = None;
}

fn shell_check_updates(shell: &mut Shell, tx: &mut Tx) {
    shell.start_update_check(true);
    tx.instant();
}

fn shell_open_update(shell: &mut Shell, tx: &mut Tx) {
    shell.open_update_modal();
    tx.instant();
}

fn shell_cancel_update(shell: &mut Shell, tx: &mut Tx) {
    shell.cancel_update_modal();
    tx.instant();
}

fn shell_install_update(shell: &mut Shell, tx: &mut Tx) {
    shell.confirm_update();
    tx.instant();
}

pub fn on_key(shell: &mut Shell, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            if shell.update_modal && shell.update_state.release().is_some() {
                shell.cancel_update_modal();
                tx.instant();
            } else {
                shell_close(shell, tx);
            }
            true
        }
        _ => false,
    }
}

/// Every close route (the window's ×, Done, Escape) lands here: return to the picker.
pub fn on_close(shell: &mut Shell, _tx: &mut Tx) {
    if shell.update_modal && !shell.update_state.is_installing() {
        shell.cancel_update_modal();
    }
    for action in Action::ALL {
        shell.shortcut_mut(action).recorder.cancel();
    }
    shell.sync_shortcut_suspension();
    shell.done = true;
    if let Some(panel) = &shell.panel {
        let panel = panel.clone();
        panel.update(|panel, tx| panel.show(tx));
    }
}

pub fn view(shell: &Shell, cx: &mut Cx<Shell>) -> El {
    let dark = shell.settings.theme.is_dark(cx.system_dark());
    let host = Host {
        apply: shell_segment_action,
        toggle: shell_toggle_launch,
        toggle_menu: shell_toggle_menu,
        close_menu: shell_close_menu,
        close: shell_close,
        go: shell_page,
        record: shell_record_shortcut,
        access: shell_shortcut_recorder,
        check_updates: shell_check_updates,
        open_update: shell_open_update,
        cancel_update: shell_cancel_update,
        install_update: shell_install_update,
    };
    let shortcut = ShortcutView {
        page: shell.page,
        pick: ShortcutRow {
            recorder: &shell.shortcut(Action::Pick).recorder,
            message: shell.shortcut(Action::Pick).message.as_deref(),
            pending: shell.shortcut(Action::Pick).pending,
        },
        panel: ShortcutRow {
            recorder: &shell.shortcut(Action::Panel).recorder,
            message: shell.shortcut(Action::Panel).message.as_deref(),
            pending: shell.shortcut(Action::Panel).pending,
        },
        linked: shell.shortcuts.is_some(),
    };
    let update = UpdateView { state: &shell.update_state, modal: shell.update_modal };
    root(cx, tok::theme(dark), dark, shell.settings.clone(), &shell.settings_error, shell.open_menu, update, shortcut, host)
}

/// The launch-on-startup switch: rune-kit's compact switch, rounded by the kit's metrics.
fn startup_switch<S: 'static>(kit: &Kit, on: bool, toggle: fn(&mut S, &mut Tx)) -> El {
    Switch::new(on)
        .label("Launch on startup")
        .hide_label()
        .on_toggle_tx(move |state: &mut S, tx: &mut Tx| toggle(state, tx))
        .build(kit)
        .key("launch-on-startup")
}

/// A settings row's leading block: a muted icon beside the title and, in the narrow
/// layout only, its description.
fn setting_row(glyph: &'static Icon, title: &str, desc: Option<&str>, theme: tok::Theme) -> El {
    let key = format!("row-{}", title.to_lowercase().replace(' ', "-"));
    let label = match desc {
        Some(desc) => col()
            .gap(1.0)
            .child(text(title.to_owned()).key(key).font(type_::BODY).color(theme.text))
            .child(text(desc.to_owned()).font(type_::LABEL).color(theme.text_secondary)),
        None => text(title.to_owned()).key(key).font(type_::BODY).color(theme.text),
    };
    row()
        .gap(10.0)
        .center_y()
        .child(icon(glyph, 15.0).color(theme.text_secondary))
        .child(label)
}

/// Which dropdown is open, for mapping a picked label back to an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuKind {
    Theme,
    Copy,
}

fn action_for_label(kind: MenuKind, label: &str) -> Option<SegmentAction> {
    match kind {
        MenuKind::Theme => [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
            .iter()
            .find(|mode| mode.label() == label)
            .map(|mode| SegmentAction::Theme(*mode)),
        MenuKind::Copy => [CopyKind::Hex, CopyKind::Rgb, CopyKind::Hsl]
            .iter()
            .find(|kind| kind.label() == label)
            .map(|kind| SegmentAction::DefaultCopy(*kind)),
    }
}

/// A kit select: value and chevron at the right of its row, opening a listbox into
/// `layer`. Wide uses the borderless inline look; narrow the field look.
fn dropdown<S: 'static>(
    kit: &Kit,
    layer: &mut Vec<El>,
    key: &'static str,
    title: &'static str,
    options: &[&'static str],
    current: &'static str,
    open: bool,
    kind: MenuKind,
    apply: fn(&mut S, &mut Tx, SegmentAction),
    toggle_menu: fn(&mut S, &mut Tx, MenuKind),
    close_menu: fn(&mut S),
    full: bool,
    field_width: f32,
) -> El {
    let mut select = Select::new(key, options)
        .appearance(if full { SelectAppearance::Field } else { SelectAppearance::Inline })
        .current(Some(current))
        .placeholder(title)
        .open(open)
        .on_toggle_tx(move |state: &mut S, tx: &mut Tx| toggle_menu(state, tx, kind))
        .on_close(move |state: &mut S| close_menu(state))
        .on_choose(move |state: &mut S, value: &str, tx: &mut Tx| {
            close_menu(state);
            if let Some(action) = action_for_label(kind, value) {
                apply(state, tx, action);
            }
        });
    if full {
        select = select.width(field_width);
    }
    select.build(kit, layer)
}

const THEME_OPTIONS: [&str; 3] = ["System", "Light", "Dark"];
const COPY_OPTIONS: [&str; 3] = ["HEX", "RGB", "HSL"];

fn appearance_dropdown<S: 'static>(
    kit: &Kit,
    layer: &mut Vec<El>,
    settings: Settings,
    open: bool,
    apply: fn(&mut S, &mut Tx, SegmentAction),
    toggle_menu: fn(&mut S, &mut Tx, MenuKind),
    close_menu: fn(&mut S),
    full: bool,
    field_width: f32,
) -> El {
    dropdown(
        kit,
        layer,
        "theme-menu",
        "Appearance",
        &THEME_OPTIONS,
        settings.theme.label(),
        open,
        MenuKind::Theme,
        apply,
        toggle_menu,
        close_menu,
        full,
        field_width,
    )
}

fn copy_dropdown<S: 'static>(
    kit: &Kit,
    layer: &mut Vec<El>,
    settings: Settings,
    open: bool,
    apply: fn(&mut S, &mut Tx, SegmentAction),
    toggle_menu: fn(&mut S, &mut Tx, MenuKind),
    close_menu: fn(&mut S),
    full: bool,
    field_width: f32,
) -> El {
    dropdown(
        kit,
        layer,
        "copy-menu",
        "Default copy format",
        &COPY_OPTIONS,
        settings.default_copy.label(),
        open,
        MenuKind::Copy,
        apply,
        toggle_menu,
        close_menu,
        full,
        field_width,
    )
}

/// A wide-layout row: icon and label at the left, the control docked at the right.
fn wide_row(glyph: &'static Icon, title: &str, theme: tok::Theme, control: El) -> El {
    row()
        .h(50.0)
        .center_y()
        .child(setting_row(glyph, title, None, theme))
        .child(spacer())
        .child(control)
}

/// A hairline between rows, spanning the pane's content width.
fn hairline(theme: tok::Theme) -> El {
    el().h(1.0).w_full().fill(theme.separator)
}

/// The General page: every setting that is not a shortcut.
fn general_page<S: 'static>(
    kit: &Kit,
    layer: &mut Vec<El>,
    theme: tok::Theme,
    settings: Settings,
    open_menu: Option<MenuKind>,
    host: Host<S>,
    wide: bool,
    field_width: f32,
) -> El {
    let group = col().w_full();
    if wide {
        group
            .child(wide_row(&APPEARANCE_ICON, "Appearance", theme, appearance_dropdown(kit, layer, settings.clone(), open_menu == Some(MenuKind::Theme), host.apply, host.toggle_menu, host.close_menu, false, 0.0)))
            .child(hairline(theme))
            .child(wide_row(&POWER_ICON, "Launch on startup", theme, startup_switch(kit, settings.launch_on_startup, host.toggle)))
            .child(hairline(theme))
            .child(wide_row(&COPY_ICON, "Default copy format", theme, copy_dropdown(kit, layer, settings, open_menu == Some(MenuKind::Copy), host.apply, host.toggle_menu, host.close_menu, false, 0.0)))
    } else {
        group
            .child(
                col()
                    .pt(14.0)
                    .pb(10.0)
                    .child(setting_row(&APPEARANCE_ICON, "Appearance", Some("Light, dark, or your system"), theme)),
            )
            .child(row().pb(14.0).child(appearance_dropdown(kit, layer, settings.clone(), open_menu == Some(MenuKind::Theme), host.apply, host.toggle_menu, host.close_menu, true, field_width)))
            .child(hairline(theme))
            .child(
                row()
                    .py(14.0)
                    .center_y()
                    .child(setting_row(&POWER_ICON, "Launch on startup", Some("Start Pick Me when you log in"), theme))
                    .child(spacer())
                    .child(startup_switch(kit, settings.launch_on_startup, host.toggle)),
            )
            .child(hairline(theme))
            .child(
                col()
                    .pt(14.0)
                    .pb(10.0)
                    .child(setting_row(&COPY_ICON, "Default copy format", Some("For a pick or the copy shortcut"), theme)),
            )
            .child(row().pb(14.0).child(copy_dropdown(kit, layer, settings, open_menu == Some(MenuKind::Copy), host.apply, host.toggle_menu, host.close_menu, true, field_width)))
    }
}

/// One Shortcuts page row: a recorder and its outcome beneath it.
#[allow(clippy::too_many_arguments)]
fn shortcut_row<S: 'static>(
    kit: &Kit,
    theme: tok::Theme,
    entry: &ShortcutRow<'_>,
    action: Action,
    key: &'static str,
    title: &'static str,
    desc: &'static str,
    glyph: &'static Icon,
    linked: bool,
    wide: bool,
    host: Host<S>,
) -> El {
    let access = host.access;
    let record = host.record;
    let recorder = ShortcutRecorder::new(key, entry.recorder, move |state: &mut S| access(state, action))
        .label(title)
        .on_change(move |state: &mut S, chord: Option<&Shortcut>, tx: &mut Tx| {
            record(state, action, chord, tx)
        })
        .disabled(entry.pending || !linked)
        .build(kit);

    let mut group = col().w_full();
    group = if wide {
        group.child(wide_row(glyph, title, theme, recorder))
    } else {
        group
            .child(
                col()
                    .pt(14.0)
                    .pb(10.0)
                    .child(setting_row(glyph, title, Some(desc), theme)),
            )
            .child(row().pb(14.0).child(recorder))
    };
    if let Some(message) = entry.message {
        group = group.child(text(message.to_owned()).font(type_::LABEL).color(rune::oklch(0.68, 0.2, 25.0)).wrap());
    } else if entry.pending {
        group = group.child(text("Applying…".to_owned()).font(type_::LABEL).color(theme.text_secondary));
    }
    group
}

/// The Shortcuts page: one recorder each for the app-owned pick and panel chords.
fn shortcuts_page<S: 'static>(kit: &Kit, theme: tok::Theme, view: &ShortcutView<'_>, wide: bool, host: Host<S>) -> El {
    col()
        .w_full()
        .child(shortcut_row(
            kit,
            theme,
            &view.pick,
            Action::Pick,
            "shortcut-recorder",
            "Color picker",
            "Start the screen eyedropper from anywhere",
            &KEYBOARD_ICON,
            view.linked,
            wide,
            host,
        ))
        .child(hairline(theme))
        .child(shortcut_row(
            kit,
            theme,
            &view.panel,
            Action::Panel,
            "panel-shortcut-recorder",
            "Open panel",
            "Open the panel without the eyedropper",
            &PANEL_ICON,
            view.linked,
            wide,
            host,
        ))
}

/// The selected page's content.
#[allow(clippy::too_many_arguments)]
fn page_body<S: 'static>(
    page: Page,
    kit: &Kit,
    layer: &mut Vec<El>,
    theme: tok::Theme,
    settings: Settings,
    open_menu: Option<MenuKind>,
    shortcut: &ShortcutView<'_>,
    host: Host<S>,
    wide: bool,
    field_width: f32,
) -> El {
    match page {
        Page::General => general_page(kit, layer, theme, settings, open_menu, host, wide, field_width),
        Page::Shortcuts => shortcuts_page(kit, theme, shortcut, wide, host),
    }
}

fn swallow<S: 'static>(_: &mut S, _: &mut Tx) {}

/// The window header: the pane's title at the left, a close button at the right.
fn dialog_header<S: 'static>(theme: tok::Theme, title: &str, close: fn(&mut S, &mut Tx)) -> El {
    row()
        .h(26.0)
        .gap(9.0)
        .center_y()
        .child(text(title.to_owned()).font(type_::TITLE).color(theme.text))
        .child(spacer())
        .child(close_button(theme, close))
}

fn close_button<S: 'static>(theme: tok::Theme, close: fn(&mut S, &mut Tx)) -> El {
    close_button_named(theme, "settings-close", "Close settings", close)
}

fn close_button_named<S: 'static>(
    theme: tok::Theme,
    key: &'static str,
    label: &'static str,
    close: fn(&mut S, &mut Tx),
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(26.0, 26.0)
        .center()
        .radius(7.0)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx| close(state, tx))
        .child(icon(&CLOSE_ICON, 15.0).color(theme.text_secondary))
}

fn update_check_button<S: 'static>(theme: tok::Theme, state: &UpdateState, host: Host<S>) -> El {
    let checking = matches!(state, UpdateState::Checking { .. });
    let glyph = icon(&REFRESH_ICON, 13.0).color(theme.text_secondary);
    let glyph = if checking { glyph.looping(rune::LoopSpec::rotation(0.9)) } else { glyph };
    row()
        .key("update-check")
        .role("button")
        .label("Check for updates")
        .focusable(true)
        .disabled(state.is_busy())
        .size(20.0, 20.0)
        .center()
        .radius(5.0)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx: &mut Tx| (host.check_updates)(state, tx))
        .child(glyph)
}

fn update_action_button<S: 'static>(key: &'static str, label: String, theme: tok::Theme, on_press: fn(&mut S, &mut Tx)) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(24.0)
        .px(9.0)
        .center()
        .radius(6.0)
        .fill(theme.control_track)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx: &mut Tx| on_press(state, tx))
        .child(text(label).font(type_::LABEL).color(theme.text))
}

fn update_progress_text(state: &UpdateState) -> String {
    match state {
        UpdateState::Downloading(release) => format!("Downloading {}…", release.version),
        UpdateState::Installing(_) => "Installing…".to_owned(),
        UpdateState::Restarting(_) => "Restarting…".to_owned(),
        _ => String::new(),
    }
}

fn update_footer_lines<S: 'static>(theme: tok::Theme, update: &UpdateView<'_>, host: Host<S>) -> Vec<El> {
    let mut lines = Vec::new();
    match update.state {
        UpdateState::UpToDate => lines.push(
            text("Up to date".to_owned())
                .key("update-status")
                .font(type_::LABEL)
                .color(theme.text_secondary),
        ),
        UpdateState::Available(release) => lines.push(update_action_button(
            "update-available",
            format!("Update to {}", release.version),
            theme,
            host.open_update,
        )),
        UpdateState::Failed { message, manual: true, release: None } => lines.push(
            text(message.clone())
                .key("update-status")
                .font(type_::LABEL)
                .color(rune::oklch(0.68, 0.2, 25.0))
                .wrap(),
        ),
        UpdateState::Downloading(_) | UpdateState::Installing(_) | UpdateState::Restarting(_) => lines.push(
            text(update_progress_text(update.state))
                .key("update-status")
                .font(type_::LABEL)
                .color(theme.text_secondary),
        ),
        _ => {}
    }
    lines
}

/// The window footer: a save error at the left when there is one. Closing is the header's ×
/// or Escape — no Done button.
fn dialog_footer(_theme: tok::Theme, settings_error: &Option<String>) -> El {
    match settings_error {
        Some(error) => row().child(
            text(error.clone())
                .font(type_::LABEL)
                .color(rune::oklch(0.68, 0.2, 25.0))
                .wrap()
                .grow(1.0),
        ),
        None => el(),
    }
}

/// The narrow layout's footer: the version/update controls and any update action or message.
fn narrow_footer<S: 'static>(
    theme: tok::Theme,
    settings_error: &Option<String>,
    update: UpdateView<'_>,
    host: Host<S>,
) -> El {
    if let Some(error) = settings_error {
        return row().child(
            text(error.clone())
                .font(type_::LABEL)
                .color(rune::oklch(0.68, 0.2, 25.0))
                .wrap()
                .grow(1.0),
        );
    }
    let mut footer = col().gap(4.0).child(
        row()
            .gap(6.0)
            .center_y()
            .child(
                text(format!("Pick Me {}", env!("PICK_ME_VERSION")))
                    .key("settings-footer")
                    .font(type_::LABEL)
                    .color(theme.text_secondary.alpha(0.8))
                    .grow(1.0),
            )
            .child(update_check_button(theme, update.state, host)),
    );
    for line in update_footer_lines(theme, &update, host) {
        footer = footer.child(line);
    }
    footer
}

fn dialog_button<S: 'static>(
    key: &'static str,
    label: &'static str,
    primary: bool,
    theme: tok::Theme,
    on_press: fn(&mut S, &mut Tx),
) -> El {
    let fill = if primary { theme.text } else { theme.control_track };
    let color = if primary { theme.card } else { theme.text };
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(7.0)
        .fill(fill)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx: &mut Tx| on_press(state, tx))
        .child(text(label.to_owned()).font(type_::LABEL).color(color))
}

fn release_of(state: &UpdateState) -> Option<&Release> {
    state.release()
}

fn update_modal_footer<S: 'static>(theme: tok::Theme, state: &UpdateState, host: Host<S>) -> El {
    if state.is_installing() {
        return row().child(
            text(update_progress_text(state))
                .key("update-progress")
                .font(type_::LABEL)
                .color(theme.text_secondary),
        );
    }
    let mut footer = col().gap(8.0);
    if let UpdateState::Failed { message, .. } = state {
        footer = footer.child(
            text(message.clone())
                .key("update-error")
                .font(type_::LABEL)
                .color(rune::oklch(0.68, 0.2, 25.0))
                .wrap(),
        );
    }
    footer.child(
        row()
            .gap(8.0)
            .child(spacer())
            .child(dialog_button("update-cancel", "Cancel", false, theme, host.cancel_update))
            .child(dialog_button("update-install", "Update now", true, theme, host.install_update)),
    )
}

fn update_modal<S: 'static>(kit: &Kit, theme: tok::Theme, update: &UpdateView<'_>, host: Host<S>) -> El {
    let Some(release) = release_of(update.state) else { return el() };
    let close = if update.state.is_installing() {
        el()
    } else {
        close_button_named(theme, "update-close", "Back to settings", host.cancel_update)
    };
    col()
        .key("update-modal")
        .w_full()
        .h_full()
        .fill(theme.card)
        .padding(20.0)
        .gap(16.0)
        .child(
            row()
                .h(26.0)
                .center_y()
                .child(text("Update Pick Me".to_owned()).font(type_::TITLE).color(theme.text))
                .child(spacer())
                .child(close),
        )
        .child(el().h(1.0).w_full().fill(theme.separator))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(format!("Pick Me {}", release.version))
                        .key("update-version")
                        .font(type_::BODY)
                        .color(theme.text),
                )
                .child(
                    text(format!("Released {}", release.date))
                        .key("update-date")
                        .font(type_::LABEL)
                        .color(theme.text_secondary),
                ),
        )
        .child(
            col()
                .key("update-notes-card")
                .grow(1.0)
                .min_h(0.0)
                .fill(theme.bg)
                .border(1.0, theme.separator)
                .radius(10.0)
                .padding(12.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(rune::ScrollSpec::default())
                        .child(Markdown::new(release.notes.clone()).build(kit)),
                ),
        )
        .child(update_modal_footer(theme, update.state, host))
}

/// A sidebar row: a page's icon and name, highlighted while it is the page shown.
fn nav_item<S: 'static>(key: &'static str, label: &'static str, glyph: &'static Icon, selected: bool, theme: tok::Theme, host: Host<S>, page: Page) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("{label} settings"))
        .focusable(true)
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .radius(8.0)
        .fill(if selected { theme.control_track } else { Color::TRANSPARENT })
        .center_y()
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx| (host.go)(state, tx, page))
        .child(icon(glyph, 15.0).color(if selected { theme.text } else { theme.text_secondary }))
        .child(text(label).font(type_::BODY).color(if selected { theme.text } else { theme.text_secondary }))
}

/// The narrow layout's page switcher: the same two pages as chips.
fn page_chip<S: 'static>(key: &'static str, label: &'static str, selected: bool, theme: tok::Theme, host: Host<S>, page: Page) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("{label} settings"))
        .focusable(true)
        .h(26.0)
        .px(9.0)
        .radius(7.0)
        .fill(if selected { theme.control_track } else { Color::TRANSPARENT })
        .center_y()
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx| (host.go)(state, tx, page))
        .child(text(label).font(type_::LABEL).color(if selected { theme.text } else { theme.text_secondary }))
}

/// The navigation sidebar: General and Shortcuts, with the app version and update controls
/// pinned at the bottom.
fn sidebar<S: 'static>(theme: tok::Theme, update: UpdateView<'_>, host: Host<S>, page: Page) -> El {
    col()
        .key("settings-sidebar")
        .w(SIDEBAR_WIDTH)
        .h_full()
        .fill(theme.bg)
        .padding(12.0)
        .gap(4.0)
        .child(nav_item("nav-general", "General", &SLIDERS_ICON, page == Page::General, theme, host, Page::General))
        .child(nav_item("nav-shortcuts", "Shortcuts", &KEYBOARD_ICON, page == Page::Shortcuts, theme, host, Page::Shortcuts))
        .child(spacer())
        .child(
            col()
                .gap(4.0)
                .child(
                    col()
                        .gap(2.0)
                        .child(text("Pick Me").key("app-name").font(type_::BODY).color(theme.text))
                        .child(
                            row()
                                .gap(4.0)
                                .center_y()
                                .child(
                                    text(format!("v{}", env!("PICK_ME_VERSION")))
                                        .key("version-label")
                                        .font(type_::LABEL)
                                        .color(theme.text_secondary.alpha(0.8)),
                                )
                                .child(update_check_button(theme, update.state, host)),
                        ),
                )
                .children(update_footer_lines(theme, &update, host)),
        )
}

/// The wide layout: sidebar at the left, the selected page at the right.
fn two_pane<S: 'static>(
    kit: &Kit,
    layer: &mut Vec<El>,
    theme: tok::Theme,
    settings: Settings,
    settings_error: &Option<String>,
    open_menu: Option<MenuKind>,
    update: UpdateView<'_>,
    shortcut: &ShortcutView<'_>,
    host: Host<S>,
) -> El {
    row()
        .key("settings-window")
        .w_full()
        .h_full()
        .fill(theme.card)
        .child(sidebar(theme, update, host, shortcut.page))
        .child(el().w(1.0).h_full().fill(theme.separator))
        .child(
            col()
                .grow(1.0)
                .h_full()
                .padding(20.0)
                .gap(16.0)
                .child(dialog_header(theme, shortcut.page.title(), host.close))
                .child(el().h(1.0).w_full().fill(theme.separator))
                .child(page_body(shortcut.page, kit, layer, theme, settings, open_menu, shortcut, host, true, 0.0))
                .child(dialog_footer(theme, settings_error)),
        )
        .on_background_press_tx(swallow::<S>)
}

/// The narrow layout: one centered card over a transparent backdrop, as any window too
/// small for the sidebar (or the headless preview) shows it.
fn centered<S: 'static>(
    cx: &mut Cx<S>,
    kit: &Kit,
    layer: &mut Vec<El>,
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    settings_error: &Option<String>,
    open_menu: Option<MenuKind>,
    update: UpdateView<'_>,
    shortcut: &ShortcutView<'_>,
    host: Host<S>,
) -> El {
    let (window_width, window_height) = cx.window_size();
    let card_width = DIALOG_SIZE.0.min(window_width).min(400.0);
    let card_height = DIALOG_SIZE.1.min(window_height);
    let x = ((window_width - card_width) * 0.5).max(0.0);
    let y = ((window_height - card_height) * 0.5).max(0.0);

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
                .gap(8.0)
                .center_y()
                .child(text(shortcut.page.title().to_owned()).font(type_::TITLE).color(theme.text))
                .child(page_chip("page-general", "General", shortcut.page == Page::General, theme, host, Page::General))
                .child(page_chip("page-shortcuts", "Shortcuts", shortcut.page == Page::Shortcuts, theme, host, Page::Shortcuts))
                .child(spacer())
                .child(close_button(theme, host.close)),
        )
        .child(page_body(shortcut.page, kit, layer, theme, settings, open_menu, shortcut, host, false, card_width - 40.0))
        .child(narrow_footer(theme, settings_error, update, host))
        .on_background_press_tx(swallow::<S>);

    el()
        .key("settings-scrim")
        .w_full()
        .h_full()
        .on_background_press_tx(move |state: &mut S, tx| (host.close)(state, tx))
        .child(card.absolute(x, y))
}

/// The window content: two panes when there is room, one card when there is not. Generic
/// over the host state so the headless preview can render the same window from the panel.
#[allow(clippy::too_many_arguments)]
pub(crate) fn root<S: 'static>(
    cx: &mut Cx<S>,
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    settings_error: &Option<String>,
    open_menu: Option<MenuKind>,
    update: UpdateView<'_>,
    shortcut: ShortcutView<'_>,
    host: Host<S>,
) -> El {
    let mut kit = Kit::neutral(dark);
    // The switch is a round knob in a pill track: the compact switch a little larger than the
    // web look, where the kit's default is a pill knob in a wider capsule.
    kit.metrics.switch = Some(BySize {
        mini: SwitchMetrics {
            track_width: 28.0,
            track_height: 18.0,
            knob_width: 14.0,
            knob_height: 14.0,
            inset: 2.0,
        },
        ..SwitchMetrics::NS_SWITCH
    });
    let mut layer: Vec<El> = Vec::new();
    let base = if update.modal && release_of(update.state).is_some() {
        update_modal(&kit, theme, &update, host)
    } else if cx.window_size().0 >= TWO_PANE_WIDTH {
        two_pane(&kit, &mut layer, theme, settings, settings_error, open_menu, update, &shortcut, host)
    } else {
        centered(cx, &kit, &mut layer, theme, dark, settings, settings_error, open_menu, update, &shortcut, host)
    };
    // Kit menus mount above the page, as Hex's layer does.
    let mut root = el().w_full().h_full().child(base);
    for item in layer {
        root = root.child(item);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{App, AppSpec, Env, Runtime};
    use std::path::PathBuf;

    fn temp_config_home(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("pick-me-dialog-{tag}-{}-{nanos}", std::process::id()))
    }

    fn shell_with_config_home(tag: &str) -> Shell {
        let mut shell = Shell::default();
        shell.config_home = temp_config_home(tag);
        shell
    }

    fn rect(runtime: &Runtime<Shell>, key: &str) -> [f32; 4] {
        runtime.presented(key).unwrap_or_else(|| panic!("{key} is drawn")).0
    }

    fn click(runtime: &mut Runtime<Shell>, key: &str) {
        let [x, y, w, h] = rect(runtime, key);
        runtime.pointer_down(x + w * 0.5, y + h * 0.5);
        runtime.pointer_up(x + w * 0.5, y + h * 0.5);
        runtime.frame(0.0);
    }

    fn escape_event() -> KeyEvent {
        KeyEvent { key: Key::Escape, mods: rune::Mods::default() }
    }

    /// A runtime through a real App, so kit modals (open dropdowns) behave as live.
    fn shell_runtime() -> Runtime<Shell> {
        App::new(AppSpec::<Shell> {
            on_key: Some(on_key),
            ..AppSpec::new("test", DIALOG_SIZE, Shell::default, view)
        })
        .headless_runtime(DIALOG_SIZE, Env::new(true, 2.0))
    }

    fn open_dropdown(runtime: &mut Runtime<Shell>, trigger: &str) {
        click(runtime, trigger);
        runtime.frame(0.0);
        runtime.frame(0.0);
        assert!(runtime.state.open_menu.is_some(), "{trigger} opens its menu");
    }

    #[test]
    fn picking_from_the_appearance_dropdown_applies_and_persists_it() {
        let config_home = temp_config_home("theme");
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| shell.config_home = config_home.clone());
        runtime.frame(0.0);
        open_dropdown(&mut runtime, "theme-menu-trigger");
        click(&mut runtime, "option2");
        runtime.frame(0.0);
        runtime.frame(0.0);
        assert_eq!(runtime.state.settings.theme, ThemeMode::Dark);
        assert_eq!(Settings::load(&config_home).theme, ThemeMode::Dark, "the choice is saved");
        assert!(runtime.state.open_menu.is_none(), "picking closes the menu");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn picking_from_the_copy_dropdown_updates_the_snapshot_and_the_file() {
        let config_home = temp_config_home("copy-format");
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| shell.config_home = config_home.clone());
        runtime.frame(0.0);
        open_dropdown(&mut runtime, "copy-menu-trigger");
        click(&mut runtime, "option2");
        runtime.frame(0.0);
        runtime.frame(0.0);
        assert_eq!(runtime.state.settings.default_copy, CopyKind::Hsl);
        assert_eq!(Settings::load(&config_home).default_copy, CopyKind::Hsl);
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn escape_with_a_menu_open_dismisses_the_menu_not_the_window() {
        let mut runtime = shell_runtime();
        runtime.frame(0.0);
        open_dropdown(&mut runtime, "theme-menu-trigger");
        runtime.key(escape_event());
        runtime.frame(0.0);
        assert!(runtime.state.open_menu.is_none(), "Escape dismisses the menu");
        assert!(!runtime.state.done, "the window stays open");
    }

    #[test]
    fn the_launch_switch_writes_and_removes_the_autostart_entry() {
        let config_home = temp_config_home("launch");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        let mut runtime = Runtime::new(shell, view, DIALOG_SIZE, Env::new(true, 2.0));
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
        let mut shell = shell_with_config_home("unused");
        shell.config_home = blocker;
        let mut runtime = Runtime::new(shell, view, DIALOG_SIZE, Env::new(false, 2.0));
        runtime.frame(0.0);
        runtime.update(|shell, tx| shell_segment_action(shell, tx, SegmentAction::Theme(ThemeMode::Dark)));
        runtime.frame(0.0);
        assert_eq!(runtime.state.settings.theme, ThemeMode::Dark, "the theme applies in memory");
        assert!(runtime.state.settings_error.is_some(), "the failure is surfaced: {:?}", runtime.state.settings_error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_closes_the_window() {
        let mut runtime = Runtime::new(Shell::default(), view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let mut handled = false;
        runtime.update(|shell, tx| {
            handled = on_key(shell, &escape_event(), tx);
        });
        assert!(handled, "Escape is consumed");
        assert!(runtime.state.done, "Escape closes the window");
    }

    #[test]
    fn the_close_button_closes_the_window() {
        let mut runtime = Runtime::new(Shell::default(), view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "settings-close");
        assert!(runtime.state.done, "the header × closes the window");
    }

    #[test]
    fn a_click_on_the_backdrop_closes_the_narrow_window() {
        // Below the two-pane width the card centres at (50, 100) over a transparent
        // backdrop; a press outside it closes, as before.
        let mut runtime = Runtime::new(Shell::default(), view, (500.0, 600.0), Env::new(true, 2.0));
        runtime.frame(0.0);
        runtime.pointer_down(10.0, 10.0);
        runtime.pointer_up(10.0, 10.0);
        runtime.frame(0.0);
        assert!(runtime.state.done, "a press outside the card closes the window");
    }

    #[test]
    fn syncing_takes_the_panels_snapshot() {
        let mut runtime = Runtime::new(Shell::default(), view, DIALOG_SIZE, Env::new(true, 2.0));
        let pick: rune::Shortcut = "ctrl+alt+k".parse().unwrap();
        let panel: rune::Shortcut = "ctrl+alt+o".parse().unwrap();
        let saved = Settings {
            theme: ThemeMode::Light,
            default_copy: CopyKind::Rgb,
            launch_on_startup: true,
            shortcut: Some(pick.clone()),
            panel_shortcut: Some(panel.clone()),
        };
        runtime.update(|shell, tx| shell.sync_settings(tx, saved.clone(), None));
        assert_eq!(runtime.state.settings, saved);
        assert_eq!(runtime.state.shortcut(Action::Pick).recorder.shortcut(), Some(&pick));
        assert_eq!(runtime.state.shortcut(Action::Panel).recorder.shortcut(), Some(&panel));
    }

    #[test]
    fn the_wide_window_shows_the_sidebar_with_the_version_at_the_bottom() {
        let config_home = temp_config_home("sidebar");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        let mut runtime = Runtime::new(shell, view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let nav = rect(&runtime, "nav-general");
        let name = rect(&runtime, "app-name");
        let version = rect(&runtime, "version-label");
        assert!(name[1] > nav[1] + nav[3], "the app name sits below the navigation");
        assert!(version[1] > name[1] + name[3], "the version sits under the app name");
        assert!(version[1] + version[3] < DIALOG_SIZE.1, "the version is inside the window");
        runtime.update(|shell, tx| shell_segment_action(shell, tx, SegmentAction::Theme(ThemeMode::Dark)));
        runtime.frame(0.0);
        assert_eq!(runtime.state.settings.theme, ThemeMode::Dark, "the pane's controls still work");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    /// What the panel would push: the launch-on-startup value the test's fake panel holds.
    static PUSHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Stands in for the panel's update: the setting arrives on a poll, not on this window's
    /// input, as `AppHandle::update` delivers it live.
    fn poll_pushed_launch(shell: &mut Shell, _t: f64, tx: &mut Tx) -> bool {
        let on = PUSHED.load(std::sync::atomic::Ordering::SeqCst);
        if shell.settings.launch_on_startup == on {
            return false;
        }
        let mut settings = shell.settings.clone();
        settings.launch_on_startup = on;
        shell.sync_settings(tx, settings, None);
        true
    }

    #[test]
    fn a_push_from_the_panel_slides_the_knob() {
        let mut runtime = App::new(AppSpec::<Shell> {
            poll: Some(poll_pushed_launch),
            ..AppSpec::new("test", DIALOG_SIZE, Shell::default, view)
        })
        .headless_runtime(DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let [x0, ..] = rect(&runtime, "thumb");
        PUSHED.store(true, std::sync::atomic::Ordering::SeqCst);
        runtime.frame(0.0);
        runtime.frame(0.008);
        let [x1, ..] = rect(&runtime, "thumb");
        assert!(x1 > x0 && x1 < x0 + 10.0, "the pushed setting slides the knob: {x0} -> {x1}");
        PUSHED.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn the_launch_switch_is_a_round_knob_that_slides() {
        let config_home = temp_config_home("round-knob");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        let mut runtime = Runtime::new(shell, view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let [x0, _, w0, h0] = rect(&runtime, "thumb");
        assert_eq!((w0, h0), (14.0, 14.0), "the knob is a 14 point circle");
        click(&mut runtime, "launch-on-startup");
        runtime.frame(0.008);
        let [x1, ..] = rect(&runtime, "thumb");
        assert!(x1 > x0 && x1 < x0 + 10.0, "the knob slides rather than jumps: {x0} -> {x1}");
        for _ in 0..40 {
            runtime.frame(0.016);
        }
        let [x2, ..] = rect(&runtime, "thumb");
        assert!((x2 - (x0 + 10.0)).abs() < 0.5, "the knob lands at the track's far end: {x0} -> {x2}");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn switching_pages_lands_the_rows_in_the_same_place_without_animating() {
        let mut runtime = shell_runtime();
        runtime.frame(0.0);
        let appearance = rect(&runtime, "row-appearance");
        click(&mut runtime, "nav-shortcuts");
        runtime.frame(0.016);
        let early = rect(&runtime, "row-color-picker");
        for _ in 0..30 {
            runtime.frame(0.016);
        }
        let settled = rect(&runtime, "row-color-picker");
        assert_eq!(early[1], settled[1], "a page switch does not animate the row");
        let centre = |r: [f32; 4]| r[1] + r[3] / 2.0;
        assert!(
            (centre(early) - centre(appearance)).abs() < 0.5,
            "the row label sits on the same line on both pages: {:?} vs {:?}",
            centre(early),
            centre(appearance)
        );
    }

    #[test]
    fn the_sidebar_switches_to_the_shortcuts_page() {
        let mut runtime = shell_runtime();
        runtime.frame(0.0);
        click(&mut runtime, "nav-shortcuts");
        runtime.frame(0.0);
        assert_eq!(runtime.state.page, Page::Shortcuts);
        assert!(runtime.presented("shortcut-recorder").is_some(), "the recorder is on the page");
        click(&mut runtime, "nav-general");
        runtime.frame(0.0);
        assert_eq!(runtime.state.page, Page::General);
        assert!(runtime.presented("shortcut-recorder").is_none());
    }

    #[test]
    fn the_narrow_shortcuts_page_keeps_its_content_inside_the_card() {
        let mut runtime = Runtime::new(Shell::default(), view, (500.0, 440.0), Env::new(true, 2.0));
        runtime.frame(0.0);
        click(&mut runtime, "page-shortcuts");
        runtime.frame(0.0);
        assert_eq!(runtime.state.page, Page::Shortcuts);
        let [_, _, _, card_height] = rect(&runtime, "settings-dialog");
        let [_, card_y, ..] = rect(&runtime, "settings-dialog");
        let [_, footer_y, _, footer_height] = rect(&runtime, "settings-footer");
        assert!(
            footer_y + footer_height <= card_y + card_height,
            "the footer stays inside the card: footer ends at {}, card at {}",
            footer_y + footer_height,
            card_y + card_height
        );
    }

    #[test]
    fn the_shortcuts_page_has_a_recorder_for_each_shortcut() {
        let mut runtime = shell_runtime();
        runtime.frame(0.0);
        click(&mut runtime, "nav-shortcuts");
        runtime.frame(0.0);
        assert!(runtime.presented("shortcut-recorder").is_some(), "the pick recorder is drawn");
        assert!(runtime.presented("panel-shortcut-recorder").is_some(), "the panel recorder is drawn");
        assert!(runtime.presented("row-open-panel").is_some(), "the panel row is labelled");
    }

    #[test]
    fn recording_a_chord_asks_the_controller_and_marks_it_pending() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.attach_shortcuts(
                crate::shortcut::test_link(),
                crate::shortcut::Chords::new(
                    Some("ctrl+alt+c".parse().unwrap()),
                    Some("ctrl+alt+p".parse().unwrap()),
                ),
            )
        });
        runtime.update(|shell, tx| {
            let chord: rune::Shortcut = "ctrl+alt+k".parse().unwrap();
            assert!(shell_record_shortcut(shell, Action::Pick, Some(&chord), tx).is_ok());
        });
        assert!(runtime.state.shortcut(Action::Pick).pending);
        assert!(!runtime.state.shortcut(Action::Panel).pending);

        runtime.update(|shell, tx| {
            let chord: rune::Shortcut = "ctrl+alt+o".parse().unwrap();
            assert!(shell_record_shortcut(shell, Action::Panel, Some(&chord), tx).is_ok());
        });
        assert!(runtime.state.shortcut(Action::Panel).pending, "the panel recorder marks its own slot");
    }

    #[test]
    fn closing_marks_the_window_done() {
        let mut runtime = Runtime::new(Shell::default(), view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.update(|shell, tx| on_close(shell, tx));
        assert!(runtime.state.done, "on_close runs for every close route");
    }

    fn update_release() -> crate::update::Release {
        crate::update::Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: "## New\n- Faster".into() }
    }

    #[test]
    fn the_sidebar_footer_has_a_version_and_check_button_that_checks_manually() {
        let mut runtime = shell_runtime();
        runtime.frame(0.0);
        assert!(runtime.presented("version-label").is_some());
        click(&mut runtime, "update-check");
        runtime.frame(0.0);
        assert!(
            matches!(runtime.state.update_state, crate::update::UpdateState::Failed { manual: true, release: None, .. }),
            "without a worker it surfaces an error instead of hanging"
        );
    }

    #[test]
    fn an_available_update_shows_an_update_action_in_the_sidebar_footer() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::Available(update_release()));
        runtime.frame(0.0);
        let action = rect(&runtime, "update-available");
        let version = rect(&runtime, "version-label");
        assert!(action[1] >= version[1] + version[3], "the action sits under the version");
        click(&mut runtime, "update-available");
        runtime.frame(0.0);
        assert!(runtime.state.update_modal, "clicking Update opens the modal in the next task");
    }

    #[test]
    fn the_sidebar_shows_manual_check_outcomes_and_errors() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::UpToDate);
        runtime.frame(0.0);
        assert!(runtime.presented("update-status").is_some(), "Up to date is shown");
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Failed {
                message: "Could not check for updates.".into(),
                manual: true,
                release: None,
            }
        });
        runtime.frame(0.0);
        assert!(runtime.presented("update-status").is_some(), "manual failure is shown");
    }

    #[test]
    fn the_narrow_footer_keeps_update_controls_inside_the_card() {
        let mut runtime = Runtime::new(Shell::default(), view, (500.0, 440.0), Env::new(true, 2.0));
        runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::Available(update_release()));
        runtime.frame(0.0);
        let [_, card_y, _, card_h] = rect(&runtime, "settings-dialog");
        let [_, action_y, _, action_h] = rect(&runtime, "update-available");
        assert!(action_y + action_h <= card_y + card_h, "the action stays inside the card");
        click(&mut runtime, "update-available");
        runtime.frame(0.0);
        assert!(runtime.state.update_modal);
    }

    #[test]
    fn clicking_update_opens_the_modal_with_version_date_changelog_and_actions() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::Available(update_release()));
        runtime.frame(0.0);
        click(&mut runtime, "update-available");
        runtime.frame(0.0);
        assert!(runtime.state.update_modal);
        assert!(runtime.presented("update-modal").is_some());
        assert!(runtime.presented("update-version").is_some());
        assert!(runtime.presented("update-date").is_some());
        assert!(runtime.presented("update-notes-card").is_some());
        assert!(runtime.presented("update-install").is_some());
        assert!(runtime.presented("update-cancel").is_some());
        assert!(runtime.presented("update-close").is_some());
        assert!(runtime.presented("settings-window").is_none(), "the settings pane is swapped out");
    }

    #[test]
    fn cancelling_the_modal_returns_to_the_settings_panel() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Available(update_release());
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        click(&mut runtime, "update-cancel");
        runtime.frame(0.0);
        assert!(!runtime.state.update_modal);
        assert!(runtime.presented("settings-window").is_some());
        assert!(runtime.presented("update-modal").is_none());
    }

    #[test]
    fn update_now_without_a_worker_reports_an_error_instead_of_hanging() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Available(update_release());
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        click(&mut runtime, "update-install");
        runtime.frame(0.0);
        assert!(matches!(
            &runtime.state.update_state,
            crate::update::UpdateState::Failed { release: Some(_), manual: true, .. }
        ));
        assert!(runtime.presented("update-error").is_some());
    }

    #[test]
    fn an_installing_modal_shows_progress_instead_of_actions() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Downloading(update_release());
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        assert!(runtime.presented("update-progress").is_some());
        assert!(runtime.presented("update-install").is_none());
        assert!(runtime.presented("update-cancel").is_none());
        assert!(runtime.presented("update-close").is_none());
    }

    #[test]
    fn a_failed_install_shows_the_error_and_retry_actions_in_the_modal() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Failed {
                message: "The update download failed its checksum check.".into(),
                manual: true,
                release: Some(update_release()),
            };
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        assert!(runtime.presented("update-error").is_some());
        assert!(runtime.presented("update-install").is_some());
        assert!(runtime.presented("update-cancel").is_some());
    }

    #[test]
    fn escape_cancels_the_modal_to_settings_and_never_cancels_an_install() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Available(update_release());
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        runtime.key(escape_event());
        runtime.frame(0.0);
        assert!(!runtime.state.update_modal, "Escape returns to the settings panel");
        assert!(!runtime.state.done, "the window stays open");

        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Installing(update_release());
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        runtime.key(escape_event());
        runtime.frame(0.0);
        assert!(runtime.state.update_modal, "install cannot be cancelled by Escape");
        assert!(!runtime.state.done);
    }

    #[test]
    fn an_install_failure_after_closing_settings_survives_reopen() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Installing(update_release());
            shell.update_modal = true;
        });
        runtime.update(|shell, tx| on_close(shell, tx));
        assert!(runtime.state.update_modal, "the busy modal survives close");
        let generation = runtime.state.update_generation;
        runtime.update(|shell, _| shell.on_install_failed(generation, update_release(), "checksum mismatch".into()));
        assert!(matches!(runtime.state.update_state, crate::update::UpdateState::Failed { release: Some(_), manual: true, .. }));
        runtime.update(|shell, _| shell.start_update_check(false));
        assert!(
            matches!(runtime.state.update_state, crate::update::UpdateState::Failed { release: Some(_), .. }),
            "the automatic check on reopen must not replace the install failure"
        );
        assert!(runtime.state.update_modal, "the modal is still there for the reopened window");
    }

    #[test]
    fn escape_closes_settings_when_the_modal_has_no_release() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Idle;
            shell.update_modal = true;
        });
        runtime.frame(0.0);
        runtime.key(escape_event());
        runtime.frame(0.0);
        assert!(runtime.state.done, "no modal is drawn, so Escape closes the window");
    }

    #[test]
    fn closing_the_settings_window_while_idle_clears_the_modal_but_keeps_a_busy_install() {
        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Available(update_release());
            shell.update_modal = true;
        });
        runtime.update(|shell, tx| on_close(shell, tx));
        assert!(!runtime.state.update_modal);
        assert!(runtime.state.done);

        let mut runtime = shell_runtime();
        runtime.update(|shell, _| {
            shell.update_state = crate::update::UpdateState::Installing(update_release());
            shell.update_modal = true;
            shell.done = false;
        });
        runtime.update(|shell, tx| on_close(shell, tx));
        assert!(runtime.state.update_modal, "a running install stays in progress");
    }
}
