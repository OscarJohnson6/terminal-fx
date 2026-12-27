// ===== src/modes/castle_village.rs =====
//
// A walled town under its castle, and a day in the life of its people.
//
// `town.rs` lays the town out and paints it. This file is who lives there:
//
//   Role      a job: how someone looks and what they do at each hour
//   Villager  walks to an errand, does it for a while, picks the next one
//   Guard     walks the town wall
//   Event     a caravan, feast, parade, wedding or rain, one at a time
//   Watch     the camera of the close-up, following one person around
//
// A frame is painted in plain daylight colours first: ground, then
// buildings and people from back to front. Then the whole picture is lit
// at once: the time of day darkens it, and windows, torches and fires add
// warm light. So a lantern lights up whatever happens to be near it.
//
// Settings: view, time of day, day length, villagers, season, events.

use crate::color::ColorProvider;
use crate::fire::{self, Fire};
use crate::mode_base::{Mode, Param};
use crate::pixel::{
    self, blank, cycle_phase, hash, light_at, mix, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1, Canvas,
    Cloud, Layer, Light, Rgb, CYCLE_TIMES,
};
use crate::sprite::Sprite;
use crate::town::{stall_pic, Kind, Pic, Town, SKY, WATER, WINDOW, WINDOW_LIT, WINTER};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::TAU;

const VIEWS: &[&str] = &["Whole town", "Close-up", "Switch between"];
const SEASONS: &[&str] = &["Changing", "Spring", "Summer", "Autumn", "Winter"];
/// How many times bigger the close-up is.
const CLOSE: usize = 3;
const WALK: f64 = 6.5;
/// Seconds of each view when switching between them.
const TOWN_SECS: f64 = 35.0;
const CLOSE_SECS: f64 = 45.0;
const FADE: f64 = 0.5;

const WARM: Rgb = (255, 190, 104);
const GOLD: Rgb = (246, 204, 78);

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

fn pick<T: Copy>(rng: &mut ThreadRng, from: &[T]) -> T {
    from[rng.random_range(0..from.len())]
}

// ── People ──────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Farmer,
    Merchant,
    Smith,
    Baker,
    Child,
    Folk,
    Guard,
    // Only in events.
    King,
    Queen,
    Bride,
    Groom,
    Priest,
    Trader,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    None,
    Spear,
    Hammer,
    Hoe,
}

/// How someone looks. The table in `Role::outfit` is the only place to
/// change it.
#[derive(Clone, Copy)]
struct Outfit {
    /// Hat, or hair for those without one.
    top: Rgb,
    brim: bool,
    hair: Rgb,
    skin: Rgb,
    shirt: Rgb,
    apron: Option<Rgb>,
    legs: Rgb,
    dress: bool,
    small: bool,
    tool: Tool,
}

impl Role {
    fn outfit(self, seed: i32) -> Outfit {
        let r = |n: u32| hash(seed, 17, n);
        let of = |list: &[Rgb], n: u32| list[(r(n) * list.len() as f64) as usize];
        let hair = of(&[(92, 60, 38), (54, 42, 38), (206, 164, 90), (164, 84, 44), (188, 184, 180)], 1);
        let skin = of(&[(246, 208, 176), (228, 180, 142), (184, 130, 96), (134, 90, 66)], 2);
        let shirt = of(&[(196, 78, 70), (74, 118, 186), (96, 152, 88), (214, 164, 72), (142, 98, 168), (72, 156, 160), (212, 120, 76)], 3);
        let mut o = Outfit { top: hair, brim: false, hair, skin, shirt, apron: None, legs: (92, 74, 62), dress: r(4) > 0.5, small: false, tool: Tool::None };
        match self {
            Role::Farmer => (o.top, o.brim, o.shirt, o.tool) = ((240, 210, 110), true, (92, 150, 72), Tool::Hoe),
            Role::Merchant | Role::Trader => (o.top, o.shirt, o.apron) = (of(&[(222, 84, 152), (70, 176, 196), (240, 150, 50)], 5), of(&[(170, 72, 176), (222, 110, 48), (52, 142, 168)], 6), None),
            Role::Smith => (o.shirt, o.apron, o.dress, o.tool) = ((150, 92, 66), Some((58, 50, 52)), false, Tool::Hammer),
            Role::Baker => (o.top, o.shirt, o.apron, o.dress) = ((252, 250, 244), (240, 234, 222), Some((255, 252, 246)), false),
            Role::Child => o.small = true,
            Role::Folk => {}
            Role::Guard => (o.top, o.shirt, o.legs, o.dress, o.tool) = ((176, 184, 198), (204, 48, 48), (76, 76, 92), false, Tool::Spear),
            Role::King => (o.top, o.shirt, o.apron, o.dress) = (GOLD, (136, 58, 170), Some((250, 244, 234)), false),
            Role::Queen => (o.top, o.shirt, o.dress) = (GOLD, (176, 86, 200), true),
            Role::Bride => (o.top, o.shirt, o.dress) = ((255, 250, 250), (255, 250, 250), true),
            Role::Groom => (o.shirt, o.legs, o.dress) = ((52, 58, 92), (44, 46, 70), false),
            Role::Priest => (o.shirt, o.apron, o.dress) = ((84, 70, 64), Some((236, 226, 200)), true),
        }
        o
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Idle,
    Sell,
    Hammer,
    Dig,
    Play,
    Dance,
    Cheer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Face {
    Side,
    Front,
    Back,
}

/// Something to go and do.
struct Errand {
    /// The corner to walk to, then the spot next to it.
    node: usize,
    spot: (f64, f64),
    act: Act,
    secs: f64,
    inside: bool,
}

struct Villager {
    role: Role,
    look: Outfit,
    seed: i32,
    home: usize,
    /// Stall or field, for those who have one.
    place: usize,
    x: f64,
    y: f64,
    way: Vec<(f64, f64)>,
    act: Act,
    left: f64,
    going_in: bool,
    inside: bool,
    right: bool,
    face: Face,
    stride: f64,
    carry: Option<Rgb>,
}

impl Villager {
    fn new(role: Role, seed: i32, home: usize, place: usize, at: (f64, f64)) -> Self {
        Self {
            role,
            look: role.outfit(seed),
            seed,
            home,
            place,
            x: at.0,
            y: at.1,
            way: Vec::new(),
            act: Act::Idle,
            left: hash(seed, 1, 40) * 6.0,
            going_in: false,
            inside: true,
            right: seed % 2 == 0,
            face: Face::Front,
            stride: 0.0,
            carry: None,
        }
    }

    fn walking(&self) -> bool {
        !self.way.is_empty()
    }

    /// Set off on an errand.
    fn start(&mut self, e: Errand, town: &Town) {
        let near = (self.x - e.spot.0).hypot(self.y - e.spot.1);
        (self.act, self.left, self.going_in) = (e.act, e.secs, e.inside);
        if near < 0.6 {
            self.inside = e.inside;
            return;
        }
        self.inside = false;
        self.way = if near < 7.0 { Vec::new() } else { town.streets.way(self.x, self.y, e.node) };
        // Everyone keeps to their own part of the street.
        let (dx, dy) = ((hash(self.seed, 2, 41) - 0.5) * 2.0, (hash(self.seed, 3, 41) - 0.5) * 1.8);
        for p in &mut self.way {
            *p = (p.0 + dx, p.1 + dy);
        }
        self.way.push(e.spot);
        self.way.reverse();
    }

    fn walk(&mut self, dt: f64) {
        let Some(&(tx, ty)) = self.way.last() else { return };
        let speed = WALK * (0.8 + 0.4 * hash(self.seed, 4, 41)) * if self.act == Act::Play { 1.5 } else { 1.0 };
        let (dx, dy) = (tx - self.x, ty - self.y);
        let far = dx.hypot(dy);
        let step = speed * dt;
        self.stride += step;
        if dx.abs() > dy.abs() * 0.8 {
            (self.face, self.right) = (Face::Side, dx > 0.0);
        } else if far > 0.1 {
            self.face = if dy > 0.0 { Face::Front } else { Face::Back };
        }
        if far <= step {
            (self.x, self.y) = (tx, ty);
            self.way.pop();
            if self.way.is_empty() {
                self.inside = self.going_in;
                self.stride = 0.0;
                if self.act != Act::Play {
                    self.face = Face::Front;
                }
            }
        } else {
            self.x += dx / far * step;
            self.y += dy / far * step;
        }
    }
}

struct Guard {
    look: Outfit,
    /// The part of the wall it walks, as distances along `wall_walk`.
    from: f64,
    to: f64,
    at: f64,
    dir: f64,
    rest: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Beast {
    Dog,
    Sheep,
    Hen,
    Duck,
}

struct Animal {
    kind: Beast,
    x: f64,
    y: f64,
    goal: (f64, f64),
    /// Where it may go: middle and reach.
    home: (f64, f64),
    reach: (f64, f64),
    rest: f64,
    right: bool,
}

// ── Events ──────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Show {
    Caravan,
    Feast,
    Parade,
    Wedding,
    Rain,
}

#[derive(Clone, Copy)]
enum Actor {
    Person(Role),
    Cart(Rgb),
}

struct Event {
    show: Show,
    t: f64,
    secs: f64,
    /// The way a procession takes and how far its leader has come.
    path: Vec<(f64, f64)>,
    len: f64,
    lead: f64,
    /// Seconds a caravan still stays, and whether it is on its way out.
    stay: f64,
    leaving: bool,
    /// Who walks in it, how far back and how far to the side.
    cast: Vec<(Actor, f64, f64)>,
}

fn length(path: &[(f64, f64)]) -> f64 {
    path.windows(2).map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1)).sum()
}

/// The point `d` along a path and which way it goes there.
fn along(path: &[(f64, f64)], mut d: f64) -> ((f64, f64), (f64, f64)) {
    for p in path.windows(2) {
        let (dx, dy) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
        let l = dx.hypot(dy).max(1e-6);
        if d <= l {
            return ((p[0].0 + dx * d / l, p[0].1 + dy * d / l), (dx / l, dy / l));
        }
        d -= l;
    }
    (path.last().copied().unwrap_or((0.0, 0.0)), (0.0, 1.0))
}

impl Event {
    /// Where each of the cast is, those out of sight left out.
    fn places(&self) -> impl Iterator<Item = (usize, (f64, f64), (f64, f64))> + '_ {
        self.cast.iter().enumerate().filter_map(|(i, &(_, back, side))| {
            let d = if self.leaving { self.lead + back } else { self.lead - back };
            (d > 0.0 && d < self.len).then(|| {
                let ((x, y), (dx, dy)) = along(&self.path, d);
                // Side by side needs more room going across than up and down.
                (i, (x - dy * side, y + dx * side * 1.7), (dx, dy))
            })
        })
    }

    fn moving(&self) -> bool {
        self.leaving || self.stay <= 0.0 || self.lead < self.len - 0.1
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Puff {
    Smoke,
    Spark,
    Petal,
}

struct Bit {
    kind: Puff,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    age: f64,
    life: f64,
    col: Rgb,
}

// ── The scene ───────────────────────────────────────────────────────

/// The painted town at one zoom.
struct Art {
    z: usize,
    ground: Layer,
    pics: Vec<Pic>,
    /// Each stall, shut and open.
    stalls: Vec<[Pic; 2]>,
}

impl Art {
    fn new(town: &Town, z: usize, season: usize) -> Self {
        let stalls = town.stalls.iter().enumerate().map(|(i, &(x, y))| [stall_pic(x, y, i, false, z), stall_pic(x, y, i, true, z)]);
        Self { z, ground: town.paint_ground(z, season), stalls: stalls.collect(), pics: town.paint_pics(z, season) }
    }
}

struct Scene {
    cols: usize,
    rows: usize,
    /// Screen pixels for each pixel painted.
    k: usize,
    /// The painted picture. The town can be bigger than a tiny window.
    w: usize,
    h: usize,
    town: Town,
    season: usize,
    far: Art,
    near: Option<Art>,
    sky: Layer,
    sky_age: f64,
    people: Vec<Villager>,
    guards: Vec<Guard>,
    animals: Vec<Animal>,
}

/// Which part of the town the picture shows.
#[derive(Clone, Copy)]
struct Camera {
    z: f64,
    /// Its top-left corner in pixels.
    x: i32,
    y: i32,
}

impl Camera {
    fn at(&self, x: f64, y: f64) -> (i32, i32) {
        ((x * self.z).floor() as i32 - self.x, (y * self.z).floor() as i32 - self.y)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Villager(usize),
    Guard(usize),
    Event,
}

struct Watch {
    target: Target,
    /// How far the person is from the middle, in pixels. It shrinks to
    /// nothing, and the camera is placed from it, so both always move by
    /// the same whole pixels and the person never jitters.
    off: (f64, f64),
    out_of_sight: f64,
    since: f64,
}

pub struct CastleVillageMode {
    speed: f64,
    view: usize,
    time_of_day: usize,
    day_length: f64,
    villagers: usize,
    season: usize,
    events: bool,

    scene: Option<Scene>,
    light: Light,
    clouds: Vec<Cloud>,
    time: f64,
    phase: f64,
    day: usize,
    wet: f64,
    /// How far the town gate is up.
    gate: f64,
    event: Option<Event>,
    last_show: Option<Show>,
    next_event: f64,
    fire: Option<Fire>,
    bits: Vec<Bit>,
    called: bool,
    watch: Watch,
    close_now: bool,
    view_age: f64,
}

const FEAST_FIRE: fire::Settings = fire::Settings { size: 1.0, burn: 1.0, wind: 0.4, flames: 0 };

impl CastleVillageMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed: speed.max(0.1),
            view: 0,
            time_of_day: 0,
            day_length: 180.0,
            villagers: 40,
            season: 0,
            events: true,
            scene: None,
            light: light_at(0.05, 0.0),
            clouds: Vec::new(),
            time: 0.0,
            phase: 0.04,
            day: 0,
            wet: 0.0,
            gate: 1.0,
            event: None,
            last_show: None,
            next_event: 14.0,
            fire: None,
            bits: Vec::new(),
            called: false,
            watch: Watch { target: Target::Villager(0), off: (0.0, 0.0), out_of_sight: 99.0, since: 0.0 },
            close_now: false,
            view_age: 9.0,
        }
    }

    fn season_now(&self) -> usize {
        if self.season == 0 { self.day % 4 } else { self.season - 1 }
    }

    /// The hour the villagers live by. With a fixed time of day they stay
    /// busy with whatever people do around then.
    fn hour(&self) -> f64 {
        match self.time_of_day {
            1 => 0.12 + 0.26 * (1.0 - (self.phase * 2.0 - 1.0).abs()),
            2 => 0.49,
            3 => 0.57,
            _ => self.phase,
        }
    }

    fn build(&self, cols: usize, rows: usize) -> Scene {
        let mut rng = rand::rng();
        let (sw, sh) = (cols, rows * 2);
        let k = (sw as f64 / 150.0).min(sh as f64 / 84.0).round().max(1.0) as usize;
        let (w, h) = (sw.div_ceil(k), sh.div_ceil(k));
        let town = Town::new(w.max(34) as f64, h.max(46) as f64, &mut rng);
        let season = self.season_now();
        let mut s = Scene {
            cols,
            rows,
            k,
            w,
            h,
            season,
            far: Art::new(&town, 1, season),
            near: None,
            sky: Layer::new(town.w as usize, town.horizon.max(1.0) as usize + 1),
            sky_age: 99.0,
            people: Vec::new(),
            guards: Vec::new(),
            animals: Vec::new(),
            town,
        };
        s.fill_town(self.villagers, &mut rng);
        s
    }
}

impl Scene {
    fn fill_town(&mut self, count: usize, rng: &mut ThreadRng) {
        let t = &self.town;
        let count = count.min((t.w * t.h / 90.0) as usize).max(4);
        let homes: Vec<usize> = (0..t.houses.len()).filter(|&i| t.houses[i].kind != Kind::Church && t.houses[i].kind != Kind::Mill).collect();
        let mut roles = Vec::new();
        if t.find(Kind::Bakery).is_some() {
            roles.push(Role::Baker);
        }
        if t.find(Kind::Smithy).is_some() {
            roles.push(Role::Smith);
        }
        for _ in 0..t.stalls.len().min(count / 5) {
            roles.push(Role::Merchant);
        }
        let mut i = 0;
        while roles.len() < count {
            roles.push([Role::Folk, Role::Farmer, Role::Folk, Role::Child, Role::Folk, Role::Farmer][i % 6]);
            i += 1;
        }
        let (mut stall, mut field) = (0, 0);
        self.people = roles
            .into_iter()
            .take(count)
            .map(|role| {
                let home = match role {
                    Role::Baker => t.find(Kind::Bakery).unwrap_or(0),
                    Role::Smith => t.find(Kind::Smithy).unwrap_or(0),
                    _ => homes[rng.random_range(0..homes.len())],
                };
                let place = match role {
                    Role::Merchant => {
                        stall += 1;
                        stall - 1
                    }
                    Role::Farmer => {
                        field += 1;
                        (field - 1) % t.fields.len().max(1)
                    }
                    _ => 0,
                };
                Villager::new(role, rng.random_range(0..99_999), home, place, door_spot(t, home))
            })
            .collect();

        // Guards on the wall, kept off the gatehouse.
        let walk = t.wall_walk();
        let side = walk[1].1 - walk[0].1;
        let whole = length(&walk);
        let (gl, gr) = (side + t.main - 9.0 - t.left, side + t.main + 9.0 - t.left);
        let parts = [(3.0, side - 1.0), (side + 4.0, gl), (gr, whole - side - 4.0), (whole - side + 1.0, whole - 3.0)];
        self.guards = parts
            .iter()
            .filter(|p| p.1 - p.0 > 4.0)
            .map(|&(from, to)| Guard { look: Role::Guard.outfit(rng.random_range(0..999)), from, to, at: rng.random_range(from..to), dir: 1.0, rest: 0.0 })
            .collect();

        let mut beasts = vec![(Beast::Dog, (t.main, t.rows[0] + 6.0), (t.square, 5.0))];
        for f in t.fields.iter().filter(|f| f.pasture) {
            let (rx, ry) = ((f.x1 - f.x0) / 2.0 - 2.0, (f.y1 - f.y0) / 2.0 - 0.8);
            for _ in 0..5 {
                beasts.push((Beast::Sheep, ((f.x0 + f.x1) / 2.0, (f.y0 + f.y1) / 2.0 + 0.8), (rx.max(1.0), ry.max(0.6))));
            }
        }
        for _ in 0..(t.houses.len() / 6).max(1) {
            let h = homes[rng.random_range(0..homes.len())];
            let (x, y) = door_spot(t, h);
            for _ in 0..2 {
                beasts.push((Beast::Hen, (x + 3.0, y + 0.5), (3.0, 1.0)));
            }
        }
        for _ in 0..3 {
            let x = if chance(rng, 0.5) { t.w * 0.3 } else { t.w * 0.78 };
            beasts.push((Beast::Duck, (x, t.river), (t.w * 0.14, 1.3)));
        }
        self.animals = beasts
            .into_iter()
            .map(|(kind, home, reach)| Animal { kind, x: home.0 + rng.random_range(-reach.0..reach.0), y: home.1, goal: home, home, reach, rest: 0.0, right: chance(rng, 0.5) })
            .collect();
    }
}

fn door_spot(t: &Town, house: usize) -> (f64, f64) {
    let h = &t.houses[house];
    (h.door_x() + 0.8, h.y + 0.6)
}

/// Somewhere free in the market square.
fn square_spot(t: &Town, rng: &mut ThreadRng) -> (f64, f64) {
    let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
    let y = pick(rng, &t.rows) + rng.random_range(-1.0..1.6);
    (t.main + side * rng.random_range(4.0..t.square), y)
}

/// Where the feast's fire burns.
fn fire_spot(t: &Town) -> (f64, f64) {
    (t.main, (t.rows[0] + t.rows[1]) / 2.0 + 1.5)
}

/// How wide the dance round it is.
fn ring(t: &Town) -> (f64, f64) {
    let k = (t.square / 16.0).min(1.0);
    (9.0 * k, 4.2 * k)
}

// ── What people do ──────────────────────────────────────────────────

impl Villager {
    fn inside(t: &Town, house: usize, secs: f64) -> Errand {
        Errand { node: t.houses[house].door, spot: door_spot(t, house), act: Act::Idle, secs, inside: true }
    }

    fn near_square(t: &Town, act: Act, secs: f64, rng: &mut ThreadRng) -> Errand {
        let spot = square_spot(t, rng);
        Errand { node: t.streets.nearest(spot.0, spot.1), spot, act, secs, inside: false }
    }

    /// The next thing to do at `hour`: 0 is dawn, 0.5 sunset, 0.6 to 0.9
    /// the night.
    fn choose(&mut self, t: &Town, hour: f64, show: Option<Show>, rng: &mut ThreadRng) -> Errand {
        let secs = rng.random_range(4.0..10.0);
        let home = Self::inside(t, self.home, secs);
        let indoors = |kind: Kind| t.find(kind).map(|i| Self::inside(t, i, secs));
        self.carry = None;
        let day = |from: f64, to: f64| hour > from && hour < to;

        match show {
            Some(Show::Rain) => {
                return if self.role == Role::Folk && chance(rng, 0.4) { indoors(Kind::Tavern).unwrap_or(home) } else { home };
            }
            Some(Show::Feast) => {
                let (x, y) = fire_spot(t);
                let (rx, ry) = ring(t);
                let a = hash(self.seed, 5, 42) * TAU;
                let spot = (x + a.cos() * rx, y + a.sin() * ry);
                return Errand { node: t.streets.nearest(x, y), spot, act: Act::Dance, secs, inside: false };
            }
            Some(_) if !matches!(self.role, Role::Farmer | Role::Merchant) && hash(self.seed, 6, 42) < 0.8 => {
                return Self::near_square(t, Act::Cheer, secs, rng);
            }
            _ => {}
        }

        match self.role {
            Role::Baker if hour > 0.88 || hour < 0.44 => {
                if day(0.05, 0.4) && chance(rng, 0.3) {
                    // A breath of air by the door.
                    let (x, y) = door_spot(t, self.home);
                    return Errand { node: t.houses[self.home].door, spot: (x + 1.8, y + 0.4), act: Act::Idle, secs, inside: false };
                }
                home
            }
            Role::Smith if day(0.04, 0.46) => {
                let (x, y) = door_spot(t, self.home);
                Errand { node: t.houses[self.home].door, spot: (x + 0.6, y + 0.2), act: Act::Hammer, secs: secs * 2.0, inside: false }
            }
            Role::Merchant if day(0.03, 0.47) => {
                let (x, y) = t.stalls[self.place];
                Errand { node: t.streets.nearest(x, y), spot: (x, y - 1.4), act: Act::Sell, secs: secs * 2.0, inside: false }
            }
            Role::Farmer if day(0.01, 0.44) && !t.fields.is_empty() => {
                if hour > 0.12 && chance(rng, 0.10) {
                    // Take something to the mill, or to market.
                    self.carry = Some((226, 190, 96));
                    return indoors(Kind::Mill).unwrap_or_else(|| Self::near_square(t, Act::Idle, secs, rng));
                }
                let f = &t.fields[self.place];
                let spot = (rng.random_range(f.x0..f.x1), rng.random_range(f.y0 + 1.0..(f.y1 - 0.5).max(f.y0 + 1.5)));
                Errand { node: t.streets.nearest(spot.0, t.farms + 1.5), spot, act: Act::Dig, secs, inside: false }
            }
            Role::Child if day(0.08, 0.45) => Self::near_square(t, Act::Play, rng.random_range(0.0..1.2), rng),
            Role::Folk if day(0.04, 0.47) => match rng.random_range(0.0..1.0) {
                r if r < 0.42 && !t.stalls.is_empty() => {
                    let (x, y) = pick(rng, &t.stalls);
                    self.carry = Some(pick(rng, &[(222, 66, 52), (226, 178, 96), (118, 172, 66), (196, 204, 214)]));
                    let spot = (x + rng.random_range(-2.5..2.5), y + rng.random_range(1.2..2.2));
                    Errand { node: t.streets.nearest(x, y), spot, act: Act::Idle, secs, inside: false }
                }
                r if r < 0.54 => {
                    let (x, y) = t.well;
                    self.carry = Some((130, 180, 224));
                    Errand { node: t.streets.nearest(x, y), spot: (x + rng.random_range(-2.0..2.0), y + 1.2), act: Act::Idle, secs, inside: false }
                }
                r if r < 0.64 => indoors(Kind::Church).unwrap_or(home),
                r if r < 0.74 => indoors(Kind::Bakery).unwrap_or(home),
                r if r < 0.86 => home,
                _ => Self::near_square(t, Act::Idle, secs, rng),
            },
            Role::Child => home,
            _ if day(0.42, 0.64) => match rng.random_range(0.0..1.0) {
                r if r < 0.45 => indoors(Kind::Tavern).unwrap_or(home),
                r if r < 0.65 => Self::near_square(t, Act::Idle, secs, rng),
                _ => home,
            },
            _ => home,
        }
    }
}

impl CastleVillageMode {
    /// Everyone who is not busy walking looks up and decides afresh.
    fn call_everyone(&mut self, within: f64, rng: &mut ThreadRng) {
        if let Some(s) = &mut self.scene {
            for v in &mut s.people {
                v.left = v.left.min(rng.random_range(0.0..within));
                if v.walking() && !v.inside {
                    v.way.clear();
                }
            }
        }
    }

    fn update_people(&mut self, dt: f64, rng: &mut ThreadRng) {
        let hour = self.hour();
        let show = self.event.as_ref().map(|e| e.show);
        let turn = self.time * 0.45;
        let Some(s) = &mut self.scene else { return };
        let mut sparks = Vec::new();
        for v in &mut s.people {
            if v.walking() {
                v.walk(dt);
                continue;
            }
            v.left -= dt;
            if v.left <= 0.0 {
                let e = v.choose(&s.town, hour, show, rng);
                v.start(e, &s.town);
                continue;
            }
            match v.act {
                Act::Dance if show == Some(Show::Feast) => {
                    // Round the fire, slowly closing the gaps.
                    let (x, y) = fire_spot(&s.town);
                    let (rx, ry) = ring(&s.town);
                    let a = hash(v.seed, 5, 42) * TAU + turn;
                    let r = 1.0 + 0.45 * (hash(v.seed, 7, 42) * 3.0).floor() / 2.0;
                    let goal = (x + a.cos() * rx * r, y + a.sin() * ry * r);
                    let (dx, dy) = (goal.0 - v.x, goal.1 - v.y);
                    let step = (WALK * dt / dx.hypot(dy).max(0.01)).min(1.0);
                    v.x += dx * step;
                    v.y += dy * step;
                    v.right = dx > 0.0;
                    v.stride += dt * 5.0;
                    v.left = v.left.max(1.0);
                }
                Act::Dance => v.left = 0.0,
                Act::Hammer => {
                    v.face = Face::Side;
                    v.right = true;
                    // The hammer comes down once a second.
                    if (self.time + dt).floor() > self.time.floor() {
                        for _ in 0..4 {
                            sparks.push(Bit { kind: Puff::Spark, x: v.x + 2.0, y: v.y - 1.0, vx: rng.random_range(-3.0..4.0), vy: rng.random_range(-6.0..-2.0), age: 0.0, life: 0.45, col: (255, 210, 110) });
                        }
                    }
                }
                Act::Dig => {
                    v.face = Face::Side;
                }
                _ => {}
            }
        }
        self.bits.append(&mut sparks);

        for g in &mut s.guards {
            if g.rest > 0.0 {
                g.rest -= dt;
                continue;
            }
            g.at += g.dir * 3.2 * dt;
            if g.at >= g.to || g.at <= g.from {
                g.at = g.at.clamp(g.from, g.to);
                g.dir = -g.dir;
                g.rest = rng.random_range(1.0..5.0);
            }
        }

        // The dog runs after the first child that is out.
        let child = s.people.iter().find(|v| v.role == Role::Child && !v.inside).map(|v| (v.x - 2.0, v.y + 0.4));
        for a in &mut s.animals {
            if a.kind == Beast::Dog {
                if let Some(c) = child {
                    if (c.0 - a.goal.0).hypot(c.1 - a.goal.1) > 3.0 {
                        (a.goal, a.rest) = (c, 0.0);
                    }
                }
            }
            if a.rest > 0.0 {
                a.rest -= dt;
                continue;
            }
            let (dx, dy) = (a.goal.0 - a.x, a.goal.1 - a.y);
            let far = dx.hypot(dy);
            let step = dt * match a.kind {
                Beast::Dog => 9.5,
                Beast::Sheep => 1.0,
                Beast::Hen => 2.5,
                Beast::Duck => 1.6,
            };
            if far <= step.max(0.05) {
                a.rest = rng.random_range(0.5..5.0);
                a.goal = (a.home.0 + rng.random_range(-a.reach.0..=a.reach.0), a.home.1 + rng.random_range(-a.reach.1..=a.reach.1));
            } else {
                a.x += dx / far * step;
                a.y += dy / far * step;
                if dx.abs() > 0.3 {
                    a.right = dx > 0.0;
                }
            }
        }
    }

    // ── Events ──

    fn start_event(&mut self, show: Show, rng: &mut ThreadRng) {
        let Some(s) = &self.scene else { return };
        let t = &s.town;
        let mut e = Event { show, t: 0.0, secs: 32.0, path: Vec::new(), len: 0.0, lead: 0.0, stay: 0.0, leaving: false, cast: Vec::new() };
        let main = |y: f64| (t.main, y);
        let (first, last) = (t.rows[0], t.rows[t.rows.len() - 1]);
        let person = Actor::Person;
        match show {
            Show::Rain => e.secs = rng.random_range(22.0..34.0),
            Show::Feast => {
                e.secs = 42.0;
                self.fire = Some(Fire::new(9 * CLOSE, 9 * CLOSE, &FEAST_FIRE));
            }
            Show::Caravan => {
                e.path = vec![main(t.h + 9.0), main(first + 5.0)];
                e.stay = 20.0;
                e.cast = vec![(person(Role::Trader), 0.0, 0.0), (Actor::Cart((236, 226, 204)), 8.0, 0.0), (Actor::Cart((196, 116, 84)), 22.0, 0.0), (person(Role::Trader), 31.0, 0.8), (person(Role::Guard), 33.0, -1.0)];
            }
            Show::Parade => {
                let x = t.main + if chance(rng, 0.5) { 1.0 } else { -1.0 } * (t.square + 1.5);
                e.path = vec![main(first - 3.0), main(last), (x, last), (x, first), main(first), main(first - 3.0)];
                e.cast = vec![(person(Role::Guard), 0.0, -1.2), (person(Role::Guard), 0.0, 1.2), (person(Role::King), 4.0, -0.9), (person(Role::Queen), 4.0, 1.1)];
                e.cast.push((Actor::Cart((146, 70, 178)), 13.0, 0.0));
                for i in 0..3 {
                    let back = 22.0 + 3.5 * i as f64;
                    e.cast.push((person(Role::Guard), back, -1.2));
                    e.cast.push((person(Role::Guard), back, 1.2));
                }
            }
            Show::Wedding => {
                let Some(church) = t.find(Kind::Church) else { return };
                let to = t.find(Kind::Tavern).unwrap_or(0);
                let (cx, cy) = door_spot(t, church);
                e.path = vec![(cx, cy)];
                e.path.extend(t.streets.way(cx, cy, t.streets.nearest(t.main, first)));
                e.path.extend(t.streets.way(t.main, first, t.streets.nearest(t.main, last)));
                e.path.extend(t.streets.way(t.main, last, t.houses[to].door));
                e.path.push(door_spot(t, to));
                e.cast = vec![(person(Role::Bride), 0.0, -0.8), (person(Role::Groom), 0.0, 1.0), (person(Role::Priest), 4.0, 0.0)];
                for i in 0..6 {
                    e.cast.push((person(if i == 2 { Role::Child } else { Role::Folk }), 7.0 + 2.2 * i as f64, if i % 2 == 0 { -0.8 } else { 0.9 }));
                }
            }
        }
        e.len = length(&e.path);
        self.last_show = Some(show);
        self.event = Some(e);
        self.call_everyone(if show == Show::Rain { 2.0 } else { 7.0 }, rng);
    }

    fn update_events(&mut self, dt: f64, rng: &mut ThreadRng) {
        let hour = self.hour();
        let Some(e) = &mut self.event else {
            if !self.events {
                return;
            }
            self.next_event -= dt;
            if self.next_event <= 0.0 {
                self.next_event = 4.0;
                let mut can = Vec::new();
                for (show, from, to) in [(Show::Caravan, 0.03, 0.34), (Show::Parade, 0.06, 0.40), (Show::Wedding, 0.08, 0.40), (Show::Feast, 0.46, 0.60), (Show::Feast, 0.46, 0.60), (Show::Rain, 0.0, 0.56)] {
                    if hour > from && hour < to && self.last_show != Some(show) {
                        can.push(show);
                    }
                }
                if !can.is_empty() {
                    let show = pick(rng, &can);
                    self.start_event(show, rng);
                }
            }
            return;
        };
        e.t += dt;
        let over = match e.show {
            Show::Rain | Show::Feast => e.t > e.secs,
            _ => {
                let end = e.cast.iter().map(|c| c.1).fold(0.0, f64::max);
                if !e.leaving && e.stay > 0.0 && e.lead >= e.len {
                    // Stop just short of the end, where they still show.
                    e.lead = e.len - 1e-3;
                }
                if !e.leaving && e.stay > 0.0 && e.lead >= e.len - 2e-3 {
                    e.stay -= dt;
                    if e.stay <= 0.0 {
                        // Turn round. The last in line now goes first.
                        e.path.reverse();
                        for c in &mut e.cast {
                            c.2 = -c.2;
                        }
                        (e.leaving, e.lead) = (true, 0.0);
                    }
                } else {
                    let pace = if e.show == Show::Caravan { 5.5 } else { 4.2 };
                    e.lead += pace * dt;
                }
                if e.leaving { e.lead > e.len } else { e.stay <= 0.0 && e.lead - end > e.len }
            }
        };
        if e.show == Show::Wedding && chance(rng, 14.0 * dt) {
            if let Some((_, (x, y), _)) = e.places().next() {
                let col = pick(rng, &[(255, 196, 214), (255, 244, 240), (250, 150, 178)]);
                self.bits.push(Bit { kind: Puff::Petal, x: x + rng.random_range(-4.0..4.0), y: y - 6.0, vx: rng.random_range(-1.0..1.0), vy: 2.2, age: 0.0, life: 2.4, col });
            }
        }
        if over {
            if e.show == Show::Feast {
                self.fire = None;
            }
            self.event = None;
            self.next_event = rng.random_range(12.0..30.0);
            self.call_everyone(6.0, rng);
        }
    }

    // ── The close-up's camera ──

    /// Where someone stands in town units, if they are out.
    fn target_at(&self, target: Target) -> Option<(f64, f64)> {
        let s = self.scene.as_ref()?;
        match target {
            Target::Villager(i) => s.people.get(i).filter(|v| !v.inside).map(|v| (v.x, v.y)),
            Target::Guard(i) => s.guards.get(i).map(|g| along(&s.town.wall_walk(), g.at).0),
            Target::Event => match self.event.as_ref() {
                Some(e) if e.show == Show::Feast => Some(fire_spot(&s.town)),
                Some(e) => e.places().next().map(|p| p.1),
                None => None,
            },
        }
    }

    fn update_watch(&mut self, dt: f64, rng: &mut ThreadRng) {
        self.watch.since += dt;
        let has_place = self.event.as_ref().is_some_and(|e| e.show == Show::Feast || !e.path.is_empty());
        let wants_event = has_place && self.watch.target != Target::Event && self.target_at(Target::Event).is_some();
        if self.target_at(self.watch.target).is_some() {
            self.watch.out_of_sight = 0.0;
        } else {
            self.watch.out_of_sight += dt;
        }
        // Wait a little for them to come out again, then find someone else.
        // A guard is only for when nobody else is about.
        let bored = matches!(self.watch.target, Target::Guard(_)) && self.watch.since > 8.0 || self.watch.since > 70.0;
        if !(self.watch.out_of_sight > 2.5 || wants_event || bored && self.watch.target != Target::Event) {
            let f = (-1.6 * dt).exp();
            self.watch.off.0 *= f;
            self.watch.off.1 *= f;
            return;
        }
        let Some(s) = &self.scene else { return };
        let before = self.camera_corner(CLOSE as f64);
        let out: Vec<usize> = (0..s.people.len()).filter(|&i| !s.people[i].inside).collect();
        let next = if wants_event {
            Target::Event
        } else if !out.is_empty() {
            Target::Villager(pick(rng, &out))
        } else if !s.guards.is_empty() {
            Target::Guard(rng.random_range(0..s.guards.len()))
        } else {
            return;
        };
        self.watch = Watch { target: next, off: (0.0, 0.0), out_of_sight: 0.0, since: 0.0 };
        let after = self.camera_corner(CLOSE as f64);
        let off = ((after.0 - before.0) as f64, (after.1 - before.1) as f64);
        if off.0.hypot(off.1) > s.w as f64 {
            // Too far to glide there.
            if self.close_now {
                self.view_age = 0.0;
            }
        } else {
            self.watch.off = off;
        }
    }

    /// The camera's corner in pixels, for a zoom of `z`.
    fn camera_corner(&self, z: f64) -> (i32, i32) {
        let Some(s) = &self.scene else { return (0, 0) };
        let (tw, th) = ((s.town.w * z) as i32, (s.town.h * z) as i32);
        let (w, h) = (s.w as i32, s.h as i32);
        if z < 1.5 {
            return ((tw - w) / 2, (th - h) / 2);
        }
        let (x, y) = self.target_at(self.watch.target).unwrap_or(self.watch_last());
        let at = |v: f64| (v * z).floor() as i32;
        let cx = at(x) - w / 2 - self.watch.off.0.round() as i32;
        let cy = at(y) - 5 - h / 2 - self.watch.off.1.round() as i32;
        // Never up into the sky.
        let top = at(s.town.horizon + 3.0).min(th - h);
        (cx.clamp(0, (tw - w).max(0)), cy.clamp(top.max(0), (th - h).max(top.max(0))))
    }

    /// Where the person followed was last seen: the door they went in by.
    fn watch_last(&self) -> (f64, f64) {
        let Some(s) = &self.scene else { return (0.0, 0.0) };
        match self.watch.target {
            Target::Villager(i) if i < s.people.len() => (s.people[i].x, s.people[i].y),
            _ => (s.town.main, s.town.rows[0] + 6.0),
        }
    }

    fn update_bits(&mut self, dt: f64, rng: &mut ThreadRng) {
        let hour = self.hour();
        if let Some(s) = &self.scene {
            for h in s.town.houses.iter().filter(|h| h.kind != Kind::Church && h.kind != Kind::Mill) {
                let cosy = hour > 0.93 || hour < 0.10 || (0.42..0.68).contains(&hour);
                let rate = match h.kind {
                    Kind::Bakery if hour > 0.86 || hour < 0.40 => 2.4,
                    Kind::Smithy if hour < 0.46 => 2.4,
                    Kind::Tavern if (0.40..0.80).contains(&hour) => 2.0,
                    _ if cosy || s.season == WINTER => 1.0,
                    _ => 0.12,
                };
                if chance(rng, rate * dt) {
                    let (x, y) = h.chimney();
                    let col = if h.kind == Kind::Smithy { (120, 116, 118) } else { (206, 206, 210) };
                    self.bits.push(Bit { kind: Puff::Smoke, x, y, vx: 0.5, vy: -2.0, age: 0.0, life: rng.random_range(2.5..4.0), col });
                }
            }
        }
        for b in &mut self.bits {
            b.age += dt;
            match b.kind {
                Puff::Smoke => {
                    b.vx += (1.6 - b.vx) * dt * 0.6;
                    b.vy *= 1.0 - 0.3 * dt;
                }
                Puff::Spark => b.vy += 18.0 * dt,
                Puff::Petal => b.vx += (b.age * 5.0 + b.x).sin() * 4.0 * dt,
            }
            b.x += b.vx * dt;
            b.y += b.vy * dt;
        }
        self.bits.retain(|b| b.age < b.life);
    }
}

// ── Painting ────────────────────────────────────────────────────────

/// The picture before it is lit, and how much warm light falls where.
struct Frame {
    c: Canvas,
    warm: Vec<f32>,
    cam: Camera,
}

impl Frame {
    fn close(&self) -> bool {
        self.cam.z > 1.5
    }

    /// Warm light around a pixel.
    fn shine(&mut self, x: i32, y: i32, r: f64, power: f64) {
        let ri = r.ceil() as i32;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let d = (dx as f64).hypot(dy as f64 * 1.3) / r;
                if d < 1.0 && self.c.inside(x + dx, y + dy) {
                    self.warm[(y + dy) as usize * self.c.w + (x + dx) as usize] += (power * (1.0 - d) * (1.0 - d)) as f32;
                }
            }
        }
    }

    fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: Rgb) {
        let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for i in 0..=n {
            let at = |a: i32, b: i32| (a as f64 + (b - a) as f64 * i as f64 / n as f64).round() as i32;
            self.c.set(at(x0, x1), at(y0, y1), col);
        }
    }

    fn oval(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, col: Rgb) {
        for y in (cy - ry).floor() as i32..=(cy + ry).ceil() as i32 {
            for x in (cx - rx).floor() as i32..=(cx + rx).ceil() as i32 {
                let d = ((x as f64 - cx) / rx).powi(2) + ((y as f64 - cy) / ry).powi(2);
                if d <= 1.0 {
                    self.c.set(x, y, scale(col, 1.06 - 0.16 * (y as f64 - cy) / ry));
                }
            }
        }
    }

    fn picture(&mut self, p: &Pic, lit: bool, glow: f64) {
        let (x, y) = self.cam.at(p.x, p.y);
        if x >= self.c.w as i32 || y >= self.c.h as i32 || x + (p.layer.w as i32) < 0 || y + (p.layer.h as i32) < 0 {
            return;
        }
        self.c.stamp_at(&p.layer, x, y, false, |c| if lit && c == WINDOW { WINDOW_LIT } else { c });
        if lit && glow > 0.0 {
            let z = self.cam.z;
            for &(wx, wy) in &p.windows {
                self.shine(x + wx + z as i32 / 2, y + wy + (2.0 * z) as i32, 4.0 * z, 0.42 * glow);
            }
        }
    }

    /// Someone standing with their feet at (x, y).
    #[allow(clippy::too_many_arguments)]
    fn person(&mut self, at: (f64, f64), o: &Outfit, face: Face, right: bool, stride: Option<f64>, act: Act, t: f64, carry: Option<Rgb>) {
        let (x, mut y) = self.cam.at(at.0, at.1);
        if x < -8 || y < -4 || x > self.c.w as i32 + 8 || y > self.c.h as i32 + 12 {
            return;
        }
        let dir = if right { 1 } else { -1 };
        let beat = t * 2.2 + at.0 * 0.7;
        let hop = matches!(act, Act::Dance) || act == Act::Cheer && beat.fract() < 0.3 && beat.floor() as i32 % 3 == 0;
        let up = hop && (beat * 2.0).fract() < 0.5;

        if !self.close() {
            self.c.blend(x + 1, y, (0, 0, 0), 0.22);
            if up {
                y -= 1;
            }
            let step = stride.is_some_and(|s| (s * 0.7).fract() < 0.5);
            let legs = if o.dress { scale(o.shirt, 0.82) } else { o.legs };
            self.c.set(x, y, if step { scale(legs, 0.72) } else { legs });
            let head = if o.small { y - 1 } else { y - 2 };
            if !o.small {
                self.c.set(x, y - 1, o.apron.unwrap_or(o.shirt));
            } else {
                self.c.set(x, y, o.shirt);
            }
            self.c.set(x, head, if o.top == o.hair && face != Face::Back { mix(o.skin, o.hair, 0.25) } else { o.top });
            match o.tool {
                Tool::Spear => {
                    self.c.set(x + dir, y - 1, (134, 98, 66));
                    self.c.set(x + dir, y - 2, (134, 98, 66));
                    self.c.set(x + dir, y - 3, (226, 232, 240));
                }
                Tool::Hammer if act == Act::Hammer && stride.is_none() => {
                    let down = t.fract() < 0.25;
                    self.c.set(x + 1, if down { y - 1 } else { y - 2 }, (190, 196, 206));
                    self.c.set(x + 2, y, (84, 86, 98));
                }
                Tool::Hoe if act == Act::Dig && stride.is_none() => {
                    let down = (beat * 0.4).fract() < 0.4;
                    self.c.set(x + dir, if down { y } else { y - 2 }, (150, 112, 76));
                }
                _ => {}
            }
            if let Some(c) = carry.filter(|_| stride.is_some()) {
                self.c.set(x + dir, y - 1, c);
            }
            return;
        }

        // Close up: a little figure, 5 wide and 8 tall.
        for (dx, a) in [(-2, 0.16), (-1, 0.28), (0, 0.32), (1, 0.32), (2, 0.28), (3, 0.16)] {
            self.c.blend(x + dx, y + 1, (0, 0, 0), a);
        }
        if up {
            y -= 2;
        }
        let step = stride.map(|s| ((s * 0.9).fract() * 4.0) as usize);
        let arms_up = hop || act == Act::Cheer && stride.is_none() && beat.floor() as i32 % 3 != 1;
        let hat = if o.brim { "aaaaa" } else { ".aaa." };
        let mut rows: [&str; 8] = match face {
            _ if arms_up => ["saaas", "desed", "dsssd", ".ccc.", ".cvc.", ".cvc.", ".l.l.", ".b.b."],
            Face::Side => [hat, ".hse.", ".hss.", ".ccc.", ".cdv.", ".csv.", "..ll.", "..bb."],
            Face::Front => [hat, ".ese.", ".sss.", "dcccd", "dcvcd", "scvcs", ".l.l.", ".b.b."],
            Face::Back => [hat, ".hhh.", ".hhh.", "dcccd", "dcccd", "scccs", ".l.l.", ".b.b."],
        };
        if o.dress {
            (rows[6], rows[7]) = if face == Face::Side { (".ccc.", "cccc.") } else { (".ccc.", "ccccc") };
            if step.is_some_and(|s| s % 2 == 1) {
                rows[7] = ".cccc";
            }
        } else {
            match (face, step) {
                (Face::Side, Some(0)) => (rows[6], rows[7]) = (".l.l.", "b...b"),
                (Face::Side, Some(1 | 3)) => (rows[6], rows[7]) = ("..ll.", "..b.."),
                (Face::Side, Some(_)) => (rows[6], rows[7]) = (".l.l.", ".b..b"),
                (_, Some(0)) => rows[7] = ".b...",
                (_, Some(2)) => rows[7] = "...b.",
                _ => {}
            }
        }
        let small = [rows[0], rows[1], rows[2], rows[4], rows[6], rows[7]];
        let rows: &[&str] = if o.small { &small } else { &rows };
        let tall = rows.len() as i32;
        let blink = (t * 0.31 + at.0).fract() < 0.03;
        Sprite::at(rows, x - 2, y - tall + 1).flip(!right && face == Face::Side).draw(&mut self.c, |ch| {
            Some(match ch {
                b'a' => o.top,
                b'h' => o.hair,
                b's' => o.skin,
                b'e' => if blink { scale(o.skin, 0.85) } else { (44, 36, 40) },
                b'c' => o.shirt,
                b'v' => o.apron.unwrap_or(o.shirt),
                b'd' => scale(o.shirt, 0.80),
                b'l' => o.legs,
                b'b' => scale(o.legs, 0.62),
                _ => return None,
            })
        });
        if o.top == GOLD {
            // The points of a crown.
            for dx in [-1, 1] {
                self.c.set(x + dx, y - tall, GOLD);
            }
        }
        let wood = (134, 98, 66);
        let steel = (206, 212, 222);
        match o.tool {
            Tool::Spear => {
                self.line(x + dir * 3, y, x + dir * 3, y - 9, wood);
                self.c.set(x + dir * 3, y - 10, steel);
                self.c.set(x + dir * 3, y - 11, (240, 244, 250));
            }
            Tool::Hammer if act == Act::Hammer && stride.is_none() => {
                // The anvil, and an arm that swings.
                for (dy, a, b) in [(0, 4, 7), (-1, 5, 6), (-2, 3, 8), (-3, 4, 8)] {
                    self.line(x + a, y + dy, x + b, y + dy, scale((92, 96, 110), if dy == -3 { 1.3 } else { 1.0 }));
                }
                self.line(x + 4, y - 4, x + 7, y - 4, (255, 150, 60));
                let raise = smoothstep(0.12, 0.7, t.fract());
                let (hx, hy) = (x + 5 - (2.0 * raise) as i32, y - 5 - (5.0 * raise) as i32);
                self.line(x + 2, y - 4, hx, hy, wood);
                self.line(hx, hy - 1, hx + 1, hy, steel);
            }
            Tool::Hoe if act == Act::Dig && stride.is_none() => {
                let raise = (0.5 + 0.5 * (beat * 1.4).sin()).powi(2);
                let (hx, hy) = (x + dir * 5, y - (7.0 * raise) as i32);
                self.line(x + dir, y - 3, hx, hy, wood);
                self.line(hx, hy, hx - dir, hy + 1, steel);
            }
            Tool::Hoe if stride.is_some() => {
                // Over the shoulder.
                self.line(x + dir * 2, y - 4, x - dir * 3, y - 8, wood);
                self.c.set(x - dir * 3, y - 7, steel);
            }
            _ => {}
        }
        if let Some(c) = carry.filter(|_| stride.is_some()) {
            let bx = x + if face == Face::Side { dir * 2 } else { 3 };
            self.line(bx - 1, y - 3, bx + 1, y - 3, c);
            self.line(bx - 1, y - 2, bx + 1, y - 2, (170, 122, 74));
        }
    }

    fn animal(&mut self, a: &Animal, t: f64) {
        let (x, y) = self.cam.at(a.x, a.y);
        let near = self.close();
        let step = (t * 5.0 + a.home.0).fract() < 0.5 && a.rest <= 0.0;
        let peck = a.rest > 0.0 && (t * 1.6 + a.x * 3.0).fract() < 0.4;
        let rows: &[&str] = match (a.kind, near) {
            (Beast::Dog, false) => &["bn"],
            (Beast::Sheep, false) => &["wwk"],
            (Beast::Hen, false) => &["w"],
            (Beast::Duck, false) => &["wy"],
            (Beast::Dog, true) if step => &["n....nn.", ".bbbbbnn", ".bbbbb..", "b.b..b.b"],
            (Beast::Dog, true) => &["n....nn.", ".bbbbbnn", ".bbbbb..", ".b.b.b.b"],
            (Beast::Sheep, true) if peck => &["..wwww...", ".wwwwww..", "wwwwwwwk.", ".wwwwwwkk", ".k.k.k.kk"],
            (Beast::Sheep, true) => &["..wwww.kk", ".wwwwwwkk", "wwwwwwww.", ".wwwwww..", ".k.k.k.k."],
            (Beast::Hen, true) if peck => &["w...", "www.", ".wwr", ".y.y"],
            (Beast::Hen, true) => &["w.r.", "wwwy", ".ww.", ".y.."],
            (Beast::Duck, true) => &["..gg.", "w.ggy", "wwww.", ".ww.."],
        };
        let left = x - rows[0].len() as i32 / 2;
        if near && a.kind != Beast::Duck {
            for dx in 0..rows[0].len() as i32 {
                self.c.blend(left + dx, y + 1, (0, 0, 0), 0.24);
            }
        }
        Sprite::at(rows, left, y - rows.len() as i32 + 1).flip(!a.right).draw(&mut self.c, |ch| {
            Some(match ch {
                b'b' => (162, 108, 64),
                b'n' => (120, 78, 48),
                b'w' => (244, 242, 236),
                b'k' => (62, 56, 58),
                b'r' => (218, 58, 48),
                b'y' => (240, 176, 60),
                b'g' => (52, 124, 88),
                _ => return None,
            })
        });
    }

    fn cart(&mut self, at: (f64, f64), go: (f64, f64), cloth: Rgb, t: f64, moving: bool) {
        let (x, y) = self.cam.at(at.0, at.1);
        let (horse, wood) = ((148, 98, 62), (140, 98, 62));
        if !self.close() {
            let rows: &[&str] = if go.0.abs() > 0.5 {
                &[".www.....", "wwwww..hh", "bbbbbhhh.", ".o.o.h.h."]
            } else if go.1 > 0.0 {
                &[".ww.", "wwww", "wwww", "bbbb", "o..o", ".hh.", ".hh.", ".hh."]
            } else {
                &[".hh.", ".hh.", ".hh.", ".ww.", "wwww", "wwww", "bbbb", "o..o"]
            };
            Sprite::at(rows, x - rows[0].len() as i32 / 2, y - rows.len() as i32 / 2 - 1).flip(go.0 < -0.5).draw(&mut self.c, |ch| {
                Some(match ch {
                    b'w' => cloth,
                    b'b' => wood,
                    b'h' => horse,
                    b'o' => (74, 54, 44),
                    _ => return None,
                })
            });
            return;
        }
        let (x, y, z) = (x as f64, y as f64, self.cam.z);
        let swing = if moving { (t * 7.0).sin() } else { 0.0 };
        let wheel = |f: &mut Self, wx: f64, wy: f64| {
            f.oval(wx, wy, 1.3 * z, 1.3 * z, (84, 60, 46));
            f.oval(wx, wy, 0.85 * z, 0.85 * z, (176, 128, 82));
            let a = if moving { t * 3.0 } else { 0.4 };
            let (c, s) = ((a.cos() * z) as i32, (a.sin() * z) as i32);
            let (ix, iy) = (wx as i32, wy as i32);
            f.line(ix - c, iy - s, ix + c, iy + s, (84, 60, 46));
            f.line(ix + s, iy - c, ix - s, iy + c, (84, 60, 46));
        };
        if go.0.abs() > 0.5 {
            let d = go.0.signum();
            let bx = x - d * 2.4 * z;
            self.oval(bx, y - 4.0 * z, 3.0 * z, 2.5 * z, cloth);
            for i in [-1, 0, 1] {
                let rx = (bx + i as f64 * 1.6 * z) as i32;
                self.line(rx, (y - 6.0 * z) as i32, rx, (y - 3.0 * z) as i32, scale(cloth, 0.84));
            }
            for r in 0..(1.4 * z) as i32 {
                self.line((bx - 3.2 * z) as i32, (y - 3.0 * z) as i32 + r, (bx + 3.2 * z) as i32, (y - 3.0 * z) as i32 + r, scale(wood, 1.0 - 0.06 * r as f64));
            }
            wheel(self, bx - 2.0 * z, y - 0.9 * z);
            wheel(self, bx + 2.0 * z, y - 0.9 * z);
            let hx = x + d * 4.2 * z;
            for (i, lx) in [-1.5, -0.9, 1.0, 1.6].into_iter().enumerate() {
                let s = if i % 2 == 0 { swing } else { -swing };
                self.line((hx + lx * z) as i32, (y - 1.6 * z) as i32, (hx + lx * z + s * 1.6) as i32, y as i32, scale(horse, if i % 2 == 0 { 0.7 } else { 0.86 }));
            }
            self.oval(hx, y - 2.4 * z, 2.1 * z, 1.0 * z, horse);
            self.oval(hx + d * 2.0 * z, y - 3.5 * z, 0.7 * z, 1.2 * z, horse);
            self.oval(hx + d * 2.8 * z, y - 4.2 * z, 0.9 * z, 0.55 * z, scale(horse, 1.05));
            self.line((hx + d * 1.4 * z) as i32, (y - 4.6 * z) as i32, (hx + d * 1.3 * z) as i32, (y - 3.0 * z) as i32, (70, 48, 40));
            self.line((hx - d * 2.1 * z) as i32, (y - 2.8 * z) as i32, (hx - d * 2.5 * z) as i32, (y - 1.2 * z) as i32, (70, 48, 40));
            return;
        }
        let down = go.1 > 0.0;
        let horse_y = if down { y + 2.6 * z } else { y - 5.4 * z };
        let paint_horse = |f: &mut Self| {
            for (i, lx) in [-0.7, 0.7].into_iter().enumerate() {
                let s = if i == 0 { swing } else { -swing };
                f.line((x + lx * z) as i32, horse_y as i32, (x + lx * z) as i32, (horse_y + 1.5 * z + s) as i32, scale(horse, 0.7));
            }
            f.oval(x, horse_y - 0.6 * z, 1.1 * z, 1.7 * z, horse);
            let head = if down { horse_y + 0.2 * z } else { horse_y - 2.4 * z };
            f.oval(x, head, 0.6 * z, 1.0 * z, scale(horse, 1.1));
            f.line(x as i32, (head - 1.2 * z) as i32, x as i32, (head - 0.2 * z) as i32, (70, 48, 40));
        };
        if !down {
            paint_horse(self);
        }
        for d in [-1.0, 1.0] {
            self.oval(x + d * 2.3 * z, y - 0.6 * z, 0.45 * z, 1.3 * z, (84, 60, 46));
        }
        for r in 0..(1.8 * z) as i32 {
            self.line((x - 2.0 * z) as i32, (y - 1.6 * z) as i32 + r, (x + 2.0 * z) as i32, (y - 1.6 * z) as i32 + r, scale(wood, 1.0 - 0.05 * r as f64));
        }
        // The cover from its end: a round arch, dark inside.
        for r in 0..=(4.6 * z) as i32 {
            let v = r as f64 / (4.6 * z);
            let half = 2.2 * z * (1.0 - (0.94 - v * 1.7).max(0.0).powi(2)).sqrt();
            let ry = (y - 6.0 * z) as i32 + r;
            let shade = 1.08 - 0.16 * v;
            self.line((x - half) as i32, ry, (x + half) as i32, ry, scale(cloth, shade));
            if v > 0.45 {
                let inner = 1.4 * z * (1.0 - (1.0 - (v - 0.45) * 3.0).max(0.0).powi(2)).sqrt();
                self.line((x - inner) as i32, ry, (x + inner) as i32, ry, (92, 74, 66));
            }
        }
        if down {
            paint_horse(self);
        }
    }
}

/// One thing to paint, in order of how near it is.
enum Item {
    Pic(usize),
    Stall(usize),
    Person(usize),
    Guard(usize),
    Post(f64),
    Animal(usize),
    Actor(usize, Actor, (f64, f64), (f64, f64)),
    Gate,
    Wheel(usize),
    Flags,
}

impl CastleVillageMode {
    fn paint(&self, s: &Scene, art: &Art) -> Canvas {
        let z = art.z as f64;
        let (cx, cy) = self.camera_corner(z);
        let t = &s.town;
        let time = self.time;
        let mut pix = Vec::with_capacity(s.w * s.h);
        for y in 0..s.h {
            let gy = (y as i32 + cy).clamp(0, art.ground.h as i32 - 1) as usize * art.ground.w;
            pix.extend((0..s.w).map(|x| art.ground.pix[gy + (x as i32 + cx).clamp(0, art.ground.w as i32 - 1) as usize]));
        }
        let mut f = Frame { c: Canvas { w: s.w, h: s.h, pix }, warm: vec![0.0; s.w * s.h], cam: Camera { z, x: cx, y: cy } };
        let night = smoothstep(0.12, 0.7, self.light.night);
        let hour = self.hour();

        self.paint_water(&mut f, s);

        // Everything standing up, from the back to the front.
        let mut items: Vec<(f64, Item)> = art.pics.iter().enumerate().map(|(i, p)| (p.base, Item::Pic(i))).collect();
        items.extend(t.stalls.iter().enumerate().map(|(i, p)| (p.1, Item::Stall(i))));
        items.extend(s.people.iter().enumerate().filter(|(_, v)| !v.inside).map(|(i, v)| (v.y, Item::Person(i))));
        items.extend(s.animals.iter().enumerate().filter(|(_, a)| hour < 0.6 || a.kind != Beast::Hen).map(|(i, a)| (a.y, Item::Animal(i))));
        let walk = t.wall_walk();
        items.extend(s.guards.iter().enumerate().map(|(i, g)| {
            let y = along(&walk, g.at).0 .1;
            (if y > walk[1].1 - 0.1 { t.wall + 0.2 } else { y }, Item::Guard(i))
        }));
        let gate_y = t.rows[0] - 2.4;
        items.extend([-4.4, 4.4].map(|dx| (gate_y, Item::Post(t.main + dx * t.castle.max(0.6)))));
        items.push((t.wall - 0.1, Item::Gate));
        items.push((t.rows[0] - 2.9, Item::Flags));
        if let Some(i) = t.find(Kind::Mill) {
            items.push((t.houses[i].y + 0.1, Item::Wheel(i)));
        }
        if let Some(e) = &self.event {
            items.extend(e.places().map(|(i, at, go)| (at.1, Item::Actor(i, e.cast[i].0, at, go))));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));

        let lantern = |f: &mut Frame, at: (f64, f64), dir: f64, power: f64| {
            if night > 0.1 {
                let (x, y) = f.cam.at(at.0, at.1);
                let (x, y) = (x + (dir * if z > 1.5 { 3.0 } else { 1.0 }) as i32, y - if z > 1.5 { 4 } else { 1 });
                f.c.set(x, y, WINDOW_LIT);
                f.shine(x, y, 6.0 * z, power * night);
            }
        };

        for (_, item) in &items {
            match *item {
                Item::Pic(i) => f.picture(&art.pics[i], self.awake(s, i, hour), night),
                Item::Stall(i) => {
                    let open = s.people.iter().any(|v| v.role == Role::Merchant && v.place == i && v.act == Act::Sell && !v.walking());
                    f.picture(&art.stalls[i][open as usize], false, 0.0);
                }
                Item::Person(i) => {
                    let v = &s.people[i];
                    let stride = (v.walking() || v.act == Act::Dance && hash(v.seed, 8, 42) < 0.5).then_some(v.stride);
                    let act = if v.walking() { Act::Idle } else { v.act };
                    f.person((v.x, v.y), &v.look, v.face, v.right, stride, act, time, v.carry);
                    if v.act == Act::Hammer && !v.walking() {
                        let (x, y) = f.cam.at(v.x + 2.0, v.y - 1.0);
                        f.shine(x, y, 5.0 * z, 0.5 * (0.7 + 0.3 * vnoise1(time * 6.0, 5)));
                    } else if v.act != Act::Dance && v.role != Role::Child {
                        lantern(&mut f, (v.x, v.y), if v.right { 1.0 } else { -1.0 }, 0.7);
                    }
                }
                Item::Guard(i) => {
                    let g = &s.guards[i];
                    let ((x, y), (dx, dy)) = along(&walk, g.at);
                    let stride = (g.rest <= 0.0).then_some(g.at);
                    let face = if stride.is_none() { Face::Front } else if dx.abs() > 0.5 { Face::Side } else if dy * g.dir > 0.0 { Face::Front } else { Face::Back };
                    let right = dx * g.dir >= 0.0;
                    f.person((x, y - 0.4), &g.look, face, right, stride, Act::Idle, time, None);
                    lantern(&mut f, (x, y - 0.4), if right { -1.0 } else { 1.0 }, 1.0);
                }
                Item::Post(x) => {
                    let look = Role::Guard.outfit(x as i32);
                    f.person((x, gate_y), &look, Face::Front, x > t.main, None, Act::Idle, time, None);
                }
                Item::Animal(i) => f.animal(&s.animals[i], time),
                Item::Actor(i, a, at, go) => {
                    let moving = self.event.as_ref().is_some_and(Event::moving);
                    match a {
                        Actor::Cart(cloth) => f.cart(at, go, cloth, time, moving),
                        Actor::Person(role) => {
                            let look = role.outfit(match role {
                                Role::King | Role::Guard => 4,
                                Role::Queen | Role::Bride => 11,
                                _ => 23 + 7 * i as i32,
                            });
                            let face = if go.0.abs() > 0.5 { Face::Side } else if go.1 > 0.0 { Face::Front } else { Face::Back };
                            f.person(at, &look, if moving { face } else { Face::Front }, go.0 >= 0.0, moving.then_some(time * 4.2), Act::Idle, time, None);
                            lantern(&mut f, at, 1.0, 0.6);
                        }
                    }
                }
                Item::Gate => self.paint_gate(&mut f, t),
                Item::Wheel(i) => self.paint_wheel(&mut f, t, i),
                Item::Flags => {
                    let long = if z > 1.5 { 9 } else { (5.0 * t.castle).round().max(3.0) as i32 };
                    let tall = if z > 1.5 { 5 } else { 2 };
                    for (i, (x, y)) in t.flags().into_iter().enumerate() {
                        let (x, y) = f.cam.at(x, y);
                        f.line(x, y, x, y + (2.4 * z * t.castle) as i32 + 1, (112, 88, 64));
                        for dx in 1..=long {
                            let wave = time * 5.0 - dx as f64 * if z > 1.5 { 0.6 } else { 1.0 } + i as f64;
                            let dy = (wave.sin() * 0.8 * dx as f64 / long as f64 * z.min(2.0)).round() as i32;
                            for r in 0..tall {
                                let c = if z > 1.5 && r == tall / 2 { GOLD } else { (206, 44, 52) };
                                f.c.set(x + dx, y + r + dy, scale(c, 0.92 + 0.14 * wave.cos()));
                            }
                        }
                    }
                }
            }
        }

        // Torches by the gates.
        if night > 0.1 {
            for (x, y) in [(t.main - 4.0, t.wall - 5.0), (t.main + 4.0, t.wall - 5.0), (t.main - 4.0 * t.castle, t.rows[0] - 3.0 - 5.0 * t.castle), (t.main + 4.0 * t.castle, t.rows[0] - 3.0 - 5.0 * t.castle)] {
                let (x, y) = f.cam.at(x, y);
                let beat = vnoise1(time * 7.0 + x as f64, 6);
                f.c.set(x, y, WINDOW_LIT);
                if z > 1.5 {
                    f.c.set(x, y - 1, WINDOW_LIT);
                }
                f.shine(x, y, (7.0 + beat) * z, 0.9 * night);
            }
        }
        let feast = self.fire.as_ref().map(|fire| (fire, fire_spot(t)));
        if let Some((fire, (x, y))) = feast {
            let (x, y) = f.cam.at(x, y);
            f.shine(x, y, 24.0 * z, 0.9 * fire.glow());
        }
        self.light_up(&mut f, s, night);
        let mut c = f.c;
        let cam = f.cam;
        if let Some((fire, (x, y))) = feast {
            let (x, y) = cam.at(x, y);
            if z > 1.5 {
                fire.paint(&mut c, x - fire.w as i32 / 2, y - fire.h as i32 + 3);
            } else {
                // The same fire would be a smudge this small.
                for dx in -2..=2i32 {
                    let high = (4.5 - 1.5 * dx.abs() as f64) * (0.55 + 0.7 * vnoise1(time * 6.0 + dx as f64 * 5.0, 8));
                    for dy in 0..high.round() as i32 {
                        let hot = 1.0 - dy as f64 / 5.0 - dx.abs() as f64 * 0.12;
                        c.set(x + dx, y - dy, mix((226, 78, 24), (255, 236, 140), hot));
                    }
                }
                c.set(x - 2, y + 1, (96, 62, 44));
                c.set(x + 2, y + 1, (96, 62, 44));
            }
        }
        self.paint_bits(&mut c, cam);
        self.paint_weather(&mut c, s, z);
        c
    }

    /// Whether someone is up in a building, for its windows.
    fn awake(&self, s: &Scene, pic: usize, hour: f64) -> bool {
        let Some(h) = s.town.houses.get(pic) else { return true };
        let r = hash(h.x as i32, h.y as i32, 90);
        match h.kind {
            Kind::Bakery => hour > 0.86 || hour < 0.66,
            Kind::Tavern => hour < 0.80,
            Kind::Church => true,
            _ => hour < 0.62 + 0.14 * r || hour > 0.93 + 0.05 * r || r > 0.86,
        }
    }

    fn paint_water(&self, f: &mut Frame, s: &Scene) {
        let (z, t) = (f.cam.z, &s.town);
        let y0 = f.cam.at(0.0, t.river - 5.0).1.max(0);
        let y1 = f.cam.at(0.0, t.river + 5.0).1.min(s.h as i32 - 1);
        for y in y0..=y1 {
            for x in 0..s.w as i32 {
                let i = y as usize * s.w + x as usize;
                if f.c.pix[i] != WATER {
                    continue;
                }
                let (wx, wy) = ((x + f.cam.x) as f64 / z, (y + f.cam.y) as f64 / z);
                let deep = (wy - t.river_y(wx)).abs() / t.river_half();
                let mut c = mix((58, 116, 172), (104, 164, 196), deep * deep);
                if s.season == WINTER {
                    c = mix(c, (190, 214, 232), 0.25 + 0.5 * smoothstep(0.55, 0.8, deep));
                }
                // Short glints drifting downstream.
                let row = (wy * if z > 1.5 { 1.5 } else { 1.0 }).floor() as i32;
                let along = wx - self.time * (3.0 + 1.5 * hash(row, 1, 91));
                if vnoise1(along * 0.55, row as u32 + 300) > 0.76 {
                    c = mix(c, (214, 234, 246), 0.55);
                }
                f.c.pix[i] = c;
            }
        }
    }

    fn paint_gate(&self, f: &mut Frame, t: &Town) {
        let shut = 5.0 * (1.0 - self.gate);
        if shut < 0.2 {
            return;
        }
        let (x0, y0) = f.cam.at(t.main - 3.0, t.wall - 5.0);
        let (x1, y1) = f.cam.at(t.main + 3.0, t.wall - 5.0 + shut);
        let close = f.close();
        for y in y0..y1 {
            for x in x0..x1 {
                let from_foot = y1 - 1 - y;
                let bar = if close { (x - x0) % 3 == 1 || from_foot % 4 == 2 } else { (x - x0) % 2 == 0 };
                if bar {
                    f.c.set(x, y, if from_foot == 0 { (150, 154, 166) } else { (82, 78, 84) });
                } else {
                    f.c.blend(x, y, (40, 32, 34), 0.55);
                }
            }
        }
    }

    /// The mill's wheel, turning in the river.
    fn paint_wheel(&self, f: &mut Frame, t: &Town, mill: usize) {
        let h = &t.houses[mill];
        let z = f.cam.z;
        let (x, y) = f.cam.at(h.x - 1.6, h.y - 3.4);
        let r = 2.9 * z;
        let ri = r.ceil() as i32;
        let a = self.time * 0.9;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let d = (dx as f64).hypot(dy as f64);
                if d > r + 0.3 {
                    continue;
                }
                let turn = ((dy as f64).atan2(dx as f64) - a) / TAU * 8.0;
                let spoke = (turn - turn.round()).abs() * TAU / 8.0 * d < 0.55;
                let rim = d > r - (0.55 * z).max(0.8);
                if rim || spoke || d < 0.4 * z {
                    let paddle = rim && (turn - turn.floor()) < 0.4;
                    f.c.set(x + dx, y + dy, scale((134, 94, 60), if paddle { 0.68 } else { 1.06 }));
                }
            }
        }
    }

    /// Put the time of day and the warm lights over the whole picture.
    fn light_up(&self, f: &mut Frame, s: &Scene, night: f64) {
        let lt = &self.light;
        let mut sky = None;
        for y in 0..s.h {
            for x in 0..s.w {
                let i = y * s.w + x;
                let c = f.c.pix[i];
                if c == SKY {
                    let sky = sky.get_or_insert_with(|| {
                        let mut c = Canvas::from_layer(&s.sky);
                        paint_night_stars(&mut c, s.sky.h as i32, self.time, lt.night);
                        pixel::paint_clouds(&mut c, &self.clouds, s.sky.h as i32 + 1, &lt.pal);
                        c
                    });
                    let at = |v: usize, o: i32, n: usize| (((v as i32 + o) as f64 / f.cam.z) as usize).min(n - 1);
                    f.c.pix[i] = sky.pix[at(y, f.cam.y, sky.h) * sky.w + at(x, f.cam.x, sky.w)];
                    continue;
                }
                let lit = lt.pal.lit(c);
                f.c.pix[i] = if c == WINDOW_LIT {
                    mix(lit, (255, 212, 118), night)
                } else {
                    let w = (f.warm[i] as f64).min(1.0);
                    if w > 0.004 {
                        let warm = (c.0.max(24), (c.1 as f64 * WARM.1 as f64 / 255.0) as u8, (c.2 as f64 * WARM.2 as f64 / 255.0) as u8);
                        mix(lit, warm, w * (0.25 + 0.65 * night))
                    } else {
                        lit
                    }
                };
            }
        }
    }

    fn paint_bits(&self, c: &mut Canvas, cam: Camera) {
        for b in &self.bits {
            let f = 1.0 - b.age / b.life;
            let (x, y) = (b.x * cam.z - cam.x as f64, b.y * cam.z - cam.y as f64);
            match b.kind {
                Puff::Smoke => {
                    let r = (0.45 + 0.42 * b.age) * cam.z;
                    c.disk(x, y, r, self.light.pal.lit(b.col), 0.42 * f);
                }
                Puff::Spark => c.put(x, y, b.col, f),
                Puff::Petal => c.put(x, y, self.light.pal.lit(b.col), (f * 3.0).min(1.0)),
            }
        }
    }

    fn paint_weather(&self, c: &mut Canvas, s: &Scene, z: f64) {
        if self.wet < 0.02 {
            return;
        }
        let area = (s.w * s.h) as f64;
        let (h, w) = (s.h as f64, s.w as f64);
        let snow = s.season == WINTER;
        let n = (area / if snow { 60.0 } else { 75.0 } * self.wet) as i32;
        let big = if z > 1.5 { 1.6 } else { 1.0 };
        for i in 0..n {
            let r = |k: u32| hash(i, 7, k);
            let speed = if snow { 7.0 + 6.0 * r(3) } else { 70.0 + 25.0 * r(3) } * big;
            let y = (r(2) * h + self.time * speed).rem_euclid(h + 6.0) - 3.0;
            let sway = if snow { 2.0 * (self.time * 1.3 + r(4) * TAU).sin() } else { y * 0.12 };
            let x = (r(1) * w + sway).rem_euclid(w);
            if snow {
                c.put(x, y, self.light.pal.lit((250, 252, 255)), 0.85);
            } else {
                for d in 0..(3.0 * big) as i32 {
                    c.put(x - d as f64 * 0.12, y - d as f64, self.light.pal.lit((176, 200, 232)), 0.34);
                }
            }
        }
    }
}

impl Mode for CastleVillageMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        let (cols, rows) = (width as usize, height as usize);
        if cols == 0 || rows == 0 {
            return;
        }
        if self.scene.as_ref().is_none_or(|s| (s.cols, s.rows) != (cols, rows)) {
            let s = self.build(cols, rows);
            self.clouds = pixel::make_clouds(s.sky.w, s.sky.h as i32 + 1);
            self.scene = Some(s);
            (self.event, self.fire) = (None, None);
            self.bits.clear();
            self.watch.out_of_sight = 99.0;
        }
        let mut rng = rand::rng();
        let dt = (dt * self.speed).clamp(0.0, 0.2);
        self.time += dt;
        self.phase += dt / self.day_length;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            self.day += 1;
        }

        // Sunset calls everyone in from the fields, night sends them home.
        let hour = self.hour();
        let late = (0.45..0.90).contains(&hour);
        if late != self.called {
            self.called = late;
            self.call_everyone(8.0, &mut rng);
        }

        self.update_events(dt, &mut rng);
        self.update_people(dt, &mut rng);
        self.update_bits(dt, &mut rng);
        self.update_watch(dt, &mut rng);
        if let Some(fire) = &mut self.fire {
            fire.update(dt, &FEAST_FIRE);
        }
        let raining = self.event.as_ref().is_some_and(|e| e.show == Show::Rain);
        self.wet += (raining as i32 as f64 - self.wet) * (1.0 - (-0.8 * dt).exp());

        // The town view, the close-up, or one after the other.
        self.view_age += dt;
        let close = match self.view {
            0 => false,
            1 => true,
            _ => self.time.rem_euclid(TOWN_SECS + CLOSE_SECS) > TOWN_SECS,
        };
        if close != self.close_now {
            (self.close_now, self.view_age) = (close, 0.0);
        }

        self.light = light_at(cycle_phase(self.time_of_day, self.phase), self.wet);
        let season = self.season_now();
        let Some(s) = &mut self.scene else { return };
        if s.season != season {
            s.season = season;
            s.far = Art::new(&s.town, 1, season);
            s.near = None;
        }
        if close && s.near.is_none() {
            s.near = Some(Art::new(&s.town, CLOSE, season));
        }
        s.sky_age += dt;
        if s.sky_age > 0.25 {
            s.sky_age = 0.0;
            let rows = s.sky.h as i32;
            paint_day_sky(&mut s.sky, rows, &self.light, 1.0 - 0.7 * self.wet);
        }
        let (w, rows) = (s.sky.w, s.sky.h as i32 + 1);
        pixel::drift_clouds(&mut self.clouds, dt, 3.0, w, rows);

        // The gate is up by day, and for anyone who comes late.
        let t = &s.town;
        let close_by = |x: f64, y: f64| (x - t.main).abs() < 4.0 && (y - t.wall).abs() < 7.0;
        let wanted = !(0.58..0.98).contains(&hour)
            || s.people.iter().any(|v| !v.inside && close_by(v.x, v.y))
            || self.event.as_ref().is_some_and(|e| e.places().any(|(_, (x, y), _)| (x - t.main).abs() < 4.0 && (y - t.wall).abs() < 12.0));
        self.gate = (self.gate + if wanted { dt } else { -dt * 0.5 }).clamp(0.0, 1.0);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let (cols, rows) = (width as usize, height as usize);
        let Some(s) = self.scene.as_ref().filter(|s| (s.cols, s.rows) == (cols, rows)) else {
            return blank(cols, rows);
        };
        let art = if self.close_now { s.near.as_ref().unwrap_or(&s.far) } else { &s.far };
        let mut c = self.paint(s, art);
        if self.view_age < FADE {
            let k = smoothstep(0.0, FADE, self.view_age);
            for p in &mut c.pix {
                *p = scale(*p, k);
            }
        }
        c.enlarged(s.k, cols, rows * 2).to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("view", "View", VIEWS, self.view),
            Param::choice("time", "Time of day", CYCLE_TIMES, self.time_of_day),
            Param::slider("day_length", "Day length (seconds)", 60.0, 600.0, 30.0, self.day_length),
            Param::slider("villagers", "Villagers", 10.0, 100.0, 5.0, self.villagers as f64),
            Param::choice("season", "Season", SEASONS, self.season),
            Param::toggle("events", "Events", self.events),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        let index = |n: usize| (value.max(0.0) as usize).min(n - 1);
        match id {
            "view" => self.view = index(VIEWS.len()),
            "time" => {
                self.time_of_day = index(CYCLE_TIMES.len());
                if let Some(s) = &mut self.scene {
                    s.sky_age = 99.0;
                }
                self.call_everyone(4.0, &mut rand::rng());
            }
            "day_length" => self.day_length = value.clamp(60.0, 600.0),
            "villagers" => {
                self.villagers = value.clamp(10.0, 100.0) as usize;
                if let Some(s) = &mut self.scene {
                    s.fill_town(self.villagers, &mut rand::rng());
                }
                self.watch.out_of_sight = 99.0;
            }
            "season" => self.season = index(SEASONS.len()),
            "events" => {
                self.events = value >= 0.5;
                if !self.events {
                    (self.event, self.fire) = (None, None);
                }
            }
            _ => {}
        }
    }
}
