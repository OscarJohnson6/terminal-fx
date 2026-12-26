// ===== src/modes/beach_shore.rs =====
//
// BeachShoreMode
//
// Standing on the sand looking out to sea, in half-block pixels.
//
//   - Waves come in sets: each one rolls in, breaks white near the
//     shore, washes up the sand as a thin foamy sheet and slides back,
//     leaving dark wet sand that slowly dries.
//   - Gulls fly on sine-driven wings (the body lifts a little on each
//     downstroke) and glide between bursts of flapping. Now and then one
//     circles, spots a jumping fish, folds its wings and dives; about
//     two times in three it comes back up with the fish.
//   - Sailboats, fishing boats and a far-off ship cross the water,
//     rocking on the swell; farther boats are smaller and hazier.
//   - Sand castles get built (towers, a flag) and waves wash them away.
//   - Waves leave shells, starfish, bottles, kelp and driftwood; a crab
//     wanders sideways along the sand.
//
// The sky and the sand are cached layers (see pixel.rs); the sea is the
// same one Volcano Islands uses.
//
// Settings: time of day, wave size, gull count, boats, sand castles.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{self, hash, mix, palette, scale, smoothstep, vnoise1, Canvas, Cloud, Layer, Palette, Rgb, TIMES};
use rand::RngExt;
use std::f64::consts::PI;

const SAND_FAR: Rgb = (205, 185, 140);
const SAND_NEAR: Rgb = (236, 214, 166);
const WET: Rgb = (160, 132, 96);
const PEBBLE: Rgb = (150, 135, 115);
const CASTLE: Rgb = (190, 152, 98);
const GULL_BODY: Rgb = (245, 245, 245);
const GULL_WING: Rgb = (200, 206, 212);
const GULL_TIP: Rgb = (70, 70, 76);
const FISH: Rgb = (200, 212, 222);
const CRAB: Rgb = (205, 75, 50);

/// Seconds from a wave starting to roll in until its backwash is gone.
const WAVE_SECS: f64 = 7.5;
/// Gull wing length in pixels (each side).
const SPAN: i32 = 3;

// ── Waves ───────────────────────────────────────────────────────────

struct Wave {
    t: f64,
    strength: f64,
    seed: u32,
    /// The run-up has reached its highest point (wetting, erosion done).
    peaked: bool,
}

impl Wave {
    fn p(&self) -> f64 {
        self.t / WAVE_SECS
    }

    /// How far up the sand (rows past the shoreline) this wave runs.
    fn reach(&self, x: i32, sand_h: f64) -> f64 {
        self.strength * sand_h * 0.45 * (0.75 + 0.25 * vnoise1(x as f64 * 0.08, self.seed))
    }

    /// The water's edge on the sand right now, or None while the wave
    /// is still rolling in.
    fn front(&self, x: i32, sand_h: f64) -> Option<f64> {
        let p = self.p();
        if p < 0.35 {
            return None;
        }
        let f = if p < 0.6 {
            let q = (p - 0.35) / 0.25;
            1.0 - (1.0 - q) * (1.0 - q)
        } else {
            let q = ((p - 0.6) / 0.4).min(1.0);
            1.0 - q * q
        };
        Some(self.reach(x, sand_h) * f)
    }
}

// ── Things on the sand ──────────────────────────────────────────────

#[derive(Clone, Copy)]
enum ItemKind {
    Shell,
    Starfish,
    Bottle,
    Driftwood,
    Kelp,
}

struct Item {
    x: i32,
    y: i32,
    kind: ItemKind,
    age: f64,
    life: f64,
}

struct Castle {
    x: i32,
    y: i32,
    hw: i32,
    build: f64,
    erode: f64,
    seed: u32,
}

struct Crab {
    x: f64,
    y: i32,
    target: f64,
    pause: f64,
    phase: f64,
}

// ── Boats ───────────────────────────────────────────────────────────

const SAIL_SMALL: &[&str] = &["..M..", ".WM..", "WWMS.", "HHHHH", ".hhh."];
const SAIL_BIG: &[&str] = &[
    "....M....",
    "...WM....",
    "..WWMS...",
    ".WWWMSS..",
    "WWWWMSSS.",
    "....M....",
    "HHHHHHHHH",
    ".hhhhhhh.",
];
const FISHING_SMALL: &[&str] = &["...M.", ".CCM.", "HHHHH", ".hhh."];
const FISHING_BIG: &[&str] = &["......M..", "..CCC.M..", "..CWC.M..", "HHHHHHHHH", ".hhhhhhh."];
const SHIP: &[&str] = &["...F......", ".UUUUU....", "BBBBBBBBBB", ".bbbbbbbb."];

const HULLS: &[Rgb] = &[(180, 50, 40), (40, 80, 160), (240, 240, 235), (60, 120, 80), (230, 180, 60)];

#[derive(Clone, Copy, PartialEq)]
enum BoatKind {
    Sail,
    Fishing,
    Ship,
}

struct Boat {
    x: f64,
    /// Depth: 0 = at the horizon, 1 = close.
    z: f64,
    kind: BoatKind,
    dir: f64,
    speed: f64,
    seed: u32,
    hull: Rgb,
}

impl Boat {
    fn sprite(&self) -> &'static [&'static str] {
        let big = self.z > 0.45;
        match (self.kind, big) {
            (BoatKind::Sail, false) => SAIL_SMALL,
            (BoatKind::Sail, true) => SAIL_BIG,
            (BoatKind::Fishing, false) => FISHING_SMALL,
            (BoatKind::Fishing, true) => FISHING_BIG,
            (BoatKind::Ship, _) => SHIP,
        }
    }
}

// ── Gulls ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum GullState {
    Cruise,
    Circle,
    Dive,
    Under,
    Rise,
}

struct Gull {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    /// Wing beat angle; the wing tips follow sin(phase).
    phase: f64,
    /// 0 = gliding with wings held, 1 = flapping.
    flap: f64,
    flap_target: f64,
    flap_timer: f64,
    alt: f64,
    seed: f64,
    state: GullState,
    timer: f64,
    target: (f64, f64),
    angle: f64,
    fish_jumped: bool,
    caught: bool,
    has_fish: bool,
}

struct FishJump {
    x0: f64,
    y0: f64,
    t: f64,
    dir: f64,
}

struct Drop {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    max: f64,
}

pub struct BeachShoreMode {
    speed: f64,
    size: (u16, u16),
    w: usize,
    h: usize,
    horizon: i32,
    /// First sand row for each column.
    shore: Vec<i32>,
    shore_min: i32,
    sand_h: f64,
    seed: u32,
    time: f64,
    wind: f64,

    clouds: Vec<Cloud>,
    waves: Vec<Wave>,
    wave_timer: f64,
    wave_count: u32,
    /// Rows of wet sand above the shoreline, per column.
    wet: Vec<f64>,
    items: Vec<Item>,
    castles: Vec<Castle>,
    castle_timer: f64,
    crab: Option<Crab>,
    boats: Vec<Boat>,
    boat_timer: f64,
    gulls: Vec<Gull>,
    hunt_cd: f64,
    fish: Vec<FishJump>,
    drops: Vec<Drop>,

    sky: Layer,
    sand: Layer,
    layers_tod: Option<usize>,

    // Settings
    tod: usize,
    wave_size: f64,
    n_gulls: usize,
    boats_on: bool,
    castles_on: bool,
}

impl BeachShoreMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            size: (0, 0),
            w: 0,
            h: 0,
            horizon: 0,
            shore: Vec::new(),
            shore_min: 0,
            sand_h: 1.0,
            seed: 1,
            time: 0.0,
            wind: 3.0,
            clouds: Vec::new(),
            waves: Vec::new(),
            wave_timer: 0.0,
            wave_count: 0,
            wet: Vec::new(),
            items: Vec::new(),
            castles: Vec::new(),
            castle_timer: 3.0,
            crab: None,
            boats: Vec::new(),
            boat_timer: 2.0,
            gulls: Vec::new(),
            hunt_cd: 4.0,
            fish: Vec::new(),
            drops: Vec::new(),
            sky: Layer::new(0, 0),
            sand: Layer::new(0, 0),
            layers_tod: None,
            tod: 0,
            wave_size: 1.0,
            n_gulls: 3,
            boats_on: true,
            castles_on: true,
        }
    }

    fn ready(&self) -> bool {
        !self.shore.is_empty()
    }

    fn init_world(&mut self, cols: u16, rows: u16) {
        self.size = (cols, rows);
        self.layers_tod = None;
        self.w = cols as usize;
        self.h = rows as usize * 2;
        self.shore.clear();
        self.waves.clear();
        self.items.clear();
        self.castles.clear();
        self.boats.clear();
        self.gulls.clear();
        self.fish.clear();
        self.drops.clear();
        self.crab = None;
        if self.w < 20 || self.h < 16 {
            return;
        }
        let mut rng = rand::rng();
        self.seed = rng.random_range(1..u32::MAX);
        let h = self.h as f64;
        self.horizon = (h * 0.34).round() as i32;
        let base = (h * 0.60).round() as i32;
        self.shore = (0..self.w as i32)
            .map(|x| {
                let wob = 1.2 * (x as f64 * 0.045 + 0.7).sin() + 3.0 * (vnoise1(x as f64 * 0.06, self.seed) - 0.5);
                base + wob.round() as i32
            })
            .collect();
        self.shore_min = *self.shore.iter().min().unwrap();
        self.sand_h = (self.h as i32 - base).max(4) as f64;
        self.wet = vec![0.0; self.w];
        self.clouds = pixel::make_clouds(self.w, self.horizon);

        // Start mid-scene: a wave already on its way, a crab, a castle.
        self.wave_timer = 0.5;
        let crab_y = base + (self.sand_h * rng.random_range(0.6..0.85)) as i32;
        let cx = rng.random_range(5.0..self.w as f64 - 5.0);
        self.crab = Some(Crab { x: cx, y: crab_y.min(self.h as i32 - 2), target: cx, pause: 1.0, phase: 0.0 });
        if self.castles_on {
            self.spawn_castle(&mut rng);
            if let Some(c) = self.castles.last_mut() {
                c.build = 1.0;
            }
        }
        self.sync_gulls();
    }

    /// Paint the sky and the sand for the current time of day.
    fn rebuild_layers(&mut self) {
        let pal = palette(self.tod);
        self.layers_tod = Some(self.tod);
        self.sky = Layer::new(self.w, self.h);
        pixel::paint_sky(&mut self.sky, self.horizon, &pal);

        self.sand = Layer::new(self.w, self.h);
        for x in 0..self.w as i32 {
            let top = self.shore[x as usize];
            for y in top..self.h as i32 {
                let k = (y - top) as f64 / (self.h as i32 - top).max(1) as f64;
                let mut c = mix(SAND_FAR, SAND_NEAR, k.sqrt());
                c = scale(c, 0.94 + 0.1 * hash(x, y, self.seed));
                if hash(x, y, self.seed + 5) > 0.985 {
                    c = PEBBLE;
                }
                if y - top < 2 {
                    c = mix(c, WET, 0.3);
                }
                self.sand.set(x, y, pal.lit(c));
            }
        }
    }

    /// Match the number of gulls to the setting.
    fn sync_gulls(&mut self) {
        let mut rng = rand::rng();
        self.gulls.truncate(self.n_gulls);
        while self.gulls.len() < self.n_gulls {
            let g = self.new_gull(&mut rng, None);
            self.gulls.push(g);
        }
    }

    /// A gull cruising in from one side (or anywhere, at start-up).
    fn new_gull(&self, rng: &mut rand::rngs::ThreadRng, from_left: Option<bool>) -> Gull {
        let w = self.w as f64;
        let left = from_left.unwrap_or_else(|| rng.random_range(0.0..1.0) < 0.5);
        let x = match from_left {
            Some(true) => -4.0,
            Some(false) => w + 4.0,
            None => rng.random_range(0.0..w),
        };
        let alt = rng.random_range(3.0..(self.horizon as f64 * 0.85).max(4.0));
        Gull {
            x,
            y: alt,
            vx: if left { 1.0 } else { -1.0 } * rng.random_range(6.0..10.0),
            vy: 0.0,
            phase: rng.random_range(0.0..PI * 2.0),
            flap: 1.0,
            flap_target: 1.0,
            flap_timer: rng.random_range(0.5..2.0),
            alt,
            seed: rng.random_range(0.0..100.0),
            state: GullState::Cruise,
            timer: 0.0,
            target: (0.0, 0.0),
            angle: 0.0,
            fish_jumped: false,
            caught: false,
            has_fish: false,
        }
    }

    fn spawn_castle(&mut self, rng: &mut rand::rngs::ThreadRng) {
        let hw = rng.random_range(4..=6);
        let base = self.h as i32 - self.sand_h as i32;
        let lo = base + 4;
        let hi = (base + (self.sand_h * 0.8) as i32).min(self.h as i32 - 1);
        if hi <= lo || self.w as i32 <= 2 * hw + 6 {
            return;
        }
        for _ in 0..10 {
            let x = rng.random_range(hw + 2..self.w as i32 - hw - 2);
            if self.castles.iter().all(|c| (c.x - x).abs() > c.hw + hw + 4) {
                self.castles.push(Castle { x, y: rng.random_range(lo..=hi), hw, build: 0.0, erode: 0.0, seed: rng.random_range(1..u32::MAX) });
                return;
            }
        }
    }

    fn spawn_boat(&mut self, rng: &mut rand::rngs::ThreadRng) {
        let roll = rng.random_range(0.0..1.0);
        let (kind, z) = if roll < 0.2 {
            (BoatKind::Ship, rng.random_range(0.0..0.2))
        } else if roll < 0.6 {
            (BoatKind::Sail, rng.random_range(0.1..0.9))
        } else {
            (BoatKind::Fishing, rng.random_range(0.1..0.9))
        };
        // Keep boats at different depths apart.
        if self.boats.iter().any(|b| (b.z - z).abs() < 0.12) {
            return;
        }
        let dir = if rng.random_range(0.0..1.0) < 0.5 { 1.0 } else { -1.0 };
        let x = if dir > 0.0 { -12.0 } else { self.w as f64 + 2.0 };
        self.boats.push(Boat {
            x,
            z,
            kind,
            dir,
            speed: rng.random_range(2.0..4.0) * (0.4 + z),
            seed: rng.random_range(1..u32::MAX),
            hull: HULLS[rng.random_range(0..HULLS.len())],
        });
        // Far boats draw first.
        self.boats.sort_by(|a, b| a.z.partial_cmp(&b.z).unwrap_or(std::cmp::Ordering::Equal));
    }

    fn boat_y(&self, b: &Boat) -> i32 {
        self.horizon + 1 + (b.z * (self.shore_min - self.horizon - 3).max(1) as f64 * 0.75) as i32
    }

    fn sea_y(&self, rng: &mut rand::rngs::ThreadRng) -> f64 {
        self.horizon as f64 + rng.random_range(0.25..0.75) * (self.shore_min - self.horizon) as f64
    }

    fn splash(&mut self, rng: &mut rand::rngs::ThreadRng, x: f64, y: f64, n: usize) {
        for _ in 0..n {
            let life = rng.random_range(0.4..0.9);
            self.drops.push(Drop {
                x,
                y,
                vx: rng.random_range(-6.0..6.0),
                vy: -rng.random_range(4.0..12.0),
                life,
                max: life,
            });
        }
    }

    fn update_waves(&mut self, dt: f64, rng: &mut rand::rngs::ThreadRng) {
        self.wave_timer -= dt;
        if self.wave_timer <= 0.0 {
            self.wave_count += 1;
            // Every third wave in a set is the big one.
            let s = if self.wave_count % 3 == 0 { 1.0 } else { rng.random_range(0.55..0.8) };
            self.waves.push(Wave { t: 0.0, strength: (s * self.wave_size).clamp(0.15, 2.2), seed: rng.random_range(1..u32::MAX), peaked: false });
            self.wave_timer = rng.random_range(2.8..4.2);
        }

        let sand_h = self.sand_h;
        for wave in &mut self.waves {
            wave.t += dt;
            if wave.p() >= 0.35 && wave.p() < 0.6 {
                for x in 0..self.w as i32 {
                    if let Some(f) = wave.front(x, sand_h) {
                        let wv = &mut self.wet[x as usize];
                        *wv = wv.max(f);
                    }
                }
            }
            if !wave.peaked && wave.p() >= 0.6 {
                wave.peaked = true;
                // Wash over castles and pull some things back to sea.
                for c in &mut self.castles {
                    let reach = self.shore[c.x as usize] as f64 + wave.reach(c.x, sand_h);
                    if reach >= c.y as f64 - 1.0 {
                        c.erode += 0.3 * wave.strength;
                    }
                }
                let shore = &self.shore;
                self.items.retain(|it| {
                    let reach = shore[it.x as usize] as f64 + wave.reach(it.x, sand_h);
                    !(reach > it.y as f64 + 1.0 && rng.random_range(0.0..1.0) < 0.25)
                });
                // ...and leave something new behind.
                if self.items.len() < 10 && rng.random_range(0.0..1.0) < 0.5 * wave.strength.min(1.0) {
                    let x = rng.random_range(3..self.w as i32 - 4);
                    let y = self.shore[x as usize] + (wave.reach(x, sand_h) * 0.85) as i32;
                    let kind = match rng.random_range(0..10) {
                        0..=3 => ItemKind::Shell,
                        4..=5 => ItemKind::Starfish,
                        6 => ItemKind::Bottle,
                        7 => ItemKind::Driftwood,
                        _ => ItemKind::Kelp,
                    };
                    if y < self.h as i32 - 1 {
                        self.items.push(Item { x, y, kind, age: 0.0, life: rng.random_range(50.0..90.0) });
                    }
                }
            }
        }
        self.waves.retain(|w| w.p() < 1.0);

        // Wet sand dries from the top down.
        for wv in &mut self.wet {
            *wv = (*wv - dt * 0.35).max(0.0);
        }
        for it in &mut self.items {
            it.age += dt;
        }
        self.items.retain(|it| it.age < it.life);
    }

    fn update_beach(&mut self, dt: f64, rng: &mut rand::rngs::ThreadRng) {
        // Sand castles: built over a few seconds, washed away by waves.
        if self.castles_on {
            self.castle_timer -= dt;
            if self.castle_timer <= 0.0 {
                if self.castles.len() < 2 {
                    self.spawn_castle(rng);
                }
                self.castle_timer = rng.random_range(15.0..35.0);
            }
        } else {
            self.castles.clear();
        }
        for c in &mut self.castles {
            c.build = (c.build + dt / 6.0).min(1.0);
        }
        self.castles.retain(|c| c.erode < 1.0);

        // The crab wanders sideways, stopping now and then.
        let w = self.w as f64;
        if let Some(crab) = &mut self.crab {
            if crab.pause > 0.0 {
                crab.pause -= dt;
            } else {
                let d = crab.target - crab.x;
                if d.abs() < 0.3 {
                    crab.pause = rng.random_range(1.0..3.5);
                    crab.target = (crab.x + rng.random_range(-15.0..15.0)).clamp(3.0, w - 4.0);
                } else {
                    crab.x += d.signum() * 3.0 * dt;
                    crab.phase += dt * 10.0;
                }
            }
        }

        // Boats.
        if self.boats_on {
            self.boat_timer -= dt;
            if self.boat_timer <= 0.0 {
                if self.boats.len() < 3 {
                    self.spawn_boat(rng);
                }
                self.boat_timer = rng.random_range(8.0..20.0);
            }
        } else {
            self.boats.clear();
        }
        for b in &mut self.boats {
            b.x += b.dir * b.speed * dt;
        }
        self.boats.retain(|b| b.x > -14.0 && b.x < w + 14.0);
    }

    fn update_gulls(&mut self, dt: f64, rng: &mut rand::rngs::ThreadRng) {
        let w = self.w as f64;
        self.hunt_cd -= dt;
        let hunting = self.gulls.iter().any(|g| g.state != GullState::Cruise);
        let mut start_hunt: Option<usize> = None;
        let mut events: Vec<(f64, f64, usize)> = Vec::new(); // splashes
        let mut jumps: Vec<FishJump> = Vec::new();
        let mut respawn: Vec<(usize, bool)> = Vec::new();
        let t = self.time;

        for (i, g) in self.gulls.iter_mut().enumerate() {
            g.flap += (g.flap_target - g.flap) * (dt * 3.0).min(1.0);
            let beat = if g.state == GullState::Rise { 14.0 } else { 9.0 };
            g.phase += dt * beat * g.flap.max(0.05);

            match g.state {
                GullState::Cruise => {
                    g.flap_timer -= dt;
                    if g.flap_timer <= 0.0 {
                        let flapping = g.flap_target > 0.5;
                        g.flap_target = if flapping { 0.0 } else { 1.0 };
                        g.flap_timer = if flapping { rng.random_range(1.5..3.0) } else { rng.random_range(1.0..2.0) };
                    }
                    g.x += g.vx * dt;
                    let want = g.alt + 1.5 * (t * 0.6 + g.seed).sin();
                    g.y += (want - g.y) * (dt * 1.5).min(1.0);
                    if !g.has_fish && !hunting && start_hunt.is_none() && self.hunt_cd <= 0.0
                        && g.x > 8.0 && g.x < w - 8.0 && rng.random_range(0.0..1.0) < dt * 0.3
                    {
                        start_hunt = Some(i);
                    }
                    if g.x < -6.0 || g.x > w + 6.0 {
                        respawn.push((i, g.x > w));
                    }
                }
                GullState::Circle => {
                    g.angle += dt * 1.3;
                    g.x = g.target.0 + 6.0 * g.angle.sin();
                    g.y = g.alt + 1.2 * g.angle.cos();
                    g.vx = g.angle.cos();
                    g.flap_target = if (g.angle * 0.7).sin() > 0.8 { 1.0 } else { 0.0 };
                    g.timer -= dt;
                    if g.timer < 1.0 && !g.fish_jumped {
                        g.fish_jumped = true;
                        jumps.push(FishJump { x0: g.target.0 - 1.5, y0: g.target.1, t: 0.0, dir: 1.0 });
                    }
                    if g.timer <= 0.0 {
                        g.state = GullState::Dive;
                        g.flap = 0.0;
                        g.flap_target = 0.0;
                        g.vx = 0.0;
                        g.vy = 0.0;
                    }
                }
                GullState::Dive => {
                    let (dx, dy) = (g.target.0 - g.x, g.target.1 - g.y);
                    let d = (dx * dx + dy * dy).sqrt().max(0.001);
                    let sp = ((g.vx * g.vx + g.vy * g.vy).sqrt() + 60.0 * dt).min(45.0);
                    g.vx = dx / d * sp;
                    g.vy = dy / d * sp;
                    g.x += g.vx * dt;
                    g.y += g.vy * dt;
                    if d < 1.5 {
                        events.push((g.target.0, g.target.1, 14));
                        g.state = GullState::Under;
                        g.timer = 0.4;
                        g.caught = rng.random_range(0.0..1.0) < 0.65;
                    }
                }
                GullState::Under => {
                    g.timer -= dt;
                    if g.timer <= 0.0 {
                        g.state = GullState::Rise;
                        let dir = if rng.random_range(0.0..1.0) < 0.5 { 1.0 } else { -1.0 };
                        g.vx = dir * 7.0;
                        g.vy = -16.0;
                        g.flap = 1.0;
                        g.flap_target = 1.0;
                        g.has_fish = g.caught;
                        events.push((g.x, g.y, 6));
                    }
                }
                GullState::Rise => {
                    g.vy += (-4.0 - g.vy) * (dt * 1.5).min(1.0);
                    g.x += g.vx * dt;
                    g.y += g.vy * dt;
                    if g.y <= g.alt {
                        g.state = GullState::Cruise;
                        g.vx = g.vx.signum() * 9.0;
                        g.flap_timer = 2.0;
                    }
                }
            }
        }

        if let Some(i) = start_hunt {
            let tx = (self.gulls[i].x + self.gulls[i].vx * 1.5).clamp(8.0, w - 8.0);
            let ty = self.sea_y(rng);
            let g = &mut self.gulls[i];
            g.state = GullState::Circle;
            g.target = (tx, ty);
            g.angle = 0.0;
            g.timer = rng.random_range(4.0..7.0);
            g.alt = g.alt.min(ty - 6.0).max(2.0);
            g.fish_jumped = false;
            self.hunt_cd = rng.random_range(8.0..16.0);
        }
        for (i, from_right) in respawn {
            self.gulls[i] = self.new_gull(rng, Some(from_right));
        }
        for (x, y, n) in events {
            self.splash(rng, x, y, n);
        }
        self.fish.extend(jumps);

        // Fish jumps: a short silver arc, then a little splash.
        let mut fish_splash = Vec::new();
        for f in &mut self.fish {
            f.t += dt;
            if f.t >= 1.0 {
                fish_splash.push((f.x0 + f.dir * 3.0, f.y0));
            }
        }
        self.fish.retain(|f| f.t < 1.0);
        for (x, y) in fish_splash {
            self.splash(rng, x, y, 4);
        }

        for d in &mut self.drops {
            d.vy += 25.0 * dt;
            d.x += d.vx * dt;
            d.y += d.vy * dt;
            d.life -= dt;
        }
        self.drops.retain(|d| d.life > 0.0);
    }

    // ── Painting ──

    fn paint(&self) -> Canvas {
        let pal = palette(self.tod);
        let t = self.time;
        let hor = self.horizon;
        let h = self.h as i32;
        let shore = &self.shore;

        let mut c = Canvas::from_layer(&self.sky);
        pixel::paint_stars(&mut c, hor, &pal, t);
        pixel::paint_clouds(&mut c, &self.clouds, hor, &pal);
        pixel::paint_sea(&mut c, hor, (h - hor) as f64, &|x| shore[x as usize], &pal, t, self.wave_size.min(1.5));

        for b in &self.boats {
            self.paint_boat(&mut c, b, &pal);
        }
        for f in &self.fish {
            let q = f.t;
            let x = f.x0 + f.dir * 3.0 * q;
            let y = f.y0 - 3.0 * (PI * q).sin();
            c.put(x, y, pal.lit(FISH), 1.0);
            let tail = if q < 0.5 { 0.6 } else { -0.6 };
            c.put(x - f.dir, y + tail, pal.lit(FISH), 0.7);
        }

        c.stamp(&self.sand);
        self.paint_wet(&mut c, &pal);
        for it in &self.items {
            paint_item(&mut c, it, &pal);
        }
        let sun_left = pal.sun.0 < 0.5;
        for cs in &self.castles {
            paint_castle(&mut c, cs, &pal, t, sun_left);
        }
        self.paint_waves(&mut c, &pal);
        if let Some(crab) = &self.crab {
            paint_crab(&mut c, crab, &pal, t);
        }
        for g in &self.gulls {
            paint_gull(&mut c, g, &pal);
        }
        for d in &self.drops {
            c.put(d.x, d.y, pal.foam, 0.9 * d.life / d.max);
        }
        c
    }

    fn paint_wet(&self, c: &mut Canvas, pal: &Palette) {
        let wet = pal.lit(WET);
        for x in 0..self.w as i32 {
            let wv = self.wet[x as usize];
            let top = self.shore[x as usize];
            let mut k = 0;
            while (k as f64) < wv {
                let a = 0.55 * (wv - k as f64).min(1.0);
                c.blend(x, top + k, wet, a);
                k += 1;
            }
        }
    }

    fn paint_waves(&self, c: &mut Canvas, pal: &Palette) {
        let t = self.time;
        let hor = self.horizon;
        let break_dist = (12.0f64).min((self.shore_min - hor) as f64 * 0.45);
        let sheet = mix(pal.sea_far, pal.foam, 0.35);
        let fizz = (t * 2.0) as u32;

        for x in 0..self.w as i32 {
            let top = self.shore[x as usize];
            // A thin line of foam where the sea meets the sand.
            let a = 0.3 + 0.25 * (x as f64 * 0.3 + t * 2.0).sin() * vnoise1(x as f64 * 0.2 + t * 0.5, self.seed);
            c.blend(x, top - 1, pal.foam, a);
        }

        for wave in &self.waves {
            let p = wave.p();
            if p < 0.35 {
                // Rolling in: a crest that turns white as it nears the beach.
                let a = smoothstep(0.0, 0.15, p);
                let q = p / 0.35;
                for x in 0..self.w as i32 {
                    let top = self.shore[x as usize];
                    let y = (top as f64 - (1.0 - q) * break_dist + 0.8 * (x as f64 * 0.09 + wave.seed as f64).sin()).round() as i32;
                    if y <= hor || y >= top {
                        continue;
                    }
                    let foam_a = a * (0.35 + 0.6 * q);
                    c.blend(x, y - 1, pal.crest, 0.4 * a);
                    if hash(x, y, wave.seed) > 0.2 - 0.2 * q {
                        c.blend(x, y, pal.foam, foam_a);
                    }
                    if y + 1 < top {
                        c.blend(x, y + 1, pal.foam, if q > 0.7 { foam_a } else { 0.35 * a });
                    }
                    if y + 2 < top {
                        c.blend(x, y + 2, scale(pal.sea_near, 0.8), 0.3 * a);
                    }
                }
            } else {
                // Washing up the sand and sliding back.
                let back = p >= 0.6;
                for x in 0..self.w as i32 {
                    let front = match wave.front(x, self.sand_h) {
                        Some(f) if f > 0.3 => f,
                        _ => continue,
                    };
                    let top = self.shore[x as usize];
                    let rows = front.ceil() as i32;
                    for k in 0..rows {
                        let y = top + k;
                        let edge = k as f64 >= front - 1.5;
                        let base_a = if back { 0.35 } else { 0.5 };
                        c.blend(x, y, sheet, base_a * (1.0 - 0.4 * k as f64 / front));
                        if edge && vnoise1(x as f64 * 0.5 + t * 0.8, wave.seed) > 0.2 {
                            c.blend(x, y, pal.foam, if back { 0.45 } else { 0.8 });
                        } else if hash(x, y, fizz + wave.seed) > 0.97 {
                            c.blend(x, y, pal.foam, 0.4);
                        }
                    }
                }
            }
        }
    }

    fn paint_boat(&self, c: &mut Canvas, b: &Boat, pal: &Palette) {
        let sprite = b.sprite();
        let rows = sprite.len() as i32;
        let cols = sprite[0].len() as i32;
        let bob = (0.6 * (self.time * 1.3 + b.seed as f64 % 6.28).sin()).round() as i32;
        let y0 = self.boat_y(b) - rows + 1 + bob;
        let x0 = b.x.round() as i32;
        let haze = (1.0 - b.z) * 0.5;
        for (r, line) in sprite.iter().enumerate() {
            for (k, ch) in line.chars().enumerate() {
                let col = match ch {
                    'W' => (245, 245, 240),
                    'S' => (225, 222, 212),
                    'M' => (110, 80, 55),
                    'H' => b.hull,
                    'h' => scale(b.hull, 0.6),
                    'C' => (235, 230, 220),
                    'F' => (200, 60, 40),
                    'U' => (235, 235, 230),
                    'B' => (70, 72, 82),
                    'b' => (45, 46, 54),
                    _ => continue,
                };
                let k = k as i32;
                let x = if b.dir > 0.0 { x0 + k } else { x0 + cols - 1 - k };
                let col = mix(pal.lit(col), pal.haze, haze);
                // The bottom row sits in the water.
                let a = if r as i32 == rows - 1 { 0.6 } else { 1.0 };
                c.blend(x, y0 + r as i32, col, a);
            }
        }
        // A lantern at night, on the top of the mast or the funnel.
        if pal.night {
            let mx = sprite[0].chars().position(|ch| ch != '.').unwrap_or(0) as i32;
            let lx = if b.dir > 0.0 { x0 + mx } else { x0 + cols - 1 - mx };
            c.set(lx, y0 - 1, (255, 220, 120));
            c.glow(lx, y0, (255, 200, 100), 0.25);
        }
        // A little wake behind the stern.
        let wy = self.boat_y(b) + bob;
        let stern = if b.dir > 0.0 { x0 - 1 } else { x0 + cols };
        for i in 0..3 {
            let x = stern - b.dir as i32 * i;
            if hash(x, wy, (self.time * 4.0) as u32) > 0.3 {
                c.blend(x, wy, pal.foam, 0.5 * (1.0 - i as f64 / 3.0) * (0.4 + b.z));
            }
        }
    }
}

fn paint_item(c: &mut Canvas, it: &Item, pal: &Palette) {
    let fade = (it.age / 0.8).min(1.0) * ((it.life - it.age) / 5.0).clamp(0.0, 1.0);
    let (x, y) = (it.x, it.y);
    let mut px = |dx: i32, dy: i32, col: Rgb| c.blend(x + dx, y + dy, pal.lit(col), fade);
    match it.kind {
        ItemKind::Shell => {
            px(0, 0, (245, 222, 205));
            px(1, 0, (228, 168, 158));
        }
        ItemKind::Starfish => {
            let s = (240, 120, 80);
            px(0, 0, (250, 150, 100));
            px(-1, 0, s);
            px(1, 0, s);
            px(0, -1, s);
            px(-1, 1, s);
            px(1, 1, s);
        }
        ItemKind::Bottle => {
            px(0, 0, (60, 150, 115));
            px(1, 0, (70, 165, 125));
            px(2, 0, (60, 150, 115));
            px(3, 0, (150, 110, 70));
            px(1, -1, (180, 230, 210));
        }
        ItemKind::Driftwood => {
            for dx in 0..5 {
                px(dx, 0, if dx % 2 == 0 { (130, 95, 65) } else { (115, 82, 55) });
            }
            px(1, -1, (140, 105, 72));
        }
        ItemKind::Kelp => {
            px(0, 0, (40, 95, 55));
            px(1, -1, (50, 110, 60));
            px(2, 0, (40, 95, 55));
            px(3, 0, (35, 80, 48));
        }
    }
}

/// Castle pixels as (dx, dy-up, part): 0 wall, 1 top, 2 door, 3 pole, 4 flag.
fn castle_shape(hw: i32, t: f64) -> Vec<(i32, i32, u8)> {
    let mut v = Vec::new();
    let tw = if hw >= 5 { 3 } else { 2 };
    for dx in -hw..=hw {
        for dy in 0..=2 {
            let part = if dx == 0 && dy <= 1 { 2 } else { 0 };
            v.push((dx, dy, part));
        }
        let in_tower = dx <= -hw + tw - 1 || dx >= hw - tw + 1;
        if in_tower {
            for dy in 3..=5 {
                v.push((dx, dy, 0));
            }
            if (dx + hw) % 2 == 0 {
                v.push((dx, 6, 1));
            }
        } else if dx.abs() <= 1 {
            for dy in 3..=6 {
                v.push((dx, dy, 0));
            }
            if dx != 0 {
                v.push((dx, 7, 1));
            }
        } else if (dx + hw) % 2 == 0 {
            v.push((dx, 3, 1));
        }
    }
    for dy in 7..=9 {
        v.push((0, dy, 3));
    }
    let wave = (t * 4.0).sin() > 0.0;
    v.push((1, 9, 4));
    v.push((1, 8, 4));
    v.push((2, if wave { 9 } else { 8 }, 4));
    v
}

fn paint_castle(c: &mut Canvas, cs: &Castle, pal: &Palette, t: f64, sun_left: bool) {
    let shape = castle_shape(cs.hw, t);
    let max_dy = 9.0;
    // A soft shadow on the side away from the sun.
    let sx = if sun_left { 1 } else { -1 };
    for dy in 0..=3 {
        for i in 1..=2 {
            c.blend(cs.x + sx * (cs.hw + i), cs.y - dy, (0, 0, 0), 0.18);
        }
    }
    for (dx, dy, part) in shape {
        let f = dy as f64 / max_dy;
        if f > cs.build * 1.05 {
            continue;
        }
        let crumble = 1.0 - cs.erode * 1.1 + (hash(dx, dy, cs.seed) - 0.5) * 0.3;
        if cs.erode > 0.0 && f > crumble {
            continue;
        }
        let lit_side = if sun_left { dx < 0 } else { dx > 0 };
        let col = match part {
            2 => (90, 70, 50),
            3 => (120, 90, 60),
            4 => (220, 50, 50),
            1 => scale(CASTLE, 1.22),
            _ if dy == 2 || dy == 5 || dy == 6 && dx.abs() <= 1 => scale(CASTLE, if lit_side { 1.2 } else { 1.0 }),
            _ => scale(CASTLE, if lit_side { 1.08 } else if dx == 0 { 0.95 } else { 0.8 }),
        };
        c.set(cs.x + dx, cs.y - dy, pal.lit(col));
    }
}

fn paint_crab(c: &mut Canvas, crab: &Crab, pal: &Palette, t: f64) {
    let x = crab.x.round() as i32;
    let y = crab.y;
    let body = pal.lit(CRAB);
    let dark = pal.lit(scale(CRAB, 0.7));
    c.set(x - 1, y, body);
    c.set(x, y, pal.lit(scale(CRAB, 1.15)));
    c.set(x + 1, y, body);
    c.set(x - 1, y - 1, pal.lit((40, 30, 30)));
    c.set(x + 1, y - 1, pal.lit((40, 30, 30)));
    // Claws snap open and shut.
    let open = (t * 3.0).sin() > 0.0;
    let cy = if open { y - 1 } else { y };
    c.set(x - 2, cy, body);
    c.set(x + 2, cy, body);
    // Legs scuttle while walking.
    if crab.phase.sin() > 0.0 {
        c.set(x - 2, y + 1, dark);
        c.set(x, y + 1, dark);
        c.set(x + 2, y + 1, dark);
    } else {
        c.set(x - 1, y + 1, dark);
        c.set(x + 1, y + 1, dark);
    }
}

/// A gull: a two-pixel body with wings whose tips follow sin(phase).
/// While flapping, the body lifts slightly on each downstroke; while
/// gliding the wings are held a little raised. Diving gulls fold their
/// wings back.
fn paint_gull(c: &mut Canvas, g: &Gull, pal: &Palette) {
    if g.state == GullState::Under {
        return;
    }
    let body = pal.lit(GULL_BODY);
    let wing = pal.lit(GULL_WING);
    let tip = pal.lit(GULL_TIP);
    let lift = -0.45 * g.flap * g.phase.cos();
    let x = g.x.round() as i32;
    let y = (g.y + lift).round() as i32;

    if g.state == GullState::Dive {
        c.set(x, y, body);
        c.set(x, y - 1, body);
        c.set(x - 1, y - 2, wing);
        c.set(x + 1, y - 2, wing);
        return;
    }

    let a = g.flap * g.phase.sin() + (1.0 - g.flap) * 0.3;
    c.set(x, y, body);
    c.set(x + 1, y, body);
    for i in 1..=SPAN {
        let bend = if i == SPAN { 0.3 } else { 0.0 };
        let oy = -(a * (i as f64 * 0.9 + bend)).round() as i32;
        let col = if i == SPAN { tip } else { wing };
        c.set(x - i, y + oy, col);
        c.set(x + 1 + i, y + oy, col);
    }
    if g.has_fish {
        c.set(x, y + 1, pal.lit(FISH));
        c.set(x + 1, y + 1, pal.lit(scale(FISH, 0.85)));
    }
}

// ── Mode trait ──────────────────────────────────────────────────────

impl Mode for BeachShoreMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.size != (width, height) {
            self.init_world(width, height);
        }
        if !self.ready() {
            return;
        }
        if self.layers_tod != Some(self.tod) {
            self.rebuild_layers();
        }
        if self.gulls.len() != self.n_gulls {
            self.sync_gulls();
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.wind = 3.0 + 1.5 * (self.time * 0.05).sin();
        pixel::drift_clouds(&mut self.clouds, dt, self.wind, self.w, self.horizon);

        let mut rng = rand::rng();
        self.update_waves(dt, &mut rng);
        self.update_beach(dt, &mut rng);
        self.update_gulls(dt, &mut rng);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        if !self.ready() || self.size != (width, height) || self.layers_tod.is_none() {
            return pixel::blank(width as usize, height as usize);
        }
        self.paint().to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("time", "Time of day", TIMES, self.tod),
            Param::slider("waves", "Wave size", 0.3, 2.0, 0.1, self.wave_size),
            Param::slider("gulls", "Gulls", 0.0, 6.0, 1.0, self.n_gulls as f64),
            Param::toggle("boats", "Boats", self.boats_on),
            Param::toggle("castles", "Sand castles", self.castles_on),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "time" => self.tod = (value.round() as usize).min(TIMES.len() - 1),
            "waves" => self.wave_size = value.clamp(0.3, 2.0),
            "gulls" => self.n_gulls = (value.round() as usize).min(6),
            "boats" => self.boats_on = value >= 0.5,
            "castles" => self.castles_on = value >= 0.5,
            _ => {}
        }
    }
}
