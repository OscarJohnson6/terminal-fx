// ===================================================================
//  src/modes/faction_wars.rs
// -------------------------------------------------------------------
//  Faction Wars: tribes grow into nations on a generated map.
//
//  ONE CYCLE
//   The year is the clock. Each age starts when the year reaches it:
//     Tribal      3000 BC  camps spread slowly toward resources
//     Medieval    1000 AD  towns, roads, supply carts, armies, walls
//     Industrial  1750     oil, smoking cities, trucks, tanks
//     Modern      1945     bombers; laser fences from 1990
//   The world ends when one faction holds most of the land, or in
//   2100 (nuclear war or a quiet fade, a setting). Then it fades out
//   and a new map starts again at 3000 BC.
//
//  RESOURCES
//   Farmland (faster growth), iron (stronger attacks, an extra army),
//   gold (faster recovery) and oil (hidden until 1750; stronger
//   attacks, and bombers need it). Each faction picks a resource to
//   head for; greedy ones chase valuable ones far away or owned by
//   someone else, and push their borders that way.
//
//  SUPPLY
//   Each faction traces its land from the capital along the cheapest
//   route. Roads run from the capital to every joined town. Land near
//   a supplied town or road recovers and can grow; land too far away
//   fades; land cut off from the capital is abandoned. Bomb rubble
//   blocks roads for a while, so a bombing can cut a supply line.
//
//  WAR
//   Every border tile can push at its neighbours. Armies march to the
//   front and push much harder, breaking walls first. Walls are built
//   on quiet borders facing other factions: wood, then stone, brick,
//   and finally laser fences. Big empires can split in rebellion.
//
//  DRAWING
//   One map tile per pixel (half-block rendering: two tiles per
//   character cell). Owned land shows the terrain tinted with the
//   owner's colour and a bright border line. Two text rows on top
//   show the age, the year, the latest event and each faction's share.
// ===================================================================

use crate::ansi::RESET;
use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use rand::RngExt;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::fmt::Write;

type Rgb = (u8, u8, u8);

// ── Timing ──────────────────────────────────────────────────────────

const TICK: f64 = 0.1;          // seconds per simulation step
const SUPPLY_EVERY: f64 = 0.5;  // seconds between supply / road updates
const ENDING_SECS: f64 = 9.0;   // celebration or war, then fade out
const FADE_IN_SECS: f64 = 2.0;
const MSG_SECS: f64 = 6.0;

// ── Ages ────────────────────────────────────────────────────────────

const TRIBAL: usize = 0;
const MEDIEVAL: usize = 1;
const INDUSTRIAL: usize = 2;
const MODERN: usize = 3;

const AGE_NAMES: [&str; 4] = ["Tribal Age", "Medieval Age", "Industrial Age", "Modern Age"];
/// The year is the clock: each age starts when the year reaches its
/// entry here (the last entry ends the world). The year moves faster
/// in long ages, so every age lasts about `age_len` seconds.
const AGE_YEARS: [f64; 5] = [-3000.0, 1000.0, 1750.0, 1945.0, 2100.0];

fn age_of(year: f64) -> usize {
    (0..4).rev().find(|&a| year >= AGE_YEARS[a]).unwrap_or(TRIBAL)
}

/// Chance per step that a frontier tile tries to grow.
const EXPAND_RATE: [f64; 4] = [0.14, 0.17, 0.20, 0.22];
/// Chance that a try into enemy land turns into a fight (0 = peace).
const FIGHT_RATE: [f64; 4] = [0.0, 0.25, 0.45, 0.7];
/// How many tiles from a supplied town or road land stays supplied.
const SUPPLY_RANGE: [u16; 4] = [10, 13, 17, 22];
/// Strength regained per second on supplied land.
const REGEN: [f32; 4] = [6.0, 8.0, 10.0, 12.0];
/// Supply carts / trucks, tiles per second (none in the Tribal age).
const CART_SPEED: [f64; 4] = [0.0, 3.0, 6.0, 9.0];

const STRENGTH_MAX: f32 = 100.0;
/// Share of all land one faction needs to unite the world.
const UNIFY_SHARE: f64 = 0.65;
/// Minimum distance between two settlements, in tiles.
const SETTLE_SPACING: f64 = 9.0;
/// `Tile::supply` value for land cut off from its capital.
const CUT: u16 = u16::MAX;

// ── Walls ───────────────────────────────────────────────────────────

const NO_WALL: u8 = 0;
const WOOD: u8 = 1;
const STONE: u8 = 2;
const BRICK: u8 = 3;
const LASER: u8 = 4;
/// How much damage each kind of wall soaks up before it breaks.
const WALL_HP: [f32; 5] = [0.0, 30.0, 60.0, 80.0, 100.0];

/// The best wall a faction can build in a given year.
fn wall_tier(year: f64) -> u8 {
    if year < 1000.0 { NO_WALL }
    else if year < 1400.0 { WOOD }
    else if year < 1750.0 { STONE }
    else if year < 1990.0 { BRICK }
    else { LASER }
}

// ── Armies, bombers, missiles ───────────────────────────────────────

/// Armies per faction in each age (one more with two iron mines).
const ARMY_COUNT: [usize; 4] = [0, 1, 2, 3];
const ARMY_POWER: [f64; 4] = [0.0, 80.0, 110.0, 150.0];
/// Tiles per second an army marches.
const ARMY_SPEED: [f64; 4] = [0.0, 2.0, 4.0, 6.0];
const PLANE_SPEED: f32 = 22.0;
const RUBBLE_SECS: f32 = 12.0;
/// Water tiles a boat can cross in each age (none before Medieval).
const SAIL_RANGE: [usize; 4] = [0, 12, 25, 400];
const BOAT_SPEED: [f64; 4] = [0.0, 4.0, 7.0, 10.0];
/// Extra route cost for going down to the sea, so roads only use sea
/// lanes when the water route is really shorter.
const EMBARK_COST: u32 = 8;

// ── Terrain ─────────────────────────────────────────────────────────

const DEEP: u8 = 0;
const SHALLOW: u8 = 1;
const BEACH: u8 = 2;
const PLAINS: u8 = 3;
const FOREST: u8 = 4;
const HILLS: u8 = 5;
const DESERT: u8 = 6;
const MOUNTAIN: u8 = 7;
const PEAK: u8 = 8;

const TERRAIN_COLORS: [Rgb; 9] = [
    (14, 38, 84),    // deep water
    (30, 78, 140),   // shallow water
    (196, 182, 128), // beach
    (78, 128, 58),   // plains
    (40, 92, 44),    // forest
    (112, 118, 70),  // hills
    (192, 164, 102), // desert
    (118, 108, 98),  // mountain
    (225, 228, 235), // snowy peak
];

fn is_water(t: u8) -> bool {
    t <= SHALLOW
}

/// How easily empty land of this type is settled (0..1).
fn ease(t: u8) -> f64 {
    match t {
        BEACH | PLAINS => 1.0,
        FOREST => 0.7,
        DESERT => 0.6,
        HILLS => 0.55,
        MOUNTAIN => 0.3,
        PEAK => 0.15,
        _ => 0.0,
    }
}

/// Cost of moving through a tile; roads follow the cheapest route.
fn travel_cost(t: u8) -> u32 {
    match t {
        BEACH | PLAINS => 2,
        FOREST | DESERT => 3,
        HILLS => 4,
        MOUNTAIN => 8,
        _ => 12,
    }
}

/// Defender's terrain advantage.
fn hold_bonus(t: u8) -> f64 {
    match t {
        FOREST => 1.1,
        HILLS => 1.2,
        MOUNTAIN | PEAK => 1.5,
        _ => 1.0,
    }
}

// ── Resources ───────────────────────────────────────────────────────

const FERTILE: u8 = 1;
const IRON: u8 = 2;
const GOLD: u8 = 3;
const OIL: u8 = 4;

const RES_NAMES: [&str; 5] = ["", "farmland", "iron", "gold", "oil"];

/// How much a faction wants a resource in each age.
fn res_value(r: u8, age: usize) -> f64 {
    let by_age = match r {
        FERTILE => [3.0, 2.0, 1.0, 1.0],
        IRON => [0.5, 2.0, 3.0, 2.0],
        GOLD => [1.0, 3.0, 2.0, 2.0],
        OIL => [0.0, 0.0, 4.0, 5.0],
        _ => [0.0; 4],
    };
    by_age[age.min(MODERN)]
}

// ── Factions ────────────────────────────────────────────────────────

/// Eight colours picked to stay apart from each other and from the
/// greens, browns and snow of the land.
const PALETTE: [(&str, Rgb); 8] = [
    ("Crimson", (225, 40, 55)),
    ("Cobalt", (45, 95, 240)),
    ("Amber", (250, 200, 40)),
    ("Cyan", (30, 215, 230)),
    ("Violet", (155, 80, 240)),
    ("Magenta", (240, 60, 190)),
    ("Onyx", (45, 35, 60)),
    ("Orange", (255, 120, 25)),
];

#[derive(Clone, Copy)]
struct Tile {
    terrain: u8,
    resource: u8,
    owner: u8, // 0 = nobody, else faction index + 1
    strength: f32,
    contested: f32, // 0..1, fades after a fight
    town: bool,
    road: bool,
    lane: bool, // water on a sea lane between a capital and a port
    supply: u16, // steps from a supplied town or road; CUT = cut off
    wall: u8,
    wall_hp: f32,
    rubble: f32, // seconds of bomb rubble left
}

#[derive(Clone, Copy, Default)]
struct Holdings {
    fertile: u16,
    iron: u16,
    gold: u16,
    oil: u16,
}

struct Faction {
    name: &'static str,
    color: Rgb,
    aggression: f64, // how often it pushes
    greed: f64,      // how hard it chases far / owned resources
    alive: bool,
    capital: usize, // tile index
    target: Option<usize>,
    retarget: f64,
    settle_timer: f64,
    army_cd: f64,
    tiles: usize,
    held: Holdings,
}

struct Cart {
    owner: u8,
    path: Vec<usize>,
    pos: f64,
}

struct Army {
    owner: u8,
    pos: usize,
    hp: f32,
    path: VecDeque<usize>,
    step_acc: f64,
    repath: f64,
    fight_t: f32,
    fight_at: usize,
}

struct Plane {
    owner: u8,
    x: f32,
    y: f32,
    target: usize,
    home: (f32, f32),
    bombed: bool,
}

/// A boat carrying settlers or an army across the water. `path` runs
/// from the launch coast over water to the landing shore.
struct Boat {
    owner: u8,
    path: Vec<usize>,
    pos: f64,
}

/// Two factions that don't fight each other, teamed up against a third.
struct Alliance {
    a: u8,
    b: u8,
    against: u8,
    left: f64,
}

struct Missile {
    from: (f32, f32),
    target: usize,
    t: f32,
    dur: f32,
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    max_life: f32,
    col: Rgb,
    gravity: f32,
}

enum Phase {
    Playing,
    Ending { winner: Option<u8>, nukes: bool, t: f64, next_burst: f64 },
}

// ── The mode ────────────────────────────────────────────────────────

pub struct FactionWarsMode {
    speed: f64,

    // Settings
    n_factions: usize,
    age_len: f64,
    resource_amt: f64,
    show_hud: bool,
    walls_on: bool,
    armies_on: bool,
    planes_on: bool,
    rebels_on: bool,
    sailing_on: bool,
    alliances_on: bool,
    nuke_end: bool,

    // World
    w: usize,
    h: usize,
    hud_rows: usize,
    tiles: Vec<Tile>,
    ground: Vec<Rgb>,
    land: usize,
    resources: Vec<usize>,
    towns: Vec<usize>,
    paths: Vec<(u8, Vec<usize>)>,
    fronts: Vec<Vec<usize>>,
    factions: Vec<Faction>,
    carts: Vec<Cart>,
    armies: Vec<Army>,
    planes: Vec<Plane>,
    boats: Vec<Boat>,
    alliances: Vec<Alliance>,
    betrayals: Vec<(u8, u8, f64)>, // traitor, victim, seconds left
    missiles: Vec<Missile>,
    particles: Vec<Particle>,

    // Time
    year: f64, // the clock; the age follows from it
    age: usize,
    wall_level: u8,
    rebel_cd: f64,
    ally_cd: f64,
    tick_acc: f64,
    supply_acc: f64,
    time: f64,
    fade_in: f64,
    flash: f64,
    phase: Phase,
    msg: String,
    msg_t: f64,

    size: (u16, u16),
    needs_init: bool,
}

impl FactionWarsMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            n_factions: 6,
            age_len: 90.0,
            resource_amt: 1.0,
            show_hud: true,
            walls_on: true,
            armies_on: true,
            planes_on: true,
            rebels_on: true,
            sailing_on: true,
            alliances_on: true,
            nuke_end: true,
            w: 0,
            h: 0,
            hud_rows: 0,
            tiles: Vec::new(),
            ground: Vec::new(),
            land: 0,
            resources: Vec::new(),
            towns: Vec::new(),
            paths: Vec::new(),
            fronts: Vec::new(),
            factions: Vec::new(),
            carts: Vec::new(),
            armies: Vec::new(),
            planes: Vec::new(),
            boats: Vec::new(),
            alliances: Vec::new(),
            betrayals: Vec::new(),
            missiles: Vec::new(),
            particles: Vec::new(),
            year: AGE_YEARS[0],
            age: TRIBAL,
            wall_level: NO_WALL,
            rebel_cd: 0.0,
            ally_cd: 0.0,
            tick_acc: 0.0,
            supply_acc: 0.0,
            time: 0.0,
            fade_in: 0.0,
            flash: 0.0,
            phase: Phase::Playing,
            msg: String::new(),
            msg_t: 0.0,
            size: (0, 0),
            needs_init: true,
        }
    }

    // ── Helpers ─────────────────────────────────────────────────────

    fn xy(&self, i: usize) -> (usize, usize) {
        (i % self.w, i / self.w)
    }

    fn dist(&self, a: usize, b: usize) -> f64 {
        let (ax, ay) = self.xy(a);
        let (bx, by) = self.xy(b);
        let (dx, dy) = (ax as f64 - bx as f64, ay as f64 - by as f64);
        (dx * dx + dy * dy).sqrt()
    }

    fn nbrs(&self, i: usize) -> [Option<usize>; 4] {
        let (x, y) = self.xy(i);
        [
            if x > 0 { Some(i - 1) } else { None },
            if x + 1 < self.w { Some(i + 1) } else { None },
            if y > 0 { Some(i - self.w) } else { None },
            if y + 1 < self.h { Some(i + self.w) } else { None },
        ]
    }

    fn nbrs8(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = self.xy(i);
        let (w, h) = (self.w as i64, self.h as i64);
        [(-1i64, -1i64), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)]
            .into_iter()
            .filter_map(move |(dx, dy)| {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= w || ny >= h { None } else { Some((ny * w + nx) as usize) }
            })
    }

    fn year_text(&self) -> String {
        let y = self.year.min(AGE_YEARS[4]).round() as i64;
        if y < 0 { format!("{} BC", -y) } else { format!("{} AD", y.max(1)) }
    }

    fn name(&self, id: u8) -> &'static str {
        self.factions[id as usize - 1].name
    }

    fn allied(&self, a: u8, b: u8) -> bool {
        self.alliances.iter().any(|al| (al.a == a && al.b == b) || (al.a == b && al.b == a))
    }

    fn in_alliance(&self, id: u8) -> bool {
        self.alliances.iter().any(|al| al.a == id || al.b == id)
    }

    /// A betrayer hits its former ally harder for a short while.
    fn betrayal_bonus(&self, attacker: u8, defender: u8) -> f64 {
        if self.betrayals.iter().any(|b| b.0 == attacker && b.1 == defender) { 1.6 } else { 1.0 }
    }

    /// Distance for planning. With sailing, water on the straight line
    /// counts half (ships are fast), and water wider than this age can
    /// sail makes the place out of reach.
    fn reach_dist(&self, a: usize, b: usize) -> f64 {
        let d = self.dist(a, b);
        if !self.sailing_on { return d; }
        let steps = (d.ceil() as usize).max(1);
        let (ax, ay) = self.xy(a);
        let (bx, by) = self.xy(b);
        let mut water = 0;
        for s in 1..steps {
            let p = s as f64 / steps as f64;
            let x = (ax as f64 + (bx as f64 - ax as f64) * p).round() as usize;
            let y = (ay as f64 + (by as f64 - ay as f64) * p).round() as usize;
            if is_water(self.tiles[y * self.w + x].terrain) { water += 1; }
        }
        if water > SAIL_RANGE[self.age] + 2 { return f64::MAX / 4.0; }
        d - water as f64 * 0.5 * d / steps as f64
    }

    /// Show a line in the top bar. Unforced lines don't replace a
    /// fresh one, so routine news never hides big events.
    fn say(&mut self, text: String, force: bool) {
        if force || self.msg_t <= 1.5 {
            self.msg = text;
            self.msg_t = MSG_SECS;
        }
    }

    fn burst(&mut self, i: usize, count: usize, col: Rgb, speed: f32, life: f32, gravity: f32) {
        let (x, y) = self.xy(i);
        self.burst_at(x as f32 + 0.5, y as f32 + 0.5, count, col, speed, life, gravity);
    }

    #[allow(clippy::too_many_arguments)]
    fn burst_at(&mut self, x: f32, y: f32, count: usize, col: Rgb, speed: f32, life: f32, gravity: f32) {
        if self.particles.len() > 900 { return; }
        let mut rng = rand::rng();
        for _ in 0..count {
            let a: f32 = rng.random_range(0.0..std::f32::consts::TAU);
            let s: f32 = rng.random_range(speed * 0.4..speed);
            let l: f32 = rng.random_range(life * 0.5..life);
            self.particles.push(Particle {
                x,
                y,
                vx: a.cos() * s,
                vy: a.sin() * s,
                life: l,
                max_life: l,
                col,
                gravity,
            });
        }
    }

    /// How hard a tile is to take, before walls and dice.
    fn defense_of(&self, j: usize) -> f64 {
        let t = self.tiles[j];
        let mut d = t.strength as f64 * 0.9 * hold_bonus(t.terrain) + 8.0;
        if t.supply > SUPPLY_RANGE[self.age] { d *= 0.6; }
        if t.town {
            let f = &self.factions[t.owner as usize - 1];
            d += if f.alive && f.capital == j { 45.0 } else { 22.0 };
        }
        d
    }

    /// `attacker` beat the defence of tile `j` by `margin`. A wall soaks
    /// the blow (and may break); otherwise the tile changes hands.
    /// Returns true if the tile was taken.
    fn win_tile(&mut self, j: usize, attacker: u8, margin: f64, strength: f32) -> bool {
        let t = self.tiles[j];
        if t.wall != NO_WALL {
            self.tiles[j].wall_hp -= margin as f32;
            self.tiles[j].contested = 1.0;
            if self.tiles[j].wall_hp <= 0.0 {
                self.tiles[j].wall = NO_WALL;
                let debris = wall_color(t.wall, 0, self.time, (255, 255, 255));
                self.burst(j, 6, debris, 4.0, 0.6, 6.0);
            }
            return false;
        }
        let defender = t.owner;
        let was_cap = defender != 0 && {
            let f = &self.factions[defender as usize - 1];
            f.alive && f.capital == j
        };
        let tj = &mut self.tiles[j];
        tj.owner = attacker;
        tj.strength = strength;
        tj.contested = 1.0;
        tj.road = false;
        if defender != 0 {
            if was_cap { self.capital_fallen(attacker, defender); }
            if t.resource != 0 && (t.resource != OIL || self.age >= INDUSTRIAL) {
                let text = format!("{} seizes {} from {}", self.name(attacker), RES_NAMES[t.resource as usize], self.name(defender));
                self.say(text, false);
            }
        }
        true
    }

    // ── World generation ────────────────────────────────────────────

    fn init_world(&mut self, cols: u16, rows: u16) {
        self.size = (cols, rows);
        self.needs_init = false;
        self.hud_rows = if self.show_hud && rows > 6 { 2 } else { 0 };
        self.w = cols as usize;
        self.h = (rows as usize).saturating_sub(self.hud_rows) * 2;
        self.tiles.clear();
        self.ground.clear();
        self.resources.clear();
        self.towns.clear();
        self.paths.clear();
        self.fronts.clear();
        self.factions.clear();
        self.carts.clear();
        self.armies.clear();
        self.planes.clear();
        self.boats.clear();
        self.alliances.clear();
        self.betrayals.clear();
        self.missiles.clear();
        self.particles.clear();
        self.year = AGE_YEARS[0];
        self.age = TRIBAL;
        self.wall_level = NO_WALL;
        self.rebel_cd = 30.0;
        self.ally_cd = 20.0;
        self.tick_acc = 0.0;
        self.supply_acc = 0.0;
        self.fade_in = 0.0;
        self.flash = 0.0;
        self.phase = Phase::Playing;
        self.land = 0;

        let (w, h) = (self.w, self.h);
        let n = w * h;
        if n == 0 { return; }

        let mut rng = rand::rng();
        let seed: u32 = rng.random();

        // Elevation and moisture from smooth noise. Thresholds come from
        // percentiles, so every map has about the same amount of water,
        // mountains and desert whatever the noise did.
        let scale = (w.max(h) as f64 / 4.5).max(12.0);
        let mut elev = Vec::with_capacity(n);
        let mut moist = Vec::with_capacity(n);
        for i in 0..n {
            let (x, y) = ((i % w) as f64, (i / w) as f64);
            elev.push(fbm(x / scale, y / scale, seed));
            moist.push(fbm(x / (scale * 0.8) + 50.0, y / (scale * 0.8), seed ^ 0x9E37_79B9));
        }
        let deep = percentile(&elev, 0.22);
        let sea = percentile(&elev, 0.36);
        let shore = percentile(&elev, 0.40);
        let hills = percentile(&elev, 0.80);
        let mount = percentile(&elev, 0.91);
        let peak = percentile(&elev, 0.975);
        let dry = percentile(&moist, 0.22);
        let wet = percentile(&moist, 0.62);

        for i in 0..n {
            let (e, m) = (elev[i], moist[i]);
            let terrain = if e < deep { DEEP }
                else if e < sea { SHALLOW }
                else if e < shore { BEACH }
                else if e >= peak { PEAK }
                else if e >= mount { MOUNTAIN }
                else if e >= hills { HILLS }
                else if m < dry { DESERT }
                else if m > wet { FOREST }
                else { PLAINS };
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let j = ((hash2(x, y, seed ^ 0x51ED) - 0.5) * 14.0) as i32;
            let base = TERRAIN_COLORS[terrain as usize];
            let ch = |c: u8| (c as i32 + j).clamp(0, 255) as u8;
            self.ground.push((ch(base.0), ch(base.1), ch(base.2)));
            self.tiles.push(Tile {
                terrain,
                resource: 0,
                owner: 0,
                strength: 0.0,
                contested: 0.0,
                town: false,
                road: false,
                lane: false,
                supply: 0,
                wall: NO_WALL,
                wall_hp: 0.0,
                rubble: 0.0,
            });
            if !is_water(terrain) { self.land += 1; }
        }

        // Resources, spaced out, each on the land it belongs to.
        let total = (self.land as f64 * 0.012 * self.resource_amt).round() as usize;
        let plan: [(u8, f64, &[u8]); 4] = [
            (FERTILE, 0.35, &[PLAINS]),
            (IRON, 0.25, &[HILLS, MOUNTAIN]),
            (GOLD, 0.15, &[MOUNTAIN, HILLS, PEAK]),
            (OIL, 0.25, &[DESERT, BEACH, PLAINS]),
        ];
        for (res, frac, allowed) in plan {
            let want = ((total as f64 * frac).round() as usize).max(1);
            let mut got = 0;
            for _ in 0..want * 60 {
                if got >= want { break; }
                let i = rng.random_range(0..n);
                if !allowed.contains(&self.tiles[i].terrain) || self.tiles[i].resource != 0 { continue; }
                if self.resources.iter().any(|&r| self.dist(r, i) < 5.0) { continue; }
                self.tiles[i].resource = res;
                self.resources.push(i);
                got += 1;
            }
        }

        // Tribes: each capital as far from the others as a few random
        // tries can find, on land that is easy to live on.
        let mut order: Vec<usize> = (0..PALETTE.len()).collect();
        for i in (1..order.len()).rev() {
            let j = rng.random_range(0..=i);
            order.swap(i, j);
        }
        let count = self.n_factions.clamp(3, PALETTE.len());
        for k in 0..count {
            let mut best = None;
            let mut best_d = -1.0;
            for _ in 0..60 {
                let i = rng.random_range(0..n);
                if !matches!(self.tiles[i].terrain, PLAINS | FOREST | HILLS | DESERT) { continue; }
                if self.tiles[i].owner != 0 { continue; }
                let d = self.factions.iter().map(|f| self.dist(f.capital, i)).fold(f64::MAX, f64::min);
                if d > best_d {
                    best_d = d;
                    best = Some(i);
                }
            }
            let Some(cap) = best else { break };
            let (name, color) = PALETTE[order[k]];
            self.add_faction(name, color, cap, 2);
        }

        self.say("New tribes settle the land".to_string(), true);
        self.recompute_supply(0.0);
    }

    /// Found a faction with its capital at `cap`, claiming the empty
    /// land within `radius`.
    fn add_faction(&mut self, name: &'static str, color: Rgb, cap: usize, radius: i32) -> u8 {
        let mut rng = rand::rng();
        let id = (self.factions.len() + 1) as u8;
        let (cx, cy) = self.xy(cap);
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy > radius * radius + 1 { continue; }
                let (x, y) = (cx as i32 + dx, cy as i32 + dy);
                if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 { continue; }
                let t = &mut self.tiles[y as usize * self.w + x as usize];
                if t.owner == 0 && !is_water(t.terrain) {
                    t.owner = id;
                    t.strength = 60.0;
                }
            }
        }
        let t = &mut self.tiles[cap];
        t.owner = id;
        t.strength = STRENGTH_MAX;
        t.town = true;
        t.wall = NO_WALL;
        self.factions.push(Faction {
            name,
            color,
            aggression: rng.random_range(0.8..1.25),
            greed: rng.random_range(0.1..1.0),
            alive: true,
            capital: cap,
            target: None,
            retarget: 0.0,
            settle_timer: rng.random_range(3.0..8.0),
            army_cd: rng.random_range(2.0..6.0),
            tiles: 0,
            held: Holdings::default(),
        });
        id
    }

    // ── Simulation step ─────────────────────────────────────────────

    fn spread_tick(&mut self) {
        let n = self.tiles.len();
        if n == 0 { return; }
        let mut rng = rand::rng();
        let (w, h, age) = (self.w as i64, self.h as i64, self.age);
        let range = SUPPLY_RANGE[age];
        let land = self.land.max(1) as f64;

        // Per-faction numbers, copied out so the loop can change tiles.
        struct F { aggr: f64, greed: f64, target: Option<usize>, grow: f64, attack: f64, regen: f32 }
        let fs: Vec<F> = self.factions.iter().map(|f| {
            let share = f.tiles as f64 / land;
            // Big empires stretch thin; small ones fight harder.
            let fatigue = if share > 0.4 { (1.0 - (share - 0.4) * 1.2).max(0.5) } else { 1.0 };
            let underdog = if share < 0.08 { 1.3 } else { 1.0 };
            let hd = f.held;
            let mut attack = (1.0 + 0.08 * hd.iron.min(5) as f64) * fatigue * underdog;
            if age >= INDUSTRIAL { attack *= 1.0 + 0.08 * hd.oil.min(5) as f64; }
            F {
                aggr: if f.alive { f.aggression } else { 0.0 },
                greed: f.greed,
                target: f.target,
                grow: (1.0 + 0.06 * hd.fertile.min(6) as f64) * fatigue * underdog,
                attack,
                regen: REGEN[age] * (1.0 + 0.1 * hd.gold.min(5) as f32),
            }
        }).collect();

        let start = rng.random_range(0..n);
        for k in 0..n {
            let i = (start + k) % n;
            let t = self.tiles[i];
            if t.owner == 0 || t.strength < 20.0 || t.supply > range { continue; }
            let f = &fs[t.owner as usize - 1];
            let p = (EXPAND_RATE[age] * f.aggr * f.grow).clamp(0.0, 0.95);
            if !rng.random_bool(p) { continue; }

            // Greedy factions mostly step toward their target.
            let (x, y) = ((i % self.w) as i64, (i / self.w) as i64);
            let mut toward = false;
            let (dx, dy) = match f.target {
                Some(tg) if rng.random_bool((f.greed * 0.6).clamp(0.0, 1.0)) => {
                    toward = true;
                    let (tx, ty) = ((tg % self.w) as i64, (tg / self.w) as i64);
                    let (ddx, ddy) = (tx - x, ty - y);
                    if ddx == 0 && ddy == 0 { (0, 0) }
                    else if ddy == 0 || (ddx.abs() >= ddy.abs() && rng.random_bool(0.75)) { (ddx.signum(), 0) }
                    else { (0, ddy.signum()) }
                }
                // Eight directions, so territories grow round, not diamond-shaped.
                _ => [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)][rng.random_range(0..8)],
            };
            if dx == 0 && dy == 0 { continue; }
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= w || ny >= h { continue; }
            let j = (ny * w + nx) as usize;
            let nt = self.tiles[j];
            if is_water(nt.terrain) || nt.owner == t.owner { continue; }

            if nt.owner == 0 {
                // Settle empty land.
                if !rng.random_bool(ease(nt.terrain)) { continue; }
                let tj = &mut self.tiles[j];
                tj.owner = t.owner;
                tj.strength = (t.strength * 0.6).max(25.0);
                tj.contested = 0.25;
                tj.town = false;
                tj.wall = NO_WALL;
                self.tiles[i].strength *= 0.92;
                continue;
            }

            // Enemy land: fight, if this age fights at all. Allies don't.
            if self.allied(t.owner, nt.owner) { continue; }
            let fight = FIGHT_RATE[age] * if toward { 1.5 } else { 1.0 };
            if fight <= 0.0 || !rng.random_bool(fight.min(1.0)) { continue; }

            let mut attack = t.strength as f64 * f.aggr * f.attack * rng.random_range(0.8..1.25);
            if toward { attack *= 1.2; }
            attack *= self.betrayal_bonus(t.owner, nt.owner);
            let defense = self.defense_of(j) * rng.random_range(0.8..1.2);

            if attack > defense {
                let s = ((attack - defense) as f32).clamp(15.0, 60.0);
                self.win_tile(j, t.owner, attack - defense, s);
                self.tiles[i].strength *= 0.7;
                self.tiles[i].contested = 0.6;
                self.burst(j, 3, (255, 220, 120), 5.0, 0.4, 0.0);
            } else {
                self.tiles[i].strength *= 0.85;
                self.tiles[i].contested = 0.6;
                self.tiles[j].strength = (nt.strength - rng.random_range(3.0..8.0)).max(5.0);
                self.tiles[j].contested = 0.6;
            }
        }

        // Recovery, fading, abandonment, wall repair and rubble.
        let dt = TICK as f32;
        for i in 0..n {
            let t = &mut self.tiles[i];
            t.rubble = (t.rubble - dt).max(0.0);
            if t.owner == 0 { continue; }
            if t.supply == CUT {
                t.strength -= 6.0 * dt;
                if t.strength < 6.0 && rng.random_bool(0.15) {
                    t.owner = 0;
                    t.strength = 0.0;
                    t.town = false;
                    t.road = false;
                    t.wall = NO_WALL;
                    continue;
                }
            } else if t.supply <= range {
                t.strength = (t.strength + fs[t.owner as usize - 1].regen * dt).min(STRENGTH_MAX);
                if t.wall != NO_WALL {
                    t.wall_hp = (t.wall_hp + 2.0 * dt).min(WALL_HP[t.wall as usize]);
                }
            } else {
                t.strength += (35.0 - t.strength) * 0.05;
            }
            t.contested = (t.contested - 1.5 * dt).max(0.0);
        }

        // Factory smoke in the Industrial and Modern ages.
        if age >= INDUSTRIAL {
            for k in 0..self.towns.len() {
                let i = self.towns[k];
                if self.tiles[i].owner == 0 { continue; }
                let near_res = self.resources.iter().any(|&r| self.dist(r, i) <= 3.0);
                let p = if near_res { 0.12 } else { 0.04 };
                if rng.random_bool(p) && self.particles.len() < 900 {
                    let (x, y) = self.xy(i);
                    self.particles.push(Particle {
                        x: x as f32 + 2.5,
                        y: y as f32 - 0.5,
                        vx: rng.random_range(0.3..1.2),
                        vy: rng.random_range(-2.2..-1.2),
                        life: 2.5,
                        max_life: 2.5,
                        col: (150, 150, 158),
                        gravity: 0.0,
                    });
                }
            }
        }
    }

    /// A capital was taken: the court moves to another town, or the
    /// faction is gone and its land empties.
    fn capital_fallen(&mut self, attacker: u8, defender: u8) {
        let di = defender as usize - 1;
        if !self.factions[di].alive { return; }
        let a_name = self.name(attacker);
        let d_name = self.name(defender);
        let new_cap = (0..self.tiles.len()).find(|&i| self.tiles[i].town && self.tiles[i].owner == defender);
        match new_cap {
            Some(c) => {
                self.factions[di].capital = c;
                self.tiles[c].strength = STRENGTH_MAX;
                self.say(format!("{} takes the {} capital; its court flees", a_name, d_name), true);
            }
            None => {
                self.kill_faction(defender);
                self.say(format!("{} falls to {}", d_name, a_name), true);
            }
        }
    }

    fn kill_faction(&mut self, id: u8) {
        self.factions[id as usize - 1].alive = false;
        for t in self.tiles.iter_mut().filter(|t| t.owner == id) {
            t.owner = 0;
            t.strength = 0.0;
            t.town = false;
            t.road = false;
            t.wall = NO_WALL;
        }
    }

    // ── Armies ──────────────────────────────────────────────────────

    /// Shortest walk from `from` to `to` through `owner`'s own land.
    fn path_within(&self, from: usize, to: usize, owner: u8) -> VecDeque<usize> {
        let n = self.tiles.len();
        let mut prev = vec![usize::MAX; n];
        prev[from] = from;
        let mut q = VecDeque::from([from]);
        while let Some(i) = q.pop_front() {
            if i == to { break; }
            for j in self.nbrs(i).into_iter().flatten() {
                if prev[j] == usize::MAX && self.tiles[j].owner == owner && self.tiles[j].rubble <= 0.0 {
                    prev[j] = i;
                    q.push_back(j);
                }
            }
        }
        let mut path = VecDeque::new();
        if prev[to] == usize::MAX { return path; }
        let mut c = to;
        while c != from {
            path.push_front(c);
            c = prev[c];
        }
        path
    }

    fn update_armies(&mut self) {
        if !self.armies_on || self.age < MEDIEVAL {
            self.armies.clear();
            return;
        }
        let mut rng = rand::rng();
        let age = self.age;
        let range = SUPPLY_RANGE[age];
        let dt = TICK;

        // Raise new armies at the capital.
        for k in 0..self.factions.len() {
            let id = (k + 1) as u8;
            let have = self.armies.iter().filter(|a| a.owner == id).count();
            let f = &mut self.factions[k];
            if !f.alive { continue; }
            f.army_cd -= dt;
            let want = ARMY_COUNT[age] + if f.held.iron >= 2 { 1 } else { 0 };
            if have < want && f.army_cd <= 0.0 && !self.fronts[k].is_empty() {
                f.army_cd = 6.0;
                let cap = f.capital;
                self.armies.push(Army {
                    owner: id,
                    pos: cap,
                    hp: 100.0,
                    path: VecDeque::new(),
                    step_acc: 0.0,
                    repath: 0.0,
                    fight_t: 0.0,
                    fight_at: cap,
                });
            }
        }

        let mut armies = std::mem::take(&mut self.armies);
        armies.retain_mut(|a| {
            let k = a.owner as usize - 1;
            if self.tiles[a.pos].owner != a.owner || !self.factions[k].alive || a.hp <= 0.0 {
                self.burst(a.pos, 8, (255, 140, 60), 5.0, 0.6, 0.0);
                self.factions[k].army_cd = 10.0;
                return false;
            }
            a.fight_t -= dt as f32;

            let enemies: Vec<usize> = self.nbrs8(a.pos).filter(|&j| {
                let o = self.tiles[j].owner;
                o != 0 && o != a.owner && !is_water(self.tiles[j].terrain) && !self.allied(o, a.owner)
            }).collect();

            if !enemies.is_empty() {
                // At the front: push.
                if rng.random_bool(0.5) {
                    let j = enemies[rng.random_range(0..enemies.len())];
                    let iron = self.factions[k].held.iron.min(5) as f64;
                    let attack = ARMY_POWER[age] * (a.hp as f64 / 100.0).max(0.3)
                        * (1.0 + 0.08 * iron) * rng.random_range(0.8..1.2)
                        * self.betrayal_bonus(a.owner, self.tiles[j].owner);
                    let defense = self.defense_of(j) * rng.random_range(0.8..1.2);
                    a.fight_t = 0.35;
                    a.fight_at = j;
                    a.hp -= rng.random_range(1.0..4.0);
                    if attack > defense {
                        // Armies hit walls harder than border skirmishes do.
                        let margin = if self.tiles[j].wall != NO_WALL { (attack - defense) * 1.5 } else { attack - defense };
                        if self.win_tile(j, a.owner, margin, 50.0) {
                            self.burst(j, 4, (255, 220, 120), 5.0, 0.4, 0.0);
                            a.pos = j;
                            a.path.clear();
                        }
                    }
                }
            } else {
                // Behind the lines: march to the front.
                a.repath -= dt;
                if a.path.is_empty() || a.repath <= 0.0 {
                    a.repath = 6.0;
                    let fronts = &self.fronts[k];
                    if !fronts.is_empty() {
                        let target = self.factions[k].target;
                        // Allied armies go for the common enemy.
                        let foe = self.alliances.iter()
                            .find(|al| al.a == a.owner || al.b == a.owner)
                            .map(|al| al.against);
                        let mut best = fronts[0];
                        let mut best_score = f64::MAX;
                        for _ in 0..30 {
                            let c = fronts[rng.random_range(0..fronts.len())];
                            let mut score = self.dist(a.pos, c);
                            if let Some(tg) = target { score += self.dist(c, tg) * 0.5; }
                            if let Some(foe) = foe {
                                if !self.nbrs(c).into_iter().flatten().any(|j| self.tiles[j].owner == foe) { score += 25.0; }
                            }
                            if score < best_score {
                                best_score = score;
                                best = c;
                            }
                        }
                        a.path = self.path_within(a.pos, best, a.owner);
                    }
                }
                a.step_acc += ARMY_SPEED[age] * dt;
                while a.step_acc >= 1.0 {
                    a.step_acc -= 1.0;
                    match a.path.pop_front() {
                        Some(next) if self.tiles[next].owner == a.owner => a.pos = next,
                        Some(_) => a.path.clear(),
                        None => break,
                    }
                }
            }

            if a.fight_t <= 0.0 && self.tiles[a.pos].supply <= range {
                a.hp = (a.hp + 3.0 * dt as f32).min(100.0);
            }
            true
        });
        // Armies of factions that died this step.
        armies.retain(|a| self.factions[a.owner as usize - 1].alive);
        self.armies = armies;
    }

    // ── Bombers ─────────────────────────────────────────────────────

    fn update_planes(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let mut planes = std::mem::take(&mut self.planes);
        let mut strikes = Vec::new();
        planes.retain_mut(|p| {
            if !self.factions[p.owner as usize - 1].alive { return false; }
            let (gx, gy) = if p.bombed {
                p.home
            } else {
                let (tx, ty) = self.xy(p.target);
                (tx as f32 + 0.5, ty as f32 + 0.5)
            };
            let (dx, dy) = (gx - p.x, gy - p.y);
            let d = (dx * dx + dy * dy).sqrt();
            let step = PLANE_SPEED * dt as f32;
            if d <= step.max(0.8) {
                if p.bombed { return false; }
                p.bombed = true;
                strikes.push((p.target, p.owner));
            } else {
                p.x += dx / d * step;
                p.y += dy / d * step;
            }
            if rng.random_bool(0.6) && self.particles.len() < 900 {
                self.particles.push(Particle {
                    x: p.x,
                    y: p.y,
                    vx: 0.0,
                    vy: 0.0,
                    life: 0.9,
                    max_life: 0.9,
                    col: (225, 228, 235),
                    gravity: 0.0,
                });
            }
            true
        });
        self.planes = planes;
        for (i, owner) in strikes { self.bomb(i, owner); }
    }

    fn bomb(&mut self, i: usize, attacker: u8) {
        let (cx, cy) = self.xy(i);
        let r = 3i64;
        let mut victim = 0u8;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy > r * r { continue; }
                let (x, y) = (cx as i64 + dx, cy as i64 + dy);
                if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { continue; }
                let t = &mut self.tiles[y as usize * self.w + x as usize];
                if is_water(t.terrain) { continue; }
                if t.owner != 0 && t.owner != attacker {
                    victim = t.owner;
                    t.strength *= 0.3;
                    t.wall = NO_WALL;
                    t.contested = 1.0;
                    t.rubble = RUBBLE_SECS;
                }
            }
        }
        self.burst(i, 22, (255, 170, 50), 7.0, 0.7, 0.0);
        self.burst(i, 10, (90, 85, 80), 3.0, 1.6, -1.0);
        if victim != 0 {
            let text = format!("{} bombers strike {} supply lines", self.name(attacker), self.name(victim));
            self.say(text, false);
        }
    }

    // ── Supply, roads, towns, walls, goals, rebellions ──────────────

    fn recompute_supply(&mut self, dt: f64) {
        let n = self.tiles.len();
        if n == 0 { return; }
        let mut rng = rand::rng();
        let age = self.age;
        let range = SUPPLY_RANGE[age];

        // 1. Cheapest route from each capital through its own land and,
        //    with sailing (from the Medieval age), across the sea at half
        //    the cost of plains. Land never reached is cut off; rubble
        //    blocks the way.
        // 2. Roads run from the capital to every joined town (from the
        //    Medieval age). The sea part of a route is a sea lane.
        let sail = self.sailing_on && age >= MEDIEVAL;
        let mut cost = vec![u32::MAX; n];
        let mut fc = vec![u32::MAX; n];
        let mut parent = vec![usize::MAX; n];
        for t in self.tiles.iter_mut() {
            t.road = false;
            t.lane = false;
        }
        self.paths.clear();
        self.towns = (0..n).filter(|&i| self.tiles[i].town).collect();
        for k in 0..self.factions.len() {
            let id = (k + 1) as u8;
            let cap = self.factions[k].capital;
            if !self.factions[k].alive || self.tiles[cap].owner != id { continue; }
            fc.fill(u32::MAX);
            parent.fill(usize::MAX);
            let mut heap = BinaryHeap::new();
            fc[cap] = 0;
            heap.push(Reverse((0u32, cap)));
            while let Some(Reverse((c, i))) = heap.pop() {
                if c > fc[i] { continue; }
                let from_water = is_water(self.tiles[i].terrain);
                for j in self.nbrs(i).into_iter().flatten() {
                    let tj = &self.tiles[j];
                    let step = if is_water(tj.terrain) {
                        if !sail { continue; }
                        if from_water { 1 } else { 1 + EMBARK_COST }
                    } else {
                        if tj.owner != id || tj.rubble > 0.0 { continue; }
                        travel_cost(tj.terrain)
                    };
                    let nc = c + step;
                    if nc < fc[j] {
                        fc[j] = nc;
                        parent[j] = i;
                        heap.push(Reverse((nc, j)));
                    }
                }
            }
            for i in 0..n {
                if self.tiles[i].owner == id { cost[i] = fc[i]; }
            }
            if age >= MEDIEVAL {
                for &i in &self.towns {
                    if self.tiles[i].owner != id || fc[i] == u32::MAX || parent[i] == usize::MAX { continue; }
                    let mut path = vec![i];
                    let mut c = i;
                    while parent[c] != usize::MAX {
                        c = parent[c];
                        path.push(c);
                    }
                    path.reverse();
                    for &p in &path {
                        if is_water(self.tiles[p].terrain) { self.tiles[p].lane = true; } else { self.tiles[p].road = true; }
                    }
                    self.paths.push((id, path));
                }
            }
        }

        // 3. Supply: steps from the nearest joined town or road.
        let mut sup = vec![CUT; n];
        let mut q = VecDeque::new();
        for i in 0..n {
            let t = self.tiles[i];
            if t.owner != 0 && cost[i] != u32::MAX && (t.town || t.road) {
                sup[i] = 0;
                q.push_back(i);
            }
        }
        while let Some(i) = q.pop_front() {
            let o = self.tiles[i].owner;
            for j in self.nbrs(i).into_iter().flatten() {
                if self.tiles[j].owner == o && sup[j] == CUT && cost[j] != u32::MAX {
                    sup[j] = (sup[i] + 1).min(CUT - 1);
                    q.push_back(j);
                }
            }
        }
        for i in 0..n {
            self.tiles[i].supply = if self.tiles[i].owner == 0 { 0 } else { sup[i] };
        }

        // 4. Land, resources, building spots and front lines.
        for f in self.factions.iter_mut() {
            f.tiles = 0;
            f.held = Holdings::default();
        }
        let nf = self.factions.len();
        let mut spots: Vec<Vec<usize>> = vec![Vec::new(); nf];
        self.fronts = vec![Vec::new(); nf];
        let wall_now = if self.walls_on { wall_tier(self.year) } else { NO_WALL };
        for i in 0..n {
            let t = self.tiles[i];
            if t.owner == 0 { continue; }
            let k = t.owner as usize - 1;
            if t.supply <= range && matches!(t.terrain, PLAINS | FOREST | HILLS | DESERT | BEACH) {
                spots[k].push(i);
            }
            let front = self.nbrs(i).into_iter().flatten().any(|j| {
                let o = self.tiles[j].owner;
                o != 0 && o != t.owner && !self.allied(o, t.owner)
            });
            if front { self.fronts[k].push(i); }

            // Walls go up on quiet, supplied borders that face another
            // faction, and come down once the border moves on.
            if !front || !self.walls_on {
                self.tiles[i].wall = NO_WALL;
            } else if t.wall < wall_now && t.contested <= 0.0 && t.rubble <= 0.0
                && t.supply <= range && !t.town && rng.random_bool(0.025) {
                self.tiles[i].wall = wall_now;
                self.tiles[i].wall_hp = WALL_HP[wall_now as usize];
            }

            let f = &mut self.factions[k];
            f.tiles += 1;
            if t.supply == CUT { continue; }
            match t.resource {
                FERTILE => f.held.fertile += 1,
                IRON => f.held.iron += 1,
                GOLD => f.held.gold += 1,
                OIL if age >= INDUSTRIAL => f.held.oil += 1,
                _ => {}
            }
        }
        for k in 0..nf {
            if self.factions[k].alive && self.factions[k].tiles == 0 {
                self.factions[k].alive = false;
                let text = format!("{} vanishes", self.factions[k].name);
                self.say(text, true);
            }
        }
        if wall_now != self.wall_level {
            self.wall_level = wall_now;
            let text = match wall_now {
                WOOD => "Wooden palisades go up along the borders",
                STONE => "Stone walls replace the palisades",
                BRICK => "Brick fortifications line the borders",
                LASER => "Laser fences light up the borders",
                _ => "",
            };
            if !text.is_empty() { self.say(text.to_string(), true); }
        }

        // 5. New settlements on supplied land, spaced apart.
        for k in 0..nf {
            if !self.factions[k].alive { continue; }
            self.factions[k].settle_timer -= dt;
            if self.factions[k].settle_timer > 0.0 { continue; }
            self.factions[k].settle_timer = rng.random_range(4.0..9.0) * [1.0, 0.8, 0.7, 0.6][age];
            let id = (k + 1) as u8;
            let have = self.towns.iter().filter(|&&i| self.tiles[i].owner == id).count();
            if have >= self.factions[k].tiles / 45 + 1 { continue; }
            if spots[k].is_empty() { continue; }
            let mut best = None;
            let mut best_score = 0.0;
            for _ in 0..40 {
                let i = spots[k][rng.random_range(0..spots[k].len())];
                let t = self.tiles[i];
                if self.towns.iter().any(|&o| self.dist(o, i) < SETTLE_SPACING) { continue; }
                let mut score = 1.0;
                if self.resources.iter().any(|&r| self.dist(r, i) <= 3.0) { score += 2.0; }
                if t.terrain == PLAINS { score += 0.5; }
                if score > best_score {
                    best_score = score;
                    best = Some(i);
                }
            }
            if let Some(i) = best {
                self.tiles[i].town = true;
                self.tiles[i].wall = NO_WALL;
                self.towns.push(i);
            }
        }

        // 6. Goals: the resource each faction heads for.
        for k in 0..nf {
            if !self.factions[k].alive { continue; }
            let id = (k + 1) as u8;
            if let Some(tg) = self.factions[k].target {
                if self.tiles[tg].owner == id { self.factions[k].target = None; }
            }
            self.factions[k].retarget -= dt;
            if self.factions[k].target.is_some() && self.factions[k].retarget > 0.0 { continue; }
            self.factions[k].retarget = rng.random_range(6.0..12.0);
            let greed = self.factions[k].greed;
            let mine: Vec<usize> = self.towns.iter().copied().filter(|&i| self.tiles[i].owner == id).collect();
            let mut best = None;
            let mut best_score = 0.0;
            for &r in &self.resources {
                if self.tiles[r].owner == id { continue; }
                let v = res_value(self.tiles[r].resource, age);
                if v <= 0.0 { continue; }
                let d = mine.iter().map(|&m| self.reach_dist(m, r)).fold(f64::MAX, f64::min);
                let score = v * (1.0 + greed * 2.0) / (1.0 + d / (6.0 + greed * 30.0));
                if score > best_score {
                    best_score = score;
                    best = Some(r);
                }
            }
            let old = self.factions[k].target;
            self.factions[k].target = best;
            if let Some(r) = best {
                let other = self.tiles[r].owner;
                if old != best && greed > 0.6 && other != 0 && other != id && age >= MEDIEVAL {
                    let text = format!("{} covets the {} of {}", self.factions[k].name,
                        RES_NAMES[self.tiles[r].resource as usize], self.name(other));
                    self.say(text, false);
                }
            }
        }

        // 7. Supply carts leave the capital for the towns.
        if age >= MEDIEVAL {
            for (o, path) in &self.paths {
                if path.len() >= 4 && self.carts.len() < 60 && rng.random_bool(0.12) {
                    self.carts.push(Cart { owner: *o, path: path.clone(), pos: 0.0 });
                }
            }
        }

        // 8. Bombers take off for enemy roads and towns.
        if age >= MODERN && self.planes_on {
            let strike: Vec<usize> = (0..n).filter(|&i| self.tiles[i].road || self.tiles[i].town).collect();
            for k in 0..nf {
                let id = (k + 1) as u8;
                let f = &self.factions[k];
                if !f.alive || f.held.oil == 0 { continue; }
                if self.planes.iter().filter(|p| p.owner == id).count() >= 2 || !rng.random_bool(0.1) { continue; }
                if strike.is_empty() { break; }
                let cap = f.capital;
                let mut best = None;
                let mut best_d = f64::MAX;
                for _ in 0..25 {
                    let c = strike[rng.random_range(0..strike.len())];
                    let o = self.tiles[c].owner;
                    if o == 0 || o == id || self.allied(o, id) { continue; }
                    let d = self.dist(cap, c);
                    if d < best_d {
                        best_d = d;
                        best = Some(c);
                    }
                }
                if let Some(target) = best {
                    let (x, y) = self.xy(cap);
                    let home = (x as f32 + 0.5, y as f32 + 0.5);
                    self.planes.push(Plane { owner: id, x: home.0, y: home.1, target, home, bombed: false });
                }
            }
        }

        // 8b. Boats carry settlers or an army across the water.
        if self.sailing_on && age >= MEDIEVAL {
            for k in 0..nf {
                let id = (k + 1) as u8;
                let have = self.boats.iter().filter(|b| b.owner == id).count();
                if !self.factions[k].alive || have >= [0, 1, 2, 2][age] || !rng.random_bool(0.06) { continue; }
                self.launch_boat(id);
            }
        }

        // 9. Rebellion: a big empire's farthest province breaks away.
        self.rebel_cd -= dt;
        if self.rebels_on && age >= MEDIEVAL && self.rebel_cd <= 0.0 {
            self.rebel_cd = 15.0;
            self.try_rebellion();
        }

        // 9b. Alliances against the leader, and how they end.
        self.update_alliances(dt);

        // 10. Has anyone won?
        if age >= MEDIEVAL {
            let alive: Vec<usize> = (0..nf).filter(|&k| self.factions[k].alive).collect();
            let land = self.land.max(1) as f64;
            let leader = alive.iter().copied().max_by_key(|&k| self.factions[k].tiles);
            match leader {
                None => self.begin_ending(None, false),
                Some(k) if alive.len() == 1 || self.factions[k].tiles as f64 / land >= UNIFY_SHARE => {
                    self.begin_ending(Some((k + 1) as u8), false)
                }
                _ => {}
            }
        }
    }

    /// Search the sea from this faction's supplied coast and send a boat
    /// to the best shore in reach: empty land for settlers, or an enemy
    /// coast for an invasion.
    fn launch_boat(&mut self, id: u8) {
        let mut rng = rand::rng();
        let n = self.tiles.len();
        let age = self.age;
        let reach = SAIL_RANGE[age];
        let mut dist = vec![usize::MAX; n];
        let mut prev = vec![usize::MAX; n];
        let mut q = VecDeque::new();
        for i in 0..n {
            let t = self.tiles[i];
            if t.owner != id || is_water(t.terrain) || t.supply > SUPPLY_RANGE[age] { continue; }
            for j in self.nbrs(i).into_iter().flatten() {
                if is_water(self.tiles[j].terrain) && dist[j] == usize::MAX {
                    dist[j] = 0;
                    prev[j] = i;
                    q.push_back(j);
                }
            }
        }
        if q.is_empty() { return; }

        let target = self.factions[id as usize - 1].target;
        let mut best: Option<(usize, usize)> = None; // (shore, water tile before it)
        let mut best_score = f64::MIN;
        while let Some(i) = q.pop_front() {
            if dist[i] >= reach { continue; }
            for j in self.nbrs(i).into_iter().flatten() {
                let tj = self.tiles[j];
                if is_water(tj.terrain) {
                    if dist[j] == usize::MAX {
                        dist[j] = dist[i] + 1;
                        prev[j] = i;
                        q.push_back(j);
                    }
                    continue;
                }
                // A short hop along our own coast is pointless.
                if dist[i] < 3 || tj.owner == id { continue; }
                if self.nbrs(j).into_iter().flatten().any(|k| self.tiles[k].owner == id) { continue; }
                if tj.owner != 0 && (self.allied(tj.owner, id) || FIGHT_RATE[age] <= 0.0) { continue; }
                let mut score = if tj.owner == 0 { 3.0 } else { 1.0 };
                score += rng.random_range(0.0..1.5);
                if self.resources.iter().any(|&r| self.dist(r, j) <= 4.0) { score += 1.5; }
                if let Some(tg) = target { score -= self.dist(j, tg) * 0.04; }
                score -= dist[i] as f64 * 0.02;
                if score > best_score {
                    best_score = score;
                    best = Some((j, i));
                }
            }
        }
        let Some((shore, last)) = best else { return };
        let mut path = vec![shore];
        let mut c = last;
        while dist[c] != 0 {
            path.push(c);
            c = prev[c];
        }
        path.push(c);
        path.push(prev[c]); // the coast it leaves from
        path.reverse();
        self.boats.push(Boat { owner: id, path, pos: 0.0 });
    }

    fn update_boats(&mut self, dt: f64) {
        let speed = BOAT_SPEED[self.age];
        let mut landed = Vec::new();
        let factions = &self.factions;
        self.boats.retain_mut(|b| {
            if !factions[b.owner as usize - 1].alive { return false; }
            b.pos += speed * dt;
            if b.pos as usize + 1 >= b.path.len() {
                landed.push((b.owner, *b.path.last().unwrap_or(&0)));
                return false;
            }
            true
        });
        for (owner, shore) in landed { self.land_boat(owner, shore); }
    }

    fn land_boat(&mut self, owner: u8, shore: usize) {
        let mut rng = rand::rng();
        let t = self.tiles[shore];
        let color = self.factions[owner as usize - 1].color;
        if t.owner == 0 {
            // Settlers: claim a beachhead and found a port.
            let (cx, cy) = self.xy(shore);
            for dy in -2i64..=2 {
                for dx in -2i64..=2 {
                    if dx * dx + dy * dy > 5 { continue; }
                    let (x, y) = (cx as i64 + dx, cy as i64 + dy);
                    if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { continue; }
                    let tj = &mut self.tiles[y as usize * self.w + x as usize];
                    if tj.owner == 0 && !is_water(tj.terrain) {
                        tj.owner = owner;
                        tj.strength = 60.0;
                        tj.contested = 0.3;
                    }
                }
            }
            if self.towns.iter().all(|&o| self.dist(o, shore) >= 5.0) {
                self.tiles[shore].town = true;
                self.towns.push(shore);
            }
            self.burst(shore, 8, color, 4.0, 0.6, 0.0);
            let text = format!("{} settlers land on a new shore", self.name(owner));
            self.say(text, false);
        } else if t.owner != owner && !self.allied(t.owner, owner) {
            // Invasion: storm the beach, then fight on as an army.
            let defender = t.owner;
            let attack = ARMY_POWER[self.age.max(MEDIEVAL)] * rng.random_range(0.9..1.3);
            let defense = self.defense_of(shore) * rng.random_range(0.8..1.2);
            if attack > defense && self.win_tile(shore, owner, attack - defense, 50.0) {
                if self.armies_on {
                    self.armies.push(Army {
                        owner,
                        pos: shore,
                        hp: 80.0,
                        path: VecDeque::new(),
                        step_acc: 0.0,
                        repath: 0.0,
                        fight_t: 0.0,
                        fight_at: shore,
                    });
                }
                let text = format!("{} lands an army on the {} coast", self.name(owner), self.name(defender));
                self.say(text, false);
            } else {
                self.burst(shore, 8, (200, 220, 255), 4.0, 0.6, 0.0);
            }
        }
    }

    fn update_alliances(&mut self, dt: f64) {
        let mut rng = rand::rng();
        for al in self.alliances.iter_mut() { al.left -= dt; }
        let mut ended = Vec::new();
        let factions = &self.factions;
        self.alliances.retain(|al| {
            let keep = al.left > 0.0
                && factions[al.a as usize - 1].alive
                && factions[al.b as usize - 1].alive;
            if !keep { ended.push((al.a, al.b)); }
            keep
        });
        for (a, b) in ended {
            if !self.factions[a as usize - 1].alive || !self.factions[b as usize - 1].alive { continue; }
            if rng.random_bool(0.4) {
                let (traitor, victim) = if rng.random_bool(0.5) { (a, b) } else { (b, a) };
                self.betrayals.push((traitor, victim, 12.0));
                let text = format!("{} betrays {}!", self.name(traitor), self.name(victim));
                self.say(text, true);
            } else {
                let text = format!("The {}-{} alliance ends", self.name(a), self.name(b));
                self.say(text, true);
            }
        }
        for b in self.betrayals.iter_mut() { b.2 -= dt; }
        self.betrayals.retain(|b| b.2 > 0.0);

        if !self.alliances_on {
            self.alliances.clear();
            return;
        }
        self.ally_cd -= dt;
        if self.age < MEDIEVAL || self.ally_cd > 0.0 || self.alliances.len() >= 2 { return; }
        self.ally_cd = 20.0;

        let land = self.land.max(1) as f64;
        let nf = self.factions.len();
        let Some(leader) = (0..nf).filter(|&k| self.factions[k].alive).max_by_key(|&k| self.factions[k].tiles) else { return };
        if (self.factions[leader].tiles as f64 / land) < 0.25 { return; }
        let lid = (leader + 1) as u8;

        // Rivals not already in an alliance; those bordering the leader first.
        let mut cands: Vec<(bool, u8)> = (0..nf)
            .filter(|&k| k != leader && self.factions[k].alive && !self.in_alliance((k + 1) as u8))
            .map(|k| {
                let borders = self.fronts[k].iter().any(|&i| {
                    self.nbrs(i).into_iter().flatten().any(|j| self.tiles[j].owner == lid)
                });
                (borders, (k + 1) as u8)
            })
            .collect();
        if cands.len() < 2 { return; }
        for i in (1..cands.len()).rev() {
            let j = rng.random_range(0..=i);
            cands.swap(i, j);
        }
        cands.sort_by_key(|c| !c.0);
        let (a, b) = (cands[0].1, cands[1].1);
        self.alliances.push(Alliance { a, b, against: lid, left: rng.random_range(60.0..120.0) });
        let text = format!("{} and {} ally against {}", self.name(a), self.name(b), self.name(lid));
        self.say(text, true);
    }

    fn try_rebellion(&mut self) {
        let mut rng = rand::rng();
        let land = self.land.max(1) as f64;
        let Some(k) = (0..self.factions.len())
            .filter(|&k| self.factions[k].alive)
            .max_by_key(|&k| self.factions[k].tiles) else { return };
        if (self.factions[k].tiles as f64 / land) < 0.30 || !rng.random_bool(0.5) { return; }

        // A colour nobody alive is using.
        let used: Vec<Rgb> = self.factions.iter().filter(|f| f.alive).map(|f| f.color).collect();
        let free: Vec<(&str, Rgb)> = PALETTE.iter().copied().filter(|p| !used.contains(&p.1)).collect();
        if free.is_empty() || self.factions.len() >= 250 { return; }

        let id = (k + 1) as u8;
        let cap = self.factions[k].capital;
        let Some(seat) = self.towns.iter().copied()
            .filter(|&i| self.tiles[i].owner == id && i != cap)
            .max_by(|&a, &b| self.dist(cap, a).partial_cmp(&self.dist(cap, b)).unwrap_or(std::cmp::Ordering::Equal))
            else { return };

        let (name, color) = free[rng.random_range(0..free.len())];
        let radius = ((self.factions[k].tiles as f64 * 0.3 / std::f64::consts::PI).sqrt()).clamp(6.0, 20.0);
        let new_id = self.add_faction(name, color, seat, 0);
        let mut taken = 0;
        for i in 0..self.tiles.len() {
            if self.tiles[i].owner != id { continue; }
            let d = self.dist(seat, i);
            if d <= radius && d < self.dist(cap, i) {
                let t = &mut self.tiles[i];
                t.owner = new_id;
                t.strength = 60.0;
                t.contested = 0.5;
                t.wall = NO_WALL;
                taken += 1;
            }
        }
        self.factions[new_id as usize - 1].aggression = 1.25;
        self.burst(seat, 20, color, 8.0, 1.0, 0.0);
        let text = format!("Rebellion! {} breaks away from {} ({} lands)", name, self.name(id), taken);
        self.say(text, true);
        self.rebel_cd = 60.0;
    }

    fn on_new_age(&mut self) {
        let text = match self.age {
            MEDIEVAL => "The Medieval Age: camps grow into towns and roads are laid",
            INDUSTRIAL => "The Industrial Age: oil is discovered and factories rise",
            _ => "The Modern Age: the race to unite the world",
        };
        // Update first, so the age news replaces any wall news it causes.
        self.recompute_supply(0.0);
        self.say(text.to_string(), true);
    }

    fn begin_ending(&mut self, winner: Option<u8>, nukes: bool) {
        if !matches!(self.phase, Phase::Playing) { return; }
        let text = match (winner, nukes) {
            (Some(id), _) => format!("{} unites the world in {}", self.name(id), self.year_text()),
            (None, true) => "Nuclear war ends the Modern Age".to_string(),
            (None, false) => "The age of nations fades".to_string(),
        };
        self.say(text, true);
        self.msg_t = ENDING_SECS;
        self.planes.clear();
        self.boats.clear();
        self.phase = Phase::Ending { winner, nukes, t: 0.0, next_burst: 0.0 };
    }

    fn update_ending(&mut self, dt: f64) {
        let Phase::Ending { winner, nukes, t, next_burst } = &mut self.phase else { return };
        *t += dt;
        *next_burst -= dt;
        let (winner, nukes, t_now) = (*winner, *nukes, *t);
        let fire = *next_burst <= 0.0;
        if fire { *next_burst = if nukes { 0.35 } else { 0.35 }; }
        let mut rng = rand::rng();

        if fire && t_now < 5.0 {
            if let Some(id) = winner {
                // Fireworks over the winner's towns.
                let mine: Vec<usize> = self.towns.iter().copied().filter(|&i| self.tiles[i].owner == id).collect();
                if !mine.is_empty() {
                    let i = mine[rng.random_range(0..mine.len())];
                    let col = self.factions[id as usize - 1].color;
                    self.burst(i, 14, col, 9.0, 1.2, 4.0);
                    self.burst(i, 5, (255, 255, 235), 7.0, 0.9, 4.0);
                }
            } else if nukes && t_now > 0.3 && t_now < 3.6 {
                // Missiles from one faction's towns to another's.
                let live: Vec<usize> = self.towns.iter().copied().filter(|&i| self.tiles[i].owner != 0).collect();
                if live.len() >= 2 {
                    let a = live[rng.random_range(0..live.len())];
                    let b = live[rng.random_range(0..live.len())];
                    if self.tiles[a].owner != self.tiles[b].owner {
                        let (x, y) = self.xy(a);
                        self.missiles.push(Missile {
                            from: (x as f32 + 0.5, y as f32 + 0.5),
                            target: b,
                            t: 0.0,
                            dur: rng.random_range(1.1..1.7),
                        });
                    }
                }
            }
        }

        let mut hits = Vec::new();
        for m in self.missiles.iter_mut() {
            m.t += dt as f32;
            if m.t >= m.dur { hits.push(m.target); }
        }
        self.missiles.retain(|m| m.t < m.dur);
        for i in hits { self.nuke(i); }
        for m in &self.missiles {
            let (x, y) = missile_pos(m, self.w);
            if self.particles.len() < 900 {
                self.particles.push(Particle { x, y, vx: 0.0, vy: 0.0, life: 0.7, max_life: 0.7, col: (230, 225, 220), gravity: 0.0 });
            }
        }

        if t_now >= ENDING_SECS {
            let (w, h) = self.size;
            self.init_world(w, h);
        }
    }

    fn nuke(&mut self, i: usize) {
        let (cx, cy) = self.xy(i);
        let r = 7.0f64;
        for dy in -7i64..=7 {
            for dx in -7i64..=7 {
                let d = ((dx * dx + dy * dy) as f64).sqrt();
                if d > r { continue; }
                let (x, y) = (cx as i64 + dx, cy as i64 + dy);
                if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { continue; }
                let j = y as usize * self.w + x as usize;
                let f = 1.0 - d / r;
                if is_water(self.tiles[j].terrain) {
                    self.ground[j] = mix(self.ground[j], (70, 70, 80), 0.4 * f);
                    continue;
                }
                self.ground[j] = mix(self.ground[j], (45, 35, 30), 0.15 + 0.7 * f);
                let t = &mut self.tiles[j];
                t.owner = 0;
                t.strength = 0.0;
                t.town = false;
                t.road = false;
                t.wall = NO_WALL;
            }
        }
        self.flash = 1.0;
        self.burst(i, 30, (255, 245, 210), 12.0, 0.8, 0.0);
        self.burst(i, 25, (255, 120, 30), 8.0, 1.4, -2.0);
        self.burst(i, 15, (110, 100, 95), 4.0, 2.5, -2.5);
    }

    fn update_carts(&mut self, dt: f64) {
        let speed = CART_SPEED[self.age];
        let mut rng = rand::rng();
        let mut ambushed = Vec::new();
        let mut smoke = Vec::new();
        let tiles = &self.tiles;
        self.carts.retain_mut(|c| {
            c.pos += speed * dt;
            let k = c.pos as usize;
            if k >= c.path.len() { return false; }
            let t = tiles[c.path[k]];
            if !is_water(t.terrain) && (t.owner != c.owner || t.rubble > 0.0) {
                ambushed.push(c.path[k]);
                return false;
            }
            if speed >= CART_SPEED[INDUSTRIAL] && rng.random_bool(0.08) { smoke.push(c.path[k]); }
            true
        });
        for i in ambushed { self.burst(i, 4, (255, 90, 60), 4.0, 0.5, 0.0); }
        for i in smoke { self.burst(i, 1, (120, 120, 128), 0.6, 1.0, -0.5); }
    }

    // ── Drawing ─────────────────────────────────────────────────────

    fn paint(&self, t_abs: f64) -> Vec<Rgb> {
        let (w, h) = (self.w, self.h);
        let mut pix = vec![(0u8, 0u8, 0u8); w * h];
        let range = SUPPLY_RANGE[self.age];
        let time = self.time;

        let (winner, celebrate) = match self.phase {
            Phase::Ending { winner, t, .. } => (winner, t),
            _ => (None, 0.0),
        };

        for i in 0..w * h {
            let t = self.tiles[i];
            let (x, y) = ((i % w) as f64, (i / w) as f64);
            let mut col = self.ground[i];

            if is_water(t.terrain) {
                let v = (time * 1.2 + x * 0.35 + y * 0.55).sin() * (time * 0.7 + x * 0.2 - y * 0.3).sin();
                let add = (v * 8.0) as i32;
                col = (col.0, (col.1 as i32 + add).clamp(0, 255) as u8, (col.2 as i32 + add).clamp(0, 255) as u8);
                if t.lane && (i % w + i / w) % 3 == 0 { col = mix(col, (205, 225, 245), 0.35); }
            } else if t.owner != 0 {
                let f = &self.factions[t.owner as usize - 1];
                let s = (t.strength / STRENGTH_MAX) as f64;
                col = mix(col, f.color, 0.40 + 0.14 * s);
                if t.supply > range {
                    // Out of supply: washed out and darker.
                    let l = ((col.0 as u32 * 3 + col.1 as u32 * 6 + col.2 as u32) / 10) as u8;
                    col = mix(col, (l, l, l), 0.45);
                    col = mix(col, (0, 0, 0), 0.2);
                }
                if t.road {
                    let road = if self.age >= INDUSTRIAL { (70, 70, 78) } else { (150, 118, 78) };
                    col = mix(col, road, 0.6);
                }
                let mut border = false;
                let mut ally_only = true;
                for j in self.nbrs(i).into_iter().flatten() {
                    let n = self.tiles[j];
                    if n.owner != t.owner && !is_water(n.terrain) {
                        border = true;
                        if n.owner == 0 || !self.allied(n.owner, t.owner) { ally_only = false; }
                    }
                }
                // Borders between allies are dashed.
                if border && (!ally_only || (i % w + i / w) % 2 == 0) {
                    col = mix(f.color, (255, 255, 255), 0.15);
                }
                if t.wall != NO_WALL {
                    col = wall_color(t.wall, i, time, f.color);
                    if t.wall_hp < WALL_HP[t.wall as usize] * 0.5 { col = mix(col, (30, 25, 20), 0.35); }
                }
                if t.contested > 0.05 {
                    let pulse = ((t_abs * 12.0).sin() * 0.5 + 0.5) * t.contested as f64;
                    col = mix(col, (255, 230, 150), pulse * 0.35);
                }
                if winner == Some(t.owner) {
                    let pulse = ((celebrate * 4.0).sin() * 0.5 + 0.5) * 0.25;
                    col = mix(col, (255, 255, 255), pulse);
                }
            }

            if t.rubble > 0.0 && !is_water(t.terrain) {
                let a = (t.rubble / 4.0).min(1.0) as f64;
                col = mix(col, (38, 32, 30), 0.65 * a);
                if (time * 7.0 + i as f64 * 1.7).sin() > 0.93 { col = (255, 120, 40); }
            }

            if t.resource != 0 && (t.resource != OIL || self.age >= INDUSTRIAL) {
                let phase = time + i as f64 * 0.37;
                col = match t.resource {
                    FERTILE => (240, 214, 120),
                    IRON => (185, 195, 215),
                    GOLD if (phase * 3.0).sin() > 0.85 => (255, 255, 220),
                    GOLD => (255, 205, 30),
                    _ if (phase * 2.0).sin() > 0.85 => (120, 80, 170),
                    _ => (12, 10, 16),
                };
            }
            pix[i] = col;
        }

        let put = |pix: &mut Vec<Rgb>, x: i64, y: i64, c: Rgb| {
            if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                pix[y as usize * w + x as usize] = c;
            }
        };

        // Settlements.
        for &i in &self.towns {
            let t = self.tiles[i];
            if t.owner == 0 || !t.town { continue; }
            let f = &self.factions[t.owner as usize - 1];
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            let is_cap = f.alive && f.capital == i;
            if self.age == TRIBAL {
                let flick = ((time * 9.0 + i as f64).sin() * 0.5 + 0.5) * 90.0;
                put(&mut pix, x, y, (255, (110.0 + flick) as u8, 30));
                if is_cap { put(&mut pix, x + 1, y, (205, 175, 125)); }
            } else if self.age == MEDIEVAL {
                put(&mut pix, x, y, (175, 70, 50));
                put(&mut pix, x + 1, y, (175, 70, 50));
                put(&mut pix, x, y + 1, (225, 215, 195));
                put(&mut pix, x + 1, y + 1, (225, 215, 195));
            } else {
                put(&mut pix, x, y, (120, 120, 132));
                put(&mut pix, x + 1, y, (120, 120, 132));
                put(&mut pix, x, y + 1, (212, 212, 218));
                put(&mut pix, x + 1, y + 1, (212, 212, 218));
                put(&mut pix, x + 2, y, (95, 95, 100));
                put(&mut pix, x + 2, y + 1, (180, 180, 186));
            }
            if is_cap {
                // A two-pixel flag that waves.
                let wave = (time * 4.0 + i as f64).sin() > 0.0;
                let bright = mix(f.color, (255, 255, 255), 0.25);
                put(&mut pix, x, y - 1, if wave { bright } else { f.color });
                put(&mut pix, x + 1, y - 1, if wave { f.color } else { bright });
            }
        }

        // Carts and trucks.
        for c in &self.carts {
            let k = c.pos as usize;
            if k >= c.path.len() { continue; }
            let (x, y) = ((c.path[k] % w) as i64, (c.path[k] / w) as i64);
            let col = if is_water(self.tiles[c.path[k]].terrain) { (240, 236, 220) }
                else if self.age >= INDUSTRIAL { (255, 255, 215) }
                else { (232, 198, 120) };
            put(&mut pix, x, y, col);
        }

        // Boats: a sailing ship, then a steamer with the owner's stripe.
        for b in &self.boats {
            let k = (b.pos as usize).min(b.path.len() - 1);
            let k2 = (k + 1).min(b.path.len() - 1);
            let f = (b.pos - k as f64).clamp(0.0, 1.0);
            let (ax, ay) = ((b.path[k] % w) as f64, (b.path[k] / w) as f64);
            let (bx, by) = ((b.path[k2] % w) as f64, (b.path[k2] / w) as f64);
            let (x, y) = ((ax + (bx - ax) * f).round() as i64, (ay + (by - ay) * f).round() as i64);
            let fcol = self.factions[b.owner as usize - 1].color;
            if self.age <= MEDIEVAL {
                put(&mut pix, x - 1, y, (110, 74, 40));
                put(&mut pix, x, y, (110, 74, 40));
                put(&mut pix, x + 1, y, (110, 74, 40));
                put(&mut pix, x, y - 1, (240, 238, 228));
                put(&mut pix, x, y - 2, fcol);
            } else {
                put(&mut pix, x - 1, y, (70, 72, 82));
                put(&mut pix, x, y, (70, 72, 82));
                put(&mut pix, x + 1, y, (70, 72, 82));
                put(&mut pix, x, y - 1, fcol);
            }
        }

        // Armies: banner troops, then tanks. Gunfire is a flicker.
        for a in &self.armies {
            let f = &self.factions[a.owner as usize - 1];
            let (x, y) = ((a.pos % w) as i64, (a.pos / w) as i64);
            let bright = mix(f.color, (255, 255, 255), 0.3);
            if self.age <= MEDIEVAL {
                put(&mut pix, x, y - 1, bright);
                put(&mut pix, x + 1, y - 1, (205, 205, 215));
                put(&mut pix, x, y, (55, 42, 35));
                put(&mut pix, x + 1, y, (55, 42, 35));
            } else {
                put(&mut pix, x, y - 1, bright);
                put(&mut pix, x - 1, y, (85, 95, 70));
                put(&mut pix, x, y, (85, 95, 70));
                put(&mut pix, x + 1, y, (85, 95, 70));
                put(&mut pix, x - 1, y + 1, (35, 35, 35));
                put(&mut pix, x, y + 1, (35, 35, 35));
                put(&mut pix, x + 1, y + 1, (35, 35, 35));
            }
            if a.fight_t > 0.0 && (time * 18.0 + a.pos as f64).sin() > 0.0 {
                let (fx, fy) = ((a.fight_at % w) as i64, (a.fight_at / w) as i64);
                let flash = if self.age <= MEDIEVAL { (235, 235, 245) } else { (255, 225, 110) };
                put(&mut pix, fx, fy, flash);
                if self.age >= INDUSTRIAL {
                    // A tracer halfway between the tank and its target.
                    put(&mut pix, (x + fx) / 2, (y + fy) / 2, (255, 200, 90));
                }
            }
        }

        // Bombers.
        for p in &self.planes {
            let f = &self.factions[p.owner as usize - 1];
            let (x, y) = (p.x.floor() as i64, p.y.floor() as i64);
            put(&mut pix, x, y, f.color);
            put(&mut pix, x - 1, y, (225, 225, 232));
            put(&mut pix, x + 1, y, (225, 225, 232));
            put(&mut pix, x, y - 1, (175, 175, 188));
            put(&mut pix, x, y + 1, (175, 175, 188));
        }

        // Missiles.
        for m in &self.missiles {
            let (x, y) = missile_pos(m, w);
            put(&mut pix, x.floor() as i64, y.floor() as i64, (255, 240, 200));
        }

        // Particles, blended so smoke and sparks fade out.
        for p in &self.particles {
            let (x, y) = (p.x.floor() as i64, p.y.floor() as i64);
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h { continue; }
            let a = (p.life / p.max_life).clamp(0.0, 1.0) as f64;
            let k = y as usize * w + x as usize;
            pix[k] = mix(pix[k], p.col, a * 0.9);
        }

        // Nuclear flash.
        if self.flash > 0.0 {
            for c in pix.iter_mut() { *c = mix(*c, (255, 250, 235), self.flash * 0.7); }
        }

        // Fade in at the start of a world and out at the end.
        let fade = match self.phase {
            Phase::Ending { t, .. } if t > 5.5 => (1.0 - (t - 5.5) / 3.0).clamp(0.0, 1.0),
            Phase::Ending { .. } => 1.0,
            Phase::Playing => (self.fade_in / FADE_IN_SECS).clamp(0.0, 1.0),
        };
        if fade < 1.0 {
            for c in pix.iter_mut() { *c = mix((0, 0, 0), *c, fade); }
        }
        pix
    }

    fn hud_line(out: &mut String, segments: &[(Rgb, String)], width: usize) {
        let bg = (14, 16, 24);
        let _ = write!(out, "\x1b[48;2;{};{};{}m", bg.0, bg.1, bg.2);
        let mut used = 0;
        for (fg, text) in segments {
            let _ = write!(out, "\x1b[38;2;{};{};{}m", fg.0, fg.1, fg.2);
            for ch in text.chars() {
                if used >= width { break; }
                out.push(ch);
                used += 1;
            }
        }
        for _ in used..width { out.push(' '); }
        out.push_str(RESET);
    }

    fn render_hud(&self, out: &mut String, width: usize) {
        let mut top = vec![((225, 235, 245), format!(" {} · {}", AGE_NAMES[self.age], self.year_text()))];
        if self.msg_t > 0.0 {
            top.push(((255, 215, 140), format!("   {}", self.msg)));
        }
        Self::hud_line(out, &top, width);
        out.push('\n');

        let land = self.land.max(1) as f64;
        let nf = self.factions.len();
        let mut order: Vec<usize> = (0..nf).filter(|&k| self.factions[k].alive).collect();
        order.sort_by(|&a, &b| self.factions[b].tiles.cmp(&self.factions[a].tiles));
        let mut shown = vec![false; nf];
        let mut bar = vec![((0, 0, 0), " ".to_string())];
        for &k in &order {
            if shown[k] { continue; }
            // Allies sit side by side, joined with a +.
            let mut group = vec![k];
            let id = (k + 1) as u8;
            if let Some(al) = self.alliances.iter().find(|al| al.a == id || al.b == id) {
                let other = (if al.a == id { al.b } else { al.a }) as usize - 1;
                if !shown[other] && self.factions[other].alive { group.push(other); }
            }
            for (gi, &g) in group.iter().enumerate() {
                shown[g] = true;
                let f = &self.factions[g];
                if gi > 0 { bar.push(((255, 215, 140), "+ ".to_string())); }
                // Onyx is too dark to read on the bar, so its swatch is lightened.
                let swatch = if f.color.0 as u32 + f.color.1 as u32 + f.color.2 as u32 > 200 { f.color } else { mix(f.color, (255, 255, 255), 0.35) };
                bar.push((swatch, "██".to_string()));
                let pct = (f.tiles as f64 / land * 100.0).round() as i64;
                let gap = if gi + 1 < group.len() { " " } else { "   " };
                bar.push(((200, 205, 215), format!(" {} {}%{}", f.name, pct, gap)));
            }
        }
        Self::hud_line(out, &bar, width);
        out.push('\n');
    }
}

// ── Noise and colour helpers ────────────────────────────────────────

/// Wall pixel colour: wood and stone show a block pattern, brick has
/// mortar lines, and a laser fence pulses in the owner's colour.
fn wall_color(kind: u8, i: usize, time: f64, owner: Rgb) -> Rgb {
    let alt = i % 2 == 0;
    match kind {
        WOOD => if alt { (128, 86, 46) } else { (96, 62, 32) },
        STONE => if alt { (158, 158, 162) } else { (122, 122, 130) },
        BRICK => if i % 3 == 0 { (205, 190, 170) } else { (168, 68, 46) },
        LASER => {
            let pulse = (time * 6.0 + i as f64 * 0.5).sin() * 0.5 + 0.5;
            mix(owner, (255, 255, 255), 0.35 + 0.4 * pulse)
        }
        _ => owner,
    }
}

/// Where a missile is now: a straight line from launch to target with
/// an arc lifted above it.
fn missile_pos(m: &Missile, w: usize) -> (f32, f32) {
    let p = (m.t / m.dur).clamp(0.0, 1.0);
    let (tx, ty) = ((m.target % w) as f32 + 0.5, (m.target / w) as f32 + 0.5);
    let x = m.from.0 + (tx - m.from.0) * p;
    let lift = (p * std::f32::consts::PI).sin() * 14.0;
    let y = m.from.1 + (ty - m.from.1) * p - lift;
    (x, y)
}

fn hash2(x: i32, y: i32, seed: u32) -> f64 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFF_FFFF) as f64 / 16_777_215.0
}

fn value_noise(x: f64, y: f64, seed: u32) -> f64 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (xi, yi) = (x0 as i32, y0 as i32);
    let a = hash2(xi, yi, seed);
    let b = hash2(xi + 1, yi, seed);
    let c = hash2(xi, yi + 1, seed);
    let d = hash2(xi + 1, yi + 1, seed);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

/// Four octaves of value noise, 0..1.
fn fbm(x: f64, y: f64, seed: u32) -> f64 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..4 {
        sum += value_noise(x * freq, y * freq, seed.wrapping_add(o * 1013)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

fn percentile(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[((s.len() - 1) as f64 * p) as usize]
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

// ── Mode trait ──────────────────────────────────────────────────────

impl Mode for FactionWarsMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.needs_init || self.size != (width, height) {
            self.init_world(width, height);
        }
        if self.tiles.is_empty() { return; }
        let dt = dt * self.speed;
        self.time += dt;
        self.msg_t = (self.msg_t - dt).max(0.0);
        self.flash = (self.flash - dt * 1.5).max(0.0);

        for p in &mut self.particles {
            p.x += p.vx * dt as f32;
            p.y += p.vy * dt as f32;
            p.vy += p.gravity * dt as f32;
            p.life -= dt as f32;
        }
        self.particles.retain(|p| p.life > 0.0);

        if matches!(self.phase, Phase::Ending { .. }) {
            self.update_ending(dt);
            return;
        }

        self.fade_in += dt;
        let span = AGE_YEARS[self.age + 1] - AGE_YEARS[self.age];
        self.year += dt / self.age_len.max(1.0) * span;
        let new_age = age_of(self.year);
        if new_age != self.age {
            self.age = new_age;
            self.on_new_age();
        }
        if self.year >= AGE_YEARS[4] {
            let nukes = self.nuke_end;
            self.begin_ending(None, nukes);
            return;
        }

        self.tick_acc += dt;
        let mut steps = 0;
        while self.tick_acc >= TICK && steps < 5 {
            self.tick_acc -= TICK;
            self.spread_tick();
            self.update_armies();
            steps += 1;
        }
        if steps == 5 { self.tick_acc = 0.0; }

        self.supply_acc += dt;
        if self.supply_acc >= SUPPLY_EVERY {
            let elapsed = self.supply_acc;
            self.supply_acc = 0.0;
            self.recompute_supply(elapsed);
        }

        self.update_carts(dt);
        if self.sailing_on { self.update_boats(dt); } else { self.boats.clear(); }
        if self.planes_on { self.update_planes(dt); } else { self.planes.clear(); }
    }

    fn render(&self, width: u16, height: u16, t_abs: f64) -> String {
        let cols = width as usize;
        let rows = height as usize;
        let mut out = String::with_capacity(cols * rows * 40);
        if self.tiles.is_empty() || self.size != (width, height) {
            for r in 0..rows {
                out.push_str(&" ".repeat(cols));
                if r + 1 < rows { out.push('\n'); }
            }
            return out;
        }

        if self.hud_rows == 2 {
            self.render_hud(&mut out, cols);
        }

        let pix = self.paint(t_abs);
        let map_rows = self.h / 2;
        for r in 0..map_rows {
            for c in 0..self.w {
                let a = pix[(r * 2) * self.w + c];
                let b = pix[(r * 2 + 1) * self.w + c];
                let _ = write!(out, "\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m\u{2580}", a.0, a.1, a.2, b.0, b.1, b.2);
            }
            out.push_str(RESET);
            if r + 1 < map_rows { out.push('\n'); }
        }
        out
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::slider("factions", "Tribes", 3.0, PALETTE.len() as f64, 1.0, self.n_factions as f64),
            Param::slider("age_len", "Age length (seconds)", 30.0, 300.0, 10.0, self.age_len),
            Param::slider("resources", "Resources", 0.5, 2.0, 0.1, self.resource_amt),
            Param::toggle("hud", "Show top bar", self.show_hud),
            Param::toggle("walls", "Border walls", self.walls_on).in_group("Features"),
            Param::toggle("armies", "Armies", self.armies_on).in_group("Features"),
            Param::toggle("planes", "Bombers", self.planes_on).in_group("Features"),
            Param::toggle("rebels", "Rebellions", self.rebels_on).in_group("Features"),
            Param::toggle("sailing", "Sailing", self.sailing_on).in_group("Features"),
            Param::toggle("alliances", "Alliances", self.alliances_on).in_group("Features"),
            Param::choice("ending", "When time runs out", &["Nuclear war", "Peaceful fade"],
                if self.nuke_end { 0 } else { 1 }).in_group("Features"),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "factions" => {
                let n = (value.round() as usize).clamp(3, PALETTE.len());
                if n != self.n_factions {
                    self.n_factions = n;
                    self.needs_init = true;
                }
            }
            "age_len" => self.age_len = value.clamp(30.0, 300.0),
            "resources" => {
                let r = value.clamp(0.5, 2.0);
                if (r - self.resource_amt).abs() > 1e-9 {
                    self.resource_amt = r;
                    self.needs_init = true;
                }
            }
            "hud" => {
                let on = value >= 0.5;
                if on != self.show_hud {
                    self.show_hud = on;
                    self.needs_init = true;
                }
            }
            "walls" => {
                self.walls_on = value >= 0.5;
                if !self.walls_on {
                    for t in self.tiles.iter_mut() { t.wall = NO_WALL; }
                }
            }
            "armies" => self.armies_on = value >= 0.5,
            "planes" => self.planes_on = value >= 0.5,
            "rebels" => self.rebels_on = value >= 0.5,
            "sailing" => self.sailing_on = value >= 0.5,
            "alliances" => self.alliances_on = value >= 0.5,
            "ending" => self.nuke_end = value.round() as i64 == 0,
            _ => {}
        }
    }
}
