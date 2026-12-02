//! Colour maths, parsing and the text formats the panel offers.

/// An 8-bit sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Hue in degrees `[0, 360)`, saturation and value in `[0, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Accepts `#rgb`, `rgb`, `#rrggbb` and `rrggbb`, in any case.
    pub fn parse(text: &str) -> Option<Self> {
        let s = text.trim();
        let s = s.strip_prefix('#').unwrap_or(s);
        if !s.is_ascii() || !s.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        match s.len() {
            3 => {
                let v: Vec<u8> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
                Some(Self::new(v[0] * 17, v[1] * 17, v[2] * 17))
            }
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::new(r, g, b))
            }
            _ => None,
        }
    }

    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn rgb_text(self) -> String {
        format!("{}, {}, {}", self.r, self.g, self.b)
    }

    pub fn hsl_text(self) -> String {
        let (h, s, l) = self.hsl();
        format!("{}°, {}%, {}%", h.round() as i32, s.round() as i32, l.round() as i32)
    }

    /// `(hue degrees, saturation percent, lightness percent)`.
    pub fn hsl(self) -> (f32, f32, f32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let d = max - min;
        if d <= f32::EPSILON {
            return (0.0, 0.0, l * 100.0);
        }
        let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        let h = if max == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h * 60.0, s * 100.0, l * 100.0)
    }

    pub fn hsv(self) -> Hsv {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == r {
            60.0 * (((g - b) / d).rem_euclid(6.0))
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Hsv { h, s: if max <= f32::EPSILON { 0.0 } else { d / max }, v: max }
    }

    pub fn to_rune(self) -> rune::Color {
        rune::Color { r: self.r as f32 / 255.0, g: self.g as f32 / 255.0, b: self.b as f32 / 255.0, a: 1.0 }
    }
}

impl Hsv {
    /// A saturated, fully lit colour for a hue, used to paint the SV square.
    pub fn pure(h: f32) -> Self {
        Self { h, s: 1.0, v: 1.0 }
    }

    pub fn to_rgb(self) -> Rgb {
        let h = self.h.rem_euclid(360.0) / 60.0;
        let s = self.s.clamp(0.0, 1.0);
        let v = self.v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
        let m = v - c;
        let (rf, gf, bf) = match h.floor() as i32 % 6 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let byte = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Rgb::new(byte(rf), byte(gf), byte(bf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_short_and_long_hex_with_or_without_a_hash() {
        assert_eq!(Rgb::parse("#4F8DF7"), Some(Rgb::new(79, 141, 247)));
        assert_eq!(Rgb::parse("4f8df7"), Some(Rgb::new(79, 141, 247)));
        assert_eq!(Rgb::parse("f00"), Some(Rgb::new(255, 0, 0)));
        assert_eq!(Rgb::parse("  #0f0 "), Some(Rgb::new(0, 255, 0)));
    }

    #[test]
    fn rejects_malformed_hex() {
        for bad in ["", "#", "#12", "#12345", "#1234567", "#gggggg", "rgb(1,2,3)", "#f0ü"] {
            assert_eq!(Rgb::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn formats_the_three_copy_formats() {
        let c = Rgb::new(79, 141, 247);
        assert_eq!(c.hex(), "#4F8DF7");
        assert_eq!(c.rgb_text(), "79, 141, 247");
        assert_eq!(c.hsl_text(), "218°, 91%, 64%");
    }

    #[test]
    fn hsv_round_trips_primary_and_secondary_colours() {
        for c in [
            Rgb::new(255, 0, 0),
            Rgb::new(0, 255, 0),
            Rgb::new(0, 0, 255),
            Rgb::new(255, 255, 0),
            Rgb::new(0, 255, 255),
            Rgb::new(255, 0, 255),
            Rgb::new(255, 255, 255),
            Rgb::new(0, 0, 0),
            Rgb::new(79, 141, 247),
        ] {
            assert_eq!(c.hsv().to_rgb(), c, "{c:?}");
        }
    }

    #[test]
    fn monotone_greys_keep_zero_saturation() {
        for v in [0, 64, 128, 200, 255] {
            let c = Rgb::new(v, v, v);
            assert_eq!(c.hsv().s, 0.0);
        }
    }
}
