// ===== src/modes/coral_reef.rs =====
//
// A coral reef seen from the side, deep enough that the water fills the
// whole window.
//
// The picture is painted in five layers, back to front (see `Depth`): the
// blue water with the shipwreck, the rocks, the plants, the fish, and a
// strip of sand in front. Everything knows its own layer.
//
// Fish swim in schools: each one keeps near its school's wandering target,
// matches its neighbours, and bolts from the shark. Plants grow slowly and
// are replaced one at a time. They stand on the sand, apart from a few
// small ones on the rocks, and never cover the eel's hole.
//
// Bigger things are events (see `EVENTS`). Each rests for a random time
// after it has been, only a couple run at once, and only one of them can be
// big. In the shark's event it chases one fish, which always gets away.
//
// Everything goes through `Sea::tint`, which darkens it with depth and
// fades far things into the water. Very large windows draw the same world
// with bigger pixels.
//
// Settings: time of day, number of fish, events at once, submarine.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, cycle_phase, hash, light_at, mix, scale, smoothstep, vnoise1, vnoise2, Canvas, Layer, Light, Rgb, CYCLE_TIMES};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

/// Seconds for a whole day and night.
const DAY_SECS: f64 = 160.0;

// ── Sprites (facing right) ──────────────────────────────────────────

const SHARK: &[&str] = &[
    "...........ss.............",
    "..........sss.............",
    "s........ssss.............",
    "ss....ssssssssssssss......",
    "sss.ssssssssssssssssssss..",
    ".sssssssssssssssgsssseskss",
    "ss.dddddddddddddgdddddddd.",
    "s....wwwwwwwwwwwwwwwwkk...",
    ".......ss..wwwwwwwww......",
    "............sss...........",
    ".............ss...........",
];
const TURTLE: &[&str] = &[
    ".....ssss.......",
    "...sSssSsss.....",
    "..ssSsssSsss.hh.",
    ".sSssSssSssshheh",
    ".ssssssssssshhhh",
    "..yyyyyyyyy..h..",
];
const SUB: &[&str] = &[
    "........yo.........",
    "........y..........",
    "......yyyyy........",
    "...yyyyyyyyyyyyy...",
    "..yyyygggyygggyyy..",
    "oyyyygbwbggbwbgyyl.",
    "oyyyygbbbggbbbgyyl.",
    "..YYYYgggYYgggYYY..",
    "...YYYYYYYYYYYYY...",
    "....oo.......oo....",
];
const PARROT: &[&str] = &["...ppp...", "t.aaaaaa.", "ttabababk", "t.aaaaaao", "...ppp..."];
const CRAB: &[&str] = &["r.......r", "rr.k.k.rr", ".rrrrrrr.", "..rRRRr.."];
const SEAHORSE: &[&str] = &["..oo...", ".oookoo", ".ooo...", "yyoo...", "yyooo..", ".yooy..", "..oy...", "...oo..", "....oo.", "...oo.."];
const BOOT: &[&str] = &["bbb..", "bBb..", "bBb..", "bBbbb", "kkkkk"];

/// Body, back and tail of the small schooling fish.
const SCHOOLS: [(Rgb, Rgb, Rgb); 4] = [
    ((56, 130, 246), (30, 70, 190), (255, 220, 60)),
    ((255, 206, 64), (240, 160, 40), (255, 244, 190)),
    ((255, 112, 92), (214, 64, 84), (255, 210, 190)),
    ((120, 232, 214), (50, 160, 180), (220, 255, 246)),
];

fn sprite(c: &mut Canvas, rows: &[&str], x: f64, y: f64, right: bool, wag: &dyn Fn(f64) -> f64, col: &dyn Fn(u8) -> Option<Rgb>) {
    let w = rows[0].len() as i32;
    let left = (x - w as f64 / 2.0).round() as i32;
    let top = (y - rows.len() as f64 / 2.0).round() as i32;
    for (j, row) in rows.iter().enumerate() {
        for (i, ch) in row.bytes().enumerate() {
            if let Some(p) = col(ch) {
                // `wag` moves the tail end more than the head.
                let up = wag(1.0 - i as f64 / w as f64).round() as i32;
                let i = i as i32;
                c.set(left + if right { i } else { w - 1 - i }, top + j as i32 + up, p);
            }
        }
    }
}

fn line(c: &mut Canvas, a: (f64, f64), b: (f64, f64), col: Rgb) {
    let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as i32;
    for i in 0..=n {
        let f = i as f64 / n as f64;
        c.put(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, col, 1.0);
    }
}

// ── What lives here ─────────────────────────────────────────────────

struct Fish {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    school: usize,
    right: bool,
    seed: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Growth {
    Branch,
    Brain,
    Fan,
    Tubes,
    Table,
    Anemone,
    Kelp,
    Grass,
}

struct Coral {
    kind: Growth,
    x: f64,
    y: f64,
    size: f64,
    col: Rgb,
    age: f64,
    life: f64,
    seed: i32,
    /// Stands on a rock rather than the sand.
    rock: bool,
}

const GROW_SECS: f64 = 110.0;

impl Growth {
    /// Half its width and its height when fully grown, at size 1.
    fn reach(self) -> (f64, f64) {
        match self {
            Growth::Branch => (10.0, 15.0),
            Growth::Brain => (5.5, 5.0),
            Growth::Fan => (10.0, 13.0),
            Growth::Tubes => (6.0, 13.0),
            Growth::Table => (8.0, 9.0),
            Growth::Anemone => (8.0, 13.0),
            Growth::Kelp => (6.0, 28.0),
            Growth::Grass => (12.0, 14.0),
        }
    }
}

impl Coral {
    fn grown(&self) -> f64 {
        smoothstep(-0.25, 1.0, self.age / GROW_SECS) * smoothstep(0.0, 10.0, self.life - self.age) * self.size
    }
}

/// The layers of the picture, back to front.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Depth {
    Back,
    Rocks,
    Plants,
    Fish,
    Floor,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Shark,
    Whale,
    Sub,
    Turtle,
    Manta,
    Jellies,
    Eel,
    Hook,
}

/// Every event with its shortest and longest rest in seconds.
const EVENTS: [(Kind, f64, f64); 8] = [
    (Kind::Shark, 35.0, 80.0),
    (Kind::Whale, 60.0, 120.0),
    (Kind::Sub, 50.0, 100.0),
    (Kind::Turtle, 30.0, 70.0),
    (Kind::Manta, 35.0, 80.0),
    (Kind::Jellies, 25.0, 50.0),
    (Kind::Eel, 20.0, 50.0),
    (Kind::Hook, 150.0, 300.0),
];

impl Kind {
    /// Only one big one is allowed at a time.
    fn big(self) -> bool {
        matches!(self, Kind::Shark | Kind::Whale | Kind::Sub)
    }

    fn depth(self) -> Depth {
        match self {
            Kind::Whale => Depth::Back,
            Kind::Eel => Depth::Rocks,
            _ => Depth::Fish,
        }
    }
}

struct Event {
    kind: Kind,
    t: f64,
    secs: f64,
    right: bool,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
}

/// The fish the shark is after, and the points it still has to race
/// through. The last one is its hiding place.
struct Chase {
    prey: usize,
    path: Vec<(f64, f64)>,
    /// Seconds since it got away.
    hid: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Trick {
    Steal,
    Knot,
    Boot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Lower,
    Wait,
    Trick,
    Reel,
}

/// A fishing hook from a boat we never see. The fish always win.
const HOOK: [(Step, f64); 4] = [(Step::Lower, 3.5), (Step::Wait, 4.0), (Step::Trick, 7.0), (Step::Reel, 3.5)];
/// The submarine: come in, look round, go to the chest, take a gem, leave.
const SUB_SECS: [f64; 5] = [14.0, 9.0, 7.0, 8.0, 8.0];

/// Which part of a story it is `t` seconds in, and how far through (0..1).
fn story(secs: impl Iterator<Item = f64>, mut t: f64) -> (usize, f64) {
    let mut last = 0;
    for (i, s) in secs.enumerate() {
        if t < s {
            return (i, t / s);
        }
        t -= s;
        last = i;
    }
    (last, 1.0)
}

fn sub_part(t: f64) -> (usize, f64) {
    story(SUB_SECS.into_iter(), t)
}

fn hook_part(t: f64) -> (Step, f64) {
    let (i, q) = story(HOOK.iter().map(|h| h.1), t);
    (HOOK[i].0, q)
}

struct Bubble {
    x: f64,
    y: f64,
    r: f64,
    seed: f64,
}

struct Scene {
    cols: u16,
    rows: u16,
    k: usize,
    w: usize,
    h: usize,
    /// Top of the sand in each column, and of the rock standing on it.
    sand: Vec<f64>,
    rock: Vec<f64>,
    /// Top of the strip of sand in front of everything.
    front: Vec<f64>,
    /// The back and rock layers, and the front sand.
    land: Layer,
    floor: Layer,
    /// How far away each land pixel is, 0 near to 1 far.
    far: Vec<f64>,
    chest: f64,
    cave: (f64, f64),
    perch: (f64, f64),
    clam: (f64, f64),
    /// Boxes (left, top, right, bottom) that plants must keep out of.
    clear: Vec<(f64, f64, f64, f64)>,
}

impl Scene {
    /// Rock standing well clear of the sand.
    fn on_rock(&self, x: f64) -> bool {
        self.sand_at(x) - self.rock_at(x) > self.h as f64 * 0.09
    }

    fn at(line: &[f64], x: f64) -> f64 {
        line[(x.max(0.0) as usize).min(line.len() - 1)]
    }

    fn sand_at(&self, x: f64) -> f64 {
        Self::at(&self.sand, x)
    }

    fn rock_at(&self, x: f64) -> f64 {
        Self::at(&self.rock, x)
    }

    /// Whether a plant of this size leaves the clear boxes alone.
    fn fits(&self, x: f64, y: f64, (half, high): (f64, f64)) -> bool {
        self.clear.iter().all(|b| x + half < b.0 || x - half > b.2 || y < b.1 || y - high > b.3)
    }
}

/// The colour of the water and how it changes things seen through it.
struct Sea {
    top: Rgb,
    deep: Rgb,
    light: f64,
    h: f64,
}

impl Sea {
    fn water(&self, y: f64) -> Rgb {
        mix(self.top, self.deep, (y / self.h).clamp(0.0, 1.0).powf(0.8))
    }

    /// `far`: 0 is close to us, 1 is lost in the blue.
    fn tint(&self, p: Rgb, y: f64, far: f64) -> Rgb {
        let d = (y / self.h).clamp(0.0, 1.0);
        let lit = scale(p, self.light * (1.06 - 0.24 * d));
        mix(lit, self.water(y), (0.08 + 0.10 * d + far * 0.72).min(0.94))
    }
}

pub struct CoralReefMode {
    speed: f64,
    time: f64,
    day: f64,
    lt: Light,
    scene: Option<Scene>,
    fish: Vec<Fish>,
    corals: Vec<Coral>,
    bubbles: Vec<Bubble>,
    events: Vec<Event>,
    /// Seconds each event still rests, in the order of `EVENTS`.
    rest: [f64; EVENTS.len()],
    /// Seconds until anything new may start.
    gap: f64,
    chase: Option<Chase>,
    trick: Trick,

    // User settings (see `params`)
    tod: usize,
    count: usize,
    at_once: usize,
    sub: bool,
}

impl CoralReefMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            day: 0.12,
            lt: light_at(0.12, 0.0),
            scene: None,
            fish: Vec::new(),
            corals: Vec::new(),
            bubbles: Vec::new(),
            events: Vec::new(),
            // The first ones come sooner, but in a random order.
            rest: EVENTS.map(|(_, _, long)| rand::rng().random_range(0.05..0.7) * long),
            gap: 5.0,
            chase: None,
            trick: Trick::Steal,
            tod: 0,
            count: 40,
            at_once: 2,
            sub: true,
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let mut rng = rand::rng();
        let (pw, ph) = (cols as usize, rows as usize * 2);
        let k = if ph >= 130 && pw >= 130 { 2 } else { 1 };
        let s = make_scene(cols, rows, k, pw.div_ceil(k), ph.div_ceil(k));
        let (w, h) = (s.w as f64, s.h as f64);
        self.corals.clear();
        // The seahorse's seaweed comes first and never dies.
        if w >= 60.0 && h >= 40.0 {
            let x = w * 0.29;
            self.corals.push(Coral { kind: Growth::Kelp, x, y: s.sand_at(x) + 1.0, size: plant_scale(&s), col: (112, 176, 84), age: GROW_SECS, life: 1e12, seed: 1, rock: false });
        }
        let mut old = |mut c: Coral, rng: &mut ThreadRng| {
            c.age = rng.random_range(0.35..1.6) * GROW_SECS;
            self.corals.push(c);
        };
        // Only a few small plants on the rocks, where they are flat enough.
        let mut spots: Vec<f64> = Vec::new();
        for _ in 0..80 {
            let x = rng.random_range(0.0..w);
            let flat = (s.rock_at(x - 4.0) - s.rock_at(x + 4.0)).abs() < 5.0;
            let apart = spots.iter().all(|o| (o - x).abs() > 14.0);
            if spots.len() < (s.w / 45).clamp(1, 5) && s.on_rock(x) && flat && apart {
                if let Some(c) = new_coral(&mut rng, &s, x, true) {
                    spots.push(x);
                    old(c, &mut rng);
                }
            }
        }
        // The rest stand along the sand.
        let mut x = rng.random_range(1.0..5.0);
        while x < w - 1.0 {
            if let Some(c) = new_coral(&mut rng, &s, x, false) {
                old(c, &mut rng);
            }
            x += rng.random_range(5.0..10.0);
        }
        self.fish.clear();
        self.bubbles.clear();
        self.events.clear();
        self.chase = None;
        self.scene = Some(s);
        self.stock();
    }

    /// Match the number of fish to the setting.
    fn stock(&mut self) {
        let Some(s) = &self.scene else { return };
        let mut rng = rand::rng();
        // Small windows hold fewer.
        let room = ((s.w * s.h) as f64 / 11_600.0).clamp(0.12, 1.6);
        let want = (self.count as f64 * room).round() as usize;
        self.fish.truncate(want);
        if self.chase.as_ref().is_some_and(|c| c.prey >= want) {
            self.chase = None;
        }
        while self.fish.len() < want {
            let school = self.fish.len() * SCHOOLS.len() / want.max(1);
            self.fish.push(Fish {
                x: rng.random_range(0.0..s.w as f64),
                y: rng.random_range(3.0..(s.h as f64 * 0.8).max(4.0)),
                vx: rng.random_range(-6.0..6.0),
                vy: 0.0,
                school: school.min(SCHOOLS.len() - 1),
                right: true,
                seed: rng.random_range(0.0..TAU),
            });
        }
    }

    // ── Where things are ──

    fn event(&self, kind: Kind) -> Option<&Event> {
        self.events.iter().find(|e| e.kind == kind)
    }

    /// The water all moves together, so everything soft bends with it.
    /// `lag` is how far up the plant: the top follows the bottom.
    fn current(&self, x: f64, lag: f64) -> f64 {
        (self.time * 1.1 - x * 0.07 - lag).sin() * 0.75 + (self.time * 0.43 - x * 0.025).sin() * 0.5
    }

    /// The hook on its line.
    fn hook(&self, s: &Scene, e: &Event) -> (f64, f64) {
        let (step, q) = hook_part(e.t);
        let out = match step {
            Step::Lower => smoothstep(0.0, 1.0, q),
            Step::Wait | Step::Trick => 1.0,
            // A knotted line gets stuck and jerks before it comes up.
            Step::Reel if self.trick == Trick::Knot => 1.0 - smoothstep(0.5, 1.0, q) - 0.06 * ((q * 40.0).sin().max(0.0)) * f64::from(q < 0.5),
            Step::Reel => 1.0 - smoothstep(0.0, 1.0, q),
        };
        (e.x + (self.time * 0.8).sin() * 1.5 * out, -12.0 + (s.h as f64 * 0.42 + 12.0) * out)
    }

    /// The fish that plays the trick: where, facing right, and carrying
    /// anything.
    fn trickster(&self, s: &Scene, e: &Event) -> Option<(f64, f64, bool)> {
        let (step, q) = hook_part(e.t);
        let (hx, hy) = self.hook(s, e);
        if step != Step::Trick {
            return None;
        }
        let edge = s.w as f64 + 8.0;
        let come = |q: f64| (edge + (hx + 5.0 - edge) * smoothstep(0.0, 1.0, q), hy + 6.0 * (1.0 - q) + (q * 9.0).sin(), false);
        Some(match self.trick {
            Trick::Knot if q < 0.3 => come(q / 0.3),
            Trick::Knot if q < 0.78 => {
                // Round and round the line.
                let a = (q - 0.3) / 0.48 * TAU * 3.0;
                (hx + a.cos() * 5.0, hy - 6.0 + a.sin() * 3.0 + 6.0 * (1.0 - smoothstep(0.3, 0.36, q)), a.sin() < 0.0)
            }
            Trick::Knot => (hx + 5.0 + (edge - hx) * ((q - 0.78) / 0.22), hy - 6.0, true),
            _ if q < 0.45 => come(q / 0.45),
            _ if q < 0.6 => (hx + 5.0 + (self.time * 14.0).sin() * 0.6, hy, false),
            _ => (hx + 5.0 + (edge - hx) * ((q - 0.6) / 0.4).powi(2), hy + 4.0 * (q - 0.6), true),
        })
    }

    /// The submarine's place and which way it faces.
    fn sub_spot(&self, s: &Scene) -> Option<(f64, f64, bool)> {
        let (step, q) = sub_part(self.event(Kind::Sub)?.t);
        let (w, h) = (s.w as f64, s.h as f64);
        let at_chest = (s.chest, s.sand_at(s.chest) - 16.0);
        let stops = [(w + 14.0, h * 0.30), (w * 0.72, h * 0.34), (w * 0.24, h * 0.34), at_chest, at_chest, (w + 16.0, h * 0.25)];
        let (a, b) = (stops[step], stops[step + 1]);
        let k = smoothstep(0.0, 1.0, q);
        let bob = (self.time * 1.1).sin() * 0.8;
        Some((a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k + bob, step == 3 || b.0 > a.0))
    }

    /// Where a swimming visitor is.
    fn spot(&self, s: &Scene, e: &Event) -> (f64, f64) {
        if e.kind == Kind::Shark {
            return (e.x, e.y);
        }
        let half = swim(e.kind).0;
        let along = -half + (s.w as f64 + 2.0 * half) * e.t / e.secs;
        (if e.right { along } else { s.w as f64 - along }, e.y + (e.t * 0.7).sin() * 2.5)
    }

    // ── Updating ──

    fn update_fish(&mut self, s: &Scene, dt: f64) {
        let (w, h) = (s.w as f64, s.h as f64);
        let mut scares: Vec<(f64, f64, f64)> = Vec::new();
        if let Some(e) = self.event(Kind::Shark) {
            scares.push((e.x, e.y, 24.0));
        }
        if let Some((x, y, _)) = self.sub_spot(s) {
            scares.push((x, y, 15.0));
        }
        let t = self.time;
        let target = |i: usize| {
            let f = i as f64;
            (
                w * (0.5 + 0.52 * (t * (0.09 + 0.017 * f) + f * 1.9).sin()),
                h * (0.46 + 0.36 * (t * (0.13 + 0.02 * f) + f * 2.6).sin()),
            )
        };
        let old: Vec<(f64, f64, f64, f64, usize)> = self.fish.iter().map(|f| (f.x, f.y, f.vx, f.vy, f.school)).collect();
        let run = self.chase.as_ref().map(|c| (c.prey, c.path.first().copied()));
        let shark = self.events.iter().find(|e| e.kind == Kind::Shark).map(|e| (e.x, e.y, e.t));
        for (i, f) in self.fish.iter_mut().enumerate() {
            if let (Some((prey, next)), Some(sh)) = (run, shark) {
                if prey == i && sh.2 > 1.5 {
                    flee(f, next, sh, t, dt);
                    f.y = f.y.clamp(2.0, (h * 0.9).max(2.0));
                    continue;
                }
            }
            let goal = target(f.school);
            let (dx, dy) = (goal.0 - f.x, goal.1 - f.y);
            let d = dx.hypot(dy).max(1.0);
            let pull = (d / 14.0).min(1.0) * 11.0;
            let (mut ax, mut ay) = (dx / d * pull, dy / d * pull * 0.8);
            let (mut n, mut mx, mut my) = (0.0, 0.0, 0.0);
            for (j, o) in old.iter().enumerate() {
                if i == j {
                    continue;
                }
                let (ox, oy) = (f.x - o.0, (f.y - o.1) * 1.4);
                let r = ox.hypot(oy);
                if r < 5.5 {
                    let push = (5.5 - r) * 7.0 / r.max(0.4);
                    ax += ox * push;
                    ay += oy * push;
                }
                if o.4 == f.school && r < 14.0 {
                    n += 1.0;
                    mx += o.2;
                    my += o.3;
                }
            }
            if n > 0.0 {
                ax += (mx / n - f.vx) * 1.4;
                ay += (my / n - f.vy) * 1.4;
            }
            let mut top = 11.0;
            for &(x, y, reach) in &scares {
                let (ox, oy) = (f.x - x, f.y - y);
                let r = ox.hypot(oy).max(0.5);
                if r < reach {
                    let k = (1.0 - r / reach) * 150.0;
                    ax += ox / r * k;
                    ay += oy / r * k;
                    top = 30.0;
                }
            }
            ay += (f.seed + t * 1.7).sin() * 3.0;
            // They swim in front of the rocks, so only the sand is in the way.
            let floor = s.sand_at(f.x) - 3.0;
            if f.y > floor {
                ay -= (f.y - floor) * 14.0;
            }
            if f.y < 4.0 {
                ay += (4.0 - f.y) * 14.0;
            }
            f.vx += ax * dt;
            f.vy += ay * dt;
            let v = f.vx.hypot(f.vy).max(0.01);
            // A burst fades away again instead of stopping dead.
            let keep = if v > top { top + (v - top) * (1.0 - 3.0 * dt).max(0.0) } else { v.max(3.0) };
            f.vx *= keep / v;
            f.vy *= keep / v;
            f.vy *= 1.0 - 0.8 * dt;
            f.x = (f.x + f.vx * dt).clamp(-12.0, w + 12.0);
            f.y = (f.y + f.vy * dt).clamp(1.5, (h - 2.0).max(1.5));
            // Turn only once it is clearly going the other way.
            if f.vx.abs() > 1.6 {
                f.right = f.vx > 0.0;
            }
        }
    }

    /// Move the shark, and the hunted fish on to its next point.
    fn update_chase(&mut self, s: &Scene, dt: f64) {
        let (w, h) = (s.w as f64, s.h as f64);
        let Some(e) = self.events.iter_mut().find(|e| e.kind == Kind::Shark) else {
            self.chase = None;
            return;
        };
        let out = (if e.right { w + 90.0 } else { -90.0 }, h * 0.3);
        let (mut goal, mut speed) = (out, 14.0);
        if let Some(c) = &mut self.chase {
            let f = &self.fish[c.prey];
            // Do not let it go on for ever.
            if e.t > 32.0 && c.path.len() > 1 {
                c.path.drain(..c.path.len() - 1);
            }
            let left = c.path.first().map_or(0.0, |p| (p.0 - f.x).hypot(p.1 - f.y));
            if !c.path.is_empty() && (left < 4.5 || e.t > 50.0) {
                c.path.remove(0);
            }
            if !c.path.is_empty() {
                // It falls behind at the end, so the fish can slip away.
                let last = c.path.len() == 1 && left < 30.0;
                (goal, speed) = ((f.x, f.y), if last { 8.0 } else { 18.0 });
            } else {
                c.hid += dt;
                if c.hid < 5.0 {
                    // It looks about above the hiding place.
                    let a = c.hid * 1.3;
                    (goal, speed) = ((f.x + a.cos() * 30.0, f.y - 16.0 + a.sin() * 4.0), 12.0);
                }
            }
        }
        let (dx, dy) = (goal.0 - e.x, goal.1 - e.y);
        let d = dx.hypot(dy).max(1.0);
        e.vx += (dx / d * speed - e.vx) * 1.7 * dt;
        e.vy += (dy / d * speed * 0.7 - e.vy) * 1.7 * dt;
        e.x += e.vx * dt;
        e.y = (e.y + e.vy * dt).clamp(6.0_f64.min(h * 0.4), h * 0.80);
        if e.vx.abs() > 3.0 {
            e.right = e.vx > 0.0;
        }
        let away = self.chase.as_ref().is_none_or(|c| c.hid >= 5.0);
        if away && e.t > 4.0 && (e.x < -16.0 || e.x > w + 16.0) {
            e.t = e.secs;
        }
    }

    fn start(&mut self, s: &Scene, kind: Kind) {
        let mut rng = rand::rng();
        let (w, h) = (s.w as f64, s.h as f64);
        let right = rng.random_range(0..2) == 0;
        let (half, pace, deep) = swim(kind);
        let mut e = Event { kind, t: 0.0, secs: (w + 2.0 * half) / pace, right, x: if right { -half } else { w + half }, y: h * (deep + rng.random_range(-0.07..0.09)), vx: 0.0, vy: 0.0 };
        match kind {
            Kind::Sub => e.secs = SUB_SECS.iter().sum(),
            Kind::Eel => e.secs = 11.0,
            Kind::Hook => {
                e.secs = HOOK.iter().map(|h| h.1).sum();
                e.x = w * rng.random_range(0.2..0.75);
                self.trick = match self.trick {
                    Trick::Steal => Trick::Boot,
                    Trick::Boot => Trick::Knot,
                    Trick::Knot => Trick::Steal,
                };
            }
            Kind::Shark => {
                e.secs = 90.0;
                if !self.fish.is_empty() {
                    // Back and forth across the reef, then into a plant.
                    let mut path: Vec<(f64, f64)> =
                        (0..3).map(|i| (w * if (i % 2 == 0) == right { 0.86 } else { 0.14 }, h * rng.random_range(0.16..0.62))).collect();
                    let homes: Vec<&Coral> = self.corals.iter().filter(|c| c.grown() > 0.5 && matches!(c.kind, Growth::Branch | Growth::Grass | Growth::Anemone | Growth::Fan)).collect();
                    path.push(if homes.is_empty() { (w * 0.5, h * 0.8) } else { let c = homes[rng.random_range(0..homes.len())]; (c.x.clamp(4.0_f64.min(w), (w - 4.0).max(4.0_f64.min(w))), c.y - 5.0 * c.size) });
                    self.chase = Some(Chase { prey: rng.random_range(0..self.fish.len()), path, hid: 0.0 });
                }
            }
            _ => {}
        }
        self.events.push(e);
    }

    fn update_events(&mut self, s: &Scene, dt: f64) {
        let mut rng = rand::rng();
        for e in &mut self.events {
            e.t += dt;
        }
        for (i, (kind, short, long)) in EVENTS.into_iter().enumerate() {
            match self.event(kind) {
                Some(e) if e.t >= e.secs => {
                    self.events.retain(|e| e.kind != kind);
                    self.rest[i] = rng.random_range(short..long);
                    self.gap = self.gap.max(rng.random_range(2.0..6.0));
                }
                Some(_) => {}
                None => self.rest[i] -= dt,
            }
        }
        self.gap -= dt;
        if self.gap > 0.0 || self.events.len() >= self.at_once {
            return;
        }
        let big = self.events.iter().any(|e| e.kind.big());
        let ready: Vec<Kind> = EVENTS
            .into_iter()
            .zip(self.rest)
            .filter(|&((k, _, _), rest)| {
                rest <= 0.0
                    && !(big && k.big())
                    && self.event(k).is_none()
                    && match k {
                        Kind::Sub => self.sub,
                        Kind::Jellies => self.lt.night > 0.6,
                        Kind::Eel => s.w >= 60,
                        _ => true,
                    }
            })
            .map(|((k, _, _), _)| k)
            .collect();
        if !ready.is_empty() {
            self.start(s, ready[rng.random_range(0..ready.len())]);
            self.gap = rng.random_range(4.0..10.0);
        }
    }

    fn update_corals(&mut self, s: &Scene, dt: f64) {
        let mut rng = rand::rng();
        for c in &mut self.corals {
            c.age += dt;
            if c.age > c.life {
                match new_coral(&mut rng, s, c.x, c.rock) {
                    Some(new) => *c = new,
                    None => c.age = 0.0,
                }
            }
        }
    }

    fn update_bubbles(&mut self, s: &Scene, dt: f64) {
        let mut rng = rand::rng();
        let mut from: Vec<(f64, f64, f64)> = vec![(s.w as f64 * 0.35, s.sand_at(s.w as f64 * 0.35), 0.5), (s.cave.0, s.cave.1, 0.3)];
        if let Some((x, y, right)) = self.sub_spot(s) {
            from.push((x - if right { 9.0 } else { -9.0 }, y, 4.0));
        }
        if s.w >= 60 && self.clam_open().0 > 0.3 {
            from.push((s.clam.0, s.clam.1 - 4.0, 1.2));
        }
        for (x, y, rate) in from {
            if rng.random_range(0.0..1.0) < rate * dt && self.bubbles.len() < 60 {
                self.bubbles.push(Bubble { x, y, r: rng.random_range(0.0..1.6), seed: rng.random_range(0.0..TAU) });
            }
        }
        let t = self.time;
        for b in &mut self.bubbles {
            b.y -= (7.0 + b.r * 3.0) * dt;
            b.x += (t * 3.0 + b.seed).sin() * 2.0 * dt;
        }
        self.bubbles.retain(|b| b.y > -2.0);
    }

    // ── Painting ──

    fn paint(&self) -> Option<Canvas> {
        let s = self.scene.as_ref()?;
        let night = self.lt.night;
        // Warmest at dawn and sunset, when the night is just starting.
        let warm = (night / 0.3).min((1.0 - night) / 0.7).clamp(0.0, 1.0);
        let sea = Sea {
            top: mix(mix((70, 200, 222), (244, 138, 116), warm * 0.88), (16, 46, 92), night * (1.0 - 0.5 * warm)),
            deep: mix(mix((14, 72, 132), (70, 44, 118), warm * 0.85), (5, 14, 42), night),
            light: 1.0 - 0.52 * night,
            h: s.h as f64,
        };
        let mut c = Canvas::from_layer(&s.land);
        self.paint_water(&mut c, s, &sea, warm);
        for depth in [Depth::Back, Depth::Rocks, Depth::Plants, Depth::Fish, Depth::Floor] {
            self.paint_residents(&mut c, s, &sea, depth);
            for e in self.events.iter().filter(|e| e.kind.depth() == depth) {
                let (x, y) = self.spot(s, e);
                match e.kind {
                    Kind::Shark => self.paint_shark(&mut c, &sea, x, y, e.right),
                    Kind::Whale => self.paint_whale(&mut c, s, &sea, x, y, e.right),
                    Kind::Sub => self.paint_sub(&mut c, s, &sea),
                    Kind::Turtle => self.paint_turtle(&mut c, &sea, x, y, e.right),
                    Kind::Manta => self.paint_manta(&mut c, &sea, x, y, e.right),
                    Kind::Jellies => self.paint_jellies(&mut c, x, y),
                    Kind::Eel => self.paint_eel(&mut c, s, &sea, e),
                    Kind::Hook => self.paint_hook(&mut c, s, &sea, e),
                }
            }
        }
        Some(c)
    }

    /// What is always there on each layer.
    fn paint_residents(&self, c: &mut Canvas, s: &Scene, sea: &Sea, depth: Depth) {
        let hidden = self.chase.as_ref().filter(|c| c.path.is_empty()).map(|c| c.prey);
        match depth {
            Depth::Back => {}
            Depth::Rocks => self.paint_octopus(c, s, sea),
            Depth::Plants => {
                self.paint_chest(c, s, sea);
                if let Some(f) = hidden.and_then(|i| self.fish.get(i)) {
                    self.paint_fish(c, sea, f);
                }
                let mut order: Vec<&Coral> = self.corals.iter().collect();
                order.sort_by(|a, b| a.y.total_cmp(&b.y));
                for a in order {
                    self.paint_coral(c, sea, a);
                }
                if s.w >= 60 && s.h >= 40 {
                    self.paint_seahorse(c, sea);
                    self.paint_clam(c, s, sea);
                }
            }
            Depth::Fish => {
                self.paint_clowns(c, sea);
                for (i, f) in self.fish.iter().enumerate() {
                    if hidden != Some(i) {
                        self.paint_fish(c, sea, f);
                    }
                }
                for b in &self.bubbles {
                    let col = mix(sea.water(b.y), (236, 252, 255), 0.75);
                    c.put(b.x, b.y, col, 0.9);
                    if b.r > 0.9 {
                        c.put(b.x + 1.0, b.y, col, 0.5);
                        c.put(b.x, b.y - 1.0, col, 0.6);
                        c.put(b.x + 1.0, b.y - 1.0, (255, 255, 255), 0.8);
                    }
                }
            }
            Depth::Floor => {
                for (i, p) in c.pix.iter_mut().enumerate() {
                    if s.floor.solid[i] {
                        let (x, y) = ((i % s.w) as f64, (i / s.w) as f64);
                        *p = sea.tint(scale(s.floor.pix[i], 1.0 + self.ripple(x, y)), y, 0.0);
                    }
                }
                if s.h >= 40 {
                    self.paint_crab(c, s, sea);
                }
            }
        }
    }

    /// Lines of light that play over the rock and sand.
    fn ripple(&self, x: f64, y: f64) -> f64 {
        let r = (vnoise2(x * 0.16 + self.time * 0.35, y * 0.30 - self.time * 0.2, 5) - 0.5).abs();
        (1.0 - r * 9.0).max(0.0) * 0.30 * (1.0 - self.lt.night)
    }

    /// Fill in the open water, and let the light from above fall through it
    /// and over the rocks.
    fn paint_water(&self, c: &mut Canvas, s: &Scene, sea: &Sea, warm: f64) {
        let night = self.lt.night;
        let ray = mix(mix((220, 250, 246), (255, 206, 130), warm), (150, 180, 240), night * (1.0 - 0.6 * warm));
        let power = 0.50 - 0.30 * night;
        for (i, p) in c.pix.iter_mut().enumerate() {
            let (x, y) = ((i % s.w) as f64, (i / s.w) as f64);
            let solid = s.land.solid[i];
            let base = if solid { sea.tint(scale(s.land.pix[i], 1.0 + self.ripple(x, y) * (1.0 - s.far[i])), y, s.far[i]) } else { sea.water(y) };
            // Beams spread a little as they go down.
            let d = y / sea.h;
            let along = (x + y * 0.55) * (1.0 - 0.25 * d);
            let beam = vnoise1(along * 0.075 + self.time * 0.05, 21) * vnoise1(along * 0.19 - self.time * 0.09, 22);
            let beam = smoothstep(0.24, 0.60, beam) * (1.0 - d).powf(0.9) * if solid { 0.45 } else { 1.0 };
            let glare = (-d * 9.0).exp() * (0.25 + 0.35 * vnoise1(x * 0.10 + self.time * 0.5, 23));
            *p = mix(base, ray, (beam + glare).min(1.0) * power);
        }
    }

    fn paint_fish(&self, c: &mut Canvas, sea: &Sea, f: &Fish) {
        let (body, back, tail) = SCHOOLS[f.school];
        let far = 0.16 * (f.seed / TAU);
        let (x, y) = (f.x.round() as i32, f.y.round() as i32);
        let dir = if f.right { 1 } else { -1 };
        let speed = f.vx.hypot(f.vy);
        let flick = (self.time * (5.0 + speed * 0.6) + f.seed).sin();
        let mut dot = |dx: i32, dy: i32, p: Rgb| c.set(x + dx * dir, y + dy, sea.tint(p, f.y, far));
        for dx in -1..=2 {
            dot(dx, 0, body);
        }
        dot(0, -1, back);
        dot(1, -1, back);
        dot(0, 1, mix(body, (255, 255, 255), 0.35));
        dot(1, 1, mix(body, (255, 255, 255), 0.35));
        dot(2, 0, (24, 26, 40));
        dot(-2, 0, tail);
        if flick > -0.3 {
            dot(-3, -1, tail);
        }
        if flick < 0.3 {
            dot(-3, 1, tail);
        }
    }

    fn paint_clowns(&self, c: &mut Canvas, sea: &Sea) {
        let shark = self.event(Kind::Shark).map(|e| e.x);
        let mut n = 0.0;
        for a in self.corals.iter().filter(|a| a.kind == Growth::Anemone && a.grown() > 0.5) {
            // They dive into the anemone while the shark is about.
            let scared = shark.is_some_and(|x| (x - a.x).abs() < 34.0);
            for i in 0..2 {
                n += 1.0;
                let t = self.time * (0.9 + 0.2 * i as f64) + n * 2.0;
                let (r, up) = if scared { (2.5, 3.0) } else { (7.0, 9.0) };
                let (x, y) = (a.x + t.sin() * r, a.y - up + (t * 1.7).cos() * 2.0);
                let dir = if t.cos() > 0.0 { 1 } else { -1 };
                let (px, py) = (x.round() as i32, y.round() as i32);
                let mut dot = |dx: i32, dy: i32, p: Rgb| c.set(px + dx * dir, py + dy, sea.tint(p, y, 0.0));
                for dx in -2..=2 {
                    dot(dx, 0, if dx == 0 { (255, 255, 255) } else { (255, 128, 30) });
                }
                for dx in -1..=1 {
                    dot(dx, -1, if dx == 0 { (255, 255, 255) } else { (255, 128, 30) });
                }
                dot(2, 0, (30, 24, 30));
                dot(-3, if (t * 6.0).sin() > 0.0 { 0 } else { -1 }, (255, 150, 50));
            }
        }
    }

    fn paint_coral(&self, c: &mut Canvas, sea: &Sea, a: &Coral) {
        let g = a.grown();
        if g < 0.06 {
            return;
        }
        let night = self.lt.night;
        let glow = |p: Rgb, y: f64, tip: f64| {
            // Some of them shine in the dark.
            let own = if a.seed % 3 != 0 { 0.62 * night * tip } else { 0.0 };
            mix(sea.tint(p, y, 0.0), mix(p, (255, 255, 255), 0.15), own)
        };
        let light = mix(a.col, (255, 255, 255), 0.40);
        let dark = scale(a.col, 0.68);
        let t = self.time;
        let r = |k: u32| hash(a.seed, 7, k);
        let mut dot = |x: f64, y: f64, p: Rgb, tip: f64| c.set(x.round() as i32, y.round() as i32, glow(p, y, tip));
        match a.kind {
            Growth::Branch => {
                // Each branch splits in two until it is too short.
                let mut todo = vec![(a.x, a.y, -PI / 2.0, 5.2 * g, 0u32, 1i32)];
                while let Some((x, y, ang, len, depth, id)) = todo.pop() {
                    let n = len.ceil().max(1.0) as i32;
                    let (mut px, mut py) = (x, y);
                    for i in 0..=n {
                        let f = i as f64 / n as f64;
                        px = x + ang.cos() * len * f;
                        py = y + ang.sin() * len * f;
                        let p = mix(dark, a.col, (depth as f64 + f) / 2.5);
                        dot(px, py, p, 0.3);
                        if depth < 2 {
                            dot(px + 1.0, py, scale(p, 0.84), 0.3);
                        }
                    }
                    if depth >= 3 || len < 1.3 {
                        dot(px, py, light, 1.0);
                        continue;
                    }
                    let k = |n: u32| hash(a.seed, id, n);
                    for side in [-1.0, 1.0] {
                        todo.push((px, py, ang + side * (0.36 + 0.34 * k(if side > 0.0 { 1 } else { 2 })), len * (0.70 + 0.14 * k(3)), depth + 1, id * 2 + i32::from(side > 0.0)));
                    }
                }
            }
            Growth::Brain => {
                let rad = 5.5 * g;
                for dy in 0..=(rad * 0.8) as i32 {
                    for dx in -(rad as i32)..=rad as i32 {
                        let (u, v) = (dx as f64 / rad, dy as f64 / (rad * 0.8));
                        if u * u + v * v > 1.0 {
                            continue;
                        }
                        let maze = (dx as f64 * 1.3 + (dy as f64 * 1.1 + r(1) * 6.0).sin() * 1.8).sin();
                        let round = 1.12 - 0.25 * u - 0.35 * (1.0 - v);
                        dot(a.x + dx as f64, a.y - dy as f64, scale(if maze > 0.1 { light } else { dark }, round), 0.5);
                    }
                }
            }
            Growth::Fan => {
                let lean = (t * 0.8 + r(1) * TAU).sin() * 0.13;
                let rad = 12.0 * g;
                for i in 0..13 {
                    let ang = -PI / 2.0 + (i as f64 - 6.0) * 0.17;
                    let reach = rad * (1.0 - 0.035 * (i as f64 - 6.0).powi(2) * 0.6) * (0.9 + 0.2 * hash(a.seed, i, 3));
                    for j in 1..=reach.max(0.0) as i32 {
                        let d = j as f64;
                        let bend = ang + lean * d / rad;
                        let (x, y) = (a.x + bend.cos() * d, a.y + bend.sin() * d);
                        let cross = j % 3 == 0;
                        if i % 2 == 0 || cross {
                            dot(x, y, if cross { light } else { a.col }, 0.2 + 0.8 * d / rad);
                        }
                    }
                }
            }
            Growth::Tubes => {
                for i in 0..4 {
                    let x = a.x + (i as f64 - 1.5) * 3.0;
                    let high = (5.0 + 8.0 * hash(a.seed, i, 4)) * g;
                    for j in 0..=high as i32 {
                        let y = a.y - j as f64;
                        dot(x - 1.0, y, light, 0.2);
                        dot(x, y, a.col, 0.2);
                        dot(x + 1.0, y, dark, 0.2);
                    }
                    if high > 2.0 {
                        dot(x, a.y - high.floor(), scale(a.col, 0.3), 0.0);
                        dot(x - 1.0, a.y - high.floor(), light, 1.0);
                        dot(x + 1.0, a.y - high.floor(), light, 1.0);
                    }
                }
            }
            Growth::Table => {
                let (high, half) = (7.0 * g, 8.0 * g);
                for j in 0..high as i32 {
                    dot(a.x, a.y - j as f64, dark, 0.0);
                    dot(a.x + 1.0, a.y - j as f64, scale(dark, 0.8), 0.0);
                }
                for dx in -(half as i32)..=half as i32 {
                    let e = (dx as f64 / half.max(1.0)).abs();
                    let y = a.y - high - (1.0 - e * e) * 0.8;
                    dot(a.x + dx as f64, y, if dx % 3 == 0 { (255, 250, 240) } else { light }, 1.0);
                    dot(a.x + dx as f64, y + 1.0, a.col, 0.4);
                    if e < 0.6 {
                        dot(a.x + dx as f64, y + 2.0, dark, 0.0);
                    }
                }
            }
            Growth::Anemone => {
                for dx in -3..=3 {
                    dot(a.x + dx as f64, a.y, scale(dark, 0.8), 0.0);
                    dot(a.x + dx as f64, a.y - 1.0, dark, 0.0);
                }
                for i in 0..11 {
                    let side = (i as f64 - 5.0) / 5.0;
                    let n = (8.0 * g * (1.0 - 0.25 * side * side)) as i32;
                    for j in 0..=n {
                        let f = j as f64 / n.max(1) as f64;
                        let wave = (t * 1.5 + i as f64 * 0.7 - f * 2.0).sin() * 1.7 * f;
                        dot(a.x + side * (2.5 + 4.0 * f) + wave, a.y - 1.0 - j as f64, if j == n { light } else { mix(dark, a.col, f) }, f);
                    }
                }
            }
            Growth::Kelp => {
                let n = (27.0 * g) as i32;
                for j in 0..n {
                    let f = j as f64;
                    let x = a.x + self.current(a.x, f * 0.08) * f * 0.13;
                    dot(x, a.y - f, dark, 0.0);
                    if j % 4 < 2 && j > 2 {
                        let side = if (j / 4) % 2 == 0 { 1.0 } else { -1.0 };
                        dot(x + side, a.y - f, a.col, 0.0);
                        dot(x + side * 2.0, a.y - f - 1.0, light, 0.0);
                    }
                }
            }
            Growth::Grass => {
                for i in 0..13 {
                    let root = a.x + (i as f64 - 6.0) * 1.4;
                    let n = (13.0 * g * (0.55 + 0.45 * hash(a.seed, i, 5))) as i32;
                    let shade = 0.75 + 0.5 * hash(a.seed, i, 6);
                    for j in 0..=n {
                        let f = j as f64;
                        // Bends most at the tip.
                        let x = root + self.current(root, f * 0.06) * f * f / n.max(1) as f64 * 0.45;
                        dot(x, a.y - f, scale(mix(dark, light, f / n.max(1) as f64), shade), 0.0);
                    }
                }
            }
        }
    }

    fn paint_shark(&self, c: &mut Canvas, sea: &Sea, x: f64, y: f64, right: bool) {
        let t = self.time;
        sprite(c, SHARK, x, y, right, &|f| (t * 3.4 - f * 2.0).sin() * 1.5 * f * f, &|ch| {
            Some(sea.tint(
                match ch {
                    b's' => (112, 130, 148),
                    b'd' => (140, 158, 174),
                    b'w' => (226, 234, 238),
                    b'g' => (74, 88, 104),
                    b'e' => (250, 250, 220),
                    b'k' => (28, 30, 40),
                    _ => return None,
                },
                y,
                0.03,
            ))
        });
    }

    fn paint_turtle(&self, c: &mut Canvas, sea: &Sea, x: f64, y: f64, right: bool) {
        let dir = if right { 1.0 } else { -1.0 };
        let stroke = (self.time * 1.7).sin();
        let skin = sea.tint((134, 186, 104), y, 0.03);
        let shade = sea.tint((96, 146, 82), y, 0.03);
        // Flippers row up and down.
        for (ox, len, k) in [(3.0, 7.0, 1.0), (-5.0, 4.0, -0.7)] {
            for i in 0..len as i32 {
                let f = i as f64;
                let py = y + 2.0 + f * stroke * k * 0.8 + 0.5;
                let px = x + dir * (ox - f * 0.55);
                c.put(px, py, skin, 1.0);
                c.put(px - dir, py, shade, 1.0);
            }
        }
        sprite(c, TURTLE, x, y, right, &|_| 0.0, &|ch| {
            Some(match ch {
                b's' => sea.tint((92, 122, 62), y, 0.03),
                b'S' => sea.tint((158, 150, 74), y, 0.03),
                b'h' => skin,
                b'e' => (24, 28, 30),
                b'y' => sea.tint((226, 208, 140), y, 0.03),
                _ => return None,
            })
        });
    }

    /// Far off, so it is mostly a shape in the blue.
    fn paint_whale(&self, c: &mut Canvas, s: &Scene, sea: &Sea, x: f64, y: f64, right: bool) {
        let dir = if right { 1.0 } else { -1.0 };
        let len = 62.0;
        let beat = |f: f64| (self.time * 1.1 - f * 2.2).sin() * 3.0 * f * f;
        let mut put = |px: f64, py: f64, p: Rgb| {
            let (ix, iy) = (px.round() as i32, py.round() as i32);
            if c.inside(ix, iy) && !s.land.solid[iy as usize * s.w + ix as usize] {
                c.set(ix, iy, sea.tint(p, py, 0.56));
            }
        };
        for i in 0..len as i32 {
            // 0 at the nose, 1 at the tail.
            let f = i as f64 / len;
            let half = 9.0 * (f * 5.5).min(1.0).powf(0.45) * (1.0 - smoothstep(0.30, 1.0, f)).max(0.10);
            let px = x + dir * (len * 0.45 - i as f64);
            let mid = y + beat(f);
            for j in -(half as i32)..=half as i32 {
                let v = j as f64 / half;
                let groove = v > 0.25 && f < 0.45 && j % 2 == 0;
                let col = if v > 0.25 { if groove { (170, 190, 206) } else { (214, 226, 234) } } else { scale((70, 96, 128), 1.1 - 0.25 * v) };
                put(px, mid + j as f64, col);
            }
        }
        let tail = x + dir * (len * 0.45 - len);
        for i in 0..9 {
            let f = i as f64;
            for k in [-1.0, 1.0] {
                for w in 0..3 {
                    put(tail - dir * (f * 0.55 + w as f64), y + beat(1.0) + k * f * 0.55, (66, 90, 120));
                }
            }
        }
        for i in 0..11 {
            let f = i as f64;
            for w in 0..4 {
                put(x + dir * (len * 0.17 - f * 0.8 - w as f64), y + 5.0 + f * (0.7 + 0.25 * (self.time * 0.9).sin()), (84, 110, 142));
            }
        }
        put(x + dir * (len * 0.45 - 9.0), y + 1.0, (14, 18, 30));
    }

    fn paint_jellies(&self, c: &mut Canvas, x: f64, y: f64) {
        for i in 0..5 {
            let r = |k: u32| hash(i, 9, k);
            let t = self.time * 1.6 + r(1) * TAU;
            let (px, py) = (x + (r(2) - 0.5) * 38.0, y + (r(3) - 0.4) * 26.0 - t.sin() * 1.5);
            let col = [(255, 150, 220), (150, 200, 255), (190, 160, 255)][i as usize % 3];
            let half = 3.5 + 0.7 * t.sin();
            c.disk(px, py, 6.0, col, 0.16);
            for dy in 0..4 {
                let wide = half * (1.0 - (1.0 - dy as f64 / 3.5).powi(2)).max(0.12).sqrt();
                for dx in -(wide.round() as i32)..=wide.round() as i32 {
                    c.put(px + dx as f64, py - 3.0 + dy as f64, mix(col, (255, 255, 255), 0.45 - 0.12 * dy as f64), 0.85);
                }
            }
            for k in -2..=2 {
                for j in 0..7 {
                    let wave = (t - j as f64 * 0.7 + k as f64).sin() * 0.8;
                    c.put(px + k as f64 * 1.3 + wave, py + 1.0 + j as f64, col, 0.7 - 0.09 * j as f64);
                }
            }
        }
    }

    /// Sits on a rock, changing colour, and sometimes hides by matching it.
    fn paint_octopus(&self, c: &mut Canvas, s: &Scene, sea: &Sea) {
        if s.w < 60 {
            return;
        }
        let cols = [(232, 92, 74), (176, 84, 206), (126, 108, 104), (240, 170, 60), (84, 170, 190)];
        let step = self.time / 7.0;
        let i = step as usize;
        let col = mix(cols[i % 5], cols[(i + 1) % 5], smoothstep(0.7, 1.0, step.fract()));
        let (x, y) = s.perch;
        let breath = (self.time * 1.5).sin() * 0.4;
        for k in 0..6 {
            let side = (k as f64 - 2.5) / 2.5;
            for j in 0..7 {
                let f = j as f64 / 6.0;
                let curl = (self.time * 1.2 + k as f64 * 1.3 - f * 3.0).sin() * 1.1 * f;
                let (px, py) = (x + side * (2.0 + 5.5 * f), y - 2.0 + f * 2.6 - curl.max(0.0));
                c.put(px, py, sea.tint(scale(col, 0.92 - 0.2 * f), py, 0.0), 1.0);
                if j % 2 == 1 && f < 0.9 {
                    c.put(px, py + 1.0, sea.tint(mix(col, (255, 230, 220), 0.5), py, 0.0), 1.0);
                }
            }
        }
        for dy in 0..7 {
            let wide = [1.6, 2.6, 3.2, 3.4 + breath, 3.2, 2.6, 2.4][dy as usize];
            for dx in -(wide as i32)..=wide as i32 {
                let k = 1.12 - 0.09 * (dx + dy) as f64 * 0.6;
                let spot = hash(dx, dy, 12) > 0.8;
                c.put(x + dx as f64, y - 9.0 + dy as f64, sea.tint(scale(col, if spot { k * 0.82 } else { k }), y, 0.0), 1.0);
            }
        }
        for ex in [-2.0, 1.0] {
            c.put(x + ex, y - 5.0, (250, 246, 220), 1.0);
            c.put(x + ex + 1.0, y - 5.0, (24, 20, 30), 1.0);
        }
    }

    /// Looks out of its hole.
    fn paint_eel(&self, c: &mut Canvas, s: &Scene, sea: &Sea, e: &Event) {
        let p = e.t / e.secs;
        let out = smoothstep(0.0, 0.25, p) * (1.0 - smoothstep(0.86, 0.96, p)) * 12.0;
        let (x, y) = s.cave;
        for i in 0..out as i32 {
            let f = i as f64;
            let py = y + (self.time * 1.6 - f * 0.35).sin() * 0.14 * f - f * 0.2;
            let px = x - f;
            for dy in -1..=1 {
                let spot = hash(i - out as i32, dy, 14) > 0.7;
                c.put(px, py + dy as f64, sea.tint(if spot { (226, 210, 90) } else { scale((110, 160, 74), 1.1 - 0.15 * dy as f64) }, py, 0.0), 1.0);
            }
            if i + 1 == out as i32 {
                let gape = f64::from((self.time * 1.5).sin() > 0.0);
                for k in 1..=3 {
                    c.put(px - k as f64, py - 1.0, sea.tint((124, 174, 82), py, 0.0), 1.0);
                    c.put(px - k as f64, py + gape, sea.tint((110, 160, 74), py, 0.0), 1.0);
                }
                c.put(px, py - 1.0, (250, 250, 230), 1.0);
                c.put(px - 1.0, py - 1.0, (20, 24, 24), 1.0);
            }
        }
    }

    fn paint_chest(&self, c: &mut Canvas, s: &Scene, sea: &Sea) {
        let (x, y) = (s.chest.round() as i32, s.sand_at(s.chest).round() as i32);
        let (step, q) = self.event(Kind::Sub).map_or((0, 0.0), |e| sub_part(e.t));
        let open = match step {
            3 => smoothstep(0.05, 0.2, q),
            4 => 1.0 - smoothstep(0.0, 0.1, q),
            _ => 0.0,
        };
        let lit = |p: Rgb| sea.tint(p, y as f64, 0.0);
        for dy in 0..4 {
            for dx in -4..=4i32 {
                let band = dx.abs() == 4 || dx.abs() == 2;
                c.set(x + dx, y - dy, lit(if band { (226, 178, 70) } else { (134, 82, 48) }));
            }
        }
        if open > 0.4 {
            for dx in -3..=3 {
                c.set(x + dx, y - 4, if (dx + (self.time * 4.0) as i32).rem_euclid(3) == 0 { (255, 252, 210) } else { (255, 210, 80) });
            }
            for dx in -4..=4 {
                c.set(x + dx, y - 7, lit((154, 96, 56)));
                c.set(x + dx, y - 6, lit((96, 58, 38)));
            }
            c.disk(x as f64, y as f64 - 5.0, 6.0, (255, 220, 110), 0.18 * open);
        } else {
            for dx in -4..=4i32 {
                c.set(x + dx, y - 4, lit(if dx.abs() == 4 || dx.abs() == 2 { (240, 196, 90) } else { (160, 100, 58) }));
            }
            c.set(x, y - 3, lit((255, 226, 120)));
        }
    }

    fn paint_sub(&self, c: &mut Canvas, s: &Scene, sea: &Sea) {
        let Some((x, y, right)) = self.sub_spot(s) else { return };
        let dir = if right { 1.0 } else { -1.0 };
        // The headlight, brighter in the dark.
        let power = 0.16 + 0.30 * self.lt.night;
        for d in 0..34 {
            let f = d as f64;
            let half = 1.0 + f * 0.24;
            for dy in -(half as i32)..=half as i32 {
                let a = power * (1.0 - f / 34.0) * (1.0 - (dy as f64 / (half + 1.0)).abs() * 0.7);
                let (px, py) = ((x + dir * (9.0 + f)).round() as i32, (y + 1.0 + f * 0.10).round() as i32 + dy);
                c.glow(px, py, (255, 244, 190), a);
            }
        }
        let (step, q) = self.event(Kind::Sub).map_or((0, 0.0), |e| sub_part(e.t));
        if step == 3 {
            // A claw goes down for a gem and brings it up.
            let down = smoothstep(0.2, 0.45, q) * (1.0 - smoothstep(0.55, 0.9, q));
            let end = y + 5.0 + down * (s.sand_at(s.chest) - 6.0 - y - 5.0).max(0.0);
            line(c, (x, y + 4.0), (x, end), sea.tint((180, 186, 196), y, 0.0));
            c.put(x - 1.0, end + 1.0, (210, 214, 222), 1.0);
            c.put(x + 1.0, end + 1.0, (210, 214, 222), 1.0);
            if q > 0.5 && q < 0.95 {
                for (dx, dy) in [(0.0, 1.0), (-1.0, 2.0), (0.0, 2.0), (1.0, 2.0), (0.0, 3.0)] {
                    c.put(x + dx, end + dy, if dy < 2.0 { (255, 220, 236) } else { (255, 70, 120) }, 1.0);
                }
            }
        }
        sprite(c, SUB, x, y, right, &|_| 0.0, &|ch| {
            Some(match ch {
                b'y' => sea.tint((255, 208, 56), y, 0.0),
                b'Y' => sea.tint((226, 164, 40), y, 0.0),
                b'o' => sea.tint((206, 84, 60), y, 0.0),
                b'g' => sea.tint((150, 104, 44), y, 0.0),
                b'b' => (150, 226, 246),
                b'w' => (246, 252, 255),
                b'l' => (255, 250, 214),
                _ => return None,
            })
        });
        // The propeller.
        let spin = ((self.time * 13.0).sin() * 3.0).round() as i32;
        for dy in -spin.abs()..=spin.abs() {
            c.put(x - dir * 10.0, y + 1.0 + dy as f64, sea.tint((206, 212, 220), y, 0.0), 1.0);
        }
    }

    fn paint_hook(&self, c: &mut Canvas, s: &Scene, sea: &Sea, e: &Event) {
        let (step, q) = hook_part(e.t);
        let hook = self.hook(s, e);
        let string = |y: f64| sea.tint((236, 240, 244), y, 0.0);
        for i in 0..hook.1.max(0.0) as i32 {
            let y = i as f64;
            c.put(e.x + (hook.0 - e.x) * y / hook.1, y, string(y), 0.8);
        }
        // Once knotted it has loops in it.
        if self.trick == Trick::Knot && (step == Step::Trick && q > 0.4 || step == Step::Reel) {
            let k = if step == Step::Trick { smoothstep(0.4, 0.78, q) } else { 1.0 };
            for i in 0..(k * 44.0) as i32 {
                let a = i as f64 * 0.44;
                let r = 1.6 + 1.6 * (a * 0.31).sin().abs();
                let py = hook.1 - 6.0 + a.sin() * r * 0.8;
                c.put(hook.0 + a.cos() * r, py, string(py), 1.0);
            }
        }
        let bait = match step {
            Step::Lower | Step::Wait => true,
            Step::Trick => self.trick == Trick::Knot || q < 0.5,
            Step::Reel => self.trick == Trick::Knot,
        };
        for (dx, dy) in [(0.0, 0.0), (0.0, 1.0), (-1.0, 2.0), (-2.0, 1.0)] {
            c.put(hook.0 + dx, hook.1 + dy, (214, 222, 230), 1.0);
        }
        let worm = (255, 128, 150);
        if bait {
            let w = (self.time * 5.0).sin();
            for (dx, dy) in [(-2.0, 1.0), (-3.0, 2.0 + w * 0.6), (-1.0, 2.0)] {
                c.put(hook.0 + dx, hook.1 + dy, worm, 1.0);
            }
        }
        let boot_col = |ch: u8| match ch {
            b'b' => Some((120, 84, 56)),
            b'B' => Some((158, 114, 76)),
            b'k' => Some((50, 40, 40)),
            _ => None,
        };
        if self.trick == Trick::Boot && (step == Step::Trick && q > 0.55 || step == Step::Reel) {
            sprite(c, BOOT, hook.0, hook.1 + 4.5, true, &|_| 0.0, &boot_col);
        }
        let Some((fx, fy, right)) = self.trickster(s, e) else { return };
        if self.trick == Trick::Boot && q < 0.55 {
            sprite(c, BOOT, fx - 6.0, fy + 1.0, true, &|_| 0.0, &boot_col);
        }
        let t = self.time;
        sprite(c, PARROT, fx, fy, right, &|f| (t * 9.0).sin() * 0.7 * f, &|ch| {
            Some(sea.tint(
                match ch {
                    b'a' => (60, 206, 190),
                    b'b' => (250, 120, 170),
                    b'p' => (120, 110, 230),
                    b't' => (250, 200, 80),
                    b'o' => (255, 150, 90),
                    b'k' => (24, 24, 36),
                    _ => return None,
                },
                fy,
                0.0,
            ))
        });
        if self.trick == Trick::Steal && q > 0.5 {
            let dir = if right { 1.0 } else { -1.0 };
            for i in 0..3 {
                c.put(fx + dir * (5.0 + i as f64), fy + 1.0 + (t * 12.0 + i as f64).sin() * 0.6, worm, 1.0);
            }
        }
    }

    /// Glides past, beating its wings. We see it a little from above.
    fn paint_manta(&self, c: &mut Canvas, sea: &Sea, x: f64, y: f64, right: bool) {
        let dir = if right { 1.0 } else { -1.0 };
        let beat = (self.time * 1.8).sin();
        for (side, span) in [(-1.0, 9.5 + 3.0 * beat), (1.0, 7.0 - 3.0 * beat)] {
            for j in 0..=span as i32 {
                let f = j as f64 / span;
                // The front edge sweeps back towards the wing tip.
                let (front, back) = (8.0 - 13.0 * f.powf(1.3), -7.0 + 5.0 * (f * PI).sin() * 0.6 + 1.0 * f);
                let mut dx = back;
                while dx <= front {
                    let patch = side < 0.0 && f > 0.15 && f < 0.5 && dx > front - 5.0 && dx < front - 1.5;
                    let col = if side > 0.0 && f > 0.45 {
                        (206, 218, 228)
                    } else if patch {
                        (226, 234, 240)
                    } else {
                        scale((62, 78, 112), 1.25 - 0.35 * f)
                    };
                    c.put(x + dir * dx, y + side * j as f64, sea.tint(col, y, 0.05), 1.0);
                    dx += 1.0;
                }
            }
        }
        let skin = sea.tint((54, 68, 98), y, 0.05);
        for i in 0..11 {
            let f = i as f64;
            c.put(x - dir * (7.0 + f), y + (self.time * 1.8 - f * 0.3).sin() * 0.12 * f, skin, 1.0);
        }
        for dy in [-2.0, 2.0] {
            for i in 0..3 {
                c.put(x + dir * (8.0 + i as f64), y + dy, skin, 1.0);
            }
        }
        c.put(x + dir * 7.0, y - 2.0, (236, 240, 236), 1.0);
    }

    /// Scuttles along the front sand, stopping now and then.
    fn paint_crab(&self, c: &mut Canvas, s: &Scene, sea: &Sea) {
        let step = self.time / 9.0;
        let stop = |i: f64| s.w as f64 * (0.12 + 0.70 * hash(i as i32, 3, 71));
        let go = smoothstep(0.0, 0.65, step.fract());
        let x = stop(step.floor()) + (stop(step.floor() + 1.0) - stop(step.floor())) * go;
        let y = Scene::at(&s.front, x) - 1.0;
        let walking = step.fract() < 0.6;
        let col = |k: f64| sea.tint(scale((236, 84, 62), k), y, 0.0);
        for side in [-1.0, 1.0] {
            for i in 0..3 {
                let lift = f64::from(walking && (self.time * 10.0 + i as f64 * 2.0 + side).sin() > 0.0);
                c.put(x + side * (2.0 + i as f64), y + 1.0 - lift * 0.6 + f64::from(i == 2), col(0.7), 1.0);
            }
        }
        // It waves its claws while it stands still.
        let up = if walking { 0.0 } else { ((self.time * 5.0).sin() * 0.9).round() };
        for (j, row) in CRAB.iter().enumerate() {
            for (i, ch) in row.bytes().enumerate() {
                let claw = i < 2 || i > 6;
                let side = if i < 4 { 1.0 } else { -1.0 };
                let p = match ch {
                    b'r' => col(if claw { 1.12 } else { 1.0 }),
                    b'R' => col(0.8),
                    b'k' => (26, 22, 30),
                    _ => continue,
                };
                c.put(x + i as f64 - 4.0, y - 3.0 + j as f64 + if claw { up * side } else { 0.0 }, p, 1.0);
            }
        }
    }

    /// Holds on to the first seaweed with its tail and sways with it.
    fn paint_seahorse(&self, c: &mut Canvas, sea: &Sea) {
        let Some(a) = self.corals.first() else { return };
        let j = 27.0 * a.grown() * 0.42;
        let x = a.x + self.current(a.x, j * 0.08) * j * 0.13;
        let y = a.y - j;
        let fin = (self.time * 14.0).sin() > 0.0;
        sprite(c, SEAHORSE, x - 1.0, y - 3.0, false, &|_| 0.0, &|ch| {
            Some(sea.tint(
                match ch {
                    b'o' => (255, 168, 60),
                    b'y' if fin => (255, 226, 130),
                    b'y' => (240, 190, 90),
                    b'k' => (30, 24, 30),
                    _ => return None,
                },
                y,
                0.0,
            ))
        });
    }

    /// How far the clam is open (0..1), and whether it has a pearl this
    /// time.
    fn clam_open(&self) -> (f64, bool) {
        let turn = self.time / 15.0 + 0.55;
        let q = turn.fract();
        (smoothstep(0.35, 0.50, q) * (1.0 - smoothstep(0.90, 0.94, q)), hash(turn as i32, 5, 72) > 0.45)
    }

    fn paint_clam(&self, c: &mut Canvas, s: &Scene, sea: &Sea) {
        let (open, pearl) = self.clam_open();
        let (x, y) = s.clam;
        let lift = (open * 5.0).round();
        let lit = |p: Rgb, y: f64| mix(sea.tint(p, y, 0.0), p, 0.15);
        let half = 7i32;
        let arch = |dx: i32| (1.0 - (dx as f64 / 7.6).powi(2)).max(0.0).powf(0.8);
        // Inside, seen only when it is open.
        for dx in -half + 1..half {
            for k in 0..=(lift + 1.0) as i32 {
                let py = y - 2.0 - k as f64;
                let lip = k <= 1;
                c.put(x + dx as f64, py, lit(if lip { (250, 140, 170) } else { (112, 40, 84) }, py), 1.0);
            }
        }
        if pearl && open > 0.45 {
            c.disk(x, y - 4.0, 6.0, (255, 246, 230), 0.22 * open);
            for (dx, dy, p) in [
                (0.0, -1.0, (255, 255, 255)),
                (1.0, -1.0, (244, 240, 250)),
                (-1.0, 0.0, (250, 246, 250)),
                (0.0, 0.0, (255, 255, 255)),
                (1.0, 0.0, (226, 218, 238)),
                (2.0, 0.0, (206, 196, 224)),
                (0.0, 1.0, (226, 218, 238)),
                (1.0, 1.0, (206, 196, 224)),
            ] {
                c.put(x + dx, y - 3.5 + dy, p, 1.0);
            }
        }
        // Two ribbed shells with a wavy edge.
        for dx in -half..=half {
            let rib = dx.rem_euclid(3) == 0;
            let wavy = f64::from(dx.rem_euclid(4) < 2);
            let col = scale((176, 132, 206), if rib { 0.72 } else { 1.08 });
            for k in 0..=(3.4 * arch(dx)).round() as i32 {
                let py = y - 1.0 - wavy + k as f64 + 0.5;
                c.put(x + dx as f64, py, lit(scale(col, 1.0 - 0.10 * k as f64), py), 1.0);
            }
            for k in 0..=(6.5 * arch(dx)).round() as i32 {
                let py = y - 2.0 - wavy - lift - k as f64 + 0.5;
                c.put(x + dx as f64, py, lit(if k == 0 { (236, 206, 246) } else { scale(col, 0.95 + 0.07 * k as f64) }, py), 1.0);
            }
        }
    }
}

/// Half its length, its speed and how deep it swims (0..1).
fn swim(kind: Kind) -> (f64, f64, f64) {
    match kind {
        Kind::Shark => (18.0, 14.0, 0.40),
        Kind::Whale => (40.0, 6.5, 0.24),
        Kind::Turtle => (18.0, 6.0, 0.28),
        Kind::Manta => (22.0, 8.0, 0.32),
        Kind::Jellies => (26.0, 4.5, 0.35),
        _ => (18.0, 8.0, 0.3),
    }
}

/// The hunted fish darts to its next point and dodges the shark on the way.
fn flee(f: &mut Fish, next: Option<(f64, f64)>, (sx, sy, _): (f64, f64, f64), t: f64, dt: f64) {
    let Some(goal) = next else {
        // Safe: it hovers in its hiding place.
        f.vx *= 1.0 - (6.0 * dt).min(1.0);
        f.vy = (t * 3.0).sin() * 0.6;
        f.x += f.vx * dt;
        f.y += f.vy * dt;
        return;
    };
    let (dx, dy) = (goal.0 - f.x, goal.1 - f.y);
    let d = dx.hypot(dy).max(0.5);
    // The shark is long and flat, so go over or under it.
    let (ox, oy) = (f.x - sx, f.y - sy);
    let near = (ox / 20.0).hypot(oy / 11.0);
    let speed = 17.0 + 8.0 * (t * 2.6).sin().max(0.0) + if near < 1.4 { 12.0 } else { 0.0 };
    let (mut vx, mut vy) = (dx / d * speed * (d / 7.0).min(1.0), dy / d * speed + (t * 5.0).sin() * 5.0 * (d / 12.0).min(1.0));
    if near < 1.5 {
        vy += if oy >= 0.0 { 1.0 } else { -1.0 } * (1.5 - near) * 60.0;
        vx += ox.signum() * (1.5 - near) * 10.0;
    }
    f.vx += (vx - f.vx) * (6.0 * dt).min(1.0);
    f.vy += (vy - f.vy) * (6.0 * dt).min(1.0);
    f.x += f.vx * dt;
    f.y += f.vy * dt;
    if f.vx.abs() > 2.0 {
        f.right = f.vx > 0.0;
    }
}

fn plant_scale(s: &Scene) -> f64 {
    (s.h as f64 / 80.0).clamp(0.25, 1.2)
}

/// A new plant at `x` that keeps out of the clear boxes, if one can.
fn new_coral(rng: &mut ThreadRng, s: &Scene, x: f64, rock: bool) -> Option<Coral> {
    const COLS: [Rgb; 7] = [(255, 104, 120), (255, 150, 66), (196, 96, 232), (250, 206, 84), (90, 210, 170), (255, 128, 196), (104, 150, 250)];
    use Growth::*;
    let kinds: &[Growth] = if rock { &[Brain, Brain, Anemone, Branch] } else { &[Branch, Branch, Brain, Fan, Tubes, Table, Anemone, Kelp, Kelp, Grass, Grass, Grass, Grass] };
    let y = if rock {
        // The lowest point under its foot, so no side of it hangs in the water.
        (-4..=4).map(|d| s.rock_at(x + d as f64)).fold(0.0, f64::max) + 1.0
    } else {
        s.sand_at(x) + rng.random_range(0.0..1.0 + s.h as f64 * 0.03)
    };
    let most = plant_scale(s) * if rock { 0.65 } else { 1.0 };
    for _ in 0..12 {
        let kind = kinds[rng.random_range(0..kinds.len())];
        let size = rng.random_range(0.75..1.15) * most;
        let (half, high) = kind.reach();
        if !s.fits(x, y, (half * size + 1.0, high * size + 1.0)) {
            continue;
        }
        let col = match kind {
            Kelp | Grass => [(88, 168, 84), (140, 164, 70), (60, 160, 120)][rng.random_range(0..3)],
            _ => COLS[rng.random_range(0..COLS.len())],
        };
        return Some(Coral { kind, x, y, size, col, age: 0.0, life: GROW_SECS * rng.random_range(2.0..4.5), seed: rng.random_range(0..10_000), rock });
    }
    None
}

// ── The still picture ───────────────────────────────────────────────

fn make_scene(cols: u16, rows: u16, k: usize, w: usize, h: usize) -> Scene {
    let (wf, hf) = (w as f64, h as f64);
    let bump = |x: f64, mid: f64, half: f64, high: f64| {
        let d = ((x - wf * mid) / (wf * half)).abs();
        if d < 1.0 { high * hf * (1.0 - d.powf(2.4)) } else { 0.0 }
    };
    let sand: Vec<f64> = (0..w).map(|x| hf * 0.88 + (vnoise1(x as f64 * 0.05, 31) - 0.5) * hf * 0.05).collect();
    let rock: Vec<f64> = (0..w)
        .map(|x| {
            let xf = x as f64;
            let high = bump(xf, 0.10, 0.17, 0.27).max(bump(xf, 0.86, 0.20, 0.36)).max(bump(xf, 0.72, 0.09, 0.16));
            sand[x] - high * (0.86 + 0.28 * vnoise1(xf * 0.16, 32))
        })
        .collect();
    let front: Vec<f64> = (0..w).map(|x| hf * 0.945 + (vnoise1(x as f64 * 0.04, 61) - 0.5) * hf * 0.035).collect();
    let mut floor = Layer::new(w, h);
    for x in 0..w {
        for y in front[x].round() as usize..h {
            let (xf, yf) = (x as f64, y as f64);
            let lip = if yf < front[x] + 1.0 { 0.10 } else { 0.0 };
            let wave = ((yf - xf * 0.10 + 2.0 * vnoise1(xf * 0.06, 62)) * 1.2).sin();
            let shell = hash(x as i32, y as i32, 63) > 0.992;
            let col = if shell { (255, 240, 226) } else { (246, 224, 170) };
            floor.set(x as i32, y as i32, scale(col, 0.96 + lip + 0.06 * wave + 0.06 * hash(x as i32, y as i32, 64)));
        }
    }
    let mut land = Layer::new(w, h);
    let mut far = vec![0.0; w * h];
    // Hazy reefs behind.
    for (depth, base, tall, seed) in [(0.82, 0.62, 0.20, 41u32), (0.62, 0.74, 0.16, 42)] {
        for x in 0..w {
            let xf = x as f64;
            let top = hf * (base + tall * 0.5) - vnoise1(xf * 0.035, seed) * hf * tall - vnoise1(xf * 0.17, seed + 10) * hf * 0.05;
            for y in top.max(0.0) as usize..h {
                land.set(x as i32, y as i32, scale((96, 104, 120), 0.8 + 0.3 * hash(x as i32 / 2, y as i32 / 2, seed)));
                far[y * w + x] = depth;
            }
        }
    }
    if w >= 80 && h >= 60 {
        paint_wreck(&mut land, &mut far, wf * 0.44, hf * 0.86);
    }
    for x in 0..w {
        let xf = x as f64;
        let (top, sand_line) = (rock[x], sand[x]);
        for y in top.max(0.0) as usize..h {
            let (xi, yi, yf) = (x as i32, y as i32, y as f64);
            let col = if yf >= sand_line - 0.5 + (vnoise1(xf * 0.2, 33) - 0.5) * 4.0 {
                let ripple = ((yf - xf * 0.12 + 2.0 * vnoise1(xf * 0.07, 34)) * 1.4).sin();
                scale((236, 214, 160), 0.90 + 0.07 * ripple + 0.08 * hash(xi, yi, 35))
            } else {
                // Rock: rounded lumps with dark gaps, lit from above.
                let lump = vnoise2(xf * 0.17, yf * 0.22, 36);
                let gap = (vnoise2(xf * 0.10, yf * 0.13, 37) - 0.5).abs() < 0.035;
                let edge = (1.0 - (yf - top) / 4.0).max(0.0);
                let moss = vnoise2(xf * 0.12, yf * 0.2, 38) > 0.6;
                let base = if moss { (126, 116, 134) } else { (128, 108, 104) };
                scale(base, (0.62 + 0.42 * lump + 0.34 * edge) * if gap { 0.6 } else { 1.0 } * (0.95 + 0.1 * hash(xi, yi, 39)))
            };
            land.set(xi, yi, col);
            far[y * w + x] = 0.0;
        }
    }
    let at = |x: f64| Scene::at(&rock, x);
    // A hole in the big rock for the eel.
    let cave = (wf * 0.80, at(wf * 0.80) + hf * 0.11);
    if w >= 60 {
        for dy in -4..=4i32 {
            for dx in -5..=6i32 {
                if (dx as f64 / 5.5).powi(2) + (dy as f64 / 3.6).powi(2) < 1.0 {
                    land.set(cave.0 as i32 + dx + 2, cave.1 as i32 + dy, scale((40, 34, 48), 0.7 + 0.1 * (dy + 4) as f64 * 0.5));
                }
            }
        }
    }
    let perch = (wf * 0.90, at(wf * 0.90) + 1.0);
    let chest = wf * 0.52;
    let clam = (wf * 0.645, Scene::at(&sand, wf * 0.645) + 2.0);
    let ground = Scene::at(&sand, chest);
    let mut clear = vec![(chest - 5.0, ground - 9.0, chest + 5.0, ground + 9.0)];
    if w >= 60 {
        clear.push((cave.0 - 17.0, cave.1 - 6.0, cave.0 + 9.0, cave.1 + 5.0));
        clear.push((perch.0 - 9.0, perch.1 - 11.0, perch.0 + 9.0, perch.1 + 3.0));
        clear.push((clam.0 - 8.0, clam.1 - 12.0, clam.0 + 8.0, clam.1 + 9.0));
    }
    Scene { cols, rows, k, w, h, sand, rock, front, land, floor, far, chest, cave, perch, clam, clear }
}

/// A wooden ship lying tilted on the sand, broken in the middle.
fn paint_wreck(land: &mut Layer, far: &mut [f64], cx: f64, base: f64) {
    let (sin, cos) = 0.17f64.sin_cos();
    let mut put = |u: f64, v: f64, p: Rgb, land: &mut Layer| {
        let (x, y) = ((cx + u * cos - v * sin).round() as i32, (base - u * sin - v * cos).round() as i32);
        if x >= 0 && y >= 0 && (x as usize) < land.w && (y as usize) < land.h {
            land.set(x, y, p);
            far[y as usize * land.w + x as usize] = 0.30;
        }
    };
    let mut u = -21.0;
    while u <= 21.0 {
        // The hull: a bowl shape, higher at the ends.
        let rim = 13.0 + (u / 21.0f64).powi(2) * 5.0 + if u < -13.0 { 5.0 } else { 0.0 };
        let keel = (u.abs() / 21.0).powf(3.0) * 11.0 - 4.0;
        let mut v = keel;
        while v <= rim {
            let hole = ((u - 5.0) / 5.0).powi(2) + ((v - 6.0) / 4.5).powi(2) < 1.0 + 0.3 * (u * 2.1 + v).sin();
            let plank = (v * 0.5).fract() < 0.25;
            let col = if hole {
                if (u as i32).rem_euclid(3) == 0 { (92, 64, 48) } else { (34, 28, 34) }
            } else if v > rim - 1.2 {
                (186, 138, 92)
            } else {
                scale((140, 96, 64), if plank { 0.68 } else { 0.92 + 0.16 * hash((u * 0.4) as i32, (v * 0.5) as i32, 51) })
            };
            put(u, v, col, land);
            v += 0.5;
        }
        u += 0.5;
    }
    for p in [-9.0, -4.0, 13.0] {
        for (du, dv) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            put(p + du, 8.0 + dv, (40, 40, 52), land);
        }
    }
    // A broken mast with a rag of sail.
    let mut v = 12.0;
    while v < 34.0 {
        put(-6.0, v, (128, 90, 62), land);
        put(-5.0, v, (98, 68, 50), land);
        if v > 19.0 && v < 31.0 {
            let wide = 9.0 - (v - 25.0).abs() * 0.4 + 2.0 * (v * 1.7).sin();
            let mut u = -4.0;
            while u < wide - 4.0 {
                put(u, v, scale((208, 204, 190), 0.9 - 0.02 * u + 0.08 * (u * 0.9).sin()), land);
                u += 0.5;
            }
        }
        v += 0.5;
    }
}

impl Mode for CoralReefMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if width == 0 || height == 0 {
            return;
        }
        if self.scene.as_ref().is_none_or(|s| (s.cols, s.rows) != (width, height)) {
            self.resize(width, height);
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.day = (self.day + dt / DAY_SECS).fract();
        self.lt = light_at(cycle_phase(self.tod, self.day), 0.0);
        if let Some(s) = self.scene.take() {
            self.update_events(&s, dt);
            self.update_chase(&s, dt);
            self.update_fish(&s, dt);
            self.update_corals(&s, dt);
            self.update_bubbles(&s, dt);
            self.scene = Some(s);
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        match (&self.scene, self.paint()) {
            (Some(s), Some(c)) if (s.cols, s.rows) == (width, height) => c.enlarged(s.k, width as usize, height as usize * 2).to_half_blocks(),
            _ => blank(width as usize, height as usize),
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("time", "Time of day", CYCLE_TIMES, self.tod),
            Param::slider("fish", "Fish", 0.0, 80.0, 5.0, self.count as f64),
            Param::slider("events", "Events at once", 0.0, 3.0, 1.0, self.at_once as f64),
            Param::toggle("sub", "Submarine", self.sub),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "time" => self.tod = (value.round() as usize).min(CYCLE_TIMES.len() - 1),
            "fish" => {
                self.count = (value.round().max(0.0) as usize).min(80);
                self.stock();
            }
            "events" => self.at_once = (value.round().max(0.0) as usize).min(3),
            "sub" => {
                self.sub = value > 0.5;
                if !self.sub {
                    self.events.retain(|e| e.kind != Kind::Sub);
                }
            }
            _ => {}
        }
    }
}
