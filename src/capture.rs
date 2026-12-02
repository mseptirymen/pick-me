//! Capturing the primary display to RGBA for the screen eyedropper.
//!
//! Rune has no screen-capture API, so each platform shells out to the tool that already exists
//! there and the resulting PNG is decoded in-process. Nothing here touches a global mouse hook:
//! the overlay does the pointing, and this module only freezes one frame.

use std::sync::Arc;

use rune::{Display, Pixels};

/// A captured display, ready to draw and to sample.
pub struct Capture {
    pub pixels: Pixels,
    pub rgba: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub enum CaptureError {
    NoDisplay,
    Unavailable(String),
    Decode(String),
}

impl CaptureError {
    /// A short line the panel can show under its button.
    pub fn message(&self) -> String {
        match self {
            Self::NoDisplay => "No display to capture.".into(),
            Self::Unavailable(_) => {
                "Screen capture unavailable — install grim (Wayland), spectacle (KDE), or ImageMagick import (X11).".into()
            }
            Self::Decode(_) => "Could not read the captured screen.".into(),
        }
    }
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDisplay => f.write_str("no display found"),
            Self::Unavailable(detail) => write!(f, "screen capture unavailable: {detail}"),
            Self::Decode(detail) => write!(f, "could not decode the capture: {detail}"),
        }
    }
}

/// Geometry of the display to capture, in a form that can cross to the capture thread.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: Option<String>,
    /// `[x, y, width, height]` in the platform's native display space.
    pub bounds: [f64; 4],
    pub scale: f64,
}

impl Target {
    /// The primary display. Call on the UI thread: `rune::displays()` needs a window or the
    /// last display list the event loop read.
    pub fn primary() -> Option<Self> {
        let displays = rune::displays();
        let display: &Display = displays.iter().find(|d| d.primary).or_else(|| displays.first())?;
        let bounds = display.native_bounds();
        Some(Self { name: display.name.clone(), bounds, scale: display.scale })
    }
}

/// Capture the display described by `target`.
pub fn capture(target: &Target) -> Result<Capture, CaptureError> {
    let (width, height, rgba) = platform_capture(target)?;
    let expected = width as usize * height as usize * 4;
    if rgba.len() != expected {
        return Err(CaptureError::Decode(format!("expected {expected} bytes, got {}", rgba.len())));
    }
    let pixels = Pixels::new();
    pixels.set(width, height, rgba.clone());
    Ok(Capture { pixels, rgba: Arc::new(rgba), width, height })
}

fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), CaptureError> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| CaptureError::Decode(e.to_string()))?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok((width, height, rgba.into_raw()))
}

fn run(program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{program} failed ({}): {}", output.status, stderr.trim()));
    }
    Ok(output.stdout)
}

fn temp_png(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("color-picker-{tag}-{}-{nanos}.png", std::process::id()))
}

fn read_and_remove(path: &std::path::Path) -> Result<Vec<u8>, CaptureError> {
    let bytes = std::fs::read(path).map_err(|e| CaptureError::Unavailable(format!("read capture: {e}")))?;
    let _ = std::fs::remove_file(path);
    Ok(bytes)
}

/// Crop `rgba` to `rect` (`x, y, width, height`, in image pixels), clamped to the image.
fn crop(width: u32, height: u32, rgba: Vec<u8>, rect: (f64, f64, f64, f64)) -> (u32, u32, Vec<u8>) {
    let x = rect.0.floor().max(0.0) as u32;
    let y = rect.1.floor().max(0.0) as u32;
    if x == 0 && y == 0 && rect.2.ceil() as u32 >= width && rect.3.ceil() as u32 >= height {
        return (width, height, rgba);
    }
    let w = (rect.2.round().max(1.0) as u32).min(width.saturating_sub(x));
    let h = (rect.3.round().max(1.0) as u32).min(height.saturating_sub(y));
    if w == 0 || h == 0 {
        return (width, height, rgba);
    }
    if x == 0 && y == 0 && w == width && h == height {
        return (width, height, rgba);
    }
    let row_bytes = (w * 4) as usize;
    let mut out = Vec::with_capacity(row_bytes * h as usize);
    for row in y..y + h {
        let start = ((row * width + x) * 4) as usize;
        out.extend_from_slice(&rgba[start..start + row_bytes]);
    }
    (w, h, out)
}

#[cfg(target_os = "linux")]
fn platform_capture(target: &Target) -> Result<(u32, u32, Vec<u8>), CaptureError> {
    let mut problems = Vec::new();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let physical_rect = (
        target.bounds[0] * target.scale,
        target.bounds[1] * target.scale,
        target.bounds[2] * target.scale,
        target.bounds[3] * target.scale,
    );

    if wayland {
        // wlroots compositors: grim can grab just the output we want.
        if let Some(name) = target.name.as_deref() {
            match run("grim", &["-t", "png", "-o", name, "-"]) {
                Ok(bytes) => match decode_png(&bytes) {
                    Ok(pixels) => return Ok(pixels),
                    Err(err) => problems.push(err.to_string()),
                },
                Err(err) => problems.push(err),
            }
        }
        // Otherwise grab the whole desktop and cut out this display.
        match run("grim", &["-t", "png", "-"]) {
            Ok(bytes) => match decode_png(&bytes) {
                Ok((w, h, rgba)) => return Ok(crop(w, h, rgba, physical_rect)),
                Err(err) => problems.push(err.to_string()),
            },
            Err(err) => problems.push(err),
        }
        // KDE's spectacle is the usual fallback on Plasma Wayland.
        let path = temp_png("spectacle");
        let path_string = path.to_string_lossy().into_owned();
        match run("spectacle", &["-b", "-n", "-f", "-o", &path_string]) {
            Ok(_) => match read_and_remove(&path) {
                Ok(bytes) => match decode_png(&bytes) {
                    Ok((w, h, rgba)) => return Ok(crop(w, h, rgba, physical_rect)),
                    Err(err) => problems.push(err.to_string()),
                },
                Err(err) => problems.push(err.to_string()),
            },
            Err(err) => problems.push(err),
        }
    }

    // X11, including XWayland sessions.
    match run("import", &["-window", "root", "png:-"]) {
        Ok(bytes) => match decode_png(&bytes) {
            Ok((w, h, rgba)) => {
                let rect = (target.bounds[0], target.bounds[1], target.bounds[2], target.bounds[3]);
                return Ok(crop(w, h, rgba, rect));
            }
            Err(err) => problems.push(err.to_string()),
        },
        Err(err) => problems.push(err),
    }

    Err(CaptureError::Unavailable(problems.join("; ")))
}

#[cfg(target_os = "macos")]
fn platform_capture(target: &Target) -> Result<(u32, u32, Vec<u8>), CaptureError> {
    let rect = format!(
        "{:.0},{:.0},{:.0},{:.0}",
        target.bounds[0],
        target.bounds[1],
        target.bounds[2].max(1.0),
        target.bounds[3].max(1.0)
    );
    let path = temp_png("screencapture");
    let path_string = path.to_string_lossy().into_owned();
    run("screencapture", &["-x", "-t", "png", "-R", &rect, &path_string])
        .map_err(CaptureError::Unavailable)?;
    let bytes = read_and_remove(&path)?;
    decode_png(&bytes)
}

#[cfg(target_os = "windows")]
fn platform_capture(target: &Target) -> Result<(u32, u32, Vec<u8>), CaptureError> {
    let x = target.bounds[0].round() as i32;
    let y = target.bounds[1].round() as i32;
    let w = target.bounds[2].round().max(1.0) as i32;
    let h = target.bounds[3].round().max(1.0) as i32;
    let path = temp_png("capture");
    let path_string = path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Drawing; \
         $b = New-Object System.Drawing.Bitmap {w},{h}; \
         $g = [System.Drawing.Graphics]::FromImage($b); \
         $src = New-Object System.Drawing.Point {x},{y}; \
         $g.CopyFromScreen($src, [System.Drawing.Point]::Empty, $b.Size); \
         $b.Save('{path_string}', [System.Drawing.Imaging.ImageFormat]::Png); \
         $g.Dispose(); $b.Dispose()"
    );
    run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])
        .map_err(CaptureError::Unavailable)?;
    let bytes = read_and_remove(&path)?;
    decode_png(&bytes)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn platform_capture(_target: &Target) -> Result<(u32, u32, Vec<u8>), CaptureError> {
    Err(CaptureError::Unavailable("screen capture is not implemented on this platform".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_2x2() -> Vec<u8> {
        vec![
            1, 0, 0, 255, 2, 0, 0, 255, //
            3, 0, 0, 255, 4, 0, 0, 255,
        ]
    }

    #[test]
    fn a_full_rect_returns_the_image_untouched() {
        let (w, h, out) = crop(2, 2, image_2x2(), (0.0, 0.0, 2.0, 2.0));
        assert_eq!((w, h), (2, 2));
        assert_eq!(out, image_2x2());
    }

    #[test]
    fn cropping_keeps_the_requested_pixels() {
        let (w, h, out) = crop(2, 2, image_2x2(), (1.0, 0.0, 1.0, 2.0));
        assert_eq!((w, h), (1, 2));
        assert_eq!(out, vec![2, 0, 0, 255, 4, 0, 0, 255]);
    }

    #[test]
    fn out_of_bounds_crops_clamp_to_the_image() {
        let (w, h, out) = crop(2, 2, image_2x2(), (5.0, 5.0, 4.0, 4.0));
        assert_eq!((w, h), (2, 2));
        assert_eq!(out, image_2x2());
    }

    #[test]
    fn a_capture_is_drawable_and_sampleable() {
        let pixels = Pixels::new();
        pixels.set(1, 1, vec![10, 20, 30, 255]);
        let (w, h, rgba) = pixels.to_rgba().unwrap();
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![10, 20, 30, 255]);
    }
}
