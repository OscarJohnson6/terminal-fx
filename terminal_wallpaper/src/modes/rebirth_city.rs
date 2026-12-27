// ===== src/modes/rebirth_city.rs =====
//
// RebirthCityMode
//
// A city grows from cottages to towers. Now and then something comes for it
// (see rebirth_foes.rs). What happens next depends on how much is left:
//
//   - Some of it still stands: crews mend what they can, and only plots
//     that were flattened get a new building.
//   - Hardly anything stands: the ruins are left to the grass and the
//     trees, until settlers come and start a different city.
//
// Every building is a `Block`: a plan (a picture of the finished building)
// and which pixels of it are there. Building and mending are the same job,
// "add the lowest missing pixel", and any damage is just taking pixels
// away. What is left hanging in the air falls and becomes rubble.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::modes::rebirth_foes::{FOES, Foe};
use crate::pixel::{CYCLE_TIMES, Canvas, Cloud, Layer, Light, Rgb, add, blank, cycle_phase, drift_clouds, hash, light_at, make_clouds, mix, paint_clouds, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1};
use rand::RngExt;
use rand::rngs::ThreadRng;
use std::f64::consts::TAU;

const OFTEN: &[&str] = &["Off", "Rare", "Normal", "Often"];
const DAMAGE: &[&str] = &["Light", "Mixed", "Heavy"];
/// Below this much still standing, the city is given up.
const LOST: f64 = 0.30;
/// Seconds nature has the place to itself.
const WILD: f64 = 42.0;
const DAY_SECS: f64 = 150.0;

// ── Buildings ───────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum Part {
    Wall(Rgb),
    /// Lit at night if the number is low enough.
    Window(f64),
    /// A sign or a beacon: always bright after dark.
    Lamp(Rgb),
}

pub struct Block {
    pub x: i32,
    pub w: i32,
    pub h: i32,
    /// Behind the front row.
    back: bool,
    /// 0 cottage, 1 street house, 2 tower.
    stage: usize,
    /// When each stage may be built, in the city's age.
    starts: [f64; 3],
    seed: u32,
    plan: Vec<Option<Part>>,
    pub has: Vec<bool>,
    /// Pixels the crew has ready to place.
    ready: f64,
    clearing: bool,
    working: bool,
}

/// The look of a whole city, different every time it starts again.
#[derive(Clone, Copy, PartialEq)]
enum Style {
    Brick,
    Glass,
    Deco,
    Neon,
}

const STYLES: &[Style] = &[Style::Brick, Style::Deco, Style::Glass, Style::Neon];

impl Block {
    fn at(&self, x: i32, y: i32) -> usize {
        (y * self.w + x) as usize
    }

    /// Draw the finished building: `y` counts up from the street.
    fn design(&mut self, style: Style, stage: usize, unit: f64, rng: &mut ThreadRng) {
        const BRICK: &[Rgb] = &[(178, 88, 66), (196, 132, 88), (150, 92, 82), (206, 176, 140), (142, 120, 112)];
        const DECO: &[Rgb] = &[(214, 188, 148), (190, 156, 122), (172, 176, 168), (224, 206, 176)];
        const GLASS: &[Rgb] = &[(92, 132, 166), (112, 156, 172), (78, 104, 140), (134, 158, 180)];
        const NEON: &[Rgb] = &[(70, 66, 104), (56, 74, 108), (92, 66, 108), (62, 86, 98)];
        self.stage = stage;
        self.seed = rng.random_range(0..1_000_000);
        self.clearing = false;
        self.ready = 0.0;
        let walls = match style {
            Style::Brick => BRICK,
            Style::Deco => DECO,
            Style::Glass => GLASS,
            Style::Neon => NEON,
        };
        let small: &[Rgb] = &[(222, 204, 170), (206, 150, 112), (176, 186, 176), (232, 220, 196)];
        let wall = if stage == 0 { small[rng.random_range(0..small.len())] } else { walls[rng.random_range(0..walls.len())] };
        let body = unit
            * match stage {
                0 => rng.random_range(6.0..8.5),
                1 => rng.random_range(13.0..21.0),
                _ => rng.random_range(29.0..44.0) + if self.back { 9.0 } else { 0.0 },
            };
        let body = (body as i32).max(2);
        let w = self.w;
        let half = w as f64 / 2.0;
        let gable = stage == 0 || (stage == 1 && style == Style::Brick);
        let top = match (stage, gable) {
            (_, true) => (w * 2 / 5).min(6),
            (1, _) => 2,
            _ => (12.0 * unit) as i32 + 1,
        };
        self.h = body + top;
        self.plan = vec![None; (w * self.h) as usize];
        let roof: Rgb = [(156, 72, 58), (96, 84, 98), (124, 88, 68), (84, 108, 104)][rng.random_range(0..4)];
        let glow: Rgb = [(255, 84, 160), (80, 226, 255), (255, 196, 84), (150, 255, 150)][rng.random_range(0..4)];
        let (cols, floor) = if stage == 0 { (3, 4) } else if style == Style::Glass { (2, 3) } else { (3, 4) };
        let crown = rng.random_range(0..3);
        for y in 0..self.h {
            for x in 0..w {
                let side = (x as f64 + 0.5 - half) / half;
                let shade = 1.04 - 0.20 * smoothstep(-0.2, 1.0, side);
                let i = self.at(x, y);
                if y >= body {
                    let up = y - body;
                    let q = up as f64 / top.max(1) as f64;
                    self.plan[i] = if gable {
                        (side.abs() <= 1.0 - q * 0.95).then(|| Part::Wall(scale(roof, shade * if up % 2 == 0 { 1.0 } else { 0.9 })))
                    } else if stage == 1 {
                        // A low wall round a flat roof.
                        (up == 0 || x == 0 || x == w - 1 || (x > w - 6 && x < w - 2)).then_some(Part::Wall(scale(wall, shade * 0.86)))
                    } else {
                        let mid = (x as f64 + 0.5 - half).abs();
                        match (style, crown) {
                            // Steps up to a spire.
                            (Style::Deco, _) | (Style::Brick, 0) => {
                                let step = if q < 0.25 { 0.72 } else if q < 0.45 { 0.44 } else if q < 0.62 { 0.2 } else { 0.0 };
                                if side.abs() < step { Some(Part::Wall(scale(wall, shade * 1.04))) } else if mid <= 0.5 { Some(if up == top - 1 { Part::Lamp((255, 90, 70)) } else { Part::Wall(scale(wall, 0.7)) }) } else { None }
                            }
                            // A dome with a glowing edge.
                            (Style::Neon, 0) => {
                                let r = side.powi(2) + (q * 1.9).powi(2);
                                if r < 0.8 { Some(Part::Wall(scale(mix(wall, (150, 190, 220), 0.35), shade))) } else if r < 1.02 { Some(Part::Lamp(glow)) } else { None }
                            }
                            // Cut at a slant.
                            (Style::Glass, 0) => (q < 0.5 + 0.5 * side).then_some(Part::Wall(scale(mix(wall, (200, 224, 236), 0.25), shade))),
                            // A box of machines and a mast.
                            _ => {
                                if q < 0.28 && side.abs() < 0.6 { Some(Part::Wall(scale(wall, shade * 0.8))) } else if mid <= 0.5 { Some(if up == top - 1 { Part::Lamp((255, 80, 64)) } else { Part::Wall((120, 124, 134)) }) } else { None }
                            }
                        }
                    };
                    continue;
                }
                let door = y < 3 && (x - w / 2).abs() <= i32::from(w > 9);
                let window = x > 0 && x < w - 1 && (x - 1) % cols != cols - 1 && x < w - 1 && y > 2 && (y - 3) % floor < floor - 2 && y < body - 1;
                self.plan[i] = Some(if door {
                    Part::Wall(scale(wall, 0.38))
                } else if stage > 0 && y == 3 {
                    // The shop front's awning.
                    if style == Style::Neon { Part::Lamp(glow) } else { Part::Wall(scale(if x % 4 < 2 { roof } else { (232, 222, 204) }, shade)) }
                } else if window {
                    Part::Window(hash((x - 1) / cols + self.seed as i32 % 977, (y - 3) / floor, 301))
                } else if style == Style::Neon && stage == 2 && x == w - 1 && y > 6 {
                    Part::Lamp(glow)
                } else if style == Style::Deco && stage == 2 && (x == 0 || x == w - 1 || x == w / 2) {
                    Part::Wall(scale(wall, shade * 1.10))
                } else {
                    Part::Wall(scale(wall, shade * (0.97 + 0.06 * hash(x, y, self.seed))))
                });
            }
        }
        self.has = vec![false; self.plan.len()];
    }

    /// How much of the finished building is there.
    pub fn standing(&self) -> (usize, usize) {
        let all = self.plan.iter().filter(|p| p.is_some()).count();
        (self.has.iter().filter(|h| **h).count(), all)
    }

    /// Rows that are there, counted from the street.
    pub fn tall(&self) -> i32 {
        (0..self.h).rev().find(|&y| (0..self.w).any(|x| self.has[self.at(x, y)])).map_or(0, |y| y + 1)
    }

    /// Pixels nothing holds up any more. They are taken out and returned.
    fn collapse(&mut self) -> Vec<(i32, i32)> {
        let mut held = vec![false; self.has.len()];
        let mut todo = Vec::new();
        for x in 0..self.w {
            if self.has[x as usize] {
                held[x as usize] = true;
                todo.push((x, 0));
            }
        }
        while let Some((x, y)) = todo.pop() {
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y + 1), (x, y - 1)] {
                if nx >= 0 && ny >= 0 && nx < self.w && ny < self.h {
                    let i = self.at(nx, ny);
                    if self.has[i] && !held[i] {
                        held[i] = true;
                        todo.push((nx, ny));
                    }
                }
            }
        }
        // A floor with too little left gives way under those above.
        let mut broken = false;
        let mut falls = Vec::new();
        for y in 0..self.h {
            let row = y as usize * self.w as usize;
            let row = row..row + self.w as usize;
            let left = held[row.clone()].iter().filter(|h| **h).count();
            let whole = self.plan[row].iter().filter(|p| p.is_some()).count();
            for x in 0..self.w {
                let i = self.at(x, y);
                if self.has[i] && (broken || !held[i]) {
                    self.has[i] = false;
                    falls.push((x, y));
                }
            }
            broken |= left * 10 < whole * 4;
        }
        falls
    }

    fn color(&self, x: i32, y: i32) -> Rgb {
        match self.plan[self.at(x, y)] {
            Some(Part::Wall(c)) => c,
            Some(Part::Lamp(c)) => scale(c, 0.6),
            _ => (90, 104, 124),
        }
    }
}

// ── Everything else in the city ─────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// A falling piece of a building.
    Chunk,
    Flame,
    Smoke,
    Spark,
    /// Pulled up to a point in the air, then gone.
    Lifted(f64, f64),
    /// Carried round the middle of a tornado.
    Swirl(f64),
    Water,
}

pub struct Bit {
    pub kind: Kind,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub age: f64,
    pub life: f64,
    pub color: Rgb,
}

struct Blaze {
    x: f64,
    y: f64,
    left: f64,
}

struct Tree {
    x: f64,
    size: f64,
    full: f64,
    seed: i32,
}

struct Car {
    x: f64,
    v: f64,
    lane: i32,
    color: Rgb,
}

/// The parts of the city a foe can reach.
pub struct City {
    pub w: f64,
    pub h: f64,
    /// Everything is measured against a scene 80 pixels tall.
    pub unit: f64,
    /// The street's first row.
    pub ground: i32,
    pub time: f64,
    pub blocks: Vec<Block>,
    pub rubble: Vec<f64>,
    pub bits: Vec<Bit>,
    blazes: Vec<Blaze>,
    /// How high flood water stands, in pixels.
    pub water: f64,
    pub shake: f64,
    /// Bright spots this frame: place, reach, strength, colour.
    pub glows: Vec<(f64, f64, f64, f64, Rgb)>,
}

impl City {
    fn empty() -> Self {
        City {
            w: 1.0,
            h: 1.0,
            unit: 1.0,
            ground: 1,
            time: 0.0,
            blocks: Vec::new(),
            rubble: Vec::new(),
            bits: Vec::new(),
            blazes: Vec::new(),
            water: 0.0,
            shake: 0.0,
            glows: Vec::new(),
        }
    }

    pub fn throw(&mut self, kind: Kind, x: f64, y: f64, vx: f64, vy: f64, life: f64, color: Rgb) {
        // Plenty for a collapse, but never without end.
        if self.bits.len() < 2600 {
            self.bits.push(Bit { kind, x, y, vx, vy, age: 0.0, life, color });
        }
    }

    /// Row of the highest thing standing near `x`.
    pub fn roof_at(&self, x: f64, front_only: bool) -> f64 {
        let xi = x as i32;
        let tall = self.blocks.iter().filter(|b| xi >= b.x && xi < b.x + b.w && !(front_only && b.back)).map(Block::tall).max().unwrap_or(0);
        self.ground as f64 - tall as f64
    }

    /// Take out the pixels within `r` of a point. `how` says what each one
    /// turns into. Returns how many went.
    pub fn smash(&mut self, x: f64, y: f64, r: f64, front_only: bool, mut how: impl FnMut(&mut ThreadRng, f64, f64) -> (Kind, f64, f64)) -> usize {
        let mut rng = rand::rng();
        let ground = self.ground;
        let mut out = Vec::new();
        let mut hit = 0;
        for b in &mut self.blocks {
            if (b.x as f64) > x + r + 1.0 || ((b.x + b.w) as f64) < x - r - 1.0 || (front_only && b.back) {
                continue;
            }
            let mut any = false;
            for py in (y - r).floor() as i32..=(y + r).ceil() as i32 {
                for px in (x - r).floor() as i32..=(x + r).ceil() as i32 {
                    let (bx, by) = (px - b.x, ground - 1 - py);
                    if bx < 0 || by < 0 || bx >= b.w || by >= b.h {
                        continue;
                    }
                    let i = b.at(bx, by);
                    let far = (px as f64 - x).hypot(py as f64 - y) + 1.6 * hash(px, py, 302);
                    if b.has[i] && far < r + 0.8 {
                        b.has[i] = false;
                        any = true;
                        hit += 1;
                        let (kind, vx, vy) = how(&mut rng, px as f64, py as f64);
                        out.push((kind, px as f64, py as f64, vx, vy, b.color(bx, by)));
                    }
                }
            }
            if any {
                b.working = false;
                for (bx, by) in b.collapse() {
                    let (px, py) = ((b.x + bx) as f64, (ground - 1 - by) as f64);
                    out.push((Kind::Chunk, px, py, rng.random_range(-1.5..1.5), rng.random_range(0.0..3.0), b.color(bx, by)));
                }
            }
        }
        for (kind, x, y, vx, vy, color) in out {
            self.throw(kind, x, y, vx, vy, 6.0, color);
        }
        hit
    }

    /// An explosion: pieces fly, and something may catch fire.
    pub fn blast(&mut self, x: f64, y: f64, r: f64, front_only: bool) {
        let push = 9.0 + r * 2.0;
        let hit = self.smash(x, y, r, front_only, |rng, px, py| {
            let a = (py - y).atan2(px - x) + rng.random_range(-0.5..0.5);
            let v = push * rng.random_range(0.3..1.0);
            (Kind::Chunk, a.cos() * v, a.sin() * v - 6.0)
        });
        let mut rng = rand::rng();
        for _ in 0..(r * 4.0) as usize {
            let (a, v) = (rng.random_range(0.0..TAU), push * rng.random_range(0.2..1.2));
            self.throw(Kind::Spark, x, y, a.cos() * v, a.sin() * v, rng.random_range(0.3..0.8), (255, 206, 120));
        }
        for _ in 0..(r * 1.5) as usize {
            self.throw(Kind::Smoke, x + rng.random_range(-r..r), y, rng.random_range(-2.0..2.0), rng.random_range(-6.0..-1.0), rng.random_range(1.2..2.6), (112, 104, 104));
        }
        self.glows.push((x, y, r * 4.0, 0.7, (255, 180, 90)));
        if hit > 6 && rng.random_bool(0.35) {
            self.ignite(x, y);
        }
    }

    pub fn ignite(&mut self, x: f64, y: f64) {
        if self.blazes.len() < 26 {
            self.blazes.push(Blaze { x, y, left: rand::rng().random_range(5.0..13.0) });
        }
    }

    /// How much of the whole city is standing, 0 to 1.
    fn standing(&self) -> f64 {
        let (have, all) = self.blocks.iter().map(Block::standing).fold((0, 0), |s, b| (s.0 + b.0, s.1 + b.1));
        have as f64 / all.max(1) as f64
    }

    fn update(&mut self, dt: f64, center: Option<f64>) {
        let mut rng = rand::rng();
        self.time += dt;
        self.shake = (self.shake - dt).max(0.0);
        let ground = self.ground as f64;

        // Fires eat what is around them and jump to what is above.
        for i in 0..self.blazes.len() {
            let (x, y) = (self.blazes[i].x, self.blazes[i].y);
            self.blazes[i].left -= dt * if self.water > 4.0 { 6.0 } else { 1.0 };
            self.glows.push((x, y, 9.0, 0.30 + 0.12 * (self.time * 11.0 + x).sin(), (255, 140, 50)));
            if rng.random_bool((dt * 26.0).min(1.0)) {
                self.throw(Kind::Flame, x + rng.random_range(-2.0..2.0), y + rng.random_range(-1.0..1.5), rng.random_range(-1.0..1.0), rng.random_range(-10.0..-5.0), rng.random_range(0.4..0.9), (255, 170, 60));
            }
            if rng.random_bool((dt * 4.0).min(1.0)) {
                self.throw(Kind::Smoke, x, y - 3.0, rng.random_range(0.2..2.0), rng.random_range(-7.0..-3.5), rng.random_range(2.0..4.0), (74, 70, 74));
            }
            if rng.random_bool((dt * 0.9).min(1.0)) {
                self.smash(x + rng.random_range(-2.5..2.5), y + rng.random_range(-3.0..1.0), 1.2, false, |rng, _, _| (Kind::Chunk, rng.random_range(-2.0..2.0), 0.0));
            }
            if rng.random_bool((dt * 0.10).min(1.0)) {
                self.ignite(x + rng.random_range(-6.0..6.0), y - rng.random_range(-4.0..6.0));
            }
        }
        let blocks = &self.blocks;
        self.blazes.retain(|b| {
            // Out of fuel, or the wall it was on is gone.
            let near = blocks.iter().any(|k| {
                let (bx, by) = (b.x as i32 - k.x, self.ground - 1 - b.y as i32);
                (-2..=2).any(|d| (-2..=2).any(|e| bx + d >= 0 && bx + d < k.w && by + e >= 0 && by + e < k.h && k.has[k.at(bx + d, by + e)]))
            });
            b.left > 0.0 && near
        });

        let (w, water) = (self.rubble.len(), self.water);
        let mut dust = Vec::new();
        for b in &mut self.bits {
            b.age += dt;
            match b.kind {
                Kind::Chunk | Kind::Spark | Kind::Water => b.vy += 42.0 * dt,
                Kind::Lifted(tx, ty) => {
                    let far = (tx - b.x).hypot(ty - b.y).max(0.1);
                    let v = 12.0 + b.age * 26.0;
                    (b.vx, b.vy) = ((tx - b.x) / far * v, (ty - b.y) / far * v);
                    if far < 3.0 {
                        b.age = b.life;
                    }
                }
                Kind::Swirl(seed) => {
                    if let Some(cx) = center {
                        // Round and up, wider as it climbs.
                        let up = (ground - b.y).max(0.0);
                        let wide = 3.0 + up * 0.24 + seed * 3.0;
                        b.x = cx + (b.age * (7.0 - seed * 2.0) + seed * TAU).cos() * wide;
                        b.vx = 0.0;
                        b.vy = -9.0 - seed * 8.0;
                        if b.y < 4.0 {
                            b.kind = Kind::Chunk;
                            b.vx = (seed - 0.5) * 40.0;
                        }
                    } else {
                        b.kind = Kind::Chunk;
                    }
                }
                _ => {}
            }
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            if matches!(b.kind, Kind::Chunk | Kind::Water) && b.x >= 0.0 && (b.x as usize) < w {
                let i = b.x as usize;
                if b.y >= ground - self.rubble[i] - water && b.vy > 0.0 {
                    b.age = b.life;
                    if b.kind == Kind::Chunk {
                        // Most of it is dust; the rest piles up.
                        self.rubble[i] = (self.rubble[i] + 0.16).min(9.0 * self.unit + 1.0);
                        if hash(i as i32, (b.y * 3.0) as i32, 303) > 0.86 {
                            dust.push((b.x, b.y));
                        }
                    }
                }
            }
            if b.y > ground + 12.0 {
                b.age = b.life;
            }
        }
        self.bits.retain(|b| b.age < b.life);
        for (x, y) in dust {
            self.throw(Kind::Smoke, x, y, rng.random_range(-4.0..4.0), rng.random_range(-3.0..-0.5), rng.random_range(0.8..2.2), (168, 154, 140));
        }
        // Steep heaps slide down.
        for i in 1..w {
            let step = self.rubble[i] - self.rubble[i - 1];
            if step.abs() > 0.9 {
                let slide = step * (dt * 3.0).min(0.25);
                self.rubble[i] -= slide;
                self.rubble[i - 1] += slide;
            }
        }
    }
}

// ── The mode ────────────────────────────────────────────────────────

enum Phase {
    /// Growing, or mending, until the seconds run out.
    Calm(f64),
    Attack,
    /// The dust settles, then the city counts what is left.
    After(f64),
    Wild(f64),
}

pub struct RebirthCityMode {
    speed: f64,
    dims: (usize, usize, usize),
    city: City,
    phase: Phase,
    foe: Option<Foe>,
    /// Age of this city, in building seconds.
    age: f64,
    style: usize,
    trees: Vec<Tree>,
    /// Grass over the ruins, 0 to 1.
    grass: f64,
    cars: Vec<Car>,
    /// People running away: place, speed.
    runners: Vec<(f64, f64)>,
    clouds: Vec<Cloud>,
    day: f64,
    last_foe: usize,

    often: usize,
    which: usize,
    damage: usize,
    army: bool,
    pace: f64,
    tod: usize,
}

impl RebirthCityMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        let mut rng = rand::rng();
        Self {
            speed,
            dims: (0, 0, 1),
            city: City::empty(),
            phase: Phase::Calm(100.0),
            foe: None,
            age: 0.0,
            style: rng.random_range(0..STYLES.len()),
            trees: Vec::new(),
            grass: 0.0,
            cars: Vec::new(),
            runners: Vec::new(),
            clouds: Vec::new(),
            day: 0.02,
            last_foe: 99,
            often: 2,
            which: 0,
            damage: 1,
            army: true,
            pace: 1.0,
            tod: 0,
        }
    }

    fn rebuild(&mut self, w: usize, h: usize, k: usize) {
        self.dims = (w, h, k);
        self.city = City::empty();
        self.city.w = w as f64;
        self.city.h = h as f64;
        self.city.unit = (h as f64 / 80.0).clamp(0.12, 1.3);
        self.city.ground = ((h as f64 * 0.86) as i32).max(1);
        self.city.rubble = vec![0.0; w];
        self.clouds = make_clouds(w, (h as f64 * 0.6) as i32);
        self.trees.clear();
        self.cars.clear();
        self.runners.clear();
        self.foe = None;
        self.settle_here();
        // Start with a young town, not a bare field.
        self.age = 34.0;
        self.plan_works();
        let (style, unit) = (STYLES[self.style], self.city.unit);
        let mut rng = rand::rng();
        for b in &mut self.city.blocks {
            if b.starts[0] < self.age {
                let stage = usize::from(b.starts[1] < self.age);
                b.design(style, stage, unit, &mut rng);
                b.has = b.plan.iter().map(Option::is_some).collect();
            }
        }
        self.phase = Phase::Calm(rng.random_range(80.0..110.0));
    }

    /// Mark out the plots of a new city.
    fn settle_here(&mut self) {
        let mut rng = rand::rng();
        self.style = (self.style + rng.random_range(1..STYLES.len())) % STYLES.len();
        self.age = 0.0;
        self.city.blocks.clear();
        let (wf, unit) = (self.city.w, self.city.unit);
        let middle = wf * rng.random_range(0.35..0.65);
        for back in [true, false] {
            let mut x = if back { -rng.random_range(3..9) } else { rng.random_range(-4..2) };
            while x < wf as i32 {
                let w = ((rng.random_range(11.0..17.0) * unit.max(0.55)) as i32).max(3);
                let near = 1.0 - ((x as f64 + w as f64 / 2.0 - middle).abs() / (wf * 0.62)).min(1.0) + rng.random_range(-0.15..0.15);
                let late = if back { 26.0 } else { 0.0 };
                let tower = if near > 0.30 { late + 46.0 + 62.0 * (1.0 - near) + rng.random_range(0.0..16.0) } else { f64::MAX };
                let first = late + 24.0 * (1.0 - near).max(0.0) + rng.random_range(0.0..6.0);
                // The back row skips the cottages nobody would see.
                let starts = if back { [f64::MAX, first + 8.0, tower] } else { [first, first + 16.0 + rng.random_range(0.0..12.0), tower] };
                self.city.blocks.push(Block { x, w, h: 0, back, stage: 0, starts, seed: 0, plan: Vec::new(), has: Vec::new(), ready: 0.0, clearing: false, working: false });
                x += w + if back { rng.random_range(0..3) } else { rng.random_range(1..4) };
            }
        }
    }

    /// Give crews to plots with something to do.
    fn plan_works(&mut self) {
        let crews = 3 + self.city.w as usize / 30;
        let mut busy = 0;
        for b in &mut self.city.blocks {
            let (have, all) = b.standing();
            let next = if b.plan.is_empty() { usize::from(b.starts[0] == f64::MAX) } else { b.stage + 1 };
            let grows = next < 3 && b.starts[next] < self.age;
            let wants = b.clearing || have < all || grows;
            b.working = wants && busy < crews;
            busy += usize::from(b.working);
        }
    }

    fn build(&mut self, dt: f64) {
        let mut rng = rand::rng();
        self.age += dt;
        self.plan_works();
        let (style, unit, ground) = (STYLES[self.style], self.city.unit, self.city.ground);
        let mut dust = Vec::new();
        for b in &mut self.city.blocks {
            if !b.working {
                continue;
            }
            // Clear the site first.
            for x in b.x.max(0)..(b.x + b.w).min(self.city.rubble.len() as i32) {
                let r = &mut self.city.rubble[x as usize];
                *r = (*r - dt * 1.6).max(0.0);
            }
            let mid = b.x as f64 + b.w as f64 / 2.0;
            self.trees.retain(|t| b.back || (t.x - mid).abs() > b.w as f64 / 2.0);
            let (have, all) = b.standing();
            let next = if b.plan.is_empty() { usize::from(b.starts[0] == f64::MAX) } else { b.stage + 1 };
            if b.plan.is_empty() {
                b.design(style, next, unit, &mut rng);
                continue;
            }
            // Something bigger is planned, or too little is left to mend.
            if !b.clearing && ((have == all && next < 3 && b.starts[next] < self.age) || (have > 0 && have * 5 < all && b.ready < 0.0)) {
                b.clearing = true;
            }
            if b.clearing {
                b.ready += dt * 46.0;
                while b.ready >= 1.0 {
                    b.ready -= 1.0;
                    let row = b.tall() - 1;
                    if row < 0 {
                        let stage = if have * 5 < all && next >= 3 { b.stage } else { next.min(2) };
                        b.design(style, stage, unit, &mut rng);
                        dust.push((mid, ground as f64));
                        break;
                    }
                    for x in 0..b.w {
                        let i = b.at(x, row);
                        b.has[i] = false;
                    }
                }
                continue;
            }
            b.ready = b.ready.max(0.0) + dt * if b.stage == 2 { 62.0 } else { 30.0 } * unit * unit.max(0.6);
            while b.ready >= 1.0 {
                b.ready -= 1.0;
                let Some(row) = (0..b.h).find(|&y| (0..b.w).any(|x| b.plan[b.at(x, y)].is_some() && !b.has[b.at(x, y)])) else { break };
                let gaps: Vec<i32> = (0..b.w).filter(|&x| b.plan[b.at(x, row)].is_some() && !b.has[b.at(x, row)]).collect();
                let i = b.at(gaps[rng.random_range(0..gaps.len())], row);
                b.has[i] = true;
            }
        }
        for (x, y) in dust {
            for _ in 0..5 {
                self.city.throw(Kind::Smoke, x + rng.random_range(-5.0..5.0), y - 1.0, rng.random_range(-3.0..3.0), -1.5, 1.4, (178, 166, 150));
            }
        }
    }

    fn attack(&mut self) {
        let mut rng = rand::rng();
        let kind = if self.which > 0 {
            self.which
        } else {
            // Not the same one twice in a row.
            let n = rng.random_range(1..FOES.len() - 1);
            if n >= self.last_foe { n + 1 } else { n }
        };
        self.last_foe = kind;
        let fury = match self.damage {
            0 => rng.random_range(0.25..0.5),
            2 => rng.random_range(1.2..1.6),
            // Often a fight the city can win, sometimes not.
            _ => {
                if rng.random_bool(0.38) { rng.random_range(1.1..1.5) } else { rng.random_range(0.35..0.75) }
            }
        };
        for _ in 0..(self.city.w / 9.0) as usize {
            let x = rng.random_range(0.0..self.city.w);
            let v = rng.random_range(7.0..13.0) * if rng.random_bool(0.5) { 1.0 } else { -1.0 };
            self.runners.push((x, v));
        }
        self.foe = Some(Foe::new(kind, fury, self.army, &self.city));
        self.phase = Phase::Attack;
    }

    /// Nature is done: no ruin is left standing.
    #[cfg(test)]
    fn cleared(&self) -> bool {
        self.city.blocks.iter().all(|b| b.tall() == 0)
    }

    fn wait(&self) -> f64 {
        rand::rng().random_range(75.0..125.0) * [1.0, 2.0, 1.0, 0.45][self.often]
    }

    fn drive(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let w = self.city.w;
        let calm = matches!(self.phase, Phase::Calm(_)) && self.age > 12.0;
        if calm && self.cars.len() < (w / 26.0) as usize && rng.random_bool((dt * 0.9).min(1.0)) {
            const PAINT: &[Rgb] = &[(210, 62, 56), (238, 196, 70), (232, 232, 236), (70, 124, 206), (76, 158, 104), (60, 62, 74)];
            let lane = i32::from(rng.random_bool(0.5));
            let v = rng.random_range(11.0..19.0);
            self.cars.push(Car { x: if lane == 0 { -8.0 } else { w + 8.0 }, v: if lane == 0 { v } else { -v }, lane, color: PAINT[rng.random_range(0..PAINT.len())] });
        }
        for i in 0..self.cars.len() {
            // Nobody drives through the car in front.
            let (x, v, lane) = (self.cars[i].x, self.cars[i].v, self.cars[i].lane);
            let ahead = self.cars.iter().filter(|c| c.lane == lane && (c.x - x) * v > 0.0).map(|c| (c.x - x).abs()).fold(f64::MAX, f64::min);
            let hurry = if calm { 1.0 } else { 2.2 };
            self.cars[i].x += v * hurry * dt * smoothstep(8.0, 13.0, ahead);
        }
        self.cars.retain(|c| c.x > -10.0 && c.x < w + 10.0);
        for r in &mut self.runners {
            r.0 += r.1 * dt;
        }
        self.runners.retain(|r| r.0 > -2.0 && r.0 < w + 2.0);
    }
}

impl Mode for RebirthCityMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        let k = (height as usize * 2 / 90).max(1);
        let (w, h) = ((width as usize).div_ceil(k).max(1), (height as usize * 2).div_ceil(k).max(2));
        if self.dims != (w, h, k) {
            self.rebuild(w, h, k);
        }
        let dt = (dt * self.speed).min(0.1);
        self.day = (self.day + dt / DAY_SECS).fract();
        drift_clouds(&mut self.clouds, dt, 1.0, w, (h as f64 * 0.6) as i32);
        for g in &mut self.city.glows {
            g.3 -= dt * 2.6;
        }
        self.city.glows.retain(|g| g.3 > 0.0);
        self.drive(dt);
        for t in &mut self.trees {
            t.size = (t.size + dt * 0.035).min(t.full);
        }

        let mut rng = rand::rng();
        let mut center = None;
        match &mut self.phase {
            Phase::Calm(left) => {
                if self.often > 0 {
                    *left -= dt;
                }
                let now = *left <= 0.0;
                self.grass = (self.grass - dt * 0.03).max(0.0);
                self.build(dt * self.pace);
                if now {
                    self.attack();
                }
            }
            Phase::Attack => {
                let done = self.foe.as_mut().is_none_or(|f| f.update(&mut self.city, dt));
                center = self.foe.as_ref().and_then(Foe::funnel);
                if done {
                    self.foe = None;
                    self.phase = Phase::After(5.0);
                }
            }
            Phase::After(left) => {
                *left -= dt;
                if *left <= 0.0 {
                    if self.city.standing() < LOST {
                        self.phase = Phase::Wild(0.0);
                    } else {
                        // Whatever is nearly gone is not worth mending.
                        for b in &mut self.city.blocks {
                            b.ready = -1.0;
                        }
                        self.phase = Phase::Calm(self.wait());
                    }
                }
            }
            Phase::Wild(age) => {
                *age += dt;
                let age = *age;
                self.grass = (self.grass + dt / 16.0).min(1.0);
                for r in &mut self.city.rubble {
                    *r *= 1.0 - dt * 0.035;
                }
                // The last walls crumble one by one.
                if age > 8.0 && rng.random_bool((dt * 1.5).min(1.0)) {
                    let x = rng.random_range(0.0..w as f64);
                    let y = self.city.roof_at(x, false);
                    self.city.smash(x, y, 2.6, false, |rng, _, _| (Kind::Chunk, rng.random_range(-2.0..2.0), 0.0));
                }
                // What still stands at the end falls in before anyone moves in.
                if age > WILD - 9.0 && rng.random_bool((dt * 5.0).min(1.0)) {
                    let left: Vec<f64> = self.city.blocks.iter().filter(|b| b.tall() > 0).map(|b| b.x as f64 + b.w as f64 / 2.0).collect();
                    if !left.is_empty() {
                        let x = left[rng.random_range(0..left.len())];
                        let low = self.city.ground as f64 - 3.0;
                        self.city.smash(x, low, 10.0, false, |rng, _, _| (Kind::Chunk, rng.random_range(-3.0..3.0), 0.0));
                    }
                }
                if self.trees.len() < w / 8 && rng.random_bool((dt * 0.9).min(1.0)) {
                    let x = rng.random_range(0.0..w as f64);
                    if self.trees.iter().all(|t| (t.x - x).abs() > 5.0) {
                        self.trees.push(Tree { x, size: 0.05, full: rng.random_range(0.6..1.15), seed: rng.random_range(0..9999) });
                    }
                }
                if age > WILD {
                    self.settle_here();
                    self.phase = Phase::Calm(self.wait() + 60.0);
                }
            }
        }
        self.city.update(dt, center);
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
            Param::choice("often", "Disasters", OFTEN, self.often),
            Param::choice("which", "Which one", FOES, self.which),
            Param::choice("damage", "Damage", DAMAGE, self.damage),
            Param::toggle("army", "Army fights back", self.army),
            Param::slider("pace", "Building speed", 0.5, 4.0, 0.5, self.pace),
            Param::choice("tod", "Time of day", CYCLE_TIMES, self.tod),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        match id {
            "often" => self.often = (v as usize).min(OFTEN.len() - 1),
            "which" => {
                self.which = (v as usize).min(FOES.len() - 1);
                // Someone who picks one wants to see it, not wait for it.
                if let Phase::Calm(left) = &mut self.phase {
                    if self.which > 0 {
                        *left = left.min(4.0);
                    }
                }
            }
            "damage" => self.damage = (v as usize).min(DAMAGE.len() - 1),
            "army" => self.army = v >= 0.5,
            "pace" => self.pace = v.clamp(0.5, 4.0),
            "tod" => self.tod = (v as usize).min(CYCLE_TIMES.len() - 1),
            _ => {}
        }
    }
}

// ── Painting ────────────────────────────────────────────────────────

impl RebirthCityMode {
    fn paint(&self) -> Canvas {
        let (w, h, _) = self.dims;
        let ground = self.city.ground;
        // Storms bring their own weather.
        let storm = self.foe.as_ref().map_or(0.0, Foe::storm);
        let mut lt = light_at(cycle_phase(self.tod, self.day), storm);
        lt.pal.ambient = lt.pal.ambient.max(0.46);
        let mut sky = Layer::new(w, h);
        paint_day_sky(&mut sky, ground, &lt, 1.0 - 0.7 * storm);
        for y in ground..h as i32 {
            for x in 0..w as i32 {
                sky.set(x, y, lt.pal.lit((90, 92, 100)));
            }
        }
        let mut c = Canvas::from_layer(&sky);
        paint_night_stars(&mut c, ground * 3 / 4, self.city.time, ((lt.night - 0.35) / 0.65).max(0.0) * (1.0 - storm));
        paint_clouds(&mut c, &self.clouds, ground, &lt.pal);
        for x in 0..w as i32 {
            for (tall, wide, seed, far) in [(0.26, 0.022, 304, 0.68), (0.15, 0.04, 305, 0.45)] {
                let top = ground as f64 - (0.35 + 0.65 * vnoise1(x as f64 * wide, seed)) * tall * h as f64;
                for y in top as i32..ground {
                    c.set(x, y, mix(lt.pal.lit((82, 116, 96)), lt.pal.sky_hor, far));
                }
            }
        }
        for back in [true, false] {
            for b in self.city.blocks.iter().filter(|b| b.back == back) {
                self.paint_block(&mut c, b, &lt);
            }
        }
        self.paint_street(&mut c, &lt);
        self.paint_lamps(&mut c, &lt);
        for t in &self.trees {
            paint_tree(&mut c, t.x, self.city.ground as f64, t.size * self.city.unit, t.seed, self.city.time, &lt);
        }
        if let Some(f) = &self.foe {
            f.paint(&mut c, &self.city, &lt);
        }
        self.paint_traffic(&mut c, &lt);
        self.paint_bits(&mut c, &lt);
        if self.city.water > 0.2 {
            self.paint_flood(&mut c, &lt);
        }
        for &(x, y, r, a, col) in &self.city.glows {
            for py in (y - r) as i32..=(y + r) as i32 {
                for px in (x - r) as i32..=(x + r) as i32 {
                    let d = (px as f64 - x).hypot(py as f64 - y) / r;
                    c.glow(px, py, col, a.min(0.8) * 0.55 * (1.0 - d).max(0.0).powi(2));
                }
            }
        }
        if self.city.shake > 0.0 {
            let by = |f: f64| ((self.city.time * f).sin() * self.city.shake.min(1.0) * 1.6).round() as i32;
            let (dx, dy) = (by(47.0), by(38.0));
            if (dx, dy) != (0, 0) {
                let old = c.pix.clone();
                for y in 0..h as i32 {
                    for x in 0..w as i32 {
                        let (ox, oy) = ((x + dx).clamp(0, w as i32 - 1), (y + dy).clamp(0, h as i32 - 1));
                        c.pix[y as usize * w + x as usize] = old[oy as usize * w + ox as usize];
                    }
                }
            }
        }
        c
    }

    fn paint_block(&self, c: &mut Canvas, b: &Block, lt: &Light) {
        if b.plan.is_empty() {
            return;
        }
        let ground = self.city.ground;
        let far = if b.back { 0.30 } else { 0.0 };
        let lamps = smoothstep(0.25, 0.75, lt.night);
        // Nobody is home while the ruins stand empty.
        let lived_in = !matches!(self.phase, Phase::Wild(_));
        let tone = |p: Rgb| mix(lt.pal.lit(p), lt.pal.haze, far);
        for y in 0..b.h {
            for x in 0..b.w {
                let i = b.at(x, y);
                let (px, py) = (b.x + x, ground - 1 - y);
                if !b.has[i] {
                    continue;
                }
                // Ragged edges where something was torn off.
                let torn = (y + 1 < b.h && b.plan[i + b.w as usize].is_some() && !b.has[i + b.w as usize]) && !b.working;
                let ivy = self.grass * hash(px, y, 306);
                let col = match b.plan[i] {
                    Some(Part::Wall(p)) => tone(p),
                    Some(Part::Lamp(p)) => {
                        let on = lived_in && lamps > 0.0;
                        if on { mix(tone(scale(p, 0.7)), p, lamps * 0.9) } else { tone(scale(p, 0.7)) }
                    }
                    Some(Part::Window(n)) => {
                        let glass = mix(tone((84, 108, 136)), lt.pal.sky_mid, 0.28);
                        if lived_in && n < 0.62 { mix(glass, scale((255, 212, 132), 1.0 - far * 0.45), lamps) } else { scale(glass, 1.0 - 0.25 * lamps) }
                    }
                    None => continue,
                };
                let col = if torn { scale(col, 0.62) } else { col };
                c.set(px, py, if ivy > 0.55 { mix(col, tone((70, 122, 62)), 0.75) } else { col });
            }
        }
        if b.working && !b.back && !b.clearing {
            // Scaffolding round the floor they are on, and a crane.
            let row = (0..b.h).find(|&y| (0..b.w).any(|x| b.plan[b.at(x, y)].is_some() && !b.has[b.at(x, y)])).unwrap_or(b.h);
            let pole = lt.pal.lit((206, 168, 96));
            for y in (row - 4).max(0)..(row + 3).min(b.h) {
                for x in [-1, b.w / 2, b.w] {
                    c.blend(b.x + x, ground - 1 - y, pole, 0.8);
                }
                if y % 3 == 0 {
                    for x in -1..=b.w {
                        c.blend(b.x + x, ground - 1 - y, pole, 0.55);
                    }
                }
            }
            if b.stage == 2 {
                let mast = b.x + b.w + 1;
                let top = ground - 1 - b.h - 3;
                let paint = lt.pal.lit((240, 184, 56));
                for y in top..ground {
                    c.set(mast, y, if y % 2 == 0 { paint } else { scale(paint, 0.7) });
                }
                for x in b.x - 1..=mast + 5 {
                    c.set(x, top, if x % 2 == 0 { paint } else { scale(paint, 0.7) });
                }
                c.set(mast + 5, top + 1, lt.pal.lit((90, 90, 98)));
                // The load rides out along the arm and down.
                let t = self.city.time * 0.35 + b.seed as f64;
                let hook = b.x + (b.w as f64 * (0.5 + 0.45 * t.sin())) as i32;
                let low = top + 2 + ((ground - 1 - row - top - 3).max(0) as f64 * (0.5 + 0.5 * (t * 1.7).cos())) as i32;
                for y in top + 1..low {
                    c.blend(hook, y, lt.pal.lit((70, 70, 78)), 0.8);
                }
                for x in -1..=1 {
                    c.set(hook + x, low, lt.pal.lit((172, 120, 78)));
                }
            }
        }
    }

    fn paint_street(&self, c: &mut Canvas, lt: &Light) {
        let (w, h) = (c.w as i32, c.h as i32);
        let ground = self.city.ground;
        for x in 0..w {
            // Rubble, and grass over it.
            let high = self.city.rubble[x as usize];
            for y in 0..high.round() as i32 {
                let tones: [Rgb; 4] = [(142, 128, 118), (112, 102, 100), (164, 126, 104), (92, 86, 90)];
                c.set(x, ground - 1 - y, lt.pal.lit(tones[(hash(x, y, 307) * 4.0) as usize % 4]));
            }
            if self.grass > 0.05 {
                let blade = self.grass * (1.0 + 3.0 * hash(x, 0, 308));
                let base = ground - high.round() as i32;
                for y in 0..blade.round() as i32 {
                    c.set(x, base - 1 - y, lt.pal.lit(mix((74, 128, 58), (122, 168, 74), hash(x, y, 309))));
                }
                if self.grass > 0.7 && hash(x, 1, 310) > 0.93 {
                    c.set(x, base - 1 - blade.round() as i32, lt.pal.lit([(240, 208, 84), (226, 120, 160), (238, 238, 240)][(hash(x, 2, 310) * 3.0) as usize % 3]));
                }
            }
            for y in ground..h {
                let row = y - ground;
                let mut col: Rgb = if row < 2 { (156, 152, 148) } else { (66, 68, 78) };
                if row == 2 {
                    col = (112, 110, 110);
                }
                if row >= 3 && (h - 1 - ground - 3).max(1) / 2 + 3 == row && x.rem_euclid(9) < 5 {
                    col = (206, 196, 150);
                }
                // An empty road cracks and greens over.
                let wild = self.grass * hash(x / 2, y, 311);
                if wild > 0.35 {
                    col = mix(col, (84, 122, 62), 0.8);
                }
                c.set(x, y, lt.pal.lit(scale(col, 0.97 + 0.06 * hash(x, y, 312))));
            }
        }
    }

    /// Lamp posts along the pavement. They go out with the city.
    fn paint_lamps(&self, c: &mut Canvas, lt: &Light) {
        let ground = self.city.ground;
        if self.grass > 0.4 || c.h as i32 - ground < 7 {
            return;
        }
        for i in 0..=c.w as i32 / 24 {
            let x = i * 24 + 10;
            for y in 1..9 {
                c.set(x, ground + 1 - y, lt.pal.lit((70, 74, 86)));
            }
            c.set(x + 1, ground - 8, lt.pal.lit((70, 74, 86)));
            c.set(x + 1, ground - 7, mix(lt.pal.lit((190, 190, 180)), (255, 236, 176), lt.night));
            if lt.night > 0.3 {
                for y in ground - 11..c.h as i32 {
                    for px in x - 14..=x + 16 {
                        let (dx, dy) = ((px - x - 1) as f64, (y - ground + 7) as f64);
                        // A small halo, and a wide pool on the ground.
                        let halo = 0.45 * (1.0 - dx.hypot(dy) / 5.0).max(0.0);
                        let pool = if y >= ground { 0.30 * (1.0 - dx.abs() / 15.0).max(0.0) * (1.0 - (y - ground) as f64 / 14.0) } else { 0.0 };
                        c.glow(px, y, (255, 208, 130), (halo + pool) * lt.night);
                    }
                }
            }
        }
    }

    fn paint_traffic(&self, c: &mut Canvas, lt: &Light) {
        let ground = self.city.ground;
        if c.h as i32 - ground < 7 {
            return;
        }
        for &(x, v) in &self.runners {
            let (x, hop) = (x as i32, i32::from((x * 1.3).sin() > 0.0 && v != 0.0));
            c.set(x, ground - 1 - hop, lt.pal.lit((236, 190, 156)));
            c.set(x, ground - hop, lt.pal.lit([(206, 72, 72), (72, 112, 196), (232, 196, 84)][(v.abs() * 7.0) as usize % 3]));
        }
        for lane in [1, 0] {
            let y = if lane == 1 { ground + 4 } else { c.h as i32 - 2 };
            for car in self.cars.iter().filter(|k| k.lane == lane) {
                let x = car.x.round() as i32;
                let dir = if lane == 0 { 1 } else { -1 };
                for dx in -3..=3 {
                    c.set(x + dx, y - 1, lt.pal.lit(car.color));
                    if (-1..=1).contains(&dx) {
                        c.set(x + dx - dir, y - 2, lt.pal.lit(if dx == 0 { car.color } else { (140, 176, 200) }));
                    }
                }
                for dx in [-2, 2] {
                    c.set(x + dx, y, lt.pal.lit((26, 26, 32)));
                }
                c.set(x - dir * 3, y - 1, mix(lt.pal.lit((150, 40, 40)), (255, 60, 50), lt.night));
                if lt.night > 0.4 {
                    for i in 1..9 {
                        c.glow(x + dir * (3 + i), y - 1, (255, 236, 180), 0.45 * lt.night * (1.0 - i as f64 / 9.0));
                        c.glow(x + dir * (3 + i), y, (255, 236, 180), 0.35 * lt.night * (1.0 - i as f64 / 9.0));
                    }
                }
            }
        }
    }

    fn paint_bits(&self, c: &mut Canvas, lt: &Light) {
        for b in self.city.bits.iter().filter(|b| b.kind == Kind::Smoke) {
            let q = b.age / b.life;
            c.disk(b.x, b.y, 0.9 + 2.6 * q, lt.pal.lit(b.color), 0.42 * (1.0 - q) * (q * 9.0).min(1.0));
        }
        for b in &self.city.bits {
            let q = b.age / b.life;
            match b.kind {
                Kind::Smoke => {}
                Kind::Flame => {
                    let col = if q < 0.3 { mix((255, 244, 190), (255, 190, 70), q / 0.3) } else { mix((255, 190, 70), (190, 40, 20), (q - 0.3) / 0.7) };
                    c.disk(b.x, b.y, 1.3 * (1.0 - q * 0.7), col, 0.9 * (1.0 - q * q));
                }
                Kind::Spark => c.put(b.x, b.y, mix(b.color, (220, 70, 30), q), 1.0 - q),
                Kind::Lifted(..) => c.put(b.x, b.y, mix(lt.pal.lit(b.color), (190, 255, 210), 0.45), 1.0),
                Kind::Water => c.put(b.x, b.y, mix(lt.pal.lit((150, 190, 220)), lt.pal.foam, 0.5), 0.85),
                _ => c.put(b.x, b.y, lt.pal.lit(b.color), 1.0),
            }
        }
    }

    fn paint_flood(&self, c: &mut Canvas, lt: &Light) {
        let t = self.city.time;
        for x in 0..c.w as i32 {
            let xf = x as f64;
            let top = self.city.ground as f64 - self.city.water - 0.8 * (xf * 0.16 - t * 2.6).sin() - 0.5 * (xf * 0.37 + t * 1.7).sin();
            for y in top.round() as i32..c.h as i32 {
                let deep = (y as f64 - top) / 16.0;
                let col = if y == top.round() as i32 { lt.pal.foam } else { add(lt.pal.lit(mix((92, 140, 152), (40, 78, 104), deep)), (30, 40, 44), 0.3 * vnoise1(xf * 0.2 + t * 2.0 + y as f64 * 1.7, 313)) };
                c.blend(x, y, col, 0.80);
            }
        }
    }
}

fn paint_tree(c: &mut Canvas, x: f64, ground: f64, size: f64, seed: i32, t: f64, lt: &Light) {
    let tall = 15.0 * size;
    let sway = (t * 0.9 + seed as f64).sin() * 0.5 * size;
    for i in 0..(tall * 0.6) as i32 {
        c.put(x, ground - 1.0 - i as f64, lt.pal.lit((104, 78, 58)), 1.0);
        if size > 0.8 {
            c.put(x + 1.0, ground - 1.0 - i as f64, lt.pal.lit((82, 60, 48)), 1.0);
        }
    }
    let leaf: Rgb = [(72, 132, 62), (92, 148, 66), (60, 116, 72)][seed as usize % 3];
    for (dx, dy, r, k) in [(0.0, 0.50, 0.30, 0.78), (-0.24, 0.62, 0.24, 0.92), (0.24, 0.64, 0.24, 0.86), (0.0, 0.80, 0.27, 1.06), (-0.10, 0.88, 0.14, 1.22)] {
        c.disk(x + dx * tall + sway * dy, ground - dy * tall, (r * tall).max(0.6), lt.pal.lit(scale(leaf, k)), 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &mut RebirthCityMode, secs: f64) {
        for _ in 0..(secs / 0.05) as usize {
            m.update(0.05, 145, 40, 0.0);
        }
    }

    #[test]
    fn a_city_grows_to_its_full_plan() {
        let mut m = RebirthCityMode::new(1.0, ColorProvider::natural(1.0));
        m.set_param("often", 0.0);
        run(&mut m, 320.0);
        assert_eq!(m.city.standing(), 1.0);
        assert!(m.city.blocks.iter().filter(|b| b.stage == 2).count() >= 6);
    }

    #[test]
    fn ruins_are_gone_before_settlers_come() {
        for _ in 0..8 {
            let mut m = RebirthCityMode::new(1.0, ColorProvider::natural(1.0));
            m.set_param("often", 0.0);
            run(&mut m, 200.0);
            m.phase = Phase::Wild(0.0);
            run(&mut m, WILD - 0.5);
            assert!(m.cleared());
        }
    }

    #[test]
    fn nothing_is_left_hanging() {
        let mut m = RebirthCityMode::new(1.0, ColorProvider::natural(1.0));
        m.set_param("often", 0.0);
        run(&mut m, 200.0);
        for x in (10..140).step_by(12) {
            m.city.blast(x as f64, 50.0, 6.0, false);
        }
        for b in &mut m.city.blocks {
            assert!(b.collapse().is_empty());
        }
    }

    #[test]
    fn every_foe_ends_and_the_city_comes_back() {
        for kind in 1..FOES.len() {
            for damage in [0.0, 2.0] {
                let mut m = RebirthCityMode::new(1.0, ColorProvider::natural(1.0));
                m.set_param("often", 0.0);
                m.set_param("damage", damage);
                run(&mut m, 230.0);
                m.which = kind;
                m.attack();
                let mut secs = 0.0;
                while matches!(m.phase, Phase::Attack) {
                    run(&mut m, 0.5);
                    secs += 0.5;
                    assert!(secs < 90.0, "{} never leaves", FOES[kind]);
                }
                let left = m.city.standing();
                run(&mut m, 5.5);
                let lost = matches!(m.phase, Phase::Wild(_));
                run(&mut m, 420.0);
                println!("{:<11} damage {damage}: {secs:>4} s, {:>3.0}% left, given up: {lost}, later {:.0}%", FOES[kind], left * 100.0, m.city.standing() * 100.0);
                assert!(m.city.standing() > 0.95);
            }
        }
    }
}
