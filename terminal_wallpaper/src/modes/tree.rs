// ===== src/modes/tree.rs =====
//
// TreeMode
//
// One tree's whole life on a grassy hill, in half-block pixels.
//
//   - A squirrel buries an acorn; it sprouts, grows for years, turns
//     old and gnarled, drops an acorn and fades. The next tree grows
//     where that acorn landed.
//   - Every year has four seasons that blend into each other: blossom
//     and fresh leaves, a full green canopy, leaves that turn and fall
//     one by one and pile up on the grass, then snow on bare branches.
//   - Wind sways the branches, more at the tips, and gusts tug leaves
//     loose. Birds nest, butterflies and fireflies come out in summer,
//     and an owl visits on some nights.
//
// How it grows: the branches are made once as a skeleton in which each
// one knows its parent, its angle and the age it appears at. `pose`
// turns the skeleton into positions for the tree's current age and the
// wind, so growth is continuous. Leaves hang from branches and take
// their shape and colour from leaf.rs.
//
// Settings: season, year length, time of day, start as, animals.

use crate::color::ColorProvider;
use crate::leaf::{LeafKind, BLOSSOM, OAK};
use crate::mode_base::{Mode, Param};
use crate::pixel::{self, cycle_phase, hash, light_at, mix, scale, smoothstep, vnoise1, Canvas, Cloud, Layer, Light, Rgb, CYCLE_TIMES};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const SEASONS: &[&str] = &["Cycle", "Spring", "Summer", "Autumn", "Winter"];
/// Where in the year each held season sits.
const HOLD: [f64; 4] = [0.15, 0.38, 0.625, 0.90];
const STARTS: &[&str] = &["Acorn", "Full tree"];

/// Years a tree lives.
const LIFESPAN: f64 = 10.0;
/// With one season held, the tree stops ageing in its prime.
const PRIME: f64 = 7.0;
/// Seconds for one day and night, separate from the seasons.
const DAY_SECS: f64 = 100.0;
/// Seconds for the squirrel to bury the acorn.
const INTRO_SECS: f64 = 9.0;

const BARK: Rgb = (118, 86, 62);
const SNOW: Rgb = (238, 244, 252);
const FUR: Rgb = (176, 98, 52);
const FLOWERS: &[Rgb] = &[(250, 220, 90), (240, 120, 150), (250, 250, 250), (170, 130, 230)];
const WINGS: &[Rgb] = &[(255, 170, 60), (110, 170, 255), (255, 240, 130)];

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

/// Piecewise-linear lookup.
fn curve(points: &[(f64, f64)], x: f64) -> f64 {
    let mut prev = points[0];
    for &p in points {
        if x <= p.0 {
            let t = if p.0 > prev.0 { (x - prev.0) / (p.0 - prev.0) } else { 1.0 };
            return prev.1 + (p.1 - prev.1) * t;
        }
        prev = p;
    }
    prev.1
}

/// Tree height at an age, as a fraction of full size.
fn size_at(age: f64) -> f64 {
    curve(&[(0.0, 0.03), (0.12, 0.13), (0.5, 0.32), (1.0, 0.48), (2.0, 0.70), (3.0, 0.85), (5.0, 0.95), (9.0, 1.0)], age)
}

/// Snow lying on the ground and branches, 0..1.
fn snow_at(year: f64) -> f64 {
    if year > 0.5 { ((year - 0.79) / 0.09).clamp(0.0, 1.0) } else { (1.0 - year / 0.06).clamp(0.0, 1.0) }
}

/// Snow falling from the sky, 0..1.
fn snowfall_at(year: f64) -> f64 {
    smoothstep(0.76, 0.81, year) * (1.0 - smoothstep(0.93, 0.98, year))
}

fn grass_at(year: f64) -> Rgb {
    const KEYS: &[(f64, Rgb)] = &[
        (0.0, (122, 132, 84)),
        (0.12, (112, 172, 74)),
        (0.35, (88, 152, 62)),
        (0.55, (128, 148, 66)),
        (0.72, (158, 138, 74)),
        (1.0, (122, 132, 84)),
    ];
    let i = KEYS.windows(2).position(|k| year <= k[1].0).unwrap_or(0);
    mix(KEYS[i].1, KEYS[i + 1].1, (year - KEYS[i].0) / (KEYS[i + 1].0 - KEYS[i].0))
}

// ── The skeleton ────────────────────────────────────────────────────

struct Branch {
    parent: Option<usize>,
    /// Angle relative to the parent (the trunk: relative to straight up).
    bend: f64,
    /// Length as a fraction of the tree's full height.
    len: f64,
    /// Half thickness at the far end, relative to the trunk's base.
    thick: f64,
    /// Age in years at which it starts to grow.
    birth: f64,
    depth: u32,
    seed: f64,
}

/// A branch in place: both ends, and the half thickness at each.
#[derive(Clone, Copy)]
struct Pose {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    r0: f64,
    r1: f64,
    /// 0..1, how far this branch has grown.
    grown: f64,
    angle: f64,
}

struct Leaf {
    branch: usize,
    /// Where along the branch, and how far off it (in leaf sizes).
    along: f64,
    dx: f64,
    dy: f64,
    size: f64,
    angle: f64,
    /// 0 = back of the canopy, 1 = front.
    layer: f64,
    pick: f64,
    /// Points in the year at which it opens, turns and falls.
    opens: f64,
    turns: f64,
    falls: f64,
    /// Blossoms first (then `opens` is hidden behind it).
    blooms: bool,
    /// Old trees lose the leaves with the lowest vigour.
    vigour: f64,
    /// First leaves of the sprout, gone once real branches exist.
    sprout: bool,
}

impl Leaf {
    /// How open the leaf is at this point in the year, 0..1.
    fn open(&self, year: f64) -> f64 {
        if year >= self.falls { 0.0 } else { smoothstep(self.opens, self.opens + 0.07, year) }
    }

    fn bloom(&self, year: f64, age: f64) -> f64 {
        if !self.blooms || age < 1.8 {
            return 0.0;
        }
        let from = 0.03 + 0.06 * self.pick;
        let to = 0.17 + 0.07 * self.layer;
        smoothstep(from, from + 0.03, year) * (1.0 - smoothstep(to, to + 0.03, year))
    }
}

struct Tree {
    base_x: f64,
    branches: Vec<Branch>,
    leaves: Vec<Leaf>,
    /// Branches a nest and an owl can sit on.
    nest: usize,
    perch: usize,
    age: f64,
    acorn_dropped: bool,
}

fn grow_branch(out: &mut Vec<Branch>, rng: &mut ThreadRng, parent: usize, world: f64, bend: f64, len: f64, depth: u32) {
    if depth > 7 || len < 0.03 {
        return;
    }
    let idx = out.len();
    let births = [0.0, 0.0, 0.0, 0.15, 0.4, 0.85, 1.6, 2.4];
    out.push(Branch {
        parent: Some(parent),
        bend,
        len,
        thick: 0.60f64.powi(depth as i32 - 2),
        birth: births[depth as usize] + rng.random_range(0.0..0.3),
        depth,
        seed: rng.random_range(0.0..TAU),
    });
    let world = world + bend;
    let n = if depth <= 4 { rng.random_range(2..=3) } else { 2 };
    let spread = rng.random_range(0.40..0.62);
    for i in 0..n {
        let f = if n == 1 { 0.0 } else { i as f64 / (n - 1) as f64 * 2.0 - 1.0 };
        // Reach outward, but keep twigs from pointing at the ground.
        let mut b = f * spread + rng.random_range(-0.14..0.14);
        let next = world + b;
        if next.abs() > 1.45 {
            b -= next.signum() * (next.abs() - 1.45);
        }
        let l = len * rng.random_range(0.68..0.82);
        grow_branch(out, rng, idx, world, b, l, depth + 1);
    }
}

fn make_tree(rng: &mut ThreadRng, base_x: f64, age: f64) -> Tree {
    let mut branches = Vec::new();
    // A trunk of three slightly crooked pieces.
    let mut world = 0.0;
    for d in 0..3u32 {
        let bend = rng.random_range(-0.09..0.09) - world * 0.6;
        branches.push(Branch {
            parent: (d > 0).then(|| d as usize - 1),
            bend,
            len: 0.105,
            thick: [0.86, 0.76, 0.68][d as usize],
            birth: 0.0,
            depth: d,
            seed: rng.random_range(0.0..TAU),
        });
        world += bend;
    }
    // Main limbs from the top, and one lower down on either side.
    for a in [-0.78, -0.12, 0.62] {
        let bend = a + rng.random_range(-0.1..0.1);
        let len = rng.random_range(0.17..0.205);
        grow_branch(&mut branches, rng, 2, world, bend, len, 3);
    }
    let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
    let bend = side * rng.random_range(0.95..1.15);
    grow_branch(&mut branches, rng, 1, world, bend, 0.16, 3);

    let mut leaves = Vec::new();
    let mut leaf = |rng: &mut ThreadRng, branch: usize, sprout: bool| {
        let turns = rng.random_range(0.47..0.60);
        leaves.push(Leaf {
            branch,
            along: rng.random_range(0.35..1.1),
            dx: rng.random_range(-1.3..1.3),
            dy: rng.random_range(-1.2..0.9),
            size: rng.random_range(0.75..1.2),
            angle: rng.random_range(0.0..TAU),
            layer: rng.random_range(0.0..1.0),
            pick: rng.random_range(0.0..1.0),
            opens: if sprout { 0.0 } else { rng.random_range(0.09..0.18) },
            turns,
            falls: turns + rng.random_range(0.06..0.17),
            blooms: !sprout && chance(rng, 0.62),
            vigour: rng.random_range(0.0..1.0),
            sprout,
        });
    };
    for _ in 0..5 {
        leaf(rng, 2, true);
    }
    for (i, b) in branches.iter().enumerate() {
        let n = match b.depth {
            0..=3 => 0,
            4 => 1,
            5 => 2,
            _ => 3,
        };
        for _ in 0..n {
            leaf(rng, i, false);
        }
    }
    leaves.sort_by(|a, b| a.layer.total_cmp(&b.layer));

    let limbs: Vec<usize> = (0..branches.len()).filter(|&i| branches[i].depth == 3).collect();
    let nest = limbs[rng.random_range(0..limbs.len())];
    let perch = *limbs.last().unwrap();
    Tree { base_x, branches, leaves, nest, perch, age, acorn_dropped: false }
}

// ── Small things ────────────────────────────────────────────────────

struct Falling {
    x: f64,
    y: f64,
    phase: f64,
    size: f64,
    col: Rgb,
    petal: bool,
    /// The row it comes to rest on, below the hill's edge.
    rest: f64,
}

/// A leaf lying on the grass.
struct Litter {
    x: i32,
    rest: f64,
    col: Rgb,
    age: f64,
    petal: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Errand {
    Away(f64),
    Run(f64),
    Wait(f64),
    Up,
    Rest(f64),
    Down,
}

struct Squirrel {
    x: f64,
    /// Height up the trunk in pixels.
    up: f64,
    left: bool,
    errand: Errand,
    acorn: bool,
}

pub struct TreeMode {
    speed: f64,
    size: (u16, u16),
    w: usize,
    h: usize,
    /// Row of the hilltop, and the tree's full height in pixels.
    ground: f64,
    full: f64,
    time: f64,
    day: f64,
    days: u32,
    wind: f64,
    /// Seconds into burying the acorn, or None once it has sprouted.
    intro: Option<f64>,
    /// The year position last frame, to notice leaves letting go.
    last_year: f64,

    tree: Option<Tree>,
    falling: Vec<Falling>,
    litter: Vec<Litter>,
    clouds: Vec<Cloud>,
    squirrel: Squirrel,
    /// The next acorn: position, fall speed.
    acorn: Option<(f64, f64, f64)>,

    sky: Layer,
    sky_key: Option<(i32, i32)>,

    // Settings
    season: usize,
    year_secs: f64,
    tod: usize,
    start_full: bool,
    animals: bool,
}

impl TreeMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            size: (0, 0),
            w: 0,
            h: 0,
            ground: 0.0,
            full: 0.0,
            time: 0.0,
            day: 0.12,
            days: 0,
            wind: 0.4,
            intro: None,
            last_year: 0.0,
            tree: None,
            falling: Vec::new(),
            litter: Vec::new(),
            clouds: Vec::new(),
            squirrel: Squirrel { x: -10.0, up: 0.0, left: false, errand: Errand::Away(12.0), acorn: false },
            acorn: None,
            sky: Layer::new(0, 0),
            sky_key: None,
            season: 0,
            year_secs: 80.0,
            tod: 0,
            start_full: false,
            animals: true,
        }
    }

    fn init_world(&mut self, cols: u16, rows: u16) {
        self.size = (cols, rows);
        self.w = cols as usize;
        self.h = rows as usize * 2;
        self.sky_key = None;
        self.tree = None;
        if self.w < 16 || self.h < 20 {
            return;
        }
        let (w, h) = (self.w as f64, self.h as f64);
        self.ground = (h * 0.85).round();
        self.full = (h * 0.76).min(w * 0.92);
        self.clouds = pixel::make_clouds(self.w, (h * 0.5) as i32);
        self.plant(w * 0.5, self.start_full);
        self.falling.clear();
        self.litter.clear();
    }

    /// Start a new tree at `x`, as a buried acorn or already grown.
    fn plant(&mut self, x: f64, grown: bool) {
        let mut rng = rand::rng();
        let w = self.w as f64;
        self.tree = Some(make_tree(&mut rng, x, if grown { 4.08 } else { 0.05 }));
        self.intro = (!grown).then_some(0.0);
        self.acorn = None;
        self.last_year = self.year();
        self.squirrel = if grown {
            Squirrel { x: -10.0, up: 0.0, left: false, errand: Errand::Away(8.0), acorn: false }
        } else {
            let left = chance(&mut rng, 0.5);
            Squirrel { x: if left { w + 5.0 } else { -5.0 }, up: 0.0, left, errand: Errand::Run(x), acorn: true }
        };
    }

    /// Where we are in the year, 0..1.
    fn year(&self) -> f64 {
        if self.season > 0 {
            return HOLD[self.season - 1];
        }
        match (self.intro, &self.tree) {
            // Winter melts away while the acorn is buried.
            (Some(t), _) => (0.96 + 0.09 * (t / INTRO_SECS).min(1.0)).rem_euclid(1.0),
            (None, Some(tree)) => tree.age.rem_euclid(1.0),
            _ => 0.0,
        }
    }

    fn light(&self) -> Light {
        light_at(cycle_phase(self.tod, self.day), 0.45 * snowfall_at(self.year()))
    }

    /// The grass line at a column.
    fn hill(&self, x: f64) -> f64 {
        let u = (x - self.w as f64 * 0.5) / self.w as f64;
        self.ground + u * u * self.h as f64 * 0.22 + 1.6 * (vnoise1(x * 0.07, 5) - 0.5)
    }

    /// Every branch in place for the tree's age and the wind.
    fn pose(&self, tree: &Tree) -> Vec<Pose> {
        let t = self.time;
        let size = size_at(tree.age);
        let trunk = self.full * 0.050 * curve(&[(0.0, 0.06), (0.5, 0.16), (1.0, 0.27), (3.0, 0.6), (6.0, 0.85), (10.0, 1.1)], tree.age);
        let mut out: Vec<Pose> = Vec::with_capacity(tree.branches.len());
        for b in &tree.branches {
            let grown = smoothstep(0.0, 0.9, tree.age - b.birth + if b.depth < 3 { 1.0 } else { 0.0 });
            let sway = self.wind * 0.011 * b.depth as f64 * ((t * 1.5 + b.seed * 0.35 + b.depth as f64 * 0.5).sin() + 0.45);
            let (x0, y0, r0, base) = match b.parent {
                Some(p) => (out[p].x1, out[p].y1, out[p].r1, out[p].angle),
                None => (tree.base_x, self.hill(tree.base_x) + 1.0, trunk, 0.0),
            };
            // Old wood twists a little more each year.
            let gnarl = 0.10 * (tree.age - 7.0).clamp(0.0, 3.0) / 3.0 * (b.seed * 3.0).sin();
            let angle = base + b.bend + sway + gnarl;
            let len = b.len * size * grown * self.full;
            let r1 = trunk * b.thick * grown;
            out.push(Pose { x0, y0, x1: x0 + angle.sin() * len, y1: y0 - angle.cos() * len, r0: r0.min(trunk), r1, grown, angle });
        }
        out
    }

    fn leaf_px(&self, age: f64) -> f64 {
        (self.full * 0.036).clamp(1.1, 3.0) * (0.55 + 0.45 * size_at(age))
    }

    /// Where a leaf hangs, and how big it is drawn (0 = not there).
    fn leaf_at(&self, tree: &Tree, l: &Leaf, pose: &[Pose]) -> (f64, f64, f64) {
        let p = &pose[l.branch];
        let mut size = self.leaf_px(tree.age) * l.size;
        if l.sprout {
            size *= 0.8 * (1.0 - smoothstep(0.7, 1.1, tree.age));
        } else {
            size *= smoothstep(0.15, 0.6, p.grown);
            if l.vigour < (tree.age - 8.0) * 0.32 {
                size = 0.0;
            }
        }
        let flutter = self.wind * 0.35 * (self.time * 3.1 + l.angle * 5.0).sin();
        let s = self.leaf_px(tree.age);
        let x = p.x0 + (p.x1 - p.x0) * l.along + l.dx * s + flutter;
        let y = p.y0 + (p.y1 - p.y0) * l.along + l.dy * s;
        (x, y, size)
    }

    // ── Updating ──

    fn drop_leaf(&mut self, rng: &mut ThreadRng, x: f64, y: f64, col: Rgb, petal: bool) {
        if self.falling.len() < 220 {
            self.falling.push(Falling {
                x,
                y,
                phase: rng.random_range(0.0..TAU),
                size: if petal { 0.6 } else { rng.random_range(0.9..1.4) },
                col,
                petal,
                rest: rng.random_range(0.0..(self.h as f64 - self.ground) * 0.8),
            });
        }
    }

    fn update_leaves(&mut self, dt: f64, rng: &mut ThreadRng) {
        let year = self.year();
        let from = self.last_year;
        self.last_year = year;
        // Ignore jumps (a setting changed) and the turn of the year.
        let moving = year > from && year - from < 0.05;
        let Some(tree) = &self.tree else { return };
        let mut drops = Vec::new();
        if self.intro.is_none() {
            let held = self.season > 0;
            // While a season is held, leaves drift down without running out.
            let drift = match (held, year) {
                (true, y) if y > 0.5 && y < 0.75 => 1.0,
                (true, y) if y < 0.25 => 0.5,
                _ => 0.0,
            } * size_at(tree.age);
            let gust = (self.wind - 0.7).max(0.0);
            let letting_go = moving && year > 0.05 && year < 0.8;
            if letting_go || (drift > 0.0 && chance(rng, dt * (3.0 + 14.0 * gust) * drift)) {
                let pose = self.pose(tree);
                if letting_go {
                    for l in &tree.leaves {
                        let fell = l.falls > from && l.falls <= year && chance(rng, 0.5);
                        let petals = l.bloom(year, tree.age) > 0.1 && chance(rng, dt * 0.03 * (1.0 + 4.0 * gust));
                        if fell || petals {
                            let (x, y, size) = self.leaf_at(tree, l, &pose);
                            if size > 0.0 {
                                let col = if petals { BLOSSOM.color(0.2, 1.0, l.pick) } else { OAK.color(0.75, l.turns, l.pick) };
                                drops.push((x, y, col, petals));
                            }
                        }
                    }
                } else {
                    let l = &tree.leaves[rng.random_range(0..tree.leaves.len())];
                    let (x, y, size) = self.leaf_at(tree, l, &pose);
                    let petal = year < 0.25;
                    if size > 0.0 && !l.sprout {
                        let col = if petal { BLOSSOM.color(0.2, 1.0, l.pick) } else { OAK.color(0.75, l.turns, l.pick) };
                        drops.push((x, y, col, petal));
                    }
                }
            }
        }
        for (x, y, col, petal) in drops {
            self.drop_leaf(rng, x, y, col, petal);
        }

        let mut landed = Vec::new();
        let wind = self.wind;
        let mut falling = std::mem::take(&mut self.falling);
        falling.retain_mut(|f| {
            // Side to side like a pendulum, slowing at each turn.
            f.phase += dt * 2.4;
            f.x += (f.phase.cos() * 5.0 + wind * 2.2) * dt;
            f.y += (3.2 + 2.2 * f.phase.cos().abs()) * dt * if f.petal { 0.8 } else { 1.0 };
            if f.y >= self.hill(f.x) + f.rest {
                landed.push(Litter { x: f.x.round() as i32, rest: f.rest, col: f.col, age: 0.0, petal: f.petal });
                return false;
            }
            f.x > -4.0 && f.x < self.w as f64 + 4.0
        });
        self.falling = falling;
        self.litter.extend(landed);
        // Leaves rot away under the snow; petals fade within the season.
        let rot = 60.0 / self.year_secs;
        let cold = snow_at(year);
        for l in &mut self.litter {
            l.age += dt * rot * if l.petal { 6.0 } else { 1.0 + 6.0 * cold };
        }
        self.litter.retain(|l| l.age < 45.0);
        if self.litter.len() > 420 {
            let extra = self.litter.len() - 420;
            self.litter.drain(..extra);
        }
    }

    fn update_life(&mut self, dt: f64, rng: &mut ThreadRng) {
        if let Some(t) = self.intro {
            let t = t + dt;
            self.intro = (t < INTRO_SECS).then_some(t);
            return;
        }
        let held = self.season > 0;
        let (w, year) = (self.w as f64, self.year());
        let Some(tree) = &mut self.tree else { return };
        if !held || tree.age < PRIME {
            tree.age += dt / self.year_secs;
        }
        // In its last autumn the old tree drops one more acorn.
        if !held && tree.age > LIFESPAN - 0.4 && !tree.acorn_dropped {
            tree.acorn_dropped = true;
            let reach = (w * 0.14).min(self.full * 0.3);
            let off = rng.random_range(0.4..1.0) * if tree.base_x > w * 0.5 { -reach } else { reach };
            let x = tree.base_x + off;
            self.acorn = Some((x, self.ground - self.full * 0.55, 0.0));
        }
        let over = !held && tree.age >= LIFESPAN - 0.02 && year > 0.5;
        if let Some((x, y, vy)) = &mut self.acorn {
            let u = (*x - w * 0.5) / w;
            let rest = self.ground + u * u * self.h as f64 * 0.22;
            *vy += 30.0 * dt;
            *y += *vy * dt;
            if *y > rest {
                *y = rest;
                *vy = if *vy > 8.0 { -*vy * 0.3 } else { 0.0 };
            }
        }
        if over {
            let x = self.acorn.map_or(w * 0.5, |a| a.0);
            self.plant(x, false);
        }
    }

    fn update_squirrel(&mut self, dt: f64, rng: &mut ThreadRng) {
        let w = self.w as f64;
        let Some(tree) = &self.tree else { return };
        let (base, age) = (tree.base_x, tree.age);
        let climb = self.full * size_at(age) * 0.26;
        let burying = self.intro.is_some();
        // Cross half the screen in about three seconds when burying.
        let pace = if burying { (w * 0.5 + 5.0) / 3.0 } else { 20.0 };
        let s = &mut self.squirrel;
        match s.errand {
            Errand::Away(t) => {
                s.errand = Errand::Away(t - dt);
                if t <= 0.0 && snow_at(self.last_year) < 0.5 {
                    s.left = chance(rng, 0.5);
                    s.x = if s.left { w + 5.0 } else { -5.0 };
                    s.errand = Errand::Run(if age > 2.0 && chance(rng, 0.6) { base } else { rng.random_range(0.15..0.85) * w });
                }
            }
            Errand::Run(to) => {
                s.left = to < s.x;
                let step = pace * dt;
                if (to - s.x).abs() <= step {
                    s.x = to;
                    s.errand = if s.x < -4.0 || s.x > w + 4.0 {
                        Errand::Away(rng.random_range(8.0..25.0))
                    } else if burying {
                        Errand::Wait(2.4)
                    } else if age > 2.0 && to == base && chance(rng, 0.8) {
                        Errand::Up
                    } else {
                        Errand::Wait(rng.random_range(1.0..4.0))
                    };
                } else {
                    s.x += (to - s.x).signum() * step;
                }
            }
            Errand::Wait(t) => {
                s.errand = Errand::Wait(t - dt);
                if t <= 0.0 {
                    s.acorn = false;
                    let r = rng.random_range(0.0..1.0);
                    s.errand = if burying || r < 0.35 {
                        Errand::Run(if s.x > w * 0.5 { w + 5.0 } else { -5.0 })
                    } else if age > 2.0 && r < 0.7 {
                        Errand::Run(base)
                    } else {
                        Errand::Run(rng.random_range(0.15..0.85) * w)
                    };
                }
            }
            Errand::Up => {
                s.up += 14.0 * dt;
                if s.up >= climb {
                    s.errand = Errand::Rest(rng.random_range(2.0..7.0));
                }
            }
            Errand::Rest(t) => {
                s.up = climb;
                s.errand = if t <= 0.0 { Errand::Down } else { Errand::Rest(t - dt) };
            }
            Errand::Down => {
                s.up -= 16.0 * dt;
                if s.up <= 0.0 {
                    s.up = 0.0;
                    s.errand = Errand::Wait(1.0);
                }
            }
        }
    }

    fn rebuild_sky(&mut self) {
        let day = if self.tod == 0 { (self.day * 400.0) as i32 } else { -(self.tod as i32) };
        let grey = snowfall_at(self.year());
        let key = (day, (grey * 20.0) as i32);
        if self.sky_key == Some(key) {
            return;
        }
        self.sky_key = Some(key);
        let mut sky = Layer::new(self.w, self.h);
        // The horizon sits behind the far hills.
        pixel::paint_day_sky(&mut sky, self.h as i32, &self.light(), 1.0 - 0.6 * grey);
        self.sky = sky;
    }

    // ── Painting ──

    fn paint(&self) -> Canvas {
        let lt = self.light();
        let pal = &lt.pal;
        let year = self.year();
        let snow = snow_at(year);
        let t = self.time;
        let mut c = Canvas::from_layer(&self.sky);
        pixel::paint_night_stars(&mut c, self.ground as i32, t, (lt.night - 0.35) / 0.65 * (1.0 - snowfall_at(year)));
        pixel::paint_clouds(&mut c, &self.clouds, self.ground as i32, pal);
        self.paint_land(&mut c, &lt, year, snow);

        let Some(tree) = &self.tree else { return c };
        if self.intro.is_none() {
            let pose = self.pose(tree);
            // An old tree fades away over its last winter.
            let fade = if self.season == 0 { smoothstep(LIFESPAN - 0.20, LIFESPAN - 0.03, tree.age) } else { 0.0 };
            let before = (fade > 0.0).then(|| c.pix.clone());
            self.paint_leaves(&mut c, tree, &pose, &lt, year, false);
            self.paint_wood(&mut c, tree, &pose, &lt, snow);
            if self.animals {
                self.paint_residents(&mut c, tree, &pose, &lt, year);
            }
            self.paint_leaves(&mut c, tree, &pose, &lt, year, true);
            if let Some(before) = before {
                for (p, b) in c.pix.iter_mut().zip(&before) {
                    *p = mix(*p, *b, fade);
                }
            }
        }

        for f in &self.falling {
            let col = pal.lit(f.col);
            if f.petal {
                c.put(f.x, f.y, col, 0.9);
            } else {
                // Tumbles as it swings.
                OAK.paint(&mut c, f.x, f.y, f.size, f.phase * 0.8, col, 1.0);
            }
        }
        if let Some((x, y, _)) = self.acorn {
            paint_acorn(&mut c, x.round() as i32, y.round() as i32, &lt);
        }
        if self.animals || self.intro.is_some() {
            self.paint_squirrel(&mut c, tree, &lt);
        }
        if self.animals {
            self.paint_summer_life(&mut c, &lt, year);
        }

        // Falling snow, near flakes bigger and quicker.
        let fall = snowfall_at(year);
        if fall > 0.0 {
            for i in 0..(self.w * 3 / 4) as i32 {
                if hash(i, 1, 61) > fall {
                    continue;
                }
                let near = hash(i, 2, 61);
                let drop = t * (5.0 + 7.0 * near) + hash(i, 3, 61) * 400.0;
                let span = self.h as f64 + 4.0;
                let x = hash(i, (drop / span) as i32, 62) * self.w as f64 + 2.5 * (t * 0.8 + i as f64).sin() + self.wind * 8.0 * (drop % span) / span;
                c.put(x.rem_euclid(self.w as f64), drop % span - 2.0, pal.lit(SNOW), 0.45 + 0.5 * near);
            }
        }
        c
    }

    fn paint_land(&self, c: &mut Canvas, lt: &Light, year: f64, snow: f64) {
        let pal = &lt.pal;
        let grass = grass_at(year);
        let (w, h) = (self.w as i32, self.h as i32);
        let bottom = self.h as f64;
        for x in 0..w {
            let xf = x as f64;
            // Two ranges of far hills.
            for (k, up, wave, haze) in [(0u32, 0.24, 0.035, 0.62), (1, 0.13, 0.055, 0.36)] {
                let top = self.ground - bottom * up * (0.45 + 0.75 * vnoise1(xf * wave + 3.0, 71 + k));
                let wood = mix(scale(grass, 0.8), (70, 96, 82), 0.4);
                for y in top as i32..h {
                    let bumpy = 0.94 + 0.12 * hash(x / 2, y, 81 + k);
                    let col = mix(scale(wood, bumpy), SNOW, snow * 0.8);
                    c.set(x, y, mix(pal.lit(col), pal.sky_hor, haze));
                }
            }
            // The hill the tree stands on.
            let top = self.hill(xf).round() as i32;
            for y in top..h {
                let d = (y - top) as f64;
                let r = hash(x, y, 91);
                let mut col = scale(grass, 1.06 - 0.022 * d + 0.12 * (r - 0.5));
                // Snow settles and melts in patches.
                let patch = 0.6 * vnoise1(xf * 0.22 + y as f64 * 0.4, 93) + 0.4 * r;
                if snow > patch * 0.95 {
                    col = scale(SNOW, 1.0 - 0.008 * d - 0.05 * r);
                }
                c.set(x, y, pal.lit(col));
            }
            // Blades of grass along the edge, nodding in the wind.
            if hash(x, 0, 95) > 0.55 && snow < 0.5 {
                let nod = (self.time * 2.0 + xf * 0.5).sin() * self.wind;
                c.put(xf + nod * 0.6, (top - 1) as f64, pal.lit(scale(grass, 1.1)), 0.85);
            }
        }
        // Flowers open in spring and are gone by late summer.
        let bloom = smoothstep(0.08, 0.18, year) * (1.0 - smoothstep(0.42, 0.5, year));
        if bloom > 0.0 {
            for x in 0..w {
                let r = hash(x, 4, 97);
                if r > 0.80 && hash(x, 5, 97) < bloom {
                    let y = self.hill(x as f64) + 1.0 + hash(x, 6, 97) * (bottom - self.ground - 2.0);
                    let col = FLOWERS[(hash(x, 7, 97) * FLOWERS.len() as f64) as usize];
                    c.put(x as f64, y, pal.lit(col), 1.0);
                }
            }
        }
        for l in &self.litter {
            let y = (self.hill(l.x as f64) + l.rest).round() as i32;
            let a = ((45.0 - l.age) / 15.0).clamp(0.0, 1.0) * (1.0 - 0.9 * snow);
            c.blend(l.x, y, pal.lit(scale(l.col, 0.92)), a);
        }
    }

    fn paint_wood(&self, c: &mut Canvas, tree: &Tree, pose: &[Pose], lt: &Light, snow: f64) {
        let pal = &lt.pal;
        // A sprout is green before it is woody.
        let bark = mix((120, 160, 80), BARK, smoothstep(0.15, 0.9, tree.age));
        let old = smoothstep(7.5, 10.0, tree.age);
        let bark = mix(bark, (112, 102, 94), 0.6 * old);
        let sun_left = lt.sun.or(lt.moon).is_none_or(|s| s.0 < 0.5);
        for (b, p) in tree.branches.iter().zip(pose) {
            if p.grown < 0.05 {
                continue;
            }
            let (dx, dy) = (p.x1 - p.x0, p.y1 - p.y0);
            let steps = (dx.abs().max(dy.abs()) * 1.5).ceil().max(1.0);
            for i in 0..=steps as i32 {
                let q = i as f64 / steps;
                let mut r = p.r0 + (p.r1 - p.r0) * q;
                if b.parent.is_none() {
                    r *= 1.0 + 0.7 * (1.0 - q).powi(3); // roots
                }
                let (x, y) = (p.x0 + dx * q, p.y0 + dy * q);
                if r < 0.7 {
                    c.put(x, y, pal.lit(scale(bark, 0.92)), (0.45 + r).min(1.0));
                } else {
                    let ri = r.ceil() as i32;
                    for ox in -ri..=ri {
                        let k = (r - (ox as f64).abs() + 0.5).clamp(0.0, 1.0);
                        if k > 0.4 {
                            let side = ox as f64 / r * if sun_left { 1.0 } else { -1.0 };
                            let (px, py) = ((x + ox as f64).round(), y.round());
                            let ridge = 0.16 * (hash(px as i32, (py * 0.5) as i32, 33) - 0.5);
                            c.put(px, py, pal.lit(scale(bark, 0.96 - 0.26 * side + ridge)), 1.0);
                        }
                    }
                }
                // Snow lies along anything that is not too steep.
                if snow > 0.0 && b.depth >= 3 && p.angle.sin().abs() > 0.35 && hash(b.depth as i32 * 97 + i, (b.seed * 100.0) as i32, 35) < snow {
                    c.put(x, y - r.max(0.5) - 0.4, pal.lit(SNOW), 0.95);
                }
            }
        }
    }

    /// Leaves and blossom: the back of the canopy goes behind the
    /// branches (`front` false), the rest in front.
    fn paint_leaves(&self, c: &mut Canvas, tree: &Tree, pose: &[Pose], lt: &Light, year: f64, front: bool) {
        let pal = &lt.pal;
        let s = size_at(tree.age) * self.full;
        let mid = (tree.base_x, self.ground - s * 0.62);
        let sun_x = lt.sun.or(lt.moon).map_or(0.0, |p| (0.5 - p.0) * 0.5);
        for l in tree.leaves.iter().filter(|l| (l.layer > 0.4) == front) {
            let (x, y, size) = self.leaf_at(tree, l, pose);
            if size <= 0.2 {
                continue;
            }
            let bloom = l.bloom(year, tree.age);
            let open = l.open(year);
            if bloom <= 0.0 && open <= 0.0 {
                continue;
            }
            // Lit from above and from the sun's side, with light moving
            // through the canopy as it sways.
            let up = ((mid.1 - y) / (s * 0.45)).clamp(-1.0, 1.0);
            let across = ((mid.0 - x) / (s * 0.45)).clamp(-1.0, 1.0) * sun_x * 2.0;
            let dapple = 0.07 * (self.time * 1.2 + x * 0.35 + y * 0.22).sin();
            let shade = 0.70 + 0.36 * l.layer + 0.13 * up + 0.12 * across + dapple;
            let mut draw = |kind: &LeafKind, size: f64, col: Rgb| kind.paint(c, x, y, size, l.angle + 0.15 * self.wind * (self.time * 2.0 + l.angle).sin(), pal.lit(scale(col, shade)), 1.0);
            if open > 0.0 {
                draw(&OAK, size * (0.35 + 0.65 * open), OAK.color(year, l.turns, l.pick));
            }
            if bloom > 0.0 {
                draw(&BLOSSOM, size * 0.95 * bloom, mix(BLOSSOM.color(year, 1.0, l.pick), BLOSSOM.spring, l.pick * 0.6));
            }
        }
    }

    /// The nesting bird and the owl.
    fn paint_residents(&self, c: &mut Canvas, tree: &Tree, pose: &[Pose], lt: &Light, year: f64) {
        let pal = &lt.pal;
        let t = self.time;
        if tree.age > 2.6 && year > 0.05 && year < 0.42 {
            let p = &pose[tree.nest];
            let (nx, ny) = (p.x1.round() as i32, (p.y1 - 1.0).round() as i32);
            for (dx, dy) in [(-2, 0), (-1, 1), (0, 1), (1, 1), (2, 0)] {
                c.set(nx + dx, ny + dy, pal.lit((142, 106, 66)));
            }
            if lt.night < 0.6 {
                // Sits, then flies off for food and comes back.
                let k = t % 22.0;
                let trip = if k < 12.0 {
                    0.0
                } else if k < 15.0 {
                    (k - 12.0) / 3.0
                } else if k < 18.0 {
                    1.0
                } else {
                    (22.0 - k) / 4.0
                };
                let dir = if nx as f64 > self.w as f64 * 0.5 { 1.0 } else { -1.0 };
                let x = nx as f64 + dir * trip * trip * (self.w as f64 * 0.6 + 8.0);
                let y = ny as f64 - 1.0 - trip * 14.0;
                let (bx, by) = (x.round() as i32, y.round() as i32);
                let blue = pal.lit((70, 120, 200));
                c.set(bx, by, blue);
                c.set(bx - 1, by, blue);
                if trip > 0.0 {
                    let flap = -(t * 14.0).sin() * 2.0;
                    c.set(bx - 1, by + flap.round() as i32, pal.lit((110, 160, 230)));
                    c.set(bx, by + (flap * 0.5).round() as i32, pal.lit((110, 160, 230)));
                } else {
                    c.set(bx + 1, by - 1, blue);
                    c.set(bx + 2, by - 1, pal.lit((250, 180, 70)));
                    c.set(bx, by - i32::from((t * 1.7).sin() > 0.6), pal.lit((236, 150, 100)));
                }
            }
        }
        // An owl on some nights.
        if tree.age > 3.0 && lt.night > 0.75 && (self.tod == 3 || hash(self.days as i32, 0, 45) > 0.4) {
            let p = &pose[tree.perch];
            let (x, y) = ((p.x0 + (p.x1 - p.x0) * 0.7).round() as i32, (p.y0 + (p.y1 - p.y0) * 0.7 - p.r0).round() as i32);
            for dy in -4..=-1 {
                for dx in -1..=2 {
                    if dy > -4 || dx == -1 || dx == 2 {
                        c.set(x + dx, y + dy, scale((118, 96, 78), 0.55 + 0.08 * (dy + dx).rem_euclid(2) as f64));
                    }
                }
            }
            if t % 5.0 > 0.18 {
                let look = i32::from(t % 14.0 > 9.0);
                c.set(x - 1 + look, y - 3, (255, 214, 90));
                c.set(x + 1 + look, y - 3, (255, 214, 90));
            }
        }
    }

    fn paint_squirrel(&self, c: &mut Canvas, tree: &Tree, lt: &Light) {
        let s = &self.squirrel;
        if matches!(s.errand, Errand::Away(_)) {
            return;
        }
        let pal = &lt.pal;
        let (fur, tail, belly) = (pal.lit(FUR), pal.lit(scale(FUR, 1.25)), pal.lit((236, 206, 170)));
        let t = self.time;
        let moving = matches!(s.errand, Errand::Run(_) | Errand::Up | Errand::Down);
        if s.up > 0.0 {
            // On the trunk, head up (or down), hugging one side.
            let x = tree.base_x.round() as i32 + 1;
            let y = (self.hill(tree.base_x) - s.up).round() as i32;
            let d = if s.errand == Errand::Down { 1 } else { -1 };
            for k in 0..3 {
                c.set(x, y + d * k, fur);
            }
            c.set(x + 1, y + d * 2, fur);
            for k in 0..3 {
                c.set(x + i32::from((t * 5.0).sin() > 0.0) * i32::from(k == 2), y - d * (k + 1), tail);
            }
            return;
        }
        let f = if s.left { -1 } else { 1 };
        let x = s.x.round() as i32;
        let hop = if moving { (t * 14.0).sin().abs() * 1.6 } else { 0.0 };
        let y = (self.hill(s.x) - 1.0 - hop).round() as i32;
        let digging = self.intro.is_some() && !moving;
        // Body, head, then a tail curling up behind.
        c.set(x, y, fur);
        c.set(x - f, y, fur);
        c.set(x + f, y, belly);
        c.set(x, y - 1, fur);
        let nod = i32::from(digging && (t * 9.0).sin() > 0.0);
        c.set(x + f, y - 2 + nod, fur);
        c.set(x + 2 * f, y - 1 + nod, fur);
        c.set(x + f, y - 1, fur);
        let flick = i32::from((t * 6.0).sin() > 0.7);
        for (dx, dy) in [(-2, 0), (-3, -1), (-3, -2), (-2 - flick, -3)] {
            c.set(x + dx * f, y + dy, tail);
        }
        if s.acorn {
            paint_acorn(c, x + 3 * f, y + nod, lt);
        }
        if digging {
            for i in 0..3 {
                let q = (t * 2.5 + i as f64 / 3.0) % 1.0;
                c.put(s.x + (3.0 + 4.0 * q) * f as f64, y as f64 + 1.0 - 9.0 * q * (1.0 - q), pal.lit((120, 86, 56)), 1.0);
            }
        }
    }

    /// Butterflies by day, fireflies by night.
    fn paint_summer_life(&self, c: &mut Canvas, lt: &Light, year: f64) {
        let warm = smoothstep(0.18, 0.26, year) * (1.0 - smoothstep(0.46, 0.52, year));
        if warm <= 0.0 {
            return;
        }
        let t = self.time;
        let (w, deep) = (self.w as f64, self.h as f64 - self.ground);
        for i in 0..14 {
            let r = |n| hash(i, n, 47);
            let x = w * (0.06 + 0.88 * r(1)) + 9.0 * (t * (0.23 + 0.2 * r(2)) + r(3) * TAU).sin();
            let y = self.ground - 1.0 - (self.h as f64 * 0.16) * r(4) + deep * 0.3 + 3.5 * (t * (0.5 + 0.4 * r(5)) + r(6) * TAU).sin();
            if lt.night > 0.5 {
                let on = (0.5 + 0.5 * (t * (1.0 + r(7)) + r(8) * TAU).sin()).powi(3) * warm;
                let (xi, yi) = (x.round() as i32, y.round() as i32);
                c.blend(xi, yi, (225, 255, 120), on);
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    c.glow(xi + dx, yi + dy, (170, 220, 70), 0.28 * on);
                }
            } else if i < 4 && lt.night < 0.3 {
                let col = lt.pal.lit(WINGS[i as usize % WINGS.len()]);
                let flap = i32::from((t * 11.0 + r(9) * PI).sin() > 0.0);
                let (xi, yi) = (x.round() as i32, (y - 4.0).round() as i32);
                c.set(xi, yi, lt.pal.lit((60, 46, 40)));
                c.blend(xi - 1, yi - flap, col, warm);
                c.blend(xi + 1, yi - flap, col, warm);
            }
        }
    }
}

fn paint_acorn(c: &mut Canvas, x: i32, y: i32, lt: &Light) {
    c.set(x, y - 1, lt.pal.lit((108, 74, 46)));
    c.set(x, y, lt.pal.lit((206, 146, 74)));
}

// ── Mode trait ──────────────────────────────────────────────────────

impl Mode for TreeMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.size != (width, height) {
            self.init_world(width, height);
        }
        if self.tree.is_none() {
            return;
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.day += dt / DAY_SECS;
        if self.day >= 1.0 {
            self.day -= 1.0;
            self.days += 1;
        }
        let t = self.time;
        let gust = (t * 0.19).sin().max(0.0).powi(6);
        self.wind = 0.45 + 0.2 * (t * 0.31).sin() + 0.9 * gust;

        let mut rng = rand::rng();
        pixel::drift_clouds(&mut self.clouds, dt, 1.5 + 2.0 * self.wind, self.w, (self.h as f64 * 0.5) as i32);
        self.update_life(dt, &mut rng);
        self.update_leaves(dt, &mut rng);
        self.update_squirrel(dt, &mut rng);
        self.rebuild_sky();
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        if self.tree.is_none() || self.size != (width, height) || self.sky_key.is_none() {
            return pixel::blank(width as usize, height as usize);
        }
        self.paint().to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("season", "Season", SEASONS, self.season),
            Param::slider("year", "Year length (seconds)", 30.0, 300.0, 10.0, self.year_secs),
            Param::choice("time", "Time of day", CYCLE_TIMES, self.tod),
            Param::choice("start", "Start as", STARTS, usize::from(self.start_full)),
            Param::toggle("animals", "Animals", self.animals),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "season" => self.season = (value.round() as usize).min(SEASONS.len() - 1),
            "year" => self.year_secs = value.clamp(30.0, 300.0),
            "time" => self.tod = (value.round() as usize).min(CYCLE_TIMES.len() - 1),
            "start" => {
                let full = value >= 0.5;
                if full != self.start_full {
                    self.start_full = full;
                    self.size = (0, 0); // start over
                }
            }
            "animals" => self.animals = value >= 0.5,
            _ => {}
        }
    }
}
