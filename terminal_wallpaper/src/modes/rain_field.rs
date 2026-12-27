// ===== src/modes/rain_field.rs =====
//
// The Rain mode's "Grass field" scene: a storm over a meadow. Gusts of
// wind roll across the grass as moving noise; every blade leans by how
// strong the wind is where it stands.

use crate::pixel::{Canvas, Layer, Rgb, add, blank, hash, mix, scale, smoothstep, vnoise1, vnoise2};
use rand::RngExt;

struct Drop {
    x: f64,
    y: f64,
    /// 0 far away, 1 close.
    near: f64,
    /// The row where it lands.
    ground: f64,
}

struct Splash {
    x: f64,
    y: f64,
    age: f64,
}

struct Bolt {
    points: Vec<(i32, i32, bool)>,
    x: f64,
    age: f64,
}

#[derive(Default)]
pub struct RainField {
    time: f64,
    /// How far the wind has blown so far.
    blown: f64,
    drops: Vec<Drop>,
    splashes: Vec<Splash>,
    bolt: Option<Bolt>,
    next_bolt: f64,
    flash: f64,
    dims: (usize, usize),
    hills: Option<Layer>,
}

const HILL_FAR: Rgb = (44, 56, 66);
const HILL_NEAR: Rgb = (34, 50, 46);

fn horizon(h: usize) -> i32 {
    (h as f64 * 0.54) as i32
}

impl RainField {
    fn build(&mut self, w: usize, h: usize) {
        let mut rng = rand::rng();
        self.dims = (w, h);
        self.splashes.clear();
        self.bolt = None;
        self.next_bolt = 3.0;
        self.drops = (0..(w * h / 65).clamp(20, 1500)).map(|_| new_drop(&mut rng, w, h, true)).collect();

        // Hills, a farmhouse and a lone tree on the skyline.
        let mut l = Layer::new(w, h);
        let hor = horizon(h);
        let hf = h as f64;
        let near_top = |x: f64| hor as f64 - vnoise1(x * 0.03, 22) * hf * 0.07;
        for x in 0..w as i32 {
            let xf = x as f64;
            let far = hor as f64 - hf * 0.03 - vnoise1(xf * 0.022, 21) * hf * 0.15;
            for y in far as i32..=hor {
                l.set(x, y, mix(HILL_FAR, scale(HILL_FAR, 0.8), (y as f64 - far) / (hf * 0.12)));
            }
            for y in near_top(xf) as i32..=hor + 1 {
                l.set(x, y, scale(HILL_NEAR, 0.9 + 0.2 * hash(x / 2, y, 5)));
            }
        }
        if w >= 40 && h >= 30 {
            let k = (hf / 80.0).clamp(0.6, 2.0);
            let hx = (w as f64 * 0.24) as i32;
            let base = near_top(hx as f64) as i32 + 1;
            let (hw, wall, roof) = ((5.0 * k) as i32, (4.0 * k).round() as i32, (4.0 * k).round() as i32);
            for dx in -hw..=hw {
                for y in base - wall..=base + 1 {
                    l.set(hx + dx, y, if dx < -hw / 3 { (58, 48, 48) } else { (74, 60, 56) });
                }
                for r in 0..roof {
                    if dx.abs() <= hw + 1 - r {
                        l.set(hx + dx, base - wall - 1 - r, (38, 32, 38));
                    }
                }
            }
            for (dx, dy) in [(0, 2), (1, 2), (3, 2)] {
                l.set(hx + dx, base - wall + dy, (255, 200, 105));
            }
        }
        self.hills = Some(l);
    }

    /// The wind at a place in the field: a low breeze with gusts in it.
    fn gust(&self, x: f64, y: f64, wind: f64) -> f64 {
        let big = vnoise2((x - self.blown) * 0.028, y * 0.045 + self.time * 0.05, 31);
        let small = vnoise2((x - self.blown * 1.25) * 0.10, y * 0.11, 32);
        ((0.16 + smoothstep(0.30, 0.85, big) * 0.95 + (small - 0.5) * 0.30) * wind).max(0.02)
    }

    pub fn update(&mut self, dt: f64, w: usize, h: usize, wind: f64, lightning: bool) {
        if self.dims != (w, h) || self.hills.is_none() {
            self.build(w, h);
        }
        let mut rng = rand::rng();
        self.time += dt;
        self.blown += dt * (12.0 + 22.0 * wind);

        for d in &mut self.drops {
            let fall = 55.0 + 65.0 * d.near;
            d.y += fall * dt;
            d.x += fall * 0.42 * wind * dt;
            if d.y > d.ground {
                if d.near > 0.35 && self.splashes.len() < 220 {
                    self.splashes.push(Splash { x: d.x, y: d.ground, age: 0.0 });
                }
                *d = new_drop(&mut rng, w, h, false);
            }
        }
        for s in &mut self.splashes {
            s.age += dt;
        }
        self.splashes.retain(|s| s.age < 0.22);

        self.flash = (self.flash - dt * 2.6).max(0.0);
        if let Some(b) = &mut self.bolt {
            b.age += dt;
            // It flickers once more before it goes.
            if b.age > 0.14 && b.age - dt <= 0.14 {
                self.flash = self.flash.max(0.75);
            }
            if b.age > 0.32 {
                self.bolt = None;
            }
        }
        self.next_bolt -= dt;
        if self.next_bolt <= 0.0 {
            self.next_bolt = rng.random_range(4.0..12.0);
            if lightning && w >= 8 && h >= 8 {
                self.strike(w, h);
            }
        }
    }

    fn strike(&mut self, w: usize, h: usize) {
        let mut rng = rand::rng();
        let mut x = rng.random_range(w as f64 * 0.1..w as f64 * 0.9);
        let start = x;
        let end = horizon(h) - rng.random_range(0..=(h as i32 / 14).max(1));
        let mut points = Vec::new();
        for y in 0..=end {
            let from = x;
            if rng.random_bool(0.45) {
                x += rng.random_range(-2.6..2.6);
            }
            for px in from.min(x).round() as i32..=from.max(x).round() as i32 {
                points.push((px, y, true));
            }
            // A thinner branch to one side.
            if rng.random_bool(0.07) && y + 5 < end {
                let side = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
                let mut bx = x;
                for by in y..(y + rng.random_range(5..16)).min(end) {
                    bx += side * rng.random_range(0.0..1.7);
                    points.push((bx.round() as i32, by, false));
                }
            }
        }
        self.bolt = Some(Bolt { points, x: start, age: 0.0 });
        self.flash = 1.0;
    }

    pub fn render(&self, w: usize, h: usize, wind: f64) -> String {
        let Some(hills) = self.hills.as_ref().filter(|_| self.dims == (w, h)) else {
            return blank(w, h / 2);
        };
        let hor = horizon(h);
        let hf = h as f64;
        let flash = self.flash.powf(1.5);
        let bolt_x = self.bolt.as_ref().map_or(w as f64 / 2.0, |b| b.x);
        let mut c = Canvas { w, h, pix: vec![(0, 0, 0); w * h] };

        // Clouds, bunching up toward the skyline.
        for y in 0..=hor.min(h as i32 - 1) {
            let f = y as f64 / hor.max(1) as f64;
            let squash = 0.05 + 0.10 * f;
            for x in 0..w as i32 {
                let xf = x as f64;
                let n = 0.62 * vnoise2((xf - self.blown * 0.30) * 0.030, y as f64 * squash, 41)
                    + 0.38 * vnoise2((xf - self.blown * 0.42) * 0.085, y as f64 * squash * 2.3, 42);
                let base = mix((30, 34, 47), (96, 108, 122), smoothstep(0.0, 1.0, f) * 0.55);
                let mut col = scale(base, 0.62 + 0.75 * n);
                if flash > 0.01 {
                    let near = 1.0 / (1.0 + ((xf - bolt_x) / (w as f64 * 0.25).max(10.0)).powi(2));
                    col = add(col, (150, 160, 205), flash * near * (0.35 + 0.6 * n));
                }
                c.set(x, y, col);
            }
        }
        if let Some(b) = &self.bolt {
            let k = if b.age < 0.05 || (0.14..0.22).contains(&b.age) { 1.0 } else { 0.5 };
            for &(x, y, main) in &b.points {
                if main {
                    c.glow(x - 1, y, (120, 130, 220), 0.5 * k);
                    c.glow(x + 1, y, (120, 130, 220), 0.5 * k);
                }
                c.blend(x, y, (245, 245, 255), if main { k } else { 0.65 * k });
            }
        }
        for (i, &solid) in hills.solid.iter().enumerate() {
            if solid {
                // Lit windows stay warm; the hills jump out in a flash.
                c.pix[i] = add(hills.pix[i], (95, 105, 130), flash * 0.45);
            }
        }

        self.paint_tree(&mut c, wind, flash);
        self.paint_grass(&mut c, wind, flash);

        for s in &self.splashes {
            let (x, y) = (s.x.round() as i32, s.y.round() as i32);
            let a = 0.55 * (1.0 - s.age / 0.22);
            let d = if s.age < 0.1 { 1 } else { 2 };
            c.blend(x - d, y - d + 1, (175, 195, 210), a);
            c.blend(x + d, y - d + 1, (175, 195, 210), a);
        }
        for d in &self.drops {
            let len = 2 + (d.near * 4.0) as i32;
            for i in 0..len {
                let y = d.y - i as f64;
                c.put(d.x - i as f64 * 0.42 * wind, y, (165, 185, 210), (0.16 + 0.30 * d.near) * (1.0 - i as f64 / (len + 1) as f64));
            }
        }
        // A veil of rain in front of the hills.
        for y in hor - (hf * 0.14) as i32..hor {
            for x in 0..w as i32 {
                let n = vnoise1((x as f64 - self.blown * 0.8) * 0.05, 51);
                c.blend(x, y, (90, 102, 116), 0.10 + 0.28 * n);
            }
        }
        c.to_half_blocks()
    }

    fn paint_tree(&self, c: &mut Canvas, wind: f64, flash: f64) {
        if c.w < 40 || c.h < 30 {
            return;
        }
        let k = (c.h as f64 / 80.0).clamp(0.6, 2.2);
        let (x, y) = (c.w as f64 * 0.74, horizon(c.h) as f64 + 5.0 * k);
        let g = self.gust(x, y, wind);
        let sway = g * 3.4 * k + (self.time * 3.1).sin() * 0.7 * g * k;
        let tall = 17.0 * k;
        let light = |p: Rgb| add(p, (90, 105, 125), flash * 0.4);
        for i in 0..(tall * 0.65) as i32 {
            let t = i as f64 / tall;
            let half = (1.6 * k * (1.0 - t)).max(0.5);
            for dx in -(half as i32)..=half as i32 {
                c.put(x + dx as f64 + sway * t * t, y - i as f64, light((42, 32, 30)), 1.0);
            }
        }
        // The crown: puffs, each leaning a little later than the last.
        const PUFFS: &[(f64, f64, f64)] = &[(-5.0, 11.0, 3.6), (5.0, 11.5, 3.8), (0.0, 12.0, 4.6), (-3.0, 15.0, 3.8), (3.4, 15.5, 3.6), (0.4, 18.0, 3.3)];
        for (i, &(dx, dy, r)) in PUFFS.iter().enumerate() {
            let lean = sway * (dy / 17.0).powi(2) + (self.time * 5.0 + i as f64 * 1.3).sin() * 0.6 * g * k;
            let (px, py) = (x + dx * k + lean, y - dy * k);
            c.disk(px, py, r * k, light((26, 42, 32)), 1.0);
            c.disk(px - 0.9 * k, py - 1.0 * k, r * k * 0.6, light((40, 62, 44)), 0.8);
        }
    }

    fn paint_grass(&self, c: &mut Canvas, wind: f64, flash: f64) {
        let (w, h) = (c.w as i32, c.h as i32);
        let hor = horizon(c.h);
        let deep = (h - hor).max(1) as f64;
        for y in hor + 1..h {
            let d = (y - hor) as f64 / deep;
            for x in 0..w {
                c.set(x, y, mix((44, 66, 46), (22, 40, 26), d));
            }
        }
        // Rows of blades from the back to the front, each taller.
        let mut base = hor as f64 + 1.0;
        let mut row = 0u32;
        while base < h as f64 + deep * 0.34 {
            let d = ((base - hor as f64) / deep).min(1.3);
            let tall = 1.6 + d * deep * 0.27;
            // The wind bends blades to the right, so start off screen.
            for x in -(tall as i32) - 1..w + 1 {
                let pick = hash(x, row as i32, 61);
                let g = self.gust(x as f64, base, wind);
                let len = tall * (0.70 + 0.45 * pick);
                // A little shiver on top of the gust.
                let lean = len * (g * 0.95 + (self.time * 6.0 + x as f64 * 0.7).sin() * 0.05 * wind);
                // Bent blades show their paler side.
                let tip = mix(mix((58, 92, 50), (74, 106, 54), pick), (146, 170, 116), smoothstep(0.30, 1.10, g) * 0.80);
                let root = scale(tip, 0.66);
                let n = len.ceil() as i32;
                for i in 0..n {
                    let t = i as f64 / n as f64;
                    let col = add(mix(root, tip, t), (95, 110, 120), flash * 0.40 * t);
                    c.put(x as f64 + lean * t * t, base - i as f64 * (1.0 - 0.28 * g.min(1.0)), col, 1.0);
                }
                // Now and then a flower head.
                if pick > 0.994 && d > 0.25 {
                    c.put(x as f64 + lean, base - len * (1.0 - 0.28 * g.min(1.0)), (215, 205, 160), 0.9);
                }
            }
            base += 1.0 + d * deep * 0.12;
            row += 1;
        }
    }
}

fn new_drop(rng: &mut impl RngExt, w: usize, h: usize, anywhere: bool) -> Drop {
    let near: f64 = rng.random_range(0.0..1.0);
    let (wf, hf) = (w as f64, h as f64);
    let hor = horizon(h) as f64;
    Drop {
        x: rng.random_range(-hf * 0.6..wf + 2.0),
        y: if anywhere { rng.random_range(-6.0..hf.max(1.0)) } else { rng.random_range(-14.0..-1.0) },
        near,
        ground: hor + (hf - hor) * (near * rng.random_range(0.8..1.1)),
    }
}
