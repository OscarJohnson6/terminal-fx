// ===== src/town.rs =====
//
// THE TOWN IN CASTLE VILLAGE: where everything stands and how it looks
//
// Seen from above at an angle: a place's `y` is how near it is, and things
// rise straight up from it. Everything is placed in town units. One unit is
// one pixel in the view of the whole town and several in the close-up, so
// the same code paints both; the close-up just has room for more detail.
//
//   Town     the layout: walls, streets, houses, stalls, fields, trees
//   Streets  the corners and doors people walk between
//   Pen      paints shapes given in town units at any zoom
//   Pic      a painted building or tree, ready to be stamped every frame
//
// Who lives here and what they do is in `modes/castle_village.rs`.

use crate::pixel::{hash, mix, scale, smoothstep, vnoise1, vnoise2, Layer, Rgb};
use rand::rngs::ThreadRng;
use rand::seq::SliceRandom;
use rand::RngExt;

/// Special colours, swapped for the real thing on every frame.
pub const SKY: Rgb = (1, 2, 3);
pub const WATER: Rgb = (3, 2, 1);
pub const WINDOW: Rgb = (46, 58, 78);
pub const WINDOW_LIT: Rgb = (47, 58, 78);

pub const SPRING: usize = 0;
pub const AUTUMN: usize = 2;
pub const WINTER: usize = 3;

const SNOW: Rgb = (232, 238, 248);
const STONE: Rgb = (164, 160, 156);
const BEAM: Rgb = (94, 64, 44);
/// From one street to the next.
const ROW: f64 = 11.0;

const WALLS: [Rgb; 5] = [(232, 216, 184), (222, 200, 164), (238, 228, 206), (212, 190, 160), (226, 206, 178)];
const ROOFS: [Rgb; 6] = [(178, 74, 54), (196, 98, 60), (150, 62, 58), (92, 104, 138), (164, 112, 66), (204, 164, 92)];

// ── Streets ─────────────────────────────────────────────────────────

#[derive(Default)]
pub struct Streets {
    pub at: Vec<(f64, f64)>,
    links: Vec<Vec<usize>>,
    /// Two ends and half the width, for painting them.
    pub roads: Vec<(usize, usize, f64)>,
}

impl Streets {
    fn add(&mut self, x: f64, y: f64) -> usize {
        if let Some(i) = self.at.iter().position(|p| (p.0 - x).abs() < 0.1 && (p.1 - y).abs() < 0.1) {
            return i;
        }
        self.at.push((x, y));
        self.links.push(Vec::new());
        self.at.len() - 1
    }

    fn link(&mut self, a: usize, b: usize, half: f64) {
        if a != b && !self.links[a].contains(&b) {
            self.links[a].push(b);
            self.links[b].push(a);
            self.roads.push((a, b, half));
        }
    }

    /// A road through all these places, left to right.
    fn road(&mut self, xs: &mut [f64], y: f64, half: f64) {
        xs.sort_by(f64::total_cmp);
        let ids: Vec<usize> = xs.iter().map(|&x| self.add(x, y)).collect();
        for p in ids.windows(2) {
            self.link(p[0], p[1], half);
        }
    }

    pub fn nearest(&self, x: f64, y: f64) -> usize {
        let far = |p: &(f64, f64)| (p.0 - x).powi(2) + (p.1 - y).powi(2);
        (0..self.at.len()).min_by(|&a, &b| far(&self.at[a]).total_cmp(&far(&self.at[b]))).unwrap_or(0)
    }

    /// The shortest way from a point to a corner, as places to walk
    /// through in order.
    pub fn way(&self, x: f64, y: f64, to: usize) -> Vec<(f64, f64)> {
        let from = self.nearest(x, y);
        let far = |a: usize, b: usize| (self.at[a].0 - self.at[b].0).hypot(self.at[a].1 - self.at[b].1);
        let n = self.at.len();
        let (mut cost, mut prev, mut done) = (vec![f64::MAX; n], vec![usize::MAX; n], vec![false; n]);
        // Worked out from the far end, so following `prev` gives the way.
        cost[to] = 0.0;
        while let Some(i) = (0..n).filter(|&i| !done[i] && cost[i] < f64::MAX).min_by(|&a, &b| cost[a].total_cmp(&cost[b])) {
            if i == from {
                break;
            }
            done[i] = true;
            for &j in &self.links[i] {
                let c = cost[i] + far(i, j);
                if c < cost[j] {
                    cost[j] = c;
                    prev[j] = i;
                }
            }
        }
        let mut way = vec![self.at[from]];
        let mut i = from;
        while i != to && prev[i] != usize::MAX {
            i = prev[i];
            way.push(self.at[i]);
        }
        // Do not step back to the first corner when already past it.
        if way.len() > 1 {
            let (a, b) = (way[0], way[1]);
            if (b.0 - x).hypot(b.1 - y) < (b.0 - a.0).hypot(b.1 - a.1) {
                way.remove(0);
            }
        }
        way
    }
}

// ── The layout ──────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Home,
    Church,
    Tavern,
    Bakery,
    Smithy,
    Mill,
}

pub struct House {
    pub kind: Kind,
    /// Left end and the bottom of the front wall.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    wall: f64,
    roof: f64,
    /// The roof ridge runs away from us, so the front is pointed.
    pointed: bool,
    timber: bool,
    paint: Rgb,
    tiles: Rgb,
    seed: i32,
    /// Its door in `Streets`.
    pub door: usize,
}

impl House {
    pub fn door_x(&self) -> f64 {
        self.x + (self.w / 2.0).floor() + if self.pointed { 0.0 } else { (self.seed % 3 - 1) as f64 }
    }

    fn chimney_x(&self) -> f64 {
        self.x + if self.seed % 2 == 0 { 1.2 } else { self.w - 2.6 }
    }

    /// Where its smoke comes out.
    pub fn chimney(&self) -> (f64, f64) {
        (self.chimney_x() + 0.7, self.y - self.wall - self.roof - 1.6)
    }
}

pub struct Field {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    /// Sheep graze here instead of crops growing.
    pub pasture: bool,
}

pub struct Tree {
    x: f64,
    y: f64,
    size: f64,
    seed: i32,
}

pub struct Town {
    pub w: f64,
    pub h: f64,
    /// Where the sky ends.
    pub horizon: f64,
    /// The y of each street, back to front.
    pub rows: Vec<f64>,
    /// The main street, from the castle to the south.
    pub main: f64,
    pub left: f64,
    pub right: f64,
    /// Half the width of the market square.
    pub square: f64,
    /// Bottom of the front wall, middle of the river, top of the farms.
    pub wall: f64,
    pub river: f64,
    pub farms: f64,
    pub castle: f64,
    pub houses: Vec<House>,
    pub stalls: Vec<(f64, f64)>,
    pub well: (f64, f64),
    pub trees: Vec<Tree>,
    pub fields: Vec<Field>,
    pub streets: Streets,
    pub castle_gate: usize,
    pub south: usize,
    seed: i32,
}

impl Town {
    pub fn new(w: f64, h: f64, rng: &mut ThreadRng) -> Self {
        let low = (h * 0.375).clamp(17.0, 34.0);
        let n = ((h - low) * 0.40 / ROW).round().clamp(1.0, 3.0);
        let first = (h - low - n * ROW).round();
        let rows: Vec<f64> = (0..=n as usize).map(|i| first + i as f64 * ROW).collect();
        let last = rows[rows.len() - 1];
        // A narrow town has no room for much.
        let narrow = w < 74.0;
        let main = (w * if narrow { 0.5 } else { rng.random_range(0.45..0.55) }).round();
        let (left, right) = ((w * 0.075).max(3.0).round(), (w - (w * 0.075).max(3.0)).round());
        let square = (w * 0.15).clamp(5.0, 24.0).round();
        let castle = ((first - 4.0) / 31.0).min(w * 0.34 / 44.0).clamp(0.45, 1.7);
        let wall = last + 7.0;
        let mut t = Town {
            w,
            h,
            horizon: (first * 0.40).round(),
            main,
            left,
            right,
            square,
            wall,
            river: wall + 6.0,
            farms: wall + 11.0,
            castle,
            houses: Vec::new(),
            stalls: Vec::new(),
            well: (main - (square * 0.42).round(), last - 3.0),
            trees: Vec::new(),
            fields: Vec::new(),
            streets: Streets::default(),
            castle_gate: 0,
            south: 0,
            seed: rng.random_range(0..9999),
            rows,
        };

        // Lanes run up and down between the streets.
        let (least, gap) = if narrow { (5.0, 1.0) } else { (7.0, 1.8) };
        let mut lanes = vec![main - square - 1.5, main + square + 1.5];
        if !narrow {
            lanes.extend([left + 3.0, right - 3.0]);
            for (a, b) in [(2, 0), (1, 3)] {
                if lanes[b] - lanes[a] > 34.0 {
                    lanes.push(((lanes[a] + lanes[b]) / 2.0 + rng.random_range(-3.0..3.0)).round());
                }
            }
        }
        lanes.sort_by(f64::total_cmp);

        let hill = 23.5 * castle;
        for (r, &y) in t.rows.iter().enumerate() {
            let mut edges = lanes.clone();
            if r == 0 {
                edges = vec![left + 1.0, main - hill, main + hill, right - 1.0];
            }
            if r > 0 && narrow {
                edges.insert(0, left - 0.2);
                edges.push(right + 0.2);
            }
            for p in edges.windows(2) {
                if p[0] < main && p[1] > main {
                    continue;
                }
                let end = p[1] - gap;
                let mut x = p[0] + gap;
                while end - x >= least {
                    if end - x > 22.0 && rng.random_range(0.0..1.0) < 0.16 {
                        t.trees.push(Tree { x: x + 2.0, y: y - 2.5, size: 2.2, seed: rng.random_range(0..999) });
                        x += 5.0;
                        continue;
                    }
                    let mut wide: f64 = rng.random_range(8..=12) as f64;
                    if end - x - wide < 8.0 {
                        wide = if end - x > 15.5 { ((end - x) / 2.0).floor() } else { (end - x).min(13.0).floor() };
                    }
                    let pointed = rng.random_range(0.0..1.0) < 0.4;
                    t.houses.push(House {
                        kind: Kind::Home,
                        x: x.round(),
                        y: y - 1.8,
                        w: wide,
                        wall: 4.0,
                        roof: rng.random_range(3..=4) as f64 + if pointed { 1.0 } else { 0.0 },
                        pointed,
                        timber: rng.random_range(0.0..1.0) < 0.6,
                        paint: WALLS[rng.random_range(0..WALLS.len())],
                        tiles: ROOFS[rng.random_range(0..ROOFS.len())],
                        seed: rng.random_range(0..999),
                        door: 0,
                    });
                    x += wide + rng.random_range(0..=2) as f64;
                }
            }
        }
        t.name_shops(rng);

        // The square: stalls in rows, with the middle kept clear.
        for (r, &y) in t.rows.iter().enumerate().skip(1) {
            for side in [-1.0, 1.0] {
                let mut x = 7.0;
                while x + 3.0 <= square {
                    let spot = (main + side * x, y - 3.0);
                    if r < t.rows.len() - 1 || t.rows.len() == 2 && side > 0.0 {
                        t.stalls.push(spot);
                    }
                    x += 8.0;
                }
            }
        }
        if t.rows.len() > 2 && square > 15.0 {
            t.stalls.push((main + 14.0, last - 3.0));
        }

        // Streets.
        let s = &mut t.streets;
        for (r, &y) in t.rows.iter().enumerate() {
            let mut xs = lanes.clone();
            xs.push(main);
            xs.extend(t.houses.iter().filter(|h| h.y == y - 1.8).map(|h| h.door_x() + 0.5));
            s.road(&mut xs, y, 1.7);
            if r > 0 {
                for &x in &lanes {
                    let (a, b) = (s.add(x, t.rows[r - 1]), s.add(x, y));
                    s.link(a, b, 1.3);
                }
                let (a, b) = (s.add(main, t.rows[r - 1]), s.add(main, y));
                s.link(a, b, 2.6);
            }
        }
        t.castle_gate = s.add(main, first - 3.0);
        let top = s.add(main, first);
        s.link(t.castle_gate, top, 2.4);
        let farm_road = t.farms + 1.5;
        let mut from = s.add(main, last);
        for y in [wall + 1.0, t.river, farm_road, h + 9.0] {
            let to = s.add(main, y);
            s.link(from, to, 2.4);
            from = to;
        }
        t.south = from;

        // Farms, with the mill by the river.
        let mill = House {
            kind: Kind::Mill,
            x: (w * 0.17).max(5.0).round(),
            y: t.farms,
            w: 8.0,
            wall: 4.0,
            roof: 4.0,
            pointed: true,
            timber: true,
            paint: WALLS[2],
            tiles: ROOFS[4],
            seed: 8,
            door: 0,
        };
        let mut xs = vec![main, mill.door_x() + 0.5];
        if mill.x + mill.w < main - 5.0 {
            t.houses.push(mill);
        }
        let (y0, y1) = (farm_road + 2.0, h + 1.0);
        for (a, b, dir) in [(1.0, main - 4.0, -1.0), (main + 4.0, w - 1.0, 1.0)] {
            let parts = ((b - a) / 26.0).round().max(1.0);
            for i in 0..parts as usize {
                let x0 = a + (b - a) * i as f64 / parts + 0.8;
                let x1 = a + (b - a) * (i + 1) as f64 / parts - 0.8;
                t.fields.push(Field { x0, x1, y0, y1, pasture: dir > 0.0 && i + 1 == parts as usize && parts > 1.0 });
                xs.push((x0 + x1) / 2.0);
            }
        }
        s.road(&mut xs, farm_road, 1.3);
        for h in &mut t.houses {
            let y = if h.kind == Kind::Mill { farm_road } else { h.y + 1.8 };
            h.door = s.nearest(h.door_x() + 0.5, y);
        }

        // Trees outside the walls.
        for _ in 0..(w * 0.35) as usize {
            let x = if rng.random_range(0..2) == 0 { rng.random_range(-1.0..left - 1.5) } else { rng.random_range(right + 2.5..w + 1.5) };
            let y = rng.random_range(first - 9.0..t.river - 4.0);
            t.trees.push(Tree { x, y, size: rng.random_range(1.8..2.9), seed: rng.random_range(0..999) });
        }
        t
    }

    /// Give the houses nearest the square to the shops.
    fn name_shops(&mut self, rng: &mut ThreadRng) {
        let mid = ((self.rows[0] + self.rows[self.rows.len() - 1]) / 2.0 + 2.0, self.main);
        let mut near: Vec<usize> = (0..self.houses.len()).filter(|&i| self.houses[i].y > self.rows[0]).collect();
        near.sort_by(|&a, &b| {
            let far = |i: usize| {
                let h = &self.houses[i];
                (h.x + h.w / 2.0 - mid.1).abs() + (h.y - mid.0).abs() * 0.4
            };
            far(a).total_cmp(&far(b))
        });
        // Someone has to live somewhere.
        near.truncate(4.min(self.houses.len().saturating_sub(2)));
        near.shuffle(rng);
        for (i, kind) in near.into_iter().zip([Kind::Tavern, Kind::Church, Kind::Bakery, Kind::Smithy]) {
            let h = &mut self.houses[i];
            h.kind = kind;
            match kind {
                Kind::Church => (h.pointed, h.wall, h.roof, h.paint, h.tiles, h.timber) = (true, 5.0, 6.0, (214, 208, 198), ROOFS[3], false),
                Kind::Tavern => (h.pointed, h.wall, h.roof, h.tiles, h.timber) = (false, 5.0, 4.0, ROOFS[2], true),
                Kind::Bakery => (h.pointed, h.roof, h.paint, h.tiles) = (false, 4.0, WALLS[2], ROOFS[1]),
                _ => (h.pointed, h.roof, h.paint, h.tiles, h.timber) = (false, 3.0, (156, 146, 138), (92, 84, 88), false),
            }
        }
    }

    pub fn find(&self, kind: Kind) -> Option<usize> {
        self.houses.iter().position(|h| h.kind == kind)
    }

    /// The river's middle at `x`.
    pub fn river_y(&self, x: f64) -> f64 {
        self.river + 0.9 * (x * 0.07 + self.seed as f64).sin()
    }

    /// Half its width.
    pub fn river_half(&self) -> f64 {
        2.8
    }

    /// Where the castle's flags fly.
    pub fn flags(&self) -> Vec<(f64, f64)> {
        let (s, b) = (self.castle, self.rows[0] - 3.0);
        let mut at = vec![(self.main, b - 30.0 * s)];
        for x in [-19.0, 19.0] {
            at.push((self.main + x * s, b - 17.0 * s));
        }
        at
    }

    /// The walk along the top of the town wall, from the back on the left
    /// round the front to the back on the right.
    pub fn wall_walk(&self) -> Vec<(f64, f64)> {
        let (back, front) = (self.rows[0] - 10.0, self.wall - 5.0);
        vec![(self.left, back), (self.left, front), (self.right, front), (self.right, back)]
    }

    // ── Painting ──

    /// The ground with everything that never has people behind it.
    pub fn paint_ground(&self, z: usize, season: usize) -> Layer {
        let mut l = Layer::new(self.w as usize * z, self.h as usize * z);
        let zf = z as f64;
        for py in 0..l.h {
            for px in 0..l.w {
                let c = self.ground((px as f64 + 0.5) / zf, (py as f64 + 0.5) / zf, season, z > 1);
                l.set(px as i32, py as i32, c);
            }
        }
        let mut p = Pen { l: &mut l, z: zf, x: 0.0, y: 0.0 };

        // Woods behind the town.
        let mut y = self.horizon + 2.5;
        while y < self.rows[0] - 9.0 {
            let mut x = -1.0 + 2.0 * hash(y as i32, 5, 1);
            while x < self.w + 2.0 {
                let r = hash((x * 9.0) as i32, (y * 9.0) as i32, 51);
                if r > 0.2 {
                    paint_tree(&mut p, &Tree { x, y: y + r * 1.5, size: 1.5 + r * 0.8, seed: (r * 999.0) as i32 }, season);
                }
                x += 2.6 + r * 2.2;
            }
            y += 2.4;
        }

        // The back and side walls.
        let back = self.rows[0] - 9.5;
        let winter = season == WINTER;
        paint_wall(&mut p, self.left, self.right - self.left, back, 4.0, winter);
        for x in [self.left, self.right] {
            p.rect(x - 1.6, back - 4.0, 3.2, self.wall - back + 1.0, |u, v, _, _| {
                let edge = u < 0.9 || u > 2.3;
                if edge && (v % 2.0) < 1.0 {
                    return Some(scale(STONE, if u < 1.0 { 1.12 } else { 0.72 }));
                }
                Some(scale(if winter { mix(STONE, SNOW, 0.6) } else { STONE }, if edge { 0.7 } else { 0.98 }))
            });
            paint_tower(&mut p, x - 3.0, back + 1.0, 6.0, 7.0, Top::Cone(ROOFS[2]), winter);
        }
        l
    }

    fn ground(&self, x: f64, y: f64, season: usize, close: bool) -> Rgb {
        // Mountains and hills at the horizon.
        let far = self.horizon - 1.0 - 4.5 * vnoise1(x * 0.07, 61) - 1.5 * vnoise1(x * 0.23, 62);
        let near = self.horizon + 0.5 - 1.6 * vnoise1(x * 0.11, 63);
        if y < far.min(near) {
            return SKY;
        }
        if y < near {
            let c = mix((126, 142, 172), (146, 164, 184), ((y - far) / 5.0).min(1.0));
            return if y - far < 1.4 && far < self.horizon - 3.6 || season == WINTER { mix(c, SNOW, 0.6) } else { c };
        }

        let fine = if close { 3.0 } else { 1.0 };
        let grain = hash((x * fine).floor() as i32, (y * fine).floor() as i32, 71);
        let patch = vnoise2(x * 0.16, y * 0.3, 72);
        let grass = [(128, 178, 84), (106, 158, 72), (156, 148, 78), (226, 233, 244)][season];
        let mut c = scale(grass, 0.90 + 0.12 * patch + 0.07 * (grain - 0.5));
        let snow = |c: Rgb, a: f64| if season == WINTER { mix(c, SNOW, a) } else { c };

        // Tufts and flowers.
        if close && grain > 0.972 && season != WINTER {
            c = match (season, (grain * 9973.0) as i32 % 4) {
                (SPRING, 0) => (250, 214, 226),
                (SPRING, 1) => (250, 232, 120),
                (AUTUMN, 0 | 1) => (204, 116, 48),
                _ => scale(c, 0.8),
            };
        }

        let inside = x > self.left && x < self.right && y > self.rows[0] - 9.0 && y < self.wall;
        if inside {
            c = mix(c, snow((164, 146, 104), 0.7), 0.24 + 0.2 * patch);
        }
        // The castle's hill.
        let (hx, hy) = ((x - self.main) / (25.0 * self.castle), (y - self.rows[0] + 5.0) / (9.0 * self.castle));
        let d = hx.hypot(hy);
        if d < 1.0 {
            let rock = snow((142, 134, 116), 0.6);
            c = mix(c, rock, 0.25 + 0.45 * smoothstep(0.7, 0.95, d) * patch);
            c = scale(c, 1.06 - 0.20 * hx.max(0.0) - 0.16 * smoothstep(0.75, 1.0, d) * hy.max(0.0));
        }

        for f in &self.fields {
            if x > f.x0 && x < f.x1 && y > f.y0 && y < f.y1 {
                if f.pasture {
                    return if y - f.y0 < 0.7 && (x % 2.0) < 1.4 { BEAM } else { scale(c, 1.05) };
                }
                // Furrows run toward us, spreading a little.
                let mid = (f.x0 + f.x1) / 2.0;
                let spread = if close { 1.0 + (y - f.y0) * 0.03 } else { 1.0 };
                let row = ((x - mid.floor()) / spread).rem_euclid(2.0) < 1.0;
                let soil = scale((134, 98, 66), 0.94 + 0.12 * grain);
                let crop = [(120, 172, 72), (92, 152, 56), (228, 188, 84), (214, 222, 234)][season];
                let high = if season == AUTUMN { 0.95 } else { 0.8 };
                return if row { mix(soil, scale(crop, 0.92 + 0.16 * grain), high) } else { snow(scale(soil, 0.9), 0.4) };
            }
        }

        // The river, its banks and the bridge.
        let off = (y - self.river_y(x)).abs() - self.river_half();
        let bridge = (x - self.main).abs();
        if bridge < 3.4 && off < 1.0 {
            let rail = bridge > 2.5;
            let plank = scale((168, 124, 80), if (y * if close { 1.0 } else { 0.5 }).fract() < 0.34 { 0.8 } else { 1.0 });
            return if rail { scale(BEAM, 1.1) } else { snow(plank, 0.3) };
        }
        if off < 0.0 {
            return WATER;
        }
        if off < 0.9 {
            return snow(scale((188, 170, 122), 0.95 + 0.1 * grain), 0.6);
        }

        // Paving.
        let stones = |c: Rgb| {
            let row = (y / 0.67).floor();
            let i = ((x / 1.1) + (row as i32 % 2) as f64 * 0.5).floor();
            let edge = close && ((x / 1.1 + (row as i32 % 2) as f64 * 0.5).fract() < 0.28 || (y / 0.67).fract() < 0.3);
            scale(c, 0.93 + 0.14 * hash(i as i32, row as i32, 73) - if edge { 0.12 } else { 0.0 })
        };
        let last = self.rows[self.rows.len() - 1];
        let (sx, sy) = ((x - self.main).abs() - self.square, (y - (self.rows[0] + last) / 2.0).abs() - (last - self.rows[0]) / 2.0 - 1.5);
        if sx < 0.0 && sy < 0.0 {
            return snow(stones((190, 178, 156)), 0.35);
        }
        let mut best = f64::MAX;
        let mut paved = false;
        for &(a, b, half) in &self.streets.roads {
            let ((ax, ay), (bx, by)) = (self.streets.at[a], self.streets.at[b]);
            let (dx, dy) = (bx - ax, by - ay);
            let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            let d = (x - ax - t * dx).hypot(y - ay - t * dy) - half;
            if d < best {
                best = d;
                paved = half > 2.0;
            }
        }
        best += 0.7 * (vnoise2(x * 0.6, y * 0.6, 74) - 0.5);
        if best < 0.0 {
            let dirt = if paved { stones((178, 166, 146)) } else { scale((184, 158, 114), 0.95 + 0.1 * grain) };
            return snow(dirt, 0.42);
        }
        c
    }

    /// Everything people can walk behind. House `i` is picture `i`.
    pub fn paint_pics(&self, z: usize, season: usize) -> Vec<Pic> {
        let winter = season == WINTER;
        let mut pics: Vec<Pic> = self
            .houses
            .iter()
            .map(|h| {
                let tall = h.wall + h.roof + if h.kind == Kind::Church { 14.0 } else { 6.0 };
                Pic::new(h.x - 4.0, h.y - tall, h.w + 8.0, tall + 1.0, h.y, z, |p| paint_house(p, h, winter))
            })
            .collect();
        for t in &self.trees {
            pics.push(Pic::new(t.x - 5.0, t.y - 9.0, 10.0, 10.0, t.y, z, |p| paint_tree(p, t, season)));
        }
        let (x, y) = self.well;
        pics.push(Pic::new(x - 4.0, y - 7.0, 8.0, 8.0, y, z, |p| paint_well(p, x, y, winter)));

        let s = self.castle;
        let y = self.rows[0] - 3.0;
        pics.push(Pic::new(self.main - 25.0 * s, y - 34.0 * s, 50.0 * s, 35.0 * s, y, z, |p| paint_castle(p, self.main, y, s, winter)));

        // The front wall, open at the gate.
        let (l, r, b, m) = (self.left, self.right, self.wall, self.main);
        pics.push(Pic::new(l - 4.0, b - 16.0, r - l + 8.0, 17.0, b, z, |p| {
            paint_wall(p, l, m - 3.0 - l, b, 5.0, winter);
            paint_wall(p, m + 3.0, r - m - 3.0, b, 5.0, winter);
            // Over the gate.
            p.rect(m - 3.0, b - 8.0, 6.0, 3.4, |u, v, _, _| Some(stone(STONE, u + 40.0, v, 1.0 - 0.2 * (v / 3.4), p_close(z))));
            p.rect(m - 3.0, b - 9.0, 6.0, 1.0, |u, _, _, _| ((u % 2.0) < 1.0).then(|| scale(STONE, 1.1)));
            for x in [m - 7.0, m + 3.0] {
                paint_tower(p, x, b + 0.4, 4.0, 9.0, Top::Flat, winter);
            }
            for x in [l - 3.0, r - 3.0] {
                paint_tower(p, x, b + 0.4, 6.0, 8.0, Top::Cone(ROOFS[2]), winter);
            }
        }));
        pics
    }
}

fn p_close(z: usize) -> bool {
    z > 1
}

// ── Pictures ────────────────────────────────────────────────────────

pub struct Pic {
    pub layer: Layer,
    /// Its top-left corner in town units, and how near it stands.
    pub x: f64,
    pub y: f64,
    pub base: f64,
    /// Window pixels to light the street from.
    pub windows: Vec<(i32, i32)>,
}

impl Pic {
    pub fn new(x: f64, y: f64, w: f64, h: f64, base: f64, z: usize, paint: impl Fn(&mut Pen)) -> Self {
        let zf = z as f64;
        // On whole pixels, so nothing shifts as the camera moves.
        let (x, y) = ((x * zf).floor() / zf, (y * zf).floor() / zf);
        let mut layer = Layer::new((w * zf).ceil() as usize + 1, (h * zf).ceil() as usize + 1);
        paint(&mut Pen { l: &mut layer, z: zf, x, y });
        let is = |x: i32, y: i32| x >= 0 && y >= 0 && layer.solid[y as usize * layer.w + x as usize] && layer.pix[y as usize * layer.w + x as usize] == WINDOW;
        let mut windows = Vec::new();
        for y in 0..layer.h as i32 {
            for x in 0..layer.w as i32 {
                if is(x, y) && !is(x - 1, y) && !is(x, y - 1) {
                    windows.push((x, y));
                }
            }
        }
        Self { layer, x, y, base, windows }
    }
}

/// Paints in town units. Its corner is at (x, y).
pub struct Pen<'a> {
    l: &'a mut Layer,
    z: f64,
    x: f64,
    y: f64,
}

impl Pen<'_> {
    fn close(&self) -> bool {
        self.z > 1.5
    }

    /// Fill a box. `f` gets the place inside it in units and in pixels.
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, f: impl Fn(f64, f64, i32, i32) -> Option<Rgb>) {
        let at = |v: f64| (v * self.z).round() as i32;
        let (x0, y0) = (at(x - self.x), at(y - self.y));
        let (x1, y1) = (at(x + w - self.x).max(x0 + 1), at(y + h - self.y).max(y0 + 1));
        for py in y0..y1 {
            for px in x0..x1 {
                let (i, j) = (px - x0, py - y0);
                if let Some(c) = f((i as f64 + 0.5) / self.z, (j as f64 + 0.5) / self.z, i, j) {
                    self.l.set(px, py, c);
                }
            }
        }
    }

    pub fn fill(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgb) {
        self.rect(x, y, w, h, |_, _, _, _| Some(c));
    }
}

/// Stone blocks, `shade` times as bright.
fn stone(c: Rgb, u: f64, v: f64, shade: f64, close: bool) -> Rgb {
    let row = v.floor();
    let along = u / 2.0 + (row as i32).rem_euclid(2) as f64 * 0.5;
    let joint = close && (v.fract() > 0.66 || along.fract() < 0.17);
    scale(c, shade * (0.95 + 0.10 * hash(along.floor() as i32, row as i32, 81)) * if joint { 0.86 } else { 1.0 })
}

#[derive(Clone, Copy)]
enum Top {
    Flat,
    Cone(Rgb),
}

/// A round tower standing at `base`, with its left side at `x`.
fn paint_tower(p: &mut Pen, x: f64, base: f64, w: f64, h: f64, top: Top, winter: bool) {
    let close = p.close();
    let round = move |u: f64| 1.16 - 0.52 * (u / w).clamp(0.0, 1.0).powf(1.3);
    p.rect(x, base - h, w, h, |u, v, _, _| Some(stone(STONE, u + x, v, round(u), close)));
    if w * p.z >= 4.0 {
        let slit = 0.7_f64.max(1.0 / p.z);
        p.fill(x + w / 2.0 - slit / 2.0, base - h * 0.72, slit, 1.4, WINDOW);
    }
    match top {
        Top::Flat => {
            let e = 0.5;
            p.rect(x - e, base - h - 1.0, w + 2.0 * e, 1.3, |u, _, _, _| Some(scale(STONE, round(u) * 0.86)));
            p.rect(x - e, base - h - 2.0, w + 2.0 * e, 1.0, |u, _, _, _| {
                ((u % 2.0) < 1.0).then(|| if winter { SNOW } else { scale(STONE, round(u) * 1.08) })
            });
        }
        Top::Cone(tiles) => {
            let tall = w * 0.95;
            p.rect(x - 0.7, base - h - tall, w + 1.4, tall + 0.6, |u, v, _, _| {
                let half = (w / 2.0 + 0.7) * (v / tall).min(1.0);
                let off = u - w / 2.0 - 0.7;
                (off.abs() <= half.max(0.4)).then(|| {
                    let c = scale(tiles, 1.18 - 0.5 * (off / (w / 2.0 + 0.7) * 0.5 + 0.5) - if close && v.fract() > 0.66 { 0.12 } else { 0.0 });
                    if winter && off < half * 0.5 { mix(c, SNOW, 0.75) } else { c }
                })
            });
        }
    }
}

/// A stretch of wall with battlements.
fn paint_wall(p: &mut Pen, x: f64, w: f64, base: f64, h: f64, winter: bool) {
    let close = p.close();
    p.rect(x, base - h, w, h, |u, v, _, _| Some(stone(STONE, u + x, v, 1.0 - 0.22 * v / h, close)));
    // The walk along the top.
    p.rect(x, base - h - 1.2, w, 1.4, |_, _, _, _| Some(if winter { mix(STONE, SNOW, 0.7) } else { scale(STONE, 1.1) }));
    p.rect(x, base - h - 0.4, w, 1.0, |u, _, _, _| ((u + x).rem_euclid(3.0) < 1.7).then(|| scale(STONE, 1.16)));
}

fn paint_castle(p: &mut Pen, cx: f64, base: f64, s: f64, winter: bool) {
    let blue = (74, 96, 158);
    let close = p.close();
    let x = |u: f64| cx + u * s;
    let y = |v: f64| base - v * s;
    // Back towers and the wall between them.
    paint_wall(p, x(-13.0), 26.0 * s, y(9.0), 7.0 * s, winter);
    for u in [-16.0, 11.0] {
        paint_tower(p, x(u), y(8.5), 5.0 * s, 13.0 * s, Top::Cone(blue), winter);
    }
    // The yard.
    p.rect(x(-17.0), y(9.0), 34.0 * s, 9.0 * s, |u, v, _, _| {
        let edge = 4.0 * (1.0 - v / (9.0 * s)) * s;
        (u > edge && u < 34.0 * s - edge).then(|| if winter { mix((178, 170, 150), SNOW, 0.6) } else { (178, 170, 150) })
    });
    // The keep.
    let (kw, kh) = (15.0 * s, 13.0 * s);
    p.rect(x(-7.5), y(5.0) - kh, kw, kh, |u, v, _, _| Some(stone((178, 172, 164), u + 60.0, v, 1.12 - 0.34 * u / kw, close)));
    for (i, u) in [-5.0, -0.8, 3.4].into_iter().enumerate() {
        for v in [14.4, 10.6] {
            if i != 1 || v > 12.0 {
                p.fill(x(u), y(v), 1.5 * s, 2.0 * s, WINDOW);
            }
        }
    }
    p.fill(x(-1.4), y(8.4), 2.8 * s, 3.4 * s, (74, 50, 38));
    p.rect(x(-8.0), y(18.6), 16.0 * s, 1.2 * s, |u, _, _, _| Some(scale(STONE, 1.0 - 0.3 * u / (16.0 * s))));
    p.rect(x(-8.0), y(19.6), 16.0 * s, s, |u, _, _, _| ((u % 2.0) < 1.0).then(|| if winter { SNOW } else { scale(STONE, 1.12) }));
    paint_tower(p, x(-3.0), y(18.0), 6.0 * s, 5.0 * s, Top::Cone(blue), winter);
    // Side walls coming forward.
    for side in [-1.0, 1.0] {
        p.rect(if side < 0.0 { x(-19.0) } else { x(14.0) }, y(16.0), 5.0 * s, 16.0 * s, |u, v, _, _| {
            let near = if side < 0.0 { 1.0 - u / (5.0 * s) } else { u / (5.0 * s) };
            let foot = (8.5 * near + 7.5) * s;
            (v < foot && v > foot - 7.0 * s).then(|| stone(STONE, u, v, if side < 0.0 { 0.80 } else { 0.98 }, close))
        });
    }
    // The front.
    paint_wall(p, x(-19.0), 16.0 * s, base, 6.0 * s, winter);
    paint_wall(p, x(3.0), 16.0 * s, base, 6.0 * s, winter);
    for u in [-22.0, 16.0] {
        paint_tower(p, x(u), base + 0.4, 6.0 * s, 11.0 * s, Top::Cone(blue), winter);
    }
    p.rect(x(-3.0), y(9.0), 6.0 * s, 9.0 * s, |u, v, _, _| Some(stone(STONE, u + 9.0, v, 1.0, close)));
    p.rect(x(-1.9), y(5.0), 3.8 * s, 5.0 * s, |u, v, i, _| {
        let half = 1.9 * s;
        let arch = v > half || (u - half).hypot(v - half) < half;
        arch.then(|| if close && i % 3 == 0 { (70, 56, 50) } else { (44, 34, 36) })
    });
    for u in [-6.0, 2.6] {
        paint_tower(p, x(u), base + 0.4, 3.6 * s, 10.0 * s, Top::Flat, winter);
    }
}

fn paint_house(p: &mut Pen, h: &House, winter: bool) {
    let close = p.close();
    let px = 1.0 / p.z;
    let ridge = if h.pointed { h.roof * 0.55 } else { 0.0 };
    let tall = h.wall + h.roof;
    let snow = |c: Rgb, a: f64| if winter { mix(c, SNOW, a) } else { c };

    if h.kind == Kind::Church {
        // The bell tower stands behind.
        let x = h.x + if h.seed % 2 == 0 { 0.0 } else { h.w - 4.0 };
        paint_tower(p, x, h.y - 2.0, 4.0, 13.0, Top::Cone(h.tiles), winter);
        p.fill(x + 1.0, h.y - 14.0, 2.0, 2.0, (60, 48, 48));
        p.fill(x + 2.0 - px.max(0.5) / 2.0, h.y - 14.0, px.max(0.6), 1.2, (222, 184, 84));
        p.fill(x + 2.0 - px / 2.0, h.y - 20.4, px, 1.8, (232, 200, 96));
    } else {
        let x = h.chimney_x();
        p.rect(x, h.y - tall - 1.4, 1.4, 4.0, |u, v, _, _| Some(stone((150, 112, 98), u, v * 1.5, if u > 0.9 { 0.8 } else { 1.0 }, close)));
        p.fill(x - px * 0.4, h.y - tall - 1.4, 1.4 + px * 0.8, px, snow((112, 84, 76), 0.8));
    }

    p.rect(h.x - 1.0, h.y - tall, h.w + 2.0, tall, |u, v, i, j| {
        let u = u - 1.0;
        let up = tall - v;
        let side = (u - h.w / 2.0) / (h.w / 2.0 + 1.0);
        // Where the front wall stops and where the roof stops.
        let front = h.wall + ridge * (1.0 - side.abs());
        let top = if h.pointed { front + h.roof - ridge } else { h.wall + h.roof * ((h.w / 2.0 + 1.1 - (u - h.w / 2.0).abs()) / 1.3).min(1.0) };
        if up > top {
            return None;
        }
        let on_wall = u > 0.0 && u < h.w;
        if up > front || !on_wall && up > front - 0.8 {
            let from_top = top - up;
            let tile = if close {
                // Rows of tiles, each row half a tile along.
                let row = j / 3;
                let gap = j % 3 == 2 || (i + row % 2 * 2) % 4 == 0;
                0.94 + 0.10 * hash((i + row % 2 * 2) / 4, row, h.seed as u32) - if gap { 0.13 } else { 0.0 }
            } else {
                if (from_top as i32) % 2 == 0 { 1.03 } else { 0.92 }
            };
            let lean = if h.pointed { if side < 0.0 { 1.12 } else { 0.80 } } else { 1.10 - 0.26 * from_top / h.roof };
            let c = scale(h.tiles, tile * lean);
            let c = if from_top < px * 1.01 { mix(c, (255, 236, 210), 0.22) } else { c };
            let thin = hash(i / 2, j / 2, h.seed as u32 + 7) > 0.86;
            return Some(snow(c, if thin { 0.35 } else { 0.86 }));
        }
        if !on_wall {
            return None;
        }
        // The front wall.
        let mut c = scale(h.paint, 1.03 - 0.14 * u / h.w);
        if h.kind == Kind::Church || h.kind == Kind::Smithy {
            c = stone(h.paint, u, up, 1.0 - 0.12 * u / h.w, close);
        }
        let post = |a: f64| (u - a).abs() < 0.34;
        if h.timber && close {
            let low = up < h.wall;
            let cross = low && up > h.wall * 0.5 && ((u % 3.0) - (up - h.wall * 0.5) * 1.5).abs() < 0.3 && (u < 2.6 || u > h.w - 3.0);
            if post(0.3) || post(h.w - 0.3) || (low && post(h.w * 0.32)) || (low && post(h.w * 0.68)) || (up - h.wall * 0.98).abs() < 0.3 || cross {
                c = scale(BEAM, 1.05);
            }
        } else if h.timber && (u < 1.0 || u > h.w - 1.0) {
            c = mix(c, BEAM, 0.75);
        }
        if up < 0.7 && close {
            c = stone(STONE, u, up, 0.85, false);
        }
        // Shadow under the eaves.
        if front - up < 0.7 {
            c = scale(c, if close { 0.72 } else { 0.86 });
        }
        Some(c)
    });

    // Door and windows.
    let door = h.door_x();
    let (dw, dh) = if h.kind == Kind::Church { (2.0, 3.4) } else { (1.7, 2.8) };
    if h.kind == Kind::Smithy {
        // Open at the front, so the forge shows.
        p.rect(door - 2.0, h.y - 3.2, 5.0, 3.2, |_, v, _, _| Some(if v < 0.4 { BEAM } else { (52, 42, 42) }));
    } else {
        if close {
            p.rect(door - px, h.y - dh - px, dw + 2.0 * px, dh + px, |_, _, _, _| Some(scale(BEAM, 0.8)));
        }
        p.rect(door, h.y - dh, dw, dh, |_, v, i, _| {
            let c = if h.kind == Kind::Tavern { (118, 52, 42) } else { (124, 82, 52) };
            Some(if close && (i % 2 == 1 || (v - dh * 0.55).abs() < 0.2) { scale(c, 0.8) } else { c })
        });
        if close {
            p.fill(door + dw - 2.0 * px, h.y - dh * 0.45, px, px, (236, 196, 96));
        }
    }
    let mut window = |x: f64, up: f64, w: f64, tall: f64| {
        if close {
            p.fill(x - px, h.y - up - px, w + 2.0 * px, tall + 2.0 * px, scale(BEAM, 0.9));
        }
        p.fill(x, h.y - up, w, tall, WINDOW);
        if close {
            p.fill(x + (w / 2.0 / px).floor() * px, h.y - up, px, tall, scale(BEAM, 0.9));
            // A box of flowers on some.
            if (x as i32 + h.seed) % 3 == 0 && !winter && h.kind != Kind::Church {
                p.rect(x - px, h.y - up + tall + px, w + 2.0 * px, px, |_, _, i, _| Some(if i % 2 == 0 { (226, 92, 104) } else { (96, 156, 74) }));
            }
        }
    };
    let ww = if close { 5.0 / 3.0 } else { 1.0 };
    for x in [1.3, h.w - 1.3 - ww] {
        let x = (h.x + x).round();
        if x + ww < door - 0.6 || x > door + dw + 0.4 {
            window(x, h.wall - 1.2, ww, if h.kind == Kind::Church { 2.6 } else { 1.4 });
        }
    }
    if h.w >= 12.0 {
        for x in [door - 2.0 - ww, door + dw + 1.6] {
            if x > h.x + 3.6 && x + ww < h.x + h.w - 3.4 && h.kind != Kind::Smithy {
                window(x.round(), h.wall - 1.2, ww, 1.4);
            }
        }
    }
    if h.pointed && h.roof > 4.0 {
        window((h.x + h.w / 2.0 - ww / 2.0 * if close { 1.0 } else { 0.0 }).floor(), h.wall + ridge * 0.42, ww, 1.0);
    }

    // What the shops sell, on a hanging sign.
    let sign: Option<(&[&str], Rgb)> = match h.kind {
        Kind::Tavern => Some((&["wwww.", "yyyyy", "yyyy.y", "yyyyy", "yyyy."], (236, 178, 60))),
        Kind::Bakery => Some((&[".bbb.", "bybyb", "bbbbb"], (212, 146, 74))),
        Kind::Smithy => Some((&["yyyyyy", ".yyy..", "yyyyy."], (72, 76, 90))),
        _ => None,
    };
    if let Some((rows, c)) = sign {
        let x = door + dw + 0.6 + if h.kind == Kind::Smithy { 1.6 } else { 0.0 };
        let y = h.y - h.wall + 0.2;
        if close {
            p.fill(x - px, y - px, 8.0 * px, 7.0 * px, (240, 226, 190));
            for (j, r) in rows.iter().enumerate() {
                for (i, ch) in r.bytes().enumerate().take(6) {
                    let c = match ch {
                        b'w' => (252, 250, 240),
                        b'y' => c,
                        b'b' => scale(c, 0.8),
                        _ => continue,
                    };
                    p.fill(x + i as f64 * px, y + j as f64 * px, px, px, c);
                }
            }
        } else {
            p.fill(x, y + 0.6, 1.0, 1.0, c);
        }
    }
}

fn paint_tree(p: &mut Pen, t: &Tree, season: usize) {
    let r = t.size;
    let grain = 71 + t.seed as u32;
    if t.seed % 4 == 0 {
        // A fir.
        p.fill(t.x - 0.4, t.y - 1.4, 0.9, 1.4, (92, 66, 48));
        let tall = r * 2.7;
        p.rect(t.x - r, t.y - 1.0 - tall, r * 2.0, tall, |u, v, i, j| {
            let step = (v / tall * 3.0).fract() * 0.35 + v / tall * 0.75;
            let off = u - r;
            (off.abs() < r * step.max(0.18)).then(|| {
                let c = scale((52, 104, 70), 1.12 - 0.34 * (off / r * 0.5 + 0.5) + 0.12 * (hash(i, j, grain) - 0.5));
                if season == WINTER && (v / tall * 3.0).fract() < 0.55 && off < r * 0.3 { mix(c, SNOW, 0.8) } else { c }
            })
        });
        return;
    }
    p.fill(t.x - 0.4, t.y - r * 1.1, 0.9, r * 1.1, (104, 74, 52));
    let tint = hash(t.seed, 3, 9);
    let leaf = match season {
        SPRING if tint > 0.5 => (244, 176, 200),
        SPRING => (136, 190, 84),
        AUTUMN => mix((226, 158, 52), (196, 74, 44), tint),
        WINTER => (112, 90, 78),
        _ => mix((70, 134, 62), (98, 152, 60), tint),
    };
    let cy = t.y - r * 1.9;
    p.rect(t.x - r, cy - r, r * 2.0, r * 2.0, |u, v, i, j| {
        let (dx, dy) = ((u - r) / r, (v - r) / r);
        let d = dx.hypot(dy) + 0.25 * (vnoise2(u * 1.6, v * 1.6, grain) - 0.5);
        if d > 1.0 {
            return None;
        }
        let g = hash(i, j, grain);
        if season == WINTER {
            // Bare branches fanning out of the trunk, snow lying on top.
            if d > 0.55 && dy < 0.35 - 0.5 * dx.abs() || dy < -0.25 && g > 0.3 {
                return Some(scale(SNOW, 1.0 - 0.10 * (dx + 0.4).max(0.0) - 0.06 * g));
            }
            let fan = dx.atan2(1.1 - dy) * 7.0;
            return Some(scale(leaf, if (fan - fan.round()).abs() < 0.24 { 0.78 } else { 1.25 + 0.2 * g }));
        }
        Some(scale(leaf, 1.08 - 0.20 * dx - 0.24 * dy + 0.18 * (g - 0.5)))
    });
}

fn paint_well(p: &mut Pen, x: f64, y: f64, winter: bool) {
    let close = p.close();
    p.rect(x - 2.0, y - 2.0, 4.0, 2.0, |u, v, _, _| Some(stone(STONE, u, v, 1.1 - 0.1 * u, close)));
    p.fill(x - 1.4, y - 2.2, 2.8, 0.7, (58, 84, 112));
    for u in [-2.0, 1.4] {
        p.fill(x + u, y - 4.6, 0.6, 2.8, BEAM);
    }
    p.rect(x - 2.8, y - 6.4, 5.6, 2.0, |u, v, _, _| {
        ((u - 2.8).abs() < 1.0 + v).then(|| if winter { SNOW } else { scale((178, 84, 60), 1.1 - 0.1 * u) })
    });
}

/// A market stall. Closed, it is only the bare table.
pub fn stall_pic(x: f64, y: f64, i: usize, open: bool, z: usize) -> Pic {
    Pic::new(x - 4.0, y - 7.0, 8.0, 8.0, y, z, |p| {
        let close = p.close();
        let px = 1.0 / p.z;
        p.rect(x - 2.8, y - 1.8, 5.6, 1.8, |u, v, _, _| {
            (v < 0.9 || u < 0.8 || u > 4.8 || !close).then(|| scale((164, 116, 72), if v < px { 1.15 } else { 0.86 }))
        });
        if !open {
            return;
        }
        let goods: [Rgb; 3] = [[(222, 66, 52), (242, 176, 60), (118, 172, 66)], [(86, 122, 196), (206, 92, 140), (240, 214, 120)], [(214, 156, 86), (236, 204, 142), (182, 112, 60)], [(196, 204, 214), (124, 164, 190), (228, 144, 120)]][i % 4];
        p.rect(x - 2.6, y - 2.5, 5.2, 0.8, |u, _, i, j| {
            let c = goods[(u / 5.2 * 3.0) as usize % 3];
            (!close || (i + j) % 3 != 2).then(|| scale(c, 0.9 + 0.2 * hash(i, j, 5)))
        });
        for u in [-3.0, 2.6] {
            p.fill(x + u, y - 5.0, px.max(0.4), 5.0, BEAM);
        }
        let cloth = [(206, 62, 58), (62, 110, 178), (74, 142, 84), (222, 158, 50)][i % 4];
        p.rect(x - 3.4, y - 6.6, 6.8, 2.6, |u, v, _, _| {
            // Scalloped along the front.
            let stripe = (u / 1.14) as i32;
            if close && v > 2.2 && !(0.2..0.8).contains(&(u / 1.14).fract()) {
                return None;
            }
            Some(scale(if stripe % 2 == 0 { cloth } else { (244, 236, 220) }, if v > 1.8 { 0.84 } else { 1.05 }))
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_door_can_be_reached() {
        let mut rng = rand::rng();
        for (w, h) in [(34.0, 46.0), (50.0, 48.0), (145.0, 80.0), (100.0, 60.0), (220.0, 70.0), (60.0, 120.0)] {
            for _ in 0..30 {
                let t = Town::new(w, h, &mut rng);
                let mut goals: Vec<usize> = t.houses.iter().map(|h| h.door).collect();
                goals.extend([t.castle_gate, t.south]);
                for g in goals {
                    let end = *t.streets.way(t.main, t.rows[0], g).last().unwrap();
                    assert_eq!(end, t.streets.at[g], "{w}x{h}");
                }
                assert!(t.houses.iter().any(|h| h.kind == Kind::Home), "{w}x{h}");
            }
        }
    }
}
