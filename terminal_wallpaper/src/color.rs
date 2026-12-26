// ===== src/color.rs =====
//
// COLOUR THEMES
//
// Modes always draw in their own colours (`ColorMode::Natural`). A theme
// is applied afterwards to the finished frame by `Grade`, the same way
// for every mode:
//
//   1. measure how bright each colour is (0..1);
//   2. look that brightness up on the theme's ramp — a short list of
//      colours ordered dark → light;
//   3. blend the original colour toward the ramp colour by `strength`.
//
// Dark things stay dark and bright things stay bright, so contrast is
// kept; only the hue changes. Strength 0 (or theme Natural) leaves the
// mode's own colours untouched.
//
// The Ocean / Sunset / Matrix / Rainbow arms still found inside some
// modes are from before grading existed; modes are now always built
// with `Natural`, so only their Natural arms run.

use crate::ansi::rgb;

pub type Rgb = (u8, u8, u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// No theme: the mode's own colours.
    Natural,
    Rainbow,
    Ocean,
    Sunset,
    Matrix,
}

impl ColorMode {
    /// 0 = Natural (no tint), 1 = Rainbow, 2 = Ocean, 3 = Sunset, 4 = Matrix.
    pub fn from_idx(idx: u8) -> Self {
        match idx {
            1 => ColorMode::Rainbow,
            2 => ColorMode::Ocean,
            3 => ColorMode::Sunset,
            4 => ColorMode::Matrix,
            _ => ColorMode::Natural,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ColorProvider {
    pub mode: ColorMode,
    pub speed: f64,
}

impl ColorProvider {
    pub fn new(mode: ColorMode, speed: f64) -> Self {
        Self { mode, speed }
    }

    /// What every mode is built with: its own colours, no theme.
    pub fn natural(speed: f64) -> Self {
        Self::new(ColorMode::Natural, speed)
    }

    /// A cycling accent colour, for modes that have no colours of their
    /// own. Natural uses the rainbow cycle these modes were designed with.
    pub fn get(&self, t: f64, x: i32) -> String {
        let (r, g, b) = self.get_rgb(t, x);
        rgb(r, g, b)
    }

    /// The same colour as numbers.
    pub fn get_rgb(&self, t: f64, x: i32) -> Rgb {
        match self.mode {
            ColorMode::Natural | ColorMode::Rainbow => {
                let r = ((t * self.speed + x as f64 * 0.1).sin() * 127.0 + 128.0) as u8;
                let g = ((t * self.speed + x as f64 * 0.1 + 2.0).sin() * 127.0 + 128.0) as u8;
                let b = ((t * self.speed + x as f64 * 0.1 + 4.0).sin() * 127.0 + 128.0) as u8;
                (r, g, b)
            }
            ColorMode::Ocean => self.lerp_color(t, x, (0, 20, 100), (64, 224, 208)),
            ColorMode::Sunset => self.lerp_color(t, x, (100, 60, 40), (255, 120, 80)),
            ColorMode::Matrix => (0, 255, 70),
        }
    }

    fn lerp_color(&self, t: f64, x: i32, low: Rgb, high: Rgb) -> Rgb {
        let factor = ((t * self.speed + x as f64 * 0.05).sin() + 1.0) / 2.0;
        mix(low, high, factor)
    }

    /// Per-mode tint hook. Themes are applied by `Grade` now, so this
    /// returns the colour unchanged.
    pub fn tint(&self, base: Rgb, _t: f64, _x: i32, _y: i32) -> Rgb {
        base
    }
}

// ── Grading ───────────────────────────────────────────────────────────

/// Default strength when a theme is picked (the exe has no slider).
pub const DEFAULT_STRENGTH: f64 = 0.6;

const OCEAN: &[Rgb] = &[(2, 10, 28), (4, 40, 96), (10, 110, 160), (60, 200, 210), (210, 250, 250)];
const SUNSET: &[Rgb] = &[(22, 6, 24), (96, 20, 52), (200, 60, 50), (255, 140, 60), (255, 225, 170)];
const MATRIX: &[Rgb] = &[(0, 0, 0), (0, 50, 12), (0, 140, 40), (40, 235, 90), (200, 255, 200)];

/// A theme plus how strongly to apply it.
#[derive(Debug, Clone, Copy)]
pub struct Grade {
    pub theme: ColorMode,
    pub strength: f64,
    /// Seconds since start; only Rainbow moves with time.
    pub time: f64,
}

impl Grade {
    pub fn new(theme: ColorMode, strength: f64) -> Self {
        Self { theme, strength: strength.clamp(0.0, 1.0), time: 0.0 }
    }

    pub fn is_off(&self) -> bool {
        self.theme == ColorMode::Natural || self.strength <= 0.0
    }

    /// Grade one colour. `x`, `y` are the cell / pixel position (Rainbow
    /// varies across the screen).
    pub fn apply(&self, c: Rgb, x: i32, y: i32) -> Rgb {
        if self.is_off() { return c; }
        let l = luma(c);
        let mapped = match self.theme {
            ColorMode::Ocean => ramp(OCEAN, l),
            ColorMode::Sunset => ramp(SUNSET, l),
            ColorMode::Matrix => ramp(MATRIX, l),
            ColorMode::Rainbow => {
                // Black → a hue that drifts across the screen → white.
                let p = self.time * 0.6 + (x + y) as f64 * 0.06;
                let hue = (
                    ((p).sin() * 127.0 + 128.0) as u8,
                    ((p + 2.094).sin() * 127.0 + 128.0) as u8,
                    ((p + 4.189).sin() * 127.0 + 128.0) as u8,
                );
                ramp(&[(0, 0, 0), hue, (255, 255, 255)], l)
            }
            ColorMode::Natural => c,
        };
        mix(c, mapped, self.strength)
    }

    /// Grade every true-colour SGR code in a terminal frame (the exe's
    /// output). Other text and escapes pass through unchanged.
    pub fn apply_ansi(&self, frame: &str) -> String {
        if self.is_off() { return frame.to_string(); }

        let mut out = String::with_capacity(frame.len() + frame.len() / 16);
        let (mut row, mut col) = (0i32, 0i32);
        let mut chars = frame.chars().peekable();

        while let Some(c) = chars.next() {
            if c != '\x1b' || chars.peek() != Some(&'[') {
                match c {
                    '\n' => { row += 1; col = 0; }
                    '\r' => col = 0,
                    c if (c as u32) >= 0x20 => col += 1,
                    _ => {}
                }
                out.push(c);
                continue;
            }
            chars.next(); // '['
            let mut params = String::new();
            let mut fin = '\0';
            for p in chars.by_ref() {
                if ('@'..='~').contains(&p) { fin = p; break; }
                params.push(p);
            }
            match fin {
                'm' => {
                    out.push_str("\x1b[");
                    out.push_str(&self.grade_sgr(&params, col, row * 2));
                    out.push('m');
                }
                'H' | 'f' => {
                    let mut it = params.split(';').map(|v| v.parse::<i32>().unwrap_or(1).max(1));
                    row = it.next().unwrap_or(1) - 1;
                    col = it.next().unwrap_or(1) - 1;
                    out.push_str("\x1b[");
                    out.push_str(&params);
                    out.push(fin);
                }
                _ => {
                    out.push_str("\x1b[");
                    out.push_str(&params);
                    if fin != '\0' { out.push(fin); }
                }
            }
        }
        out
    }

    /// Rewrite the `38;2;r;g;b` / `48;2;r;g;b` parts of one SGR parameter list.
    fn grade_sgr(&self, params: &str, x: i32, y: i32) -> String {
        let parts: Vec<&str> = params.split(';').collect();
        let mut out: Vec<String> = Vec::with_capacity(parts.len());
        let mut i = 0;
        while i < parts.len() {
            if (parts[i] == "38" || parts[i] == "48") && parts.get(i + 1) == Some(&"2") && i + 4 < parts.len() {
                let v = |s: &str| s.parse::<u8>().unwrap_or(0);
                let (r, g, b) = self.apply((v(parts[i + 2]), v(parts[i + 3]), v(parts[i + 4])), x, y);
                out.push(format!("{};2;{};{};{}", parts[i], r, g, b));
                i += 5;
            } else {
                out.push(parts[i].to_string());
                i += 1;
            }
        }
        out.join(";")
    }
}

/// Perceived brightness, 0..1.
fn luma(c: Rgb) -> f64 {
    (c.0 as f64 * 0.299 + c.1 as f64 * 0.587 + c.2 as f64 * 0.114) / 255.0
}

/// Look `t` (0..1) up on evenly spaced ramp stops.
fn ramp(stops: &[Rgb], t: f64) -> Rgb {
    let n = stops.len() - 1;
    let p = t.clamp(0.0, 1.0) * n as f64;
    let i = (p.floor() as usize).min(n - 1);
    mix(stops[i], stops[i + 1], p - i as f64)
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_tint_leaves_frames_alone() {
        let frame = "\x1b[38;2;10;200;30mX\x1b[0m\n";
        assert_eq!(Grade::new(ColorMode::Natural, 1.0).apply_ansi(frame), frame);
        assert_eq!(Grade::new(ColorMode::Ocean, 0.0).apply_ansi(frame), frame);
    }

    #[test]
    fn themes_keep_brightness_order() {
        let g = Grade::new(ColorMode::Ocean, 1.0);
        let dark = g.apply((20, 20, 20), 0, 0);
        let light = g.apply((230, 230, 230), 0, 0);
        assert!(luma(dark) < luma(light));
    }

    #[test]
    fn apply_ansi_rewrites_only_true_colour() {
        let g = Grade::new(ColorMode::Matrix, 1.0);
        let out = g.apply_ansi("\x1b[1;38;2;255;0;0;48;2;0;0;255m\u{2580}\x1b[0m");
        assert!(out.starts_with("\x1b[1;38;2;"));
        assert!(out.contains(";48;2;"));
        assert!(out.ends_with("m\u{2580}\x1b[0m"));
        assert!(!out.contains("255;0;0"));
    }
}
