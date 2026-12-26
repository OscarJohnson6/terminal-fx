// ===== src/modes/volcano_islands.rs =====
//
// VolcanoIslandsMode
//
// A pixel-art island chain (half-block rendering: two pixels per
// character cell). Each volcano runs its own cycle:
//
//   Dormant  - a thin steam wisp from the crater
//   Rumble   - the crater glows and puffs grey smoke
//   Erupt    - a lava fountain throws bombs (they hiss into the sea),
//              lava flows run down the slope and cool from yellow to
//              orange to red to dark crust; ash billows downwind
//   Smoke    - the ash plume thins out while the flows cool
//
// Layers, back to front: sky gradient + sun/moon + stars, soft clouds,
// sea (depth gradient, blended waves, crests, foam, sun glitter),
// volcanoes far to near (rock bands, sun-side shading, green slopes,
// beach, surf), lava flows, crater glow, particles (bombs, ash, steam).
//
// The sky and the cones never move, so they are painted once into
// layers (see pixel.rs) and only rebuilt when the size or the time of
// day changes.
//
// Settings: volcano count, eruption frequency, wave height, time of day.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{self, hash, mix, palette, scale, vnoise1, Canvas, Cloud, Layer, Palette, Rgb, TIMES};
use rand::RngExt;

/// Seconds a stopped lava flow takes to cool to crust.
const COOL_SECS: f64 = 14.0;
/// Seconds the dark crust then takes to fade back into the rock.
const CRUST_SECS: f64 = 25.0;
const GRAVITY: f64 = 30.0;
const MAX_PARTICLES: usize = 1500;
/// `cone_owner` value for pixels that are not part of any cone.
const NO_CONE: u8 = u8::MAX;

const YELLOW: Rgb = (255, 235, 130);
const ORANGE: Rgb = (255, 140, 35);
const RED: Rgb = (200, 45, 20);
const CRUST: Rgb = (70, 40, 32);
const ROCK: Rgb = (118, 100, 88);
const SUMMIT: Rgb = (78, 66, 62);
const GREEN_HI: Rgb = (92, 142, 64);
const GREEN_LO: Rgb = (46, 96, 50);
const SAND: Rgb = (214, 196, 146);
const CRATER: Rgb = (45, 32, 30);
const GLOW: Rgb = (255, 110, 40);

#[derive(Clone, Copy, PartialEq)]
enum State {
    Dormant,
    Rumble,
    Erupt,
    Smoke,
}

/// One lava flow: a path down the slope (one x per pixel row below the
/// crater) and how far the lava has got along it.
struct Flow {
    xs: Vec<i32>,
    front: f64,
    speed: f64,
    /// When the eruption feeding it ended (None while still fed).
    stop_t: Option<f64>,
}

struct Volcano {
    cx: i32,
    top: i32,
    base: i32,
    crater: i32,
    /// Left and right edge of the cone for each row from `top` down.
    rows: Vec<(i32, i32)>,
    /// How much the far volcanoes fade into the horizon haze.
    haze: f64,
    seed: u32,
    state: State,
    timer: f64,
    glow: f64,
    flows: Vec<Flow>,
}

impl Volcano {
    fn height(&self) -> i32 {
        self.base - self.top
    }

    /// True if the pixel is solid cone (the crater notch is open).
    fn contains(&self, x: i32, y: i32) -> bool {
        if y < self.top || y > self.base {
            return false;
        }
        let (l, r) = self.rows[(y - self.top) as usize];
        if x < l || x > r {
            return false;
        }
        !(y == self.top && x > l + 1 && x < r - 1)
    }

    /// True for the crater floor pixels just under the notch.
    fn is_crater_floor(&self, x: i32, y: i32) -> bool {
        if y != self.top + 1 {
            return false;
        }
        let (l, r) = self.rows[1];
        x > l + 1 && x < r - 1 && (x - self.cx).abs() < self.crater
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bomb,
    Ash,
    Steam,
}

struct Particle {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    max: f64,
    kind: Kind,
    r0: f64,
    r1: f64,
    alpha: f64,
    /// The volcano it came from.
    v: usize,
}

pub struct VolcanoIslandsMode {
    speed: f64,
    size: (u16, u16),
    w: usize,
    h: usize,
    horizon: i32,
    volcanoes: Vec<Volcano>,
    particles: Vec<Particle>,
    clouds: Vec<Cloud>,
    time: f64,
    wind: f64,
    // Cached still layers, and which volcano each cone pixel belongs to.
    sky: Layer,
    cones: Layer,
    cone_owner: Vec<u8>,
    layers_tod: Option<usize>,
    // Settings
    count: usize,
    freq: f64,
    waves: f64,
    tod: usize,
    needs_init: bool,
}

impl VolcanoIslandsMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            size: (0, 0),
            w: 0,
            h: 0,
            horizon: 0,
            volcanoes: Vec::new(),
            particles: Vec::new(),
            clouds: Vec::new(),
            time: 0.0,
            wind: 3.0,
            sky: Layer::new(0, 0),
            cones: Layer::new(0, 0),
            cone_owner: Vec::new(),
            layers_tod: None,
            count: 3,
            freq: 1.0,
            waves: 1.0,
            tod: 0,
            needs_init: true,
        }
    }

    fn init_world(&mut self, cols: u16, rows: u16) {
        self.size = (cols, rows);
        self.needs_init = false;
        self.layers_tod = None;
        self.w = cols as usize;
        self.h = rows as usize * 2;
        self.volcanoes.clear();
        self.particles.clear();
        self.clouds.clear();
        if self.w < 4 || self.h < 8 {
            return;
        }
        let mut rng = rand::rng();
        let (w, h) = (self.w as f64, self.h as f64);
        self.horizon = (h * 0.42).round() as i32;
        let sea_h = (self.h as i32 - self.horizon) as f64;

        let n = self.count.max(1);
        let slot = w / n as f64;
        for i in 0..n {
            // Depth: 0 = far (near the horizon), 1 = near.
            let z: f64 = if n == 1 {
                0.7
            } else if i % 2 == 0 {
                0.7 + rng.random_range(-0.1..0.1)
            } else {
                0.3 + rng.random_range(-0.1..0.1)
            };
            let base = self.horizon + 2 + (z * sea_h * 0.4) as i32;
            let scale = 0.55 + 0.45 * z;
            let height = ((h * 0.40 * scale) as i32).clamp(4, (base - 2).max(4));
            let top = base - height;
            let hw_base = ((height as f64 * 1.45) as i32).max(4);
            let crater = ((height as f64 * 0.13) as i32).max(2);
            let cx = (slot * (i as f64 + 0.5) + rng.random_range(-0.15..0.15) * slot) as i32;

            let mut rows = Vec::with_capacity(height as usize + 1);
            let (mut jl, mut jr) = (0i32, 0i32);
            for k in 0..=height {
                let t = k as f64 / height as f64;
                let hw = crater as f64 + (hw_base - crater) as f64 * t.powf(1.7);
                if k > 2 {
                    if rng.random_range(0.0..1.0) < 0.35 {
                        jl = (jl + rng.random_range(-1..=1)).clamp(-1, 1);
                    }
                    if rng.random_range(0.0..1.0) < 0.35 {
                        jr = (jr + rng.random_range(-1..=1)).clamp(-1, 1);
                    }
                }
                let l = cx - hw.round() as i32 + jl;
                let r = (cx + hw.round() as i32 + jr).max(l);
                rows.push((l, r));
            }

            self.volcanoes.push(Volcano {
                cx,
                top,
                base,
                crater,
                rows,
                haze: (1.0 - z) * 0.4,
                seed: rng.random_range(1..u32::MAX),
                state: State::Dormant,
                timer: rng.random_range(8.0..30.0) / self.freq,
                glow: 0.0,
                flows: Vec::new(),
            });
        }
        // Far volcanoes first so near ones draw over them.
        self.volcanoes.sort_by_key(|v| v.base);
        // One of them wakes up soon so there is something to see.
        let first = rng.random_range(0..self.volcanoes.len());
        self.volcanoes[first].timer = rng.random_range(2.0..6.0);

        self.clouds = pixel::make_clouds(self.w, self.horizon);
    }

    /// Paint the sky and the cones into their layers for the current
    /// size and time of day.
    fn rebuild_layers(&mut self) {
        let pal = palette(self.tod);
        self.layers_tod = Some(self.tod);
        self.sky = Layer::new(self.w, self.h);
        pixel::paint_sky(&mut self.sky, self.horizon, &pal);

        self.cones = Layer::new(self.w, self.h);
        self.cone_owner = vec![NO_CONE; self.w * self.h];
        let (sun_x, _) = pal.sun_pos(self.w, self.horizon);
        let light_left = sun_x < self.w as f64 / 2.0;
        for (vi, v) in self.volcanoes.iter().enumerate() {
            paint_cone(&mut self.cones, &mut self.cone_owner, vi as u8, v, &pal, light_left);
        }
    }

    fn owner(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return NO_CONE;
        }
        self.cone_owner[y as usize * self.w + x as usize]
    }

    fn update_volcanoes(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let mut spawn: Vec<Particle> = Vec::new();
        let time = self.time;
        let wind = self.wind;

        for (vi, v) in self.volcanoes.iter_mut().enumerate() {
            v.timer -= dt;
            let target = match v.state {
                State::Dormant => 0.0,
                State::Rumble => 0.35 + 0.25 * (time * 6.0 + v.seed as f64).sin(),
                State::Erupt => 1.0,
                State::Smoke => 0.2,
            };
            v.glow += (target - v.glow) * (dt * 2.0).min(1.0);

            if v.timer <= 0.0 {
                match v.state {
                    State::Dormant => {
                        v.state = State::Rumble;
                        v.timer = rng.random_range(4.0..6.0);
                    }
                    State::Rumble => {
                        v.state = State::Erupt;
                        v.timer = rng.random_range(8.0..14.0);
                        let n = if v.height() < 10 { 1 } else { rng.random_range(1..=3) };
                        for _ in 0..n {
                            v.flows.push(make_flow(&mut rng, v));
                        }
                    }
                    State::Erupt => {
                        v.state = State::Smoke;
                        v.timer = rng.random_range(8.0..12.0);
                        for f in &mut v.flows {
                            if f.stop_t.is_none() {
                                f.stop_t = Some(time);
                            }
                        }
                    }
                    State::Smoke => {
                        v.state = State::Dormant;
                        v.timer = rng.random_range(12.0..35.0) / self.freq;
                    }
                }
            }

            let hgt = v.height() as f64;
            let (cx, top, cr) = (v.cx as f64, v.top as f64, v.crater as f64);
            let emit = |rate: f64, kind: Kind, alpha: f64, rng: &mut rand::rngs::ThreadRng, spawn: &mut Vec<Particle>| {
                let n = (rate * dt + rng.random_range(0.0..1.0)) as usize;
                for _ in 0..n {
                    let x = cx + rng.random_range(-(cr - 1.0).max(0.5)..(cr - 1.0).max(0.5));
                    let p = match kind {
                        Kind::Bomb => {
                            let vy = (2.0 * GRAVITY * 0.7 * hgt).sqrt() * rng.random_range(0.5..1.0);
                            Particle {
                                x, y: top, vx: rng.random_range(-1.0..1.0) * (6.0 + hgt * 0.3), vy: -vy,
                                life: 6.0, max: 6.0, kind, r0: 0.0, r1: 0.0, alpha: 1.0, v: vi,
                            }
                        }
                        Kind::Ash => {
                            let life = rng.random_range(5.0..9.0);
                            Particle {
                                x, y: top - 1.0, vx: rng.random_range(-1.0..1.0) + wind * 0.3,
                                vy: -rng.random_range(6.0..12.0) * (0.5 + hgt / 40.0),
                                life, max: life, kind, r0: 0.8, r1: 2.5 + hgt * 0.06, alpha, v: vi,
                            }
                        }
                        Kind::Steam => {
                            let life = rng.random_range(3.0..5.0);
                            Particle {
                                x, y: top - 1.0, vx: rng.random_range(-0.5..0.5), vy: -rng.random_range(2.0..4.0),
                                life, max: life, kind, r0: 0.5, r1: 1.8, alpha, v: vi,
                            }
                        }
                    };
                    spawn.push(p);
                }
            };
            match v.state {
                State::Dormant => emit(0.5, Kind::Steam, 0.35, &mut rng, &mut spawn),
                State::Rumble => {
                    emit(4.0, Kind::Ash, 0.45, &mut rng, &mut spawn);
                    emit(1.0, Kind::Steam, 0.4, &mut rng, &mut spawn);
                }
                State::Erupt => {
                    emit(30.0, Kind::Bomb, 1.0, &mut rng, &mut spawn);
                    emit(14.0, Kind::Ash, 0.75, &mut rng, &mut spawn);
                }
                State::Smoke => emit(6.0, Kind::Ash, 0.45, &mut rng, &mut spawn),
            }

            // Lava flows creep downhill; where one reaches the sea it steams.
            for f in &mut v.flows {
                let last = f.xs.len().saturating_sub(1) as f64;
                if f.stop_t.is_none() {
                    f.front = (f.front + f.speed * dt).min(last);
                    if f.front >= last && !f.xs.is_empty() {
                        let n = (6.0 * dt + rng.random_range(0.0..1.0)) as usize;
                        for _ in 0..n {
                            spawn.push(steam_puff(&mut rng, *f.xs.last().unwrap() as f64, v.base as f64 + 1.0, vi, 0.55));
                        }
                    }
                }
            }
            v.flows.retain(|f| match f.stop_t {
                None => true,
                Some(s) => time - s < COOL_SECS * 1.2 + CRUST_SECS,
            });
        }

        // Move particles. Bombs land on the cone or hiss into the sea.
        for p in &mut self.particles {
            match p.kind {
                Kind::Bomb => {
                    p.vy += GRAVITY * dt;
                    p.x += p.vx * dt;
                    p.y += p.vy * dt;
                    let v = &self.volcanoes[p.v];
                    let (xi, yi) = (p.x.round() as i32, p.y.round() as i32);
                    if p.vy > 0.0 && yi > v.top + 1 && v.contains(xi, yi) {
                        p.life = 0.0;
                    } else if p.vy > 0.0 && yi > v.base && yi >= self.horizon {
                        p.life = 0.0;
                        for _ in 0..2 {
                            spawn.push(steam_puff(&mut rng, p.x, p.y, p.v, 0.5));
                        }
                    }
                }
                Kind::Ash | Kind::Steam => {
                    let lift = if p.kind == Kind::Ash { -2.5 } else { -4.0 };
                    p.vx += (wind - p.vx) * 0.6 * dt;
                    p.vy += (lift - p.vy) * 0.4 * dt;
                    p.x += p.vx * dt;
                    p.y += p.vy * dt;
                }
            }
            p.life -= dt;
        }
        let w = self.w as f64;
        self.particles.retain(|p| p.life > 0.0 && p.x > -10.0 && p.x < w + 10.0 && p.y > -20.0);
        let room = MAX_PARTICLES.saturating_sub(self.particles.len());
        self.particles.extend(spawn.into_iter().take(room));
    }

    fn paint(&self) -> Canvas {
        let pal = palette(self.tod);
        let t = self.time;
        let hor = self.horizon;
        let (w, h) = (self.w as i32, self.h as i32);

        let mut c = Canvas::from_layer(&self.sky);
        pixel::paint_stars(&mut c, hor, &pal, t);
        pixel::paint_clouds(&mut c, &self.clouds, hor, &pal);
        pixel::paint_sea(&mut c, hor, (h - hor) as f64, &|_| h, &pal, t, self.waves);
        c.stamp(&self.cones);

        for (vi, v) in self.volcanoes.iter().enumerate() {
            let vi = vi as u8;
            let shade_px = |col: Rgb| mix(pal.lit(col), pal.haze, v.haze);

            // Crater floor lights up as the volcano wakes.
            if v.glow > 0.01 {
                let (l, r) = v.rows[1];
                for x in l..=r {
                    if v.is_crater_floor(x, v.top + 1) && self.owner(x, v.top + 1) == vi {
                        c.set(x, v.top + 1, mix(shade_px(CRATER), GLOW, v.glow));
                    }
                }
            }

            // Surf around the shore (only on open water).
            let (l, r) = *v.rows.last().unwrap();
            for (dy, cut, a) in [(1, 0.45, 0.75), (2, 0.8, 0.5)] {
                let y = v.base + dy;
                for x in (l - 1).max(0)..=(r + 1).min(w - 1) {
                    if self.owner(x, y) == NO_CONE && hash(x, y, (t * 4.0) as u32) > cut {
                        c.blend(x, y, pal.foam, a);
                    }
                }
            }

            // Lava flows (hidden where a nearer cone stands in front).
            for f in &v.flows {
                let len = f.xs.len().max(1) as f64;
                let upto = f.front.floor() as usize;
                for (r, &x) in f.xs.iter().enumerate().take(upto + 1) {
                    let y = v.top + 1 + r as i32;
                    if self.owner(x, y) != vi {
                        continue;
                    }
                    let mut heat = 1.0 - 0.45 * r as f64 / len + 0.08 * (t * 5.0 - r as f64 * 0.8).sin();
                    match f.stop_t {
                        None if r == upto => heat = 1.0,
                        Some(s) => heat -= (t - s) / COOL_SECS,
                        None => {}
                    }
                    if heat > 0.0 {
                        let col = mix(lava(heat), pal.haze, v.haze * 0.5);
                        c.set(x, y, col);
                        for nx in [x - 1, x + 1] {
                            if self.owner(nx, y) == vi {
                                c.blend(nx, y, col, 0.35 * heat.min(1.0));
                            }
                        }
                    } else {
                        let a = (1.0 + heat * COOL_SECS / CRUST_SECS).clamp(0.0, 1.0);
                        c.blend(x, y, shade_px(CRUST), a * 0.85);
                    }
                }
            }
        }

        // ── Crater glow and its reflection on the sea ──
        for v in &self.volcanoes {
            if v.glow < 0.02 {
                continue;
            }
            let g = v.glow * pal.glow_mult;
            let rad = 4.0 + v.crater as f64 * 2.0 + v.glow * 4.0;
            let ri = rad.ceil() as i32;
            for y in (v.top - ri).max(0)..=(v.top + ri).min(h - 1) {
                for x in (v.cx - ri).max(0)..=(v.cx + ri).min(w - 1) {
                    let d = (((x - v.cx).pow(2) + (y - v.top).pow(2)) as f64).sqrt();
                    if d < rad {
                        c.glow(x, y, GLOW, g * (1.0 - d / rad).powi(2));
                    }
                }
            }
            let (l, r) = *v.rows.last().unwrap();
            let hw = ((r - l) / 2).max(1) as f64;
            for y in (v.base + 1).max(0)..(v.base + 11).min(h) {
                for x in l.max(0)..=r.min(w - 1) {
                    if self.owner(x, y) != NO_CONE || hash(x, y, (t * 4.0) as u32 + 3) < 0.3 {
                        continue;
                    }
                    let a = g * 0.3 * (1.0 - (x - v.cx).abs() as f64 / hw) * (1.0 - (y - v.base) as f64 / 10.0);
                    c.glow(x, y, GLOW, a.max(0.0));
                }
            }
        }

        // ── Particles ──
        for p in &self.particles {
            match p.kind {
                Kind::Bomb => {
                    let col = lava(0.4 + 0.6 * (p.life / p.max));
                    c.put(p.x - p.vx * 0.03, p.y - p.vy * 0.03, col, 0.5);
                    c.put(p.x, p.y, col, 1.0);
                }
                Kind::Ash | Kind::Steam => {
                    let age = 1.0 - p.life / p.max;
                    let r = p.r0 + (p.r1 - p.r0) * age;
                    let a = p.alpha * (age / 0.1).min(1.0) * (p.life / p.max).sqrt();
                    let mut col = if p.kind == Kind::Ash { pal.ash } else { pal.steam };
                    // Ash low over a glowing crater is lit from below.
                    let v = &self.volcanoes[p.v];
                    if p.kind == Kind::Ash && v.glow > 0.05 {
                        let d = ((p.x - v.cx as f64).powi(2) + (p.y - v.top as f64).powi(2)).sqrt();
                        if d < 14.0 {
                            col = mix(col, (255, 120, 50), v.glow * (1.0 - d / 14.0) * 0.6);
                        }
                    }
                    c.disk(p.x, p.y, r, col, a);
                }
            }
        }
        c
    }
}

/// Paint one cone into the cone layer (called far to near, so nearer
/// cones overwrite farther ones).
fn paint_cone(layer: &mut Layer, owner: &mut [u8], vi: u8, v: &Volcano, pal: &Palette, light_left: bool) {
    let w = layer.w as i32;
    let height = v.height().max(1) as f64;
    let last = v.rows.len() - 1;
    let shade_px = |c: Rgb| mix(pal.lit(c), pal.haze, v.haze);

    for (k, &(l, r)) in v.rows.iter().enumerate() {
        let y = v.top + k as i32;
        if y < 0 || y >= layer.h as i32 {
            continue;
        }
        let tk = k as f64 / height;
        let hw = ((r - l) as f64 / 2.0).max(1.0);
        for x in l.max(0)..=r.min(w - 1) {
            if !v.contains(x, y) {
                continue;
            }
            let col = if v.is_crater_floor(x, y) {
                shade_px(CRATER)
            } else {
                let u = (x - v.cx) as f64 / hw;
                let lit = if light_left { -u } else { u };
                let shade = (0.78 + 0.28 * lit).clamp(0.5, 1.1);
                let band = if ((k as f64 + vnoise1(x as f64 * 0.3, v.seed) * 2.0) / 2.5).floor() as i32 % 2 == 0 { 0.92 } else { 1.0 };
                let mut c = scale(ROCK, shade * band);
                if tk < 0.12 {
                    c = mix(c, scale(SUMMIT, shade), 0.6);
                }
                let veg = 0.5 + 0.18 * (vnoise1(x as f64 * 0.25, v.seed ^ 0x9e37) - 0.5) * 2.0;
                if tk > veg && !(tk < veg + 0.06 && hash(x, y, v.seed) > 0.5) {
                    let g = mix(GREEN_HI, GREEN_LO, 0.5 - 0.5 * lit + 0.3 * (hash(x, y, v.seed + 1) - 0.5));
                    c = scale(g, (0.85 + 0.2 * lit).clamp(0.6, 1.05));
                }
                if k == last || (k + 1 == last && hash(x, y, v.seed + 2) > 0.5) {
                    c = scale(SAND, shade);
                }
                shade_px(c)
            };
            layer.set(x, y, col);
            owner[y as usize * layer.w + x as usize] = vi;
        }
    }
}

fn make_flow(rng: &mut rand::rngs::ThreadRng, v: &Volcano) -> Flow {
    let side = if rng.random_range(0.0..1.0) < 0.5 { -1 } else { 1 };
    let mut x = v.cx + side * rng.random_range(0..v.crater.max(1));
    let mut xs = Vec::with_capacity(v.rows.len());
    for &(l, r) in v.rows.iter().skip(1) {
        let roll = rng.random_range(0.0..1.0);
        if roll < 0.4 {
            x += side;
        } else if roll < 0.5 {
            x -= side;
        }
        x = x.clamp(l + 1, (r - 1).max(l + 1));
        xs.push(x);
    }
    Flow { xs, front: 0.0, speed: rng.random_range(2.5..5.0), stop_t: None }
}

fn steam_puff(rng: &mut rand::rngs::ThreadRng, x: f64, y: f64, v: usize, alpha: f64) -> Particle {
    let life = rng.random_range(1.5..3.0);
    Particle {
        x: x + rng.random_range(-1.0..1.0),
        y,
        vx: rng.random_range(-1.0..1.0),
        vy: -rng.random_range(3.0..6.0),
        life,
        max: life,
        kind: Kind::Steam,
        r0: 0.5,
        r1: 1.6,
        alpha,
        v,
    }
}

/// Lava colour by heat: 1 = yellow-hot, 0 = dark crust.
fn lava(h: f64) -> Rgb {
    if h >= 0.75 {
        mix(ORANGE, YELLOW, (h - 0.75) / 0.25)
    } else if h >= 0.4 {
        mix(RED, ORANGE, (h - 0.4) / 0.35)
    } else {
        mix(CRUST, RED, h / 0.4)
    }
}

// ── Mode trait ──────────────────────────────────────────────────────

impl Mode for VolcanoIslandsMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.needs_init || self.size != (width, height) {
            self.init_world(width, height);
        }
        if self.volcanoes.is_empty() {
            return;
        }
        if self.layers_tod != Some(self.tod) {
            self.rebuild_layers();
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.wind = 3.0 + 2.0 * (self.time * 0.07).sin();
        pixel::drift_clouds(&mut self.clouds, dt, self.wind, self.w, self.horizon);
        self.update_volcanoes(dt);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        if self.volcanoes.is_empty() || self.size != (width, height) || self.layers_tod.is_none() {
            return pixel::blank(width as usize, height as usize);
        }
        self.paint().to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::slider("volcanoes", "Volcanoes", 1.0, 5.0, 1.0, self.count as f64),
            Param::slider("eruptions", "Eruption frequency", 0.25, 3.0, 0.25, self.freq),
            Param::slider("waves", "Wave height", 0.0, 2.0, 0.1, self.waves),
            Param::choice("time", "Time of day", TIMES, self.tod),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "volcanoes" => {
                let n = (value.round() as usize).clamp(1, 5);
                if n != self.count {
                    self.count = n;
                    self.needs_init = true;
                }
            }
            "eruptions" => self.freq = value.clamp(0.25, 3.0),
            "waves" => self.waves = value.clamp(0.0, 2.0),
            "time" => self.tod = (value.round() as usize).min(TIMES.len() - 1),
            _ => {}
        }
    }
}
