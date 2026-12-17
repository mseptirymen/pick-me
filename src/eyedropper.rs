//! The full-screen picking overlay: a frozen screenshot, a crosshair, a magnifier and a live
//! color readout in the default copy format. A click commits the pixel; Escape aborts the pick
//! and closes the picker.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::tok::type_;
use rune::{
    Color, Cx, El, ImageFilter, Key, KeyEvent, OverlayHandle, Pixels, PixelsWrap, SurfaceFit, Tx,
    col, el, row, text,
};

use crate::capture::Capture;
use crate::color::Rgb;
use crate::picker::{CopyKind, Panel};

const LOUPE: f32 = 120.0;
const ZOOM: f32 = 10.0;

pub struct Eyedropper {
    pixels: Option<Pixels>,
    rgba: Arc<Vec<u8>>,
    image: (u32, u32),
    cursor: Option<(f32, f32)>,
    reassert_keys: bool,
    panel: Option<OverlayHandle<Panel>>,
    handle: Option<OverlayHandle<Eyedropper>>,
    /// The panel's pick counter, shared at attach time. `None` only for an unwired preview,
    /// which has no pick to cancel and accepts any capture.
    pick_counter: Option<Arc<AtomicU64>>,
    /// The last committed pick, kept for tests and debugging.
    pub last_pick: Option<Rgb>,
    /// The format shown in the live color chip, following the panel's default copy format.
    default_copy: CopyKind,
}

impl Eyedropper {
    pub fn new(panel: OverlayHandle<Panel>) -> Self {
        Self { panel: Some(panel), ..Self::preview() }
    }

    /// A handle-free instance for the headless preview and tests.
    pub fn preview() -> Self {
        Self {
            pixels: None,
            rgba: Arc::new(Vec::new()),
            image: (0, 0),
            cursor: None,
            reassert_keys: false,
            panel: None,
            handle: None,
            pick_counter: None,
            last_pick: None,
            default_copy: CopyKind::Hex,
        }
    }

    pub fn set_handle(&mut self, handle: OverlayHandle<Eyedropper>) {
        self.handle = Some(handle);
    }

    pub fn share_pick_counter(&mut self, counter: Arc<AtomicU64>) {
        self.pick_counter = Some(counter);
    }

    /// Follow the panel's default copy format in the live color chip.
    pub fn set_default_copy(&mut self, kind: CopyKind) {
        self.default_copy = kind;
    }

    /// Show `capture` for the pick numbered `generation`. Returns `false` without showing
    /// anything when that pick was cancelled while the capture was running.
    pub fn begin(&mut self, capture: Capture, generation: u64, tx: &mut Tx) -> bool {
        if let Some(counter) = &self.pick_counter
            && counter.load(Ordering::SeqCst) != generation
        {
            return false;
        }
        self.pixels = Some(capture.pixels);
        self.rgba = capture.rgba;
        self.image = (capture.width, capture.height);
        self.cursor = None;
        if let Some(handle) = &self.handle {
            handle.show();
            handle.request_keys();
        }
        self.reassert_keys = true;
        tx.wake_after(std::time::Duration::from_millis(150));
        true
    }

    fn sample(&self, x: f32, y: f32, width: f32, height: f32) -> Option<Rgb> {
        sample_rgba(&self.rgba, self.image.0, self.image.1, x, y, width, height)
    }

    fn finish(&mut self, color: Option<Rgb>) {
        self.teardown(color);
        if let Some(panel) = &self.panel {
            let panel = panel.clone();
            panel.update(move |panel, tx| panel.restore_pick(color, tx));
        }
    }

    /// Quit picking without returning to the panel: Escape closes the picker entirely, so the
    /// panel stays hidden instead of reopening through `restore_pick`.
    pub fn abort(&mut self) {
        self.teardown(None);
        if let Some(panel) = &self.panel {
            let panel = panel.clone();
            panel.update(move |panel, _| panel.cancel_pick());
        }
    }

    fn teardown(&mut self, color: Option<Rgb>) {
        self.last_pick = color;
        if let Some(handle) = &self.handle {
            handle.release_keys();
            handle.hide();
        }
        self.pixels = None;
        self.rgba = Arc::new(Vec::new());
        self.image = (0, 0);
        self.cursor = None;
    }
}

/// The pixel under a point of the overlay, mapping the overlay's points onto the screenshot.
fn sample_rgba(rgba: &[u8], image_width: u32, image_height: u32, x: f32, y: f32, width: f32, height: f32) -> Option<Rgb> {
    if image_width == 0 || image_height == 0 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let ix = ((x / width) * image_width as f32).floor().clamp(0.0, (image_width - 1) as f32) as u32;
    let iy = ((y / height) * image_height as f32).floor().clamp(0.0, (image_height - 1) as f32) as u32;
    let index = ((iy * image_width + ix) * 4) as usize;
    let pixel = rgba.get(index..index + 4)?;
    Some(Rgb::new(pixel[0], pixel[1], pixel[2]))
}

pub fn on_key(eyedropper: &mut Eyedropper, event: &KeyEvent, _tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            eyedropper.abort();
            true
        }
        _ => false,
    }
}

pub fn poll(eyedropper: &mut Eyedropper, _time: f64, _tx: &mut Tx) -> bool {
    if eyedropper.reassert_keys {
        eyedropper.reassert_keys = false;
        if let Some(handle) = &eyedropper.handle {
            handle.request_keys();
        }
    }
    false
}

pub fn view(eyedropper: &Eyedropper, cx: &mut Cx<Eyedropper>) -> El {
    let width = cx.window_size().0;
    let height = cx.window_size().1;
    let Some(pixels) = &eyedropper.pixels else {
        return col().w_full().h_full().fill(Color::BLACK);
    };
    let (x, y) = eyedropper.cursor.unwrap_or((width * 0.5, height * 0.5));
    let rgb = eyedropper.sample(x, y, width, height).unwrap_or(Rgb::new(0, 0, 0));

    let screenshot = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .pixels_fit(pixels, SurfaceFit::Fill)
        .on_background_press_tx(|eyedropper: &mut Eyedropper, tx| {
            if let Some(point) = tx.press_point() {
                let rgb = eyedropper.sample(point.x, point.y, point.w, point.h);
                eyedropper.finish(rgb);
            }
        });

    let loupe_x = (if x + 24.0 + LOUPE <= width { x + 24.0 } else { x - 24.0 - LOUPE })
        .clamp(8.0, (width - LOUPE - 8.0).max(8.0));
    let loupe_y = (if y + 24.0 + LOUPE <= height { y + 24.0 } else { y - 24.0 - LOUPE })
        .clamp(8.0, (height - LOUPE - 8.0).max(8.0));
    let (image_width, image_height) = eyedropper.image;
    let ix = ((x / width) * image_width as f32).floor().clamp(0.0, image_width.max(1).saturating_sub(1) as f32);
    let iy = ((y / height) * image_height as f32).floor().clamp(0.0, image_height.max(1).saturating_sub(1) as f32);
    let crop_rect = [
        LOUPE * 0.5 - ix * ZOOM,
        LOUPE * 0.5 - iy * ZOOM,
        image_width as f32 * ZOOM,
        image_height as f32 * ZOOM,
    ];
    let loupe = el()
        .absolute(2.0, 2.0)
        .size(LOUPE, LOUPE)
        .clip_rounded(9.0)
        .pixels_wrap(pixels, crop_rect, PixelsWrap::Extend)
        .image_filter(ImageFilter::Nearest)
        .border(2.0, Color::WHITE.alpha(0.95))
        .shadow(5.0, 18.0, Color::BLACK.alpha(0.45))
        .child(
            el()
                .absolute(LOUPE * 0.5 - 5.0, LOUPE * 0.5 - 5.0)
                .size(10.0, 10.0)
                .border(1.0, Color::WHITE)
                .shadow(0.0, 2.0, Color::BLACK.alpha(0.8)),
        );

    // A dark outer ring around the loupe's white inner border: one of the two edges always
    // contrasts with the background, light or dark, so the preview box stays distinct.
    let loupe_frame = el()
        .key("loupe")
        .absolute(loupe_x - 2.0, loupe_y - 2.0)
        .size(LOUPE + 4.0, LOUPE + 4.0)
        .radius(11.0)
        .border(2.0, Color::BLACK.alpha(0.55))
        .child(loupe);

    let chip_width = match eyedropper.default_copy {
        CopyKind::Hex => 112.0,
        CopyKind::Rgb => 184.0,
        CopyKind::Hsl => 200.0,
    };
    let chip_x = (x + 20.0).min(width - chip_width - 8.0).max(8.0);
    let chip_y = (y - 46.0).max(8.0);
    let chip = row()
        .absolute(chip_x, chip_y)
        .w(chip_width)
        .h(26.0)
        .px(8.0)
        .gap(6.0)
        .radius(7.0)
        .center_y()
        .fill(Color::BLACK.alpha(0.72))
        .border(1.0, Color::WHITE.alpha(0.18))
        .child(el().size(12.0, 12.0).radius(3.0).fill(rgb.to_rune()))
        .child(
            text(eyedropper.default_copy.preview(rgb))
                .key("color-preview")
                .font(type_::MONO_CAPTION)
                .color(Color::WHITE),
        );

    let hint_width = 292.0;
    let hint = row()
        .absolute(((width - hint_width) * 0.5).max(8.0), (height - 46.0).max(8.0))
        .w(hint_width)
        .h(30.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .radius(15.0)
        .fill(Color::BLACK.alpha(0.62))
        .border(1.0, Color::WHITE.alpha(0.14))
        .child(text("Click to pick a color").font(type_::LABEL).color(Color::WHITE.alpha(0.92)))
        .child(el().grow(1.0))
        .child(
            row()
                .key("cancel")
                .role("button")
                .label("Cancel picking")
                .focusable(true)
                .h(22.0)
                .px(9.0)
                .radius(6.0)
                .center_y()
                .fill(Color::WHITE.alpha(0.1))
                .hover(Color::WHITE.alpha(0.18))
                .on_press_tx(|eyedropper: &mut Eyedropper, _| eyedropper.finish(None))
                .child(text("Cancel").font(type_::LABEL).color(Color::WHITE)),
        );

    let cross_shadow = Color::BLACK.alpha(0.35);
    let cross_ink = Color::WHITE.alpha(0.85);
    el()
        .key("screen")
        .w_full()
        .h_full()
        .on_pointer_move_local(|eyedropper: &mut Eyedropper, point, _| {
            eyedropper.cursor = Some((point.x, point.y));
        })
        .child(screenshot)
        .child(el().pin(Some(x - 1.0), Some(0.0), None, Some(0.0)).w(3.0).fill(cross_shadow))
        .child(el().pin(Some(0.0), Some(y - 1.0), Some(0.0), None).h(3.0).fill(cross_shadow))
        .child(el().pin(Some(x), Some(0.0), None, Some(0.0)).w(1.0).fill(cross_ink))
        .child(el().pin(Some(0.0), Some(y), Some(0.0), None).h(1.0).fill(cross_ink))
        .child(
            el()
                .absolute(x - 11.0, y - 11.0)
                .size(22.0, 22.0)
                .radius(11.0)
                .border(1.0, Color::WHITE.alpha(0.95))
                .shadow(0.0, 4.0, Color::BLACK.alpha(0.5)),
        )
        .child(loupe_frame)
        .child(chip)
        .child(hint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn preview_state() -> Eyedropper {
        let n = 100u32;
        let mut rgba = Vec::with_capacity((n * n * 4) as usize);
        for _y in 0..n {
            for x in 0..n {
                if x < n / 2 {
                    rgba.extend_from_slice(&[255, 0, 0, 255]);
                } else {
                    rgba.extend_from_slice(&[0, 0, 255, 255]);
                }
            }
        }
        let pixels = Pixels::new();
        pixels.set(n, n, rgba.clone());
        let mut eyedropper = Eyedropper::preview();
        eyedropper.pixels = Some(pixels);
        eyedropper.rgba = Arc::new(rgba);
        eyedropper.image = (n, n);
        eyedropper
    }

    #[test]
    fn the_live_chip_shows_the_default_copy_format() {
        let mut state = preview_state();
        state.cursor = Some((100.0, 300.0));
        let mut runtime = Runtime::new(state, view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        let preview = |runtime: &Runtime<Eyedropper>| {
            runtime
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some("color-preview"))
                .and_then(|element| element.text)
                .expect("the live color preview is drawn")
        };
        assert_eq!(preview(&runtime), "#FF0000", "hex shows by default");

        runtime.update(|eye, _| eye.set_default_copy(crate::picker::CopyKind::Rgb));
        runtime.frame(0.0);
        assert_eq!(preview(&runtime), "RGB (255, 0, 0)", "the chip follows RGB");

        runtime.update(|eye, _| eye.set_default_copy(crate::picker::CopyKind::Hsl));
        runtime.frame(0.0);
        assert_eq!(preview(&runtime), "HSL (0°, 100%, 50%)", "the chip follows HSL");
    }

    #[test]
    fn the_loupe_preview_is_framed_by_an_outer_ring() {
        let mut runtime =
            Runtime::new(preview_state(), view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        let rect = runtime.presented("loupe").expect("the framed loupe is drawn").0;
        // The cursor rests at the window centre (500, 350), so the 120px loupe sits at
        // (524, 374) and its 2px outer frame extends 2px beyond it on every side.
        assert_eq!(rect, [522.0, 372.0, LOUPE + 4.0, LOUPE + 4.0]);
    }

    fn escape_event() -> KeyEvent {
        KeyEvent { key: Key::Escape, mods: rune::Mods::default() }
    }

    #[test]
    fn aborting_drops_the_capture_without_a_pick() {
        let mut runtime =
            Runtime::new(preview_state(), view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        runtime.update(|eye, _| eye.abort());
        assert!(runtime.state.pixels.is_none(), "abort drops the capture");
        assert_eq!(runtime.state.last_pick, None, "abort picks nothing");
        assert_eq!(runtime.state.image, (0, 0), "abort releases the capture geometry");
    }

    #[test]
    fn escape_aborts_the_pick() {
        let mut runtime =
            Runtime::new(preview_state(), view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        let mut handled = false;
        runtime.update(|eye, tx| {
            handled = on_key(eye, &escape_event(), tx);
        });
        assert!(handled, "Escape is consumed");
        assert!(runtime.state.pixels.is_none(), "Escape drops the capture");
        assert_eq!(runtime.state.last_pick, None, "Escape picks nothing");
    }

    #[test]
    fn clicking_the_screenshot_sets_the_picked_colour() {
        let mut runtime = Runtime::new(preview_state(), view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        runtime.pointer_down(100.0, 300.0);
        runtime.pointer_up(100.0, 300.0);
        runtime.frame(0.0);
        assert_eq!(runtime.state.last_pick, Some(Rgb::new(255, 0, 0)));
        assert!(runtime.state.pixels.is_none(), "the capture is released");
    }

    #[test]
    fn the_cancel_button_drops_the_capture() {
        let mut runtime = Runtime::new(preview_state(), view, (1000.0, 700.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        let (x, y) = runtime.find("cancel").expect("cancel chip is drawn");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.0);
        assert_eq!(runtime.state.last_pick, None);
        assert!(runtime.state.pixels.is_none(), "the capture is released");
    }

    fn one_pixel_capture() -> Capture {
        let pixels = Pixels::new();
        pixels.set(1, 1, vec![255, 0, 0, 255]);
        Capture { pixels, rgba: Arc::new(vec![255, 0, 0, 255]), width: 1, height: 1 }
    }

    #[test]
    fn begin_rejects_a_capture_from_a_stale_generation() {
        use std::sync::atomic::AtomicU64;

        let mut eyedropper = Eyedropper::preview();
        eyedropper.share_pick_counter(Arc::new(AtomicU64::new(7)));
        let mut runtime = Runtime::new(eyedropper, view, (100.0, 100.0), Env::new(true, 1.0));
        runtime.update(|eye, tx| {
            eye.begin(one_pixel_capture(), 6, tx);
        });
        assert!(runtime.state.pixels.is_none(), "a cancelled pick's capture is dropped");
        runtime.update(|eye, tx| {
            eye.begin(one_pixel_capture(), 7, tx);
        });
        assert!(runtime.state.pixels.is_some(), "the current pick's capture is shown");
    }

    #[test]
    fn begin_without_a_shared_counter_still_shows() {
        let mut runtime =
            Runtime::new(Eyedropper::preview(), view, (100.0, 100.0), Env::new(true, 1.0));
        runtime.update(|eye, tx| {
            eye.begin(one_pixel_capture(), 99, tx);
        });
        assert!(runtime.state.pixels.is_some(), "an unwired preview accepts its capture");
    }

    fn image() -> Vec<u8> {
        vec![
            1, 0, 0, 255, 2, 0, 0, 255, //
            3, 0, 0, 255, 4, 0, 0, 255, //
        ]
    }

    #[test]
    fn samples_the_pixel_under_the_point() {
        assert_eq!(sample_rgba(&image(), 2, 2, 0.1, 0.1, 10.0, 10.0), Some(Rgb::new(1, 0, 0)));
        assert_eq!(sample_rgba(&image(), 2, 2, 9.9, 9.9, 10.0, 10.0), Some(Rgb::new(4, 0, 0)));
        assert_eq!(sample_rgba(&image(), 2, 2, 5.0, 5.0, 10.0, 10.0), Some(Rgb::new(4, 0, 0)));
    }

    #[test]
    fn clamps_points_outside_the_image() {
        assert_eq!(sample_rgba(&image(), 2, 2, -50.0, -50.0, 10.0, 10.0), Some(Rgb::new(1, 0, 0)));
        assert_eq!(sample_rgba(&image(), 2, 2, 500.0, 500.0, 10.0, 10.0), Some(Rgb::new(4, 0, 0)));
    }

    #[test]
    fn refuses_empty_captures() {
        assert_eq!(sample_rgba(&[], 0, 0, 1.0, 1.0, 10.0, 10.0), None);
    }
}
