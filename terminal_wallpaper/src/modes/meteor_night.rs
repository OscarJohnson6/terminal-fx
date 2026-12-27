// ===== src/modes/meteor_night.rs =====
//
// MeteorNightMode
//
// A meteor shower over a desert with a lake. Some only streak past, some
// burst in the sky, and some come all the way down.
//
// The ground is a real height map (`Ground::high`), not a picture. An
// impact digs a bowl into it and throws up a rim, so a new crater cuts
// through the old ones, and its slopes catch the moonlight on their own.
// Big impacts throw out rocks, and where those land they dig small craters
// too. One dug beside the lake fills with water. Wind slowly smooths
// everything flat again.
//
// Places on the ground are (x, z): z is the row, 0 at the horizon. A thing
// in the air also has `up`, its height in pixels, and is drawn at z - up.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{Canvas, Layer, Rgb, add, blank, hash, mix, scale, smoothstep, vnoise1, vnoise2};
use crate::sprite::Sprite;
use rand::RngExt;
use rand::rngs::ThreadRng;
use std::f64::consts::TAU;

const LANDS: &[&str] = &["Desert", "Snow"];
const BIG: &[&str] = &["Off", "Rare", "Often"];
const COLORS: &[&str] = &["Natural", "Colourful"];

/// Circles on the ground look this flat.
const FLAT: f64 = 0.46;
/// How far below the sand the lake lies.
const WATER_LEVEL: f64 = -0.8;

// ── The ground ──────────────────────────────────────────────────────

struct Ground {
    w: usize,
    d: usize,
    high: Vec<f64>,
    /// The shape the wind smooths it back to.
    rest: Vec<f64>,
    water: Vec<bool>,
    lake: Vec<bool>,
    /// Glowing hot, 1 to 0.
    heat: Vec<f64>,
    /// Above 0: scorched dark. Below 0: pale dirt freshly thrown out.
    burnt: Vec<f64>,
}

impl Ground {
    fn new(w: usize, d: usize, seed: u32, with_lake: bool) -> Self {
        let mut g = Ground {
            w,
            d,
            high: vec![0.0; w * d],
            rest: vec![0.0; w * d],
            water: vec![false; w * d],
            lake: vec![false; w * d],
            heat: vec![0.0; w * d],
            burnt: vec![0.0; w * d],
        };
        let (wf, df) = (w as f64, d as f64);
        for z in 0..d {
            for x in 0..w {
                let (xf, zf) = (x as f64, z as f64);
                let near = g.near(zf);
                let mut h = (vnoise2(xf * 0.05 / near, zf * 0.12 / near, seed) - 0.5) * 2.6 * near;
                let e = ((xf - wf * 0.73) / (wf * 0.24).max(1.0)).powi(2) + ((zf - df * 0.40) / (df * 0.24).max(1.0)).powi(2);
                let shore = e.sqrt() + 0.30 * (vnoise1(((zf - df * 0.4) * 2.2).atan2(xf - wf * 0.73) * 2.0 + 20.0, seed + 1) - 0.5);
                if with_lake {
                    h = h * smoothstep(0.9, 1.5, shore) - 2.0 * (1.0 - smoothstep(0.75, 1.12, shore));
                    g.lake[z * w + x] = shore < 0.97;
                }
                g.rest[z * w + x] = h;
            }
        }
        g.high = g.rest.clone();
        g.water = g.lake.clone();
        g
    }

    /// How big things are at this depth: small by the horizon.
    fn near(&self, z: f64) -> f64 {
        0.42 + 0.58 * (z / self.d as f64).clamp(0.0, 1.0)
    }

    fn at(&self, x: f64, z: f64) -> usize {
        let cell = |v: f64, n: usize| (v.round().max(0.0) as usize).min(n - 1);
        cell(z, self.d) * self.w + cell(x, self.w)
    }

    fn top(&self, x: f64, z: f64) -> f64 {
        let i = self.at(x, z);
        if self.water[i] { WATER_LEVEL } else { self.high[i] }
    }

    /// Every cell up to `reach` radii from (cx, cz), with how many radii
    /// away it is and in which direction.
    fn around(&self, cx: f64, cz: f64, r: f64, reach: f64) -> Vec<(usize, f64, f64)> {
        let (rx, rz) = (r * reach, r * reach * FLAT);
        let mut cells = Vec::new();
        for z in (cz - rz).floor().max(0.0) as i32..=((cz + rz).ceil() as i32).min(self.d as i32 - 1) {
            for x in (cx - rx).floor().max(0.0) as i32..=((cx + rx).ceil() as i32).min(self.w as i32 - 1) {
                let (dx, dz) = (x as f64 - cx, (z as f64 - cz) / FLAT);
                let far = (dx * dx + dz * dz).sqrt() / r;
                if far <= reach {
                    cells.push((z as usize * self.w + x as usize, far, dz.atan2(dx)));
                }
            }
        }
        cells
    }

    /// Dig a crater of radius `r`. True if it broke through to the lake.
    fn dig(&mut self, cx: f64, cz: f64, r: f64, seed: u32) -> bool {
        // It starts from the average ground around it, whatever was there.
        let level = (0..12)
            .map(|i| {
                let a = i as f64 / 12.0 * TAU;
                self.high[self.at(cx + a.cos() * r * 1.15, cz + a.sin() * r * 1.15 * FLAT)]
            })
            .sum::<f64>()
            / 12.0;
        let level = level.clamp(-1.6, 1.6);
        let (deep, rim) = (0.17 * r.min(12.0) + 0.7, 0.07 * r.min(12.0) + 0.45);
        let mut wet = false;
        for (i, far, a) in self.around(cx, cz, r, 2.6) {
            // Not a perfect circle, and dirt flies out in streaks.
            let bend = 1.0 + 0.16 * (vnoise1(a * 1.6 + 30.0, seed) - 0.5);
            let streak = vnoise1(a * 4.5 + 60.0, seed + 1);
            let far = far * bend;
            wet |= far < 1.05 && self.water[i];
            let old = self.high[i];
            self.high[i] = if far < 1.0 {
                let peak = if r > 8.0 { deep * 0.45 * (-(far * 4.2).powi(2)).exp() } else { 0.0 };
                level + rim - (deep + rim) * (1.0 - far.powf(3.2)) + peak
            } else {
                let out = ((1.9 - far) / 0.9).max(0.0).powi(2);
                level + (old - level) * smoothstep(1.0, 1.5, far) + rim * out
            }
            .clamp(-6.0, 4.5);
            self.heat[i] = self.heat[i].max(1.15 - far * 1.05).clamp(0.0, 1.0);
            if far < 0.86 {
                self.burnt[i] = 0.35;
            } else {
                let fresh = 0.7 - 0.7 * smoothstep(1.0 + 0.4 * streak, 1.2 + 1.5 * streak, far);
                self.burnt[i] += (-0.8 - self.burnt[i]) * fresh;
            }
        }
        wet
    }

    fn flood(&mut self, cx: f64, cz: f64, r: f64) {
        // Flooded craters touch new ones, so the lake could spread for ever.
        let count = |cells: &[bool]| cells.iter().filter(|c| **c).count();
        if count(&self.water) * 2 > count(&self.lake) * 3 {
            return;
        }
        for (i, far, _) in self.around(cx, cz, r, 0.95) {
            if far < 0.95 && self.high[i] < WATER_LEVEL + 0.5 {
                self.water[i] = true;
                self.heat[i] = 0.0;
            }
        }
    }

    fn settle(&mut self, dt: f64, lasts: f64) {
        let ease = 1.0 - (-dt / lasts).exp();
        let cool = (-dt / 5.5).exp();
        for i in 0..self.high.len() {
            self.high[i] += (self.rest[i] - self.high[i]) * ease;
            self.burnt[i] -= self.burnt[i] * (ease * 2.5).min(1.0);
            self.heat[i] = (self.heat[i] * cool - dt * 0.006).max(0.0);
            if self.water[i] && !self.lake[i] && self.high[i] > WATER_LEVEL {
                self.water[i] = false;
            } else if self.lake[i] {
                self.water[i] = true;
            }
        }
    }
}

// ── Things that fly ─────────────────────────────────────────────────

struct Meteor {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    size: f64,
    color: Rgb,
    /// Where it comes down, or None if it only passes.
    hits: Option<(f64, f64)>,
    age: f64,
    /// One that passes burns out at this age.
    life: f64,
    bursts: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Bit {
    Spark,
    /// Digs a small crater of its own.
    Rock(f64),
    Drop,
    Dust,
    /// Falling pieces of one that burst in the sky.
    Ember,
}

struct Flying {
    kind: Bit,
    x: f64,
    z: f64,
    up: f64,
    vx: f64,
    vz: f64,
    vu: f64,
    age: f64,
    life: f64,
    color: Rgb,
}

/// A flash of light on the ground, fading.
struct Flash {
    x: f64,
    z: f64,
    power: f64,
    reach: f64,
    color: Rgb,
}

struct Ripple {
    x: f64,
    z: f64,
    age: f64,
    size: f64,
}

struct Plant {
    x: f64,
    z: f64,
    kind: usize,
    /// 0 when flattened, then it grows back.
    grown: f64,
}

pub struct MeteorNightMode {
    speed: f64,
    time: f64,
    dims: (usize, usize, usize),
    /// Screen row of the horizon.
    top: usize,
    seed: u32,
    sky: Layer,
    ground: Ground,
    meteors: Vec<Meteor>,
    bits: Vec<Flying>,
    flashes: Vec<Flash>,
    ripples: Vec<Ripple>,
    plants: Vec<Plant>,
    /// Craters waiting to fill from the lake: seconds left, place, size.
    filling: Vec<(f64, f64, f64, f64)>,
    next_pass: f64,
    next_hit: f64,
    next_big: f64,
    shake: f64,

    rate: f64,
    big: usize,
    land: usize,
    colors: usize,
    lasts: f64,
    lake: bool,
    camp: bool,
}

impl MeteorNightMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            dims: (0, 0, 1),
            top: 0,
            seed: rand::rng().random_range(0..100_000),
            sky: Layer::new(0, 0),
            ground: Ground::new(1, 1, 0, false),
            meteors: Vec::new(),
            bits: Vec::new(),
            flashes: Vec::new(),
            ripples: Vec::new(),
            plants: Vec::new(),
            filling: Vec::new(),
            next_pass: 0.3,
            next_hit: 1.2,
            next_big: 14.0,
            shake: 0.0,
            rate: 5.0,
            big: 1,
            land: 0,
            colors: 0,
            lasts: 4.0,
            lake: true,
            camp: true,
        }
    }

    fn rebuild(&mut self, w: usize, h: usize, k: usize) {
        self.dims = (w, h, k);
        self.top = ((h as f64 * 0.50) as usize).clamp(1, h.max(2) - 1);
        let d = h - self.top;
        self.ground = Ground::new(w, d, self.seed, self.lake);
        self.meteors.clear();
        self.bits.clear();
        self.flashes.clear();
        self.ripples.clear();
        self.filling.clear();
        let mut rng = rand::rng();
        // Some history, long gone cold.
        for i in 0..w * d / 420 {
            let (x, z) = (rng.random_range(0.0..w as f64), rng.random_range(0.0..d as f64));
            let r = rng.random_range(2.4..8.0) * self.ground.near(z);
            if !self.spared(x, z, r) && !self.ground.water[self.ground.at(x, z)] && !self.ground.dig(x, z, r, i as u32) {
                continue;
            }
        }
        self.ground.water = self.ground.lake.clone();
        self.ground.heat.fill(0.0);
        for b in &mut self.ground.burnt {
            *b *= 0.4;
        }
        self.plants.clear();
        for i in 0..w * d / 260 {
            let (x, z) = (rng.random_range(0.0..w as f64), d as f64 * rng.random_range(0.08f64..1.0));
            if !self.ground.water[self.ground.at(x, z)] && !self.spared(x, z, 2.0) {
                self.plants.push(Plant { x, z, kind: i % 3, grown: 1.0 });
            }
        }
        self.plants.sort_by(|a, b| a.z.total_cmp(&b.z));
        self.sky = self.paint_sky(w, self.top);
    }

    fn camp_at(&self) -> Option<(f64, f64)> {
        let (w, _, _) = self.dims;
        (self.camp && w >= 44 && self.ground.d >= 16).then(|| (w as f64 * 0.17, self.ground.d as f64 * 0.72))
    }

    /// Too close to the campers for an impact of this size.
    fn spared(&self, x: f64, z: f64, r: f64) -> bool {
        self.camp_at().is_some_and(|(cx, cz)| (x - cx).hypot((z - cz) / FLAT) < 13.0 + r * 1.6)
    }

    fn color(&self, rng: &mut ThreadRng) -> Rgb {
        const NATURAL: &[Rgb] = &[(255, 244, 224), (255, 206, 130), (255, 170, 90), (190, 226, 255), (170, 255, 200)];
        const BRIGHT: &[Rgb] = &[(255, 96, 120), (255, 170, 60), (120, 255, 140), (90, 200, 255), (190, 130, 255), (255, 130, 230)];
        let set = if self.colors == 0 { NATURAL } else { BRIGHT };
        set[rng.random_range(0..set.len())]
    }

    /// One that streaks across the sky and burns out.
    fn send_past(&mut self) {
        let mut rng = rand::rng();
        let (w, top) = (self.dims.0 as f64, self.top as f64);
        let slope = rng.random_range(0.18..0.75f64);
        let v = rng.random_range(0.55..1.1) * (w * 0.5 + 40.0);
        let color = self.color(&mut rng);
        self.meteors.push(Meteor {
            x: rng.random_range(-0.15..0.8) * w,
            y: rng.random_range(-0.1..0.45) * top,
            vx: v * slope.cos(),
            vy: v * slope.sin(),
            size: rng.random_range(0.25..0.6),
            color,
            hits: None,
            age: 0.0,
            life: rng.random_range(0.35..0.95),
            bursts: rng.random_bool(0.22),
        });
    }

    /// One that comes down. `r` is its crater's radius seen close by.
    fn send_down(&mut self, r: f64) {
        let mut rng = rand::rng();
        let (w, d) = (self.dims.0 as f64, self.ground.d as f64);
        for _ in 0..12 {
            let (x, z) = (rng.random_range(0.02..0.98) * w, rng.random_range(0.04..0.95) * d);
            let size = r * self.ground.near(z);
            if self.spared(x, z, size) {
                continue;
            }
            let y = self.top as f64 + z;
            // Big ones look slower, because they are further up.
            let secs = if r > 8.0 { 2.3 } else { rng.random_range(0.8..1.4) };
            let start = x - y * rng.random_range(0.5..1.25);
            let color = if r > 8.0 { (255, 196, 110) } else { self.color(&mut rng) };
            self.meteors.push(Meteor {
                x: start,
                y: -6.0,
                vx: (x - start) / secs,
                vy: (y + 6.0) / secs,
                size: size * 0.24 + 0.2,
                color,
                hits: Some((x, z)),
                age: 0.0,
                life: 9.0,
                bursts: false,
            });
            return;
        }
    }

    fn strike(&mut self, x: f64, z: f64, r: f64, color: Rgb, big: bool) {
        let mut rng = rand::rng();
        let near = self.ground.near(z);
        self.flashes.push(Flash { x, z, power: (0.35 + r * 0.10).min(1.3), reach: 10.0 + r * 7.0, color: mix(color, (255, 214, 150), 0.5) });
        if self.ground.water[self.ground.at(x, z)] {
            // A tall splash and rings on the lake.
            for i in 0..3 {
                self.ripples.push(Ripple { x, z, age: -0.35 * i as f64, size: r });
            }
            for _ in 0..(18.0 + r * 13.0) as usize {
                let out = rng.random_range(0.0..TAU);
                let push = rng.random_range(0.0..1.0f64) * (3.0 + r * 1.6);
                self.bits.push(Flying {
                    kind: Bit::Drop,
                    x: x + rng.random_range(-0.4..0.4) * r,
                    z,
                    up: 0.0,
                    vx: out.cos() * push,
                    vz: out.sin() * push * FLAT,
                    vu: rng.random_range(0.35..1.0) * (15.0 + r * 5.5) * near.sqrt(),
                    age: 0.0,
                    life: 4.0,
                    color: mix((150, 196, 236), (240, 250, 255), rng.random_range(0.0..1.0)),
                });
            }
            for _ in 0..(r * 2.0) as usize {
                self.dust(&mut rng, x, z, r, (176, 196, 214));
            }
            return;
        }

        if self.ground.dig(x, z, r, rng.random_range(0..90_000)) {
            self.filling.push((1.2, x, z, r));
        }
        for p in &mut self.plants {
            if (p.x - x).hypot((p.z - z) / FLAT) < r * 1.7 {
                p.grown = 0.0;
            }
        }
        for _ in 0..(10.0 + r * 9.0) as usize {
            let out = rng.random_range(0.0..TAU);
            let push = rng.random_range(0.2..1.0f64) * (8.0 + r * 3.4) * near;
            self.bits.push(Flying {
                kind: Bit::Spark,
                x,
                z,
                up: 0.5,
                vx: out.cos() * push,
                vz: out.sin() * push * FLAT,
                vu: rng.random_range(0.3..1.0) * (13.0 + r * 3.8) * near,
                age: 0.0,
                life: rng.random_range(0.5..1.7),
                color,
            });
        }
        for _ in 0..(3.0 + r * 2.6) as usize {
            let dirt = if self.land == 1 { (150, 160, 184) } else { (128, 100, 80) };
            self.dust(&mut rng, x, z, r, dirt);
        }
        if big {
            self.shake = 0.7;
            for _ in 0..rng.random_range(6..=10) {
                let out = rng.random_range(0.0..TAU);
                let push = rng.random_range(0.5..1.0) * (r * 1.7 + 7.0);
                self.bits.push(Flying {
                    kind: Bit::Rock(rng.random_range(2.0..3.8)),
                    x,
                    z,
                    up: 1.0,
                    vx: out.cos() * push,
                    vz: out.sin() * push * FLAT,
                    vu: rng.random_range(20.0..38.0),
                    age: 0.0,
                    life: 9.0,
                    color: (255, 170, 80),
                });
            }
        }
    }

    fn dust(&mut self, rng: &mut ThreadRng, x: f64, z: f64, r: f64, color: Rgb) {
        let out = rng.random_range(0.0..TAU);
        self.bits.push(Flying {
            kind: Bit::Dust,
            x: x + out.cos() * r * 0.6,
            z: z + out.sin() * r * 0.6 * FLAT,
            up: rng.random_range(0.0..1.0),
            vx: out.cos() * r * rng.random_range(0.2..0.9) + 0.8,
            vz: out.sin() * r * 0.2,
            vu: rng.random_range(1.0..2.2 + r * 0.7),
            age: 0.0,
            life: rng.random_range(1.4..3.0 + r * 0.25),
            color,
        });
    }

    fn move_bits(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let mut landed = Vec::new();
        let mut rings = Vec::new();
        let ground = &self.ground;
        let mut smoke = Vec::new();
        for b in &mut self.bits {
            b.age += dt;
            b.x += b.vx * dt;
            b.z += b.vz * dt;
            b.up += b.vu * dt;
            match b.kind {
                Bit::Dust => {
                    let slow = (-dt * 1.3).exp();
                    b.vx = 0.9 + (b.vx - 0.9) * slow;
                    b.vz *= slow;
                    b.vu = 0.5 + (b.vu - 0.5) * slow;
                    continue;
                }
                Bit::Ember => b.vu -= 7.0 * dt,
                _ => b.vu -= 26.0 * dt,
            }
            if matches!(b.kind, Bit::Rock(_)) && rng.random_bool((dt * 14.0).min(1.0)) {
                smoke.push((b.x, b.z, b.up));
            }
            if b.vu < 0.0 && b.up <= ground.top(b.x, b.z) {
                let wet = ground.water[ground.at(b.x, b.z)];
                match b.kind {
                    Bit::Rock(r) => landed.push((b.x, b.z, r)),
                    Bit::Spark if !wet && b.vu < -9.0 => {
                        // Skips once and rolls out.
                        b.up = ground.top(b.x, b.z) + 0.1;
                        b.vu *= -0.35;
                        b.vx *= 0.5;
                        b.vz *= 0.5;
                        continue;
                    }
                    _ if wet && hash(b.x as i32, b.z as i32, 3) > 0.6 => rings.push((b.x, b.z)),
                    _ => {}
                }
                b.age = b.life;
            }
        }
        self.bits.retain(|b| b.age < b.life);
        for (x, z) in rings {
            if self.ripples.len() < 40 {
                self.ripples.push(Ripple { x, z, age: 0.0, size: 0.7 });
            }
        }
        for (x, z, up) in smoke {
            self.bits.push(Flying { kind: Bit::Dust, x, z, up, vx: 0.5, vz: 0.0, vu: 0.4, age: 0.0, life: 1.1, color: (120, 108, 104) });
        }
        let (w, d) = (self.dims.0 as f64, self.ground.d as f64);
        for (x, z, r) in landed {
            let r = r * self.ground.near(z);
            if x >= 0.0 && x < w && z >= 0.0 && z < d && !self.spared(x, z, r) {
                self.strike(x, z, r, (255, 170, 90), false);
            }
        }
    }

    fn burst(&mut self, m: &Meteor) {
        let mut rng = rand::rng();
        for _ in 0..16 {
            let (a, v) = (rng.random_range(0.0..TAU), rng.random_range(2.0..11.0f64));
            self.bits.push(Flying {
                kind: Bit::Ember,
                x: m.x,
                // Far away: the horizon row, high up.
                z: 0.0,
                up: self.top as f64 - m.y,
                vx: m.vx * 0.14 + a.cos() * v,
                vz: 0.0,
                vu: -m.vy * 0.10 + a.sin() * v,
                age: 0.0,
                life: rng.random_range(0.6..1.5),
                color: m.color,
            });
        }
    }
}

impl Mode for MeteorNightMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        let k = (height as usize * 2 / 90).max(1);
        let (w, h) = ((width as usize).div_ceil(k).max(1), (height as usize * 2).div_ceil(k).max(2));
        if self.dims != (w, h, k) {
            self.rebuild(w, h, k);
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.shake = (self.shake - dt).max(0.0);

        // The shower comes and goes. A wide sky gets more of them.
        let mut rng = rand::rng();
        let wave = 0.35 + 1.5 * smoothstep(0.25, 0.8, vnoise1(self.time / 14.0, self.seed));
        let busy = self.rate / 5.0 * wave * (w as f64 / 145.0).clamp(0.4, 2.0);
        self.next_pass -= dt * busy;
        self.next_hit -= dt * busy;
        self.next_big -= dt * if self.big == 2 { 2.5 } else { 1.0 };
        if self.next_pass <= 0.0 {
            self.next_pass = rng.random_range(0.3..1.7);
            self.send_past();
        }
        if self.next_hit <= 0.0 {
            self.next_hit = rng.random_range(1.0..4.0);
            // Mostly small.
            self.send_down(2.6 + 5.0 * rng.random_range(0.0..1.0f64).powi(3));
        }
        if self.next_big <= 0.0 {
            self.next_big = rng.random_range(28.0..50.0);
            if self.big > 0 {
                self.send_down((h as f64 * 0.17).clamp(5.0, 15.0) * rng.random_range(0.8..1.0));
            }
        }

        let mut out = Vec::new();
        for m in &mut self.meteors {
            m.age += dt;
            m.x += m.vx * dt;
            m.y += m.vy * dt;
        }
        let top = self.top as f64;
        let mut i = 0;
        while i < self.meteors.len() {
            let m = &self.meteors[i];
            let done = match m.hits {
                Some((_, z)) => m.y >= top + z,
                None => m.age > m.life || m.y > top - 3.0,
            };
            if done { out.push(self.meteors.swap_remove(i)) } else { i += 1 }
        }
        for m in out {
            match m.hits {
                Some((x, z)) => {
                    let r = (m.size - 0.2) / 0.24;
                    self.strike(x, z, r, m.color, m.vy < 60.0 && r > 7.7 * self.ground.near(z));
                }
                None if m.bursts => self.burst(&m),
                None => {}
            }
        }
        self.move_bits(dt);
        for f in &mut self.flashes {
            f.power *= (-dt * 3.4).exp();
        }
        self.flashes.retain(|f| f.power > 0.02);
        for r in &mut self.ripples {
            r.age += dt;
        }
        self.ripples.retain(|r| r.age < 1.6 + r.size * 0.4);
        for f in &mut self.filling {
            f.0 -= dt;
        }
        for (_, x, z, r) in self.filling.extract_if(.., |f| f.0 <= 0.0).collect::<Vec<_>>() {
            self.ground.flood(x, z, r);
            for _ in 0..(r * 3.0) as usize {
                self.dust(&mut rng, x, z, r * 0.7, (196, 206, 216));
            }
        }
        self.ground.settle(dt, self.lasts * 60.0);
        for p in &mut self.plants {
            p.grown = (p.grown + dt / (self.lasts * 45.0)).min(1.0);
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let (cols, rows) = (width as usize, height as usize);
        let (w, h, k) = self.dims;
        if w == 0 || cols.div_ceil(k).max(1) != w || (rows * 2).div_ceil(k).max(2) != h {
            return blank(cols, rows);
        }
        self.paint().enlarged(k, cols, rows * 2).to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::slider("rate", "Meteors", 1.0, 10.0, 1.0, self.rate),
            Param::choice("big", "Big impacts", BIG, self.big),
            Param::choice("colors", "Meteor colours", COLORS, self.colors),
            Param::choice("land", "Land", LANDS, self.land),
            Param::toggle("lake", "Lake", self.lake),
            Param::toggle("camp", "Campers", self.camp),
            Param::slider("lasts", "Craters last (minutes)", 1.0, 10.0, 1.0, self.lasts),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        let on = v >= 0.5;
        match id {
            "rate" => self.rate = v.clamp(1.0, 10.0),
            "big" => self.big = (v as usize).min(BIG.len() - 1),
            "colors" => self.colors = (v as usize).min(COLORS.len() - 1),
            "lasts" => self.lasts = v.clamp(1.0, 10.0),
            "land" => {
                self.land = (v as usize).min(LANDS.len() - 1);
                self.sky = self.paint_sky(self.dims.0, self.top);
            }
            // These change the ground itself, so it starts again.
            "lake" if on != self.lake => {
                self.lake = on;
                self.dims = (0, 0, 1);
            }
            "camp" if on != self.camp => {
                self.camp = on;
                self.dims = (0, 0, 1);
            }
            _ => {}
        }
    }
}

// ── Painting ────────────────────────────────────────────────────────

impl MeteorNightMode {
    /// The still part of the sky: colour, Milky Way, moon and far mesas.
    fn paint_sky(&self, w: usize, top: usize) -> Layer {
        let mut s = Layer::new(w, top);
        let (wf, tf) = (w as f64, top.max(1) as f64);
        let moon = (wf * 0.86, tf * 0.22);
        for y in 0..top as i32 {
            for x in 0..w as i32 {
                let (xf, yf) = (x as f64, y as f64);
                let f = yf / tf;
                let mut c = if f < 0.6 { mix((7, 8, 26), (22, 24, 62), f / 0.6) } else { mix((22, 24, 62), (70, 54, 96), (f - 0.6) / 0.4) };
                // A band of far stars across the sky.
                let off = (yf - tf * 0.95 + xf / wf * tf * 1.1) / (tf * 0.30);
                let band = (-off * off).exp();
                let cloud = vnoise2(xf * 0.09, yf * 0.13, 201) * 0.65 + vnoise2(xf * 0.24, yf * 0.3, 202) * 0.35;
                let rift = smoothstep(0.10, 0.42, (off - 0.35 + 0.9 * (cloud - 0.5)).abs());
                c = add(c, mix((92, 84, 150), (176, 126, 150), cloud), 0.62 * band * cloud * (0.35 + 0.65 * rift));
                if hash(x, y, 203) > 0.985 - 0.045 * band {
                    c = add(c, (196, 202, 236), 0.14 + 0.5 * hash(x, y, 204).powi(3));
                }
                let d = (xf - moon.0).hypot(yf - moon.1);
                c = add(c, (190, 200, 230), 0.26 * (1.0 - d / 16.0).max(0.0).powi(2));
                let edge = (3.7 - d).clamp(0.0, 1.0);
                if edge > 0.0 {
                    let dark = vnoise2(xf * 0.7, yf * 0.7, 205) > 0.62;
                    c = mix(c, if dark { (196, 196, 194) } else { (238, 236, 222) }, edge);
                }
                s.set(x, y, c);
            }
        }
        // Flat-topped mesas, the far row paler.
        for (row, (tall, wide, seed)) in [(0.20, 0.035, 206), (0.13, 0.055, 207)].into_iter().enumerate() {
            for x in 0..w as i32 {
                let n = vnoise1(x as f64 * wide + 9.0, seed);
                let step = smoothstep(0.42, 0.50, n) * 0.55 + smoothstep(0.62, 0.68, n) * 0.45;
                let high = (0.12 + 0.88 * step) * tall * tf + vnoise1(x as f64 * 0.4, seed + 9);
                for y in (tf - high).round().max(0.0) as i32..top as i32 {
                    let layers = if (y / 2) % 2 == 0 { 1.0 } else { 0.88 };
                    let far: Rgb = if self.land == 1 { (96, 102, 146) } else { (74, 52, 92) };
                    let near: Rgb = if self.land == 1 { (66, 76, 118) } else { (48, 34, 66) };
                    s.set(x, y, scale(if row == 0 { far } else { near }, layers));
                }
            }
        }
        s
    }

    fn paint(&self) -> Canvas {
        let (w, h, _) = self.dims;
        let top = self.top as i32;
        let mut c = Canvas { w, h, pix: vec![(0, 0, 0); w * h] };
        c.stamp_at(&self.sky, 0, 0, false, |p| p);
        // A few of the stars twinkle.
        for y in 0..(top * 7 / 10) {
            for x in 0..w as i32 {
                if hash(x, y, 208) > 0.993 {
                    let tw = 0.5 + 0.5 * (self.time * (1.0 + 2.0 * hash(x, y, 209)) + hash(x, y, 210) * TAU).sin();
                    c.blend(x, y, (236, 238, 255), 0.25 + 0.7 * tw);
                }
            }
        }
        // Impacts light up the sky above them too.
        for f in &self.flashes {
            for y in (top - (f.reach * 0.7) as i32).max(0)..top {
                for x in (f.x - f.reach) as i32..=(f.x + f.reach) as i32 {
                    let d = (x as f64 - f.x).hypot((top - y) as f64 * 1.4 + f.z * 0.5) / f.reach;
                    c.glow(x, y, f.color, 0.26 * f.power.min(1.0) * (1.0 - d).max(0.0).powi(2));
                }
            }
        }
        for m in &self.meteors {
            self.paint_meteor(&mut c, m, i32::MIN, top);
        }
        self.paint_bits(&mut c, |b| b.kind == Bit::Ember);
        self.paint_ground(&mut c);
        self.paint_things(&mut c);
        self.paint_bits(&mut c, |b| b.kind != Bit::Ember);
        for m in &self.meteors {
            self.paint_meteor(&mut c, m, top, h as i32);
        }
        if self.shake > 0.0 {
            // A big one shakes the view a pixel up and down.
            let by = ((self.shake * 42.0).sin() * self.shake * 2.2).round() as i32;
            if by != 0 {
                let old = c.pix.clone();
                for y in 0..h {
                    let from = (y as i32 + by).clamp(0, h as i32 - 1) as usize;
                    c.pix[y * w..(y + 1) * w].copy_from_slice(&old[from * w..(from + 1) * w]);
                }
            }
        }
        c
    }

    /// Only the rows from `from` up to `to`, so one can pass behind the
    /// horizon line and still be seen in front of the ground.
    fn paint_meteor(&self, c: &mut Canvas, m: &Meteor, from: i32, to: i32) {
        let v = m.vx.hypot(m.vy).max(1.0);
        let (ux, uy) = (m.vx / v, m.vy / v);
        let big = m.size > 1.8;
        let fade = match m.hits {
            None => (m.age * 9.0).min(1.0) * ((m.life - m.age) * 5.0).clamp(0.0, 1.0),
            Some(_) => 1.0,
        };
        let long = (v * 0.17 + m.size * 9.0).min(46.0);
        let wide = m.size + 0.35;
        let reach = (m.size * 5.5 + 3.0).ceil();
        let (tx, ty) = (m.x - ux * long, m.y - uy * long);
        let x0 = (tx.min(m.x) - reach) as i32;
        let x1 = (tx.max(m.x) + reach) as i32;
        let y0 = ((ty.min(m.y) - reach) as i32).max(from);
        let y1 = ((ty.max(m.y) + reach) as i32).min(to - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f64 - m.x, y as f64 - m.y);
                let back = -(dx * ux + dy * uy);
                let side = (dx * uy - dy * ux).abs();
                let d = dx.hypot(dy);
                c.glow(x, y, m.color, 0.42 * fade * (1.0 - d / reach).max(0.0).powi(2));
                if back > 0.0 && back < long {
                    let q = 1.0 - back / long;
                    let edge = (wide * (0.25 + 0.75 * q) - side + 0.5).clamp(0.0, 1.0);
                    // Big ones trail flickering fire.
                    let rough = if big { 0.65 + 0.35 * hash(x, y, (self.time * 18.0) as u32) } else { 1.0 };
                    let col = if big { mix((200, 60, 30), (255, 214, 120), q * q) } else { mix(scale(m.color, 0.75), m.color, q) };
                    c.blend(x, y, col, edge * q * q * fade * rough);
                }
                let head = (m.size + 0.5 - d).clamp(0.0, 1.0);
                c.blend(x, y, mix(m.color, (255, 255, 246), 0.75), head * fade);
            }
        }
    }

    fn paint_ground(&self, c: &mut Canvas) {
        let g = &self.ground;
        let (w, d, top) = (g.w, g.d, self.top);
        let sky: Vec<Rgb> = c.pix[..w * top].to_vec();
        let snow = self.land == 1;
        let dirt: Rgb = if snow { (182, 188, 204) } else { (192, 138, 98) };
        let fresh: Rgb = if snow { (232, 236, 244) } else { (232, 188, 142) };
        let burnt: Rgb = if snow { (84, 84, 104) } else { (84, 60, 56) };
        // Falling ones light the ground they are about to hit.
        let mut lights: Vec<(f64, f64, f64, f64, Rgb)> = self.flashes.iter().map(|f| (f.x, f.z, f.power * 1.5, f.reach, f.color)).collect();
        for m in &self.meteors {
            if let Some((x, z)) = m.hits {
                let left = (x - m.x).hypot(top as f64 + z - m.y);
                let near = (1.0 - left / 46.0).max(0.0);
                if near > 0.0 {
                    lights.push((x, z, near * near * (0.35 + m.size * 0.5).min(1.4), 7.0 + m.size * 13.0, m.color));
                }
            }
        }
        for b in &self.bits {
            if let Bit::Rock(r) = b.kind {
                lights.push((b.x, b.z, 0.5 / (1.0 + b.up * 0.15), 4.0 + r * 2.0, b.color));
            }
        }
        if let Some((x, z)) = self.camp_at() {
            lights.push((x + 9.0, z + 2.0, 0.85 + 0.2 * (vnoise1(self.time * 7.0, 211) - 0.5), 17.0, (255, 160, 74)));
        }

        for x in 0..w {
            // Near to far: each row shows only what rises above the last.
            let mut edge = (top + d) as i32;
            for z in (0..d).rev() {
                let i = z * w + x;
                let up = if g.water[i] { WATER_LEVEL } else { g.high[i] };
                let y = (top + z) as i32 - up.round() as i32;
                let y = y.max(top as i32 - 3);
                if y >= edge {
                    continue;
                }
                let (xf, zf) = (x as f64, z as f64);
                let far = 1.0 - zf / d as f64;
                let mut light = (0.0, 0.0, 0.0);
                for &(lx, lz, power, reach, col) in &lights {
                    let near = 1.0 - (xf - lx).hypot((zf - lz) / FLAT) / reach;
                    if near > 0.0 {
                        let k = power * near * near / 255.0;
                        light = (light.0 + col.0 as f64 * k, light.1 + col.1 as f64 * k, light.2 + col.2 as f64 * k);
                    }
                }
                let col = if g.water[i] {
                    self.water_color(&sky, x, z, light)
                } else {
                    let at = |x: i32, z: i32| g.high[z.clamp(0, d as i32 - 1) as usize * w + x.clamp(0, w as i32 - 1) as usize];
                    let (xi, zi) = (x as i32, z as i32);
                    let across = at(xi + 1, zi) - at(xi - 1, zi);
                    let along = at(xi, zi + 1) - at(xi, zi - 1);
                    // The moon is on the right: slopes that fall away to
                    // the right are bright, the others are in shadow.
                    let slope = ((-across * 0.36 - along * 0.16) / g.near(zf).sqrt()).clamp(-0.72, 1.0);
                    let wind = 0.04 * (zf * 1.9 / g.near(zf) + 2.4 * vnoise2(xf * 0.07, zf * 0.2, 212) * TAU).sin();
                    let grain = 0.96 + 0.07 * hash(xi, zi, 213) + wind;
                    let b = g.burnt[i];
                    let base = scale(if b > 0.0 { mix(dirt, burnt, b) } else { mix(dirt, fresh, -b) }, grain);
                    // Moonlight is dim and blue; other light shows the true colour.
                    // Bowls lie in shade and rims stand in the light.
                    let rise = g.high[i] - g.rest[i];
                    let m = 0.62 + 0.34 * slope + if rise > 0.0 { 0.30 * rise.min(1.3) } else { 0.20 * rise.max(-1.9) };
                    let moon = (base.0 as f64 * m * 0.70, base.1 as f64 * m * 0.78, base.2 as f64 * m * if snow { 0.98 } else { 1.10 } + 6.0);
                    let s = |a: f64, b: u8, l: f64| (a + b as f64 * l * (1.0 + slope * 0.5)).clamp(0.0, 255.0) as u8;
                    let mut col = (s(moon.0, base.0, light.0), s(moon.1, base.1, light.1), s(moon.2, base.2, light.2));
                    col = mix(col, (70, 54, 96), 0.55 * far * far);
                    let hot = g.heat[i];
                    if hot > 0.01 {
                        let flick = 0.88 + 0.12 * (self.time * 3.0 + hash(xi, zi, 214) * TAU).sin();
                        let glow = if hot > 0.55 { mix((255, 120, 36), (255, 236, 170), (hot - 0.55) / 0.45) } else { mix((120, 20, 14), (255, 120, 36), hot / 0.55) };
                        col = mix(col, glow, (hot * 2.2).min(1.0) * flick);
                    }
                    col
                };
                for yy in y..edge {
                    c.set(x as i32, yy, col);
                }
                edge = y;
            }
            // A dip right at the horizon would leave a gap.
            for y in top as i32..edge {
                c.set(x as i32, y, scale(c.pix[(edge as usize).min(self.dims.1 - 1) * w + x], 1.0));
            }
        }
    }

    fn water_color(&self, sky: &[Rgb], x: usize, z: usize, light: (f64, f64, f64)) -> Rgb {
        let (w, top) = (self.dims.0, self.top);
        let (xf, zf) = (x as f64, z as f64);
        let mut push = 0.6 * (zf * 1.7 - self.time * 1.3 + 3.0 * vnoise1(xf * 0.11, 215)).sin();
        let mut shine = 0.0f64;
        for r in &self.ripples {
            if r.age <= 0.0 {
                continue;
            }
            let far = (xf - r.x).hypot((zf - r.z) / FLAT);
            let ring = r.age * (7.0 + r.size);
            let life = 1.6 + r.size * 0.4;
            let on = (1.0 - (far - ring).abs() / 1.5).max(0.0) * (1.0 - r.age / life);
            shine += on * (0.35 + r.size * 0.12).min(0.9);
            push += on * 3.0;
        }
        // The sky upside down, bent by the waves.
        let y = (top as f64 - 1.0 - zf * 1.7 - push.abs()).clamp(0.0, top as f64 - 1.0) as usize;
        let mx = (xf + push).round().clamp(0.0, w as f64 - 1.0) as usize;
        let mut col = mix(sky[y * w + mx], (18, 40, 78), 0.42);
        if push > 0.52 && hash(x as i32 / 3, z as i32, (self.time * 1.5) as u32) > 0.72 {
            col = add(col, (120, 140, 180), 0.25);
        }
        col = mix(col, (206, 226, 246), shine.min(0.85));
        let k = |a: u8, l: f64| (a as f64 + 105.0 * l).min(255.0) as u8;
        (k(col.0, light.0), k(col.1, light.1), k(col.2, light.2))
    }

    fn paint_things(&self, c: &mut Canvas) {
        const TALL: &[&str] = &["..g...", "g.gd..", "g.gd.g", "gggd.g", "..gddd", "..gd..", "..gd.."];
        const SMALL: &[&str] = &["g.g", "ggd", ".gd"];
        const STONE: &[&str] = &[".ss.", "ssdd"];
        const PINE: &[&str] = &["..w..", ".wgg.", ".ggd.", "wwggd", ".ggd.", "wgggd", "..n.."];
        let snow = self.land == 1;
        let lit = |x: f64, z: f64| {
            let mut l = 0.0;
            for f in &self.flashes {
                l += f.power * (1.0 - (x - f.x).hypot((z - f.z) / FLAT) / f.reach).max(0.0);
            }
            l
        };
        for p in &self.plants {
            let size = self.ground.near(p.z) * p.grown;
            if p.grown < 0.25 {
                continue;
            }
            let rows = match (p.kind, snow) {
                (0, false) => TALL,
                (0, true) => PINE,
                (1, _) => STONE,
                _ => SMALL,
            };
            let glow = 0.46 + 0.8 * lit(p.x, p.z).min(1.0);
            let y = (self.top as f64 + p.z - self.ground.top(p.x, p.z)).round();
            Sprite::standing(rows, p.x, y, size).draw(c, |ch| {
                Some(scale(
                    match ch {
                        b'g' => (84, 132, 104),
                        b'd' => (52, 88, 84),
                        b's' => (160, 146, 156),
                        b'w' => (222, 230, 246),
                        b'n' => (96, 70, 58),
                        _ => return None,
                    },
                    glow,
                ))
            });
        }
        // Two campers, their tent, a fire and a telescope.
        let Some((x, z)) = self.camp_at() else { return };
        const TENT: &[&str] = &["......o......", ".....ooy.....", "....oooyy....", "...ooookyy...", "..oooookkyy..", ".oooooykkkyy.", "oooooyyykkyyy"];
        const PEOPLE: &[&str] = &[".f....f.", ".bb..rr.", "bbb..rrr", "bnn..nnr"];
        const SCOPE: &[&str] = &["....l", "..ll.", "ll...", ".n...", "n.n.."];
        let y = (self.top as f64 + z).round();
        let flick = 0.92 + 0.16 * vnoise1(self.time * 7.0, 211);
        let ink = |ch: u8| -> Option<Rgb> {
            Some(scale(
                match ch {
                    b'o' => (198, 104, 58),
                    b'y' => (232, 156, 82),
                    b'k' => (84, 46, 40),
                    b'f' => (238, 184, 142),
                    b'b' => (74, 112, 178),
                    b'r' => (186, 66, 76),
                    b'n' => (92, 66, 58),
                    b'l' => (196, 204, 220),
                    _ => return None,
                },
                0.86 * flick,
            ))
        };
        Sprite::standing(TENT, x - 2.0, y, 1.0).draw(c, ink);
        Sprite::standing(PEOPLE, x + 16.0, y + 1.0, 1.0).draw(c, ink);
        Sprite::standing(SCOPE, x - 12.0, y + 1.0, 1.0).draw(c, ink);
        let (fx, fy) = (x + 9.0, y + 1.0);
        for dx in -1i32..=1 {
            c.put(fx + dx as f64, fy + 1.0, (92, 54, 40), 1.0);
            let tall = 1.0 + (2.6 - dx.abs() as f64 * 1.3) * vnoise1(self.time * 9.0 + dx as f64 * 5.0, 216);
            for i in 0..tall.round() as i32 {
                c.put(fx + dx as f64, fy - i as f64, mix((255, 226, 130), (244, 92, 30), i as f64 / 3.0), 1.0);
            }
        }
    }

    fn paint_bits(&self, c: &mut Canvas, which: impl Fn(&Flying) -> bool) {
        let mut hot = Vec::new();
        for b in self.bits.iter().filter(|b| which(b)) {
            let (x, y) = (b.x, self.top as f64 + b.z - b.up);
            let q = b.age / b.life;
            match b.kind {
                Bit::Dust => {
                    let near = self.flashes.iter().map(|f| f.power * (1.0 - (b.x - f.x).abs() / f.reach).max(0.0)).sum::<f64>();
                    let col = add(scale(b.color, 0.62), (255, 190, 120), 0.5 * near.min(1.0));
                    c.disk(x, y, 0.8 + 2.4 * q, col, 0.42 * (1.0 - q) * (q * 8.0).min(1.0));
                }
                Bit::Drop => c.put(x, y, b.color, 0.9),
                _ => hot.push((b, x, y, q)),
            }
        }
        for (b, x, y, q) in hot {
            match b.kind {
                Bit::Rock(r) => {
                    c.disk(x, y, r * 0.5, (255, 150, 60), 1.0);
                    c.put(x, y, (255, 236, 180), 1.0);
                }
                _ => {
                    let cool = if q < 0.35 { mix((255, 252, 230), b.color, q / 0.35) } else { mix(b.color, (150, 30, 16), (q - 0.35) / 0.65) };
                    c.put(x, y, cool, 1.0 - q * q);
                    c.put(x - b.vx * 0.03, y + b.vu * 0.03, cool, 0.4 * (1.0 - q));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crater_is_a_bowl_with_a_rim() {
        let mut g = Ground::new(100, 50, 5, false);
        g.rest.fill(0.0);
        g.high.fill(0.0);
        g.dig(50.0, 25.0, 7.0, 1);
        assert!(g.high[25 * 100 + 50] < -1.0);
        assert!(g.high[25 * 100 + 58] > 0.4);
        // A second one cuts through the first one's rim.
        g.dig(58.0, 25.0, 4.0, 2);
        assert!(g.high[25 * 100 + 58] < -0.3);
    }

    #[test]
    fn hours_of_impacts_never_wreck_the_scene() {
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(hours_of_impacts);
            }
        });
    }

    fn hours_of_impacts() {
        let mut m = MeteorNightMode::new(1.0, ColorProvider::natural(1.0));
        m.set_param("rate", 10.0);
        m.set_param("big", 2.0);
        m.set_param("lasts", 10.0);
        let (mut most, mut wettest) = (0, 0);
        for i in 0..20 * 3600 {
            m.update(0.05, 145, 40, 0.0);
            most = most.max(m.bits.len());
            if i % 100 == 0 {
                wettest = wettest.max(m.ground.water.iter().filter(|w| **w).count());
            }
        }
        let lake = m.ground.lake.iter().filter(|w| **w).count();
        println!("most bits {most}, lake {lake} cells, at most {wettest}");
        assert!(wettest < lake * 2 && most < 3000);
        assert!(m.ground.high.iter().all(|h| (-6.1..=4.6).contains(h)));
    }
}
