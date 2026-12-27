// ===== src/modes/crystal_vine.rs =====
//
// Two short tales told at the foot of a tower, one after the other.
//
// Dryad: she walks in from the left, plants a seed and sings. A crystal
// vine climbs the tower and flowers, and birds and fireflies visit. A man
// with a torch comes from the right and lights it. The fire climbs the
// vine, ash falls, and one seed is left glowing for her to find.
//
// Tower: a girl at the window has let her golden hair grow down to the
// ground. He lights the end of it. She pulls up what is left and puts it
// out, and it slowly grows again.
//
// Each tale is a list of `ACTS` with a length in seconds; everything on
// screen is worked out from the act and how far through it we are. The
// tower and garden are painted once without light (`Scene::ground`), then
// lit by the sky, the window, the crystals and the fire. Very large
// windows draw the same world with bigger pixels.
//
// Settings: story, story speed, time of day.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{self, blank, cycle_phase, hash, light_at, mix, scale, smoothstep, vnoise1, Canvas, Cloud, Layer, Light, Rgb, CYCLE_TIMES};
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const STORIES: &[&str] = &["Take turns", "Dryad", "Tower"];
/// Seconds for a whole day and night.
const DAY_SECS: f64 = 150.0;

const FLOWERS: [Rgb; 5] = [(120, 246, 232), (206, 140, 255), (255, 120, 190), (130, 180, 255), (255, 214, 120)];
const HAIR: Rgb = (246, 196, 72);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    /// The dryad walks in / the girl's hair grows.
    Arrive,
    Plant,
    Grow,
    Bloom,
    /// The man with the torch walks in.
    Torch,
    Light,
    Burn,
    Ash,
}

type Acts = &'static [(Act, f64)];

const DRYAD: Acts = &[
    (Act::Arrive, 8.5),
    (Act::Plant, 3.0),
    (Act::Grow, 15.0),
    (Act::Bloom, 15.0),
    (Act::Torch, 7.0),
    (Act::Light, 2.0),
    (Act::Burn, 12.0),
    (Act::Ash, 8.0),
];
const TOWER: Acts = &[(Act::Grow, 18.0), (Act::Bloom, 14.0), (Act::Torch, 7.0), (Act::Light, 2.0), (Act::Burn, 9.0), (Act::Ash, 8.0)];

// ── People ──────────────────────────────────────────────────────────

/// Legs are drawn separately so they can walk. h hair, H lit hair, s skin,
/// e eye, d dress, D lit dress.
const DRYAD_BODY: &[&str] = &[
    "..fHf..",
    ".hHHHh.",
    ".hsssh.",
    "hhsesh.",
    "hhsssh.",
    "h.dDd..",
    "..dDd..",
    ".ddDdd.",
    ".ddDdd.",
    "dddDddd",
];
const MAN_BODY: &[&str] = &[
    "..ccc..",
    ".ccccc.",
    ".cssc..",
    ".cessc.",
    ".cssc..",
    "..CCc..",
    ".cCCcc.",
    ".cCCcc.",
    ".cbbbc.",
    ".cCCcc.",
    ".cCccc.",
];

struct Person {
    x: f64,
    /// Facing right.
    right: bool,
    walking: bool,
    kneel: bool,
}

// ── The scene ───────────────────────────────────────────────────────

struct Node {
    x: f64,
    y: f64,
    /// Which way a leaf grows here, if one does.
    leaf: Option<i32>,
    /// Which flower opens here.
    flower: Option<usize>,
}

struct Scene {
    cols: u16,
    rows: u16,
    k: usize,
    w: usize,
    h: usize,
    /// The row people walk on.
    ground: i32,
    cx: f64,
    /// Half the tower's width.
    half: f64,
    /// Top of the wall, under the roof.
    top: i32,
    /// Middle of the window.
    window: (i32, i32),
    /// Foot of the vine.
    foot: f64,
    hills: f64,
    land: Layer,
    vine: Vec<Node>,
}

struct Speck {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    age: f64,
    life: f64,
    col: Rgb,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ember,
    Shard,
    Ash,
    Smoke,
    Note,
    Sparkle,
}

pub struct CrystalVineMode {
    speed: f64,
    time: f64,
    scene: Option<Scene>,
    sky: Layer,
    lt: Light,
    /// The cycle position the sky was painted for.
    sky_phase: f64,
    clouds: Vec<Cloud>,
    day: f64,

    tale: usize,
    act: usize,
    act_t: f64,
    specks: Vec<Speck>,
    /// How far up the fire has thrown its shards and ash.
    burnt: f64,

    // User settings (see `params`)
    story: usize,
    pace: f64,
    tod: usize,
}

impl CrystalVineMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            scene: None,
            sky: Layer::new(0, 0),
            lt: light_at(0.0, 0.0),
            sky_phase: f64::NAN,
            clouds: Vec::new(),
            day: 0.44,
            tale: 0,
            act: 0,
            act_t: 0.0,
            specks: Vec::new(),
            burnt: 0.0,
            story: 0,
            pace: 1.0,
            tod: 0,
        }
    }

    fn acts(&self) -> Acts {
        if self.tale == 0 { DRYAD } else { TOWER }
    }

    fn now(&self) -> Act {
        self.acts()[self.act].0
    }

    /// How far through the act, 0..1.
    fn q(&self) -> f64 {
        (self.act_t / self.acts()[self.act].1).min(1.0)
    }

    fn begin(&mut self, tale: usize) {
        self.tale = tale;
        self.act = 0;
        self.act_t = 0.0;
        self.burnt = 0.0;
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let (pw, ph) = (cols as usize, rows as usize * 2);
        let k = if ph >= 130 && pw >= 130 { 2 } else { 1 };
        let scene = make_scene(cols, rows, k, pw.div_ceil(k), ph.div_ceil(k));
        self.clouds = pixel::make_clouds(scene.w, scene.hills as i32);
        self.sky = Layer::new(scene.w, scene.h);
        self.sky_phase = f64::NAN;
        self.scene = Some(scene);
        self.specks.clear();
        self.begin(if self.story == 2 { 1 } else { 0 });
    }

    /// How much of the vine or hair there is (0..1), counted from the foot
    /// of the vine or from the window.
    fn grown(&self) -> f64 {
        let q = self.q();
        match (self.tale, self.now()) {
            (_, Act::Arrive | Act::Plant) => 0.0,
            (0, Act::Grow) => smoothstep(-0.1, 1.0, q) * 1.02,
            (0, Act::Ash) => 0.0,
            (0, _) => 1.0,
            (_, Act::Grow) => 0.16 + 0.84 * smoothstep(-0.05, 1.0, q),
            (_, Act::Burn) => (1.0 - 0.72 * (q / 0.72)).max(0.28) - 0.12 * smoothstep(0.72, 0.8, q),
            (_, Act::Ash) => 0.16,
            _ => 1.0,
        }
    }

    /// How far up the vine the fire has got.
    fn fire(&self) -> f64 {
        match (self.tale, self.now()) {
            (0, Act::Burn) => self.q() * 1.12,
            (0, Act::Ash) => 1.2,
            _ => 0.0,
        }
    }

    /// Where the flames are now, and how strong.
    fn flame(&self) -> Option<(f64, f64, f64)> {
        let s = self.scene.as_ref()?;
        if self.now() != Act::Burn {
            return None;
        }
        let q = self.q();
        if self.tale == 0 {
            let f = self.fire().min(1.0);
            let n = s.vine.get(((s.vine.len() - 1) as f64 * f) as usize)?;
            Some((n.x, n.y, smoothstep(0.0, 0.1, q) * (1.0 - smoothstep(0.9, 1.0, q))))
        } else {
            let (x, y) = self.hair_at(s, self.grown());
            (q < 0.76).then_some((x, y, smoothstep(0.0, 0.1, q)))
        }
    }

    /// A point on the hanging hair, `f` of the way from window to ground.
    fn hair_at(&self, s: &Scene, f: f64) -> (f64, f64) {
        let top = (s.window.0 as f64, s.window.1 as f64 + 4.0);
        let full = s.ground as f64 - top.1;
        let sway = (self.time * 0.9 - f * 2.6).sin() * 1.7 * f + (self.time * 0.37).sin() * 1.2 * f;
        // Falls a little to the left, clear of the door.
        let lean = (s.foot - top.0) * smoothstep(0.0, 1.0, f);
        (top.0 + lean + sway, top.1 + f * full)
    }

    // ── Updating ──

    fn update_story(&mut self, dt: f64) {
        self.act_t += dt * self.pace;
        if self.act_t < self.acts()[self.act].1 {
            return;
        }
        self.act_t = 0.0;
        self.act += 1;
        if self.act >= self.acts().len() {
            let next = match self.story {
                1 => 0,
                2 => 1,
                _ => 1 - self.tale,
            };
            self.begin(next);
        }
    }

    fn update_sky(&mut self) {
        let p = cycle_phase(self.tod, self.day);
        // Repainting is only worth it once the light has moved a little.
        if !((p - self.sky_phase).abs() < 0.003) {
            let Some(s) = &self.scene else { return };
            self.sky_phase = p;
            self.lt = light_at(p, 0.0);
            pixel::paint_day_sky(&mut self.sky, s.hills as i32 + 8, &self.lt, 1.0);
        }
    }

    fn dryad(&self, s: &Scene) -> Option<Person> {
        if self.tale != 0 {
            return None;
        }
        let spot = s.foot - 7.0;
        let q = self.q();
        let walk = |from: f64, to: f64, q: f64, right: bool| Person { x: from + (to - from) * q, right, walking: q < 1.0, kneel: false };
        Some(match self.now() {
            Act::Arrive => walk(-6.0, spot, (q * 1.1).min(1.0), true),
            Act::Plant => Person { x: spot, right: true, walking: false, kneel: q > 0.15 && q < 0.9 },
            Act::Grow => Person { x: spot, right: true, walking: false, kneel: false },
            Act::Bloom if q < 0.35 => Person { x: spot, right: true, walking: false, kneel: false },
            Act::Bloom if q < 0.9 => walk(spot, -6.0, (q - 0.35) / 0.55, false),
            _ => return None,
        })
    }

    fn man(&self, s: &Scene) -> Option<Person> {
        let spot = s.foot + 9.0;
        let edge = s.w as f64 + 7.0;
        let q = self.q();
        Some(match self.now() {
            Act::Torch => Person { x: edge + (spot - edge) * (q * 1.05).min(1.0), right: false, walking: q < 0.95, kneel: false },
            Act::Light => Person { x: spot, right: false, walking: false, kneel: true },
            Act::Burn => {
                // Steps back to look, then leaves.
                let back = smoothstep(0.02, 0.14, q) * 6.0;
                let away = ((q - 0.5) / 0.5).max(0.0);
                Person { x: spot + back + (edge - spot - back) * away, right: q > 0.5, walking: q < 0.14 || q > 0.5, kneel: false }
            }
            _ => return None,
        })
    }

    fn update_specks(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let flame = self.flame();
        let singing = self.tale == 0 && (self.now() == Act::Grow || self.now() == Act::Bloom && self.q() < 0.3);
        let humming = self.tale == 1 && self.now() == Act::Bloom;
        let fire = self.fire();
        let burnt = self.burnt;
        let Some(s) = &self.scene else { return };
        let mut born: Vec<Speck> = Vec::new();

        if let Some((x, y, a)) = flame {
            for _ in 0..3 {
                if rng.random_range(0.0..1.0) < 14.0 * dt * a {
                    let ember = rng.random_range(0..3) > 0;
                    born.push(Speck {
                        x: x + rng.random_range(-3.0..3.0),
                        y: y - rng.random_range(0.0..5.0),
                        vx: rng.random_range(-4.0..4.0),
                        vy: rng.random_range(-16.0..-6.0),
                        age: 0.0,
                        life: rng.random_range(0.7..1.8),
                        col: if ember { (255, 176, 70) } else { (92, 88, 98) },
                        kind: if ember { Kind::Ember } else { Kind::Smoke },
                    });
                }
            }
        }
        // Flowers crack as the fire passes them, and what is behind it
        // crumbles to ash.
        if self.tale == 0 && fire > burnt {
            let last = (s.vine.len() - 1) as f64;
            for (i, n) in s.vine.iter().enumerate() {
                let t = i as f64 / last;
                if t < burnt || t >= fire {
                    continue;
                }
                if let Some(f) = n.flower {
                    for _ in 0..7 {
                        born.push(Speck {
                            x: n.x,
                            y: n.y,
                            vx: rng.random_range(-15.0..15.0),
                            vy: rng.random_range(-18.0..-2.0),
                            age: 0.0,
                            life: rng.random_range(1.0..2.2),
                            col: FLOWERS[f],
                            kind: Kind::Shard,
                        });
                    }
                }
                if i % 2 == 0 {
                    born.push(ash(&mut rng, n.x, n.y));
                }
            }
        }
        if self.now() == Act::Ash && self.q() < 0.6 && rng.random_range(0.0..1.0) < 9.0 * dt {
            let n = &s.vine[rng.random_range(0..s.vine.len())];
            let x = if self.tale == 0 { n.x } else { s.foot + rng.random_range(-6.0..6.0) };
            born.push(ash(&mut rng, x, n.y));
        }
        if (singing || humming) && rng.random_range(0.0..1.0) < 1.5 * dt {
            let (x, y) = if singing { (s.foot - 4.0, s.ground as f64 - 11.0) } else { (s.window.0 as f64 + 5.0, s.window.1 as f64) };
            born.push(Speck {
                x,
                y,
                vx: rng.random_range(1.0..4.0),
                vy: rng.random_range(-5.0..-3.0),
                age: 0.0,
                life: 2.6,
                col: FLOWERS[rng.random_range(0..FLOWERS.len())],
                kind: Kind::Note,
            });
        }
        // The growing tip glitters.
        if self.tale == 0 && self.now() == Act::Grow && rng.random_range(0.0..1.0) < 16.0 * dt {
            let i = ((s.vine.len() - 1) as f64 * self.grown().min(1.0)) as usize;
            let n = &s.vine[i];
            born.push(Speck {
                x: n.x + rng.random_range(-3.0..3.0),
                y: n.y + rng.random_range(-3.0..3.0),
                vx: 0.0,
                vy: -1.5,
                age: 0.0,
                life: 0.8,
                col: (190, 255, 240),
                kind: Kind::Sparkle,
            });
        }
        let ground = s.ground as f64;
        self.burnt = if self.tale == 0 { burnt.max(fire) } else { 0.0 };
        self.specks.extend(born);
        for p in &mut self.specks {
            p.age += dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            match p.kind {
                Kind::Ember => p.vx += (self.time * 5.0 + p.y).sin() * 12.0 * dt,
                Kind::Shard => p.vy += 34.0 * dt,
                Kind::Ash => p.vx = (self.time * 1.6 + p.y * 0.2).sin() * 3.0,
                Kind::Note => p.vx = (self.time * 2.4 + p.y * 0.4).sin() * 4.0 + 1.0,
                _ => {}
            }
            if p.y > ground {
                p.y = ground;
                p.vx = 0.0;
                p.vy = 0.0;
            }
        }
        self.specks.retain(|p| p.age < p.life);
    }

    // ── Painting ──

    fn paint(&self) -> Option<Canvas> {
        let s = self.scene.as_ref()?;
        let mut c = Canvas::from_layer(&self.sky);
        let lt = &self.lt;
        pixel::paint_night_stars(&mut c, s.hills as i32 + 4, self.time, (lt.night - 0.35) / 0.65);
        pixel::paint_clouds(&mut c, &self.clouds, s.hills as i32, &lt.pal);

        // The land, by the light of the sky.
        for (i, &solid) in s.land.solid.iter().enumerate() {
            if solid {
                c.pix[i] = lt.pal.lit(s.land.pix[i]);
            }
        }
        let warm = |c: &mut Canvas, x: f64, y: f64, r: f64, col: Rgb, a: f64| {
            shine(c, s, x, y, r, col, a);
        };
        self.paint_window(&mut c, s);
        // Lamplight on the wall round the window, then the vine's own glow.
        warm(&mut c, s.window.0 as f64, s.window.1 as f64, 11.0, (255, 196, 110), 0.7 * lt.night);
        let dark = 0.25 + 0.75 * lt.night;
        if self.tale == 0 {
            let last = (s.vine.len() - 1) as f64;
            for (i, n) in s.vine.iter().enumerate() {
                let t = i as f64 / last;
                if let Some(f) = n.flower {
                    let open = smoothstep(t + 0.05, t + 0.14, self.grown() + self.bloom_extra());
                    if open > 0.0 && t > self.fire() {
                        warm(&mut c, n.x, n.y, 8.0, FLOWERS[f], 0.42 * dark * open);
                    }
                }
            }
        }
        let flame = self.flame();
        if let Some((x, y, a)) = flame {
            let flicker = 0.85 + 0.15 * vnoise1(self.time * 9.0, 3);
            warm(&mut c, x, y - 2.0, 30.0, (255, 150, 60), (0.45 + 0.5 * lt.night) * a * flicker);
        }
        let man = self.man(s);
        if let Some(p) = &man {
            let (x, y) = self.torch_tip(s, p);
            warm(&mut c, x, y, 17.0, (255, 160, 70), 0.25 + 0.5 * lt.night);
        }

        if self.tale == 0 {
            self.paint_vine(&mut c, s);
            self.paint_seed(&mut c, s);
        } else {
            self.paint_girl(&mut c, s);
            self.paint_hair(&mut c, s);
        }
        self.paint_visitors(&mut c, s);
        if let Some(p) = self.dryad(s) {
            self.paint_dryad(&mut c, s, &p);
        }
        if let Some(p) = &man {
            self.paint_man(&mut c, s, p);
        }
        if let Some((x, y, a)) = flame {
            self.paint_fire(&mut c, x, y, a);
        }
        self.paint_specks(&mut c);
        Some(c)
    }

    /// Flowers near the top finish opening after the vine stops growing.
    fn bloom_extra(&self) -> f64 {
        match self.now() {
            Act::Arrive | Act::Plant | Act::Grow => 0.0,
            Act::Bloom => 0.2 * (self.act_t / 2.0).min(1.0),
            _ => 0.2,
        }
    }

    fn paint_window(&self, c: &mut Canvas, s: &Scene) {
        let (x, y) = s.window;
        let lamp = 0.35 + 0.65 * self.lt.night;
        for dy in -5..=4i32 {
            for dx in -3..=3i32 {
                if dy == -5 && dx.abs() > 1 || dy == -4 && dx.abs() > 2 {
                    continue;
                }
                let d = ((dx * dx + dy * dy) as f64).sqrt() / 6.0;
                let bars = self.tale == 0 && (dx == 0 || dy == -1);
                let glow = mix((255, 222, 140), (214, 130, 70), d);
                let room = mix((66, 50, 52), glow, lamp);
                c.set(x + dx, y + dy, if bars { self.lt.pal.lit((70, 52, 46)) } else { room });
            }
        }
    }

    fn paint_vine(&self, c: &mut Canvas, s: &Scene) {
        let grown = self.grown();
        let fire = self.fire();
        let last = (s.vine.len() - 1) as f64;
        let night = self.lt.night;
        let lum = |p: Rgb| mix(self.lt.pal.lit(p), p, 0.35 + 0.25 * night);
        for (i, n) in s.vine.iter().enumerate() {
            let t = i as f64 / last;
            if t > grown {
                break;
            }
            let (x, y) = (n.x.round() as i32, n.y.round() as i32);
            if t < fire {
                // Charred for a moment, then it falls away.
                let since = fire - t;
                if since < 0.16 && hash(i as i32, 1, 5) > since / 0.16 {
                    let hot = (1.0 - since / 0.05).max(0.0);
                    c.set(x, y, mix((34, 28, 32), (255, 130, 50), hot));
                }
                continue;
            }
            let thick = ((grown - t) * 5.0).min(1.0) * (1.0 - 0.5 * t);
            // A pulse of light runs up the stem.
            let pulse = (1.0 - ((t * 3.0 - self.time * 0.35).rem_euclid(1.0) - 0.5).abs() * 7.0).max(0.0);
            let stem = mix(lum((44, 142, 112)), (160, 255, 230), pulse * (0.25 + 0.35 * night));
            c.set(x, y, stem);
            c.set(x + 1, y, scale(stem, 0.72));
            if thick > 0.6 {
                c.set(x - 1, y, scale(stem, 0.88));
            }
        }
        for (i, n) in s.vine.iter().enumerate() {
            let t = i as f64 / last;
            if t < fire {
                continue;
            }
            let age = (grown + self.bloom_extra() - t) * 9.0;
            if age <= 0.0 {
                break;
            }
            let (x, y) = (n.x.round() as i32, n.y.round() as i32);
            if let Some(side) = n.leaf {
                let size = (age * 3.0).min(3.0 + hash(i as i32, 0, 2)) as i32;
                let nod = ((self.time * 1.3 + i as f64).sin() * 0.6).round() as i32;
                for k in 0..size {
                    let col = lum(if k == size - 1 { (150, 236, 170) } else { (64, 176, 116) });
                    c.set(x + side * (2 + k), y - k / 2 + if k > 1 { nod } else { 0 }, col);
                    if k > 0 && k < size - 1 {
                        c.set(x + side * (2 + k), y - k / 2 + 1, scale(col, 0.8));
                    }
                }
            }
            if let Some(f) = n.flower {
                let open = ((age - 0.45) / 0.8).clamp(0.0, 1.0);
                self.paint_flower(c, x, y, FLOWERS[f], open, i);
            }
        }
    }

    /// A crystal flower: a bright heart with pointed petals.
    fn paint_flower(&self, c: &mut Canvas, x: i32, y: i32, col: Rgb, open: f64, seed: usize) {
        if open <= 0.0 {
            return;
        }
        let col = mix(self.lt.pal.lit(col), col, 0.65);
        let r = 1 + (open * 2.2) as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                let far = dx.abs() + dy.abs();
                if far > r && !(dx.abs() == dy.abs() && dx.abs() < r) {
                    continue;
                }
                // Facets: lit from the upper left.
                let k = 1.05 - 0.13 * (dx + dy) as f64;
                c.set(x + dx, y + dy, scale(col, k.clamp(0.6, 1.4)));
            }
        }
        c.set(x, y, (255, 255, 244));
        let glint = (self.time * 0.7 + seed as f64 * 0.37).rem_euclid(3.0);
        if open > 0.9 && glint < 0.25 {
            for (dx, dy) in [(-r, -r), (-r - 1, -r), (-r, -r - 1), (-r + 1, -r), (-r, -r + 1)] {
                c.blend(x + dx, y + dy, (255, 255, 255), 0.9);
            }
        }
    }

    fn paint_seed(&self, c: &mut Canvas, s: &Scene) {
        let q = self.q();
        let a = match self.now() {
            Act::Ash => smoothstep(0.4, 0.8, q),
            Act::Arrive => 1.0,
            Act::Plant => 1.0,
            Act::Grow => 1.0 - smoothstep(0.0, 0.2, q),
            _ => return,
        };
        let beat = 0.7 + 0.3 * (self.time * 2.6).sin();
        let (x, y) = (s.foot.round() as i32, s.ground + 1);
        c.disk(x as f64, y as f64, 4.5, (120, 255, 220), 0.35 * a * beat);
        for (dx, dy) in [(0, 0), (0, -1), (-1, 0), (1, 0)] {
            c.blend(x + dx, y + dy, if dy == -1 { (250, 255, 240) } else { (130, 250, 214) }, a);
        }
    }

    fn paint_girl(&self, c: &mut Canvas, s: &Scene) {
        let (x, y) = s.window;
        let q = self.q();
        let act = self.now();
        let scared = act == Act::Burn && q > 0.3 && q < 0.85;
        let sad = act == Act::Ash && q < 0.6;
        let look = if act == Act::Torch || scared { 1 } else { ((self.time * 0.5).sin() * 1.4) as i32 };
        let bob = i32::from(scared && (self.time * 9.0) as i32 % 2 == 0);
        let y = y - bob;
        let skin = (250, 206, 172);
        for dx in -2..=2i32 {
            c.set(x + dx, y - 3, if dx.abs() == 2 { scale(HAIR, 0.86) } else { HAIR });
            for dy in -2..=1 {
                if dx.abs() == 2 {
                    c.set(x + dx, y + dy, scale(HAIR, 0.86));
                } else {
                    c.set(x + dx, y + dy, if dy == -2 { HAIR } else { skin });
                }
            }
        }
        for ex in [-1, 1] {
            let blink = (self.time * 0.35).rem_euclid(1.0) < 0.04;
            if !blink {
                c.set(x + ex, y - 1, if look > 0 && ex < 0 && !scared { (120, 84, 80) } else { (46, 60, 110) });
            }
        }
        if scared {
            c.set(x, y + 1, (150, 40, 50));
        } else if !sad {
            c.set(x, y + 1, (224, 110, 116));
        }
        for dx in -3..=3i32 {
            for dy in 2..=4 {
                c.set(x + dx, s.window.1 + dy, if dx.abs() == 3 { skin } else { (236, 110, 156) });
            }
        }
        // The sill, with flowers in a box.
        for dx in -5..=5i32 {
            c.set(x + dx, s.window.1 + 5, self.lt.pal.lit((150, 104, 70)));
        }
        if scared {
            for dy in [-9, -8, -7, -5] {
                c.set(x + 6, s.window.1 + dy, (255, 226, 90));
            }
        }
    }

    fn paint_hair(&self, c: &mut Canvas, s: &Scene) {
        let grown = self.grown();
        let len = ((s.ground - s.window.1 - 4).max(1) as f64 * grown) as i32;
        let night = self.lt.night;
        let full = (s.ground - s.window.1 - 4).max(1) as f64;
        let burning = self.now() == Act::Burn && self.q() < 0.76;
        for i in 0..=len {
            let f = i as f64 / full;
            let (x, y) = self.hair_at(s, f);
            let end = (len - i) as f64;
            let half = if end < 4.0 { 0.5 + end * 0.4 } else { 2.0 };
            for dx in -2..=2i32 {
                if dx.abs() as f64 > half {
                    continue;
                }
                // Plaited: the light crosses from side to side.
                let weave = ((i as f64 * 0.9).sin() * 1.6 - dx as f64).abs();
                let col = if weave < 0.8 { (255, 232, 140) } else if weave > 2.2 { (196, 134, 42) } else { HAIR };
                let mut col = mix(self.lt.pal.lit(col), col, 0.3 + 0.2 * night);
                if burning && end < 9.0 {
                    col = mix(col, (255, 120, 40), 0.8 * (1.0 - end / 9.0));
                } else if self.now() == Act::Ash && end < 2.0 && self.q() < 0.7 {
                    col = (60, 46, 40);
                }
                c.set(x.round() as i32 + dx, y.round() as i32, col);
            }
            // Ribbons and little flowers, a few steps apart.
            if i % 11 == 7 && end > 3.0 {
                let col = mix(self.lt.pal.lit(FLOWERS[(i / 11) as usize % 5]), FLOWERS[(i / 11) as usize % 5], 0.6);
                for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)] {
                    c.set(x.round() as i32 + dx, y.round() as i32 + dy, if dx == 0 && dy == 0 { (255, 252, 226) } else { col });
                }
            }
        }
    }

    /// Birds by day and fireflies by night, while the vine is in flower.
    fn paint_visitors(&self, c: &mut Canvas, s: &Scene) {
        let q = self.q();
        let here = match self.now() {
            Act::Grow => smoothstep(0.75, 1.0, q),
            Act::Bloom => 1.0,
            Act::Torch => 1.0 - smoothstep(0.35, 0.8, q),
            _ => return,
        };
        let t = self.time;
        let night = smoothstep(0.4, 0.8, self.lt.night);
        let mid = (s.top as f64 + s.ground as f64) / 2.0;
        let tall = (s.ground - s.top) as f64;
        if night > 0.0 {
            for i in 0..16 {
                let r = |k: u32| hash(i, 3, k);
                let x = s.cx + (r(1) - 0.5) * s.half * 6.0 + (t * (0.4 + r(2) * 0.4) + r(3) * TAU).sin() * 5.0;
                let y = mid + (r(4) - 0.35) * tall + (t * (0.5 + r(5) * 0.4) + r(6) * TAU).sin() * 3.5;
                let a = (0.5 + 0.5 * (t * 2.0 + r(7) * TAU).sin()).powi(2) * night * here;
                c.disk(x, y, 1.6, (200, 255, 120), 0.3 * a);
                c.put(x, y, (240, 255, 170), a);
            }
        }
        let day = 1.0 - night;
        if day > 0.3 {
            for i in 0..3 {
                // They circle the tower, and fly off when he comes.
                let a = t * 0.55 + i as f64 * 2.1;
                let off = (1.0 - here) * 60.0;
                let x = s.cx + a.cos() * (s.half + 13.0 + i as f64 * 4.0);
                let y = s.top as f64 + 6.0 + i as f64 * 7.0 + (a * 2.0).sin() * 3.0 - off;
                if a.sin() < 0.0 && (x - s.cx).abs() < s.half + 1.0 {
                    continue; // behind the tower
                }
                let wing = (t * 11.0 + i as f64).sin();
                let col = self.lt.pal.lit([(70, 130, 220), (226, 90, 76), (240, 190, 70)][i]);
                let dir = if a.sin() > 0.0 { -1 } else { 1 };
                let (x, y) = (x.round() as i32, y.round() as i32);
                for dx in -1..=1 {
                    c.set(x + dx, y, col);
                }
                c.set(x + dir * 2, y, (250, 180, 60));
                c.set(x + dir, y - 1, col);
                c.set(x - dir * 2, y, scale(col, 0.7));
                let up = if wing > 0.3 { -1 } else if wing < -0.3 { 1 } else { 0 };
                c.set(x, y + up, scale(col, 0.75));
                c.set(x - dir, y + up * 2, scale(col, 0.75));
            }
        }
    }

    fn person_light(&self) -> impl Fn(Rgb) -> Rgb + '_ {
        move |p| mix(self.lt.pal.lit(p), p, 0.25 + 0.22 * self.lt.night)
    }

    fn paint_dryad(&self, c: &mut Canvas, s: &Scene, p: &Person) {
        let lit = self.person_light();
        let col = |ch: u8| match ch {
            b'f' => Some((255, 130, 180)),
            b'h' => Some((58, 142, 78)),
            b'H' => Some((116, 200, 104)),
            b's' => Some((168, 214, 142)),
            b'e' => Some((40, 52, 40)),
            b'd' => Some((144, 96, 62)),
            b'D' => Some((196, 142, 88)),
            _ => None,
        };
        let sink = if p.kneel { 3 } else { 0 };
        let feet = s.ground;
        let x = p.x.round() as i32;
        draw_body(c, DRYAD_BODY, x, feet - 2 + sink, !p.right, &|ch| col(ch).map(&lit));
        if !p.kneel {
            legs(c, x, feet, self.stride(p), lit((168, 214, 142)));
        }
        let dir = if p.right { 1 } else { -1 };
        let skin = lit((168, 214, 142));
        let singing = !p.walking && !p.kneel;
        let hand = if p.kneel {
            [(2, 1), (3, 2), (4, 3)]
        } else if singing {
            let wave = i32::from((self.time * 2.2).sin() > 0.0);
            [(2, -4), (3, -5), (4, -6 - wave)]
        } else {
            [(2, -4), (2, -3), (3, -2)]
        };
        for (dx, dy) in hand {
            c.set(x + dir * dx, feet - 2 + dy, skin);
        }
        if singing {
            for (dx, dy) in [(-2, -4), (-3, -5), (-4, -6)] {
                c.set(x + dir * dx, feet - 2 + dy, skin);
            }
        }
    }

    /// Which foot is forward, for someone walking.
    fn stride(&self, p: &Person) -> i32 {
        if p.walking { ((p.x * 0.45).rem_euclid(2.0)) as i32 + 1 } else { 0 }
    }

    /// Where the torch burns.
    fn torch_tip(&self, s: &Scene, p: &Person) -> (f64, f64) {
        let dir = if p.right { 1.0 } else { -1.0 };
        if p.kneel {
            let q = smoothstep(0.1, 0.6, self.q());
            (p.x + dir * (5.0 + 2.0 * q), s.ground as f64 - 12.0 + 9.0 * q)
        } else {
            (p.x + dir * 5.0, s.ground as f64 - 13.0)
        }
    }

    fn paint_man(&self, c: &mut Canvas, s: &Scene, p: &Person) {
        let lit = self.person_light();
        let col = |ch: u8| match ch {
            b'c' => Some((96, 52, 58)),
            b'C' => Some((140, 74, 72)),
            b's' => Some((214, 162, 128)),
            b'e' => Some((40, 30, 34)),
            b'b' => Some((60, 44, 40)),
            _ => None,
        };
        let x = p.x.round() as i32;
        draw_body(c, MAN_BODY, x, s.ground - 2, p.right, &|ch| col(ch).map(&lit));
        legs(c, x, s.ground, self.stride(p), lit((50, 42, 50)));
        let dir = if p.right { 1.0 } else { -1.0 };
        let (tx, ty) = self.torch_tip(s, p);
        let hand = (p.x + dir * 3.0, s.ground as f64 - 7.0);
        for i in 0..=8 {
            let f = i as f64 / 8.0;
            c.put(hand.0 + (tx - hand.0) * f, hand.1 + (ty + 1.0 - hand.1) * f, lit((126, 84, 50)), 1.0);
        }
        c.put(hand.0, hand.1, lit((214, 162, 128)), 1.0);
        self.paint_fire(c, tx, ty, 0.32);
    }

    /// Flames that lick upwards from a point.
    fn paint_fire(&self, c: &mut Canvas, x: f64, y: f64, size: f64) {
        let h = (11.0 * size).max(2.0);
        let r = (4.2 * size).max(1.2);
        c.disk(x, y - h * 0.3, r * 2.2, (255, 130, 40), 0.11);
        for dy in 0..=h.ceil() as i32 {
            let f = dy as f64 / h;
            let lean = (self.time * 8.0 - dy as f64 * 0.8).sin() * 1.3 * f;
            let half = r * (1.0 - f).powf(0.7) * (0.75 + 0.5 * vnoise1(self.time * 10.0 - dy as f64 * 0.6, 8));
            for dx in -(r.ceil() as i32 + 1)..=r.ceil() as i32 + 1 {
                let d = dx.abs() as f64 / half.max(0.3);
                if d > 1.0 {
                    continue;
                }
                let heat = 1.0 - d * 0.6 - f * 0.55;
                let col = if heat > 0.62 { (255, 244, 180) } else if heat > 0.34 { (255, 186, 62) } else { (246, 92, 36) };
                c.put(x + dx as f64 + lean, y + 1.0 - dy as f64, col, 0.95);
            }
        }
    }

    fn paint_specks(&self, c: &mut Canvas) {
        for p in &self.specks {
            let k = p.age / p.life;
            let fade = (1.0 - k).powf(0.6);
            match p.kind {
                Kind::Smoke => c.disk(p.x, p.y, 1.2 + 2.0 * k, p.col, 0.4 * (1.0 - k)),
                Kind::Note => {
                    let (x, y) = (p.x.round() as i32, p.y.round() as i32);
                    for (dx, dy) in [(0, 0), (-1, 0), (0, -1), (0, -2), (0, -3), (1, -3), (2, -2)] {
                        c.blend(x + dx, y + dy, p.col, fade);
                    }
                }
                Kind::Shard => {
                    let glint = (p.age * 14.0) as i32 % 3 == 0;
                    c.put(p.x, p.y, if glint { (255, 255, 255) } else { p.col }, fade);
                    c.put(p.x + 1.0, p.y, scale(p.col, 0.7), fade * 0.8);
                }
                Kind::Sparkle => c.put(p.x, p.y, p.col, (k * PI).sin()),
                Kind::Ash => c.put(p.x, p.y, self.lt.pal.lit(p.col), fade),
                Kind::Ember => c.put(p.x, p.y, mix(p.col, (200, 50, 30), k), fade),
            }
        }
    }
}

fn ash(rng: &mut rand::rngs::ThreadRng, x: f64, y: f64) -> Speck {
    let g = rng.random_range(110..170u8);
    Speck {
        x: x + rng.random_range(-2.0..2.0),
        y,
        vx: 0.0,
        vy: rng.random_range(5.0..9.0),
        age: 0.0,
        life: rng.random_range(4.0..8.0),
        col: (g, g, g.saturating_add(6)),
        kind: Kind::Ash,
    }
}

/// Light falling on the land and tower. It brings out the colour of the
/// stone and grass instead of lying over it as haze.
fn shine(c: &mut Canvas, s: &Scene, x: f64, y: f64, r: f64, col: Rgb, a: f64) {
    let e = r.ceil() as i32;
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    for yy in (cy - e).max(0)..=(cy + e).min(s.h as i32 - 1) {
        for xx in (cx - e).max(0)..=(cx + e).min(s.w as i32 - 1) {
            let i = yy as usize * s.w + xx as usize;
            if !s.land.solid[i] {
                continue;
            }
            let d = (((xx - cx).pow(2) + (yy - cy).pow(2)) as f64).sqrt() / r;
            if d < 1.0 {
                let p = s.land.pix[i];
                let under = |a: u8, b: u8| (a as u32 * b as u32 / 255) as u8;
                let lit = (under(p.0, col.0), under(p.1, col.1), under(p.2, col.2));
                c.pix[i] = pixel::add(c.pix[i], lit, a * (1.0 - d).powf(1.3));
            }
        }
    }
}

/// Draw a figure 7 wide with its lowest row at `foot`, centred on `x`.
fn draw_body(c: &mut Canvas, rows: &[&str], x: i32, foot: i32, flip: bool, col: &dyn Fn(u8) -> Option<Rgb>) {
    for (i, row) in rows.iter().enumerate() {
        let y = foot - (rows.len() - 1 - i) as i32;
        for (j, ch) in row.bytes().enumerate() {
            if let Some(p) = col(ch) {
                let dx = j as i32 - 3;
                c.set(x + if flip { -dx } else { dx }, y, p);
            }
        }
    }
}

fn legs(c: &mut Canvas, x: i32, feet: i32, stride: i32, col: Rgb) {
    let (a, b) = match stride {
        1 => (-2, 2),
        2 => (0, 0),
        _ => (-1, 1),
    };
    c.set(x - 1, feet - 1, col);
    c.set(x + 1, feet - 1, col);
    c.set(x + a, feet, col);
    c.set(x + b, feet, col);
}

// ── The still picture ───────────────────────────────────────────────

fn make_scene(cols: u16, rows: u16, k: usize, w: usize, h: usize) -> Scene {
    let (wf, hf) = (w as f64, h as f64);
    let ground = (hf * 0.86).round() as i32;
    let hills = (hf * 0.62).max(1.0);
    // Off to one side on wide screens, clear of the sun and moon.
    let cx = (wf * (0.5 + 0.15 * smoothstep(60.0, 110.0, wf))).round();
    let half = (hf * 0.13).min(wf * 0.24).clamp(3.0, 12.0).round();
    let roof = (half * 1.55).round() as i32;
    let top = ((hf * 0.07) as i32 + roof).min(ground - 4);
    let window = (cx as i32, top + ((ground - top) as f64 * 0.20).max(7.0) as i32);
    let foot = (cx - half * 0.55).round();
    let mut l = Layer::new(w, h);
    paint_land(&mut l, hills, ground, cx);
    paint_tower(&mut l, cx as i32, half as i32, top, ground, roof, window);
    let vine = grow_path(cx, half, foot, ground as f64, top as f64, window.1 as f64);
    Scene { cols, rows, k, w, h, ground, cx, half, top, window, foot, hills, land: l, vine }
}

/// The way the vine climbs: from side to side up the wall, passing beside
/// the window, one node per pixel.
fn grow_path(cx: f64, half: f64, foot: f64, ground: f64, top: f64, window: f64) -> Vec<Node> {
    let rise = (ground - top).max(1.0);
    let amp = half * 0.86;
    // Phase chosen so it starts at the foot and is out at the edge by the window.
    let start = ((foot - cx) / amp).clamp(-1.0, 1.0).asin();
    let turns = (rise / 17.0).round().max(1.0);
    let at = (ground - window) / rise;
    let end = -PI * 0.5 - (turns - 1.0) * PI;
    let point = |f: f64| {
        let ph = start + (end - start) * (f / at.max(0.05)).min(1.0);
        let ph = if f > at { end - (f - at) / (1.0 - at).max(0.05) * 1.2 } else { ph };
        (cx + ph.sin() * amp, ground - f * rise)
    };
    let mut nodes: Vec<Node> = Vec::new();
    let mut last = (f64::NAN, f64::NAN);
    for i in 0..=2000 {
        let (x, y) = point(i as f64 / 2000.0);
        if last.0.is_nan() || (x - last.0).hypot(y - last.1) >= 1.0 {
            last = (x, y);
            let n = nodes.len();
            let side = if hash(n as i32, 0, 1) > 0.5 { 1 } else { -1 };
            nodes.push(Node { x, y, leaf: (n % 4 == 2).then_some(side), flower: (n % 13 == 9).then_some((n / 13) % FLOWERS.len()) });
        }
    }
    nodes
}

fn paint_land(l: &mut Layer, hills: f64, ground: i32, cx: f64) {
    let (w, h) = (l.w as i32, l.h as i32);
    let lawn = ground as f64 - (h - ground) as f64 * 0.45 - 3.0;
    for x in 0..w {
        let xf = x as f64;
        let far = hills - 2.0 - vnoise1(xf * 0.03, 11) * h as f64 * 0.13;
        // A wood behind the garden, one round treetop after another.
        let bump = |step: f64, seed: u32| {
            let i = (xf / step).floor();
            let mut y = f64::MAX;
            for j in -1..=1 {
                let n = i + j as f64;
                let r = step * (0.62 + 0.4 * hash(n as i32, 0, seed));
                let d = xf - (n + 0.5) * step;
                if d.abs() < r {
                    y = y.min(-(r * r - d * d).sqrt() * 1.25);
                }
            }
            y.min(0.0)
        };
        let wood = lawn - 3.0 + bump(9.0, 21) - vnoise1(xf * 0.05, 23) * 4.0;
        let hedge = lawn + 1.0 + bump(6.0, 31) * 0.6;
        for y in 0..h {
            let yf = y as f64;
            let col = if yf >= lawn + 1.0 {
                let d = (yf - lawn) / (h as f64 - lawn).max(1.0);
                let blade = hash(x, y, 41);
                let base = mix((92, 156, 82), (58, 116, 62), d);
                if blade > 0.93 { scale(base, 1.22) } else if blade < 0.1 { scale(base, 0.86) } else { base }
            } else if yf >= hedge {
                scale((52, 112, 66), 0.85 + 0.35 * hash(x / 2, y / 2, 33) - (yf - hedge) * 0.03)
            } else if yf >= wood {
                scale((46, 92, 72), 0.88 + 0.26 * hash(x / 2, y / 2, 25) - ((yf - wood) * 0.02).min(0.25))
            } else if yf >= far {
                mix((112, 146, 160), (92, 134, 132), ((yf - far) / 12.0).min(1.0))
            } else {
                continue;
            };
            l.set(x, y, col);
        }
    }
    // A path up to the tower door, and flowers in the grass.
    for y in ground..h {
        let d = (y - ground) as f64;
        let mid = cx + 2.0 + (d * 0.35).sin() * 2.0;
        let half = 2.6 + d * 0.55;
        for x in (mid - half) as i32..=(mid + half) as i32 {
            let stone = hash(x / 3, y / 2, 51);
            l.set(x, y, scale((176, 158, 128), 0.82 + 0.3 * stone));
        }
    }
    for i in 0..w / 4 {
        let x = (hash(i, 1, 61) * w as f64) as i32;
        let y = ground + 2 + (hash(i, 2, 61) * (h - ground - 3).max(1) as f64) as i32;
        if (x as f64 - cx).abs() < 4.0 + (y - ground) as f64 * 0.7 || y >= h - 1 {
            continue;
        }
        let col = [(250, 226, 120), (246, 150, 180), (240, 240, 250), (170, 150, 240)][i as usize % 4];
        l.set(x, y, col);
        l.set(x, y + 1, (70, 140, 74));
        if y > ground + 5 {
            l.set(x + 1, y, scale(col, 0.88));
        }
    }
}

fn paint_tower(l: &mut Layer, cx: i32, half: i32, top: i32, ground: i32, roof: i32, window: (i32, i32)) {
    // Round wall: lit from the left, with staggered stones.
    let stone = |x: i32, y: i32, half: i32| {
        let f = (x - cx) as f64 / half.max(1) as f64;
        let round = 0.98 - 0.12 * f - 0.36 * f * f + if f < -0.2 { 0.06 } else { 0.0 };
        let course = y.div_euclid(4);
        // Stones look narrower round the sides of the tower.
        let across = f.clamp(-0.99, 0.99).asin() * half as f64 + if course % 2 == 0 { 3.0 } else { 0.0 };
        let gap = y.rem_euclid(4) == 0 || across.rem_euclid(6.0) < 0.9;
        let tone = 0.92 + 0.18 * hash((across / 6.0).floor() as i32, course, 71);
        scale((186, 178, 172), round * if gap { 0.76 } else { tone })
    };
    for y in top..=ground {
        // The foot spreads out a little.
        let hw = half + (3 - (ground - y)).max(0).min(3) / 2;
        for x in cx - hw..=cx + hw {
            l.set(x, y, stone(x, y, hw));
        }
    }
    // A ledge under the roof, on little arches.
    for y in top..(top + 4).min(ground) {
        let hw = half + 2;
        for x in cx - hw..=cx + hw {
            if y == top + 3 && (x - cx).rem_euclid(4) < 2 {
                continue;
            }
            l.set(x, y, scale(stone(x, y, hw), if y == top { 1.12 } else if y == top + 3 { 0.7 } else { 1.0 }));
        }
    }
    // The roof: a tall cone of blue tiles with a flag.
    for i in 0..roof {
        let y = top - 1 - i;
        let hw = ((half + 3) as f64 * (1.0 - i as f64 / roof as f64).powf(1.15)).round() as i32;
        for x in cx - hw..=cx + hw {
            let f = (x - cx) as f64 / hw.max(1) as f64;
            let tile = if (i % 3 == 0) || (x + i / 3 * 2).rem_euclid(4) == 0 { 0.84 } else { 1.0 };
            l.set(x, y, scale((82, 104, 172), (1.06 - 0.38 * f) * tile));
        }
    }
    let tip = top - roof;
    for y in tip - 4..tip {
        l.set(cx, y, (120, 100, 80));
    }
    for (dx, dy) in [(1, -4), (2, -4), (3, -4), (1, -3), (2, -3)] {
        l.set(cx + dx, tip + dy, (232, 84, 92));
    }
    // Stone round the window, and the door.
    for dy in -6..=5i32 {
        for dx in -4..=4i32 {
            let arch = dx.abs() + (-3 - dy).max(0) * 2;
            if arch <= 6 && window.1 + dy < ground {
                l.set(window.0 + dx, window.1 + dy, if (dx + dy).rem_euclid(3) == 0 { (150, 140, 136) } else { (214, 204, 192) });
            }
        }
    }
    let dx0 = cx + (half as f64 * 0.2) as i32;
    if ground - window.1 > 22 {
        for dy in 0..9 {
            for dx in -3..=3i32 {
                if dy == 8 && dx.abs() > 1 || dy == 7 && dx.abs() > 2 {
                    continue;
                }
                let edge = dx.abs() == 3 || dy >= 7;
                let col = if edge { (132, 122, 118) } else if dx == 2 && dy == 3 { (240, 200, 90) } else if dx % 2 == 0 { (122, 80, 52) } else { (142, 96, 62) };
                l.set(dx0 + dx, ground - dy, col);
            }
        }
    }
}

impl Mode for CrystalVineMode {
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
        self.update_sky();
        if let Some(s) = &self.scene {
            pixel::drift_clouds(&mut self.clouds, dt, 1.5, s.w, s.hills as i32);
        }
        self.update_story(dt);
        self.update_specks(dt);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        match (&self.scene, self.paint()) {
            (Some(s), Some(c)) if (s.cols, s.rows) == (width, height) => c.enlarged(s.k, width as usize, height as usize * 2).to_half_blocks(),
            _ => blank(width as usize, height as usize),
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("story", "Story", STORIES, self.story),
            Param::slider("pace", "Story speed", 0.5, 3.0, 0.25, self.pace),
            Param::choice("time", "Time of day", CYCLE_TIMES, self.tod),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "story" => {
                self.story = (value.round() as usize).min(STORIES.len() - 1);
                // Start the chosen tale at once if the other one is showing.
                if self.story > 0 && self.tale != self.story - 1 {
                    self.begin(self.story - 1);
                }
            }
            "pace" => self.pace = value.clamp(0.5, 3.0),
            "time" => self.tod = (value.round() as usize).min(CYCLE_TIMES.len() - 1),
            _ => {}
        }
    }
}
