// ===== src/modes/rebirth_foes.rs =====
//
// What comes for Rebirth City: a giant lizard, a dragon, saucers, a tornado,
// a flood or an earthquake.
//
// Each `Foe` has a `fury`: below about 0.8 the city gets through it, above 1
// it is usually flattened. The foe moves, and damages the city only through
// `City::smash`, `City::blast` and `City::ignite`. Against the first three
// the army comes out, and enough hits send them away early.

use crate::modes::rebirth_city::{City, Kind};
use crate::pixel::{Canvas, Light, Rgb, hash, mix, scale, smoothstep};
use rand::RngExt;
use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};

pub const FOES: &[&str] = &["Any", "Giant lizard", "Dragon", "Saucers", "Tornado", "Flood", "Earthquake"];

struct Saucer {
    x: f64,
    y: f64,
    goal: f64,
    /// Seconds of beam left.
    beam: f64,
    hp: f64,
    seed: f64,
}

struct Tank {
    x: f64,
    stop: f64,
    dir: f64,
    reload: f64,
}

struct Copter {
    x: f64,
    y: f64,
    reload: f64,
    seed: f64,
}

struct Shell {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    left: f64,
}

pub struct Foe {
    kind: usize,
    fury: f64,
    age: f64,
    x: f64,
    y: f64,
    dir: f64,
    /// How far it has walked, for its legs.
    walked: f64,
    /// Counts down to the next breath, then through it (below 0).
    breath: f64,
    aim: (f64, f64),
    hp: f64,
    leaving: bool,
    /// Trips across the city still to make.
    trips: i32,
    trail: VecDeque<(f64, f64)>,
    saucers: Vec<Saucer>,
    tanks: Vec<Tank>,
    copters: Vec<Copter>,
    shells: Vec<Shell>,
    tick: f64,
}

/// Seconds the lizard breathes for.
const BREATH: f64 = 2.4;

impl Foe {
    pub fn new(kind: usize, fury: f64, army: bool, city: &City) -> Self {
        let mut rng = rand::rng();
        let dir = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
        let edge = if dir > 0.0 { -34.0 * city.unit } else { city.w + 34.0 * city.unit };
        let mut f = Foe {
            kind,
            fury,
            age: 0.0,
            x: edge,
            y: city.h * 0.25,
            dir,
            walked: 0.0,
            breath: 4.5,
            aim: (0.0, 0.0),
            hp: 10.0 + 34.0 * fury * fury,
            leaving: false,
            trips: (fury * 3.6).round().max(1.0) as i32,
            trail: VecDeque::new(),
            saucers: Vec::new(),
            tanks: Vec::new(),
            copters: Vec::new(),
            shells: Vec::new(),
            tick: 0.0,
        };
        if kind == 3 {
            for i in 0..(1.5 + fury * 3.5) as usize {
                f.saucers.push(Saucer { x: rng.random_range(0.0..city.w), y: -8.0 - i as f64 * 7.0, goal: rng.random_range(0.06..0.94) * city.w, beam: 0.0, hp: 3.0 + 6.0 * fury, seed: rng.random_range(0.0..TAU) });
            }
        }
        if army && kind <= 3 && city.w > 50.0 {
            for i in 0..(city.w / 45.0) as usize {
                let side = if kind == 1 { -dir } else if i % 2 == 0 { 1.0 } else { -1.0 };
                let from = if side > 0.0 { -10.0 - i as f64 * 12.0 } else { city.w + 10.0 + i as f64 * 12.0 };
                f.tanks.push(Tank { x: from, stop: (from + side * rng.random_range(30.0..70.0)).clamp(8.0, city.w - 8.0), dir: side, reload: 2.0 + i as f64 * 0.5 });
            }
            for i in 0..2 {
                f.copters.push(Copter { x: if dir > 0.0 { city.w + 14.0 } else { -14.0 }, y: city.h * (0.14 + 0.10 * i as f64), reload: 3.0 + i as f64, seed: i as f64 * 2.4 });
            }
        }
        f
    }

    /// The middle of the tornado, for what it carries.
    pub fn funnel(&self) -> Option<f64> {
        (self.kind == 4).then_some(self.x)
    }

    /// How dark the sky gets.
    pub fn storm(&self) -> f64 {
        match self.kind {
            4 => 0.95 * smoothstep(0.0, 3.0, self.age),
            5 => 0.75 * smoothstep(0.0, 3.0, self.age),
            _ => 0.0,
        }
    }

    /// Where the army should shoot.
    fn weak_spot(&self, city: &City, from: f64) -> Option<(f64, f64)> {
        let on = |x: f64| x > -4.0 && x < city.w + 4.0;
        match self.kind {
            1 => on(self.x).then(|| (self.x, city.ground as f64 - 25.0 * city.unit)),
            2 => on(self.x).then_some((self.x, self.y)),
            3 => self.saucers.iter().filter(|s| s.y > 0.0).min_by(|a, b| (a.x - from).abs().total_cmp(&(b.x - from).abs())).map(|s| (s.x, s.y)),
            _ => None,
        }
    }

    /// Move everything on by `dt`. True once it is over.
    pub fn update(&mut self, city: &mut City, dt: f64) -> bool {
        self.age += dt;
        self.tick += dt;
        let due = self.tick > 0.12;
        if due {
            self.tick = 0.0;
        }
        self.fight(city, dt);
        match self.kind {
            1 => self.lizard(city, dt, due),
            2 => self.dragon(city, dt),
            3 => self.invade(city, dt, due),
            4 => self.twist(city, dt, due),
            5 => self.flood(city, due),
            _ => self.quake(city, due),
        }
    }

    fn lizard(&mut self, city: &mut City, dt: f64, due: bool) -> bool {
        let mut rng = rand::rng();
        let u = city.unit;
        // A mild one is turned back before it gets far.
        let far = if self.dir > 0.0 { self.x / city.w } else { 1.0 - self.x / city.w };
        if !self.leaving && (self.hp <= 0.0 || (self.fury < 0.8 && far > 0.18 + self.fury * 0.45)) {
            self.leaving = true;
            self.dir = -self.dir;
        }
        self.breath -= dt;
        if self.breath <= 0.0 && !self.leaving && far > 0.0 && far < 0.95 {
            // Sweep the ray along the rooftops ahead.
            let q = -self.breath / BREATH;
            let reach = (18.0 + 70.0 * q * self.fury.min(1.2)) * u;
            let x = self.x + self.dir * reach;
            let y = city.roof_at(x, false).min(city.ground as f64 - 3.0) + 4.0 * u;
            self.aim = (x, y);
            if due {
                city.blast(x, y + rng.random_range(0.0..6.0) * u, (2.0 + 2.4 * self.fury) * u.max(0.5), false);
            }
            let (mx, my) = self.mouth(city);
            city.glows.push((mx, my, 13.0, 0.12, (110, 210, 255)));
            if q >= 1.0 {
                self.breath = 5.5 / self.fury.max(0.6);
            }
        } else {
            let v = if self.leaving { 13.0 } else { 6.5 } * u.max(0.4);
            let old = self.stride();
            self.x += self.dir * v * dt;
            self.walked += v * dt / u;
            if old != self.stride() && far > -0.1 && far < 1.1 {
                city.shake = city.shake.max(0.22);
                for _ in 0..4 {
                    city.throw(Kind::Smoke, self.x + rng.random_range(-6.0..6.0) * u, city.ground as f64, rng.random_range(-4.0..4.0), -1.0, 1.0, (160, 148, 136));
                }
            }
        }
        if due && !self.leaving {
            // It walks through whatever is in the way.
            for (dx, up, r) in [(9.0, 8.0, 6.0), (10.0, 20.0, 6.0), (6.0, 32.0, 5.0)] {
                let (dir, fury) = (self.dir, self.fury);
                city.smash(self.x + dir * dx * u, city.ground as f64 - up * u, r * u * (0.6 + 0.4 * fury), true, |rng, _, _| (Kind::Chunk, dir * rng.random_range(0.0..14.0), rng.random_range(-12.0..2.0)));
            }
        }
        let gone = if self.dir > 0.0 { self.x > city.w + 40.0 * u } else { self.x < -40.0 * u };
        gone && (self.leaving || self.age > 3.0)
    }

    fn stride(&self) -> i32 {
        (self.walked / 9.0) as i32
    }

    fn mouth(&self, city: &City) -> (f64, f64) {
        let u = city.unit;
        (self.x + self.dir * 15.0 * u, city.ground as f64 - 39.0 * u)
    }

    fn dragon(&mut self, city: &mut City, dt: f64) -> bool {
        let mut rng = rand::rng();
        let v = 34.0 * city.unit.max(0.5);
        self.x += self.dir * v * dt;
        let low = city.h * 0.24;
        self.y = low + (self.x * 0.045).sin() * 6.0 * city.unit;
        self.trail.push_front((self.x, self.y));
        self.trail.truncate(200);
        let over = self.x > 0.0 && self.x < city.w;
        // Fire comes in long breaths, and falls ahead of it.
        let breathing = over && !self.leaving && (self.age * 0.85).sin() > 0.35 - self.fury * 0.75;
        self.breath = if breathing { -1.0 } else { 1.0 };
        if breathing {
            let (hx, hy) = (self.x + self.dir * 7.0 * city.unit, self.y + 2.0);
            for _ in 0..3 {
                city.throw(Kind::Flame, hx, hy, self.dir * rng.random_range(26.0..48.0), rng.random_range(16.0..44.0), rng.random_range(0.5..1.0), (255, 180, 70));
            }
            city.glows.push((hx, hy, 14.0, 0.10, (255, 150, 60)));
            if rng.random_bool((dt * 7.0 * self.fury).min(1.0)) {
                let x = self.x + self.dir * rng.random_range(8.0..26.0) * city.unit;
                let y = city.roof_at(x, false) + rng.random_range(1.0..12.0) * city.unit;
                if y < city.ground as f64 {
                    city.blast(x, y, (1.6 + 2.2 * self.fury) * city.unit.max(0.5), false);
                    city.ignite(x, y);
                }
            }
        }
        self.leaving |= self.hp <= 0.0;
        let out = 46.0 * city.unit + 6.0;
        if self.x > city.w + out || self.x < -out {
            self.trips -= 1;
            if self.trips <= 0 || self.leaving {
                return true;
            }
            self.dir = -self.dir;
            self.x = self.x.clamp(-out, city.w + out);
        }
        false
    }

    fn invade(&mut self, city: &mut City, dt: f64, due: bool) -> bool {
        let mut rng = rand::rng();
        let stay = 14.0 + 16.0 * self.fury;
        let home = self.age > stay;
        for s in &mut self.saucers {
            let high = city.h * 0.17 + (self.age * 1.3 + s.seed).sin() * 2.0 + s.seed * 2.0 * city.unit;
            if home {
                s.beam = 0.0;
                s.y -= dt * (6.0 + (self.age - stay) * 26.0);
                continue;
            }
            s.y += (high - s.y) * (dt * 1.4).min(1.0);
            if s.beam > 0.0 {
                s.beam -= dt;
                if due {
                    // Pieces of the roof float up into the ship.
                    let (x, y) = (s.x, s.y);
                    let top = city.roof_at(x, false);
                    let r = (1.8 + 2.4 * self.fury) * city.unit.max(0.5);
                    city.smash(x + rng.random_range(-3.0..3.0) * city.unit, top + r * 0.6, r, false, |_, _, _| (Kind::Lifted(x, y + 2.0), 0.0, 0.0));
                }
                if s.beam <= 0.0 {
                    s.goal = rng.random_range(0.04..0.96) * city.w;
                }
            } else {
                let to = s.goal - s.x;
                s.x += to.signum() * (30.0 * dt).min(to.abs());
                if to.abs() < 1.0 && (s.y - high).abs() < 3.0 {
                    if city.roof_at(s.x, false) < city.ground as f64 - 4.0 {
                        s.beam = rng.random_range(2.0..3.4);
                    } else {
                        s.goal = rng.random_range(0.04..0.96) * city.w;
                    }
                }
            }
        }
        // Shot down: it drops onto the city.
        let mut crashed = Vec::new();
        self.saucers.retain(|s| {
            if s.hp <= 0.0 {
                crashed.push(s.x);
            }
            s.hp > 0.0 && s.y > -40.0
        });
        for x in crashed {
            let y = city.roof_at(x, false).min(city.ground as f64 - 2.0);
            city.blast(x, y, 5.0 * city.unit.max(0.5), false);
            city.shake = 0.5;
        }
        self.saucers.is_empty() && self.age > 4.0
    }

    fn twist(&mut self, city: &mut City, dt: f64, due: bool) -> bool {
        let mut rng = rand::rng();
        let ground = city.ground as f64;
        self.x += self.dir * (15.0 - 5.5 * self.fury) * city.unit.max(0.5) * dt * (1.0 + 0.7 * (self.age * 0.8).sin());
        let on = self.x > -10.0 && self.x < city.w + 10.0;
        if due && on {
            for _ in 0..3 {
                let up = rng.random_range(0.0..0.62) * city.h;
                let x = self.x + rng.random_range(-1.0..1.0) * (2.0 + up * 0.20);
                let r = (0.9 + 2.0 * self.fury) * city.unit.max(0.5);
                city.smash(x, ground - up, r, false, |rng, _, _| (Kind::Swirl(rng.random_range(0.0..1.0)), 0.0, 0.0));
            }
            for _ in 0..2 {
                let up = rng.random_range(0.0..5.0);
                city.throw(Kind::Swirl(rng.random_range(0.0..1.0)), self.x, ground - up, 0.0, 0.0, 6.0, (128, 112, 96));
            }
        }
        self.x > city.w + 40.0 || self.x < -40.0
    }

    fn flood(&mut self, city: &mut City, due: bool) -> bool {
        let mut rng = rand::rng();
        let top = (5.0 + 12.0 * self.fury) * city.unit;
        let stay = 10.0;
        // It pours in, stands a while and drains away.
        city.water = top * smoothstep(1.5, 6.0, self.age) * (1.0 - smoothstep(6.0 + stay, 14.0 + stay, self.age));
        if due && city.water > top * 0.4 && self.age < 6.0 + stay {
            // The current gnaws at the walls it reaches.
            let often = city.w / 145.0 * (0.18 + 1.25 * self.fury * self.fury);
            for _ in 0..often as usize + usize::from(rng.random_bool(often.fract())) {
                let x = rng.random_range(0.0..city.w);
                let y = city.ground as f64 - rng.random_range(0.0..1.0) * city.water;
                city.smash(x, y, (0.8 + 0.9 * self.fury) * city.unit.max(0.6), false, |rng, _, _| (Kind::Chunk, rng.random_range(4.0..12.0), -4.0));
            }
            for _ in 0..3 {
                let x = rng.random_range(0.0..city.w);
                city.throw(Kind::Water, x, city.ground as f64 - city.water, rng.random_range(0.0..8.0), rng.random_range(-14.0..-5.0), 2.0, (0, 0, 0));
            }
        }
        if self.age > 14.0 + stay {
            city.water = 0.0;
            return true;
        }
        false
    }

    fn quake(&mut self, city: &mut City, due: bool) -> bool {
        let mut rng = rand::rng();
        let long = 5.0 + 5.0 * self.fury;
        let hard = smoothstep(0.0, 1.5, self.age) * (1.0 - smoothstep(long - 1.0, long, self.age));
        city.shake = city.shake.max(hard * 0.9);
        if due && hard > 0.3 {
            for _ in 0..(city.w / 50.0 * (0.4 + 1.8 * self.fury)).ceil() as usize {
                let x = rng.random_range(0.0..city.w);
                let up = city.ground as f64 - city.roof_at(x, false);
                let y = city.ground as f64 - up * rng.random_range(0.0..1.0f64).powf(0.8);
                city.smash(x, y, (0.8 + 1.7 * self.fury) * city.unit.max(0.5), false, |rng, _, _| (Kind::Chunk, rng.random_range(-6.0..6.0), 0.0));
                city.throw(Kind::Smoke, x, city.ground as f64, rng.random_range(-3.0..3.0), -2.0, 1.6, (166, 152, 138));
            }
            if rng.random_bool(0.06) {
                let x = rng.random_range(0.0..city.w);
                city.ignite(x, city.ground as f64 - 4.0);
            }
        }
        self.age > long
    }

    // ── The army ────────────────────────────────────────────────────

    fn fight(&mut self, city: &mut City, dt: f64) {
        let mut rng = rand::rng();
        let ground = city.ground as f64;
        let over = self.leaving || (self.kind == 3 && self.saucers.is_empty());
        let mut fire = Vec::new();
        for i in 0..self.tanks.len() {
            let spot = self.weak_spot(city, self.tanks[i].x);
            let t = &mut self.tanks[i];
            let goal = if over { t.stop - t.dir * 400.0 } else { t.stop };
            let to = goal - t.x;
            t.x += to.signum() * (11.0 * dt).min(to.abs());
            t.reload -= dt;
            if let (Some(p), true, false) = (spot, t.reload < 0.0 && t.x > 0.0 && t.x < city.w, over) {
                t.reload = rng.random_range(1.3..2.4);
                fire.push((t.x, ground + 1.0, p));
            }
        }
        for i in 0..self.copters.len() {
            let spot = self.weak_spot(city, self.copters[i].x);
            let k = &mut self.copters[i];
            let goal = if over { city.w * 2.0 } else { spot.map_or(city.w * 0.5, |p| p.0 + if k.x > p.0 { 34.0 } else { -34.0 }) + (self.age * 0.7 + k.seed).sin() * 9.0 };
            k.x += (goal - k.x).clamp(-20.0, 20.0) * dt;
            k.y += ((self.age * 1.1 + k.seed).cos() * 2.0) * dt;
            k.reload -= dt;
            if let (Some(p), true, false) = (spot, k.reload < 0.0 && k.x > 0.0 && k.x < city.w, over) {
                k.reload = rng.random_range(0.9..1.8);
                fire.push((k.x, k.y + 2.0, p));
            }
        }
        for (x, y, p) in fire {
            let (tx, ty) = (p.0 + rng.random_range(-3.0..3.0), p.1 + rng.random_range(-4.0..4.0));
            let far = (tx - x).hypot(ty - y).max(1.0);
            self.shells.push(Shell { x, y, vx: (tx - x) / far * 75.0, vy: (ty - y) / far * 75.0, left: far / 75.0 });
            city.glows.push((x, y, 5.0, 0.4, (255, 220, 140)));
        }
        let mut hits = Vec::new();
        for s in &mut self.shells {
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.left -= dt;
            if s.left <= 0.0 {
                hits.push((s.x, s.y));
            }
        }
        self.shells.retain(|s| s.left > 0.0);
        for (x, y) in hits {
            self.hp -= 1.0;
            if let Some(s) = self.saucers.iter_mut().min_by(|a, b| (a.x - x).hypot(a.y - y).total_cmp(&(b.x - x).hypot(b.y - y))) {
                if (s.x - x).hypot(s.y - y) < 9.0 {
                    s.hp -= 1.0;
                }
            }
            for _ in 0..7 {
                let (a, v) = (rng.random_range(0.0..TAU), rng.random_range(4.0..16.0));
                city.throw(Kind::Spark, x, y, a.cos() * v, a.sin() * v, 0.4, (255, 220, 140));
            }
            city.glows.push((x, y, 6.0, 0.4, (255, 190, 100)));
        }
    }

    // ── Painting ────────────────────────────────────────────────────

    pub fn paint(&self, c: &mut Canvas, city: &City, lt: &Light) {
        match self.kind {
            1 => self.paint_lizard(c, city, lt),
            2 => self.paint_dragon(c, city, lt),
            3 => self.paint_saucers(c, city, lt),
            4 => self.paint_twister(c, city, lt),
            _ => {}
        }
        for t in &self.tanks {
            let (x, y) = (t.x.round() as i32, city.ground + 4);
            let green = lt.pal.lit((104, 122, 76));
            for dx in -4..=4 {
                c.set(x + dx, y, lt.pal.lit(if (dx + (t.x * 1.5) as i32).rem_euclid(2) == 0 { (44, 46, 44) } else { (74, 78, 70) }));
                c.set(x + dx, y - 1, green);
                if dx.abs() <= 2 {
                    c.set(x + dx, y - 2, scale(green, 1.12));
                }
            }
            let look = self.weak_spot(city, t.x).map_or(t.dir, |p| (p.0 - t.x).signum()) as i32;
            for i in 2..6 {
                c.set(x + look * i, y - 2 - i / 3, scale(green, 0.8));
            }
        }
        for k in &self.copters {
            let look = self.weak_spot(city, k.x).map_or(1.0, |p| (p.0 - k.x).signum()) as i32;
            let (x, y) = (k.x.round() as i32, k.y.round() as i32);
            let body = lt.pal.lit((92, 108, 88));
            for (dx, dy) in [(-1, 0), (0, 0), (1, 0), (-1, 1), (0, 1), (1, 1), (2, 1), (-2, 0), (-3, 0), (-4, 0), (-5, -1)] {
                c.set(x + dx * look, y + dy, body);
            }
            c.set(x + 2 * look, y, lt.pal.lit((150, 190, 210)));
            let spin = (self.age * 40.0 + k.seed).sin().abs() * 4.0 + 1.0;
            for dx in -(spin as i32)..=spin as i32 {
                c.blend(x + dx, y - 1, lt.pal.lit((190, 194, 200)), 0.75);
            }
            if (self.age * 2.0 + k.seed).fract() < 0.4 {
                c.set(x - 5 * look, y - 2, (255, 70, 60));
            }
        }
        for s in &self.shells {
            c.put(s.x, s.y, (255, 236, 170), 1.0);
            c.put(s.x - s.vx * 0.016, s.y - s.vy * 0.016, (255, 170, 80), 0.7);
        }
    }

    fn paint_lizard(&self, c: &mut Canvas, city: &City, lt: &Light) {
        let lit = |p| floodlit(lt, p);
        let u = city.unit;
        let (gx, gy, d) = (self.x, city.ground as f64 + 1.0, self.dir);
        let step = self.walked / 9.0 * PI;
        let bob = step.sin().abs() * 0.9;
        // Pixels ahead of its middle and up from the street.
        let at = |x: f64, up: f64| (gx + d * x * u, gy - (up + bob * smoothstep(4.0, 16.0, up)) * u);
        let skin = lit((78, 112, 92));
        let far = scale(skin, 0.70);
        let belly = lit((158, 164, 122));
        let charge = if self.leaving { 0.0 } else if self.breath <= 0.0 { 1.0 } else { smoothstep(1.4, 0.0, self.breath) };
        let r = |v: f64| v * u;

        let leg = |c: &mut Canvas, ph: f64, col: Rgb| {
            let (swing, lift) = (ph.cos() * 5.0, ph.sin().max(0.0) * 3.0);
            limb(c, at(-1.0, 16.0), r(5.6), at(1.5 + swing * 0.6, 8.0 + lift), r(3.9), col);
            limb(c, at(1.5 + swing * 0.6, 8.0 + lift), r(3.6), at(swing - 0.5, 2.0 + lift), r(2.6), col);
            limb(c, at(swing - 0.5, 1.6 + lift), r(1.9), at(swing + 4.5, 1.2 + lift), r(1.5), col);
        };
        leg(c, step + PI, far);
        limb(c, at(6.0, 28.0), r(1.9), at(11.5, 25.0), r(1.3), far);
        // The tail drags behind and sways.
        let wag = |i: f64| (self.age * 1.7 - i * 0.55).sin() * i * 0.42;
        let tail = |i: f64| at(-4.0 - i * 4.6, 13.5 - i * 1.9 + wag(i) + if i > 4.0 { (i - 4.0) * 1.3 } else { 0.0 });
        for i in (0..7).rev() {
            let i = i as f64;
            limb(c, tail(i), r(5.6 - i * 0.72), tail(i + 1.0), r(4.9 - i * 0.70), skin);
        }
        leg(c, step, skin);
        limb(c, at(-0.5, 16.0), r(7.4), at(3.0, 29.0), r(5.6), skin);
        limb(c, at(2.8, 15.0), r(4.4), at(5.8, 28.0), r(3.0), belly);
        limb(c, at(3.4, 30.0), r(4.6), at(7.0, 38.0), r(3.1), skin);
        // Head: the jaw drops when it breathes.
        let open = if self.breath <= 0.0 && !self.leaving { 2.6 } else { 0.5 + 0.4 * (self.age * 2.0).sin() };
        limb(c, at(8.5, 37.6 - open * 0.5), r(1.8), at(13.6, 37.0 - open), r(1.1), scale(skin, 0.86));
        limb(c, at(7.4, 40.0), r(3.3), at(14.4, 39.8), r(1.7), skin);
        limb(c, at(6.0, 27.5), r(2.2), at(10.0, 23.5), r(1.6), skin);
        limb(c, at(10.0, 23.5), r(1.5), at(13.5, 24.8 + (self.age * 3.0).sin()), r(1.1), skin);
        // Plates down its back, lighting up before the ray.
        let cold = lit((150, 172, 160));
        let hot = mix(cold, (120, 226, 255), charge);
        let back = [(4.0, 42.0, 2.0), (0.6, 36.0, 3.2), (-2.8, 30.5, 4.6), (-5.8, 24.0, 5.2), (-8.4, 17.6, 4.2)];
        for (x, up, tall) in back {
            tri(c, at(x + 1.6, up + 0.8), at(x - 1.6, up - 3.6), at(x - tall, up + tall * 0.75), hot);
        }
        for i in 1..6 {
            let (x, y) = tail(i as f64);
            c.disk(x - d * 0.6, y - r(5.4 - i as f64 * 0.7), r(1.1), hot, 1.0);
        }
        let eye = at(9.4, 41.0);
        c.put(eye.0, eye.1, (255, 226, 90), 1.0);
        if self.breath <= 0.0 && !self.leaving {
            let from = self.mouth(city);
            let (dx, dy) = (self.aim.0 - from.0, self.aim.1 - from.1);
            let n = dx.hypot(dy).max(1.0) as i32;
            for i in 0..=n {
                let q = i as f64 / n as f64;
                let wide = r(1.0 + 0.8 * q) + 0.5 * (self.age * 40.0 + i as f64).sin().abs();
                let (x, y) = (from.0 + dx * q, from.1 + dy * q);
                c.disk(x, y, wide + 1.2, (70, 170, 255), 0.35);
                c.disk(x, y, wide * 0.6, (226, 250, 255), 0.95);
            }
        }
    }

    fn paint_dragon(&self, c: &mut Canvas, city: &City, lt: &Light) {
        let lit = |p| floodlit(lt, p);
        let u = city.unit;
        let red = lit((190, 58, 48));
        let gold = lit((236, 172, 84));
        let step = 1.7 * u;
        // Points along its path, `step` pixels apart.
        let mut spine = Vec::new();
        let mut last = (f64::MAX, 0.0);
        for (i, &p) in self.trail.iter().enumerate() {
            if (p.0 - last.0).hypot(p.1 - last.1) >= step {
                spine.push((p.0, p.1 + (self.age * 5.0 - spine.len() as f64 * 0.35).sin() * u * (0.4 + 0.10 * spine.len() as f64).min(1.8), i));
                last = p;
            }
            if spine.len() > 26 {
                break;
            }
        }
        if spine.len() < 12 {
            return;
        }
        let flap = (self.age * 6.5).sin();
        let wing = |c: &mut Canvas, col: Rgb, lag: f64| {
            let root = (spine[8].0, spine[8].1 - u);
            let tip = (root.0 - self.dir * (7.0 + 4.0 * flap.abs()) * u, root.1 - (13.0 * (flap + lag) + 3.0) * u);
            let elbow = (root.0 + self.dir * 3.0 * u, root.1 - (8.0 * (flap + lag) + 3.0) * u);
            let low = (root.0 - self.dir * 14.0 * u, root.1 - (4.0 * (flap + lag) - 1.0) * u);
            tri(c, root, elbow, tip, col);
            tri(c, root, tip, low, scale(col, 0.84));
            limb(c, root, u, elbow, 0.8 * u, scale(red, 0.9));
            limb(c, elbow, 0.8 * u, tip, 0.5 * u, scale(red, 0.9));
        };
        wing(c, scale(mix(red, gold, 0.25), 0.62), 0.12);
        for i in (0..spine.len() - 1).rev() {
            let size = |i: usize| {
                let i = i as f64;
                u * if i < 4.0 { 1.5 + i * 0.12 } else if i < 11.0 { 2.0 + 1.5 * ((i - 4.0) / 7.0 * PI).sin() } else { (2.0 - (i - 11.0) * 0.12).max(0.4) }
            };
            let (a, b) = (spine[i], spine[i + 1]);
            limb(c, (a.0, a.1), size(i), (b.0, b.1), size(i + 1), red);
            c.put(a.0, a.1 + size(i) * 0.6, gold, 0.8);
            if i % 2 == 0 && i > 1 {
                c.put(a.0, a.1 - size(i) - 0.6, gold, 1.0);
            }
        }
        let end = spine[spine.len() - 1];
        tri(c, (end.0 + self.dir, end.1), (end.0 - self.dir * 4.0 * u, end.1 - 2.5 * u), (end.0 - self.dir * 4.0 * u, end.1 + 2.5 * u), gold);
        wing(c, mix(red, gold, 0.25), 0.0);
        // Head, jaw, horns and an eye.
        let (hx, hy) = (spine[0].0, spine[0].1);
        let f = |x: f64, y: f64| (hx + self.dir * x * u, hy + y * u);
        let open = if self.breath < 0.0 { 2.2 } else { 0.6 };
        limb(c, f(0.5, 0.0), 2.3 * u, f(6.0, 0.4), 1.2 * u, red);
        limb(c, f(1.0, 1.4), 1.1 * u, f(5.0, 1.2 + open), 0.7 * u, scale(red, 0.8));
        limb(c, f(-0.5, -1.6), 0.8 * u, f(-4.0, -4.0), 0.4 * u, gold);
        let eye = f(2.4, -1.0);
        c.put(eye.0, eye.1, (255, 240, 130), 1.0);
    }

    fn paint_saucers(&self, c: &mut Canvas, city: &City, lt: &Light) {
        let u = city.unit.max(0.45);
        for s in &self.saucers {
            if s.beam > 0.0 {
                let end = city.roof_at(s.x, false).max(s.y + 4.0) + 5.0 * u;
                for y in s.y as i32 + 2..end.min(city.ground as f64) as i32 {
                    let q = (y as f64 - s.y) / (end - s.y);
                    let half = (1.6 + 4.6 * q) * u;
                    for x in (s.x - half) as i32..=(s.x + half) as i32 {
                        let pulse = 0.20 + 0.10 * (y as f64 * 0.8 + self.age * 14.0).sin();
                        c.blend(x, y, (150, 255, 190), pulse + 0.10 * (1.0 - q));
                    }
                }
            }
            let (rx, ry) = (8.0 * u, 2.3 * u);
            let metal = lt.pal.lit((168, 176, 194));
            for y in -(5.0 * u) as i32..=ry as i32 + 1 {
                for x in -rx as i32 - 1..=rx as i32 + 1 {
                    let (xf, yf) = (x as f64, y as f64);
                    let (px, py) = (s.x as i32 + x, s.y as i32 + y);
                    let dome = (xf / (3.6 * u)).powi(2) + ((yf + 1.2 * u) / (3.4 * u)).powi(2);
                    if dome < 1.0 && yf < 0.0 {
                        c.set(px, py, mix((120, 226, 214), (226, 255, 246), if xf < 0.0 && yf < -2.0 * u { 0.75 } else { 0.15 }));
                    }
                    if (xf / rx).powi(2) + (yf / ry).powi(2) < 1.0 {
                        c.set(px, py, scale(metal, 1.12 - 0.22 * (yf / ry + 1.0) - 0.12 * xf / rx));
                    }
                }
            }
            for i in -2..=2 {
                let on = ((self.age * 5.0 + s.seed) as i32 + i).rem_euclid(3) == 0;
                c.put(s.x + i as f64 * 2.9 * u, s.y + 0.6 * u, if on { (255, 240, 140) } else { (200, 90, 110) }, 1.0);
            }
        }
    }

    fn paint_twister(&self, c: &mut Canvas, city: &City, lt: &Light) {
        let ground = city.ground;
        let dark = lt.pal.lit((104, 100, 110));
        let pale = lt.pal.lit((176, 170, 172));
        for y in 0..ground {
            let up = (ground - y) as f64;
            let wide = 2.0 + up * 0.20 + (up / ground as f64).powi(5) * 26.0;
            let mid = self.x + (up * 0.09 - self.age * 2.2).sin() * (1.0 + up * 0.05);
            for x in (mid - wide) as i32..=(mid + wide) as i32 {
                let q = (x as f64 - mid) / wide;
                // Bands of dust winding round it.
                let band = (q.clamp(-1.0, 1.0).asin() * 2.0 + up * 0.45 + self.age * 9.0).sin();
                let grain = hash(x, y, (self.age * 12.0) as u32);
                let a = (1.0 - q.abs()).max(0.0).powf(0.6) * (0.50 + 0.26 * band) + 0.10 * grain;
                c.blend(x, y, mix(dark, pale, 0.5 + 0.5 * band * (1.0 - q.abs())), a.clamp(0.0, 0.9));
            }
        }
        // Dust round its foot.
        for i in 0..12 {
            let a = self.age * 5.0 + i as f64 * TAU / 12.0;
            c.disk(self.x + a.cos() * 8.0 * city.unit, ground as f64 - 1.5 + a.sin() * 1.5, 1.8, pale, 0.35);
        }
    }
}

/// Searchlights keep the big ones in sight at night.
fn floodlit(lt: &Light, p: Rgb) -> Rgb {
    mix(lt.pal.lit(p), scale(p, 0.86), 0.42 * lt.night)
}

/// A rounded, shaded length of body from one point to another.
fn limb(c: &mut Canvas, a: (f64, f64), ra: f64, b: (f64, f64), rb: f64, col: Rgb) {
    let r = ra.max(rb) + 1.0;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = (dx * dx + dy * dy).max(1e-6);
    for y in (a.1.min(b.1) - r).floor() as i32..=(a.1.max(b.1) + r).ceil() as i32 {
        for x in (a.0.min(b.0) - r).floor() as i32..=(a.0.max(b.0) + r).ceil() as i32 {
            let (px, py) = (x as f64 - a.0, y as f64 - a.1);
            let t = ((px * dx + py * dy) / long).clamp(0.0, 1.0);
            let (ox, oy) = (px - dx * t, py - dy * t);
            let wide = (ra + (rb - ra) * t).max(0.45);
            let cover = (wide - ox.hypot(oy) + 0.5).clamp(0.0, 1.0);
            if cover > 0.0 {
                // Light from the upper left.
                let k = 0.98 - 0.26 * (ox * 0.5 + oy * 0.85) / wide;
                c.blend(x, y, scale(col, k), cover);
            }
        }
    }
}

fn tri(c: &mut Canvas, p: (f64, f64), q: (f64, f64), r: (f64, f64), col: Rgb) {
    let side = |a: (f64, f64), b: (f64, f64), x: f64, y: f64| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
    let (x0, x1) = (p.0.min(q.0).min(r.0), p.0.max(q.0).max(r.0));
    let (y0, y1) = (p.1.min(q.1).min(r.1), p.1.max(q.1).max(r.1));
    for y in y0.floor() as i32..=y1.ceil() as i32 {
        for x in x0.floor() as i32..=x1.ceil() as i32 {
            let (xf, yf) = (x as f64, y as f64);
            let (a, b, d) = (side(p, q, xf, yf), side(q, r, xf, yf), side(r, p, xf, yf));
            if (a >= 0.0 && b >= 0.0 && d >= 0.0) || (a <= 0.0 && b <= 0.0 && d <= 0.0) {
                c.set(x, y, col);
            }
        }
    }
}
