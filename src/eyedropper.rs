//! The full-screen picking overlay: a frozen screenshot, a crosshair, a magnifier and a live
//! hex readout. A click commits the pixel, Escape cancels.

use std::sync::Arc;

use rune::tok::type_;
use rune::{
    Color, Cx, El, ImageFilter, Key, KeyEvent, OverlayHandle, Pixels, PixelsWrap, SurfaceFit, Tx,
    col, el, row, text,
};

use crate::capture::Capture;
use crate::color::Rgb;
use crate::picker::Panel;

const LOUPE: f32 = 120.0;
const ZOOM: f32 = 10.0;

pub struct Eyedropper {
    pixels: Option<Pixels>,
    rgba: Arc<Vec<u8>>,
    image: (u32, u32),
    cursor: Option<(f32, f32)>,
    reassert_keys: bool,
    panel: OverlayHandle<Panel>,
    handle: Option<OverlayHandle<Eyedropper>>,
}

impl Eyedropper {
    pub fn new(panel: OverlayHandle<Panel>) -> Self {
        Self {
            pixels: None,
            rgba: Arc::new(Vec::new()),
            image: (0, 0),
            cursor: None,
            reassert_keys: false,
            panel,
            handle: None,
        }
    }

    pub fn set_handle(&mut self, handle: OverlayHandle<Eyedropper>) {
        self.handle = Some(handle);
    }

    pub fn begin(&mut self, capture: Capture, tx: &mut Tx) {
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
    }

    fn sample(&self, x: f32, y: f32, width: f32, height: f32) -> Option<Rgb> {
        sample_rgba(&self.rgba, self.image.0, self.image.1, x, y, width, height)
    }

    fn finish(&mut self, color: Option<Rgb>) {
        if let Some(handle) = &self.handle {
            handle.release_keys();
            handle.hide();
        }
        let panel = self.panel.clone();
        panel.update(move |panel, tx| panel.restore_pick(color, tx));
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
            eyedropper.finish(None);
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
        .absolute(loupe_x, loupe_y)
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

    let chip_x = (x + 20.0).min(width - 120.0).max(8.0);
    let chip_y = (y - 46.0).max(8.0);
    let chip = row()
        .absolute(chip_x, chip_y)
        .w(112.0)
        .h(26.0)
        .px(8.0)
        .gap(6.0)
        .radius(7.0)
        .center_y()
        .fill(Color::BLACK.alpha(0.72))
        .border(1.0, Color::WHITE.alpha(0.18))
        .child(el().size(12.0, 12.0).radius(3.0).fill(rgb.to_rune()))
        .child(text(rgb.hex()).font(type_::MONO_CAPTION).color(Color::WHITE));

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
        .child(loupe)
        .child(chip)
        .child(hint)
}

#[cfg(test)]
mod tests {
    use super::*;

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
