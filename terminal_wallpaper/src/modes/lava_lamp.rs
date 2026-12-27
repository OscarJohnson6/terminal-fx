// ===== src/modes/lava_lamp.rs =====
//
// The lava lamps of the Metaballs mode (its "Lava lamp" style).
//
// Wax warms up at the bottom, rises, cools at the top and sinks again.
// It is drawn as metaballs, but only on the pixels inside the glass, so
// nothing can ever show outside the lamp.

use crate::pixel::{Canvas, Layer, Rgb, add, mix, scale, smoothstep};
use rand::RngExt;
use std::f64::consts::TAU;

pub const COLORS: &[&str] = &["Pink", "Lava", "Blue", "Green", "Purple"];

/// Wax near the bulb, wax at the top, and the liquid.
const WAX: &[(Rgb, Rgb, Rgb)] = &[
    ((255, 130, 150), (235, 45, 140), (62, 14, 58)),
    ((255, 190, 70), (235, 60, 25), (70, 18, 12)),
    ((120, 225, 255), (40, 95, 235), (12, 22, 74)),
    ((205, 255, 110), (30, 185, 90), (8, 48, 40)),
    ((235, 150, 255), (120, 60, 230), (34, 16, 74)),
];

/// Wax is solid where the field is above this: exactly at a lone blob's
/// own radius.
const EDGE: f64 = 0.421_875;

struct Blob {
    /// Across the glass, -1 to 1.
    x: f64,
    /// Down the glass, 0 to 1.
    y: f64,
    vy: f64,
    /// Compared with the lamp's half width.
    r: f64,
    heat: f64,
    phase: f64,
}

/// Where one lamp stands, in pixels.
struct Shape {
    cx: f64,
    top: f64,
    height: f64,
    half: f64,
}

impl Shape {
    fn glass(&self) -> (f64, f64) {
        (self.top + self.height * 0.13, self.top + self.height * 0.74)
    }

    /// Half the width of the glass, `t` of the way down it.
    fn glass_half(&self, t: f64) -> f64 {
        self.half * (0.52 + 0.48 * smoothstep(0.0, 0.80, t) - 0.14 * smoothstep(0.80, 1.0, t))
    }

    /// Half the width of the whole lamp at a row, and whether it is metal.
    fn outline(&self, y: f64) -> Option<(f64, bool)> {
        let (g0, g1) = self.glass();
        let foot = self.top + self.height;
        if y < self.top || y > foot {
            None
        } else if y < g0 {
            Some((self.half * (0.34 + 0.20 * (y - self.top) / (g0 - self.top)), true))
        } else if y <= g1 {
            Some((self.glass_half((y - g0) / (g1 - g0)), false))
        } else {
            // In to a waist, then out to a wide foot.
            let t = (y - g1) / (foot - g1);
            let k = if t < 0.45 { 0.90 - 0.38 * smoothstep(0.0, 0.45, t) } else { 0.52 + 0.50 * smoothstep(0.45, 1.0, t) };
            Some((self.half * k, true))
        }
    }
}

struct Lamp {
    shape: Shape,
    color: usize,
    blobs: Vec<Blob>,
}

pub struct LavaLamps {
    time: f64,
    lamps: Vec<Lamp>,
    room: Option<Layer>,
    /// What the room was built for: size, lamps, colour and blobs.
    built: (usize, usize, usize, usize, usize),
}

impl LavaLamps {
    pub fn new() -> Self {
        Self { time: 0.0, lamps: Vec::new(), room: None, built: (0, 0, 0, 0, 0) }
    }

    pub fn update(&mut self, dt: f64, w: usize, h: usize, lamps: usize, color: usize, blobs: usize) {
        let want = (w, h, lamps, color, blobs);
        if self.built != want || self.room.is_none() {
            self.build(w, h, lamps, color, blobs);
            self.built = want;
        }
        self.time += dt;
        for lamp in &mut self.lamps {
            flow(&mut lamp.blobs, dt, self.time);
        }
    }

    fn build(&mut self, w: usize, h: usize, lamps: usize, color: usize, blobs: usize) {
        let mut rng = rand::rng();
        let (wf, hf) = (w as f64, h as f64);
        let table = (hf * 0.86).round();
        let height = (table + hf * 0.05) - hf * 0.05;
        let half = (height * 0.18).min(wf * 0.30).max(2.0);
        // Only as many as there is room for.
        let count = lamps.min(((wf / (half * 3.4)) as usize).max(1));
        self.lamps = (0..count)
            .map(|i| {
                // With three, the middle one is the tallest and the first colour.
                let from_middle = if count == 3 { [1, 0, 2][i] } else { i };
                let k = if from_middle == 0 { 1.0 } else { 0.84 };
                let foot = table + hf * 0.05;
                let shape = Shape {
                    cx: (wf * (i as f64 + 0.5) / count as f64).round(),
                    top: (foot - height * k).round(),
                    height: height * k,
                    half: half * k,
                };
                let blobs = (0..blobs)
                    .map(|_| Blob {
                        x: rng.random_range(-0.5..0.5),
                        y: rng.random_range(0.12..0.95),
                        vy: 0.0,
                        r: rng.random_range(0.24..0.50),
                        heat: rng.random_range(0.2..0.8),
                        phase: rng.random_range(0.0..TAU),
                    })
                    .collect();
                Lamp { shape, color: (color + from_middle) % WAX.len(), blobs }
            })
            .collect();
        self.room = Some(paint_room(w, h, table, &self.lamps));
    }

    pub fn render(&self, w: usize, h: usize) -> Option<Canvas> {
        let room = self.room.as_ref().filter(|r| r.w == w && r.h == h)?;
        let mut c = Canvas::from_layer(room);
        for lamp in &self.lamps {
            paint_wax(&mut c, lamp, self.time);
        }
        Some(c)
    }
}

/// Warm wax rises, cool wax sinks, and blobs side by side push apart.
fn flow(blobs: &mut [Blob], dt: f64, time: f64) {
    for i in 0..blobs.len() {
        let mut push = 0.0;
        for (j, o) in blobs.iter().enumerate() {
            let b = &blobs[i];
            if i != j && (o.y - b.y).abs() < 0.12 && (o.x - b.x).abs() < 0.7 {
                push += if (b.x, i) < (o.x, j) { -1.0 } else { 1.0 };
            }
        }
        let b = &mut blobs[i];
        // Big blobs take longer to warm up and cool down.
        let rate = 0.16 - b.r * 0.17;
        if b.y > 0.84 {
            b.heat += rate * dt;
        } else if b.y < 0.24 {
            b.heat -= rate * 1.1 * dt;
        } else {
            b.heat += (time * 0.23 + b.phase).sin() * 0.012 * dt;
        }
        b.heat = b.heat.clamp(0.1, 0.9);
        b.vy += ((0.5 - b.heat) * 0.27 - b.vy) * (dt * 0.7).min(1.0);
        b.y = (b.y + b.vy * dt).clamp(0.10, 0.99);
        b.x += (push * 0.07 + (time * 0.31 + b.phase).sin() * 0.045) * dt;
        let side = 1.0 - b.r * 0.8;
        b.x = b.x.clamp(-side, side);
    }
}

fn metal(across: f64, k: f64) -> Rgb {
    // Brushed metal: a bright band left of the middle, dark edges.
    let shine = (1.0 - ((across + 0.35) / 0.35).powi(2)).max(0.0);
    let c = mix((46, 44, 56), (150, 150, 165), 0.55 - 0.45 * across.abs());
    add(scale(c, k), (255, 255, 255), shine * 0.28)
}

fn paint_room(w: usize, h: usize, table: f64, lamps: &[Lamp]) -> Layer {
    let mut room = Layer::new(w, h);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let (xf, yf) = (x as f64, y as f64);
            let on_table = yf >= table;
            let mut c = if on_table {
                let d = (yf - table) / (h as f64 - table).max(1.0);
                let grain = 0.5 + 0.5 * (xf * 0.11 + (yf * 1.7).sin() * 2.0).sin();
                let c = mix((58, 36, 26), (34, 21, 17), d);
                if yf - table < 1.0 { scale(c, 1.45) } else { scale(c, 0.92 + 0.12 * grain) }
            } else {
                // Striped wallpaper.
                let c = mix((17, 14, 26), (27, 21, 36), yf / table.max(1.0));
                if (x / 5) % 2 == 0 { scale(c, 1.12) } else { c }
            };
            // The light of every lamp on the wall and the table.
            for l in lamps {
                let (g0, g1) = l.shape.glass();
                let (hot, cool, _) = WAX[l.color];
                let nearest = yf.clamp(g0 + (g1 - g0) * 0.35, g1);
                let reach = l.shape.height * 0.75;
                let d = ((xf - l.shape.cx).powi(2) + ((yf - nearest) * if on_table { 1.6 } else { 1.0 }).powi(2)).sqrt();
                let k = (1.0 - d / reach).max(0.0).powi(2);
                c = add(c, mix(cool, hot, 0.35), k * if on_table { 0.42 } else { 0.30 });
            }
            room.set(x, y, c);
        }
    }
    for l in lamps {
        let s = &l.shape;
        let (hot, _, _) = WAX[l.color];
        let (g0, g1) = s.glass();
        let foot = s.top + s.height;
        // A soft shadow where the foot meets the table.
        for y in -1..=2 {
            let y = foot.round() as i32 + y;
            let reach = s.half * 1.25;
            for x in (s.cx - reach) as i32..=(s.cx + reach) as i32 {
                if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                    let k = 1.0 - ((x as f64 - s.cx) / reach).powi(2);
                    let i = y as usize * w + x as usize;
                    room.pix[i] = scale(room.pix[i], 1.0 - 0.6 * k.max(0.0));
                }
            }
        }
        for y in s.top.round() as i32..=foot.round() as i32 {
            let yf = (y as f64).clamp(s.top, foot);
            let Some((half, true)) = s.outline(yf) else { continue };
            let k = if yf < g0 { 0.85 } else { 1.0 - 0.35 * (yf - g1) / (foot - g1) };
            for x in (s.cx - half).round() as i32..=(s.cx + half).round() as i32 {
                let mut c = metal((x as f64 - s.cx) / half.max(1.0), k);
                // Light spilling out of the glass, and a bright rim on the foot.
                let near = if yf < g0 { g0 - yf } else { yf - g1 };
                c = add(c, hot, 0.35 * (1.0 - near / (s.height * 0.09)).max(0.0));
                if y == foot.round() as i32 - 1 {
                    c = add(c, (255, 255, 255), 0.12);
                }
                room.set(x, y, c);
            }
        }
    }
    room
}

fn paint_wax(c: &mut Canvas, lamp: &Lamp, time: f64) {
    let s = &lamp.shape;
    let (hot, cool, liquid) = WAX[lamp.color];
    let (g0, g1) = s.glass();
    // Blobs in pixels: middle, squared reach, stretched a little as they move.
    let blobs: Vec<(f64, f64, f64, f64)> = lamp
        .blobs
        .iter()
        .map(|b| {
            let breathe = 1.0 + 0.07 * (time * 0.9 + b.phase).sin();
            let tall = 1.0 + (b.vy.abs() * 4.5).min(0.45);
            let r = s.half * b.r * breathe;
            (s.cx + b.x * s.glass_half(b.y), g0 + (g1 - g0) * b.y, r / tall.sqrt() * 2.0, r * tall.sqrt() * 2.0)
        })
        .collect();

    for y in g0.ceil() as i32..=g1.floor() as i32 {
        let yf = y as f64;
        let t = (yf - g0) / (g1 - g0).max(1.0);
        let half = s.glass_half(t);
        for x in (s.cx - half).round() as i32..=(s.cx + half).round() as i32 {
            let xf = x as f64;
            let across = (xf - s.cx) / half.max(1.0);

            // A pool of wax always lies on the bulb.
            let pool = 0.955 + 0.012 * (xf * 0.35 + time * 0.8).sin();
            let mut field = ((t - pool) * 9.0 + EDGE).clamp(0.0, 1.0);
            let (mut gx, mut gy) = (0.0, field * 0.3);
            for &(bx, by, rx, ry) in &blobs {
                let (dx, dy) = ((xf - bx) / rx, (yf - by) / ry);
                let q = 1.0 - dx * dx - dy * dy;
                if q > 0.0 {
                    field += q * q * q;
                    gx -= q * q * dx;
                    gy -= q * q * dy;
                }
            }

            let lamp_light = 0.55 + 0.75 * t * t;
            let depth = 1.0 - 0.45 * across.abs().powi(3);
            let mut col = scale(mix(liquid, mix(liquid, hot, 0.38), t.powi(3)), depth * (0.8 + 0.5 * t));
            // Wax tints the liquid around it.
            col = mix(col, cool, 0.22 * (field / EDGE).min(1.0).powi(2));
            if field >= EDGE {
                // Shade it as a round lump, lit from the bulb below.
                let out = (2.0 * (1.0 - field.min(1.0).cbrt()).max(0.0).sqrt()).min(1.0);
                let g = (gx * gx + gy * gy).sqrt().max(1e-9);
                let (nx, ny) = (-gx / g * out, -gy / g * out);
                let wax = mix(cool, hot, 0.15 + 0.75 * t);
                col = scale(wax, (lamp_light * (0.95 + 0.30 * ny) + 0.22).clamp(0.72, 1.25));
                let shine = (1.0 - ((nx + 0.45).powi(2) + (ny + 0.45).powi(2)) * 6.0).max(0.0);
                col = add(col, (255, 255, 255), 0.35 * shine);
            }
            // The glass itself.
            let edge = across.abs();
            if xf <= (s.cx - half).round() || xf >= (s.cx + half).round() {
                col = mix(col, (215, 220, 235), 0.38);
            } else if edge > 0.8 {
                col = scale(col, 0.86);
            }
            if (across + 0.62).abs() < 0.8 / half.max(1.0) && t > 0.06 && t < 0.72 {
                col = add(col, (255, 255, 255), 0.20);
            }
            c.set(x, y, col);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wax_keeps_going_round() {
        let mut l = LavaLamps::new();
        l.update(0.0, 145, 80, 1, 0, 5);
        // Every blob has to visit both ends of the lamp, again and again.
        let mut trips = vec![(false, 0); 5];
        for _ in 0..50 * 600 {
            l.update(0.02, 145, 80, 1, 0, 5);
            for (b, t) in l.lamps[0].blobs.iter().zip(&mut trips) {
                if (b.y < 0.3) != t.0 && !(0.3..0.7).contains(&b.y) {
                    *t = (b.y < 0.3, t.1 + 1);
                }
            }
        }
        println!("{trips:?}");
        assert!(trips.iter().all(|t| t.1 >= 6), "{trips:?}");
    }
}
