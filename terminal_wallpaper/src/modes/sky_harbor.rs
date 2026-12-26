// ===== src/modes/sky_harbor.rs =====
//
// SkyHarborMode
//
// A harbor of floating islands above a sea of clouds, in half-block
// pixels.
//
//   - Islands: flat grassy tops on jagged rock, with cottages, trees, a
//     windmill, waterfalls that break into mist, and a wooden dock. The
//     main island has a rope bridge to a lighthouse rock.
//   - Homes light their fires at different times (chimney smoke bends
//     with the wind) and their windows one by one in the evening.
//   - Airships visit: liners, cargo haulers that lower their crates, a
//     rare sky galleon, couriers hopping between islands, and hot air
//     balloons drifting with the wind. They fly in, tie up at a dock,
//     stay a while and leave; some only pass by.
//   - Now and then a storm rolls in and ships run for a free dock.
//
// Islands and ships are drawn once as sprites (see pixel.rs) and only
// lit and moved each frame.
//
// Settings: time of day, islands, ship traffic, chimney smoke, storms.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{self, cycle_phase, hash, light_at, mix, scale, vnoise1, Canvas, Cloud, Layer, Light, Palette, Rgb, CYCLE_TIMES};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

/// Seconds for one full day and night.
const CYCLE_SECS: f64 = 400.0;

/// Sprite rows above an island's ground line, and columns either side.
const ISLE_UP: i32 = 18;
const ISLE_PAD: i32 = 12;
const DOCK_LEN: i32 = 8;

const GRASS_HI: Rgb = (112, 172, 74);
const GRASS_LO: Rgb = (70, 126, 58);
const ROCK: Rgb = (128, 112, 104);
const WOOD: Rgb = (136, 98, 62);
const LAMP: Rgb = (255, 210, 120);
const WATER: Rgb = (120, 196, 230);

const ROOFS: &[Rgb] = &[(186, 70, 56), (70, 104, 160), (196, 138, 58), (110, 78, 130), (62, 130, 120)];
const WALLS: &[Rgb] = &[(236, 220, 188), (222, 206, 196), (212, 214, 204)];
const CLOTHES: &[Rgb] = &[(200, 60, 60), (60, 90, 180), (220, 170, 60), (90, 150, 90)];
/// Airship colours: envelope and stripe.
const LIVERY: &[(Rgb, Rgb)] = &[
    ((222, 196, 150), (178, 58, 52)),
    ((226, 226, 218), (48, 94, 160)),
    ((206, 120, 64), (246, 220, 160)),
    ((92, 146, 132), (236, 226, 190)),
    ((150, 86, 140), (244, 200, 110)),
];

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

// ── Islands ─────────────────────────────────────────────────────────

struct Home {
    /// (dx, dy, darkness at which it lights up)
    windows: Vec<(i32, i32, f64)>,
    chimney: (i32, i32),
    burning: bool,
    timer: f64,
}

struct Villager {
    x: f64,
    target: f64,
    pause: f64,
    coat: Rgb,
}

struct Island {
    cx: i32,
    /// Resting row of the grass surface, before bobbing.
    y: f64,
    hw: i32,
    haze: f64,
    seed: u32,
    /// Which side the dock is on (+1 right, -1 left).
    side: i32,
    sprite: Layer,
    homes: Vec<Home>,
    villagers: Vec<Villager>,
    windmill: Option<(i32, i32)>,
    waterfall: Option<i32>,
    /// Crates on the dock: seconds until they are carried off.
    crates: f64,
}

impl Island {
    /// The grass row right now.
    fn ground(&self, t: f64) -> i32 {
        (self.y + 1.4 * (t * 0.35 + self.seed as f64 % TAU).sin()).round() as i32
    }

    fn dock_tip(&self) -> i32 {
        self.cx + self.side * (self.hw + DOCK_LEN)
    }
}

/// How far the rock hangs below the grass at `dx`.
fn rock_depth(dx: i32, hw: i32, seed: u32) -> i32 {
    let u = (dx as f64 / hw as f64).abs().min(1.0);
    let jag = 0.6 + 0.65 * vnoise1(dx as f64 * 0.33, seed) + 0.15 * hash(dx, 1, seed);
    2 + (hw as f64 * 0.95 * (1.0 - u.powf(0.8)) * jag) as i32
}

/// Paint grass and rock into a sprite whose ground line is `ISLE_UP`.
fn paint_ground(put: &mut impl FnMut(i32, i32, Rgb), hw: i32, seed: u32) {
    for dx in -hw..=hw {
        let depth = rock_depth(dx, hw, seed);
        for dy in 0..=depth {
            let grassy = dy == 0 || dy == 1 || (dy <= 3 && hash(dx, dy, seed) > 0.35 + 0.2 * dy as f64);
            let c = if dy == 0 {
                scale(GRASS_HI, 0.94 + 0.12 * hash(dx, 0, seed))
            } else if grassy {
                GRASS_LO
            } else {
                // Lit from the left, darker toward the tip, with strata.
                let u = dx as f64 / hw as f64;
                let band = (dy as f64 + 2.0 * vnoise1(dx as f64 * 0.2, seed ^ 7)) as i32 / 3 % 2;
                let k = (1.02 - 0.22 * u - 0.016 * dy as f64 - 0.09 * band as f64).max(0.42);
                scale(ROCK, k * (0.93 + 0.14 * hash(dx, dy, seed)))
            };
            put(dx, dy, c);
        }
        // Roots hanging from the rock.
        if hash(dx, 9, seed) > 0.86 && dx.abs() < hw - 2 {
            for k in 1..=2 + (hash(dx, 10, seed) * 3.0) as i32 {
                put(dx, depth + k, scale((96, 98, 58), 1.0 - 0.08 * k as f64));
            }
        }
    }
}

fn paint_tree(put: &mut impl FnMut(i32, i32, Rgb), x: i32, seed: u32) {
    let trunk = (98, 70, 46);
    if hash(x, 3, seed) > 0.45 {
        // Round leafy tree.
        put(x, -1, trunk);
        put(x, -2, trunk);
        for dy in -7..=-3i32 {
            let r = if dy == -7 || dy == -3 { 1 } else { 2 };
            for dx in -r..=r {
                let k = 1.08 - 0.09 * (dx + dy + 7) as f64;
                put(x + dx, dy, scale((82, 146, 66), k));
            }
        }
    } else {
        // Pine.
        put(x, -1, trunk);
        for dy in -9..=-2i32 {
            let r = (dy + 9) % 3 / 2 + (dy + 9) / 4;
            for dx in -r..=r {
                put(x + dx, dy, scale((48, 112, 74), 1.1 - 0.12 * (dx + 1) as f64));
            }
        }
    }
}

/// A cottage 7 pixels wide whose left wall is at `x`.
fn paint_house(put: &mut impl FnMut(i32, i32, Rgb), x: i32, rng: &mut ThreadRng) -> Home {
    let roof = ROOFS[rng.random_range(0..ROOFS.len())];
    let wall = WALLS[rng.random_range(0..WALLS.len())];
    for dx in 0..7 {
        for dy in -4..=-1 {
            put(x + dx, dy, scale(wall, if dx < 4 { 1.0 } else { 0.86 }));
        }
    }
    let brick = (150, 84, 70);
    for dy in -10..=-6 {
        put(x + 5, dy, if dy == -10 { scale(brick, 1.25) } else { brick });
    }
    for (dy, l, r) in [(-5, -1, 7), (-6, 0, 6), (-7, 1, 5), (-8, 2, 4)] {
        for dx in l..=r {
            put(x + dx, dy, scale(roof, if dx < 3 { 1.1 } else { 0.86 } - if dy == -5 { 0.12 } else { 0.0 }));
        }
    }
    put(x + 3, -1, (100, 66, 44));
    put(x + 3, -2, (100, 66, 44));
    Home {
        windows: vec![(x + 1, -3, rng.random_range(0.2..0.85)), (x + 5, -3, rng.random_range(0.2..0.85))],
        chimney: (x + 5, -11),
        burning: chance(rng, 0.6),
        timer: rng.random_range(5.0..40.0),
    }
}

fn make_island(rng: &mut ThreadRng, cx: i32, y: f64, hw: i32, haze: f64, side: i32, main: bool) -> Island {
    let seed = rng.random_range(1..u32::MAX);
    let mut sprite = Layer::new((2 * (hw + ISLE_PAD) + 1) as usize, (ISLE_UP + hw * 2 + 10) as usize);
    let mut put = |dx: i32, dy: i32, c: Rgb| sprite.set(dx + hw + ISLE_PAD, dy + ISLE_UP, c);
    paint_ground(&mut put, hw, seed);

    // Dock: planks on posts, and a lamp post near the end.
    for i in 0..DOCK_LEN {
        let dx = side * (hw + 1 + i);
        put(dx, 0, scale(WOOD, if i % 2 == 0 { 1.1 } else { 0.92 }));
        if i % 3 == 1 {
            put(dx, 1, scale(WOOD, 0.7));
            put(dx - side, 2, scale(WOOD, 0.6));
        }
    }
    for dy in -4..=-1 {
        put(side * (hw + DOCK_LEN), dy, (74, 66, 66));
    }

    // Fill the top: what fits, centred.
    #[derive(Clone, Copy, PartialEq)]
    enum Item {
        House,
        Tree,
        Mill,
    }
    let wish: &[Item] = if main {
        &[Item::House, Item::Tree, Item::Mill, Item::House, Item::House, Item::Tree, Item::House, Item::Tree]
    } else {
        &[Item::House, Item::Tree, Item::House, Item::Tree, Item::Tree]
    };
    let width = |it: Item| if it == Item::Tree { 6 } else { 10 };
    let mut items = Vec::new();
    let mut total = 0;
    for &it in wish {
        if total + width(it) <= 2 * hw - 1 {
            total += width(it);
            items.push(it);
        }
    }
    if !main && chance(rng, 0.5) {
        items.reverse();
    }
    let mut x = -total / 2;
    let mut homes = Vec::new();
    let mut windmill = None;
    for it in items {
        match it {
            Item::House => homes.push(paint_house(&mut put, x + 1, rng)),
            Item::Tree => paint_tree(&mut put, x + 3, seed),
            Item::Mill => {
                let c = x + 5;
                for dy in -10..=-1i32 {
                    let r = if dy > -5 { 2 } else { 1 };
                    for dx in -r..=r {
                        put(c + dx, dy, scale((226, 214, 196), 1.0 - 0.09 * (dx + 1) as f64));
                    }
                }
                for (dy, r) in [(-11, 2), (-12, 1), (-13, 0)] {
                    for dx in -r..=r {
                        put(c + dx, dy, (150, 72, 58));
                    }
                }
                put(c, -1, (100, 66, 44));
                put(c, -2, (100, 66, 44));
                windmill = Some((c, -10));
            }
        }
        x += width(it);
    }

    let n_villagers = if main { 2 } else { 1 };
    let villagers = (0..n_villagers)
        .map(|_| Villager {
            x: rng.random_range(-(hw as f64) + 3.0..hw as f64 - 3.0),
            target: 0.0,
            pause: rng.random_range(0.0..3.0),
            coat: CLOTHES[rng.random_range(0..CLOTHES.len())],
        })
        .collect();
    Island {
        cx,
        y,
        hw,
        haze,
        seed,
        side,
        sprite,
        homes,
        villagers,
        windmill,
        waterfall: (main || chance(rng, 0.6)).then(|| -side * (hw as f64 * 0.62) as i32),
        crates: 0.0,
    }
}

/// The small lighthouse rock joined to the main island by a rope bridge.
struct Lighthouse {
    cx: i32,
    dy: i32,
    hw: i32,
    sprite: Layer,
}

fn make_lighthouse(rng: &mut ThreadRng, cx: i32, hw: i32) -> Lighthouse {
    let seed = rng.random_range(1..u32::MAX);
    let mut sprite = Layer::new((2 * (hw + ISLE_PAD) + 1) as usize, (ISLE_UP + hw * 2 + 10) as usize);
    let mut put = |dx: i32, dy: i32, c: Rgb| sprite.set(dx + hw + ISLE_PAD, dy + ISLE_UP, c);
    paint_ground(&mut put, hw, seed);
    for dy in -10..=-1i32 {
        let r = if dy > -4 { 2 } else { 1 };
        for dx in -r..=r {
            let c = if (dy + 10) / 3 % 2 == 0 { (232, 226, 216) } else { (196, 62, 54) };
            put(dx, dy, scale(c, 1.0 - 0.1 * (dx + 1) as f64));
        }
    }
    for dx in -2..=2 {
        put(dx, -11, (70, 66, 72));
    }
    put(-1, -12, (90, 90, 96));
    put(1, -12, (90, 90, 96));
    put(0, -12, (250, 236, 190));
    for dx in -1..=1 {
        put(dx, -13, (150, 50, 44));
    }
    Lighthouse { cx, dy: 1, hw, sprite }
}

// ── Airships ────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Liner,
    Cargo,
    Galleon,
    Balloon,
    Courier,
}

impl Kind {
    fn speed(self) -> f64 {
        match self {
            Kind::Liner => 7.0,
            Kind::Cargo => 5.5,
            Kind::Galleon => 5.0,
            Kind::Balloon => 0.0, // goes where the wind goes
            Kind::Courier => 15.0,
        }
    }

    /// Half the ship's width, for lining it up with a dock.
    fn half(self) -> i32 {
        match self {
            Kind::Liner => 14,
            Kind::Cargo => 10,
            Kind::Galleon => 9,
            Kind::Balloon => 6,
            Kind::Courier => 5,
        }
    }

    /// Only the main island is big enough for the largest ships.
    fn fits(self, island: usize) -> bool {
        match self {
            Kind::Liner | Kind::Galleon => island == 0,
            Kind::Cargo | Kind::Courier => true,
            Kind::Balloon => false,
        }
    }
}

const GALLEON: &[&str] = &[
    "......f............",
    "......M......f.....",
    "....WWMWW....M.....",
    "...WWWMWWW..WMWW...",
    "...SSSMSSS..WMWW...",
    "......M....SSMSS...",
    "......M......M.....",
    "GGG...M......M...BB",
    "HHHHHHHHHHHHHHHHHB.",
    ".HwHHwHHwHHwHHwHH..",
    "..hhhhhhhhhhhhhh...",
    "....hhhhhhhhhh.....",
];

/// A ship drawn once, facing right. Offsets are from its anchor: the
/// middle of the deck.
struct ShipSprite {
    layer: Layer,
    ax: i32,
    ay: i32,
    windows: Vec<(i32, i32)>,
    prop: Option<(i32, i32)>,
}

fn make_ship(kind: Kind, colors: (Rgb, Rgb)) -> ShipSprite {
    let (ax, ay) = (16, 17);
    let mut layer = Layer::new(33, 24);
    let mut put = |dx: i32, dy: i32, c: Rgb| layer.set(ax + dx, ay + dy, c);
    let (main, stripe) = colors;
    let mut windows = Vec::new();
    let mut prop = None;

    // A shaded envelope: light on top, dark below; `pick` chooses stripes.
    let envelope = |put: &mut dyn FnMut(i32, i32, Rgb), cy: i32, rx: i32, ry: i32, pick: &dyn Fn(i32, i32) -> bool| {
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let e = (dx as f64 / (rx as f64 + 0.3)).powi(2) + (dy as f64 / (ry as f64 + 0.3)).powi(2);
                if e <= 1.0 {
                    let c = if pick(dx, dy) { stripe } else { main };
                    put(dx, cy + dy, scale(c, 0.93 - 0.24 * dy as f64 / ry as f64));
                }
            }
        }
    };

    match kind {
        Kind::Liner => {
            for (dy, l) in [(-12, 2), (-11, 3), (-10, 3), (-6, 3), (-5, 3), (-4, 2)] {
                for i in 0..l {
                    put(-14 + i, dy, scale(stripe, 0.85));
                }
            }
            envelope(&mut put, -8, 14, 4, &|dx, dy| dy == 1 || dx > 11);
            for dx in [-5, 0, 5] {
                put(dx, -3, (80, 70, 64));
            }
            for dx in -7..=7i32 {
                for dy in -2..=0 {
                    if dy == 0 && dx.abs() > 5 {
                        continue;
                    }
                    put(dx, dy, scale((150, 104, 72), if dy == -2 { 1.15 } else { 0.9 }));
                }
                if dx % 2 == 0 && dx.abs() < 7 {
                    put(dx, -1, (64, 72, 92));
                    windows.push((dx, -1));
                }
            }
            prop = Some((-9, -1));
        }
        Kind::Cargo => {
            envelope(&mut put, -8, 9, 5, &|dx, _| dx.rem_euclid(6) == 0);
            for (dy, l) in [(-11, 2), (-10, 3), (-6, 3), (-5, 2)] {
                for i in 0..l {
                    put(-10 + i, dy, scale(stripe, 0.8));
                }
            }
            for dx in [-4, 4] {
                put(dx, -2, (80, 70, 64));
            }
            for dx in -5..=5 {
                put(dx, -1, scale(WOOD, 1.1));
                put(dx, 0, scale(WOOD, 0.75));
            }
            put(4, -1, (64, 72, 92));
            windows.push((4, -1));
            prop = Some((-7, -1));
        }
        Kind::Courier => {
            envelope(&mut put, -3, 5, 2, &|dx, _| dx == 0 || dx == 1);
            put(-5, -4, stripe);
            put(-5, -2, stripe);
            for dx in -2..=2 {
                put(dx, 0, WOOD);
            }
            put(1, 0, (64, 72, 92));
            windows.push((1, 0));
            prop = Some((-4, 0));
        }
        Kind::Balloon => {
            envelope(&mut put, -10, 6, 6, &|dx, _| (dx + 7) / 2 % 2 == 0);
            for dx in -2..=2 {
                put(dx, -3, scale(if dx % 2 == 0 { stripe } else { main }, 0.7));
            }
            put(-1, -2, (90, 76, 60));
            put(1, -2, (90, 76, 60));
            for dx in -1..=1 {
                put(dx, -1, scale(WOOD, 1.15));
                put(dx, 0, scale(WOOD, 0.8));
            }
        }
        Kind::Galleon => {
            for (r, line) in GALLEON.iter().enumerate() {
                for (k, ch) in line.chars().enumerate() {
                    let (dx, dy) = (k as i32 - 9, r as i32 - 8);
                    let c = match ch {
                        'W' => (240, 232, 210),
                        'S' => (208, 196, 170),
                        'M' => (96, 70, 48),
                        'f' => stripe,
                        'G' => (190, 146, 70),
                        'B' => (210, 170, 84),
                        'H' => (142, 94, 56),
                        'h' => (104, 66, 42),
                        'w' => {
                            windows.push((dx, dy));
                            (64, 72, 92)
                        }
                        _ => continue,
                    };
                    put(dx, dy, c);
                }
            }
        }
    }
    ShipSprite { layer, ax, ay, windows, prop }
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Pass,
    ToDock(usize),
    Docked(usize),
    Leave,
}

struct Ship {
    kind: Kind,
    sprite: ShipSprite,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    /// Facing left?
    flip: bool,
    task: Task,
    /// Docked: seconds left before casting off.
    timer: f64,
    /// Passing ships keep to this row.
    lane: f64,
    phase: f64,
    /// Passes behind the islands.
    behind: bool,
    has_crates: bool,
    /// Length of the rope the crates hang from.
    rope: f64,
}

// ── Small things ────────────────────────────────────────────────────

struct Puff {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    max: f64,
    r0: f64,
    r1: f64,
    alpha: f64,
    mist: bool,
}

struct Bird {
    x: f64,
    y: f64,
    vx: f64,
    phase: f64,
}

struct Bolt {
    path: Vec<(i32, i32)>,
    life: f64,
}

pub struct SkyHarborMode {
    speed: f64,
    size: (u16, u16),
    w: usize,
    h: usize,
    time: f64,
    phase: f64,
    wind: f64,
    /// First row of the cloud sea.
    floor: i32,

    islands: Vec<Island>,
    lighthouse: Option<Lighthouse>,
    clouds: Vec<Cloud>,
    ships: Vec<Ship>,
    ship_timer: f64,
    puffs: Vec<Puff>,
    birds: Vec<Bird>,
    bird_timer: f64,

    /// Storm strength 0..1, and seconds until it starts / ends.
    storm: f64,
    storm_on: bool,
    storm_timer: f64,
    bolt: Option<Bolt>,

    sky: Layer,
    sky_key: Option<(i32, i32)>,

    // Settings
    tod: usize,
    n_islands: usize,
    traffic: usize,
    smoke_on: bool,
    storms_on: bool,
    needs_init: bool,
}

impl SkyHarborMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            size: (0, 0),
            w: 0,
            h: 0,
            time: 0.0,
            phase: 0.12,
            wind: 3.0,
            floor: 0,
            islands: Vec::new(),
            lighthouse: None,
            clouds: Vec::new(),
            ships: Vec::new(),
            ship_timer: 3.0,
            puffs: Vec::new(),
            birds: Vec::new(),
            bird_timer: 6.0,
            storm: 0.0,
            storm_on: false,
            storm_timer: 90.0,
            bolt: None,
            sky: Layer::new(0, 0),
            sky_key: None,
            tod: 0,
            n_islands: 3,
            traffic: 4,
            smoke_on: true,
            storms_on: true,
            needs_init: true,
        }
    }

    fn light(&self) -> Light {
        light_at(cycle_phase(self.tod, self.phase), self.storm)
    }

    fn init_world(&mut self, cols: u16, rows: u16) {
        self.size = (cols, rows);
        self.needs_init = false;
        self.sky_key = None;
        self.w = cols as usize;
        self.h = rows as usize * 2;
        self.islands.clear();
        self.lighthouse = None;
        self.ships.clear();
        self.puffs.clear();
        self.birds.clear();
        self.bolt = None;
        if self.w < 20 || self.h < 20 {
            return;
        }
        let mut rng = rand::rng();
        let (w, h) = (self.w as f64, self.h as f64);
        self.floor = (h * 0.88) as i32;
        self.clouds = pixel::make_clouds(self.w, (h * 0.8) as i32);

        // (x, y, half width at full size, haze, dock side)
        let wide = [
            (0.41, 0.60, 0.165, 26, 0.0, 1),
            (0.83, 0.40, 0.105, 15, 0.12, -1),
            (0.12, 0.30, 0.080, 11, 0.25, 1),
            (0.66, 0.75, 0.075, 11, 0.05, 1),
            (0.92, 0.70, 0.070, 10, 0.10, -1),
        ];
        // Tall, narrow screens (phones) stack the islands instead.
        let tall = [
            (0.40, 0.70, 0.27, 26, 0.0, 1),
            (0.70, 0.45, 0.18, 15, 0.12, -1),
            (0.28, 0.23, 0.17, 11, 0.25, 1),
            (0.80, 0.82, 0.15, 11, 0.05, -1),
            (0.82, 0.16, 0.14, 10, 0.10, -1),
        ];
        let slots = if self.w < self.h { tall } else { wide };
        for (i, &(fx, fy, fw, max, haze, side)) in slots.iter().take(self.n_islands).enumerate() {
            let hw = ((w * fw) as i32).clamp(6, max);
            let cx = (w * fx + rng.random_range(-0.015..0.015) * w) as i32;
            self.islands.push(make_island(&mut rng, cx, h * fy, hw, haze, side, i == 0));
        }
        let home = &self.islands[0];
        let lh_hw = 5;
        let lh_x = home.cx - home.hw - 11 - lh_hw;
        if lh_x > lh_hw + 1 {
            self.lighthouse = Some(make_lighthouse(&mut rng, lh_x, lh_hw));
        }

        // Start with a ship tied up and one passing by.
        if self.traffic > 0 {
            let mut s = self.new_ship(&mut rng, Kind::Liner);
            let (x, y) = self.berth(0, Kind::Liner);
            s.x = x;
            s.y = y;
            s.flip = false;
            s.task = Task::Docked(0);
            s.timer = 12.0;
            self.ships.push(s);
        }
        if self.traffic > 1 {
            let mut s = self.new_ship(&mut rng, Kind::Balloon);
            s.x = w * 0.55;
            self.ships.push(s);
        }
    }

    // ── Ships ──

    /// Where a ship of this kind sits when tied up at an island.
    fn berth(&self, i: usize, kind: Kind) -> (f64, f64) {
        let isle = &self.islands[i];
        let g = isle.ground(self.time);
        if kind == Kind::Cargo {
            // Hovers over the dock so it can lower its crates onto it.
            ((isle.cx + isle.side * (isle.hw + DOCK_LEN / 2)) as f64, (g - 9) as f64)
        } else {
            let gap = 1 + kind.half() * 6 / 10;
            ((isle.dock_tip() + isle.side * gap) as f64, (g - 1) as f64)
        }
    }

    fn free_dock(&self, rng: &mut ThreadRng, kind: Kind, not: Option<usize>) -> Option<usize> {
        let free: Vec<usize> = (0..self.islands.len())
            .filter(|&i| Some(i) != not && kind.fits(i))
            .filter(|&i| !self.ships.iter().any(|s| s.task == Task::ToDock(i) || s.task == Task::Docked(i)))
            .collect();
        (!free.is_empty()).then(|| free[rng.random_range(0..free.len())])
    }

    /// A ship just off screen, passing through.
    fn new_ship(&self, rng: &mut ThreadRng, kind: Kind) -> Ship {
        let colors = LIVERY[rng.random_range(0..LIVERY.len())];
        let from_left = kind == Kind::Balloon || chance(rng, 0.5);
        let dir = if from_left { 1.0 } else { -1.0 };
        let lane = rng.random_range(0.17..0.75) * self.h as f64;
        Ship {
            kind,
            sprite: make_ship(kind, colors),
            x: if from_left { -18.0 } else { self.w as f64 + 18.0 },
            y: lane,
            vx: dir * kind.speed(),
            vy: 0.0,
            flip: !from_left,
            task: Task::Pass,
            timer: 0.0,
            lane,
            phase: rng.random_range(0.0..TAU),
            behind: chance(rng, 0.5),
            has_crates: kind == Kind::Cargo,
            rope: 2.0,
        }
    }

    /// Send a ship in from the side its dock faces.
    fn send_to(&self, s: &mut Ship, i: usize) {
        s.task = Task::ToDock(i);
        s.behind = false;
        s.x = if self.islands[i].side > 0 { self.w as f64 + 18.0 } else { -18.0 };
        s.y = self.berth(i, s.kind).1 - 6.0;
        s.vx = -self.islands[i].side as f64 * s.kind.speed();
        s.flip = s.vx < 0.0;
    }

    fn spawn_ship(&mut self, rng: &mut ThreadRng) {
        let kind = match rng.random_range(0..100) {
            0..=21 => Kind::Liner,
            22..=46 => Kind::Cargo,
            47..=54 => Kind::Galleon,
            55..=72 => Kind::Balloon,
            _ => Kind::Courier,
        };
        let mut s = self.new_ship(rng, kind);
        if chance(rng, 0.75) {
            if let Some(i) = self.free_dock(rng, kind, None) {
                self.send_to(&mut s, i);
            }
        }
        self.ships.push(s);
    }

    fn update_ships(&mut self, dt: f64, rng: &mut ThreadRng) {
        self.ship_timer -= dt;
        if self.ship_timer <= 0.0 {
            self.ship_timer = rng.random_range(3.0..8.0);
            if self.ships.len() < self.traffic {
                self.spawn_ship(rng);
            }
        }
        let stormy = self.storm > 0.3;
        let w = self.w as f64;

        let mut ships = std::mem::take(&mut self.ships);
        for k in 0..ships.len() {
            // Look for a dock with the other ships' plans in view.
            let hop = matches!(ships[k].task, Task::Docked(_)) && ships[k].timer - dt <= 0.0 && ships[k].kind == Kind::Courier;
            let shelter = stormy && ships[k].task == Task::Pass && ships[k].x > 0.0 && ships[k].x < w;
            let mut next = None;
            if (hop && chance(rng, 0.6)) || shelter {
                std::mem::swap(&mut self.ships, &mut ships);
                let here = match self.ships[k].task {
                    Task::Docked(i) => Some(i),
                    _ => None,
                };
                next = self.free_dock(rng, self.ships[k].kind, here);
                std::mem::swap(&mut self.ships, &mut ships);
            }
            let s = &mut ships[k];
            s.phase += dt;
            if shelter {
                if let Some(i) = next {
                    s.task = Task::ToDock(i);
                    s.behind = false;
                }
            }

            match s.task {
                Task::Pass if s.kind == Kind::Balloon => {
                    let push = self.wind * (1.0 + self.storm);
                    s.vx += (push - s.vx) * (dt * 0.5).min(1.0);
                    s.vy = 0.6 * (s.phase * 0.4).sin() - 2.0 * self.storm;
                }
                Task::Pass => {
                    let dir = if s.flip { -1.0 } else { 1.0 };
                    s.vx += (dir * s.kind.speed() - s.vx) * dt.min(1.0);
                    s.vy = (s.lane + 1.5 * (s.phase * 0.5).sin() - s.y) * 0.5;
                }
                Task::ToDock(i) => {
                    let (tx, ty) = self.berth(i, s.kind);
                    let (dx, dy) = (tx - s.x, ty - s.y);
                    let d = (dx * dx + dy * dy).sqrt();
                    if d < 0.8 {
                        s.task = Task::Docked(i);
                        s.vx = 0.0;
                        s.vy = 0.0;
                        s.timer = match s.kind {
                            Kind::Courier => rng.random_range(4.0..8.0),
                            Kind::Cargo => 16.0,
                            _ => rng.random_range(16.0..30.0),
                        };
                    } else {
                        // Slow down smoothly on the way in.
                        let want = s.kind.speed().min(0.5 + d * 0.5);
                        let k = (dt * 2.0).min(1.0);
                        s.vx += (dx / d * want - s.vx) * k;
                        s.vy += (dy / d * want - s.vy) * k;
                        if dx.abs() > 4.0 {
                            s.flip = dx < 0.0;
                        }
                    }
                }
                Task::Docked(i) => {
                    let (tx, ty) = self.berth(i, s.kind);
                    let k = (dt * 4.0).min(1.0);
                    s.x += (tx - s.x) * k;
                    s.y += (ty - s.y) * k;
                    if s.kind == Kind::Cargo {
                        // Lower the crates, let go, wind the rope back up.
                        if s.has_crates {
                            s.rope += dt * 1.0;
                            if s.rope >= 6.0 {
                                s.has_crates = false;
                                self.islands[i].crates = 25.0;
                            }
                        } else {
                            s.rope = (s.rope - dt * 1.5).max(0.0);
                        }
                    }
                    if !stormy {
                        s.timer -= dt;
                    }
                    if s.timer <= 0.0 {
                        s.task = next.map_or(Task::Leave, Task::ToDock);
                        s.flip = self.islands[i].side < 0;
                    }
                }
                Task::Leave => {
                    let dir = if s.flip { -1.0 } else { 1.0 };
                    s.vx += (dir * s.kind.speed() - s.vx) * (dt * 0.6).min(1.0);
                    s.vy += (-1.5 - s.vy) * (dt * 0.6).min(1.0);
                }
            }
            s.x += s.vx * dt;
            s.y += s.vy * dt;
        }
        ships.retain(|s| s.x > -20.0 && s.x < w + 20.0 && s.y > -6.0);
        self.ships = ships;
    }

    // ── Everything else ──

    fn update_islands(&mut self, dt: f64, rng: &mut ThreadRng) {
        let t = self.time;
        for isle in &mut self.islands {
            let g = isle.ground(t);
            isle.crates = (isle.crates - dt).max(0.0);
            for home in &mut isle.homes {
                home.timer -= dt;
                if home.timer <= 0.0 {
                    home.burning = !home.burning;
                    home.timer = if home.burning { rng.random_range(25.0..60.0) } else { rng.random_range(10.0..35.0) };
                }
                if home.burning && self.smoke_on && chance(rng, dt * 2.6) {
                    let life = rng.random_range(3.5..5.5);
                    self.puffs.push(Puff {
                        x: (isle.cx + home.chimney.0) as f64,
                        y: (g + home.chimney.1) as f64,
                        vx: 0.0,
                        vy: -rng.random_range(3.0..4.0),
                        life,
                        max: life,
                        r0: 0.5,
                        r1: 1.7,
                        alpha: 0.6,
                        mist: false,
                    });
                }
            }
            if let Some(fx) = isle.waterfall {
                if chance(rng, dt * 5.0) {
                    let life = rng.random_range(1.5..3.0);
                    self.puffs.push(Puff {
                        x: (isle.cx + fx) as f64 + rng.random_range(-2.0..2.0),
                        y: fall_end(isle, g, self.floor) as f64,
                        vx: rng.random_range(-1.0..1.0),
                        vy: -rng.random_range(0.2..1.0),
                        life,
                        max: life,
                        r0: 0.6,
                        r1: 2.0,
                        alpha: 0.4,
                        mist: true,
                    });
                }
            }
            for v in &mut isle.villagers {
                if v.pause > 0.0 {
                    v.pause -= dt;
                } else if (v.target - v.x).abs() < 0.2 {
                    v.pause = rng.random_range(1.0..6.0);
                    // Anywhere on the grass, or out along the dock.
                    let (lo, hi) = (isle.hw as f64 - 2.0, (isle.hw + DOCK_LEN - 2) as f64);
                    let r = rng.random_range(-lo..hi);
                    v.target = r * isle.side as f64;
                } else {
                    v.x += (v.target - v.x).signum() * 2.2 * dt;
                }
            }
        }

        for p in &mut self.puffs {
            if !p.mist {
                p.vx += (self.wind - p.vx) * (0.5 * dt).min(1.0);
                p.vy += (-1.4 - p.vy) * (0.5 * dt).min(1.0);
            }
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.life -= dt;
        }
        self.puffs.retain(|p| p.life > 0.0);

        // A small flock crosses now and then.
        self.bird_timer -= dt;
        if self.bird_timer <= 0.0 && self.storm < 0.2 {
            self.bird_timer = rng.random_range(15.0..35.0);
            let left = chance(rng, 0.5);
            let y = rng.random_range(0.08..0.6) * self.h as f64;
            let v = rng.random_range(8.0..11.0);
            for i in 0..rng.random_range(3..=5) {
                let back = 6.0 * ((i + 1) / 2) as f64;
                let up = if i % 2 == 0 { 1.0 } else { -1.0 } * 2.5 * ((i + 1) / 2) as f64;
                self.birds.push(Bird {
                    x: if left { -3.0 - back } else { self.w as f64 + 3.0 + back },
                    y: y + up,
                    vx: if left { v } else { -v },
                    phase: i as f64 * 0.9,
                });
            }
        }
        let w = self.w as f64;
        for b in &mut self.birds {
            b.x += b.vx * dt;
            b.phase += dt * 9.0;
        }
        self.birds.retain(|b| b.x > -25.0 && b.x < w + 25.0);
    }

    fn update_storm(&mut self, dt: f64, rng: &mut ThreadRng) {
        if !self.storms_on {
            self.storm_on = false;
        } else {
            self.storm_timer -= dt;
            if self.storm_timer <= 0.0 {
                self.storm_on = !self.storm_on;
                self.storm_timer = if self.storm_on { rng.random_range(25.0..40.0) } else { rng.random_range(100.0..200.0) };
            }
        }
        let step = dt / 8.0;
        self.storm = if self.storm_on { (self.storm + step).min(1.0) } else { (self.storm - step).max(0.0) };

        if let Some(b) = &mut self.bolt {
            b.life -= dt * 2.5;
            if b.life <= 0.0 {
                self.bolt = None;
            }
        } else if self.storm > 0.7 && chance(rng, dt * 0.2) {
            let mut x = rng.random_range(5..self.w as i32 - 5);
            let mut path = Vec::new();
            for y in 4..self.floor {
                path.push((x, y));
                x += rng.random_range(-1..=1);
            }
            self.bolt = Some(Bolt { path, life: 1.0 });
        }
    }

    /// Repaint the sky gradient, sun and moon (only when the light has
    /// visibly changed).
    fn rebuild_sky(&mut self) {
        let phase = if self.tod == 0 { (self.phase * CYCLE_SECS * 2.0) as i32 } else { -(self.tod as i32) };
        let key = (phase, (self.storm * 25.0) as i32);
        if self.sky_key == Some(key) {
            return;
        }
        self.sky_key = Some(key);
        let lt = self.light();
        let mut sky = Layer::new(self.w, self.h);
        pixel::paint_day_sky(&mut sky, self.h as i32, &lt, 1.0 - 0.8 * self.storm);
        self.sky = sky;
    }

    // ── Painting ──

    fn paint(&self) -> Canvas {
        let lt = self.light();
        let pal = &lt.pal;
        let t = self.time;
        let (w, h) = (self.w as i32, self.h as i32);
        let mut c = Canvas::from_layer(&self.sky);

        // Stars.
        pixel::paint_night_stars(&mut c, self.floor, t, (lt.night - 0.35) / 0.65 * (1.0 - self.storm));
        // Lightning, behind everything, with a soft flash on the sky.
        if let Some(b) = &self.bolt {
            for p in c.pix.iter_mut() {
                *p = mix(*p, (200, 205, 235), 0.18 * b.life);
            }
            for &(x, y) in &b.path {
                c.blend(x, y, (245, 240, 255), b.life);
                c.blend(x + 1, y, (190, 190, 255), 0.4 * b.life);
            }
        }
        pixel::paint_clouds(&mut c, &self.clouds, self.floor, pal);
        self.paint_floor(&mut c, pal, 0);

        for s in self.ships.iter().filter(|s| s.behind) {
            self.paint_ship(&mut c, s, &lt);
        }
        // Hazy (far) islands first.
        let mut order: Vec<usize> = (0..self.islands.len()).collect();
        order.sort_by(|&a, &b| self.islands[b].haze.total_cmp(&self.islands[a].haze));
        for i in order {
            if i == 0 {
                self.paint_lighthouse(&mut c, &lt);
            }
            self.paint_island(&mut c, &self.islands[i], &lt);
        }
        for p in &self.puffs {
            let age = 1.0 - p.life / p.max;
            let a = p.alpha * (age / 0.12).min(1.0) * (1.0 - age);
            let col = if p.mist { pal.foam } else { mix(pal.steam, pal.ash, 0.25) };
            c.disk(p.x, p.y, p.r0 + (p.r1 - p.r0) * age, col, a);
        }
        for b in &self.birds {
            let col = pal.lit((60, 60, 72));
            let (x, y) = (b.x.round() as i32, (b.y - 0.4 * b.phase.cos()).round() as i32);
            c.set(x, y, col);
            for i in 1..=2 {
                let oy = -(b.phase.sin() * i as f64 * 0.8).round() as i32;
                c.set(x - i, y + oy, col);
                c.set(x + i, y + oy, col);
            }
        }
        for s in self.ships.iter().filter(|s| !s.behind) {
            self.paint_ship(&mut c, s, &lt);
        }
        self.paint_floor(&mut c, pal, 1);

        // Rain.
        if self.storm > 0.2 {
            let a = (self.storm - 0.2) * 0.35;
            for i in 0..(self.w * 2 / 3) as i32 {
                let fall = t * 55.0 + hash(i, 0, 21) * 500.0;
                let y = (fall % (h as f64 + 8.0)) as i32;
                let x = (hash(i, (fall / (h as f64 + 8.0)) as i32, 22) * w as f64) as i32;
                for k in 0..3 {
                    c.blend(x + k / 2, y + k, (190, 205, 225), a);
                }
            }
        }
        c
    }

    /// The sea of clouds along the bottom: one bank behind the islands
    /// and a thicker one in front.
    fn paint_floor(&self, c: &mut Canvas, pal: &Palette, bank: u32) {
        let (rise, alpha, drift) = if bank == 0 { (5.0, 0.55, 0.05) } else { (0.0, 0.92, 0.11) };
        for x in 0..self.w as i32 {
            let q = x as f64 - self.time * drift * 10.0;
            let top = self.floor as f64 - rise + 5.0 - 6.0 * vnoise1(q * 0.06, 31 + bank) - 2.5 * vnoise1(q * 0.21, 41 + bank);
            for y in (top.floor() as i32).max(0)..self.h as i32 {
                let d = y as f64 - top;
                let billow = 2.5 * vnoise1(q * 0.12 + y as f64 * 0.35, 51 + bank);
                let col = mix(pal.cloud_hi, pal.cloud_lo, ((d + billow - 1.0) / 8.0).clamp(0.0, 1.0));
                c.blend(x, y, col, alpha * (d + 0.4).clamp(0.0, 1.0));
            }
        }
    }

    fn paint_lighthouse(&self, c: &mut Canvas, lt: &Light) {
        let Some(l) = &self.lighthouse else { return };
        let home = &self.islands[0];
        let g0 = home.ground(self.time);
        let g = g0 + l.dy;
        let pal = &lt.pal;
        c.stamp_at(&l.sprite, l.cx - l.hw - ISLE_PAD, g - ISLE_UP, false, |p| pal.lit(p));

        // Rope bridge, sagging in the middle and swaying a little.
        let (x0, x1) = (l.cx + l.hw, home.cx - home.hw);
        let n = (x1 - x0).max(1);
        for i in 0..=n {
            let q = i as f64 / n as f64;
            let sag = 4.0 * q * (1.0 - q) * (2.6 + 0.4 * (self.time * 1.1).sin());
            let y = (g as f64 + (g0 - g) as f64 * q + sag).round() as i32;
            c.set(x0 + i, y, pal.lit(scale(WOOD, if i % 2 == 0 { 1.1 } else { 0.8 })));
            c.blend(x0 + i, y - 2, pal.lit((110, 88, 62)), 0.8);
        }

        // The lamp sweeps round: its beam swings from side to side.
        let on = ((lt.night - 0.25) * 2.0 + self.storm).clamp(0.0, 1.0);
        if on > 0.0 {
            let (lx, ly) = (l.cx, g - 12);
            c.set(lx, ly, (255, 244, 200));
            c.disk(lx as f64, ly as f64, 2.0, LAMP, 0.35 * on);
            let a = (self.time * 0.7).cos();
            let len = (38.0 * a.abs()) as i32;
            for k in 2..len {
                let spread = 0.4 + k as f64 * 0.09;
                for dy in -(spread as i32)..=spread as i32 {
                    let fade = 1.0 - k as f64 / len as f64;
                    c.blend(lx + k * a.signum() as i32, ly + dy, (255, 240, 190), 0.3 * on * fade);
                }
            }
        }
    }

    fn paint_island(&self, c: &mut Canvas, isle: &Island, lt: &Light) {
        let t = self.time;
        let g = isle.ground(t);
        let cx = isle.cx;
        let pal = &lt.pal;
        let shade = |p: Rgb| mix(pal.lit(p), pal.sky_mid, isle.haze);

        // Loose rocks floating nearby, bobbing on their own.
        for k in 0..3 {
            let r = |n| hash(k, n, isle.seed);
            let x = cx + ((r(1) - 0.5) * 2.0 * isle.hw as f64 * 1.1) as i32;
            let below = 5.0 + rock_depth(x - cx, isle.hw, isle.seed) as f64 + 4.0 * r(2);
            let y = (isle.y + below + 1.2 * (t * 0.5 + r(3) * TAU).sin()).round() as i32;
            for (dx, dy, s) in [(-1, -1, 1.2), (0, -1, 1.2), (1, -1, 1.05), (-1, 0, 1.0), (0, 0, 0.9), (1, 0, 0.75), (if k == 1 { 1 } else { 0 }, 1, 0.65)] {
                c.set(x + dx, y + dy, shade(scale(if dy < 0 { GRASS_LO } else { ROCK }, s)));
            }
        }

        c.stamp_at(&isle.sprite, cx - isle.hw - ISLE_PAD, g - ISLE_UP, false, shade);

        // Waterfall: over the edge, down the rock, thinning into mist.
        if let Some(fx) = isle.waterfall {
            let end = fall_end(isle, g, self.floor);
            let wide = if isle.hw > 18 { 2 } else { 1 };
            for y in g..end {
                let q = (y - g) as f64 / (end - g).max(1) as f64;
                for i in 0..wide {
                    let run = vnoise1(y as f64 * 0.6 - t * 9.0, isle.seed ^ i as u32);
                    let col = mix(shade(WATER), pal.foam, 0.2 + 0.7 * run);
                    c.blend(cx + fx + i, y, col, 0.95 - 0.6 * q);
                }
            }
        }

        let warm = |c: &mut Canvas, x: i32, y: i32, a: f64| {
            c.blend(x, y, LAMP, a);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                c.glow(x + dx, y + dy, LAMP, 0.13 * a);
            }
        };
        let dark = (lt.night + 0.35 * self.storm).min(1.0);
        for home in &isle.homes {
            for &(dx, dy, at) in &home.windows {
                c.set(cx + dx, g + dy, shade((74, 84, 104)));
                let a = ((dark - at) * 12.0).clamp(0.0, 1.0);
                if a > 0.0 {
                    warm(c, cx + dx, g + dy, a);
                }
            }
        }

        // Windmill sails turn with the wind.
        if let Some((mx, my)) = isle.windmill {
            let turn = t * 0.28 * self.wind * (1.0 + self.storm);
            for b in 0..4 {
                let (s, k) = (turn + b as f64 * PI / 2.0).sin_cos();
                for i in 1..=6 {
                    let r = i as f64;
                    let col = if i < 2 { (110, 80, 56) } else { (246, 240, 224) };
                    c.put((cx + mx) as f64 + k * r, (g + my) as f64 + s * r, shade(col), 1.0);
                }
            }
        }

        if isle.crates > 0.0 {
            let x = cx + isle.side * (isle.hw + DOCK_LEN / 2);
            paint_crates(c, x, g - 3, &shade);
        }
        for v in &isle.villagers {
            let x = cx + v.x.round() as i32;
            c.set(x, g - 1, shade(scale(v.coat, 0.7)));
            c.set(x, g - 2, shade(v.coat));
            c.set(x, g - 3, shade((236, 190, 150)));
            if dark > 0.5 {
                warm(c, x + 1, g - 2, 0.8);
            }
        }
        // Dock lamp.
        let lamp = ((dark - 0.2) * 4.0).clamp(0.0, 1.0);
        let (lx, ly) = (isle.dock_tip(), g - 5);
        c.set(lx, ly, shade((210, 200, 170)));
        if lamp > 0.0 {
            c.disk(lx as f64, ly as f64, 2.0, LAMP, 0.25 * lamp);
            c.blend(lx, ly, (255, 235, 170), lamp);
        }
    }

    fn paint_ship(&self, c: &mut Canvas, s: &Ship, lt: &Light) {
        let pal = &lt.pal;
        let t = self.time;
        let haze = if s.behind { 0.22 } else { 0.0 };
        let shade = |p: Rgb| mix(pal.lit(p), pal.sky_mid, haze);
        let (x, y) = (s.x.round() as i32, s.y.round() as i32);
        let sp = &s.sprite;
        let dir = if s.flip { -1 } else { 1 };
        let ox = if s.flip { sp.layer.w as i32 - 1 - sp.ax } else { sp.ax };

        if let Task::Docked(i) = s.task {
            // Mooring line to the lamp post, and a gangplank.
            let isle = &self.islands[i];
            let tip = isle.dock_tip();
            if s.kind != Kind::Cargo {
                let n = (x - tip).abs();
                for k in 1..n {
                    let px = tip + isle.side * k;
                    c.blend(px, y + 1, shade(WOOD), 0.9);
                    if k % 2 == 0 {
                        c.blend(px, y - 2, shade((90, 76, 60)), 0.7);
                    }
                }
            }
        }
        if s.kind == Kind::Cargo && (s.has_crates || s.rope > 0.5) {
            let rope = s.rope.round() as i32;
            for k in 1..rope {
                c.set(x, y + k, shade((80, 66, 54)));
            }
            if s.has_crates {
                paint_crates(c, x, y + rope, &shade);
            }
        }

        c.stamp_at(&sp.layer, x - ox, y - sp.ay, s.flip, shade);

        let on = ((lt.night + 0.35 * self.storm - 0.2) * 3.0).clamp(0.0, 1.0);
        for &(dx, dy) in &sp.windows {
            c.blend(x + dir * dx, y + dy, LAMP, on);
            c.glow(x + dir * dx, y + dy + 1, LAMP, 0.12 * on);
        }
        if let Some((dx, dy)) = sp.prop {
            let docked = matches!(s.task, Task::Docked(_));
            let spin = if docked { 1 } else { (t * 12.0 + s.phase) as i32 % 3 - 1 };
            c.blend(x + dir * dx, y + dy + spin, shade((225, 225, 230)), 0.85);
            c.blend(x + dir * dx, y + dy - spin, shade((225, 225, 230)), 0.85);
        }
        if s.kind == Kind::Balloon {
            // The burner fires in bursts and lights up the envelope.
            let burst = (s.phase * 0.9).sin() > 0.35;
            if burst {
                let f = 0.7 + 0.3 * (t * 17.0).sin();
                c.blend(x, y - 2, (255, 180, 70), f);
                c.blend(x, y - 3, (255, 220, 130), f);
                for dy in -14..=-4i32 {
                    for dx in -5..=5i32 {
                        let d = ((dx * dx + (dy + 6) * (dy + 6)) as f64).sqrt() / 9.0;
                        if (dy + 10).pow(2) + dx * dx <= 36 {
                            c.glow(x + dx, y + dy, (255, 150, 60), 0.4 * f * (1.0 - d).max(0.0) * (0.25 + 0.75 * on));
                        }
                    }
                }
            }
        }
    }
}

/// The row where an island's waterfall has turned to mist.
fn fall_end(isle: &Island, ground: i32, floor: i32) -> i32 {
    (ground + isle.hw + 14).min(floor)
}

/// Two crates side by side with a third on top; `y` is the top row.
fn paint_crates(c: &mut Canvas, x: i32, y: i32, shade: &impl Fn(Rgb) -> Rgb) {
    for (dx, dy, k) in [(0, 0, 1.15), (-1, 1, 1.0), (0, 1, 0.75), (1, 1, 1.0), (-1, 2, 0.85), (0, 2, 0.65), (1, 2, 0.85)] {
        c.set(x + dx, y + dy, shade(scale((190, 140, 82), k)));
    }
}

// ── Mode trait ──────────────────────────────────────────────────────

impl Mode for SkyHarborMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.needs_init || self.size != (width, height) {
            self.init_world(width, height);
        }
        if self.islands.is_empty() {
            return;
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.phase = (self.phase + dt / CYCLE_SECS).rem_euclid(1.0);
        self.wind = 3.0 + 1.2 * (self.time * 0.06).sin();

        let mut rng = rand::rng();
        self.update_storm(dt, &mut rng);
        let gust = self.wind * (1.0 + self.storm);
        pixel::drift_clouds(&mut self.clouds, dt, gust, self.w, (self.h as f64 * 0.8) as i32);
        self.update_islands(dt, &mut rng);
        self.update_ships(dt, &mut rng);
        self.rebuild_sky();
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        if self.islands.is_empty() || self.size != (width, height) || self.sky_key.is_none() {
            return pixel::blank(width as usize, height as usize);
        }
        self.paint().to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("time", "Time of day", CYCLE_TIMES, self.tod),
            Param::slider("islands", "Islands", 2.0, 5.0, 1.0, self.n_islands as f64),
            Param::slider("traffic", "Ship traffic", 0.0, 8.0, 1.0, self.traffic as f64),
            Param::toggle("smoke", "Chimney smoke", self.smoke_on),
            Param::toggle("storms", "Storms", self.storms_on),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "time" => self.tod = (value.round() as usize).min(CYCLE_TIMES.len() - 1),
            "islands" => {
                let n = (value.round() as usize).clamp(2, 5);
                if n != self.n_islands {
                    self.n_islands = n;
                    self.needs_init = true;
                }
            }
            "traffic" => self.traffic = (value.round() as usize).min(8),
            "smoke" => self.smoke_on = value >= 0.5,
            "storms" => self.storms_on = value >= 0.5,
            _ => {}
        }
    }
}
