//! The settings window: the app's primary window, opened on demand over the undimmed
//! desktop while the picker is hidden (the pattern Hex uses for its settings window).
//!
//! The panel stays the source of truth for the settings — every choice here is forwarded
//! to it (which persists it and pushes the result back) — so closing the window by any
//! route never loses a change, and the tray and the pick copy always see the same values.

use rune::tok::{self, type_};
use rune::{
    Color, Cx, El, Icon, Key, KeyEvent, PopupEntry, PopupMenu, PopupMenuRequest, Tx, col, el, icon,
    row, spacer, text,
};

use crate::Shell;
use crate::picker::{CopyKind, apply_launch_on_startup, persist_settings};
use crate::settings::{Settings, ThemeMode};

/// The settings window's size: a sidebar plus the General pane.
pub const DIALOG_SIZE: (f32, f32) = (648.0, 284.0);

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

static CHEVRON_DOWN_ICON: Icon = Icon {
    name: "settings-chevron-down",
    view: 24.0,
    body: r#"<path d="m6 9 6 6 6-6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static CHECK_ICON: Icon = Icon {
    name: "settings-check",
    view: 24.0,
    body: r#"<path d="M20 6 9 17l-5-5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static CLOSE_ICON: Icon = Icon {
    name: "settings-close",
    view: 24.0,
    body: r#"<path d="M18 6 6 18M6 6l12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

/// A choice made in a segmented control, dispatched to whichever state hosts the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SegmentAction {
    Theme(ThemeMode),
    DefaultCopy(CopyKind),
}

impl Shell {
    /// Take the panel's current settings as the window's snapshot (sent on open and after
    /// every change the panel persists).
    pub(crate) fn sync_settings(&mut self, settings: Settings, settings_error: Option<String>) {
        self.settings = settings;
        self.settings_error = settings_error;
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

/// Deliver a dropdown request: the window draws it from `open_menu`.
pub fn shell_on_popup_menu(shell: &mut Shell, request: PopupMenuRequest, _tx: &mut Tx) {
    shell.open_menu = Some(request);
}

fn shell_resolve_menu(shell: &mut Shell, tx: &mut Tx, id: Option<&str>) {
    shell.open_menu = None;
    tx.resolve_popup_menu(id);
}

fn shell_menu_picked(shell: &mut Shell, tx: &mut Tx, action: Option<SegmentAction>) {
    shell.open_menu = None;
    if let Some(action) = action {
        shell_segment_action(shell, tx, action);
    }
}

pub fn on_key(shell: &mut Shell, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            if shell.open_menu.is_some() {
                shell_resolve_menu(shell, tx, None);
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
    shell.done = true;
    if let Some(panel) = &shell.panel {
        let panel = panel.clone();
        panel.update(|panel, tx| panel.show(tx));
    }
}

pub fn view(shell: &Shell, cx: &mut Cx<Shell>) -> El {
    let dark = shell.settings.theme.is_dark(cx.system_dark());
    root(
        cx,
        tok::theme(dark),
        dark,
        shell.settings,
        &shell.settings_error,
        shell.open_menu.as_ref(),
        shell_resolve_menu,
        shell_menu_picked,
        shell_toggle_launch,
        shell_close,
    )
}

/// The launch-on-startup switch: a sliding knob on an accent track when on.
fn startup_switch<S: 'static>(theme: tok::Theme, dark: bool, on: bool, toggle: fn(&mut S, &mut Tx)) -> El {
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

/// A settings row's leading block: a muted icon beside the title and, in the narrow
/// layout only, its description.
fn setting_row(glyph: &'static Icon, title: &str, desc: Option<&str>, theme: tok::Theme) -> El {
    let label = match desc {
        Some(desc) => col()
            .gap(1.0)
            .child(text(title.to_owned()).font(type_::BODY).color(theme.text))
            .child(text(desc.to_owned()).font(type_::LABEL).color(theme.text_secondary)),
        None => text(title.to_owned()).font(type_::BODY).color(theme.text),
    };
    row()
        .gap(10.0)
        .center_y()
        .child(icon(glyph, 15.0).color(theme.text_secondary))
        .child(label)
}

/// Which dropdown is open, for mapping a picked id back to an action.
#[derive(Clone, Copy)]
enum MenuKind {
    Theme,
    Copy,
}

fn action_for(kind: MenuKind, id: &str) -> Option<SegmentAction> {
    match kind {
        MenuKind::Theme => ThemeMode::from_key(id).map(SegmentAction::Theme),
        MenuKind::Copy => CopyKind::from_key(id).map(SegmentAction::DefaultCopy),
    }
}

/// A value-and-chevron dropdown button. The menu itself is drawn by `menu_view` from the
/// request Rune's fallback delivers; a pick lands in `picked` via the popup callback.
fn dropdown<S: 'static>(
    theme: tok::Theme,
    key: &'static str,
    label: String,
    value: &'static str,
    options: Vec<(String, String)>,
    selected: String,
    kind: MenuKind,
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    full: bool,
) -> El {
    let mut trigger = row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(if full { 34.0 } else { 30.0 })
        .gap(4.0)
        .center_y()
        .hover(theme.hover)
        .on_press_tx(move |_state: &mut S, tx: &mut Tx| {
            let menu = PopupMenu::picker(options.clone(), &selected);
            tx.popup_menu(menu, key, move |state: &mut S, picked_id: Option<&str>, tx: &mut Tx| {
                let action = picked_id.and_then(|id| action_for(kind, id));
                picked(state, tx, action);
            });
        })
        .child(text(value.to_owned()).font(type_::BODY).color(theme.text));
    if full {
        trigger = trigger
            .w_full()
            .px(12.0)
            .radius(8.0)
            .fill(theme.bg)
            .border(1.0, theme.card_border)
            .child(spacer());
    } else {
        trigger = trigger.px(10.0).radius(7.0);
    }
    trigger.child(icon(&CHEVRON_DOWN_ICON, 14.0).color(theme.text_secondary))
}

fn appearance_dropdown<S: 'static>(
    theme: tok::Theme,
    settings: Settings,
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    full: bool,
) -> El {
    let options = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
        .iter()
        .map(|mode| (mode.key().to_owned(), mode.label().to_owned()))
        .collect();
    dropdown(
        theme,
        "theme-menu",
        format!("Appearance: {}", settings.theme.label()),
        settings.theme.label(),
        options,
        settings.theme.key().to_owned(),
        MenuKind::Theme,
        picked,
        full,
    )
}

fn copy_dropdown<S: 'static>(
    theme: tok::Theme,
    settings: Settings,
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    full: bool,
) -> El {
    let options = [CopyKind::Hex, CopyKind::Rgb, CopyKind::Hsl]
        .iter()
        .map(|kind| (kind.key().to_owned(), kind.label().to_owned()))
        .collect();
    dropdown(
        theme,
        "copy-menu",
        format!("Default copy format: {}", settings.default_copy.label()),
        settings.default_copy.label(),
        options,
        settings.default_copy.key().to_owned(),
        MenuKind::Copy,
        picked,
        full,
    )
}

/// The open dropdown's menu card, placed under its anchor (flipped above when the window
/// runs out of room below).
fn menu_view<S: 'static>(
    theme: tok::Theme,
    req: &PopupMenuRequest,
    window_width: f32,
    window_height: f32,
    resolve: fn(&mut S, &mut Tx, Option<&str>),
) -> El {
    let mut items: Vec<El> = Vec::new();
    let mut height = 8.0f32;
    for entry in req.menu().entries() {
        match entry {
            PopupEntry::Item(item) => {
                height += 32.0;
                let id = item.id().to_owned();
                let checked = item.is_checked();
                items.push(
                    row()
                        .key(format!("menu-{id}"))
                        .role("menuitem")
                        .checked(checked)
                        .label(item.title().to_owned())
                        .focusable(true)
                        .h(32.0)
                        .px(10.0)
                        .gap(8.0)
                        .radius(6.0)
                        .center_y()
                        .hover(theme.hover)
                        .on_press_tx(move |state: &mut S, tx: &mut Tx| resolve(state, tx, Some(&id)))
                        .child(
                            el()
                                .w(16.0)
                                .h(16.0)
                                .center()
                                .child(if checked { icon(&CHECK_ICON, 14.0).color(theme.text) } else { el() }),
                        )
                        .child(text(item.title().to_owned()).font(type_::BODY).color(theme.text)),
                );
            }
            PopupEntry::Separator => {
                height += 9.0;
                items.push(row().h(9.0).px(10.0).center_y().child(el().h(1.0).grow(1.0).fill(theme.separator)));
            }
            PopupEntry::Submenu { .. } | _ => {}
        }
    }
    if items.len() > 1 {
        height += 2.0 * (items.len() - 1) as f32;
    }

    let menu_width = req.min_width().max(168.0).min((window_width - 16.0).max(168.0));
    let (anchor_x, anchor_y, _anchor_w, anchor_h) = match req.anchor_rect() {
        Some(rect) => (rect[0], rect[1], rect[2], rect[3]),
        None => (req.point().x, req.point().y, 0.0, 0.0),
    };
    let mut y = anchor_y + anchor_h + 4.0;
    if y + height > window_height - 8.0 {
        y = (anchor_y - height - 4.0).max(8.0);
    }
    let x = anchor_x.clamp(8.0, (window_width - menu_width - 8.0).max(8.0));

    let mut card = col()
        .key("settings-menu")
        .w(menu_width)
        .padding(4.0)
        .gap(2.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(theme.card)
        .border(1.0, theme.card_border)
        .shadow(10.0, 36.0, Color::BLACK.alpha(0.45))
        .on_background_press_tx(swallow::<S>);
    for item in items {
        card = card.child(item);
    }
    card.absolute(x, y)
}

/// A wide-layout row: icon and label at the left, the control docked at the right.
fn wide_row(glyph: &'static Icon, title: &str, theme: tok::Theme, control: El) -> El {
    row()
        .py(13.0)
        .center_y()
        .child(setting_row(glyph, title, None, theme))
        .child(spacer())
        .child(control)
}

/// A hairline between rows, spanning the pane's content width.
fn hairline(theme: tok::Theme) -> El {
    el().h(1.0).w_full().fill(theme.separator)
}

/// The grouped card of icon-led rows. Every control applies and saves immediately.
/// Icon-led rows separated by hairlines, sitting directly on the pane. Wide: label
/// left, dropdown right, no descriptions. Narrow: title and description with the
/// dropdown stacked full-width beneath.
fn settings_group<S: 'static>(
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    toggle: fn(&mut S, &mut Tx),
    wide: bool,
) -> El {
    let group = col().w_full();
    if wide {
        group
            .child(wide_row(&APPEARANCE_ICON, "Appearance", theme, appearance_dropdown(theme, settings, picked, false)))
            .child(hairline(theme))
            .child(wide_row(&POWER_ICON, "Launch on startup", theme, startup_switch(theme, dark, settings.launch_on_startup, toggle)))
            .child(hairline(theme))
            .child(wide_row(&COPY_ICON, "Default copy format", theme, copy_dropdown(theme, settings, picked, false)))
    } else {
        group
            .child(
                col()
                    .pt(14.0)
                    .pb(10.0)
                    .child(setting_row(&APPEARANCE_ICON, "Appearance", Some("Light, dark, or your system"), theme)),
            )
            .child(row().pb(14.0).child(appearance_dropdown(theme, settings, picked, true)))
            .child(hairline(theme))
            .child(
                row()
                    .py(14.0)
                    .center_y()
                    .child(setting_row(&POWER_ICON, "Launch on startup", Some("Start Pick Me when you log in"), theme))
                    .child(spacer())
                    .child(startup_switch(theme, dark, settings.launch_on_startup, toggle)),
            )
            .child(hairline(theme))
            .child(
                col()
                    .pt(14.0)
                    .pb(10.0)
                    .child(setting_row(&COPY_ICON, "Default copy format", Some("For a pick or the copy shortcut"), theme)),
            )
            .child(row().pb(14.0).child(copy_dropdown(theme, settings, picked, true)))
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
        )
}

/// The window footer: a save error at the left when there is one (and, in the narrow
/// layout, the version). Closing is the header's × or Escape — no Done button.
fn dialog_footer(theme: tok::Theme, settings_error: &Option<String>, show_version: bool) -> El {
    match settings_error {
        Some(error) => row().child(
            text(error.clone())
                .font(type_::LABEL)
                .color(rune::oklch(0.68, 0.2, 25.0))
                .wrap()
                .grow(1.0),
        ),
        None if show_version => row().child(
            text(format!("Pick Me {}", env!("CARGO_PKG_VERSION")))
                .font(type_::LABEL)
                .color(theme.text_secondary.alpha(0.8))
                .grow(1.0),
        ),
        None => el(),
    }
}

/// The navigation sidebar: the General page (the only one for now), with the app version
/// pinned at the bottom.
fn sidebar(theme: tok::Theme) -> El {
    col()
        .key("settings-sidebar")
        .w(SIDEBAR_WIDTH)
        .h_full()
        .fill(theme.bg)
        .padding(12.0)
        .gap(4.0)
        .child(
            row()
                .key("nav-general")
                .h(34.0)
                .px(10.0)
                .gap(8.0)
                .radius(8.0)
                .fill(theme.control_track)
                .center_y()
                .child(icon(&SLIDERS_ICON, 15.0).color(theme.text))
                .child(text("General").font(type_::BODY).color(theme.text)),
        )
        .child(spacer())
        .child(
            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                .key("version-label")
                .font(type_::LABEL)
                .color(theme.text_secondary.alpha(0.8)),
        )
}

/// The wide layout: sidebar at the left, the General pane at the right.
fn two_pane<S: 'static>(
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    settings_error: &Option<String>,
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    toggle: fn(&mut S, &mut Tx),
    close: fn(&mut S, &mut Tx),
) -> El {
    row()
        .key("settings-window")
        .w_full()
        .h_full()
        .fill(theme.card)
        .child(sidebar(theme))
        .child(el().w(1.0).h_full().fill(theme.separator))
        .child(
            col()
                .grow(1.0)
                .h_full()
                .padding(20.0)
                .gap(16.0)
                .child(dialog_header(theme, "General", close))
                .child(el().h(1.0).w_full().fill(theme.separator))
                .child(settings_group(theme, dark, settings, picked, toggle, true))
                .child(dialog_footer(theme, settings_error, false)),
        )
        .on_background_press_tx(swallow::<S>)
}

/// The narrow layout: one centered card over a transparent backdrop, as any window too
/// small for the sidebar (or the headless preview) shows it.
fn centered<S: 'static>(
    cx: &mut Cx<S>,
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    settings_error: &Option<String>,
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    toggle: fn(&mut S, &mut Tx),
    close: fn(&mut S, &mut Tx),
) -> El {
    let (window_width, window_height) = cx.window_size();
    let card_width = DIALOG_SIZE.0.min(window_width).min(400.0);
    let card_height = 384.0f32.min(window_height);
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
        .child(dialog_header(theme, "Settings", close))
        .child(settings_group(theme, dark, settings, picked, toggle, false))
        .child(dialog_footer(theme, settings_error, true))
        .on_background_press_tx(swallow::<S>);

    el()
        .key("settings-scrim")
        .w_full()
        .h_full()
        .on_background_press_tx(move |state: &mut S, tx| close(state, tx))
        .child(card.absolute(x, y))
}

/// The window content: two panes when there is room, one card when there is not. Generic
/// over the host state so the headless preview can render the same window from the panel.
pub(crate) fn root<S: 'static>(
    cx: &mut Cx<S>,
    theme: tok::Theme,
    dark: bool,
    settings: Settings,
    settings_error: &Option<String>,
    open_menu: Option<&PopupMenuRequest>,
    resolve: fn(&mut S, &mut Tx, Option<&str>),
    picked: fn(&mut S, &mut Tx, Option<SegmentAction>),
    toggle: fn(&mut S, &mut Tx),
    close: fn(&mut S, &mut Tx),
) -> El {
    let (window_width, window_height) = cx.window_size();
    let base = if window_width >= TWO_PANE_WIDTH {
        two_pane(theme, dark, settings, settings_error, picked, toggle, close)
    } else {
        centered(cx, theme, dark, settings, settings_error, picked, toggle, close)
    };
    match open_menu {
        Some(request) => el()
            .w_full()
            .h_full()
            .child(base)
            .child(menu_view(theme, request, window_width, window_height, resolve)),
        None => base,
    }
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

    /// A runtime through a real App, so dropdown requests deliver to `on_popup_menu` as
    /// they do live on Linux.
    fn shell_runtime() -> Runtime<Shell> {
        App::new(AppSpec::<Shell> {
            on_key: Some(on_key),
            ..AppSpec::new("test", DIALOG_SIZE, Shell::default, view)
        })
        .on_popup_menu(shell_on_popup_menu)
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
        open_dropdown(&mut runtime, "theme-menu");
        click(&mut runtime, "menu-dark");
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
        open_dropdown(&mut runtime, "copy-menu");
        click(&mut runtime, "menu-hsl");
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
        open_dropdown(&mut runtime, "theme-menu");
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
        let saved = Settings { theme: ThemeMode::Light, default_copy: CopyKind::Rgb, launch_on_startup: true };
        runtime.update(|shell, _tx| shell.sync_settings(saved, None));
        assert_eq!(runtime.state.settings, saved);
    }

    #[test]
    fn the_wide_window_shows_the_sidebar_with_the_version_at_the_bottom() {
        let config_home = temp_config_home("sidebar");
        let mut shell = Shell::default();
        shell.config_home = config_home.clone();
        let mut runtime = Runtime::new(shell, view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.frame(0.0);
        let nav = rect(&runtime, "nav-general");
        let version = rect(&runtime, "version-label");
        assert!(version[1] > nav[1] + nav[3], "the version sits below the navigation");
        assert!(version[1] + version[3] < DIALOG_SIZE.1, "the version is inside the window");
        runtime.update(|shell, tx| shell_segment_action(shell, tx, SegmentAction::Theme(ThemeMode::Dark)));
        runtime.frame(0.0);
        assert_eq!(runtime.state.settings.theme, ThemeMode::Dark, "the pane's controls still work");
        let _ = std::fs::remove_dir_all(&config_home);
    }

    #[test]
    fn closing_marks_the_window_done() {
        let mut runtime = Runtime::new(Shell::default(), view, DIALOG_SIZE, Env::new(true, 2.0));
        runtime.update(|shell, tx| on_close(shell, tx));
        assert!(runtime.state.done, "on_close runs for every close route");
    }
}
