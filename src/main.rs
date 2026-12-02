//! Color Picker: a menubar color picker built with Rune.

#![forbid(unsafe_code)]

mod capture;
mod color;
mod eyedropper;
mod ipc;
mod picker;

use rune::{
    App, AppSpec, Cx, DisplayTarget, El, KeyPolicy, OverlayHandle, OverlayInput, OverlayOptions,
    OverlayPlacement, OverlaySpec, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx, el,
};

use crate::color::{Hsv, Rgb};
use crate::eyedropper::Eyedropper;
use crate::picker::{CopyKind, PANEL_SIZE, Panel};

/// The windowless host app: it owns the tray and the global shortcut, and the two overlays do
/// the visible work.
#[derive(Default)]
pub(crate) struct Shell {
    panel: Option<OverlayHandle<Panel>>,
}

fn shell_view(_: &Shell, _: &mut Cx<Shell>) -> El {
    el()
}

fn noop(_: &mut Panel) {}

fn copied_scene(panel: &mut Panel) {
    panel.copied = Some(CopyKind::Hex);
}

fn error_scene(panel: &mut Panel) {
    panel.notice = Some("Screen capture unavailable — install grim, spectacle, or import.".into());
}

fn is_headless() -> bool {
    std::env::args().any(|arg| {
        matches!(
            arg.as_str(),
            "--snap" | "--tree" | "--script" | "--list-scenes" | "--list-windows" | "--trace" | "--strip" | "--video" | "--html" | "--desktop"
        )
    })
}

fn open_shortcut(shell: &mut Shell, _tx: &mut Tx) {
    if let Some(panel) = &shell.panel {
        panel.update(|panel, tx| panel.toggle(tx));
    }
}

fn main() {
    rune::set_app_id("dev.mich.color-picker");
    if is_headless() {
        preview();
        return;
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
        scenes: &[("default", noop), ("copied", copied_scene), ("error", error_scene)],
        ..AppSpec::new("Color Picker", PANEL_SIZE, Panel::default, picker::view)
    };
    rune::run(spec);
}

fn run(command: Option<&'static str>) {
    let spec = AppSpec::<Shell> {
        ..AppSpec::new("Color Picker", (1.0, 1.0), Shell::default, shell_view)
    };
    let mut app = App::new(spec)
        .windowless()
        .accessory()
        .keep_running()
        .global_shortcut_named("ctrl+alt+c", "open-color-picker", "Open the color picker", open_shortcut);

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
            .on_focus(picker::on_focus)
            .poll(picker::poll),
        Panel::default(),
    );

    let eyedropper = app.overlay(
        OverlaySpec::new("eyedropper", (800.0, 600.0), eyedropper::view)
            .options(OverlayOptions {
                placement: Some(OverlayPlacement::FullScreen),
                display: DisplayTarget::Primary,
                input: OverlayInput::All,
                keys: KeyPolicy::None,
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

    let shell_panel = panel_overlay.clone();
    app.handle().update(move |shell, _| shell.panel = Some(shell_panel.clone()));

    let tray_app = app.handle();
    let tray_panel = panel_overlay.clone();
    let tray = Tray::new(
        TraySpec::new("dev.mich.color-picker", "Color Picker", tray_icon())
            .tooltip("Color Picker — open with the shortcut or this icon")
            .menu(tray_menu()),
        move |event| match event {
            TrayEvent::Activate { .. } => tray_panel.update(|panel, tx| panel.show(tx)),
            TrayEvent::Menu(id) => match id.as_str() {
                "open" => tray_panel.update(|panel, tx| panel.show(tx)),
                "pick" => tray_panel.update(|panel, _| panel.start_eyedropper()),
                "copy" => tray_panel.update(|panel, tx| panel.copy(CopyKind::Hex, tx)),
                "quit" => tray_app.quit(),
                _ => {}
            },
            _ => {}
        },
    );
    if let Err(err) = &tray {
        eprintln!("color-picker: tray unavailable: {err}");
    }

    ipc::serve(app.handle(), panel_overlay.clone());
    match command {
        Some("open") => panel_overlay.update(|panel, tx| panel.show(tx)),
        Some("pick") => panel_overlay.update(|panel, _| panel.start_eyedropper()),
        Some("toggle") => panel_overlay.update(|panel, tx| panel.toggle(tx)),
        _ => {}
    }

    app.run();
    drop(tray);
}

fn tray_menu() -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", "Open Color Picker"),
        TrayItem::action("pick", "Pick from Screen"),
        TrayItem::Separator,
        TrayItem::action("copy", "Copy Current Hex"),
        TrayItem::Separator,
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
