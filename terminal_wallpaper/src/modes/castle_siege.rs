// ===== src/modes/castle_siege.rs =====
//
// Two castles trade fire across a field, in half-block pixels.
//
// Each side is a `Tower`. It knows:
//   - its plan: the shape it is always building toward,
//   - its cells: the stones actually standing,
//   - its strength: how much stands, which decides what it throws. The
//     side that is behind throws big, slow shots; the side that is ahead
//     throws small, quick ones.
//
// Nothing floats. After every hit, stones that no longer connect to the
// ground come loose: big pieces drop whole, small ones crumble into
// rubble that piles up and is used again for repairs. Repairs only grow
// out of stones that are standing, and go faster the worse the damage,
// so neither side falls for good.
//
// Each tower also builds a catapult, which becomes a cannon if it
// survives long enough. It fires a much bigger shot now and then, and
// the enemy aims for it. Now and then a tower gets a new plan and slowly
// rebuilds itself into another shape.
//
// Settings: time of day, tower shape, battle pace, repair speed, big
// weapons.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{
    self, blank, cycle_phase, hash, light_at, mix, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1, Canvas,
    Cloud, Layer, Light, Rgb, CYCLE_TIMES,
};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const GRAVITY: f64 = 44.0;
/// Loose pieces with at least this many stones fall whole.
const BIG_PIECE: usize = 10;
const DAY_SECS: f64 = 150.0;
const MAX_GRAINS: usize = 350;
const MAX_PILE: usize = 6;

const SHAPES: &[&str] = &["Changing", "Keep", "Twin towers", "Spire"];

const WOOD: Rgb = (150, 104, 62);
const DARK_WOOD: Rgb = (92, 62, 40);
const IRON: Rgb = (70, 74, 86);
const FIRE: &[Rgb] = &[(255, 232, 130), (255, 160, 50), (225, 80, 30)];

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

// ── Plans: the shapes towers build toward ───────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Block {
    Stone,
    Trim,
    Window,
    Door,
    Roof,
}

type Cells = Vec<Option<Block>>;

#[derive(Clone)]
struct Plan {
    cells: Cells,
    count: usize,
    /// Centre column of the flat spot where the big weapon stands.
    mount: f64,
    /// Columns that fly a flag.
    flags: Vec<usize>,
}

/// Draws a plan with heights counted up from the ground.
struct Drafter {
    w: i32,
    h: i32,
    cells: Cells,
}

impl Drafter {
    fn put(&mut self, x: i32, up: i32, b: Block) {
        if x >= 0 && x < self.w && up >= 0 && up < self.h {
            self.cells[((self.h - 1 - up) * self.w + x) as usize] = Some(b);
        }
    }

    /// A block of wall over columns x0..x1, `tall` stones high, with a
    /// lighter ledge on top.
    fn wall(&mut self, x0: i32, x1: i32, tall: i32) {
        for x in x0..x1 {
            for up in 0..tall {
                self.put(x, up, if up == tall - 1 { Block::Trim } else { Block::Stone });
            }
        }
    }

    /// Battlements on top of a wall.
    fn teeth(&mut self, x0: i32, x1: i32, tall: i32) {
        let big = self.w >= 24;
        for x in x0..x1 {
            let i = x - x0;
            if if big { i % 4 < 2 } else { i % 2 == 0 } {
                self.put(x, tall, Block::Trim);
                if big {
                    self.put(x, tall + 1, Block::Trim);
                }
            }
        }
    }

    /// A pointed roof.
    fn roof(&mut self, x0: i32, x1: i32, base: i32) {
        let (mut a, mut b, mut up) = (x0 - 1, x1 + 1, base);
        while a < b {
            for x in a..b {
                self.put(x, up, Block::Roof);
            }
            // Two rows per step makes it steep.
            if (up - base) % 2 == 1 || self.w < 24 {
                a += 1;
                b -= 1;
            }
            up += 1;
        }
    }

    /// Windows up the middle of a tower.
    fn windows(&mut self, x: i32, from: i32, to: i32) {
        let mut up = from;
        while up + 2 < to {
            self.put(x, up, Block::Window);
            if self.w >= 24 {
                self.put(x, up + 1, Block::Window);
            }
            up += if self.w >= 24 { 7 } else { 4 };
        }
    }

    fn door(&mut self, x: i32) {
        let (half, tall): (i32, i32) = if self.w >= 24 { (2, 6) } else { (1, 3) };
        for dx in -half..=half {
            for up in 0..tall - (dx.abs() == half) as i32 {
                self.put(x + dx, up, Block::Door);
            }
        }
    }
}

/// `shape` is 1 Keep, 2 Twin towers, 3 Spire. Drawn facing right.
fn make_plan(shape: usize, w: usize, h: usize, faces_right: bool, rng: &mut ThreadRng) -> Plan {
    let mut d = Drafter { w: w as i32, h: h as i32, cells: vec![None; w * h] };
    let (wf, hf) = (w as f64, h as f64);
    let mut at = |f: f64| ((f + rng.random_range(-0.025..0.025)) * hf).round().max(2.0) as i32;
    let col = |f: f64| (f * wf).round() as i32;
    let wi = w as i32;
    let (mount, flags);

    match shape {
        1 => {
            // A broad keep behind a wall, with a turret at each end.
            let (wall, keep, side) = (at(0.32), at(0.64), at(0.48));
            let (a, b, t) = (col(0.24), col(0.76), col(0.18).max(2));
            d.wall(0, wi, wall);
            d.teeth(0, wi, wall);
            for (x0, x1) in [(0, t), (wi - t, wi)] {
                d.wall(x0, x1, side);
                d.teeth(x0, x1, side);
                d.windows((x0 + x1) / 2, wall / 2 + 1, side);
            }
            d.wall(a, b, keep);
            let lip = if w >= 24 { 2 } else { 1 };
            d.teeth(a, a + lip, keep);
            d.teeth(b - lip, b, keep);
            d.windows(a + (b - a) / 4, wall + 1, keep);
            d.windows(b - 1 - (b - a) / 4, wall + 1, keep);
            d.door(wi / 2);
            mount = (a + b) as f64 / 2.0 - 0.5;
            flags = vec![a, wi - t / 2 - 1, t / 2];
        }
        2 => {
            // Two roofed towers joined by a wall.
            let (wall, back, front) = (at(0.42), at(0.70), at(0.62));
            let t = col(0.25).max(2);
            d.wall(0, wi, wall);
            for (x0, x1, tall) in [(0, t, back), (wi - t, wi, front)] {
                d.wall(x0, x1, tall);
                d.roof(x0, x1, tall);
                d.windows((x0 + x1) / 2, wall / 3 + 1, tall);
            }
            d.windows(col(0.38), wall / 2, wall);
            d.windows(col(0.62), wall / 2, wall);
            d.door(wi / 2);
            mount = wf / 2.0 - 0.5;
            flags = vec![t / 2, wi - t / 2 - 1];
        }
        _ => {
            // Steps up to one tall spire at the back.
            let (base, mid, spire) = (at(0.26), at(0.44), at(0.76));
            let (m, s0, s1) = (col(0.80), col(0.08), col(0.32).max(col(0.08) + 2));
            d.wall(0, wi, base);
            d.teeth(m, wi, base);
            d.wall(0, m, mid);
            d.teeth(m - 1, m, mid);
            d.wall(s0, s1, spire);
            d.roof(s0, s1, spire);
            d.windows((s0 + s1) / 2, mid / 2, spire);
            d.windows(col(0.55), base / 2 + 1, mid);
            d.door(col(0.55));
            mount = (s1 + m) as f64 / 2.0 - 0.5;
            flags = vec![(s0 + s1) / 2, wi - 1];
        }
    }

    let mut plan = Plan {
        count: d.cells.iter().flatten().count(),
        cells: d.cells,
        mount,
        flags: flags.into_iter().map(|c: i32| c.clamp(0, wi - 1) as usize).collect(),
    };
    if !faces_right {
        for row in plan.cells.chunks_mut(w) {
            row.reverse();
        }
        plan.mount = wf - 1.0 - plan.mount;
        for f in &mut plan.flags {
            *f = w - 1 - *f;
        }
    }
    plan
}

// ── Ammunition ──────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ammo {
    Arrow,
    Cannonball,
    IceBolt,
    Firebomb,
    Lightning,
    Boulder,
    /// The catapult's rock.
    Rock,
    /// The cannon's shell.
    Shell,
}

impl Ammo {
    /// Blast radius in stones, on a normal-sized tower.
    fn radius(self) -> f64 {
        match self {
            Ammo::Arrow => 0.6,
            Ammo::Cannonball => 1.9,
            Ammo::IceBolt => 2.3,
            Ammo::Firebomb => 2.8,
            Ammo::Lightning => 1.0,
            Ammo::Boulder => 3.7,
            Ammo::Rock => 4.8,
            Ammo::Shell => 6.0,
        }
    }

    /// Damage to a catapult or cannon.
    fn power(self) -> f64 {
        match self {
            Ammo::Arrow => 0.35,
            Ammo::Cannonball => 1.0,
            Ammo::IceBolt => 0.8,
            Ammo::Firebomb | Ammo::Lightning => 1.3,
            Ammo::Boulder => 1.7,
            Ammo::Rock => 2.2,
            Ammo::Shell => 3.0,
        }
    }

    /// Seconds before the tower can shoot again.
    fn reload(self) -> f64 {
        match self {
            Ammo::Arrow => 1.3,
            Ammo::Cannonball => 1.6,
            Ammo::IceBolt => 2.0,
            Ammo::Lightning => 2.4,
            Ammo::Firebomb => 2.5,
            _ => 2.8,
        }
    }

    /// Seconds in the air; longer means a higher arc.
    fn flight(self) -> f64 {
        match self {
            Ammo::Arrow => 1.2,
            Ammo::Cannonball => 1.4,
            Ammo::Shell => 0.95,
            Ammo::Boulder | Ammo::Rock => 2.0,
            _ => 1.7,
        }
    }

    fn colors(self) -> &'static [Rgb] {
        match self {
            Ammo::Arrow => &[(214, 190, 140)],
            Ammo::Cannonball => &[(74, 76, 88), (150, 140, 126)],
            Ammo::IceBolt => &[(170, 232, 255), (226, 248, 255), (90, 160, 230)],
            Ammo::Firebomb | Ammo::Shell => FIRE,
            Ammo::Lightning => &[(226, 180, 255), (255, 240, 255), (160, 100, 240)],
            Ammo::Boulder | Ammo::Rock => &[(126, 108, 90), (92, 78, 66)],
        }
    }

    /// Glows, so it lights up the night.
    fn bright(self) -> bool {
        matches!(self, Ammo::IceBolt | Ammo::Firebomb | Ammo::Lightning | Ammo::Shell)
    }

    /// What to throw, given how far ahead (+) or behind (-) this side is.
    fn pick(edge: f64, rng: &mut ThreadRng) -> Ammo {
        let table: &[(Ammo, u32)] = if edge < -0.10 {
            &[(Ammo::Boulder, 45), (Ammo::Firebomb, 30), (Ammo::Lightning, 15), (Ammo::IceBolt, 10)]
        } else if edge > 0.10 {
            &[(Ammo::Arrow, 50), (Ammo::Cannonball, 38), (Ammo::IceBolt, 12)]
        } else {
            &[(Ammo::Cannonball, 34), (Ammo::Arrow, 24), (Ammo::Firebomb, 16), (Ammo::IceBolt, 14), (Ammo::Lightning, 12)]
        };
        let mut roll = rng.random_range(0..table.iter().map(|t| t.1).sum::<u32>());
        for &(ammo, weight) in table {
            if roll < weight {
                return ammo;
            }
            roll -= weight;
        }
        Ammo::Cannonball
    }
}

// ── Towers ──────────────────────────────────────────────────────────

/// A loose piece falling straight down.
struct Chunk {
    /// (column, row) where each stone was when it broke off.
    stones: Vec<(i32, i32, Block)>,
    fallen: f64,
    vy: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Engine {
    Catapult,
    Cannon,
}

struct Weapon {
    kind: Engine,
    /// Centre column and bottom row, in tower cells.
    x: f64,
    y: f64,
    vy: f64,
    fell: f64,
    /// 0..1 while it is being put together.
    built: f64,
    hp: f64,
    reload: f64,
    /// Seconds since the last shot, for the arm and the recoil.
    since_shot: f64,
    shots: u32,
}

impl Weapon {
    fn full_hp(kind: Engine) -> f64 {
        if kind == Engine::Cannon { 6.0 } else { 4.0 }
    }
}

struct Tower {
    /// Screen position of cell (0, 0).
    x0: i32,
    y0: i32,
    w: usize,
    h: usize,
    faces_right: bool,
    stone: Rgb,
    banner: Rgb,

    plan: Plan,
    shape: usize,
    cells: Cells,
    /// 1 when just placed, fading to 0.
    fresh: Vec<f64>,
    /// Burnt black by an explosion, fading slowly.
    soot: Vec<f64>,
    chunks: Vec<Chunk>,
    /// Burning stones: (cell, seconds left).
    flames: Vec<(usize, f64)>,

    weapon: Option<Weapon>,
    /// Seconds until work on the next weapon starts.
    weapon_rest: f64,
    /// How far each flag is up, 0..1.
    flags: Vec<f64>,

    reload: f64,
    /// Fractions of a repair saved up.
    repair: f64,
    /// Seconds the masons are still frozen.
    frozen: f64,
    next_shape: f64,
}

/// A stone knocked loose: screen position and colour.
type Loss = Vec<(f64, f64, Rgb)>;

impl Tower {
    fn new(x0: i32, ground: i32, w: usize, h: usize, faces_right: bool, shape: usize, rng: &mut ThreadRng) -> Self {
        let plan = make_plan(shape, w, h, faces_right, rng);
        Self {
            x0,
            y0: ground - h as i32,
            w,
            h,
            faces_right,
            stone: if faces_right { (176, 142, 122) } else { (130, 146, 172) },
            banner: if faces_right { (222, 52, 58) } else { (62, 112, 232) },
            cells: plan.cells.clone(),
            flags: vec![1.0; plan.flags.len()],
            plan,
            shape,
            fresh: vec![0.0; w * h],
            soot: vec![0.0; w * h],
            chunks: Vec::new(),
            flames: Vec::new(),
            weapon: None,
            weapon_rest: rng.random_range(4.0..10.0),
            reload: rng.random_range(0.5..2.5),
            repair: 0.0,
            frozen: 0.0,
            next_shape: rng.random_range(45.0..75.0),
        }
    }

    fn at(&self, c: i32, r: i32) -> Option<Block> {
        if c < 0 || r < 0 || c >= self.w as i32 || r >= self.h as i32 {
            return None;
        }
        self.cells[r as usize * self.w + c as usize]
    }

    fn standing(&self) -> usize {
        self.cells.iter().flatten().count()
    }

    /// How much of the tower stands, 0..1.
    fn strength(&self) -> f64 {
        (self.standing() as f64 / self.plan.count.max(1) as f64).min(1.0)
    }

    /// How much matches the plan, 0..1.
    fn finished(&self) -> f64 {
        let good = self.cells.iter().zip(&self.plan.cells).filter(|(a, b)| b.is_some() && a == b).count();
        good as f64 / self.plan.count.max(1) as f64
    }

    /// Row of the highest stone in a column (h if there is none).
    fn top(&self, c: i32) -> i32 {
        (0..self.h as i32).find(|&r| self.at(c, r).is_some()).unwrap_or(self.h as i32)
    }

    /// Size compared to a normal tower, for blast sizes.
    fn size(&self) -> f64 {
        (self.w as f64 / 38.0).clamp(0.3, 1.3)
    }

    /// Half the width of the big weapon.
    fn weapon_half(&self) -> i32 {
        if self.w >= 24 { 4 } else { 2 }
    }

    fn base_color(&self, b: Block) -> Rgb {
        match b {
            Block::Stone => self.stone,
            Block::Trim => mix(self.stone, (255, 250, 240), 0.22),
            Block::Window => (40, 38, 58),
            Block::Door => DARK_WOOD,
            Block::Roof => mix(self.banner, (60, 40, 50), 0.35),
        }
    }

    fn lose(&self, c: i32, r: i32, b: Block, loss: &mut Loss) {
        loss.push(((self.x0 + c) as f64, (self.y0 + r) as f64, scale(self.base_color(b), 0.85)));
    }

    /// Knock out the stones around a cell, then let go of anything that
    /// has nothing under it any more.
    fn blast(&mut self, cx: f64, cy: f64, radius: f64, ammo: Ammo, rng: &mut ThreadRng, loss: &mut Loss) {
        let reach = radius.ceil() as i32 + 3;
        let (c0, r0) = (cx.floor() as i32, cy.floor() as i32);
        for r in r0 - reach..=r0 + reach {
            for c in c0 - reach..=c0 + reach {
                let Some(b) = self.at(c, r) else { continue };
                let i = r as usize * self.w + c as usize;
                let d = (c as f64 + 0.5 - cx).hypot(r as f64 + 0.5 - cy);
                let hit = if ammo == Ammo::Lightning {
                    // A thin split straight down.
                    (c - c0).abs() <= 1 && r >= r0 - 1 && (r - r0) < (9.0 * self.size()) as i32 && !(c != c0 && chance(rng, 0.45))
                } else {
                    d < radius * rng.random_range(0.8..1.1) || (c, r) == (c0, r0)
                };
                if hit {
                    self.cells[i] = None;
                    self.lose(c, r, b, loss);
                } else if d < radius + 2.0 && ammo != Ammo::Arrow && ammo != Ammo::IceBolt {
                    self.soot[i] = 1.0;
                }
                if !hit && ammo == Ammo::Firebomb && d < radius + 2.5 && self.flames.len() < 40 && chance(rng, 0.35) {
                    self.flames.push((i, rng.random_range(1.5..4.5)));
                }
            }
        }
        if ammo == Ammo::IceBolt {
            self.frozen = 2.5;
        }
        self.drop_loose(loss);
    }

    /// Find stones that no longer connect to the ground.
    fn drop_loose(&mut self, loss: &mut Loss) {
        let (w, h) = (self.w as i32, self.h as i32);
        let mut seen = vec![false; self.cells.len()];
        // Everything reachable from the bottom row is held up.
        for c in 0..w {
            self.flood(c, h - 1, &mut seen);
        }
        for r in 0..h {
            for c in 0..w {
                let piece = self.flood(c, r, &mut seen);
                if piece.is_empty() {
                    continue;
                }
                for &(pc, pr, _) in &piece {
                    self.cells[(pr * w + pc) as usize] = None;
                }
                if piece.len() >= BIG_PIECE {
                    self.chunks.push(Chunk { stones: piece, fallen: 0.0, vy: 0.0 });
                } else {
                    for (pc, pr, b) in piece {
                        self.lose(pc, pr, b, loss);
                    }
                }
            }
        }
    }

    /// The unseen stones joined to a cell.
    fn flood(&self, c: i32, r: i32, seen: &mut [bool]) -> Vec<(i32, i32, Block)> {
        let mut piece = Vec::new();
        let mut todo = vec![(c, r)];
        while let Some((c, r)) = todo.pop() {
            let Some(b) = self.at(c, r) else { continue };
            let i = r as usize * self.w + c as usize;
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            piece.push((c, r, b));
            todo.extend([(c - 1, r), (c + 1, r), (c, r - 1), (c, r + 1)]);
        }
        piece
    }

    /// Move falling pieces. Returns the screen position of each landing.
    fn fall(&mut self, dt: f64, rng: &mut ThreadRng, loss: &mut Loss) -> Vec<(f64, f64, usize)> {
        let mut landed = Vec::new();
        let mut chunks = std::mem::take(&mut self.chunks);
        let mut settled = false;
        chunks.retain_mut(|ch| {
            ch.vy += GRAVITY * dt;
            let target = ch.fallen + ch.vy * dt;
            let mut off = ch.fallen.floor() as i32;
            while off < target.floor() as i32 {
                let blocked = ch.stones.iter().any(|&(c, r, _)| r + off + 1 >= self.h as i32 || self.at(c, r + off + 1).is_some());
                if blocked {
                    // Land. A long drop breaks some of it.
                    let broken = ((off as f64 - 3.0) * 0.03).clamp(0.0, 0.45);
                    let (mut sx, mut low) = (0.0, 0);
                    for &(c, r, b) in &ch.stones {
                        let r = r + off;
                        sx += c as f64;
                        low = low.max(r);
                        if self.at(c, r).is_some() || chance(rng, broken) {
                            self.lose(c, r, b, loss);
                        } else {
                            self.cells[r as usize * self.w + c as usize] = Some(b);
                        }
                    }
                    let n = ch.stones.len();
                    landed.push((self.x0 as f64 + sx / n as f64, (self.y0 + low) as f64, n));
                    settled = true;
                    return false;
                }
                off += 1;
            }
            ch.fallen = target;
            true
        });
        // Landings can break pieces apart, which may leave new loose ones.
        chunks.append(&mut self.chunks);
        self.chunks = chunks;
        if settled {
            self.drop_loose(loss);
        }
        landed
    }

    /// Do some building work: put back missing stones next to standing
    /// ones, and take down stones that are not in the plan. Returns the
    /// number of stones placed.
    fn rebuild(&mut self, dt: f64, pace: f64, rng: &mut ThreadRng, loss: &mut Loss) -> usize {
        self.frozen = (self.frozen - dt).max(0.0);
        let missing = 1.0 - self.finished();
        if missing <= 0.0 && self.standing() == self.plan.count {
            self.repair = 0.0;
            return 0;
        }
        // The worse the damage, the faster the work.
        let slow = if self.frozen > 0.0 { 0.15 } else { 1.0 };
        let share = 0.005 + 0.062 * missing.powf(1.4);
        self.repair += share * self.plan.count as f64 * pace * slow * dt;

        let mut placed = 0;
        let mut took_down = false;
        while self.repair >= 1.0 {
            self.repair -= 1.0;
            // Look upward from the ground for places to work.
            let mut spots: Vec<usize> = Vec::with_capacity(12);
            'scan: for r in (0..self.h as i32).rev() {
                for c in 0..self.w as i32 {
                    let i = r as usize * self.w + c as usize;
                    let want = self.plan.cells[i];
                    if want.is_none() || self.cells[i] == want {
                        continue;
                    }
                    let held = self.cells[i].is_some()
                        || r + 1 == self.h as i32
                        || [(c, r + 1), (c - 1, r), (c + 1, r), (c, r - 1)].iter().any(|&(a, b)| self.at(a, b).is_some());
                    if held {
                        spots.push(i);
                        if spots.len() >= 12 {
                            break 'scan;
                        }
                    }
                }
            }
            let extra = (0..self.cells.len()).find(|&i| self.cells[i].is_some() && self.plan.cells[i].is_none());
            match extra {
                // Taken from the top, so nothing is left hanging.
                Some(i) if spots.is_empty() || chance(rng, 0.45) => {
                    self.cells[i] = None;
                    took_down = true;
                }
                _ if !spots.is_empty() => {
                    let i = spots[rng.random_range(0..spots.len())];
                    self.cells[i] = self.plan.cells[i];
                    self.fresh[i] = 1.0;
                    self.soot[i] = 0.0;
                    placed += 1;
                }
                _ => {
                    self.repair = 0.0;
                    break;
                }
            }
        }
        if took_down {
            self.drop_loose(loss);
        }
        placed
    }

    /// Fires eat at the stones and creep upward.
    fn burn(&mut self, dt: f64, rng: &mut ThreadRng, loss: &mut Loss) {
        let mut flames = std::mem::take(&mut self.flames);
        let mut spread = Vec::new();
        let mut gone = false;
        flames.retain_mut(|(i, left)| {
            *left -= dt;
            let Some(b) = self.cells[*i] else { return false };
            self.soot[*i] = 1.0;
            if *left <= 0.0 {
                if chance(rng, 0.4) {
                    self.cells[*i] = None;
                    self.lose((*i % self.w) as i32, (*i / self.w) as i32, b, loss);
                    gone = true;
                }
                return false;
            }
            if *i >= self.w && chance(rng, 0.25 * dt) && self.cells[*i - self.w].is_some() {
                spread.push((*i - self.w, rng.random_range(1.0..3.0)));
            }
            true
        });
        flames.extend(spread);
        flames.truncate(40);
        self.flames = flames;
        if gone {
            self.drop_loose(loss);
        }
    }

    /// Row the weapon would rest on: the highest stone under it.
    fn weapon_floor(&self, x: f64) -> f64 {
        let (c, half) = (x.round() as i32, self.weapon_half());
        (c - half..=c + half).map(|c| self.top(c)).min().unwrap_or(self.h as i32) as f64 - 1.0
    }

    /// Build, hold up and reload the big weapon. Returns true if it fires.
    fn run_weapon(&mut self, dt: f64, edge: f64, pace: f64, rng: &mut ThreadRng) -> bool {
        let mount = self.plan.mount;
        let floor = self.weapon_floor(self.weapon.as_ref().map_or(mount, |k| k.x));
        let half = self.weapon_half();

        let Some(k) = &mut self.weapon else {
            self.weapon_rest -= dt * pace;
            if self.weapon_rest <= 0.0 {
                // The platform has to be there first.
                let row = floor as i32 + 1;
                let c = mount.round() as i32;
                let firm = (c - half..=c + half).filter(|&c| self.at(c, row).is_some()).count() as i32;
                let planned = (0..self.h as i32).find(|&r| self.plan.cells[r as usize * self.w + c.clamp(0, self.w as i32 - 1) as usize].is_some());
                if firm > half && planned.is_some_and(|p| (p - row).abs() <= 2) {
                    self.weapon = Some(Weapon {
                        kind: Engine::Catapult,
                        x: mount,
                        y: floor,
                        vy: 0.0,
                        fell: 0.0,
                        built: 0.0,
                        hp: Weapon::full_hp(Engine::Catapult),
                        reload: 1.5,
                        since_shot: 99.0,
                        shots: 0,
                    });
                }
            }
            return false;
        };

        // It stands on the tower, so it falls when the tower does.
        if floor > k.y {
            k.vy += GRAVITY * dt;
            let step = (k.vy * dt).min(floor - k.y);
            k.y += step;
            k.fell += step;
        } else {
            if k.fell > 5.0 {
                k.hp -= (k.fell - 4.0) * 0.25;
            }
            k.vy = 0.0;
            k.fell = 0.0;
            // Hoisted up as the stones under it are rebuilt.
            k.y -= (k.y - floor).min(8.0 * dt);
        }
        k.x += (mount - k.x).clamp(-4.0 * dt, 4.0 * dt);
        k.since_shot += dt;

        if k.built < 1.0 {
            // The side that is behind works harder on it.
            k.built += dt * pace * (1.0 + 3.0 * (-edge).max(0.0)) / 14.0;
            return false;
        }
        k.reload -= dt * pace;
        if k.reload > 0.0 || k.fell > 0.0 {
            return false;
        }
        k.reload = rng.random_range(6.0..8.5);
        k.since_shot = 0.0;
        k.shots += 1;
        true
    }

    /// Screen centre of the weapon.
    fn weapon_pos(&self) -> Option<(f64, f64)> {
        let k = self.weapon.as_ref()?;
        Some((self.x0 as f64 + k.x + 0.5, self.y0 as f64 + k.y - self.weapon_half() as f64 * 0.6))
    }

    fn change_shape(&mut self, shape: usize, rng: &mut ThreadRng) {
        self.shape = shape;
        self.plan = make_plan(shape, self.w, self.h, self.faces_right, rng);
        self.flags = vec![0.0; self.plan.flags.len()];
    }

    fn run_flags(&mut self, dt: f64) {
        let done = self.finished() > 0.85;
        for i in 0..self.flags.len() {
            let c = self.plan.flags[i];
            let planned = (0..self.h).find(|r| self.plan.cells[r * self.w + c].is_some()).unwrap_or(self.h) as i32;
            if (self.top(c as i32) - planned).abs() > 1 {
                // Its stones are gone, and so is the flag.
                self.flags[i] = 0.0;
            } else if done {
                // Once the tower is mostly repaired, each at its own speed.
                self.flags[i] = (self.flags[i] + dt / (2.5 + 1.5 * i as f64)).min(1.0);
            }
        }
    }
}

// ── Things in the air ───────────────────────────────────────────────

struct Shot {
    ammo: Ammo,
    owner: usize,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    trail: Vec<(f64, f64)>,
    trail_t: f64,
}

/// A stone or splinter on its way to the rubble piles.
struct Grain {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    col: Rgb,
    bounces: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Puff {
    Spark,
    Smoke,
}

struct Particle {
    kind: Puff,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    max: f64,
    size: f64,
    col: Rgb,
}

// ── The mode ────────────────────────────────────────────────────────

pub struct CastleSiegeMode {
    speed: f64,
    dims: (u16, u16),
    ground: i32,
    towers: Vec<Tower>,
    shots: Vec<Shot>,
    grains: Vec<Grain>,
    /// Rubble lying on the ground, per column.
    piles: Vec<Vec<Rgb>>,
    particles: Vec<Particle>,
    /// Lightning strikes: (x, y, seconds left).
    bolts: Vec<(f64, f64, f64)>,
    clouds: Vec<Cloud>,
    shake: f64,
    time: f64,

    phase: f64,
    light: Light,
    scene: Layer,
    scene_age: f64,
    hill_top: i32,

    // User settings (see `params`).
    time_of_day: usize,
    shape: usize,
    pace: f64,
    repair: f64,
    big_weapons: bool,
}

impl CastleSiegeMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            dims: (0, 0),
            ground: 0,
            towers: Vec::new(),
            shots: Vec::new(),
            grains: Vec::new(),
            piles: Vec::new(),
            particles: Vec::new(),
            bolts: Vec::new(),
            clouds: Vec::new(),
            shake: 0.0,
            time: 0.0,
            phase: 0.15,
            light: light_at(0.15, 0.0),
            scene: Layer::new(1, 1),
            scene_age: 99.0,
            hill_top: 0,
            time_of_day: 0,
            shape: 0,
            pace: 1.0,
            repair: 1.0,
            big_weapons: true,
        }
    }

    fn setup(&mut self, width: u16, height: u16) {
        let mut rng = rand::rng();
        let (w, ph) = (width as usize, height as usize * 2);
        self.ground = (ph - (ph / 9).max(3)) as i32;

        // Leave a field between the towers.
        let tw = ((w as f64 * 0.27) as usize).clamp(11, 46).min((w.saturating_sub(4) as f64 * 0.42) as usize).max(5);
        let th = ((self.ground as f64 * 0.66) as usize).clamp(8, (tw * 5 / 2).max(12)).min(self.ground.max(8) as usize - 1);
        let gap = ((w as f64 * 0.03) as i32).max(1);
        self.towers = [(gap, true), (w as i32 - gap - tw as i32, false)]
            .into_iter()
            .map(|(x0, right)| {
                let shape = if self.shape > 0 { self.shape } else { rng.random_range(1..=3) };
                Tower::new(x0, self.ground, tw, th, right, shape, &mut rng)
            })
            .collect();

        self.shots.clear();
        self.grains.clear();
        self.particles.clear();
        self.bolts.clear();
        self.piles = vec![Vec::new(); w];
        self.clouds = pixel::make_clouds(w, self.ground);
        self.scene = Layer::new(w, ph);
        self.scene_age = 99.0;
    }

    /// Sky, hills and field, repainted a few times a second as the light
    /// changes.
    fn paint_scene(&mut self) {
        let (w, h) = (self.scene.w, self.scene.h);
        let ground = self.ground;
        let lt = &self.light;
        paint_day_sky(&mut self.scene, ground, lt, 1.0);
        let g = ground as f64;
        self.hill_top = ground;
        for x in 0..w as i32 {
            let xf = x as f64;
            for (far, height, wave, col) in [(0.55, 0.30, 0.035, (104, 128, 134)), (0.25, 0.17, 0.06, (96, 134, 92))] {
                let rise = g * height * (0.35 + 0.65 * vnoise1(xf * wave + 40.0 * far, 31));
                let top = (g - rise) as i32;
                self.hill_top = self.hill_top.min(top);
                for y in top..ground {
                    let c = scale(col, 1.0 - 0.12 * hash(x, y / 2, 5));
                    self.scene.set(x, y, mix(lt.pal.lit(c), lt.pal.haze, far * 0.8));
                }
            }
            // Trampled earth in the middle, grass by the towers.
            let mid = 1.0 - ((xf / w as f64 - 0.5).abs() * 3.2).min(1.0);
            for y in ground..h as i32 {
                let depth = (y - ground) as f64 / (h as i32 - ground).max(1) as f64;
                let mut c = mix((104, 146, 72), (136, 112, 78), (mid * 1.3 - 0.4 * hash(x / 2, y, 9)).clamp(0.0, 1.0));
                if y == ground {
                    c = mix(c, (170, 196, 110), 0.35 * (1.0 - mid));
                }
                c = scale(c, (1.0 - 0.35 * depth) * (0.92 + 0.16 * hash(x, y, 4)));
                self.scene.set(x, y, lt.pal.lit(c));
            }
        }
    }

    fn puff(&mut self, x: f64, y: f64, n: usize, power: f64, colors: &[Rgb], rng: &mut ThreadRng) {
        for _ in 0..n {
            let a: f64 = rng.random_range(0.0..TAU);
            let v = power * rng.random_range(0.3..1.0);
            let life = rng.random_range(0.3..0.8);
            self.particles.push(Particle {
                kind: Puff::Spark,
                x,
                y,
                vx: a.cos() * v,
                vy: a.sin() * v - power * 0.3,
                life,
                max: life,
                size: 0.0,
                col: colors[rng.random_range(0..colors.len())],
            });
        }
    }

    fn smoke(&mut self, x: f64, y: f64, size: f64, col: Rgb, rng: &mut ThreadRng) {
        let life = rng.random_range(0.8..2.0);
        self.particles.push(Particle {
            kind: Puff::Smoke,
            x: x + rng.random_range(-1.0..1.0),
            y,
            vx: rng.random_range(-1.0..2.5),
            vy: rng.random_range(-6.0..-2.0),
            life,
            max: life,
            size,
            col,
        });
    }

    /// Turn lost stones into rubble in the air.
    fn scatter(&mut self, loss: Loss, push: f64, rng: &mut ThreadRng) {
        for (x, y, col) in loss {
            if self.grains.len() >= MAX_GRAINS {
                self.add_to_pile(x as i32, col);
                continue;
            }
            self.grains.push(Grain {
                x,
                y,
                vx: rng.random_range(-6.0..6.0) + push,
                vy: rng.random_range(-12.0..2.0),
                col,
                bounces: 0,
            });
        }
    }

    /// Lay a stone on the ground, letting it roll off steep piles.
    fn add_to_pile(&mut self, x: i32, col: Rgb) {
        let last = self.piles.len() as i32 - 1;
        if last < 0 {
            return;
        }
        let mut x = x.clamp(0, last);
        for _ in 0..12 {
            let here = self.piles[x as usize].len();
            let next = [x - 1, x + 1]
                .into_iter()
                .filter(|&n| n >= 0 && n <= last)
                .min_by_key(|&n| self.piles[n as usize].len())
                .filter(|&n| self.piles[n as usize].len() + 1 < here);
            match next {
                Some(n) => x = n,
                None => break,
            }
        }
        let pile = &mut self.piles[x as usize];
        if pile.len() < MAX_PILE {
            pile.push(col);
        }
    }

    /// Masons take a stone from the nearest pile on their side.
    fn use_rubble(&mut self, tower: usize) {
        let t = &self.towers[tower];
        let mid = t.x0 + t.w as i32 / 2;
        for d in 0..t.w as i32 + 6 {
            for x in [mid - d, mid + d] {
                if x >= 0 && (x as usize) < self.piles.len() && self.piles[x as usize].pop().is_some() {
                    return;
                }
            }
        }
    }

    fn shoot(&mut self, owner: usize, ammo: Ammo, from: (f64, f64), rng: &mut ThreadRng) {
        let foe = &self.towers[1 - owner];
        // A finished weapon draws a lot of the fire.
        let ready = foe.weapon.as_ref().is_some_and(|k| k.built >= 1.0);
        let weapon = foe.weapon_pos().filter(|_| ready && chance(rng, 0.45));
        let (tx, ty) = weapon.unwrap_or_else(|| {
            let c = rng.random_range(0..foe.w) as i32;
            let top = foe.top(c);
            // Heavy shots go for the foot of a turret, to bring it down.
            let deep = if matches!(ammo, Ammo::Boulder | Ammo::Rock | Ammo::Shell) { 0.35..0.7 } else { 0.0..0.6 };
            let r = top as f64 + (foe.h as i32 - top) as f64 * rng.random_range(deep);
            ((foe.x0 + c) as f64 + 0.5, foe.y0 as f64 + r)
        });
        let volley = if ammo == Ammo::Arrow { 4 } else { 1 };
        for _ in 0..volley {
            let miss = 2.2 * foe.size();
            let (tx, ty) = (tx + rng.random_range(-miss..miss), ty + rng.random_range(-miss..miss));
            let t = ammo.flight() * rng.random_range(0.92..1.08);
            self.shots.push(Shot {
                ammo,
                owner,
                x: from.0,
                y: from.1,
                vx: (tx - from.0) / t,
                vy: (ty - from.1) / t - 0.5 * GRAVITY * t,
                trail: Vec::new(),
                trail_t: 0.0,
            });
        }
    }

    fn explode(&mut self, ammo: Ammo, foe: usize, x: f64, y: f64, dir: f64, rng: &mut ThreadRng) {
        let mut loss = Loss::new();
        let t = &mut self.towers[foe];
        let radius = ammo.radius() * t.size() * 1.12;
        let small = t.size().clamp(0.35, 1.0);
        let mut wreck = None;
        if let Some((wx, wy)) = t.weapon_pos() {
            if (wx - x).hypot(wy - y) < radius + t.weapon_half() as f64 + 0.8 {
                if let Some(k) = &mut t.weapon {
                    // Small towers take small shots.
                    k.hp -= ammo.power() * small;
                    if k.hp <= 0.0 {
                        wreck = Some((wx, wy));
                    }
                }
            }
        }
        t.blast(x - t.x0 as f64, y - t.y0 as f64, radius, ammo, rng, &mut loss);
        self.scatter(loss, dir * radius, rng);
        if let Some((wx, wy)) = wreck {
            self.wreck_weapon(foe, wx, wy, rng);
        }

        let n = (4.0 + radius * 5.0) as usize;
        self.puff(x, y, n, 8.0 + radius * 4.0, ammo.colors(), rng);
        if radius > 1.5 && ammo != Ammo::IceBolt {
            for _ in 0..(radius * 1.5) as usize {
                self.smoke(x, y, 1.0 + radius * 0.35, (120, 112, 108), rng);
            }
        }
        if ammo == Ammo::Lightning {
            self.bolts.push((x, y, 0.35));
        }
        if matches!(ammo, Ammo::Boulder | Ammo::Rock | Ammo::Shell) {
            self.shake = self.shake.max(if ammo == Ammo::Boulder { 0.18 } else { 0.32 });
        }
    }

    fn wreck_weapon(&mut self, tower: usize, x: f64, y: f64, rng: &mut ThreadRng) {
        let t = &mut self.towers[tower];
        let Some(k) = t.weapon.take() else { return };
        t.weapon_rest = rng.random_range(7.0..13.0);
        let half = t.weapon_half();
        let metal = k.kind == Engine::Cannon;
        for _ in 0..half * 5 {
            self.grains.push(Grain {
                x: x + rng.random_range(-half..=half) as f64,
                y: y + rng.random_range(-half..=1) as f64,
                vx: rng.random_range(-14.0..14.0),
                vy: rng.random_range(-20.0..-4.0),
                col: if metal && chance(rng, 0.5) { IRON } else { WOOD },
                bounces: 0,
            });
        }
        self.puff(x, y, 22, 20.0, FIRE, rng);
        for _ in 0..6 {
            self.smoke(x, y, 2.0, (90, 84, 82), rng);
        }
    }

    fn move_shots(&mut self, dt: f64, w: f64, rng: &mut ThreadRng) {
        let mut hits = Vec::new();
        let ground = self.ground as f64;
        let towers = &self.towers;
        self.shots.retain_mut(|s| {
            s.trail_t += dt;
            if s.trail_t > 0.03 {
                s.trail_t = 0.0;
                s.trail.insert(0, (s.x, s.y));
                s.trail.truncate(if s.ammo == Ammo::Arrow { 0 } else { 9 });
            }
            // Move at most one pixel at a time, so nothing is skipped.
            let foe = &towers[1 - s.owner];
            let steps = (s.vx.hypot(s.vy) * dt).ceil().max(1.0) as i32;
            let sub = dt / steps as f64;
            for _ in 0..steps {
                s.vy += GRAVITY * sub;
                s.x += s.vx * sub;
                s.y += s.vy * sub;
                let (c, r) = (s.x.floor() as i32 - foe.x0, s.y.floor() as i32 - foe.y0);
                let on_weapon = foe.weapon_pos().is_some_and(|(wx, wy)| {
                    let half = foe.weapon_half() as f64;
                    (s.x - wx).abs() < half + 0.5 && (s.y - wy).abs() < half * 0.8
                });
                if on_weapon || foe.at(c, r).is_some() {
                    // Heavy shots dig in before they burst.
                    let dig = match s.ammo {
                        Ammo::Boulder => 2.5,
                        Ammo::Rock | Ammo::Shell => 4.0,
                        _ => 0.0,
                    } * foe.size() / s.vx.hypot(s.vy).max(1.0);
                    hits.push((s.ammo, Some(1 - s.owner), s.x + s.vx * dig, s.y + s.vy * dig, s.vx.signum()));
                    return false;
                }
                if s.y >= ground {
                    hits.push((s.ammo, None, s.x, ground - 1.0, 0.0));
                    return false;
                }
            }
            s.x > -20.0 && s.x < w + 20.0
        });
        for (ammo, foe, x, y, dir) in hits {
            match foe {
                Some(f) => self.explode(ammo, f, x, y, dir, rng),
                None => {
                    let n = if ammo == Ammo::Arrow { 2 } else { 10 };
                    self.puff(x, y, n, 9.0, &[(150, 126, 92), (112, 92, 68)], rng);
                }
            }
        }
    }

    fn move_grains(&mut self, dt: f64) {
        let ground = self.ground as f64;
        let mut resting = Vec::new();
        let (towers, piles) = (&self.towers, &self.piles);
        self.grains.retain_mut(|g| {
            g.vy += GRAVITY * dt;
            g.x += g.vx * dt;
            g.y += g.vy * dt;
            let x = g.x.floor() as i32;
            if x < 0 || x >= piles.len() as i32 {
                return false;
            }
            if g.vy > 0.0 {
                for t in towers {
                    let (c, r) = (x - t.x0, g.y.floor() as i32 - t.y0);
                    if t.at(c, r).is_some() {
                        // Bounce off the wall top and roll outward.
                        g.y = (t.y0 + r) as f64 - 0.1;
                        g.vy *= -0.3;
                        let out = if c * 2 >= t.w as i32 { 1.0 } else { -1.0 };
                        g.vx = g.vx * 0.6 + out * 7.0;
                        g.bounces += 1;
                        // Stuck in a corner: the masons pick it up.
                        return g.bounces < 14;
                    }
                }
            }
            if g.y >= ground - piles[x as usize].len() as f64 {
                resting.push((x, g.col));
                return false;
            }
            true
        });
        for (x, col) in resting {
            self.add_to_pile(x, col);
        }
    }
}

impl Mode for CastleSiegeMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if width < 14 || height < 7 {
            return;
        }
        if self.dims != (width, height) {
            self.dims = (width, height);
            self.setup(width, height);
        }
        let dt = (dt * self.speed).min(0.1);
        let mut rng = rand::rng();
        let w = width as f64;
        self.time += dt;
        self.shake = (self.shake - dt).max(0.0);

        self.phase = (self.phase + dt / DAY_SECS).fract();
        self.scene_age += dt;
        if self.scene_age > 0.25 {
            self.scene_age = 0.0;
            self.light = light_at(cycle_phase(self.time_of_day, self.phase), 0.0);
            self.paint_scene();
        }
        pixel::drift_clouds(&mut self.clouds, dt, 3.0, width as usize, self.ground);

        let strength = [self.towers[0].strength(), self.towers[1].strength()];
        for i in 0..2 {
            let edge = strength[i] - strength[1 - i];
            let mut loss = Loss::new();
            let t = &mut self.towers[i];

            for v in t.fresh.iter_mut() {
                *v = (*v - dt * 2.0).max(0.0);
            }
            for v in t.soot.iter_mut() {
                *v = (*v - dt * 0.06).max(0.0);
            }

            t.next_shape -= dt;
            if t.next_shape <= 0.0 {
                t.next_shape = rng.random_range(50.0..85.0);
                if self.shape == 0 {
                    let shape = (t.shape - 1 + rng.random_range(1..=2)) % 3 + 1;
                    t.change_shape(shape, &mut rng);
                }
            }

            let landings = t.fall(dt, &mut rng, &mut loss);
            t.burn(dt, &mut rng, &mut loss);
            let placed = t.rebuild(dt, self.repair, &mut rng, &mut loss);
            t.run_flags(dt);

            // Ordinary shots leave from the top of the tower.
            t.reload -= dt * self.pace;
            let mut fire = None;
            if t.reload <= 0.0 {
                let ammo = Ammo::pick(edge, &mut rng);
                t.reload = ammo.reload() * rng.random_range(0.85..1.2);
                let c = rng.random_range(t.w / 4..=(t.w * 3 / 4).min(t.w - 1)) as i32;
                fire = Some((ammo, ((t.x0 + c) as f64 + 0.5, (t.y0 + t.top(c)) as f64 - 1.5)));
            }

            let mut big = None;
            let mut wreck = None;
            if self.big_weapons {
                if t.run_weapon(dt, edge, self.pace, &mut rng) {
                    let (x, y) = (t.x0 as f64, t.y0 as f64);
                    if let Some(k) = &mut t.weapon {
                        let dir = if t.faces_right { 1.0 } else { -1.0 };
                        let half = if t.w >= 24 { 4.0 } else { 2.0 };
                        let ammo = if k.kind == Engine::Cannon { Ammo::Shell } else { Ammo::Rock };
                        big = Some((ammo, (x + k.x + 0.5 + dir * half * 0.8, y + k.y - half * 1.5)));
                        // A catapult that survives becomes a cannon.
                        if k.kind == Engine::Catapult && k.shots >= 3 {
                            k.kind = Engine::Cannon;
                            k.built = 0.35;
                            k.hp = Weapon::full_hp(Engine::Cannon);
                            k.shots = 0;
                        }
                    }
                }
                if t.weapon.as_ref().is_some_and(|k| k.hp <= 0.0) {
                    wreck = t.weapon_pos();
                }
            } else {
                t.weapon = None;
                t.weapon_rest = 3.0;
            }

            let flames: Vec<(f64, f64)> =
                t.flames.iter().map(|&(c, _)| ((t.x0 + (c % t.w) as i32) as f64, (t.y0 + (c / t.w) as i32) as f64)).collect();
            let hurt = t.weapon.as_ref().is_some_and(|k| k.built >= 1.0 && k.hp < Weapon::full_hp(k.kind) * 0.55);
            let hurt_at = t.weapon_pos().filter(|_| hurt);

            self.scatter(loss, 0.0, &mut rng);
            for (x, y, n) in landings {
                for _ in 0..(n / 12).clamp(2, 10) {
                    let spread = (n as f64).sqrt() * 0.6;
                    self.smoke(x + rng.random_range(-spread..=spread), y, 1.6, (164, 150, 134), &mut rng);
                }
                if n > 60 {
                    self.shake = self.shake.max(0.2);
                }
            }
            for _ in 0..placed {
                self.use_rubble(i);
            }
            if let Some((ammo, from)) = fire {
                self.shoot(i, ammo, from, &mut rng);
            }
            if let Some((ammo, from)) = big {
                self.shoot(i, ammo, from, &mut rng);
                if ammo == Ammo::Shell {
                    self.puff(from.0, from.1, 12, 16.0, FIRE, &mut rng);
                    for _ in 0..5 {
                        self.smoke(from.0, from.1, 1.8, (200, 198, 194), &mut rng);
                    }
                }
            }
            if let Some((x, y)) = wreck {
                self.wreck_weapon(i, x, y, &mut rng);
            }
            for (x, y) in flames {
                if chance(&mut rng, 1.5 * dt) {
                    self.smoke(x, y - 1.0, 1.0, (74, 68, 68), &mut rng);
                }
            }
            if let Some((x, y)) = hurt_at {
                if chance(&mut rng, 5.0 * dt) {
                    self.smoke(x, y, 1.0, (60, 56, 58), &mut rng);
                }
            }
        }

        self.move_shots(dt, w, &mut rng);
        self.move_grains(dt);

        // Rubble nobody uses sinks into the field.
        if chance(&mut rng, 2.0 * dt) {
            let x = rng.random_range(0..self.piles.len());
            self.piles[x].pop();
        }

        for p in &mut self.particles {
            if p.kind == Puff::Spark {
                p.vy += GRAVITY * 0.6 * dt;
            } else {
                p.vx += (2.5 - p.vx) * dt;
                p.vy *= 1.0 - 0.8 * dt;
                p.size += 1.2 * dt;
            }
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.life -= dt;
        }
        self.particles.retain(|p| p.life > 0.0);
        if self.particles.len() > 400 {
            let drop = self.particles.len() - 400;
            self.particles.drain(..drop);
        }
        for b in &mut self.bolts {
            b.2 -= dt;
        }
        self.bolts.retain(|b| b.2 > 0.0);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        if self.dims != (width, height) || self.towers.len() < 2 {
            return blank(width as usize, height as usize);
        }
        let mut c = Canvas::from_layer(&self.scene);
        let lt = &self.light;
        paint_night_stars(&mut c, self.hill_top - 1, self.time, lt.night);
        pixel::paint_clouds(&mut c, &self.clouds, self.hill_top, &lt.pal);

        // Big hits jolt the towers by a pixel.
        let jolt = if self.shake > 0.0 { ((self.time * 45.0).sin() * 1.4).round() as i32 } else { 0 };

        for (x, pile) in self.piles.iter().enumerate() {
            for (i, &col) in pile.iter().enumerate() {
                let shade = 0.75 + 0.3 * hash(x as i32, i as i32, 3);
                c.set(x as i32, self.ground - 1 - i as i32, lt.pal.lit(scale(col, shade)));
            }
        }
        for t in &self.towers {
            self.draw_tower(&mut c, t, jolt);
        }
        for g in &self.grains {
            c.put(g.x.floor(), g.y.floor(), lt.pal.lit(g.col), 1.0);
        }
        for s in &self.shots {
            self.draw_shot(&mut c, s);
        }
        for p in &self.particles {
            let f = (p.life / p.max).clamp(0.0, 1.0);
            match p.kind {
                Puff::Spark => c.put(p.x, p.y, p.col, f.sqrt()),
                Puff::Smoke => c.disk(p.x, p.y, p.size, lt.pal.lit(p.col), 0.5 * f),
            }
        }
        for &(x, y, left) in &self.bolts {
            // A jagged line down from the clouds.
            let a = (left / 0.35).clamp(0.0, 1.0);
            let end = y as i32;
            for yy in 0..=end {
                let near = ((end - yy) as f64 / 8.0).min(1.0);
                let xx = x + near * 7.0 * (vnoise1(yy as f64 * 0.22, x as u32) - 0.5);
                c.put(xx, yy as f64, (255, 246, 255), a);
                for dx in [-1.0, 1.0] {
                    c.put(xx + dx, yy as f64, (190, 130, 255), a * 0.5);
                }
            }
        }
        c.to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("time", "Time of day", CYCLE_TIMES, self.time_of_day),
            Param::choice("shape", "Tower shape", SHAPES, self.shape),
            Param::slider("pace", "Battle pace", 0.3, 2.5, 0.1, self.pace),
            Param::slider("repair", "Repair speed", 0.4, 2.5, 0.1, self.repair),
            Param::toggle("weapons", "Catapults and cannons", self.big_weapons),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "time" => {
                self.time_of_day = (value.max(0.0) as usize).min(CYCLE_TIMES.len() - 1);
                self.scene_age = 99.0;
            }
            "shape" => {
                self.shape = (value.max(0.0) as usize).min(SHAPES.len() - 1);
                if self.shape > 0 {
                    // The towers rebuild themselves into it.
                    let mut rng = rand::rng();
                    for t in &mut self.towers {
                        if t.shape != self.shape {
                            t.change_shape(self.shape, &mut rng);
                        }
                    }
                }
            }
            "pace" => self.pace = value.clamp(0.3, 2.5),
            "repair" => self.repair = value.clamp(0.4, 2.5),
            "weapons" => self.big_weapons = value >= 0.5,
            _ => {}
        }
    }
}

// ── Drawing ─────────────────────────────────────────────────────────

impl CastleSiegeMode {
    fn stone_color(&self, t: &Tower, b: Block, c: i32, r: i32) -> Rgb {
        let mut col = t.base_color(b);
        match b {
            Block::Stone | Block::Trim => {
                // Bricks: each a slightly different shade, thin mortar lines.
                let course = r.div_euclid(3);
                let brick = (c + (course % 2) * 3).div_euclid(5);
                col = scale(col, 0.90 + 0.16 * hash(brick, course, t.banner.0 as u32));
                if b == Block::Stone && r.rem_euclid(3) == 2 {
                    col = scale(col, 0.90);
                }
            }
            Block::Roof => col = scale(col, if r % 2 == 0 { 1.0 } else { 0.86 }),
            Block::Door => col = scale(col, if c % 2 == 0 { 1.0 } else { 0.82 }),
            Block::Window => {
                if self.light.night > 0.3 && hash(c, r / 3, t.stone.0 as u32) > 0.3 {
                    return mix(col, (255, 206, 110), 0.95 * self.light.night);
                }
            }
        }
        // Round the walls: light from the left, shade on the right edge.
        if b != Block::Window {
            if t.at(c - 1, r).is_none() {
                col = scale(col, 1.14);
            } else if t.at(c + 1, r).is_none() {
                col = scale(col, 0.72);
            } else if t.at(c + 2, r).is_none() {
                col = scale(col, 0.86);
            }
        }
        self.light.pal.lit(col)
    }

    fn draw_tower(&self, c: &mut Canvas, t: &Tower, jolt: i32) {
        let (x0, y0) = (t.x0 + jolt, t.y0);
        for r in 0..t.h as i32 {
            for col in 0..t.w as i32 {
                let Some(b) = t.at(col, r) else { continue };
                let i = r as usize * t.w + col as usize;
                let mut px = self.stone_color(t, b, col, r);
                px = mix(px, (28, 24, 24), t.soot[i] * 0.55);
                px = mix(px, (255, 244, 214), t.fresh[i] * 0.45);
                if t.frozen > 0.0 {
                    px = mix(px, (170, 224, 255), 0.35 * (t.frozen / 2.5) * hash(col, r, 21));
                }
                c.set(x0 + col, y0 + r, px);
            }
        }
        for ch in &t.chunks {
            let off = ch.fallen.floor() as i32;
            for &(col, r, b) in &ch.stones {
                c.set(x0 + col, y0 + r + off, self.stone_color(t, b, col, r));
            }
        }
        for (i, &up) in t.flags.iter().enumerate() {
            if up > 0.0 {
                self.draw_flag(c, t, t.plan.flags[i] as i32, up, x0);
            }
        }
        if let Some(k) = &t.weapon {
            self.draw_weapon(c, t, k, jolt);
        }
        for &(i, _) in &t.flames {
            let (x, y) = (x0 + (i % t.w) as i32, y0 + (i / t.w) as i32);
            let beat = hash(x, y, (self.time * 9.0) as u32);
            c.disk(x as f64, y as f64, 3.0, FIRE[1], 0.10 + 0.10 * self.light.night);
            c.set(x, y, FIRE[1]);
            c.blend(x, y - 1, if beat > 0.5 { FIRE[0] } else { FIRE[1] }, 0.9);
            if beat > 0.35 {
                c.blend(x, y - 2, FIRE[2], 0.8);
            }
        }
    }

    fn draw_flag(&self, c: &mut Canvas, t: &Tower, col: i32, up: f64, x0: i32) {
        let big = t.w >= 24;
        let (pole, len, tall) = if big { (8, 6, 3) } else { (5, 3, 2) };
        let foot = t.y0 + t.top(col) - 1;
        for i in 0..pole {
            c.set(x0 + col, foot - i, self.light.pal.lit((112, 88, 64)));
        }
        let top = foot - ((pole - tall) as f64 * up) as i32 - (tall - 1);
        for dx in 1..=len {
            let wave = ((self.time * 6.0 - dx as f64 * 0.9).sin() * 0.8 * dx as f64 / len as f64).round() as i32;
            for dy in 0..tall {
                // A notch cut into the loose end.
                if dx == len && big && dy == tall / 2 {
                    continue;
                }
                let shade = 0.9 + 0.2 * (self.time * 6.0 - dx as f64 * 0.9).cos();
                c.set(x0 + col + dx, top + dy + wave, self.light.pal.lit(scale(t.banner, shade)));
            }
        }
    }

    fn draw_weapon(&self, c: &mut Canvas, t: &Tower, k: &Weapon, jolt: i32) {
        let k_size = t.weapon_half() as f64 / 4.0;
        let dir = if t.faces_right { 1.0 } else { -1.0 };
        let (cx, cy) = ((t.x0 + jolt) as f64 + k.x, t.y0 as f64 + k.y);
        let lit = |col: Rgb| self.light.pal.lit(col);
        // Built from the bottom up.
        let height = 9.0 * k_size;
        let show = cy - height * k.built;
        let mut dot = |x: f64, y: f64, col: Rgb| {
            if y.round() >= show {
                c.put(x, y, lit(col), 1.0);
            }
        };
        let mut line = |x0: f64, y0: f64, x1: f64, y1: f64, thick: i32, col: Rgb| {
            let n = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0);
            for i in 0..=n as i32 {
                let f = i as f64 / n;
                for d in 0..thick {
                    dot(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f - d as f64, col);
                }
            }
        };
        let s = k_size;
        match k.kind {
            Engine::Catapult => {
                // Frame and wheels.
                line(cx - 4.0 * s, cy - s, cx + 4.0 * s, cy - s, 1, WOOD);
                for side in [-3.0, 3.0] {
                    line(cx + side * s - 0.5 * s, cy, cx + side * s + 0.5 * s, cy, 1, DARK_WOOD);
                }
                line(cx + dir * 1.5 * s, cy - s, cx + dir * 0.5 * s, cy - 5.0 * s, 1, DARK_WOOD);
                // The arm lies back, whips forward, then is wound down.
                let swing = if k.since_shot < 0.2 {
                    k.since_shot / 0.2
                } else {
                    1.0 - smoothstep(0.6, 3.5, k.since_shot)
                };
                let a = PI * (0.86 - 0.52 * swing);
                let (hx, hy) = (cx, cy - 2.0 * s);
                let (tx, ty) = (hx + dir * a.cos() * 6.5 * s, hy - a.sin() * 6.5 * s);
                line(hx, hy, tx, ty, 1, (186, 136, 84));
                if k.since_shot > 3.5 && k.built >= 1.0 {
                    line(tx, ty - 1.0, tx + dir * s, ty - 1.0, if s > 0.7 { 2 } else { 1 }, (120, 112, 104));
                }
            }
            Engine::Cannon => {
                let kick = 1.8 * s * (1.0 - smoothstep(0.0, 0.7, k.since_shot));
                let bx = cx - dir * kick;
                line(bx - 3.0 * s, cy - s, bx + 2.5 * s, cy - s, if s > 0.7 { 2 } else { 1 }, WOOD);
                for side in [-2.0, 2.0] {
                    line(bx + side * s - s, cy, bx + side * s + s, cy, 1, DARK_WOOD);
                }
                let thick = if s > 0.7 { 3 } else { 1 };
                line(bx - dir * 3.0 * s, cy - 3.0 * s, bx + dir * 5.0 * s, cy - 6.0 * s, thick, IRON);
                line(bx - dir * 2.0 * s, cy - 3.0 * s - thick as f64 + 1.0, bx + dir * 5.0 * s, cy - 6.0 * s - thick as f64 + 1.0, 1, (124, 130, 146));
                line(bx + dir * 5.0 * s, cy - 6.0 * s, bx + dir * 5.0 * s, cy - 6.0 * s, thick, (196, 160, 80));
            }
        }
    }

    fn draw_shot(&self, c: &mut Canvas, s: &Shot) {
        let size = self.towers[0].size();
        let cols = s.ammo.colors();
        if s.ammo == Ammo::Arrow {
            let v = s.vx.hypot(s.vy).max(1.0);
            for i in 0..4 {
                let d = i as f64;
                let col = if i == 0 { (222, 226, 232) } else { cols[0] };
                c.put(s.x - s.vx / v * d, s.y - s.vy / v * d, self.light.pal.lit(col), 1.0 - 0.15 * d);
            }
            return;
        }
        for (i, &(x, y)) in s.trail.iter().enumerate() {
            let f = 1.0 - (i + 1) as f64 / 10.0;
            let col = if s.ammo.bright() { cols[(i / 3).min(cols.len() - 1)] } else { self.light.pal.lit((150, 144, 136)) };
            c.put(x, y, col, f * if s.ammo.bright() { 0.8 } else { 0.35 });
        }
        let r = match s.ammo {
            Ammo::Rock => 2.2,
            Ammo::Boulder | Ammo::Shell => 1.7,
            Ammo::Firebomb => 1.4,
            _ => 1.0,
        } * size.max(0.6);
        if s.ammo.bright() {
            c.disk(s.x, s.y, r + 2.5, cols[1], 0.18 + 0.12 * self.light.night);
            c.disk(s.x, s.y, r, cols[0], 1.0);
        } else {
            c.disk(s.x, s.y, r, self.light.pal.lit(cols[0]), 1.0);
            c.put(s.x - 0.6, s.y - 0.6, self.light.pal.lit(scale(cols[0], 1.3)), 0.8);
        }
    }
}
