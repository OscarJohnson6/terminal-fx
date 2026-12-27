// ===== src/pixel.rs =====
//
// Shared helpers for the half-block pixel modes (Volcano Islands,
// Beach Shore, Sky Harbor, Tree, Train Journey, Landscape and others).
//
// A frame is a `Canvas` of RGB pixels, two pixel rows per terminal row.
// Parts of a scene that never move (sky gradient, sun, island cones,
// sand) are painted once into a `Layer` and stamped onto every frame, so
// a frame only computes what moves. A mode rebuilds its layers when the
// terminal size or the time of day changes.
//
// Also here: the Day / Sunset / Night palettes, the shared sky, sea and
// cloud painters, and small colour and noise helpers.

use crate::ansi::RESET;
use rand::RngExt;
use std::fmt::Write;

pub type Rgb = (u8, u8, u8);
/// A frame as rows of pixels, `pix[y][x]`. Older modes draw on this;
/// newer ones use `Canvas`.
pub type Pix = Vec<Vec<Rgb>>;

pub const TIMES: &[&str] = &["Day", "Sunset", "Night"];

// ── Canvas ──────────────────────────────────────────────────────────

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub pix: Vec<Rgb>,
}

impl Canvas {
    /// A frame that starts as a copy of a (usually full) layer.
    pub fn from_layer(layer: &Layer) -> Self {
        Self { w: layer.w, h: layer.h, pix: layer.pix.clone() }
    }

    pub fn inside(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h
    }

    pub fn set(&mut self, x: i32, y: i32, c: Rgb) {
        if self.inside(x, y) {
            self.pix[y as usize * self.w + x as usize] = c;
        }
    }

    /// Paint `c` over the pixel with opacity `a` (0..1).
    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, a: f64) {
        if self.inside(x, y) {
            let i = y as usize * self.w + x as usize;
            self.pix[i] = mix(self.pix[i], c, a);
        }
    }

    /// Add light: `c` scaled by `a` on top of the pixel.
    pub fn glow(&mut self, x: i32, y: i32, c: Rgb, a: f64) {
        if self.inside(x, y) {
            let i = y as usize * self.w + x as usize;
            self.pix[i] = add(self.pix[i], c, a);
        }
    }

    /// `blend` at a fractional position (rounded to the nearest pixel).
    pub fn put(&mut self, x: f64, y: f64, c: Rgb, a: f64) {
        self.blend(x.round() as i32, y.round() as i32, c, a);
    }

    /// A soft-edged filled circle.
    pub fn disk(&mut self, cx: f64, cy: f64, r: f64, c: Rgb, a: f64) {
        let ri = r.ceil() as i32;
        let (px, py) = (cx.round() as i32, cy.round() as i32);
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let d = ((dx * dx + dy * dy) as f64).sqrt();
                let k = (r - d + 0.5).clamp(0.0, 1.0);
                if k > 0.0 {
                    self.blend(px + dx, py + dy, c, a * k);
                }
            }
        }
    }

    /// Copy every painted pixel of `layer` onto the frame.
    pub fn stamp(&mut self, layer: &Layer) {
        for (i, &solid) in layer.solid.iter().enumerate() {
            if solid {
                self.pix[i] = layer.pix[i];
            }
        }
    }

    /// Draw a layer as a sprite: its top-left corner at (ox, oy),
    /// mirrored left-right if `flip`, each colour passed through `f`
    /// (lighting, haze). Lets a shape be drawn once and moved around.
    pub fn stamp_at(&mut self, layer: &Layer, ox: i32, oy: i32, flip: bool, f: impl Fn(Rgb) -> Rgb) {
        for y in 0..layer.h {
            for x in 0..layer.w {
                let i = y * layer.w + x;
                if layer.solid[i] {
                    let sx = if flip { layer.w - 1 - x } else { x };
                    self.set(ox + sx as i32, oy + y as i32, f(layer.pix[i]));
                }
            }
        }
    }

    /// The frame with every pixel drawn `k` times as big, cut to `w` x `h`.
    /// Lets a mode paint a small world and still fill a very large window.
    pub fn enlarged(self, k: usize, w: usize, h: usize) -> Canvas {
        if k <= 1 && self.w == w && self.h == h {
            return self;
        }
        let k = k.max(1);
        let mut pix = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = (y / k).min(self.h - 1) * self.w;
            pix.extend((0..w).map(|x| self.pix[row + (x / k).min(self.w - 1)]));
        }
        Canvas { w, h, pix }
    }

    /// The frame as terminal text.
    pub fn to_half_blocks(&self) -> String {
        half_blocks(self.w, self.h / 2, |x, y| self.pix[y * self.w + x])
    }
}

/// Pixels as terminal text: one '▀' per cell, the top pixel as its text
/// colour and the bottom one as its background. A colour is only written
/// when it changes, which keeps the text short.
fn half_blocks(w: usize, rows: usize, at: impl Fn(usize, usize) -> Rgb) -> String {
    let mut out = String::with_capacity(w * rows * 24);
    for r in 0..rows {
        let (mut fg, mut bg) = (None, None);
        for x in 0..w {
            let (a, b) = (at(x, r * 2), at(x, r * 2 + 1));
            if fg != Some(a) {
                let _ = write!(out, "\x1b[38;2;{};{};{}m", a.0, a.1, a.2);
                fg = Some(a);
            }
            if bg != Some(b) {
                let _ = write!(out, "\x1b[48;2;{};{};{}m", b.0, b.1, b.2);
                bg = Some(b);
            }
            out.push('\u{2580}');
        }
        out.push_str(RESET);
        if r + 1 < rows {
            out.push('\n');
        }
    }
    out
}

/// A blank grid of spaces, for frames before the scene is ready.
pub fn blank(cols: usize, rows: usize) -> String {
    let mut out = String::with_capacity((cols + 1) * rows);
    for r in 0..rows {
        out.push_str(&" ".repeat(cols));
        if r + 1 < rows {
            out.push('\n');
        }
    }
    out
}

// ── Drawing on rows of pixels ───────────────────────────────────────

pub fn rows_to_text(pix: &Pix, w: usize, h: usize) -> String {
    half_blocks(w, h, |x, y| pix[y][x])
}

pub fn in_bounds(w: usize, h: usize, x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h
}

pub fn set_blend(pix: &mut Pix, w: usize, ph: usize, x: i32, y: i32, col: Rgb, alpha: f64) {
    if in_bounds(w, ph, x, y) {
        let p = &mut pix[y as usize][x as usize];
        *p = blend(*p, col, alpha);
    }
}

/// A round glow, strongest in the middle. A bigger `fall` fades faster.
pub fn soft_circle(fall: f64, pix: &mut Pix, w: usize, ph: usize, cx: f64, cy: f64, r: f64, col: Rgb, power: f64) {
    for y in (cy - r - 1.0).floor() as i32..=(cy + r + 1.0).ceil() as i32 {
        for x in (cx - r - 1.0).floor() as i32..=(cx + r + 1.0).ceil() as i32 {
            let (dx, dy) = (x as f64 - cx, y as f64 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d <= r {
                set_blend(pix, w, ph, x, y, col, (1.0 - d / r.max(1.0)).powf(fall) * power);
            }
        }
    }
}

/// A line of soft circles.
pub fn soft_line(fall: f64, pix: &mut Pix, w: usize, ph: usize, x1: f64, y1: f64, x2: f64, y2: f64, radius: f64, col: Rgb, power: f64) {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let steps = (dx.abs().max(dy.abs()) as usize + 1).max(1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        soft_circle(fall, pix, w, ph, x1 + dx * t, y1 + dy * t, radius, col, power);
    }
}

// ── Layer ───────────────────────────────────────────────────────────

/// Pixels painted once and reused every frame. Only pixels that were
/// set are `solid`; `Canvas::stamp` copies just those.
pub struct Layer {
    pub w: usize,
    pub h: usize,
    pub pix: Vec<Rgb>,
    pub solid: Vec<bool>,
}

impl Layer {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, pix: vec![(0, 0, 0); w * h], solid: vec![false; w * h] }
    }

    pub fn set(&mut self, x: i32, y: i32, c: Rgb) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = y as usize * self.w + x as usize;
            self.pix[i] = c;
            self.solid[i] = true;
        }
    }
}

// ── Palettes ────────────────────────────────────────────────────────

/// Colours and light for one time of day.
pub struct Palette {
    pub sky_top: Rgb,
    pub sky_mid: Rgb,
    pub sky_hor: Rgb,
    pub sea_far: Rgb,
    pub sea_near: Rgb,
    pub crest: Rgb,
    pub foam: Rgb,
    pub glitter: Rgb,
    pub ambient: f64,
    pub tint: Rgb,
    pub tint_amt: f64,
    pub haze: Rgb,
    pub cloud_hi: Rgb,
    pub cloud_lo: Rgb,
    pub ash: Rgb,
    pub steam: Rgb,
    /// Sun (or moon) position as fractions of width and horizon height.
    pub sun: (f64, f64),
    pub sun_r: f64,
    pub sun_col: Rgb,
    pub halo_r: f64,
    pub halo_a: f64,
    /// How strongly glowing things (lava) light up their surroundings.
    pub glow_mult: f64,
    pub night: bool,
    pub sunset: bool,
}

impl Palette {
    /// A surface colour under this light (darker at night, warmer at sunset).
    pub fn lit(&self, c: Rgb) -> Rgb {
        mix(scale(c, self.ambient), self.tint, self.tint_amt)
    }

    /// A palette part-way from `a` to `b`, for a slow day/night cycle.
    pub fn between(a: &Palette, b: &Palette, t: f64) -> Palette {
        let l = |x: f64, y: f64| x + (y - x) * t.clamp(0.0, 1.0);
        Palette {
            sky_top: mix(a.sky_top, b.sky_top, t),
            sky_mid: mix(a.sky_mid, b.sky_mid, t),
            sky_hor: mix(a.sky_hor, b.sky_hor, t),
            sea_far: mix(a.sea_far, b.sea_far, t),
            sea_near: mix(a.sea_near, b.sea_near, t),
            crest: mix(a.crest, b.crest, t),
            foam: mix(a.foam, b.foam, t),
            glitter: mix(a.glitter, b.glitter, t),
            tint: mix(a.tint, b.tint, t),
            haze: mix(a.haze, b.haze, t),
            cloud_hi: mix(a.cloud_hi, b.cloud_hi, t),
            cloud_lo: mix(a.cloud_lo, b.cloud_lo, t),
            ash: mix(a.ash, b.ash, t),
            steam: mix(a.steam, b.steam, t),
            sun_col: mix(a.sun_col, b.sun_col, t),
            ambient: l(a.ambient, b.ambient),
            tint_amt: l(a.tint_amt, b.tint_amt),
            sun_r: l(a.sun_r, b.sun_r),
            halo_r: l(a.halo_r, b.halo_r),
            halo_a: l(a.halo_a, b.halo_a),
            glow_mult: l(a.glow_mult, b.glow_mult),
            sun: (l(a.sun.0, b.sun.0), l(a.sun.1, b.sun.1)),
            night: if t < 0.5 { a.night } else { b.night },
            sunset: if t < 0.5 { a.sunset } else { b.sunset },
        }
    }

    /// Sun (or moon) centre in pixels.
    pub fn sun_pos(&self, w: usize, horizon: i32) -> (f64, f64) {
        (self.sun.0 * w as f64, self.sun.1 * horizon as f64)
    }
}

pub fn palette(tod: usize) -> Palette {
    match tod {
        1 => Palette {
            sky_top: (45, 40, 95),
            sky_mid: (190, 90, 95),
            sky_hor: (255, 175, 95),
            sea_far: (200, 120, 100),
            sea_near: (40, 40, 80),
            crest: (240, 160, 110),
            foam: (250, 210, 180),
            glitter: (255, 220, 150),
            ambient: 0.8,
            tint: (255, 140, 90),
            tint_amt: 0.18,
            haze: (230, 150, 110),
            cloud_hi: (255, 190, 150),
            cloud_lo: (150, 90, 110),
            ash: (80, 60, 65),
            steam: (250, 205, 185),
            sun: (0.72, 0.97),
            sun_r: 5.0,
            sun_col: (255, 190, 110),
            halo_r: 22.0,
            halo_a: 0.5,
            glow_mult: 0.85,
            night: false,
            sunset: true,
        },
        2 => Palette {
            sky_top: (5, 7, 20),
            sky_mid: (15, 19, 40),
            sky_hor: (25, 32, 62),
            sea_far: (25, 35, 65),
            sea_near: (6, 12, 30),
            crest: (40, 60, 100),
            foam: (120, 140, 170),
            glitter: (200, 210, 230),
            ambient: 0.32,
            tint: (60, 80, 140),
            tint_amt: 0.25,
            haze: (25, 32, 62),
            cloud_hi: (60, 65, 90),
            cloud_lo: (35, 38, 60),
            ash: (40, 38, 45),
            steam: (110, 115, 135),
            sun: (0.78, 0.28),
            sun_r: 3.0,
            sun_col: (230, 228, 210),
            halo_r: 8.0,
            halo_a: 0.15,
            glow_mult: 1.0,
            night: true,
            sunset: false,
        },
        _ => Palette {
            sky_top: (60, 120, 200),
            sky_mid: (118, 165, 218),
            sky_hor: (175, 210, 235),
            sea_far: (90, 150, 190),
            sea_near: (20, 70, 120),
            crest: (140, 195, 225),
            foam: (230, 245, 250),
            glitter: (255, 250, 225),
            ambient: 1.0,
            tint: (255, 255, 255),
            tint_amt: 0.0,
            haze: (175, 210, 235),
            cloud_hi: (250, 250, 252),
            cloud_lo: (200, 210, 225),
            ash: (85, 80, 80),
            steam: (235, 235, 240),
            sun: (0.2, 0.3),
            sun_r: 3.0,
            sun_col: (255, 248, 220),
            halo_r: 12.0,
            halo_a: 0.35,
            glow_mult: 0.6,
            night: false,
            sunset: false,
        },
    }
}

// ── Day and night ───────────────────────────────────────────────────────────

pub struct Light {
    pub pal: Palette,
    /// 0 = day, 1 = full night.
    pub night: f64,
    /// Sun and moon centres as fractions of the screen, if they are up.
    pub sun: Option<(f64, f64)>,
    pub moon: Option<(f64, f64)>,
}

/// The light at a point in the cycle: 0 dawn, 0.25 day, 0.52 sunset,
/// 0.77 night.
pub fn light_at(phase: f64, storm: f64) -> Light {
    // (phase, palette, how much night)
    const KEYS: &[(f64, usize, f64)] =
        &[(0.0, 1, 0.3), (0.07, 0, 0.0), (0.42, 0, 0.0), (0.52, 1, 0.3), (0.62, 2, 1.0), (0.92, 2, 1.0), (1.0, 1, 0.3)];
    let p = phase.rem_euclid(1.0);
    let i = KEYS.windows(2).position(|k| p <= k[1].0).unwrap_or(0);
    let (a, b) = (KEYS[i], KEYS[i + 1]);
    let t = (p - a.0) / (b.0 - a.0);
    let mut pal = Palette::between(&palette(a.1), &palette(b.1), t);
    let night = a.2 + (b.2 - a.2) * t;

    // Storms grey everything out.
    let grey = scale((80, 88, 106), 1.0 - 0.75 * night);
    let k = storm * 0.75;
    for c in [&mut pal.sky_top, &mut pal.sky_mid, &mut pal.sky_hor, &mut pal.cloud_hi, &mut pal.cloud_lo] {
        *c = mix(*c, grey, k);
    }
    pal.ambient *= 1.0 - 0.3 * storm;

    let arc = |q: f64| (0.1 + 0.8 * q, 1.0 - 0.84 * (std::f64::consts::PI * q).sin());
    let sq = (p + 0.04).rem_euclid(1.0) / 0.60;
    let mq = (p - 0.58) / 0.36;
    Light {
        pal,
        night,
        sun: (sq <= 1.0).then(|| arc(sq)),
        moon: (0.0..=1.0).contains(&mq).then(|| arc(mq)),
    }
}

pub const CYCLE_TIMES: &[&str] = &["Cycle", "Day", "Sunset", "Night"];

/// The point in the cycle for a `CYCLE_TIMES` setting; `phase` is where
/// the running cycle has got to.
pub fn cycle_phase(setting: usize, phase: f64) -> f64 {
    match setting {
        1 => 0.22,
        2 => 0.52,
        3 => 0.77,
        _ => phase,
    }
}

/// Paint the sky gradient with the sun and moon over the top `rows`.
/// `dim` (0..1) weakens the sun behind cloud.
pub fn paint_day_sky(sky: &mut Layer, rows: i32, lt: &Light, dim: f64) {
    let (w, h) = (sky.w as f64, rows.max(1) as f64);
    for y in 0..rows.min(sky.h as i32) {
        let f = y as f64 / h;
        let base = if f < 0.5 { mix(lt.pal.sky_top, lt.pal.sky_mid, f * 2.0) } else { mix(lt.pal.sky_mid, lt.pal.sky_hor, f * 2.0 - 1.0) };
        for x in 0..sky.w as i32 {
            let mut c = base;
            for (pos, r, halo, col) in [(lt.sun, 4.0, 20.0, lt.pal.sun_col), (lt.moon, 3.5, 11.0, (228, 226, 210))] {
                if let Some((px, py)) = pos {
                    let d = ((x as f64 - px * w).powi(2) + (y as f64 - py * h).powi(2)).sqrt();
                    if d < halo {
                        c = mix(c, col, 0.4 * dim * (1.0 - d / halo).powi(2));
                    }
                    let edge = (r - d + 0.5).clamp(0.0, 1.0);
                    c = mix(c, col, edge * dim);
                }
            }
            sky.set(x, y, c);
        }
    }
}

/// Twinkling stars over the top `rows`, as strong as `a` (0..1).
pub fn paint_night_stars(c: &mut Canvas, rows: i32, t: f64, a: f64) {
    if a <= 0.0 {
        return;
    }
    for y in 0..rows {
        for x in 0..c.w as i32 {
            if hash(x, y, 7) > 0.988 {
                let tw = 0.55 + 0.45 * (t * 1.8 + hash(x, y, 8) * 6.28).sin();
                c.blend(x, y, (230, 230, 255), a * tw * 0.8);
            }
        }
    }
}

// ── Sky ─────────────────────────────────────────────────────────────

/// Paint the sky gradient and the sun or moon (rows above `horizon`)
/// into a layer. This is the still part; stars twinkle in `paint_stars`.
pub fn paint_sky(layer: &mut Layer, horizon: i32, pal: &Palette) {
    let (sun_x, sun_y) = pal.sun_pos(layer.w, horizon);
    for y in 0..horizon.min(layer.h as i32) {
        let f = y as f64 / horizon.max(1) as f64;
        let base = if pal.sunset {
            if f < 0.55 { mix(pal.sky_top, pal.sky_mid, f / 0.55) } else { mix(pal.sky_mid, pal.sky_hor, (f - 0.55) / 0.45) }
        } else {
            mix(pal.sky_top, pal.sky_hor, f.powf(1.3))
        };
        for x in 0..layer.w as i32 {
            let mut c = base;
            let d = ((x as f64 - sun_x).powi(2) + (y as f64 - sun_y).powi(2)).sqrt();
            if d < pal.halo_r {
                c = mix(c, pal.sun_col, pal.halo_a * (1.0 - d / pal.halo_r).powi(2));
            }
            if d <= pal.sun_r {
                c = pal.sun_col;
                // A couple of craters on the moon.
                if pal.night && hash(x, y, 11) > 0.7 {
                    c = (200, 198, 185);
                }
            }
            layer.set(x, y, c);
        }
    }
}

/// Twinkling stars at night (skips the moon and anything not sky).
pub fn paint_stars(c: &mut Canvas, horizon: i32, pal: &Palette, t: f64) {
    if !pal.night {
        return;
    }
    let (sun_x, sun_y) = pal.sun_pos(c.w, horizon);
    for y in 0..horizon.min(c.h as i32) {
        for x in 0..c.w as i32 {
            if hash(x, y, 7) > 0.985 {
                let d = ((x as f64 - sun_x).powi(2) + (y as f64 - sun_y).powi(2)).sqrt();
                if d > pal.halo_r {
                    let tw = 0.5 + 0.5 * (t * 2.0 + hash(x, y, 8) * 6.28).sin();
                    c.blend(x, y, (230, 230, 255), 0.4 + 0.5 * tw);
                }
            }
        }
    }
}

// ── Clouds ──────────────────────────────────────────────────────────

pub struct Cloud {
    pub x: f64,
    pub y: f64,
    /// (dx, dy, radius) circles that make up the puff.
    blobs: Vec<(f64, f64, f64)>,
    half: f64,
    speed: f64,
}

impl Cloud {
    /// A new cloud somewhere in the upper sky (or at `x` if given).
    pub fn new(rng: &mut rand::rngs::ThreadRng, w: f64, horizon: f64, x: Option<f64>) -> Self {
        let size = rng.random_range(0.8..1.4);
        let n = rng.random_range(3..=6);
        let mut blobs = Vec::with_capacity(n);
        let mut half: f64 = 0.0;
        for _ in 0..n {
            let dx: f64 = rng.random_range(-6.0..6.0) * size;
            let r = rng.random_range(2.0..4.0) * size;
            blobs.push((dx, rng.random_range(-1.0..1.0), r));
            half = half.max(dx.abs() + r);
        }
        let y_max = (horizon * 0.6).max(2.5);
        Cloud {
            x: x.unwrap_or_else(|| rng.random_range(0.0..w.max(1.0))),
            y: rng.random_range(2.0..y_max.max(2.5)),
            blobs,
            half,
            speed: rng.random_range(1.0..2.5),
        }
    }
}

/// A sky's worth of clouds for this width.
pub fn make_clouds(w: usize, horizon: i32) -> Vec<Cloud> {
    let mut rng = rand::rng();
    (0..(w / 22).max(2)).map(|_| Cloud::new(&mut rng, w as f64, horizon as f64, None)).collect()
}

/// Drift clouds with the wind; one leaving on the right comes back as
/// a new cloud on the left.
pub fn drift_clouds(clouds: &mut [Cloud], dt: f64, wind: f64, w: usize, horizon: i32) {
    let mut rng = rand::rng();
    for c in clouds.iter_mut() {
        c.x += c.speed * dt * wind / 3.0;
        if c.x - c.half > w as f64 {
            let half = c.half;
            *c = Cloud::new(&mut rng, w as f64, horizon as f64, Some(-half));
        }
    }
}

pub fn paint_clouds(c: &mut Canvas, clouds: &[Cloud], horizon: i32, pal: &Palette) {
    for cl in clouds {
        let x0 = (cl.x - cl.half - 1.0).floor() as i32;
        let x1 = (cl.x + cl.half + 1.0).ceil() as i32;
        let y0 = (cl.y - 4.0).floor() as i32;
        let y1 = (cl.y + 4.0).ceil() as i32;
        for y in y0.max(0)..=y1.min(horizon - 2) {
            for x in x0.max(0)..=x1.min(c.w as i32 - 1) {
                let mut a: f64 = 0.0;
                for &(dx, dy, r) in &cl.blobs {
                    let d = ((x as f64 - cl.x - dx).powi(2) + ((y as f64 - cl.y - dy) * 1.6).powi(2)).sqrt();
                    a = a.max(((r - d) / 1.5).clamp(0.0, 1.0));
                }
                if a > 0.0 {
                    let shade = ((y as f64 - cl.y) / 6.0 + 0.5).clamp(0.0, 1.0);
                    c.blend(x, y, mix(pal.cloud_hi, pal.cloud_lo, shade), a * 0.92);
                }
            }
        }
    }
}

// ── Sea ─────────────────────────────────────────────────────────────

/// Paint open sea from `horizon` down to the row `end(x)` (exclusive)
/// for each column. `depth_rows` is how many rows the sea would take to
/// reach full depth (the bottom of the screen), so the swells keep the
/// same perspective whether or not something covers the near water.
/// `amp` is the wave height setting (0 = flat).
pub fn paint_sea(c: &mut Canvas, horizon: i32, depth_rows: f64, end: &dyn Fn(i32) -> i32, pal: &Palette, t: f64, amp: f64) {
    let (sun_x, _) = pal.sun_pos(c.w, horizon);
    let depth_rows = depth_rows.max(1.0);
    let last = (0..c.w as i32).map(end).max().unwrap_or(horizon).min(c.h as i32);
    for y in horizon.max(0)..last {
        let d = (y - horizon) as f64 / depth_rows;
        let base = mix(pal.sea_far, pal.sea_near, d.powf(0.7));
        let p = 0.25 + d;
        let half = 2.0 + d * c.w as f64 * 0.12;
        // Swells roll toward the viewer: rows bunch up near the
        // horizon (period ~3 rows) and spread out close up (~9 rows).
        let swell = std::f64::consts::TAU * depth_rows / 6.0 * (1.0 + 2.0 * d).ln() - t * 1.5;
        for x in 0..c.w as i32 {
            if y >= end(x) {
                continue;
            }
            let xf = x as f64;
            let wobble = 1.2 * (xf * 0.07 / p + t * 0.35 + y as f64 * 0.2).sin();
            let seg = 0.5 + 0.5 * (xf * 0.21 / p + y as f64 * 0.7 - t * 0.6).sin();
            let v = (swell + wobble).sin() * (0.55 + 0.45 * seg);
            let lvl = v * (0.5 + 0.5 * amp.min(1.5));
            let mut col = base;
            if amp > 0.0 {
                if lvl < -0.5 {
                    col = mix(col, scale(base, 0.85), amp.min(1.0));
                }
                let crest = smoothstep(0.35, 0.9, lvl) * (0.4 + 0.6 * d) * amp.min(1.0);
                col = mix(col, pal.crest, crest);
                if lvl > 0.92 && d > 0.3 && amp > 0.6 {
                    col = mix(col, pal.foam, 0.7);
                }
            }
            // Glitter on the water under the sun or moon.
            let dx = (xf - sun_x).abs();
            if dx < half {
                col = mix(col, pal.sky_hor, 0.25 * (1.0 - dx / half));
                let sparkle = if pal.night { 0.93 } else { 0.86 };
                if hash(x, y, (t * 5.0) as u32) > sparkle {
                    col = mix(col, pal.glitter, 0.8);
                }
            }
            c.set(x, y, col);
        }
    }
}

// ── Colour and noise helpers ────────────────────────────────────────

pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

/// `mix` that rounds down. The older modes' glows are many layers of this,
/// so rounding to the nearest would make them visibly brighter.
pub fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t) as u8;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

pub fn scale(c: Rgb, k: f64) -> Rgb {
    let s = |x: u8| (x as f64 * k).round().clamp(0.0, 255.0) as u8;
    (s(c.0), s(c.1), s(c.2))
}

pub fn add(c: Rgb, d: Rgb, a: f64) -> Rgb {
    let s = |x: u8, y: u8| (x as f64 + y as f64 * a).round().clamp(0.0, 255.0) as u8;
    (s(c.0, d.0), s(c.1, d.1), s(c.2, d.2))
}

/// A stable pseudo-random number in 0..1 for a pixel (and a seed).
pub fn hash(a: i32, b: i32, c: u32) -> f64 {
    let mut h = (a as u32).wrapping_mul(374_761_393)
        ^ (b as u32).wrapping_mul(668_265_263)
        ^ c.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xff_ffff) as f64 / 16_777_216.0
}

/// The same idea from a single number.
pub fn hash01(n: f64) -> f64 {
    (n.sin() * 43758.5453123).fract().abs()
}

/// Smooth 1-D value noise in 0..1.
pub fn vnoise1(x: f64, seed: u32) -> f64 {
    let i = x.floor();
    let f = x - i;
    let f = f * f * (3.0 - 2.0 * f);
    let a = hash(i as i32, 0, seed);
    let b = hash(i as i32 + 1, 0, seed);
    a + (b - a) * f
}

/// Smooth 2-D value noise in 0..1.
pub fn vnoise2(x: f64, y: f64, seed: u32) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (smoothstep(0.0, 1.0, x - ix), smoothstep(0.0, 1.0, y - iy));
    let h = |a: f64, b: f64| hash((ix + a) as i32, (iy + b) as i32, seed);
    let top = h(0.0, 0.0) + (h(1.0, 0.0) - h(0.0, 0.0)) * fx;
    let low = h(0.0, 1.0) + (h(1.0, 1.0) - h(0.0, 1.0)) * fx;
    top + (low - top) * fy
}

pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
