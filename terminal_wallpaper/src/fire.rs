// ===== src/fire.rs =====
//
// A fire that burns real logs, for any mode to use.
//
// Flames: a grid of heat. Burning logs and embers put heat in; every step
// it is carried upwards on a swirling wind, spreads a little and cools.
// Nothing draws a flame shape. The colour of a pixel is just its heat.
//
// Logs: each is a line with two ends that fall on their own, held up by the
// ground and the logs beneath it, so a pile leans, slips and settles. A log
// gets thinner as it burns, then snaps in two and drops what was resting on
// it. When little is left the fire sinks to embers, and new logs fall on.
//
// `Fire::new(w, h)` fills a box of that size; `paint` puts it on a canvas.

use crate::pixel::{hash, mix, scale, smoothstep, vnoise1, vnoise2, Canvas, Rgb};
use rand::rngs::ThreadRng;
use rand::RngExt;

pub const FLAMES: &[&str] = &["Normal", "Blue", "Green"];

/// Colours from cool to hot, in the order of `FLAMES`.
const RAMPS: [[(f64, Rgb); 6]; 3] = [
    [(0.0, (60, 8, 6)), (0.22, (170, 28, 12)), (0.42, (242, 92, 20)), (0.62, (255, 162, 40)), (0.80, (255, 222, 104)), (1.0, (255, 250, 214))],
    [(0.0, (8, 10, 60)), (0.22, (24, 44, 170)), (0.42, (36, 110, 240)), (0.62, (70, 180, 255)), (0.80, (160, 228, 255)), (1.0, (244, 252, 255))],
    [(0.0, (6, 40, 20)), (0.22, (14, 110, 44)), (0.42, (40, 190, 70)), (0.62, (120, 236, 90)), (0.80, (206, 255, 140)), (1.0, (250, 255, 224))],
];

const TICK: f64 = 1.0 / 40.0;
/// Seconds a whole log and a snapped half last at normal burn speed.
const LOG_SECS: f64 = 62.0;
const HALF_SECS: f64 = 13.0;

/// What the user can change.
#[derive(Clone, Copy)]
pub struct Settings {
    pub size: f64,
    pub burn: f64,
    pub wind: f64,
    pub flames: usize,
}

struct Log {
    /// Left and right ends: `x` is fixed, the heights fall.
    xa: f64,
    xb: f64,
    ya: f64,
    yb: f64,
    va: f64,
    vb: f64,
    r0: f64,
    /// Wood left, 1 to 0.
    fuel: f64,
    /// How well it has caught, 0 to 1.
    lit: f64,
    secs: f64,
    half: bool,
    seed: i32,
    resting: bool,
}

impl Log {
    fn r(&self) -> f64 {
        self.r0 * (0.45 + 0.55 * self.fuel.max(0.0).powf(0.7))
    }

    fn y_at(&self, x: f64) -> f64 {
        self.ya + (self.yb - self.ya) * ((x - self.xa) / (self.xb - self.xa)).clamp(0.0, 1.0)
    }

    /// How hard it is burning.
    fn blaze(&self) -> f64 {
        self.lit * smoothstep(-0.02, 0.3, self.fuel) * (0.75 + 0.25 * smoothstep(1.0, 0.8, self.fuel))
    }
}

struct Spark {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    age: f64,
    life: f64,
}

pub struct Fire {
    pub w: usize,
    pub h: usize,
    heat: Vec<f32>,
    next: Vec<f32>,
    /// Bottom of the pile first.
    logs: Vec<Log>,
    sparks: Vec<Spark>,
    embers: f64,
    time: f64,
    left_over: f64,
    pile: f64,
    log_len: f64,
    log_r: f64,
    /// Logs in a full pile.
    full: usize,
    feeding: bool,
    next_log: f64,
    glow: f64,
    ramp: Vec<Rgb>,
    flames: usize,
    pub snapped: u32,
}

impl Fire {
    pub fn new(w: usize, h: usize, set: &Settings) -> Self {
        let (wf, hf) = (w.max(1) as f64, h.max(1) as f64);
        let pile = (wf * 0.86).min(hf * 1.35);
        let log_len = (pile * 0.62).min(hf * 0.62).max(3.0);
        let mut f = Fire {
            w,
            h,
            heat: vec![0.0; w * h],
            next: vec![0.0; w * h],
            logs: Vec::new(),
            sparks: Vec::new(),
            embers: 0.6,
            time: rand::rng().random_range(0.0..500.0),
            left_over: 0.0,
            pile,
            log_len,
            log_r: (hf * 0.056).max(0.8),
            full: (pile / log_len * 1.8).round().max(2.0) as usize,
            feeding: false,
            next_log: 0.0,
            glow: 0.8,
            ramp: Vec::new(),
            flames: usize::MAX,
            snapped: 0,
        };
        // Start with a pile that is already burning well.
        let mut rng = rand::rng();
        for _ in 0..f.full {
            f.add_log(&mut rng);
            for _ in 0..90 {
                f.settle(1.0 / 60.0, false);
            }
        }
        for l in &mut f.logs {
            l.lit = 1.0;
            l.fuel = rng.random_range(0.55..1.0);
        }
        for _ in 0..90 {
            f.step(set);
        }
        f
    }

    /// How bright the fire is, about 0 to 1, with its flicker.
    pub fn glow(&self) -> f64 {
        self.glow * (0.88 + 0.14 * vnoise1(self.time * 7.0, 91) + 0.08 * vnoise1(self.time * 17.0, 92))
    }

    /// Light from the fire in the chosen colour.
    pub fn light(&self) -> Rgb {
        [(255, 168, 86), (110, 170, 255), (150, 240, 130)][self.flames.min(2)]
    }

    /// Top of the bed of ash and embers.
    fn ground(&self, x: f64) -> f64 {
        let h = self.h as f64;
        let d = (x - self.w as f64 / 2.0) / (self.pile * 0.56);
        h - 1.0 - h * (0.035 + 0.035 * self.embers) * (1.0 - d * d).max(0.0) - 0.8 * vnoise1(x * 0.35, 17)
    }

    /// Drop a log where the pile is lowest.
    fn add_log(&mut self, rng: &mut ThreadRng) {
        let half = self.log_len * rng.random_range(0.36..0.52);
        let mid = self.w as f64 / 2.0;
        let reach = (self.pile / 2.0 - half).max(0.0);
        let r0 = self.log_r * rng.random_range(0.85..1.15);
        let mut best = (f64::MIN, mid);
        for _ in 0..12 {
            let cx = mid + rng.random_range(-1.0..=1.0) * reach;
            let top = (0..=8)
                .map(|i| {
                    let x = cx - half + half * 0.25 * i as f64;
                    self.logs.iter().filter(|l| x > l.xa && x < l.xb).map(|l| l.y_at(x) - l.r()).fold(self.ground(x), f64::min)
                })
                .fold(f64::MAX, f64::min);
            if top > best.0 {
                best = (top, cx);
            }
        }
        let tilt = rng.random_range(-0.22..0.22) * half;
        let y = -r0 - tilt.abs() - 1.0;
        self.logs.push(Log {
            xa: best.1 - half,
            xb: best.1 + half,
            ya: y - tilt,
            yb: y + tilt,
            va: 0.0,
            vb: 0.0,
            r0,
            fuel: 1.0,
            lit: 0.0,
            secs: LOG_SECS * rng.random_range(0.8..1.2),
            half: false,
            seed: rng.random_range(0..10_000),
            resting: false,
        });
    }

    fn burst(&mut self, x0: f64, x1: f64, y: f64, n: usize) {
        let mut rng = rand::rng();
        let h = self.h as f64;
        for _ in 0..n {
            if self.sparks.len() > 160 {
                return;
            }
            self.sparks.push(Spark {
                x: rng.random_range(x0..=x1.max(x0 + 0.1)),
                y,
                vx: rng.random_range(-0.22..0.22) * h,
                vy: rng.random_range(-0.95..-0.3) * h,
                age: 0.0,
                life: rng.random_range(0.5..1.7),
            });
        }
    }

    // ── Updating ──

    pub fn update(&mut self, dt: f64, set: &Settings) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        if self.flames != set.flames {
            self.flames = set.flames.min(RAMPS.len() - 1);
            self.ramp = (0..=100).map(|i| colour(self.flames, i as f64 / 100.0)).collect();
        }
        self.time += dt;
        self.burn(dt * set.burn, dt);
        self.settle(dt * 0.5, true);
        self.settle(dt * 0.5, true);
        self.left_over = (self.left_over + dt).min(TICK * 4.0);
        while self.left_over >= TICK {
            self.left_over -= TICK;
            self.step(set);
        }
        let mut rng = rand::rng();
        let blaze: f64 = self.logs.iter().map(|l| l.blaze() * if l.half { 0.4 } else { 1.0 }).sum::<f64>() / self.full as f64;
        let want = (0.16 + 0.24 * self.embers + 0.75 * blaze).min(1.15) * (0.75 + 0.25 * set.size);
        self.glow += (want - self.glow) * (1.0 - (-dt * 2.0).exp());
        // The odd crackle.
        if rng.random_range(0.0..1.0) < dt * (0.4 + 3.0 * blaze) && !self.logs.is_empty() {
            let l = &self.logs[rng.random_range(0..self.logs.len())];
            if l.lit > 0.4 {
                let x = rng.random_range(l.xa..l.xb);
                let y = l.y_at(x) - l.r();
                let n = if rng.random_range(0..6) == 0 { 7 } else { 1 };
                self.burst(x - 1.0, x + 1.0, y, n);
            }
        }
        let push = self.gust(set) * self.h as f64;
        for s in &mut self.sparks {
            s.age += dt;
            s.vx += ((self.time * 6.0 + s.y * 0.3).sin() * 0.5 * self.h as f64 + push) * dt;
            s.vy *= 1.0 - 0.5 * dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
        }
        self.sparks.retain(|s| s.age < s.life);
    }

    fn gust(&self, set: &Settings) -> f64 {
        set.wind * 1.3 * ((vnoise1(self.time * 0.35, 5) - 0.5) * 2.2 + (vnoise1(self.time * 1.3, 6) - 0.5) * 0.7)
    }

    fn burn(&mut self, dt: f64, real: f64) {
        let mut rng = rand::rng();
        let mut fed = 0.0;
        for l in &mut self.logs {
            // It catches from the fire under it.
            if l.resting {
                l.lit = (l.lit + dt / 5.0).min(1.0);
            }
            let used = dt * l.lit / if l.half { HALF_SECS } else { l.secs };
            l.fuel -= used;
            fed += used * if l.half { 0.3 } else { 0.5 };
        }
        self.embers = (self.embers + fed - dt * 0.012 * (0.4 + self.embers)).clamp(0.12, 1.0);

        // Worn through: a whole log becomes two halves.
        let mut i = 0;
        while i < self.logs.len() {
            if self.logs[i].fuel > if self.logs[i].half { 0.0 } else { 0.1 } {
                i += 1;
                continue;
            }
            let l = self.logs.remove(i);
            if l.half {
                continue;
            }
            self.snapped += 1;
            let r0 = l.r();
            let cut = l.xa + (l.xb - l.xa) * rng.random_range(0.4..0.6);
            let y = l.y_at(cut);
            for (xa, ya, xb, yb) in [(l.xa, l.ya, cut - 0.5, y), (cut + 0.5, y, l.xb, l.yb)] {
                if xb - xa > 1.5 {
                    self.logs.insert(i, Log { xa, ya, xb, yb, va: 0.0, vb: 0.0, r0, fuel: 1.0, lit: l.lit, secs: 0.0, half: true, seed: l.seed + i as i32, resting: true });
                    i += 1;
                }
            }
            self.burst(cut - 3.0, cut + 3.0, y, 16);
        }

        // It is left to sink to embers before more wood goes on.
        let count = self.logs.iter().filter(|l| !l.half).count();
        if count == 0 && self.logs.iter().all(|l| l.fuel < 0.25) {
            self.feeding = true;
        }
        self.next_log -= real;
        if self.feeding && self.next_log <= 0.0 {
            if count >= self.full {
                self.feeding = false;
            } else {
                self.add_log(&mut rng);
                self.next_log = 2.4;
            }
        }
    }

    /// Let the logs fall until something holds them up.
    fn settle(&mut self, dt: f64, sparks: bool) {
        let g = self.h as f64 * 2.6;
        let mut landed: Vec<(f64, f64, f64, f64)> = Vec::new();
        for i in 0..self.logs.len() {
            let (was_a, was_b) = (self.logs[i].ya, self.logs[i].yb);
            let hit = self.logs[i].va.max(self.logs[i].vb);
            {
                let l = &mut self.logs[i];
                l.va += g * dt;
                l.vb += g * dt;
                l.ya += l.va * dt;
                l.yb += l.vb * dt;
            }
            let r = self.logs[i].r();
            let (xa, xb) = (self.logs[i].xa, self.logs[i].xb);
            let mut touching = false;
            for _ in 0..6 {
                // The place where it has sunk in deepest.
                let mut worst = (0.001, 0.0);
                let n = ((xb - xa) / 1.5).ceil().max(1.0) as usize;
                for s in 0..=n {
                    let x = xa + (xb - xa) * s as f64 / n as f64;
                    let floor = self.logs[..i].iter().filter(|o| x > o.xa && x < o.xb).map(|o| o.y_at(x) - o.r()).fold(self.ground(x), f64::min);
                    let deep = self.logs[i].y_at(x) + r - floor;
                    if deep > worst.0 {
                        worst = (deep, s as f64 / n as f64);
                    }
                }
                if worst.0 <= 0.001 {
                    break;
                }
                // Push it out there, turning the log about its far end.
                touching = true;
                let (deep, k) = worst;
                let share = (1.0 - k).powi(2) + k * k;
                let l = &mut self.logs[i];
                l.ya -= deep * (1.0 - k) / share;
                l.yb -= deep * k / share;
            }
            let l = &mut self.logs[i];
            if touching {
                l.va = l.va.min((l.ya - was_a) / dt).max(0.0) * 0.9;
                l.vb = l.vb.min((l.yb - was_b) / dt).max(0.0) * 0.9;
                l.resting = true;
                if sparks && hit > self.h as f64 * 0.30 {
                    landed.push((l.xa, l.xb, l.ya.max(l.yb) + r, hit));
                }
            }
        }
        for (xa, xb, y, hit) in landed {
            self.burst(xa, xb, y, (6.0 + 14.0 * (hit / self.h as f64)) as usize);
        }
    }

    /// One step of the flames.
    fn step(&mut self, set: &Settings) {
        let (w, h) = (self.w, self.h);
        let hf = h as f64;
        let t = self.time;

        // Heat comes off the top of whatever is burning.
        let mid = w as f64 / 2.0;
        let reach = self.pile * 0.56;
        for l in &self.logs {
            let blaze = l.blaze();
            if blaze <= 0.02 {
                continue;
            }
            for x in l.xa.max(0.0) as usize..=(l.xb.max(0.0) as usize).min(w - 1) {
                let xf = x as f64;
                let edge = 1.0 - 0.45 * ((xf - mid) / reach).powi(2).min(1.0);
                let lick = vnoise1(xf * 0.16 + l.seed as f64, 3) * 0.35 + vnoise2(xf * 0.22, t * 3.2, 4) * 0.55;
                let a = blaze * edge * (0.42 + lick);
                let top = l.y_at(xf) - l.r();
                for dy in 0..3 {
                    let y = top as i32 - dy;
                    if y >= 0 && y < h as i32 {
                        let c = &mut self.heat[y as usize * w + x];
                        *c = c.max(a.min(1.0) as f32);
                    }
                }
            }
        }
        for x in 0..w {
            let xf = x as f64;
            let d = ((xf - mid) / reach).abs();
            if d < 1.0 {
                let a = self.embers * (1.0 - d * d) * (0.25 + 0.55 * vnoise2(xf * 0.18, t * 1.4, 9));
                let y = self.ground(xf) as i32 - 1;
                if y >= 0 && y < h as i32 {
                    let c = &mut self.heat[y as usize * w + x];
                    *c = c.max(a as f32);
                }
            }
        }

        let size = set.size.max(0.2);
        let fine = (8.5 / hf).clamp(0.05, 0.34);
        let gust = self.gust(set) * hf;
        let rise = hf * 0.95;
        let climb = t * rise * 0.8 * fine;
        for y in 0..h {
            let up = 1.0 - y as f64 / hf;
            for x in 0..w {
                let i = y * w + x;
                // Nothing hot anywhere near: nothing to carry.
                let below = self.heat[(y + 3).min(h - 1) * w + x];
                let here = self.heat[i];
                if here < 0.01 && below < 0.01 && self.heat[(y + 1).min(h - 1) * w + x.saturating_sub(2)] < 0.01 && self.heat[(y + 1).min(h - 1) * w + (x + 2).min(w - 1)] < 0.01 {
                    self.next[i] = 0.0;
                    continue;
                }
                let (xf, yf) = (x as f64, y as f64);
                let swirl = vnoise2(xf * fine, yf * fine + climb, 1) - 0.5;
                let shred = vnoise2(xf * fine * 1.7, yf * fine * 0.9 + climb * 1.15, 2);
                // Air is drawn in towards the middle as it rises.
                let draw_in = (mid - xf) / reach.max(1.0) * hf * 0.16;
                let vx = swirl * hf * 0.95 + gust * (0.25 + up) + draw_in;
                let vy = rise * (0.6 + 0.4 * here as f64);
                let warm = sample(&self.heat, w, h, xf - vx * TICK, yf + vy * TICK);
                let cool = TICK * (0.28 + 2.1 * shred * shred + 0.5 * up) / size;
                self.next[i] = (warm - cool as f32).max(0.0);
            }
        }
        std::mem::swap(&mut self.heat, &mut self.next);

        // Wood is in the way, so the flames go round it.
        for l in &self.logs {
            let r = l.r() - 0.6;
            for x in l.xa.max(0.0) as usize..=(l.xb.max(0.0) as usize).min(w - 1) {
                let y = l.y_at(x as f64);
                for yy in (y - r).max(0.0) as usize..=((y + r).max(0.0) as usize).min(h - 1) {
                    self.heat[yy * w + x] *= 0.62;
                }
            }
        }
    }

    // ── Painting ──

    /// Paint embers, logs, flames and sparks with the box's corner at
    /// (`ox`, `oy`). Nothing is drawn outside the box.
    pub fn paint(&self, c: &mut Canvas, ox: i32, oy: i32) {
        if self.ramp.is_empty() {
            return;
        }
        let (w, h) = (self.w as i32, self.h as i32);
        let hot = |v: f64| self.ramp[(v.clamp(0.0, 1.0) * 100.0) as usize];
        let heat = |x: i32, y: i32| self.heat[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize] as f64;

        // The bed.
        for x in 0..w {
            let d = ((x as f64 - w as f64 / 2.0) / (self.pile * 0.56)).abs();
            if d >= 1.0 {
                continue;
            }
            let top = self.ground(x as f64).round() as i32;
            for y in top.max(0)..h {
                let breath = vnoise2(x as f64 * 0.32, y as f64 * 0.5 + self.time * 0.25, 33);
                let grain = hash(x, y, 34);
                let v = self.embers * (1.0 - d * d) * (0.25 + 0.75 * breath) * (0.55 + 0.6 * grain);
                let ash = scale((92, 84, 84), 0.5 + 0.5 * grain);
                c.set(ox + x, oy + y, mix(ash, hot(0.2 + v * 0.65), smoothstep(0.12, 0.4, v)));
            }
        }

        for l in &self.logs {
            self.paint_log(c, ox, oy, l, &hot, &heat);
        }

        for y in 0..h {
            for x in 0..w {
                let v = heat(x, y);
                if v > 0.05 {
                    c.blend(ox + x, oy + y, hot(v), smoothstep(0.05, 0.30, v));
                }
            }
        }
        for s in &self.sparks {
            let (x, y) = (s.x.round() as i32, s.y.round() as i32);
            if x >= 0 && y >= 0 && x < w && y < h {
                let k = 1.0 - s.age / s.life;
                c.blend(ox + x, oy + y, hot(0.45 + 0.45 * k), k.sqrt());
            }
        }
    }

    fn paint_log(&self, c: &mut Canvas, ox: i32, oy: i32, l: &Log, hot: &dyn Fn(f64) -> Rgb, heat: &dyn Fn(i32, i32) -> f64) {
        let r = l.r();
        let (dx, dy) = (l.xb - l.xa, l.yb - l.ya);
        let len = dx.hypot(dy).max(0.1);
        let (ux, uy) = (dx / len, dy / len);
        let gone = if l.half { 1.0 } else { 1.0 - l.fuel };
        // Bark, then char, then glowing coal.
        let black = smoothstep(0.02, 0.30, gone) * l.lit;
        let coal = smoothstep(0.30, 0.95, gone) * l.lit;
        let (w, h) = (self.w as i32, self.h as i32);
        for y in (l.ya.min(l.yb) - r - 1.0) as i32..=(l.ya.max(l.yb) + r + 1.0) as i32 {
            for x in (l.xa - r) as i32..=(l.xb + r) as i32 {
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let (px, py) = (x as f64 - l.xa, y as f64 - l.ya);
                let s = px * ux + py * uy;
                let d = (py * ux - px * uy) / r.max(0.5);
                // The cut end is an oval facing us; the far end is round.
                let cut = (s - len) / (r * 0.55).max(0.5);
                let on_cut = cut * cut + d * d <= 1.0;
                if !on_cut && (d.abs() > 1.0 || s < -r * 0.35 * (1.0 - d * d).sqrt() || s > len) {
                    continue;
                }
                let grain = vnoise2(s * 0.22 + l.seed as f64, d * 2.4, 41);
                let col = if on_cut && !l.half {
                    let ring = ((cut * cut + d * d).sqrt() * r * 1.1).fract();
                    scale((206, 160, 104), if ring > 0.55 { 0.78 } else { 1.0 })
                } else {
                    scale(mix((104, 68, 46), (72, 46, 34), smoothstep(0.35, 0.65, grain)), if hash((s * 0.9) as i32, (d * 3.0) as i32, 42) > 0.86 { 0.7 } else { 1.0 })
                };
                let col = mix(col, scale((44, 36, 38), 0.7 + 0.6 * grain), black * if on_cut { 0.7 } else { 0.94 });
                // Rounded: darker below, and lit by the flames beside it.
                let round = 1.0 - 0.32 * (d + 0.4).abs();
                let near = heat(x, y - 3).max(heat(x, y + 3)).max(heat(x - 3, y)).max(heat(x + 3, y));
                let mut col = scale(col, round * (0.45 + 0.65 * self.glow));
                col = crate::pixel::add(col, self.light(), 0.16 * near);
                // Cracks and the underside glow as it turns to coal.
                let crack = 1.0 - ((vnoise2(s * 0.42 + l.seed as f64, d * 1.7 + s * 0.05, 43) - 0.5).abs() * 9.0).min(1.0);
                let pulse = 0.65 + 0.35 * vnoise2(s * 0.15, self.time * 0.8 + l.seed as f64, 44);
                let v = pulse * l.lit * (crack * (0.35 * black + 0.55 * coal) + coal * 0.42 * grain + 0.40 * smoothstep(0.45, 1.0, d) * self.embers);
                col = mix(col, hot(0.18 + v * 0.62), smoothstep(0.08, 0.5, v));
                c.set(ox + x, oy + y, col);
            }
        }
    }
}

fn sample(g: &[f32], w: usize, h: usize, x: f64, y: f64) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f64);
    let y = y.clamp(0.0, (h - 1) as f64);
    let (ix, iy) = (x as usize, y as usize);
    let (fx, fy) = ((x - ix as f64) as f32, (y - iy as f64) as f32);
    let (jx, jy) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
    let top = g[iy * w + ix] * (1.0 - fx) + g[iy * w + jx] * fx;
    let low = g[jy * w + ix] * (1.0 - fx) + g[jy * w + jx] * fx;
    top * (1.0 - fy) + low * fy
}

fn colour(flames: usize, v: f64) -> Rgb {
    let ramp = &RAMPS[flames];
    let i = ramp.windows(2).position(|k| v <= k[1].0).unwrap_or(ramp.len() - 2);
    let (a, b) = (ramp[i], ramp[i + 1]);
    mix(a.1, b.1, (v - a.0) / (b.0 - a.0))
}
