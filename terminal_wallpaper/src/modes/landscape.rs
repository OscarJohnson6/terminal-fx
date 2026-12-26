// ===== src/modes/landscape.rs =====
//
// A quiet mountain valley in half-block pixels: a river winds down the
// middle between trees, opening onto a snowy peak.
//
// HOW IT IS PAINTED
// Everything that stands still (mountain, hills, trees, meadow) is painted
// once into a `Paint` map. Each pixel there keeps its own colour, which way
// it faces, how hazy it is and how well it catches moonlight. When the light
// changes, only the lighting is worked out again. The river mirrors whatever
// has been drawn above it, so clouds, peak and moon all show up in the water.
//
// WHO IS ABOUT
// The time of day decides which animals are out:
//   dawn   mist, deer and rabbits grazing, birds waking
//   day    birds feeding their chicks, a squirrel, ducks, butterflies
//   dusk   deer with a fawn, rabbits, a fox passing through
//   night  an owl, fireflies, the fox, a deer asleep
// They notice each other: rabbits hide from the fox and deer keep an eye
// on it. Nobody gets caught.
//
// Settings: time of day, day length, season, animals, foliage, wind.

use crate::color::ColorProvider;
use crate::leaf::{BLOSSOM, OAK};
use crate::mode_base::{Mode, Param};
use crate::pixel::{
    blank, cycle_phase, drift_clouds, hash, light_at, make_clouds, mix, paint_clouds, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1,
    vnoise2, Canvas, Cloud, Layer, Light, Rgb, CYCLE_TIMES,
};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const SEASONS: &[&str] = &["Spring", "Summer", "Autumn", "Winter"];
/// Where each season sits in the leaf year.
const YEAR: [f64; 4] = [0.17, 0.34, 0.63, 0.88];
const SPRING: usize = 0;
const SUMMER: usize = 1;
const AUTUMN: usize = 2;
const WINTER: usize = 3;

const SNOW: Rgb = (236, 241, 250);

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

// ── The lie of the land ─────────────────────────────────────────────

/// Sizes and places that everything else is measured from.
#[derive(Clone, Copy)]
struct Valley {
    w: f64,
    h: f64,
    /// Size of one "drawing unit": 1 on an 80 pixel tall screen.
    u: f64,
    /// Size of the animals: a little smaller on narrow screens.
    body: f64,
    /// Row where the valley floor begins.
    floor: f64,
    /// The big tree: trunk centre, foot, and how wide its crown reaches.
    tree_x: f64,
    tree_y: f64,
    crown: f64,
}

impl Valley {
    fn new(w: usize, h: usize) -> Self {
        let (w, h) = (w as f64, h as f64);
        let s = w.min(h * 1.5);
        let u = (h / 80.0).clamp(0.45, 4.0);
        Self {
            w,
            h,
            u,
            body: u * (w / u / 55.0).clamp(0.7, 1.0),
            floor: (h * 0.52).round(),
            tree_x: (w * 0.5 - s * 0.41).max(w * 0.09),
            tree_y: h * 0.90,
            crown: s * 0.21,
        }
    }

    /// 0 at the far end of the valley floor, 1 at the bottom of the screen.
    fn near(&self, y: f64) -> f64 {
        ((y - self.floor) / (self.h - self.floor)).max(0.0)
    }

    fn row(&self, near: f64) -> f64 {
        self.floor + near * (self.h - self.floor)
    }

    /// The river's centre and half width at a row.
    fn river(&self, y: f64) -> (f64, f64) {
        let t = self.near(y);
        let s = self.w.min(self.h * 2.2);
        let bend = (6.4 * t.powf(0.55) + 0.5).sin() * (0.35 + 0.65 * t);
        (self.w * 0.53 + s * 0.105 * bend, s * (0.012 + 0.185 * t.powf(1.35)))
    }

    /// Open meadow on one side (-1 left, 1 right) of the river at a row.
    fn meadow(&self, side: f64, y: f64) -> (f64, f64) {
        let (cx, hw) = self.river(y);
        if side < 0.0 { (0.0, cx - hw - 2.0) } else { (cx + hw + 2.0, self.w - 1.0) }
    }

    /// The branch the nest sits on: both ends and their half widths.
    fn branch(&self) -> ((f64, f64), (f64, f64), f64, f64) {
        let from = (self.tree_x, self.h * 0.42 + 1.0);
        let to = (self.tree_x + self.crown * 1.20, self.h * 0.355 + 1.5 * self.u);
        (from, to, self.trunk_half(self.h * 0.4) * 0.75, 0.4)
    }

    /// The first free row above that branch at `x`.
    fn on_branch(&self, x: f64) -> f64 {
        let (a, b, r0, r1) = self.branch();
        let t = ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
        limb_y(a, b, t).round() - (r0 + (r1 - r0) * t).round() - 1.0
    }

    /// The nest (its top row), on the flat part of the branch.
    fn nest(&self) -> (f64, f64) {
        let x = self.tree_x + self.crown * 0.52;
        (x, self.on_branch(x) - (1.6 * self.u).floor())
    }

    /// The owl's place, further out.
    fn perch(&self) -> (f64, f64) {
        let x = self.tree_x + self.crown * 1.02;
        (x, self.on_branch(x))
    }

    /// The squirrel's hole in the trunk.
    fn hole(&self) -> (f64, f64) {
        (self.tree_x + 0.5, self.h * 0.60)
    }

    fn trunk_half(&self, y: f64) -> f64 {
        let k = ((y - self.h * 0.2) / (self.tree_y - self.h * 0.2)).clamp(0.0, 1.0);
        (self.crown * 0.055 + 0.7) * (0.55 + 0.45 * k) + self.crown * 0.10 * smoothstep(0.86, 1.0, k)
    }
}

/// Height of a limb part-way along; a little sag gives it some life.
fn limb_y(a: (f64, f64), b: (f64, f64), t: f64) -> f64 {
    a.1 + (b.1 - a.1) * t + (t * PI).sin() * (b.0 - a.0).abs() * 0.07
}

// ── Paint: the still parts ──────────────────────────────────────────

#[derive(Clone, Copy)]
struct Dab {
    col: Rgb,
    /// Which way it faces: 1 left, -1 right.
    face: f32,
    haze: f32,
    /// How well it catches moonlight and the last sun.
    shine: f32,
}

struct Paint {
    w: usize,
    h: usize,
    dabs: Vec<Option<Dab>>,
}

impl Paint {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, dabs: vec![None; w * h] }
    }

    fn dab(&mut self, x: i32, y: i32, col: Rgb, face: f64, haze: f64, shine: f64) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.dabs[y as usize * self.w + x as usize] = Some(Dab { col, face: face as f32, haze: haze as f32, shine: shine as f32 });
        }
    }

    /// Light every dab for this moment.
    fn light(&self, lt: &Light, sun: &Sun) -> Layer {
        let mut out = Layer::new(self.w, self.h);
        for (i, d) in self.dabs.iter().enumerate() {
            let Some(d) = d else { continue };
            let (face, haze, shine) = (d.face as f64, d.haze as f64, d.shine as f64);
            let toward = face * sun.dir;
            let mut c = lt.pal.lit(scale(d.col, 1.0 + 0.26 * toward));
            c = mix(c, lt.pal.haze, haze);
            c = mix(c, (255, 146, 104), shine * sun.low * (0.15 + 0.60 * toward.max(0.0)));
            c = mix(c, (188, 208, 255), shine * sun.moon * (0.16 + 0.80 * toward.max(0.0)));
            out.pix[i] = c;
            out.solid[i] = true;
        }
        out
    }

    /// A pine: ragged tiers, lighter where the light lands on the tips.
    #[allow(clippy::too_many_arguments)]
    fn pine(&mut self, x: f64, foot: f64, tall: f64, seed: i32, haze: f64, col: Rgb, snow: f64) {
        let tiers = (tall / 3.6).clamp(2.0, 11.0);
        let half = tall * 0.24;
        let (y0, y1) = ((foot - tall).round() as i32, foot.round() as i32);
        for y in y0..=y1 {
            let v = (y - y0) as f64 / tall.max(1.0);
            if v > 0.93 {
                for dx in -((tall * 0.02) as i32)..=(tall * 0.02) as i32 {
                    self.dab(x.round() as i32 + dx, y, (74, 56, 44), 0.0, haze, 0.0);
                }
                continue;
            }
            let tier = (v * tiers).fract();
            let wide = half * (v + 0.04) * (0.62 + 0.42 * tier) + 0.3;
            let reach = wide.ceil() as i32 + 1;
            for dx in -reach..=reach {
                let edge = wide + (hash(seed + dx.signum(), y, 31) - 0.5) * (0.5 + wide * 0.35);
                if (dx as f64).abs() > edge {
                    continue;
                }
                let k = dx as f64 / wide.max(0.6);
                let mut c = scale(col, 0.66 + 0.42 * tier + 0.22 * hash(x as i32 + dx, y, 32));
                if tier < 0.45 && hash(x as i32 + dx, y, 33) < snow {
                    c = SNOW;
                }
                self.dab(x.round() as i32 + dx, y, c, -k.clamp(-1.0, 1.0) * 0.9, haze, 0.10 + 0.25 * tier);
            }
        }
    }

    /// A round leafy tree or bush.
    fn puff(&mut self, x: f64, foot: f64, wide: f64, tall: f64, seed: i32, haze: f64, col: Rgb, snow: f64) {
        for dy in 0..tall.ceil() as i32 {
            self.dab(x.round() as i32, foot.round() as i32 - dy, (92, 70, 54), 0.0, haze, 0.0);
        }
        for i in 0..5 {
            let bx = x + (hash(seed, i, 41) - 0.5) * wide * 0.9;
            let by = foot - tall * (0.42 + 0.40 * hash(seed, i, 42));
            let r = wide * (0.28 + 0.14 * hash(seed, i, 43));
            let reach = r.ceil() as i32 + 1;
            for oy in -reach..=reach {
                for ox in -reach..=reach {
                    let (px, py) = (bx.round() as i32 + ox, by.round() as i32 + oy);
                    let d = (ox as f64).hypot(oy as f64) + (hash(px, py, 44) - 0.5) * 1.3;
                    if d > r || py as f64 > foot {
                        continue;
                    }
                    let up = -oy as f64 / r;
                    let c = scale(col, 0.80 + 0.24 * up + 0.26 * hash(px, py, 45));
                    let c = if up > 0.25 && hash(px, py, 46) < snow { SNOW } else { c };
                    self.dab(px, py, c, -ox as f64 / r, haze, 0.15 + 0.15 * up.max(0.0));
                }
            }
        }
    }

    /// A tapering branch.
    fn limb(&mut self, a: (f64, f64), b: (f64, f64), r0: f64, r1: f64, snow: bool) {
        let n = ((b.0 - a.0).hypot(b.1 - a.1) * 1.5).ceil().max(1.0) as i32;
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let (x, y) = (a.0 + (b.0 - a.0) * t, limb_y(a, b, t));
            let r = r0 + (r1 - r0) * t;
            for oy in (-r).round() as i32..=r.round() as i32 {
                let (px, py) = (x.round() as i32, y.round() as i32 + oy);
                let top = oy as f64 <= -r + 0.6;
                let c = if top && snow { SNOW } else { scale((104, 80, 62), if top { 1.12 } else { 0.80 }) };
                self.dab(px, py, c, 0.0, 0.0, if top { 0.3 } else { 0.05 });
            }
        }
    }
}

/// Where the light comes from right now.
struct Sun {
    /// 1 from the left, -1 from the right.
    dir: f64,
    /// Low sun: how strongly the peaks glow at dawn and dusk.
    low: f64,
    /// How strongly the moon lights the peaks.
    moon: f64,
}

struct Stone {
    x: f64,
    y: f64,
    r: f64,
}

struct Tuft {
    x: f64,
    y: f64,
    tall: f64,
    col: Rgb,
    flower: Option<Rgb>,
}

struct Leaf {
    x: f64,
    y: f64,
    size: f64,
    angle: f64,
    col: Rgb,
    /// How far out on the crown: outer leaves swing more.
    out: f64,
}

/// Everything that is laid out once per window size, season and foliage.
struct Scene {
    land: Paint,
    front: Paint,
    stones: Vec<Stone>,
    tufts: Vec<Tuft>,
    leaves: Vec<Leaf>,
    bushes: Vec<(f64, f64)>,
}

fn grass_color(season: usize) -> Rgb {
    [(116, 172, 74), (92, 152, 62), (172, 150, 76), (226, 234, 244)][season]
}

fn build_scene(v: &Valley, season: usize, foliage: f64) -> Scene {
    let mut rng = rand::rng();
    let (w, h) = (v.w as i32, v.h as i32);
    let mut land = Paint::new(v.w as usize, v.h as usize);
    let snow = if season == WINTER { 0.75 } else { 0.0 };
    let pine_col = |r: f64| mix((44, 92, 64), (70, 118, 66), r);
    let leaf_col = |r: f64| match season {
        AUTUMN => OAK.color(YEAR[AUTUMN], 0.5, r),
        SPRING if r > 0.72 => (238, 178, 204),
        _ => scale(OAK.color(YEAR[season.min(1)], 9.0, r), 0.85 + 0.3 * r),
    };

    // A far, pale range.
    for x in 0..w {
        let xf = x as f64 / v.u;
        let tall = v.h * (0.10 + 0.13 * vnoise1(xf * 0.075, 21) + 0.03 * vnoise1(xf * 0.4, 22));
        for y in (v.floor - tall) as i32..v.floor as i32 {
            let lit = vnoise2(xf * 0.3 + y as f64 * 0.12 / v.u, y as f64 * 0.1 / v.u, 23) > 0.5;
            land.dab(x, y, (136, 146, 178), if lit { 0.5 } else { -0.5 }, 0.55, 0.25);
        }
    }

    // The mountain: a tall peak with shoulders.
    let m = (v.w * 0.36).max(v.h * 0.40).min(v.h * 1.1);
    let peak_h = v.floor - v.h * 0.11;
    let peaks = [(0.0, 1.0, 1), (-0.60, 0.60, 2), (0.62, 0.70, 3), (-1.12, 0.40, 4), (1.18, 0.46, 5), (0.27, 0.80, 6)];
    let line = if season == WINTER { 0.92 } else { 0.56 };
    for x in 0..w {
        let xf = x as f64;
        // The peak that stands highest in this column.
        let mut best = (0.0, 0.0, 0.0, 0);
        for &(at, tall, seed) in &peaks {
            let px = v.w * 0.60 + at * m;
            let hgt = peak_h * tall;
            let d = (xf - px).abs() / (m * tall.max(0.55) * 0.98);
            let rough = (vnoise1(xf * 0.33 / v.u, 24 + seed) - 0.5) * 3.4 * v.u + (vnoise1(xf * 0.9 / v.u, 34 + seed) - 0.5) * 1.6 * v.u;
            let top = hgt * (1.0 - d).max(0.0).powf(1.12) + rough * d.min(0.25) * 4.0;
            if d < 1.0 && top > best.0 {
                best = (top, px, hgt, seed);
            }
        }
        let (top, px, hgt, seed) = best;
        if top <= 0.0 {
            continue;
        }
        for y in (v.floor - top).round() as i32..v.floor as i32 {
            let yf = y as f64;
            let down = (yf - (v.floor - hgt)).max(0.0);
            // The main ridge wanders down from the summit; gullies cut
            // slanting shadows into both faces.
            let ridge = px + (vnoise1(yf * 0.16 / v.u, 50 + seed) - 0.42) * down * 0.62;
            let left = xf < ridge;
            let slant = if left { yf * 0.9 } else { -yf * 0.9 };
            let gully = vnoise2((xf + slant) * 0.24 / v.u, yf * 0.07 / v.u, 60 + seed);
            let face = if left { 1.0 } else { -1.0 } * if gully > 0.62 { -0.7 } else { 1.0 };
            let snowline = hgt * (line + 0.34 * (vnoise2(xf * 0.28 / v.u, yf * 0.10 / v.u, 70 + seed) - 0.5));
            let snowy = down < snowline || (down < snowline * 1.45 && gully > 0.66);
            let col = if snowy {
                if face > 0.0 { (246, 248, 252) } else { (190, 202, 230) }
            } else {
                scale(mix((116, 112, 128), (92, 98, 112), gully), 0.92 + 0.2 * hash(x, y, 71))
            };
            // Haze gathers in the valley.
            let haze = 0.10 + 0.42 * (down / hgt).powi(2);
            land.dab(x, y, col, face, haze, if snowy { 0.95 } else { 0.45 });
        }
    }

    // Wooded hills on both sides, leaving a gap for the river.
    let (gap, _) = v.river(v.floor);
    for (k, (rise, haze)) in [(0.25, 0.36), (0.15, 0.20)].into_iter().enumerate() {
        let hill = |x: f64| {
            let d = ((x - gap).abs() / (v.w * 0.55)).min(1.0);
            v.h * rise * smoothstep(0.03 + 0.07 * k as f64, 0.95, d) * (0.75 + 0.5 * vnoise1(x * 0.05 / v.u + 9.0 * k as f64, 80)) + 1.0
        };
        for x in 0..w {
            for y in (v.floor - hill(x as f64)) as i32..=v.floor as i32 {
                land.dab(x, y, mix(scale(pine_col(hash(x, y, 81)), 0.72), SNOW, snow * 0.35), 0.0, haze, 0.05);
            }
        }
        let step = (2.1 + 0.9 * k as f64) * v.u.max(0.7);
        for row in [0.95, 0.60, 0.25] {
            let mut x = 0.0;
            while x < v.w {
                let up = hill(x);
                let r = rng.random_range(0.0..1.0);
                let tall = v.h * (0.045 + 0.022 * k as f64) * rng.random_range(0.75..1.35);
                if up > 2.5 {
                    let foot = v.floor - up * row + tall * 0.45;
                    if season != WINTER && r > 0.70 {
                        land.puff(x, foot.min(v.floor), tall * 0.62, tall * 0.8, x as i32, haze, leaf_col(r * 3.0 % 1.0), 0.0);
                    } else {
                        land.pine(x, foot.min(v.floor + 1.0), tall, x as i32 * 7, haze, pine_col(r), snow);
                    }
                }
                x += step * rng.random_range(0.7..1.4);
            }
        }
    }

    // A thin waterfall on the left hillside feeds the river.
    let fall_x = gap - v.w.min(v.h * 2.0) * 0.085;
    let fall_h = v.h * 0.075;
    for y in 0..fall_h as i32 + 1 {
        let yy = (v.floor - fall_h) as i32 + y;
        for x in -(3.0 * v.u) as i32..=(3.0 * v.u) as i32 {
            if x.abs() as f64 > (1.2 + 1.6 * y as f64 / fall_h) * v.u {
                continue;
            }
            land.dab(fall_x as i32 + x, yy, scale((116, 112, 118), 0.8 + 0.4 * hash(x, y, 82)), 0.3, 0.22, 0.3);
        }
    }

    // The meadow, with dirt banks along the water.
    let grass = grass_color(season);
    for y in v.floor as i32..h {
        let t = v.near(y as f64);
        let (cx, hw) = v.river(y as f64);
        let stretch = 0.30 + 1.2 * t;
        for x in 0..w {
            let off = (x as f64 - cx).abs() - hw;
            let bank = 0.8 + 2.6 * t * v.u + 1.4 * (vnoise1(y as f64 * 0.5 + if (x as f64) < cx { 40.0 } else { 0.0 }, 83) - 0.5);
            let (xs, ys) = (x as f64 / v.u, y as f64 / v.u);
            let col = if off < bank * 0.45 {
                scale(if season == WINTER { (176, 184, 200) } else { (128, 104, 80) }, 0.80 + 0.35 * hash(x, y, 84))
            } else if off < bank {
                scale(if season == WINTER { SNOW } else { (158, 134, 98) }, 0.85 + 0.25 * hash(x, y, 85))
            } else {
                // Soft patches of light and shade, then fine texture.
                let patch = vnoise2(xs * 0.09 / stretch, ys * 0.22, 86);
                let fine = vnoise2(xs * 0.55 / stretch, ys * 0.8, 87);
                let warm = mix(grass, [(168, 200, 92), (150, 178, 74), (198, 146, 66), (206, 218, 238)][season], smoothstep(0.45, 0.85, patch));
                let k = 0.74 + 0.26 * fine + 0.16 * hash(x, y, 88) + 0.10 * patch;
                scale(warm, if season == WINTER { 0.88 + 0.12 * k } else { k })
            };
            land.dab(x, y, col, 0.0, 0.24 * (1.0 - t).powi(3), if season == WINTER { 0.22 } else { 0.08 });
        }
    }

    // Trees down both sides, bigger toward us, leaving the river open.
    let mut trees: Vec<(f64, f64, f64)> = Vec::new();
    let count = ((v.w / v.u / 5.5).clamp(5.0, 60.0) * (0.35 + 0.65 * foliage)) as i32;
    for i in 0..count {
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let near = rng.random_range(0.0f64..1.0).powi(2) * 0.34;
        let y = v.row(near) + 1.0;
        let (lo, hi) = v.meadow(side, y);
        // Crowded at the edges, thinning toward the water.
        let r = rng.random_range(0.0f64..1.0).powf(1.5) * 0.88;
        let x = if side < 0.0 { lo + (hi - lo) * r } else { hi - (hi - lo) * r };
        trees.push((y, x, near));
    }
    trees.sort_by(|a, b| a.0.total_cmp(&b.0));
    for &(y, x, near) in &trees {
        let tall = v.h * (0.12 + 0.48 * near) * rng.random_range(0.8..1.25);
        let haze = 0.20 * (1.0 - near * 2.6).max(0.0);
        let r = rng.random_range(0.0..1.0);
        let seed = rng.random_range(0..9999);
        // A soft shadow at the foot.
        for dx in -(tall * 0.2) as i32..=(tall * 0.2) as i32 {
            if let Some(Some(d)) = land.dabs.get_mut(y as usize * w as usize + (x as i32 + dx).clamp(0, w - 1) as usize) {
                d.col = scale(d.col, 0.72);
            }
        }
        if season != WINTER && r > 0.62 {
            land.puff(x, y, tall * 0.55, tall * 0.78, seed, haze, leaf_col(hash(seed, 1, 89)), 0.0);
        } else {
            land.pine(x, y, tall, seed, haze, pine_col(hash(seed, 2, 89)), snow);
        }
    }

    // Bushes the rabbits can hide in.
    let mut bushes = Vec::new();
    for (side, near, at) in [(-1.0, 0.44, 0.62), (1.0, 0.40, 0.55), (1.0, 0.66, 0.90)] {
        let y = v.row(near);
        let (lo, hi) = v.meadow(side, y);
        let x = if side < 0.0 { lo + (hi - lo) * at } else { lo + (hi - lo) * at };
        let col = if season == WINTER { (96, 88, 84) } else { scale(leaf_col(0.3 + 0.3 * near), 0.85) };
        land.puff(x, y, 8.0 * v.u, 6.0 * v.u, (near * 999.0) as i32, 0.0, col, snow);
        bushes.push((x, y));
    }

    // Stones, in the water and beside it.
    let mut stones = Vec::new();
    for i in 0..9 {
        let y = v.row(0.10 + 0.86 * (i as f64 + rng.random_range(0.0..1.0)) / 9.0);
        let (cx, hw) = v.river(y);
        let side = if chance(&mut rng, 0.5) { 1.0 } else { -1.0 };
        stones.push(Stone { x: cx + side * hw * rng.random_range(0.45..1.05), y, r: v.u * (0.6 + 2.2 * v.near(y)) * rng.random_range(0.6..1.1) });
    }

    // Grass and flowers.
    let mut tufts = Vec::new();
    let area = v.w * (v.h - v.floor);
    for _ in 0..(area / (15.0 * v.u) * foliage).min(6000.0) as usize {
        let near = rng.random_range(0.0f64..1.0).powf(0.75);
        let y = v.row(near);
        let x = rng.random_range(0.0..v.w);
        let (cx, hw) = v.river(y);
        if (x - cx).abs() < hw + 1.5 + 2.6 * near * v.u {
            continue;
        }
        let bright = rng.random_range(0.72..1.28);
        let (col, flower) = match season {
            WINTER => (scale((176, 164, 132), bright), None),
            AUTUMN => (scale((190, 158, 78), bright), None),
            _ => {
                let p = if season == SPRING { 0.24 } else { 0.13 };
                let petal = [(255, 246, 236), (252, 212, 74), (226, 116, 164), (150, 132, 232), (238, 92, 78)][(hash(x as i32 / 14, y as i32 / 9, 90) * 5.0) as usize % 5];
                (scale(grass, bright), chance(&mut rng, p).then_some(petal))
            }
        };
        if season == WINTER && chance(&mut rng, 0.88) {
            continue;
        }
        tufts.push(Tuft { x, y, tall: v.u * (0.9 + 3.4 * near) * rng.random_range(0.6..1.2), col, flower });
    }
    tufts.sort_by(|a, b| a.y.total_cmp(&b.y));

    let (front, leaves) = build_front(v, season, foliage, &mut rng);
    Scene { land, front, stones, tufts, leaves, bushes }
}

/// The trees that frame the view: the big oak on the left with the nest,
/// and tall pines on the right.
fn build_front(v: &Valley, season: usize, foliage: f64, rng: &mut ThreadRng) -> (Paint, Vec<Leaf>) {
    let mut p = Paint::new(v.w as usize, v.h as usize);
    let snowy = season == WINTER;
    let snow = if snowy { 0.7 } else { 0.0 };

    let right = v.w - 1.0;
    let gap = v.crown.min(v.w * 0.09);
    p.pine(right - gap * 1.55, v.row(0.50), v.h * 0.50, 5, 0.0, (52, 100, 62), snow);
    p.pine(right - gap * 0.35, v.row(0.62), v.h * 0.70, 9, 0.0, (46, 92, 58), snow);

    // Dark leaves deep in the crown, so the sky only shows at the edges.
    let (cx, cy, rx, ry) = (v.tree_x + v.crown * 0.16, v.h * 0.15, v.crown * 1.12, v.h * 0.21);
    let shape = |x: f64, y: f64| {
        let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
        dx.hypot(dy) + 0.34 * (vnoise2(x * 0.16 / v.u, y * 0.16 / v.u, 91) - 0.5) + 0.26 * (vnoise2(x * 0.45 / v.u, y * 0.45 / v.u, 103) - 0.5)
    };
    let year = YEAR[season];
    if !snowy {
        for y in 0..(cy + ry * 1.4) as i32 {
            for x in 0..(cx + rx * 1.4) as i32 {
                if shape(x as f64, y as f64) < 0.24 + 0.42 * foliage.min(1.3) {
                    let c = scale(OAK.color(year, 0.5, hash(x / 4, y / 3, 92)), 0.42 + 0.14 * hash(x, y, 93));
                    p.dab(x, y, c, 0.0, 0.0, 0.0);
                }
            }
        }
    }

    // Trunk and branches.
    let base = v.trunk_half(v.h * 0.4);
    let (tx, fork) = (v.tree_x, v.h * 0.42);
    let nest = v.nest();
    let (from, to, r0, r1) = v.branch();
    p.limb(from, to, r0, r1, snowy);
    p.limb((tx, fork - v.h * 0.08), (tx - v.crown * 0.85, v.h * 0.20), base * 0.6, 0.3, snowy);
    p.limb((tx, v.h * 0.26), (tx + v.crown * 0.75, v.h * 0.09), base * 0.55, 0.2, snowy);
    p.limb((tx, v.h * 0.22), (tx - v.crown * 0.45, v.h * 0.03), base * 0.5, 0.2, snowy);
    for y in (v.h * 0.02) as i32..=v.tree_y as i32 {
        let half = v.trunk_half(y as f64) * smoothstep(-0.02, 0.35, y as f64 / v.h).max(0.25);
        let mid = tx + 0.8 * v.u * (y as f64 * 0.07 / v.u).sin();
        for x in (mid - half).round() as i32..=(mid + half).round() as i32 {
            let k = (x as f64 - mid) / half.max(0.5);
            let groove = vnoise2(x as f64 * 0.9 / v.u, y as f64 * 0.16 / v.u, 94);
            p.dab(x, y, scale((112, 86, 66), 0.66 + 0.5 * groove), -k * 0.9, 0.0, 0.25);
        }
    }
    let (hx, hy) = v.hole();
    for dy in -(2.0 * v.u) as i32..=(2.0 * v.u) as i32 {
        for dx in -(1.2 * v.u) as i32..=(1.2 * v.u) as i32 {
            p.dab(hx as i32 + dx, hy as i32 + dy, (34, 24, 22), 0.0, 0.0, 0.0);
        }
    }
    // The nest.
    for dx in -(3.0 * v.u) as i32..=(3.0 * v.u) as i32 {
        for dy in 0..=(1.6 * v.u) as i32 {
            if (dx.abs() as f64) < 3.4 * v.u - dy as f64 {
                p.dab(nest.0 as i32 + dx, nest.1 as i32 + dy, scale((150, 116, 74), 0.7 + 0.5 * hash(dx, dy, 95)), 0.0, 0.0, 0.1);
            }
        }
    }

    let mut leaves = Vec::new();
    let n = if snowy { 0.0 } else { rx * ry * 0.75 / (v.u * v.u) * foliage };
    for _ in 0..n.min(2200.0) as usize {
        let (a, r) = (rng.random_range(0.0..TAU), rng.random_range(0.0f64..1.0).sqrt() * 1.05);
        let (x, y) = (cx + a.cos() * r * rx, cy + a.sin() * r * ry);
        let d = shape(x, y);
        if d > 0.95 || y < -2.0 {
            continue;
        }
        let blossom = season == SPRING && chance(rng, 0.45);
        // Light falls from above and the outside.
        let light = 0.74 + 0.30 * d - 0.22 * (y - cy) / ry + rng.random_range(-0.10..0.10);
        let col = if blossom { BLOSSOM.color(year, 9.0, 0.0) } else { OAK.color(year, 0.5, (vnoise2(x * 0.08, y * 0.1, 96) + rng.random_range(-0.25..0.25)).clamp(0.0, 1.0)) };
        leaves.push(Leaf { x, y, size: v.u * rng.random_range(0.9..1.6), angle: rng.random_range(0.0..TAU), col: scale(col, light), out: d });
    }
    leaves.sort_by(|a, b| b.y.total_cmp(&a.y));
    (p, leaves)
}

// ── Animals ─────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Deer,
    Fawn,
    Rabbit,
    Fox,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Walk,
    Run,
    Eat,
    Drink,
    Look,
    Rest,
    Hide,
}

/// A deer, rabbit or fox on one side of the river.
struct Beast {
    kind: Kind,
    side: f64,
    x: f64,
    y: f64,
    to: (f64, f64),
    /// What to do on arrival.
    then: Act,
    act: Act,
    left: f64,
    /// 1 facing right, -1 left.
    face: f64,
    stride: f64,
    leaving: bool,
    antlers: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum BirdAct {
    Nest,
    Circle,
    Down,
    Peck,
    Home,
}

struct Bird {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    act: BirdAct,
    left: f64,
    to: (f64, f64),
    flap: f64,
    food: bool,
    col: Rgb,
}

#[derive(Clone, Copy, PartialEq)]
enum SquirrelAct {
    Home,
    Down,
    Out,
    Eat,
    Back,
    Up,
}

struct Squirrel {
    x: f64,
    y: f64,
    act: SquirrelAct,
    left: f64,
    to: f64,
    face: f64,
    step: f64,
}

struct Ducks {
    near: f64,
    off: f64,
    young: usize,
}

struct Fall {
    x: f64,
    y: f64,
    vy: f64,
    sway: f64,
    col: Rgb,
    leaf: bool,
}

/// Which parts of the day it is, each 0 or 1.
struct Hours {
    dawn: bool,
    day: bool,
    dusk: bool,
    night: bool,
}

fn hours(phase: f64) -> Hours {
    let p = phase.rem_euclid(1.0);
    Hours { dawn: !(0.10..0.93).contains(&p), day: (0.10..0.45).contains(&p), dusk: (0.45..0.62).contains(&p), night: (0.62..0.93).contains(&p) }
}

pub struct LandscapeMode {
    speed: f64,
    dims: (u16, u16),
    time: f64,
    phase: f64,
    valley: Valley,
    scene: Option<Scene>,

    sky: Layer,
    land: Layer,
    front: Layer,
    relight: f64,
    clouds: Vec<Cloud>,

    beasts: Vec<Beast>,
    fox_in: f64,
    birds: Vec<Bird>,
    /// Seconds the chicks keep begging.
    begging: f64,
    squirrel: Squirrel,
    /// How far the owl has flown in, 0..1.
    owl: f64,
    ducks: Option<Ducks>,
    duck_in: f64,
    /// A jumping fish: place and age.
    fish: Option<(f64, f64, f64)>,
    fish_in: f64,
    rings: Vec<(f64, f64, f64)>,
    flock: Option<(f64, f64, f64)>,
    flock_in: f64,
    falling: Vec<Fall>,

    // User settings (see `params`).
    time_of_day: usize,
    day_length: f64,
    season: usize,
    animals: f64,
    foliage: f64,
    wind: f64,
}

impl LandscapeMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            dims: (0, 0),
            time: 0.0,
            phase: 0.12,
            valley: Valley::new(80, 80),
            scene: None,
            sky: Layer::new(1, 1),
            land: Layer::new(1, 1),
            front: Layer::new(1, 1),
            relight: 0.0,
            clouds: Vec::new(),
            beasts: Vec::new(),
            fox_in: 12.0,
            birds: Vec::new(),
            begging: 0.0,
            squirrel: Squirrel { x: 0.0, y: 0.0, act: SquirrelAct::Home, left: 4.0, to: 0.0, face: 1.0, step: 0.0 },
            owl: 0.0,
            ducks: None,
            duck_in: 6.0,
            fish: None,
            fish_in: 5.0,
            rings: Vec::new(),
            flock: None,
            flock_in: 10.0,
            falling: Vec::new(),
            time_of_day: 0,
            day_length: 240.0,
            season: SUMMER,
            animals: 1.0,
            foliage: 1.0,
            wind: 1.0,
        }
    }

    fn now(&self) -> f64 {
        cycle_phase(self.time_of_day, self.phase)
    }

    fn setup(&mut self, w: u16, h: u16) {
        self.valley = Valley::new(w as usize, h as usize * 2);
        self.clouds = make_clouds(w as usize, (self.valley.floor * 0.8) as i32);
        self.beasts.clear();
        self.birds.clear();
        self.falling.clear();
        self.rings.clear();
        self.ducks = None;
        self.fish = None;
        self.flock = None;
        let (hx, hy) = self.valley.hole();
        self.squirrel = Squirrel { x: hx, y: hy, act: SquirrelAct::Home, left: 4.0, to: 0.0, face: 1.0, step: 0.0 };
        self.scene = None;
    }

    /// Where the light comes from.
    fn sun(&self, lt: &Light) -> Sun {
        let p = self.now().rem_euclid(1.0);
        let around = |at: f64| (1.0 - ((p - at + 0.5).rem_euclid(1.0) - 0.5).abs() / 0.085).max(0.0);
        let x = if lt.night > 0.6 { lt.moon } else { lt.sun }.map_or(0.0, |s| s.0);
        let dir = ((0.60 - x) * 5.0).clamp(-1.0, 1.0);
        // Never quite flat, even with the light straight ahead.
        let dir = if dir >= 0.0 { dir.max(0.55) } else { dir.min(-0.55) };
        Sun { dir, low: around(0.51).max(around(0.0)), moon: smoothstep(0.5, 1.0, lt.night) }
    }

    fn relight(&mut self) {
        let lt = light_at(self.now(), 0.0);
        let sun = self.sun(&lt);
        let v = self.valley;
        let mut sky = Layer::new(v.w as usize, v.h as usize);
        paint_day_sky(&mut sky, v.floor as i32 + 2, &lt, 1.0);
        self.sky = sky;
        if let Some(s) = &self.scene {
            self.land = s.land.light(&lt, &sun);
            self.front = s.front.light(&lt, &sun);
        }
    }

    /// How hard the wind blows at a place: a steady sway and passing gusts.
    fn gust(&self, x: f64) -> f64 {
        let x = x / self.valley.u;
        self.wind * (0.30 * (self.time * 1.5 - x * 0.07).sin() + 0.95 * (self.time * 0.42 - x * 0.022).sin().max(0.0).powi(4))
    }

    // ── Animals: comings and goings ─────────────────────────────────

    fn wanted(&self, kind: Kind) -> usize {
        let hr = hours(self.now());
        let n = match kind {
            Kind::Deer if hr.dawn || hr.dusk => 2.0,
            Kind::Deer => 1.0,
            Kind::Fawn if (hr.dusk || hr.day) && self.season != WINTER => 1.0,
            Kind::Rabbit if hr.dawn || hr.dusk => 3.0,
            Kind::Rabbit if hr.day => 2.0,
            Kind::Rabbit => 1.0,
            _ => 0.0,
        };
        let room = (self.valley.w / self.valley.u / 34.0).max(1.0);
        ((n * self.animals).round() as usize).min(room as usize)
    }

    fn enter(&mut self, kind: Kind, rng: &mut ThreadRng) {
        let v = self.valley;
        let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
        let y = v.row(rng.random_range(0.42..0.74));
        let x = if side < 0.0 { -9.0 * v.u } else { v.w + 9.0 * v.u };
        let mut b = Beast {
            kind,
            side,
            x,
            y,
            to: (x, y),
            then: Act::Look,
            act: Act::Walk,
            left: 0.0,
            face: -side,
            stride: 0.0,
            leaving: false,
            antlers: chance(rng, 0.5),
        };
        self.choose(&mut b, rng);
        self.beasts.push(b);
    }

    /// Pick the next thing for an animal to do.
    fn choose(&self, b: &mut Beast, rng: &mut ThreadRng) {
        let v = self.valley;
        let y = v.row(rng.random_range(0.40..0.78));
        let (lo, hi) = v.meadow(b.side, y);
        let body = if b.kind == Kind::Rabbit { 3.0 } else { 7.0 } * v.body;
        // Keep clear of the big trunk.
        let lo = if b.side < 0.0 { lo + v.tree_x.min((hi - lo) * 0.4) } else { lo };
        let (a, z) = (lo + body, (hi - body).max(lo + body + 1.0));
        b.to = (rng.random_range(a..z), y);
        b.act = Act::Walk;
        b.then = match b.kind {
            Kind::Deer if hours(self.now()).night => Act::Rest,
            Kind::Deer if chance(rng, 0.28) => {
                // Down to the water's edge.
                b.to.0 = if b.side < 0.0 { hi - body * 0.75 } else { lo + body * 0.75 };
                Act::Drink
            }
            Kind::Fox => Act::Look,
            _ => Act::Eat,
        };
    }

    fn update_beasts(&mut self, dt: f64, rng: &mut ThreadRng) {
        let v = self.valley;
        for kind in [Kind::Deer, Kind::Fawn, Kind::Rabbit] {
            let here = self.beasts.iter().filter(|b| b.kind == kind && !b.leaving).count();
            let want = self.wanted(kind);
            if here < want && chance(rng, dt * 0.35) && (kind != Kind::Fawn || self.beasts.iter().any(|b| b.kind == Kind::Deer && !b.leaving)) {
                self.enter(kind, rng);
                if kind == Kind::Fawn {
                    // Beside its mother.
                    let mother = self.beasts.iter().find(|b| b.kind == Kind::Deer && !b.leaving).map(|m| (m.side, m.x, m.y));
                    if let (Some((side, x, y)), Some(f)) = (mother, self.beasts.last_mut()) {
                        f.side = side;
                        f.x = if side < 0.0 { -8.0 * v.u } else { v.w + 8.0 * v.u };
                        f.y = y + 1.0;
                        f.to = (x, y);
                    }
                }
            } else if here > want && chance(rng, dt * 0.2) {
                if let Some(b) = self.beasts.iter_mut().find(|b| b.kind == kind && !b.leaving) {
                    b.leaving = true;
                }
            }
        }

        // The fox comes by at dusk and at night.
        let hr = hours(self.now());
        if self.animals > 0.0 && (hr.dusk || hr.night) {
            self.fox_in -= dt * self.animals;
            if self.fox_in <= 0.0 && !self.beasts.iter().any(|b| b.kind == Kind::Fox) {
                self.enter(Kind::Fox, rng);
                self.fox_in = rng.random_range(25.0..50.0);
            }
        }

        let fox = self.beasts.iter().find(|b| b.kind == Kind::Fox).map(|b| (b.x, b.y, b.side));
        let mother = self.beasts.iter().find(|b| b.kind == Kind::Deer && !b.leaving).map(|b| (b.x, b.y, b.side, b.face, b.act));
        let bushes = self.scene.as_ref().map_or(Vec::new(), |s| s.bushes.clone());
        let mut beasts = std::mem::take(&mut self.beasts);
        for b in &mut beasts {
            b.left -= dt;
            let scare = fox.filter(|f| b.kind != Kind::Fox && f.2 == b.side).map(|f| (f.0, (f.0 - b.x).hypot((f.1 - b.y) * 2.0) / v.u));

            let frightened = b.kind == Kind::Rabbit && scare.is_some_and(|s| s.1 < 46.0);
            if b.leaving && b.act != Act::Hide && !frightened {
                b.act = if b.act == Act::Run { Act::Run } else { Act::Walk };
                b.to = (if b.side < 0.0 { -12.0 * v.u } else { v.w + 12.0 * v.u }, b.y);
                b.then = Act::Look;
            } else if let Some((fx, far)) = scare {
                match b.kind {
                    Kind::Rabbit if far < 46.0 && b.then != Act::Hide => {
                        // Into the nearest bush on this side.
                        let (cx, _) = v.river(b.y);
                        let near = bushes.iter().filter(|p| (p.0 - cx) * b.side > 0.0).min_by(|p, q| (p.0 - b.x).abs().total_cmp(&(q.0 - b.x).abs()));
                        if let Some(&p) = near {
                            b.to = p;
                            b.act = Act::Run;
                            b.then = Act::Hide;
                        }
                    }
                    Kind::Deer | Kind::Fawn if far < 15.0 && b.act != Act::Run => {
                        // A few quick steps away.
                        let (lo, hi) = v.meadow(b.side, b.y);
                        let away = if b.x > fx { 1.0 } else { -1.0 };
                        b.to = ((b.x + away * 22.0 * v.u).clamp(lo + 7.0 * v.u, (hi - 7.0 * v.u).max(lo + 7.0 * v.u)), b.y);
                        b.act = Act::Run;
                        b.then = Act::Look;
                    }
                    Kind::Deer | Kind::Fawn if far < 55.0 && b.act != Act::Run => {
                        b.act = Act::Look;
                        b.left = 1.5;
                        b.face = if fx > b.x { 1.0 } else { -1.0 };
                    }
                    _ => {}
                }
            }

            // A fawn stays by its mother.
            if let (Kind::Fawn, Some((mx, my, side, face, act)), false) = (b.kind, mother, b.leaving) {
                b.side = side;
                let spot = (mx - face * 9.0 * v.u, my + 1.5 * v.u);
                if (spot.0 - b.x).abs() > 5.0 * v.u && b.act != Act::Run {
                    b.to = spot;
                    b.act = Act::Walk;
                    b.then = if act == Act::Rest { Act::Rest } else { Act::Eat };
                }
            }

            match b.act {
                Act::Walk | Act::Run => {
                    let (dx, dy) = (b.to.0 - b.x, b.to.1 - b.y);
                    let d = dx.hypot(dy);
                    let speed = v.u
                        * match (b.kind, b.act) {
                            (Kind::Rabbit, Act::Run) => 26.0,
                            (Kind::Rabbit, _) => 9.0,
                            (Kind::Fox, _) => 11.0,
                            (_, Act::Run) => 24.0,
                            _ => 5.5,
                        };
                    // Rabbits move in hops with rests between.
                    let go = b.kind != Kind::Rabbit || b.act == Act::Run || (b.stride * 0.5).fract() < 0.6;
                    b.stride += dt * if b.act == Act::Run { 3.2 } else { 1.7 };
                    if go {
                        let k = (speed * dt / d.max(0.01)).min(1.0);
                        b.x += dx * k;
                        b.y += dy * k;
                    }
                    // Follow the bank rather than cut through the water.
                    let (lo, hi) = v.meadow(b.side, b.y);
                    let room = if b.kind == Kind::Rabbit { 1.0 } else { 4.0 } * v.body;
                    b.x = if b.side < 0.0 { b.x.min(hi - room) } else { b.x.max(lo + room) };
                    if dx.abs() > 0.3 {
                        b.face = dx.signum();
                    }
                    if d < 0.8 || (dy.abs() < 0.3 && (b.to.0 - b.x).abs() >= dx.abs() && go) {
                        b.act = b.then;
                        b.left = match b.act {
                            Act::Eat => rng.random_range(4.0..9.0),
                            Act::Drink => rng.random_range(4.0..7.0),
                            Act::Rest => rng.random_range(30.0..60.0),
                            Act::Hide => rng.random_range(3.0..6.0),
                            _ => rng.random_range(1.2..3.0),
                        };
                        if b.act == Act::Drink {
                            b.face = -b.side;
                        }
                    }
                }
                Act::Drink => {
                    if chance(rng, dt * 1.6) {
                        self.rings.push((b.x + b.face * 8.5 * v.u, b.y, 0.0));
                    }
                    if b.left <= 0.0 {
                        b.act = Act::Look;
                        b.left = 2.0;
                    }
                }
                Act::Hide => {
                    // Wait until it is quiet again.
                    if fox.is_some_and(|f| f.2 == b.side) {
                        b.left = rng.random_range(2.0..5.0);
                    } else if b.left <= 0.0 {
                        self.choose(b, rng);
                    }
                }
                Act::Eat if b.left <= 0.0 => {
                    b.act = Act::Look;
                    b.left = rng.random_range(1.0..3.0);
                    if chance(rng, 0.3) {
                        b.face = -b.face;
                    }
                }
                Act::Look if b.left <= 0.0 => {
                    if b.kind == Kind::Fox && chance(rng, 0.5) {
                        b.leaving = true;
                    } else if chance(rng, 0.45) && b.kind != Kind::Fox {
                        b.act = Act::Eat;
                        b.left = rng.random_range(3.0..8.0);
                    } else {
                        self.choose(b, rng);
                    }
                }
                Act::Rest if b.left <= 0.0 || !hr.night => self.choose(b, rng),
                _ => {}
            }
        }
        beasts.retain(|b| !(b.leaving && b.act != Act::Hide && (b.x < -10.0 * v.u || b.x > v.w + 10.0 * v.u)));
        beasts.sort_by(|a, b| a.y.total_cmp(&b.y));
        self.beasts = beasts;
    }

    fn update_birds(&mut self, dt: f64, rng: &mut ThreadRng) {
        let v = self.valley;
        let want = if self.animals > 0.0 { ((3.0 * self.animals).round() as usize).clamp(1, 7).min((v.w / 12.0) as usize + 1) } else { 0 };
        let nest = v.nest();
        self.birds.truncate(want);
        while self.birds.len() < want {
            let col = [(74, 122, 206), (214, 92, 64), (232, 186, 72)][self.birds.len() % 3];
            self.birds.push(Bird { x: nest.0, y: nest.1, vx: 0.0, vy: 0.0, act: BirdAct::Nest, left: rng.random_range(1.0..9.0), to: nest, flap: 0.0, food: false, col });
        }
        let hr = hours(self.now());
        let awake = hr.dawn || hr.day;
        self.begging = (self.begging - dt).max(0.0);
        let t = self.time;
        for (i, b) in self.birds.iter_mut().enumerate() {
            b.left -= dt;
            let flying = matches!(b.act, BirdAct::Circle | BirdAct::Down | BirdAct::Home);
            if !awake && b.act != BirdAct::Nest {
                b.act = BirdAct::Home;
            }
            match b.act {
                BirdAct::Nest => {
                    if awake && b.left <= 0.0 {
                        b.act = BirdAct::Circle;
                        b.left = rng.random_range(3.0..8.0);
                    }
                }
                BirdAct::Circle => {
                    let a = t * 0.9 + i as f64 * 2.1;
                    b.to = (v.w * 0.50 + a.cos() * v.w * 0.24, v.h * 0.27 + (a * 1.3).sin() * v.h * 0.10);
                    if b.left <= 0.0 {
                        let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
                        let y = v.row(rng.random_range(0.45..0.85));
                        let (lo, hi) = v.meadow(side, y);
                        b.to = (lo + (hi - lo) * rng.random_range(0.3..0.8), y);
                        b.act = BirdAct::Down;
                    }
                }
                BirdAct::Peck => {
                    if b.left <= 0.0 {
                        b.food = true;
                        b.act = BirdAct::Home;
                    } else if chance(rng, dt * 0.8) {
                        // A hop to the side.
                        b.x += if chance(rng, 0.5) { 1.0 } else { -1.0 } * v.u;
                    }
                }
                BirdAct::Home => b.to = (nest.0 + (i as f64 - 1.0) * 1.5 * v.u, nest.1 - 0.5),
                BirdAct::Down => {}
            }
            if !flying {
                continue;
            }
            let (dx, dy) = (b.to.0 - b.x, b.to.1 - b.y);
            let d = dx.hypot(dy).max(0.01);
            let speed = 21.0 * v.u * (d / (7.0 * v.u)).clamp(0.35, 1.0);
            b.vx += (dx / d * speed - b.vx) * (3.2 * dt).min(1.0);
            b.vy += (dy / d * speed - b.vy) * (3.2 * dt).min(1.0);
            b.x += b.vx * dt;
            // Each wing beat lifts the bird a little.
            b.flap += dt * if b.vy < 1.0 { 15.0 } else { 9.0 };
            b.y += b.vy * dt + b.flap.cos() * 2.4 * v.u * dt;
            if d < 1.8 * v.u && b.act != BirdAct::Circle {
                (b.x, b.y) = b.to;
                (b.vx, b.vy) = (0.0, 0.0);
                if b.act == BirdAct::Down {
                    b.act = BirdAct::Peck;
                    b.left = rng.random_range(3.0..7.0);
                } else {
                    b.act = BirdAct::Nest;
                    b.left = rng.random_range(3.0..8.0);
                    if b.food {
                        self.begging = 2.5;
                        b.food = false;
                    }
                }
            }
        }

        // A flock crossing far away.
        self.flock_in -= dt;
        if self.flock_in <= 0.0 && self.flock.is_none() && awake && self.animals > 0.0 {
            let dir = if chance(rng, 0.5) { 1.0 } else { -1.0 };
            self.flock = Some((if dir > 0.0 { -14.0 } else { v.w + 14.0 }, v.h * rng.random_range(0.10..0.24), dir));
            self.flock_in = rng.random_range(35.0..70.0);
        }
        if let Some(f) = &mut self.flock {
            f.0 += f.2 * 7.0 * v.u * dt;
            if f.0 < -20.0 * v.u - 14.0 || f.0 > v.w + 20.0 * v.u + 14.0 {
                self.flock = None;
            }
        }
    }

    fn update_squirrel(&mut self, dt: f64, rng: &mut ThreadRng) {
        let v = self.valley;
        let hr = hours(self.now());
        let up = self.animals > 0.0 && (hr.day || hr.dawn);
        let (hx, hy) = v.hole();
        let ground = v.tree_y - 0.5;
        let s = &mut self.squirrel;
        s.left -= dt;
        match s.act {
            SquirrelAct::Home => {
                (s.x, s.y) = (hx, hy);
                if up && s.left <= 0.0 {
                    s.act = SquirrelAct::Down;
                }
            }
            SquirrelAct::Down | SquirrelAct::Up => {
                // Short dashes with pauses, circling the trunk.
                s.step += dt;
                let go = (s.step * 0.9).fract() < 0.7;
                let dir = if s.act == SquirrelAct::Down { 1.0 } else { -1.0 };
                if go {
                    s.y += dir * 13.0 * v.u * dt;
                }
                s.x = v.tree_x + v.trunk_half(s.y) * (s.y * 0.25 / v.u).sin();
                if dir > 0.0 && s.y >= ground {
                    s.y = ground;
                    let (_, hi) = v.meadow(-1.0, ground);
                    s.to = v.tree_x + (hi - v.tree_x) * rng.random_range(0.3..0.85);
                    s.act = SquirrelAct::Out;
                } else if dir < 0.0 && s.y <= hy {
                    s.act = SquirrelAct::Home;
                    s.left = rng.random_range(6.0..16.0);
                }
            }
            SquirrelAct::Out | SquirrelAct::Back => {
                let to = if s.act == SquirrelAct::Out { s.to } else { v.tree_x };
                s.step += dt;
                s.face = (to - s.x).signum();
                if (s.step * 1.1).fract() < 0.65 {
                    s.x += s.face * (17.0 * v.u * dt).min((to - s.x).abs());
                }
                if (to - s.x).abs() < 0.6 {
                    if s.act == SquirrelAct::Out {
                        s.act = SquirrelAct::Eat;
                        s.left = rng.random_range(4.0..8.0);
                    } else {
                        s.act = SquirrelAct::Up;
                    }
                }
            }
            SquirrelAct::Eat => {
                if s.left <= 0.0 || !up {
                    let (_, hi) = v.meadow(-1.0, ground);
                    if up && chance(rng, 0.45) {
                        s.to = v.tree_x + (hi - v.tree_x) * rng.random_range(0.3..0.85);
                        s.act = SquirrelAct::Out;
                    } else {
                        s.act = SquirrelAct::Back;
                    }
                }
            }
        }
    }

    fn update_water_life(&mut self, dt: f64, rng: &mut ThreadRng) {
        let v = self.valley;
        let hr = hours(self.now());
        self.duck_in -= dt * self.animals;
        if self.duck_in <= 0.0 && self.ducks.is_none() && (hr.dawn || hr.day) {
            let young = if self.season == WINTER { 0 } else { rng.random_range(2..=4) };
            self.ducks = Some(Ducks { near: 0.16, off: rng.random_range(-0.35..0.35), young });
            self.duck_in = rng.random_range(30.0..60.0);
        }
        if let Some(d) = &mut self.ducks {
            d.near += dt * (0.012 + 0.022 * d.near);
            if d.near > 1.35 || self.animals == 0.0 {
                self.ducks = None;
            }
        }

        self.fish_in -= dt * self.animals;
        if self.fish_in <= 0.0 && self.season != WINTER {
            let y = v.row(rng.random_range(0.35..0.92));
            let (cx, hw) = v.river(y);
            self.fish = Some((cx + hw * rng.random_range(-0.5..0.5), y, 0.0));
            self.fish_in = rng.random_range(7.0..18.0);
        }
        if let Some((x, y, age)) = self.fish {
            if age == 0.0 {
                self.rings.push((x - 3.0 * v.u, y, 0.0));
            }
            self.fish = Some((x, y, age + dt));
            if age + dt > 0.9 {
                self.rings.push((x + 3.0 * v.u, y, 0.0));
                self.fish = None;
            }
        }
        for r in &mut self.rings {
            r.2 += dt;
        }
        self.rings.retain(|r| r.2 < 1.6);
        if self.rings.len() > 40 {
            self.rings.drain(..self.rings.len() - 40);
        }
    }

    /// Leaves in autumn, petals in spring, snow in winter.
    fn update_falling(&mut self, dt: f64, rng: &mut ThreadRng) {
        let v = self.valley;
        let blow = self.gust(v.tree_x).max(0.0);
        if self.season == WINTER {
            if chance(rng, dt * v.w * 0.10) && self.falling.len() < 500 {
                self.falling.push(Fall { x: rng.random_range(-10.0..v.w), y: -1.0, vy: rng.random_range(5.0..11.0) * v.u, sway: rng.random_range(0.0..TAU), col: (240, 244, 252), leaf: false });
            }
        } else if chance(rng, dt * [1.0, 0.12, 1.8, 0.0][self.season] * (0.4 + 2.0 * blow)) {
            if let Some(l) = self.scene.as_ref().filter(|s| !s.leaves.is_empty()).map(|s| &s.leaves[rng.random_range(0..s.leaves.len())]) {
                let petal = self.season == SPRING;
                let col = if petal { BLOSSOM.spring } else { l.col };
                self.falling.push(Fall { x: l.x, y: l.y, vy: rng.random_range(4.0..7.0) * v.u, sway: rng.random_range(0.0..TAU), col, leaf: true });
            }
        }
        for i in 0..self.falling.len() {
            let push = self.gust(self.falling[i].x);
            let f = &mut self.falling[i];
            f.sway += dt * 2.4;
            f.x += (push * 9.0 + f.sway.sin() * 3.0) * v.u * dt;
            f.y += f.vy * dt;
        }
        self.falling.retain(|f| f.y < v.h * if f.leaf { 0.94 } else { 1.0 } && f.x < v.w + 6.0);
    }
}

// ── Sprites ─────────────────────────────────────────────────────────

// Letters are looked up in `fur`. All face right.
const DEER_UP: &[&str] = &[
    ".........c...",
    "........bb...",
    "........bbkb.",
    "........bbbbn",
    ".......bbb...",
    "wbbbbbbbbb...",
    "wbbbbbbbbb...",
    ".bbbbbbbbd...",
];
const DEER_DOWN: &[&str] = &[
    "wbbbbbbbb....",
    "wbbbbbbbbbb..",
    ".bbbbbbbbbbb.",
];
/// Head of a grazing deer: drawn over the legs, in front of them.
const DEER_LEGS: [&[&str]; 3] = [
    &[".db....db....", ".d.b...d.b...", ".l.l...l.l..."],
    &[".bd....bd....", "..bd...dbb...", "..ll....ll..."],
    &[".bd....bd....", ".b.d...b.d...", ".l..l.l..l..."],
];
const DEER_HEAD_DOWN: &[&str] = &[".........cbb.", "..........bkb", "...........bn"];
const DEER_REST: &[&str] = &[".........c...", "........bb...", "........bbkb.", "........bbbbn", "..bbbbbbbb...", ".bbbbbbbbb...", "wbbbbbbbbbdd.", ".ddd..ddd...."];
const ANTLERS: &[&str] = &[".......h..h..", ".......hh.hh.", "........h.h.."];

const RABBIT: &[&str] = &["...ee", "...b.", "..bbk", "wbbbb", ".b.bb"];
const RABBIT_HOP: &[&str] = &["..ee.", "...bk", ".bbbb", "wbb.b", "b...."];
const RABBIT_EAT: &[&str] = &["..ee.", ".bbb.", "wbbbk", ".bbbb"];

const FOX: [&[&str]; 2] = [
    &[".........o.o.", ".........ooo.", "t........ookn", "ttt.ooooooww.", ".ttooooooow..", "...oooooow...", "...d.d..d.d..", "...d.d..d.d.."],
    &[".........o.o.", ".........ooo.", ".........ookn", ".tt.ooooooww.", "tttooooooow..", "...oooooow...", "....dd...dd..", "...d..d.d..d."],
];

const SQUIRREL: &[&str] = &["tt....", "ttt.bk", ".ttbbb", "..bbw.", "..b.b."];
const SQUIRREL_EAT: &[&str] = &[".tt.b.", "ttt.bk", "tt.bbn", ".tbbw.", "..bb.."];
const SQUIRREL_CLIMB: &[&str] = &[".t.", "tt.", ".b.", "bbb", ".b.", "bkb"];

const DUCK: &[&str] = &["....gg.", "....gky", "b..ww..", "bbbbbb.", ".bbbb.."];
const OWL: &[&str] = &["b...b", "bbbbb", "ykbyk", "bbnbb", "bwwwb", "bwwwb", ".bbb.", ".y.y."];
const OWL_BLINK: &[&str] = &["b...b", "bbbbb", "dbbdb", "bbnbb", "bwwwb", "bwwwb", ".bbb.", ".y.y."];
const PERCHED: &[&str] = &[".bk", "bbn", "bw."];
const PECKING: &[&str] = &["bb.", ".bk", "..n"];

/// Draw letters as pixels: centred on x, standing on y, scaled by `f`.
fn sprite(c: &mut Canvas, rows: &[&str], x: f64, y: f64, f: f64, face: f64, col: impl Fn(u8) -> Option<Rgb>) {
    let (sw, sh) = (rows[0].len() as f64, rows.len() as f64);
    let (w, h) = ((sw * f).round().max(1.0) as i32, (sh * f).round().max(1.0) as i32);
    let (x0, y0) = ((x - w as f64 / 2.0).round() as i32, y.round() as i32 - h + 1);
    for py in 0..h {
        let row = rows[((py as f64 + 0.5) / h as f64 * sh) as usize % rows.len()].as_bytes();
        for px in 0..w {
            let sx = ((px as f64 + 0.5) / w as f64 * sw) as usize;
            let sx = if face < 0.0 { row.len() - 1 - sx.min(row.len() - 1) } else { sx.min(row.len() - 1) };
            if let Some(k) = col(row[sx]) {
                c.set(x0 + px, y0 + py, k);
            }
        }
    }
}

/// Coat colours: body `b`, dark `d`, light `w`, legs `l`, and so on.
fn fur(k: u8, body: Rgb, light: Rgb) -> Option<Rgb> {
    Some(match k {
        b'b' => body,
        b'd' => scale(body, 0.70),
        b'l' => scale(body, 0.48),
        b'c' | b'e' => scale(body, 0.86),
        b'w' => light,
        b'k' | b'n' => (28, 22, 24),
        b'h' => (206, 184, 146),
        b't' => scale(body, 1.18),
        b'y' => (246, 190, 60),
        _ => return None,
    })
}

// ── Drawing ─────────────────────────────────────────────────────────

impl LandscapeMode {
    fn paint(&self, scene: &Scene) -> Canvas {
        let v = self.valley;
        let lt = light_at(self.now(), 0.0);
        let mut c = Canvas::from_layer(&self.sky);
        paint_night_stars(&mut c, v.floor as i32, self.time, lt.night);
        paint_clouds(&mut c, &self.clouds, (v.floor * 0.85) as i32, &lt.pal);
        if let Some((x, y, dir)) = self.flock {
            for i in 0..7i32 {
                let k = (i - 3) as f64;
                let (bx, by) = (x - dir * k.abs() * 3.2 * v.u, y + k * 1.7 * v.u);
                let s = (self.time * 7.0 + i as f64 * 0.8).sin();
                let col = mix((40, 44, 60), lt.pal.haze, 0.35);
                c.put(bx, by, col, 0.9);
                c.put(bx - 1.0, by - s, col, 0.7);
                c.put(bx + 1.0, by - s, col, 0.7);
            }
        }
        c.stamp(&self.land);
        self.paint_fall(&mut c, &lt);
        self.paint_river(&mut c, scene, &lt);
        self.paint_mist(&mut c, &lt);

        // Grass and animals, back to front.
        let creature = |col: Rgb| mix(lt.pal.lit(col), mix(col, (120, 140, 190), 0.5), 0.20 * lt.night);
        let mut next = self.beasts.iter().peekable();
        let mut front = false;
        let front_at = v.row(0.62);
        for t in &scene.tufts {
            while next.peek().is_some_and(|b| b.y <= t.y) {
                if let Some(b) = next.next() {
                    self.paint_beast(&mut c, b, &creature);
                }
            }
            if !front && t.y > front_at {
                c.stamp(&self.front);
                front = true;
            }
            self.paint_tuft(&mut c, t, &lt);
        }
        if !front {
            c.stamp(&self.front);
        }
        for b in next {
            self.paint_beast(&mut c, b, &creature);
        }

        self.paint_crown(&mut c, scene, &lt);
        self.paint_small(&mut c, &lt, &creature);
        for f in &self.falling {
            let col = lt.pal.lit(f.col);
            c.put(f.x, f.y, col, if f.leaf { 0.95 } else { 0.8 });
            if f.leaf && f.sway.sin() > 0.0 && v.u > 0.8 {
                c.put(f.x + 1.0, f.y, scale(col, 0.85), 0.9);
            }
        }
        c
    }

    /// The falling water on the hillside.
    fn paint_fall(&self, c: &mut Canvas, lt: &Light) {
        let v = self.valley;
        let (gap, hw) = v.river(v.floor);
        let x0 = gap - v.w.min(v.h * 2.0) * 0.085;
        let tall = v.h * 0.075;
        for i in 0..=tall as i32 {
            let y = v.floor - tall + i as f64;
            for dx in 0..=(0.9 * v.u) as i32 {
                let run = hash(dx, ((i as f64 / v.u - self.time * 11.0).floor()) as i32, 97);
                let col = mix(lt.pal.foam, lt.pal.sea_far, run * 0.5);
                c.blend(x0 as i32 + dx, y as i32, col, 0.92);
            }
        }
        // Along the foot of the hill to the river.
        for x in x0 as i32..=(gap + hw) as i32 {
            c.blend(x, v.floor as i32, lt.pal.sea_far, 0.85);
        }
        c.disk(x0, v.floor, 1.8 * v.u, lt.pal.foam, 0.28 + 0.08 * (self.time * 3.0).sin());
    }

    fn paint_river(&self, c: &mut Canvas, scene: &Scene, lt: &Light) {
        let v = self.valley;
        let t = self.time;
        let above = c.pix.clone();
        let wide = c.w;
        let ice = self.season == WINTER;
        let bright = lt.moon.filter(|_| lt.night > 0.5).or(lt.sun).map(|s| s.0 * v.w);
        for y in v.floor as i32..v.h as i32 {
            let near = v.near(y as f64);
            let (cx, hw) = v.river(y as f64);
            // The mirror image, squeezed to fit, wavering more up close.
            let from = v.floor - 1.0 - (y as f64 - v.floor) * (v.floor / (v.h - v.floor)) * 0.96;
            let slide = (1.4 * (y as f64 * 0.9 / v.u - t * 2.2).sin() + 0.8 * (y as f64 * 0.37 / v.u + t * 1.3).sin()) * (0.3 + 1.5 * near) * v.u;
            for x in (cx - hw).round() as i32..=(cx + hw).round() as i32 {
                if x < 0 || x >= wide as i32 {
                    continue;
                }
                let k = (x as f64 - cx) / hw.max(0.5);
                let sx = (x as f64 + slide).clamp(0.0, v.w - 1.0) as usize;
                let sy = from.clamp(0.0, v.h - 1.0) as usize;
                let mirror = above[sy * wide + sx];
                let deep = mix(lt.pal.sea_far, lt.pal.sea_near, 0.35 + 0.5 * near);
                let mut col = mix(mirror, deep, 0.30 + 0.14 * near);
                // Ripples run downstream, long and flat.
                let run = vnoise2(x as f64 * (0.30 - 0.17 * near) / v.u + 9.0 * near, (y as f64 / v.u - t * (1.2 + 2.6 * near)) * (0.95 - 0.35 * near), 98);
                if run > 0.70 {
                    col = mix(col, lt.pal.crest, 0.42 * smoothstep(0.70, 0.90, run));
                } else if run < 0.26 {
                    col = scale(col, 0.88);
                }
                if let Some(bx) = bright {
                    let off = (x as f64 - bx).abs() / ((1.5 + 9.0 * near) * v.u);
                    if off < 1.0 && hash(x, y, (t * 6.0) as u32) > 0.80 + 0.18 * off {
                        col = mix(col, lt.pal.glitter, 0.75);
                    }
                }
                // Shade under the banks.
                if k.abs() > 0.88 {
                    col = scale(col, 0.80);
                }
                if ice {
                    let rim = 0.66 + 0.26 * vnoise1(y as f64 * 0.22 / v.u + if k < 0.0 { 30.0 } else { 0.0 }, 99);
                    if k.abs() > rim {
                        col = mix(col, lt.pal.lit((206, 222, 238)), 0.86);
                    }
                }
                c.set(x, y, col);
            }
        }

        for s in &scene.stones {
            // Foam curls round the upstream side.
            let wash = 0.35 + 0.15 * (t * 3.0 + s.x).sin();
            for a in 0..14 {
                let a = PI + PI * a as f64 / 13.0;
                c.put(s.x + a.cos() * (s.r + 1.0) * 1.5, s.y - s.r * 0.2 + a.sin() * (s.r * 0.7 + 0.5), lt.pal.foam, wash);
            }
            let reach = (s.r * 1.6).ceil() as i32;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let d = (dx as f64 / 1.45).hypot(dy as f64);
                    if d <= s.r && dy as f64 <= s.r * 0.45 {
                        let up = -dy as f64 / s.r.max(0.5);
                        let col = scale((138, 134, 136), 0.72 + 0.34 * up + 0.14 * hash(dx, dy, s.x as u32));
                        let col = if ice && up > 0.3 { SNOW } else { col };
                        c.set((s.x + dx as f64) as i32, (s.y + dy as f64) as i32, lt.pal.lit(col));
                    }
                }
            }
        }

        for &(x, y, age) in &self.rings {
            let (r, a) = ((0.8 + 3.8 * age) * v.u, 0.6 * (1.0 - age / 1.6));
            for i in 0..22 {
                let q = TAU * i as f64 / 22.0;
                let (px, py) = (x + q.cos() * r, y + q.sin() * r * 0.4);
                let (cx, hw) = v.river(py);
                if (px - cx).abs() < hw {
                    c.put(px, py, lt.pal.foam, a);
                }
            }
        }
        if let Some((x, y, age)) = self.fish {
            let q = age / 0.9;
            let (fx, fy) = (x + (q - 0.5) * 6.0 * v.u, y - (q * PI).sin() * 5.5 * v.u);
            let (dx, dy) = (1.0, -(q * PI).cos() * 0.9);
            for i in 0..(3.0 * v.u).ceil() as i32 {
                let k = i as f64;
                c.put(fx - dx * k, fy - dy * k, lt.pal.lit(if i == 0 { (236, 200, 170) } else { (178, 196, 212) }), 1.0);
            }
        }
        if let Some(d) = &self.ducks {
            for i in (0..=d.young).rev() {
                let near = d.near - 0.062 * i as f64 - if i > 0 { 0.03 } else { 0.0 };
                if near < 0.10 || near > 1.2 {
                    continue;
                }
                let y = v.row(near);
                let (cx, hw) = v.river(y);
                let x = cx + d.off * hw + (t * 0.9 + i as f64).sin() * 0.8;
                let y = y + 0.4 * (t * 2.2 + i as f64).sin();
                let f = v.u * (0.35 + 0.75 * near);
                if i == 0 {
                    for q in 1..5 {
                        c.put(x - q as f64 * f, y - q as f64 * 0.7 * f, lt.pal.foam, 0.30);
                        c.put(x + q as f64 * f, y - q as f64 * 0.7 * f, lt.pal.foam, 0.30);
                    }
                    sprite(c, DUCK, x, y, f, if d.off > 0.0 { -1.0 } else { 1.0 }, |k| match k {
                        b'g' => Some(lt.pal.lit((44, 128, 84))),
                        _ => fur(k, (140, 112, 88), (236, 236, 232)).map(|q| lt.pal.lit(q)),
                    });
                } else {
                    let yellow = lt.pal.lit((240, 206, 92));
                    c.put(x, y, yellow, 1.0);
                    if f > 0.6 {
                        c.put(x + 1.0, y, yellow, 1.0);
                        c.put(x + 1.0, y - 1.0, yellow, 1.0);
                    }
                }
            }
        }
    }

    /// Morning mist lying in the valley.
    fn paint_mist(&self, c: &mut Canvas, lt: &Light) {
        let v = self.valley;
        let p = self.now().rem_euclid(1.0);
        let d = ((p - 0.01 + 0.5).rem_euclid(1.0) - 0.5).abs();
        let thick = smoothstep(0.12, 0.03, d) + 0.22 * lt.night;
        if thick <= 0.01 {
            return;
        }
        let col = mix(lt.pal.haze, (236, 232, 238), 0.45 * (1.0 - lt.night));
        for y in (v.floor - v.h * 0.10) as i32..(v.floor + v.h * 0.16) as i32 {
            let band = 1.0 - ((y as f64 - v.floor - v.h * 0.02) / (v.h * 0.13)).abs().min(1.0);
            for x in 0..c.w as i32 {
                let n = vnoise2(x as f64 * 0.045 / v.u - self.time * 0.05, y as f64 * 0.16 / v.u + self.time * 0.02, 100);
                c.blend(x, y, col, thick * band * (0.15 + 0.75 * n));
            }
        }
    }

    fn paint_tuft(&self, c: &mut Canvas, t: &Tuft, lt: &Light) {
        let lean = self.gust(t.x) * t.tall * 0.55;
        let n = t.tall.round().max(1.0) as i32;
        let near = self.valley.near(t.y);
        let base = mix(lt.pal.lit(t.col), lt.pal.haze, 0.22 * (1.0 - near).powi(3));
        let blades: &[f64] = if t.tall > 2.6 { &[-1.0, 0.0, 1.0] } else { &[0.0] };
        for &b in blades {
            let short = if b == 0.0 { 0 } else { 1 };
            for i in 0..n - short {
                let k = (i + 1) as f64 / n as f64;
                c.put(t.x + b * (0.6 + 0.9 * k) + lean * k * k, t.y - i as f64, scale(base, 0.70 + 0.50 * k), 0.9);
            }
        }
        if let Some(f) = t.flower {
            let (x, y) = (t.x + lean, t.y - n as f64);
            let col = lt.pal.lit(f);
            c.put(x, y, col, 1.0);
            if t.tall > 3.0 {
                for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, -1.0)] {
                    c.put(x + dx, y + dy, scale(col, 0.92), 1.0);
                }
                c.put(x, y, lt.pal.lit((250, 214, 96)), 1.0);
            }
        }
    }

    fn paint_beast(&self, c: &mut Canvas, b: &Beast, light: &impl Fn(Rgb) -> Rgb) {
        if b.act == Act::Hide {
            return;
        }
        let u = self.valley.body;
        let moving = matches!(b.act, Act::Walk | Act::Run);
        let f = u * if b.kind == Kind::Fawn { 0.66 } else { 1.0 };
        let half = if b.kind == Kind::Rabbit { 2.5 } else { 5.0 } * f;
        for dx in -half as i32..=half as i32 {
            c.blend(b.x as i32 + dx, b.y.round() as i32 + 1, (10, 16, 14), 0.30);
        }
        match b.kind {
            Kind::Deer | Kind::Fawn => {
                let winter = self.season == WINTER;
                let coat = if winter { (142, 122, 104) } else { (176, 118, 72) };
                let ink = |k: u8| fur(k, coat, (240, 232, 220)).map(light);
                if b.act == Act::Rest {
                    sprite(c, DEER_REST, b.x, b.y, f, b.face, ink);
                    return;
                }
                let step = if moving { 1 + (b.stride * 2.0) as usize % 2 } else { 0 };
                sprite(c, DEER_LEGS[step], b.x, b.y, f, b.face, ink);
                let top = b.y.round() - (3.0 * f).round();
                if matches!(b.act, Act::Eat | Act::Drink) {
                    sprite(c, DEER_DOWN, b.x, top, f, b.face, ink);
                    let nod = if (self.time * 1.3 + b.x).sin() > 0.4 { 1.0 } else { 0.0 };
                    sprite(c, DEER_HEAD_DOWN, b.x + b.face * f, b.y - nod, f, b.face, ink);
                } else {
                    sprite(c, DEER_UP, b.x, top, f, b.face, ink);
                    if b.antlers && b.kind == Kind::Deer {
                        sprite(c, ANTLERS, b.x + b.face * f, top - (7.0 * f).round(), f, b.face, ink);
                    }
                }
            }
            Kind::Rabbit => {
                let coat = if self.season == WINTER { (214, 210, 208) } else { (158, 134, 112) };
                let ink = |k: u8| fur(k, coat, (250, 248, 246)).map(light);
                if moving {
                    let hop = (b.stride * 0.5).fract();
                    let q = if b.act == Act::Run { (b.stride * 1.4).fract() } else { (hop / 0.6).min(1.0) };
                    let up = (q * PI).sin().max(0.0) * 2.6 * u;
                    sprite(c, if up > 0.8 * u { RABBIT_HOP } else { RABBIT }, b.x, b.y - up, f, b.face, ink);
                } else {
                    let chew = b.act == Act::Eat && (self.time * 2.0 + b.x).sin() > -0.5;
                    sprite(c, if chew { RABBIT_EAT } else { RABBIT }, b.x, b.y, f, b.face, ink);
                }
            }
            Kind::Fox => {
                let step = if moving { (b.stride * 3.0) as usize % 2 } else { 0 };
                sprite(c, FOX[step], b.x, b.y, f, b.face, |k| match k {
                    b'o' => Some(light((222, 112, 48))),
                    b't' => Some(light(if (self.time * 2.0).sin() > 0.0 { (238, 140, 70) } else { (228, 126, 60) })),
                    b'd' => Some(light((66, 44, 40))),
                    _ => fur(k, (222, 112, 48), (246, 236, 226)).map(light),
                });
            }
        }
    }

    fn paint_crown(&self, c: &mut Canvas, scene: &Scene, lt: &Light) {
        for l in &scene.leaves {
            let g = self.gust(l.x + l.y * 0.8);
            let (dx, dy) = (g * l.out * 2.1 * self.valley.u, g.abs() * l.out * 0.4);
            let flutter = 0.35 * (self.time * 2.6 + l.angle * 3.0).sin() * self.wind;
            OAK.paint(c, l.x + dx, l.y + dy, l.size, l.angle + flutter, lt.pal.lit(l.col), 0.95);
        }
    }

    /// Birds, squirrel, owl, butterflies and fireflies.
    fn paint_small(&self, c: &mut Canvas, lt: &Light, light: &impl Fn(Rgb) -> Rgb) {
        let v = self.valley;
        let u = v.u;
        let t = self.time;
        let hr = hours(self.now());
        let nest = v.nest();

        // Chicks stretch up and gape when food arrives.
        if self.animals > 0.0 && matches!(self.season, SPRING | SUMMER) {
            for i in 0..3 {
                let up = if self.begging > 0.0 { 1.0 + (t * 11.0 + i as f64 * 2.0).sin().max(0.0) } else { 0.0 } * u;
                let x = nest.0 + (i as f64 - 1.0) * 2.0 * u;
                for q in 0..=up as i32 {
                    c.put(x, nest.1 - 1.0 - q as f64, light((196, 170, 130)), 1.0);
                }
                if self.begging > 0.0 {
                    c.put(x, nest.1 - 2.0 - up, light((255, 176, 60)), 1.0);
                }
            }
        }

        for b in &self.birds {
            let ink = |k: u8| match k {
                b'n' => Some(light((240, 170, 60))),
                _ => fur(k, b.col, (244, 232, 214)).map(light),
            };
            match b.act {
                BirdAct::Nest => {
                    if hr.dawn || hr.day {
                        sprite(c, PERCHED, b.x, nest.1 - 0.5, u, if b.x > nest.0 { 1.0 } else { -1.0 }, ink);
                    }
                }
                BirdAct::Peck => {
                    let peck = (t * 3.4 + b.to.0).sin() > 0.35;
                    sprite(c, if peck { PECKING } else { PERCHED }, b.x, b.y, u, if (b.to.0 as i32) % 2 == 0 { 1.0 } else { -1.0 }, ink);
                }
                _ => {
                    // Wings follow a sine: long smooth lift, body bobbing.
                    let dir = if b.vx < 0.0 { -1.0 } else { 1.0 };
                    let s = b.flap.sin();
                    let n = (2.6 * u).round().max(2.0) as i32;
                    for i in 0..=(1.6 * u) as i32 {
                        c.put(b.x - dir * i as f64, b.y, light(b.col), 1.0);
                    }
                    c.put(b.x + dir, b.y - 0.4, light(mix(b.col, (255, 255, 255), 0.25)), 1.0);
                    for i in 1..=n {
                        let k = i as f64 / n as f64;
                        let y = b.y - s * k * 2.4 * u;
                        c.put(b.x - dir * i as f64 * 0.75, y, light(scale(b.col, 0.78)), 1.0);
                        c.put(b.x + dir * i as f64 * 0.35, y - 0.4, light(scale(b.col, 1.12)), 0.9);
                    }
                    if b.food {
                        c.put(b.x + dir * 2.0, b.y, light((236, 150, 130)), 1.0);
                    }
                }
            }
        }

        let s = &self.squirrel;
        let ink = |k: u8| match k {
            b'n' => Some(light((126, 84, 44))),
            _ => fur(k, (184, 96, 52), (244, 226, 204)).map(light),
        };
        match s.act {
            SquirrelAct::Home => {
                if self.animals > 0.0 && (hr.day || hr.dawn) && (t * 0.5).sin() > 0.2 {
                    // Peeking out.
                    c.put(s.x, s.y, light((184, 96, 52)), 1.0);
                    c.put(s.x + 1.0, s.y, (24, 18, 18), 1.0);
                }
            }
            SquirrelAct::Down => sprite(c, SQUIRREL_CLIMB, s.x, s.y + 2.0 * u, u, 1.0, ink),
            SquirrelAct::Up => {
                let flipped: Vec<&str> = SQUIRREL_CLIMB.iter().rev().copied().collect();
                sprite(c, &flipped, s.x, s.y + 2.0 * u, u, 1.0, ink);
            }
            SquirrelAct::Eat => sprite(c, SQUIRREL_EAT, s.x, s.y, u, s.face, ink),
            _ => {
                let hop = ((s.step * 1.1).fract() / 0.65 * TAU).sin().max(0.0) * 1.5 * u;
                sprite(c, SQUIRREL, s.x, s.y - hop, u, s.face, ink);
            }
        }

        if self.owl > 0.0 {
            let to = v.perch();
            let q = smoothstep(0.0, 1.0, self.owl);
            let (x, y) = (v.w * 1.06 + (to.0 - v.w * 1.06) * q, v.h * 0.16 + (to.1 - v.h * 0.16) * q + (q * PI).sin() * v.h * 0.05);
            let coat = (150, 122, 96);
            if self.owl >= 1.0 {
                let blink = (t * 0.7).sin() > 0.965 || (t * 0.31).sin() > 0.98;
                sprite(c, if blink { OWL_BLINK } else { OWL }, x, y, u, if (t * 0.13).sin() > 0.0 { 1.0 } else { -1.0 }, |k| match k {
                    b'y' => Some((250, 206, 84)),
                    _ => fur(k, coat, (214, 196, 170)).map(light),
                });
            } else {
                let s = (t * 5.0).sin();
                for i in -(6.0 * u) as i32..=(6.0 * u) as i32 {
                    let k = (i as f64 / (6.0 * u)).abs();
                    c.put(x + i as f64, y - s * k * 3.4 * u, light(scale(coat, 1.1 - 0.3 * k)), 1.0);
                    c.put(x + i as f64 * 0.6, y - s * k * 2.0 * u + 1.0, light(scale(coat, 0.8)), 1.0);
                }
            }
        }

        let warm = matches!(self.season, SPRING | SUMMER);
        if warm && self.animals > 0.0 {
            let n = (4.0 * self.animals) as i32;
            for i in 0..n.min(9) * (hr.day as i32) {
                let k = i as f64;
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let y = v.row(0.55 + 0.32 * hash(i, 1, 101)) - (3.0 + 2.0 * (t * 1.9 + k).sin()) * u;
                let (lo, hi) = v.meadow(side, y);
                let x = lo + (hi - lo) * (0.5 + 0.34 * (t * 0.23 + k * 1.7).sin()) + (t * 2.3 + k).sin() * 2.0;
                let col = light([(250, 246, 220), (252, 176, 60), (134, 178, 250)][i as usize % 3]);
                let open = (t * 13.0 + k).sin() > -0.2;
                c.put(x, y, col, 1.0);
                if open {
                    c.put(x - 1.0, y - 1.0, col, 0.9);
                    c.put(x + 1.0, y - 1.0, col, 0.9);
                }
            }
            let glow = smoothstep(0.55, 1.0, lt.night);
            for i in 0..(18.0 * self.animals) as i32 {
                let k = i as f64;
                let x = v.w * hash(i, 2, 102) + 7.0 * u * (t * 0.31 + k * 2.4).sin();
                let y = v.row(0.12 + 0.8 * hash(i, 3, 102)) + 3.0 * u * (t * 0.47 + k).sin() - 3.0 * u;
                let on = (t * 1.3 + k * 1.9).sin().max(0.0).powi(2) * glow;
                if on > 0.05 {
                    c.disk(x, y, 1.6 * u.max(0.8), (190, 240, 90), 0.22 * on);
                    c.put(x, y, (236, 255, 150), on);
                }
            }
        }
    }
}

impl Mode for LandscapeMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if width < 10 || height < 6 {
            return;
        }
        if self.dims != (width, height) {
            self.dims = (width, height);
            self.setup(width, height);
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.phase = (self.phase + dt / self.day_length).fract();
        self.relight -= dt;
        if self.scene.is_none() {
            self.scene = Some(build_scene(&self.valley, self.season, self.foliage));
            self.relight = 0.0;
        }
        if self.relight <= 0.0 {
            self.relight = 0.25;
            self.relight();
        }

        let mut rng = rand::rng();
        drift_clouds(&mut self.clouds, dt, 1.0 + 2.0 * self.wind, width as usize, (self.valley.floor * 0.8) as i32);
        self.update_beasts(dt, &mut rng);
        self.update_birds(dt, &mut rng);
        self.update_squirrel(dt, &mut rng);
        self.update_water_life(dt, &mut rng);
        self.update_falling(dt, &mut rng);
        let night = self.animals > 0.0 && hours(self.now()).night;
        self.owl = (self.owl + if night { dt } else { -dt } / 5.0).clamp(0.0, 1.0);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        match &self.scene {
            Some(s) if self.dims == (width, height) => self.paint(s).to_half_blocks(),
            _ => blank(width as usize, height as usize),
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("time", "Time of day", CYCLE_TIMES, self.time_of_day),
            Param::slider("day_length", "Day length (seconds)", 60.0, 600.0, 30.0, self.day_length),
            Param::choice("season", "Season", SEASONS, self.season),
            Param::slider("animals", "Animals", 0.0, 2.0, 0.25, self.animals),
            Param::slider("foliage", "Foliage", 0.2, 1.6, 0.1, self.foliage),
            Param::slider("wind", "Wind", 0.0, 2.0, 0.1, self.wind),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "time" => self.time_of_day = (value.max(0.0) as usize).min(CYCLE_TIMES.len() - 1),
            "day_length" => self.day_length = value.clamp(60.0, 600.0),
            "season" => {
                self.season = (value.max(0.0) as usize).min(SEASONS.len() - 1);
                self.falling.clear();
                self.scene = None;
            }
            "animals" => {
                self.animals = value.clamp(0.0, 2.0);
                if self.animals == 0.0 {
                    self.beasts.clear();
                }
            }
            "foliage" => {
                self.foliage = value.clamp(0.2, 1.6);
                self.scene = None;
            }
            "wind" => self.wind = value.clamp(0.0, 2.0),
            _ => {}
        }
        self.relight = 0.0;
    }
}
