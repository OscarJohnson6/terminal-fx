// ===== src/modes/ant_colony.rs =====
//
// A slice through the ground, like an ant farm: a queen starts with one
// small hole and her colony grows a nest around it.
//
// THE NEST
// The nest is a tree of `Node`s: junctions joined by tunnels, with rooms
// at the ends. The soil is not worn away cell by cell; the picture of the
// ground is drawn from this tree, and a new room is only dug where a thick
// wall is left around it. So the dirt can never run out, and a cave-in is
// simply a piece of the tree taken away.
//
// THE ANTS
// What an ant looks like and does depends on its `Role`: one row in `ROLES`
// holds the colours, sprite, speed and share of the colony. Each ant follows
// a short plan of `Step`s (go to the food, take a bite, go to the pantry,
// drop it). Steps point at places in rooms, so ants and rooms move together.
//
// WHAT LIMITS GROWTH
// Every ant eats, a nursery only holds so many young, ants grow old, and a
// new room is only dug when the colony is crowded. Birds, invaders and
// disasters do the rest. The queen always survives.
//
// Settings: time of day, colony size, growth speed, disasters, birds and
// invaders, scent trails, and starting with a new or a full nest.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{
    blank, cycle_phase, drift_clouds, hash, light_at, make_clouds, mix, paint_clouds, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1,
    vnoise2, Canvas, Cloud, Layer, Rgb, CYCLE_TIMES,
};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};

const DISASTERS: &[&str] = &["Off", "Rare", "Often"];
const STARTS: &[&str] = &["New nest", "Full nest"];
const DAY: f64 = 200.0;
/// Dirt that must stay between two tunnels, in drawing units.
const WALL: f64 = 2.6;

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

// ── Roles ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    Queen,
    Soldier,
    Digger,
    Forager,
    Nurse,
}

/// Everything that depends on an ant's role.
struct RoleKind {
    body: Rgb,
    head: Rgb,
    /// Two leg positions, facing right. `b` body, `t` middle, `h` head,
    /// `j` jaws, `s` stripes, `l` legs.
    looks: [&'static [&'static str]; 2],
    /// Drawing units per second.
    speed: f64,
    /// Share of the workers.
    share: f64,
}

const ROLES: [RoleKind; 5] = [
    RoleKind {
        body: (244, 190, 66),
        head: (214, 130, 44),
        looks: [
            &["...........h.", ".bbbbbb...hh.", "bbsbsbsbtthhh", "bbsbsbsbtt.h.", ".l..l..l.l..."],
            &["...........h.", ".bbbbbb...hh.", "bbsbsbsbtthhh", "bbsbsbsbtt.h.", "..l..l..l.l.."],
        ],
        speed: 4.0,
        share: 0.0,
    },
    RoleKind {
        body: (176, 44, 44),
        head: (222, 62, 52),
        looks: [&[".....hhhj", "bbb..hhh.", "bbbttthhj", "..l.l.l.."], &[".....hhhj", "bbb..hhh.", "bbbttthhj", ".l.l.l..."]],
        speed: 13.0,
        share: 0.14,
    },
    RoleKind {
        body: (150, 98, 58),
        head: (186, 128, 78),
        looks: [&["bbb.hh", "bbbthh", "l.l.l."], &["bbb.hh", "bbbthh", ".l.l.l"]],
        speed: 11.0,
        share: 0.24,
    },
    RoleKind {
        body: (240, 134, 42),
        head: (255, 170, 72),
        looks: [&[".......l", "bb...hh.", "bbttthh.", "l.l..l.."], &[".......l", "bb...hh.", "bbttthh.", ".l..l.l."]],
        speed: 14.0,
        share: 0.42,
    },
    RoleKind {
        body: (236, 214, 176),
        head: (252, 236, 206),
        looks: [&["bbth", "l.l."], &["bbth", ".l.l"]],
        speed: 10.0,
        share: 0.20,
    },
];

impl Role {
    fn kind(self) -> &'static RoleKind {
        &ROLES[self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Load {
    Dirt,
    Food(Rgb),
    Leaf,
    Egg,
    Meal,
    Scrap,
    /// An injured ant.
    Friend(Role),
}

// ── The nest ────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum RoomKind {
    Queen,
    Nursery,
    Pantry,
    Farm,
    Rubbish,
}

/// Size, colour of the back wall and preferred depth (0..1) of a room.
fn room_look(kind: RoomKind) -> (f64, f64, Rgb, f64) {
    match kind {
        RoomKind::Queen => (12.0, 9.5, (112, 62, 34), 0.50),
        RoomKind::Nursery => (10.5, 7.5, (92, 60, 78), 0.62),
        RoomKind::Pantry => (10.0, 8.0, (102, 76, 34), 0.28),
        RoomKind::Farm => (11.0, 8.0, (48, 74, 58), 0.85),
        RoomKind::Rubbish => (8.5, 6.5, (66, 62, 56), 0.35),
    }
}

/// An egg (0), grub (1) or cocoon (2).
struct Young {
    stage: u8,
    age: f64,
    x: f64,
}

struct Room {
    kind: RoomKind,
    /// 1 if the room lies right of its door, -1 if left.
    side: f64,
    door: f64,
    floor: f64,
    half: f64,
    tall: f64,
    /// How much of it has been dug out, 0..1.
    dug: f64,
    young: Vec<Young>,
    /// Leaves or scraps lying in it.
    stock: f64,
    /// Mushrooms ready to pick.
    ripe: f64,
}

impl Room {
    fn done(&self) -> bool {
        self.dug >= 1.0
    }

    /// A place on the floor, `at` 0 by the door to 1 at the far wall.
    fn spot(&self, at: f64) -> f64 {
        let deep = self.half * 2.0 * self.dug.max(0.12);
        self.door + self.side * (deep * (0.10 + 0.78 * at)).max(0.5)
    }
}

/// Fallen dirt in a tunnel: where, how long, and how much is left.
struct Rubble {
    at: f64,
    half: f64,
    left: f64,
}

struct Node {
    alive: bool,
    x: f64,
    y: f64,
    parent: usize,
    /// The tunnel from the parent, one point per pixel or so.
    curve: Vec<(f64, f64)>,
    dug: f64,
    room: Option<Room>,
    rubble: Option<Rubble>,
    /// 1 open; falls to 0 while the place caves in.
    open: f64,
    scent: f64,
    idle: f64,
}

impl Node {
    fn len(&self) -> f64 {
        (self.curve.len() - 1) as f64
    }

    fn at(&self, s: f64) -> ((f64, f64), (f64, f64)) {
        let i = (s.max(0.0) as usize).min(self.curve.len() - 2);
        let (a, b) = (self.curve[i], self.curve[i + 1]);
        let f = (s - i as f64).clamp(0.0, 1.0);
        let d = (b.0 - a.0).hypot(b.1 - a.1).max(0.001);
        ((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f), ((b.0 - a.0) / d, (b.1 - a.1) / d))
    }

    fn ready(&self) -> bool {
        self.alive && self.open >= 1.0 && self.dug >= 1.0
    }
}

/// Somewhere an ant can be.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Ground(f64),
    /// Along the tunnel that leads to a node.
    Tube(usize, f64),
    Room(usize, f64),
}

enum Went {
    Moving,
    There,
    /// Rubble in the way, in this node's tunnel.
    Stuck(usize),
}

struct Nest {
    w: f64,
    h: f64,
    u: f64,
    ground: f64,
    seed: u32,
    /// The hole: node 0.
    door: f64,
    /// Height of the anthill, 0..1.
    hill: f64,
    nodes: Vec<Node>,
    dirty: bool,
}

impl Nest {
    fn new(w: usize, h: usize, rng: &mut ThreadRng) -> Self {
        let (w, h) = (w as f64, h as f64);
        let u = (h / 80.0).min(w / 44.0).clamp(0.45, 4.0);
        let door = w * if w < 60.0 { 0.5 } else { rng.random_range(0.40..0.60) };
        let mut nest = Self { w, h, u, ground: (h * 0.27).round(), seed: rng.random_range(0..9999), door, hill: 0.15, nodes: Vec::new(), dirty: true };
        let y = nest.base(door);
        nest.nodes.push(Node { alive: true, x: door, y, parent: 0, curve: vec![(door, y), (door, y + 0.1)], dug: 1.0, room: None, rubble: None, open: 1.0, scent: 0.0, idle: 0.0 });
        // The queen's first shaft and chamber.
        let deep = h - y;
        let a = nest.join(0, door + 2.0 * u, y + deep * 0.20, 1.0);
        let b = nest.join(a, door - 2.0 * u, y + deep * 0.42, 1.0);
        let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
        nest.add_room(b, RoomKind::Queen, side, 5.0 * u, 2.0 * u, 1.0);
        nest
    }

    /// The bare ground line, without the anthill.
    fn base(&self, x: f64) -> f64 {
        self.ground + (vnoise1(x * 0.05 / self.u, self.seed) - 0.5) * 3.0 * self.u
    }

    /// The line ants walk on outside.
    fn surface(&self, x: f64) -> f64 {
        let d = (x - self.door).abs() / (15.0 * self.u);
        self.base(x) - self.hill * 8.0 * self.u * (1.0 - smoothstep(0.12, 1.0, d))
    }

    fn tube_r(&self) -> f64 {
        2.3 * self.u.max(0.7)
    }

    fn room_size(&self, kind: RoomKind) -> (f64, f64) {
        let (half, tall, _, _) = room_look(kind);
        ((half * self.u).min(self.w * 0.17).max(2.0), (tall * self.u).min((self.h - self.ground) * 0.3).max(2.0))
    }

    /// A gently wandering tunnel between two points.
    fn curve(&self, a: (f64, f64), b: (f64, f64), seed: usize) -> Vec<(f64, f64)> {
        let len = (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
        let n = len.ceil().max(1.0) as usize;
        let (nx, ny) = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
        let amp = (len * 0.09).min(2.4 * self.u) * (hash(seed as i32, 1, self.seed) - 0.5) * 2.0;
        (0..=n)
            .map(|i| {
                let t = i as f64 / n as f64;
                let k = amp * (t * TAU).sin();
                (a.0 + (b.0 - a.0) * t + nx * k, a.1 + (b.1 - a.1) * t + ny * k)
            })
            .collect()
    }

    fn put(&mut self, node: Node) -> usize {
        self.dirty = true;
        if let Some(i) = self.nodes.iter().position(|n| !n.alive) {
            self.nodes[i] = node;
            return i;
        }
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// A new junction below `parent`.
    fn join(&mut self, parent: usize, x: f64, y: f64, dug: f64) -> usize {
        let p = (self.nodes[parent].x, self.nodes[parent].y);
        let curve = self.curve(p, (x, y), self.nodes.len() + parent * 7);
        self.put(Node { alive: true, x, y, parent, curve, dug, room: None, rubble: None, open: 1.0, scent: 0.0, idle: 0.0 })
    }

    fn add_room(&mut self, parent: usize, kind: RoomKind, side: f64, reach: f64, drop: f64, dug: f64) -> usize {
        let (px, py) = (self.nodes[parent].x, self.nodes[parent].y);
        let (half, tall) = self.room_size(kind);
        let door = px + side * reach;
        let floor = (py + drop).min(self.h - 3.0).round();
        let end = (door + side * 1.5 * self.u, floor - self.tube_r() * 0.75);
        let curve = self.curve((px, py), end, self.nodes.len() + parent * 5);
        let room = Room { kind, side, door, floor, half, tall, dug, young: Vec::new(), stock: 0.0, ripe: 0.0 };
        self.put(Node { alive: true, x: end.0, y: end.1, parent, curve, dug, room: Some(room), rubble: None, open: 1.0, scent: 0.0, idle: 0.0 })
    }

    /// The discs a piece of nest takes up, for keeping walls between them.
    fn discs(&self, n: &Node) -> Vec<(f64, f64, f64)> {
        let mut out: Vec<_> = n.curve.iter().step_by(2).map(|p| (p.0, p.1, self.tube_r())).collect();
        if let Some(r) = &n.room {
            let c = r.door + r.side * r.half;
            for k in [-0.72, -0.36, 0.0, 0.36, 0.72] {
                let t = r.tall * 0.5 * (1.0f64 - k * k * 0.75).sqrt();
                out.push((c + k * r.half, r.floor - t, t));
            }
        }
        out
    }

    /// Is there room for a new piece hanging off `parent`?
    fn fits(&self, piece: &[(f64, f64, f64)], parent: usize) -> bool {
        let (px, py) = (self.nodes[parent].x, self.nodes[parent].y);
        let near = self.tube_r() * 2.0 + WALL * self.u + 1.0;
        let taken: Vec<_> = self.nodes.iter().filter(|n| n.alive).flat_map(|n| self.discs(n)).collect();
        piece.iter().all(|&(x, y, r)| {
            let inside = x - r > 2.0 && x + r < self.w - 2.0 && y - r > self.base(x) + 5.0 * self.u && y + r < self.h - 1.5;
            let start = (x - px).hypot(y - py) < near;
            inside && (start || taken.iter().all(|&(a, b, q)| (x - a).hypot(y - b) > r + q + WALL * self.u))
        })
    }

    fn piece(&self, parent: usize, kind: Option<RoomKind>, to: (f64, f64), side: f64) -> Vec<(f64, f64, f64)> {
        let p = (self.nodes[parent].x, self.nodes[parent].y);
        let n = self.nodes.len();
        let mut node = Node { alive: true, x: to.0, y: to.1, parent, curve: Vec::new(), dug: 0.0, room: None, rubble: None, open: 1.0, scent: 0.0, idle: 0.0 };
        if let Some(kind) = kind {
            let (half, tall) = self.room_size(kind);
            let floor = to.1.min(self.h - 3.0).round();
            node.curve = self.curve(p, (to.0 + side * 1.5 * self.u, floor - self.tube_r() * 0.75), n + parent * 5);
            node.room = Some(Room { kind, side, door: to.0, floor, half, tall, dug: 1.0, young: Vec::new(), stock: 0.0, ripe: 0.0 });
        } else {
            node.curve = self.curve(p, to, n + parent * 7);
        }
        self.discs(&node)
    }

    /// Plan the next room, or a tunnel toward free ground. False if full.
    fn expand(&mut self, kind: RoomKind, dug: f64, rng: &mut ThreadRng) -> bool {
        let bases: Vec<usize> = (1..self.nodes.len()).filter(|&i| self.nodes[i].ready() && self.nodes[i].room.is_none()).collect();
        if bases.is_empty() {
            return false;
        }
        let (u, deep) = (self.u, self.h - self.ground);
        let want = self.ground + deep * room_look(kind).3;
        let mut best: Option<(f64, usize, f64, f64, f64)> = None;
        for _ in 0..160 {
            let b = bases[rng.random_range(0..bases.len())];
            let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
            let (reach, drop) = (rng.random_range(4.5..26.0) * u.min(self.w / 60.0), rng.random_range(-3.0..9.0) * u);
            let (x, y) = (self.nodes[b].x + side * reach, self.nodes[b].y + drop);
            // Near its favourite depth, and out where there is space.
            let free = self.nodes.iter().filter(|n| n.alive).map(|n| (n.x - x).hypot(n.y - y)).fold(f64::MAX, f64::min);
            let score = (y - want).abs() - free * 0.5 + rng.random_range(0.0..6.0) * u;
            if best.is_none_or(|q| score < q.0) && self.fits(&self.piece(b, Some(kind), (x, y), side), b) {
                best = Some((score, b, side, reach, drop));
            }
        }
        // Dig on toward free ground if there is nowhere good.
        let mut go: Option<(f64, usize, f64, f64)> = None;
        // One dead end at a time, so tunnels lead somewhere.
        let dead_end = self.leaves().into_iter().any(|i| i > 2 && self.nodes[i].room.is_none());
        if !dead_end && best.is_none_or(|q| q.0 > deep * 0.22) {
            for _ in 0..60 {
                let b = bases[rng.random_range(0..bases.len())];
                let a = rng.random_range(-0.35..PI + 0.35);
                let d = rng.random_range(11.0..34.0) * u;
                let (x, y) = (self.nodes[b].x + a.cos() * d * 1.3, self.nodes[b].y + a.sin() * d);
                let free = self.nodes.iter().filter(|n| n.alive).map(|n| (n.x - x).hypot(n.y - y)).fold(f64::MAX, f64::min);
                let score = (y - want).abs() * 0.5 - free;
                if go.is_none_or(|q| score < q.0) && self.fits(&self.piece(b, None, (x, y), 1.0), b) {
                    go = Some((score, b, x, y));
                }
            }
        }
        if let (Some((_, b, x, y)), true) = (go, best.is_none() || chance(rng, 0.5)) {
            self.join(b, x, y, dug);
            return true;
        }
        if let Some((_, b, side, reach, drop)) = best {
            self.add_room(b, kind, side, reach, drop, dug);
            return true;
        }
        false
    }

    fn rooms(&self, kind: RoomKind) -> impl Iterator<Item = usize> + '_ {
        (0..self.nodes.len()).filter(move |&i| self.nodes[i].ready() && self.nodes[i].room.as_ref().is_some_and(|r| r.kind == kind && r.done()))
    }

    fn all_rooms(&self) -> Vec<usize> {
        (0..self.nodes.len()).filter(|&i| self.nodes[i].ready() && self.nodes[i].room.as_ref().is_some_and(|r| r.done())).collect()
    }

    /// Places still being dug.
    fn works(&self) -> Vec<usize> {
        (1..self.nodes.len())
            .filter(|&i| {
                let n = &self.nodes[i];
                n.alive && n.open >= 1.0 && (n.dug < 1.0 || n.room.as_ref().is_some_and(|r| !r.done()))
            })
            .collect()
    }

    /// The end of the digging at node `i`.
    fn face(&self, i: usize) -> Place {
        let n = &self.nodes[i];
        match &n.room {
            Some(r) if n.dug >= 1.0 => Place::Room(i, r.spot(1.0)),
            _ => Place::Tube(i, n.len() * n.dug),
        }
    }

    fn under(&self, mut i: usize, top: usize) -> bool {
        loop {
            if i == top {
                return true;
            }
            if i == 0 {
                return false;
            }
            i = self.nodes[i].parent;
        }
    }

    /// The child of `from` on the way down to `to`.
    fn hop(&self, from: usize, mut to: usize) -> usize {
        while self.nodes[to].parent != from && to != 0 {
            to = self.nodes[to].parent;
        }
        to
    }

    fn valid(&self, p: Place) -> bool {
        match p {
            Place::Ground(_) => true,
            Place::Tube(n, _) => self.nodes.get(n).is_some_and(|n| n.alive && n.open >= 1.0),
            Place::Room(n, _) => self.nodes.get(n).is_some_and(|n| n.alive && n.open >= 1.0 && n.dug >= 1.0 && n.room.is_some()),
        }
    }

    /// Move toward `to` through tunnels, rooms and over the ground.
    fn walk(&self, at: &mut Place, to: Place, mut left: f64) -> Went {
        let goal = match to {
            Place::Ground(_) => 0,
            Place::Tube(n, _) | Place::Room(n, _) => n,
        };
        for _ in 0..8 {
            match *at {
                Place::Ground(x) => {
                    let tx = if let Place::Ground(tx) = to { tx } else { self.door };
                    let d = tx - x;
                    let go = d.clamp(-left, left);
                    *at = Place::Ground(x + go);
                    left -= go.abs();
                    if go != d {
                        return Went::Moving;
                    }
                    if goal == 0 {
                        return Went::There;
                    }
                    *at = Place::Tube(self.hop(0, goal), 0.0);
                }
                Place::Room(n, x) => {
                    let room = self.nodes[n].room.as_ref();
                    let (tx, stay) = match to {
                        Place::Room(m, tx) if m == n => (tx, true),
                        _ => (room.map_or(x, |r| r.door + r.side * 1.5 * self.u), false),
                    };
                    let d = tx - x;
                    let go = d.clamp(-left, left);
                    *at = Place::Room(n, x + go);
                    left -= go.abs();
                    if go != d {
                        return Went::Moving;
                    }
                    if stay {
                        return Went::There;
                    }
                    *at = Place::Tube(n, self.nodes[n].len());
                }
                Place::Tube(n, s) => {
                    let node = &self.nodes[n];
                    let end = node.len() * node.dug;
                    let down = goal != 0 && self.under(goal, n);
                    let ts = match to {
                        Place::Tube(m, ts) if m == n => ts.min(end),
                        _ if down => end,
                        _ => 0.0,
                    };
                    let mut ns = s + (ts - s).clamp(-left, left);
                    if let Some(r) = &node.rubble {
                        let (a, b) = (r.at - r.half * r.left, r.at + r.half * r.left);
                        if s > a && s < b {
                            return Went::Stuck(n);
                        }
                        if s <= a && ns > a {
                            ns = a;
                        } else if s >= b && ns < b {
                            ns = b;
                        }
                        if ns == a && ts > a || ns == b && ts < b {
                            *at = Place::Tube(n, ns);
                            return Went::Stuck(n);
                        }
                    }
                    left = (left - (ns - s).abs()).max(0.0); // rounding can dip below 0
                    *at = Place::Tube(n, ns);
                    if ns != ts {
                        return Went::Moving;
                    }
                    if matches!(to, Place::Tube(m, _) if m == n) {
                        return Went::There;
                    }
                    if down {
                        if node.dug < 1.0 {
                            return Went::There;
                        }
                        *at = match &node.room {
                            Some(r) => Place::Room(n, r.door + r.side * 1.5 * self.u),
                            None => Place::Tube(self.hop(n, goal), 0.0),
                        };
                    } else {
                        let p = node.parent;
                        *at = if p == 0 && goal == 0 {
                            Place::Ground(self.door)
                        } else if goal != 0 && self.under(goal, p) {
                            Place::Tube(self.hop(p, goal), 0.0)
                        } else {
                            Place::Tube(p, self.nodes[p].len())
                        };
                    }
                }
            }
        }
        Went::Moving
    }

    /// Where a place is on screen: the feet, and which way is up.
    fn stand(&self, at: Place, lane: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
        match at {
            Place::Ground(x) => ((x, self.surface(x) - 1.0), (0.0, -1.0), (1.0, 0.0)),
            Place::Room(n, x) => ((x, self.nodes[n].room.as_ref().map_or(0.0, |r| r.floor)), (0.0, -1.0), (1.0, 0.0)),
            Place::Tube(n, s) => {
                let ((x, y), (tx, ty)) = self.nodes[n].at(s);
                let r = (self.tube_r() - 0.6).max(0.5) * lane;
                ((x - ty * r, y + tx * r), (ty * lane.signum(), -tx * lane.signum()), (tx, ty))
            }
        }
    }

    /// Let a place cave in. Ants are moved out by `rescue`.
    fn cave_in(&mut self, i: usize) {
        self.nodes[i].open = self.nodes[i].open.min(0.99);
        self.dirty = true;
    }

    /// The nearest open place on the way up from somewhere that fell in.
    fn rescue(&self, at: Place) -> Place {
        let mut n = match at {
            Place::Ground(_) => return at,
            Place::Tube(n, _) | Place::Room(n, _) => n,
        };
        while n != 0 && !(self.nodes[n].alive && self.nodes[n].open >= 1.0) {
            n = self.nodes[n].parent;
            if n != 0 && self.nodes[n].alive && self.nodes[n].open >= 1.0 {
                return Place::Tube(n, self.nodes[n].len());
            }
        }
        if n == 0 { Place::Ground(self.door) } else { at }
    }

    fn leaves(&self) -> Vec<usize> {
        (1..self.nodes.len())
            .filter(|&i| self.nodes[i].alive && self.nodes[i].open >= 1.0 && !self.nodes.iter().enumerate().any(|(j, n)| j != i && n.alive && n.parent == i))
            .collect()
    }

    fn is_queens(&self, i: usize) -> bool {
        self.nodes[i].room.as_ref().is_some_and(|r| r.kind == RoomKind::Queen)
    }

    /// How deep inside open space each pixel is (0 = solid dirt), and which
    /// room it belongs to.
    fn hollow(&self) -> (Vec<f32>, Vec<u8>) {
        let (w, h) = (self.w as i32, self.h as i32);
        let mut open = vec![0f32; (w * h) as usize];
        let mut room = vec![0u8; (w * h) as usize];
        let mut disc = |x: f64, y: f64, r: f64| {
            let k = r.ceil() as i32 + 1;
            for py in (y as i32 - k).max(0)..=(y as i32 + k).min(h - 1) {
                for px in (x as i32 - k).max(0)..=(x as i32 + k).min(w - 1) {
                    let v = (r - (px as f64 - x).hypot(py as f64 - y)) as f32;
                    let i = (py * w + px) as usize;
                    if v > open[i] {
                        open[i] = v;
                    }
                }
            }
        };
        let r = self.tube_r();
        // The mouth, up through the anthill.
        let (top, base) = (self.surface(self.door), self.base(self.door));
        for i in 0..=(base - top).ceil() as i32 {
            disc(self.door, top + i as f64, r * 0.7);
        }
        for n in self.nodes.iter().skip(1).filter(|n| n.alive) {
            let end = n.len() * n.dug;
            for (i, p) in n.curve.iter().enumerate() {
                let s = i as f64;
                if s > end || n.rubble.as_ref().is_some_and(|q| (s - q.at).abs() < q.half * q.left) {
                    continue;
                }
                let wob = 1.0 + 0.22 * (vnoise1(s * 0.35 + p.0, self.seed) - 0.5);
                disc(p.0, p.1, r * wob * n.open);
            }
            if n.room.is_none() && n.dug >= 1.0 {
                disc(n.x, n.y, r * 1.25 * n.open);
            }
        }
        for n in self.nodes.iter().filter(|n| n.alive && n.dug >= 1.0) {
            let Some(q) = &n.room else { continue };
            let size = q.dug.max(0.12) * n.open;
            let (half, tall) = (q.half * size, q.tall * size.sqrt());
            let cx = q.door + q.side * half;
            for y in (q.floor - tall - 2.0) as i32..=q.floor as i32 {
                for x in (cx - half - 2.0) as i32..=(cx + half + 2.0) as i32 {
                    if x < 0 || y < 0 || x >= w || y >= h {
                        continue;
                    }
                    let wob = 1.0 + 0.20 * (vnoise2(x as f64 * 0.3 / self.u, y as f64 * 0.3 / self.u, self.seed) - 0.5);
                    let d = ((x as f64 - cx) / half.max(0.5)).hypot((q.floor + 1.0 - y as f64) / tall.max(0.5)) * wob;
                    let v = ((1.0 - d) * half.min(tall)).min(q.floor + 1.0 - y as f64) as f32;
                    let i = (y * w + x) as usize;
                    if d < 1.0 && v > 0.0 {
                        open[i] = open[i].max(v);
                        room[i] = q.kind as u8 + 1;
                    }
                }
            }
        }
        (open, room)
    }
}

// ── Ants and visitors ───────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Go(Place),
    /// To the end of the digging at a node, then loosen some dirt.
    Dig(usize),
    /// Wander out and look for food.
    Scout(f64),
    Food(u32),
    Hunt,
    /// Pick up an injured ant.
    Rescue,
    Wait(f64),
    Take(Load),
    Drop,
}

struct Ant {
    role: Role,
    at: Place,
    plan: VecDeque<Step>,
    load: Option<Load>,
    /// Which wall it walks on, -1 or 1.
    lane: f64,
    /// Smoothed position, facing and up, for drawing.
    pos: (f64, f64),
    face: (f64, f64),
    up: (f64, f64),
    legs: f64,
    walking: bool,
    timer: f64,
    life: f64,
    hp: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Beast {
    Beetle,
    Spider,
    Centipede,
}

/// An injured ant, waiting for a soldier to carry it home.
struct Hurt {
    role: Role,
    at: Place,
    pos: (f64, f64),
    face: (f64, f64),
    up: (f64, f64),
    left: f64,
}

struct Invader {
    kind: Beast,
    at: Place,
    to: Place,
    pos: (f64, f64),
    face: (f64, f64),
    up: (f64, f64),
    legs: f64,
    hp: f64,
    wait: f64,
}

struct Food {
    id: u32,
    kind: usize,
    x: f64,
    /// Height above the ground while it falls.
    drop: f64,
    left: f64,
    full: f64,
}

/// Name, colours by letter, and shape of each food.
struct FoodKind {
    crumb: Rgb,
    leaf: bool,
    bites: f64,
    rows: &'static [&'static str],
}

const FOODS: &[FoodKind] = &[
    // Apple core
    FoodKind { crumb: (252, 236, 178), leaf: false, bites: 34.0, rows: &["....s....", "rrr.s.rrr", "rrrrsrrrr", ".rwwwwwr.", "..wwdww..", "..wdwdw..", "..wwwww..", ".rwwwwwr.", "rrrrrrrrr", ".rrr.rrr."] },
    // Strawberry
    FoodKind { crumb: (240, 72, 82), leaf: false, bites: 28.0, rows: &["..g.g.g..", ".ggggggg.", "rrrgggrrr", "rryrrryrr", "rrrryrrrr", ".ryrrryr.", ".rrryrrr.", "..rrrrr..", "...rrr..."] },
    // Biscuit
    FoodKind { crumb: (226, 176, 104), leaf: false, bites: 36.0, rows: &["...bbbbb...", ".bbbbdbbbb.", ".bdbbbbbbb.", "bbbbbbdbbbb", "bbbdbbbbbdb", "bbbbbbbbbbb", ".bbbbdbbbb.", "..bdbbbbb..", "....bbb...."] },
    // Leaf
    FoodKind { crumb: (112, 190, 74), leaf: true, bites: 24.0, rows: &[".......gg..", "....ggggg..", "..gggGgggg.", ".ggggGggggg", "gggGGGgggg.", "ggggGgggg..", ".gggGggg...", "sssG......."] },
];

fn food_ink(k: u8) -> Option<Rgb> {
    Some(match k {
        b'r' => (226, 56, 62),
        b'w' => (252, 240, 200),
        b'd' => (104, 62, 40),
        b's' => (116, 84, 50),
        b'g' => (96, 178, 66),
        b'G' => (156, 214, 104),
        b'y' => (255, 226, 120),
        b'b' => (224, 172, 100),
        _ => return None,
    })
}

struct Bird {
    x: f64,
    /// Height above the ground.
    up: f64,
    t: f64,
    stay: f64,
    dir: f64,
    hop_to: f64,
    peck: f64,
}

struct Boot {
    x: f64,
    t: f64,
    done: bool,
}

struct Quake {
    t: f64,
    cracks: Vec<Vec<(f64, f64)>>,
}

struct Bit {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    col: Rgb,
}

pub struct AntColonyMode {
    speed: f64,
    dims: (u16, u16),
    time: f64,
    phase: f64,
    nest: Option<Nest>,
    ants: Vec<Ant>,
    hurt: Vec<Hurt>,
    /// Carried home, and about to get up again.
    healed: Vec<(Role, Place)>,
    food: f64,
    foods: Vec<Food>,
    next_id: u32,
    food_in: f64,
    lay_in: f64,
    plan_in: f64,
    scent: Vec<f64>,

    invader: Option<Invader>,
    bird: Option<Bird>,
    visitor_in: f64,
    boot: Option<Boot>,
    quake: Option<Quake>,
    /// Seconds of rain left, and how high water stands in the nest (0..1).
    rain: f64,
    water: f64,
    disaster_in: f64,
    last_disaster: usize,
    bits: Vec<Bit>,

    soil: Layer,
    ground: Layer,
    open: Vec<f32>,
    redraw_in: f64,
    sky: Layer,
    sky_in: f64,
    clouds: Vec<Cloud>,

    // User settings (see `params`).
    time_of_day: usize,
    size: f64,
    growth: f64,
    disasters: usize,
    visitors: bool,
    trails: bool,
    start: usize,
}

impl AntColonyMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            dims: (0, 0),
            time: 0.0,
            phase: 0.1,
            nest: None,
            ants: Vec::new(),
            hurt: Vec::new(),
            healed: Vec::new(),
            food: 0.0,
            foods: Vec::new(),
            next_id: 0,
            food_in: 0.0,
            lay_in: 3.0,
            plan_in: 0.0,
            scent: Vec::new(),
            invader: None,
            bird: None,
            visitor_in: 45.0,
            boot: None,
            quake: None,
            rain: 0.0,
            water: 0.0,
            disaster_in: 150.0,
            last_disaster: 9,
            bits: Vec::new(),
            soil: Layer::new(1, 1),
            ground: Layer::new(1, 1),
            open: Vec::new(),
            redraw_in: 0.0,
            sky: Layer::new(1, 1),
            sky_in: 0.0,
            clouds: Vec::new(),
            time_of_day: 0,
            size: 45.0,
            growth: 1.0,
            disasters: 1,
            visitors: true,
            trails: true,
            start: 0,
        }
    }

    fn setup(&mut self, w: u16, h: u16) {
        let mut rng = rand::rng();
        let mut nest = Nest::new(w as usize, h as usize * 2, &mut rng);
        self.ants.clear();
        self.hurt.clear();
        self.foods.clear();
        self.bits.clear();
        (self.invader, self.bird, self.boot, self.quake) = (None, None, None, None);
        (self.rain, self.water, self.food) = (0.0, 0.0, 12.0);
        (self.food_in, self.lay_in) = (0.5, 3.0);
        self.visitor_in = 45.0;
        self.disaster_in = 140.0;
        self.scent = vec![0.0; w as usize];

        let mut crew = vec![(Role::Digger, 3), (Role::Forager, 2), (Role::Nurse, 1)];
        if self.start == 1 {
            use RoomKind::*;
            for kind in [Pantry, Nursery, Farm, Rubbish, Nursery, Pantry, Nursery, Farm, Pantry] {
                for _ in 0..8 {
                    let before = nest.all_rooms().len();
                    nest.expand(kind, 1.0, &mut rng);
                    if nest.all_rooms().len() > before {
                        break;
                    }
                }
            }
            for i in nest.leaves() {
                if i > 2 && nest.nodes[i].room.is_none() {
                    nest.nodes[i].alive = false;
                }
            }
            nest.hill = 0.75;
            let n = self.cap_for(&nest) * 0.75;
            crew = [Role::Soldier, Role::Digger, Role::Forager, Role::Nurse].map(|r| (r, (n * r.kind().share).ceil() as usize)).to_vec();
            self.food = 45.0;
            self.disaster_in = 60.0;
            self.visitor_in = 20.0;
        }
        let rooms = nest.all_rooms();
        crew.push((Role::Queen, 1));
        for (role, n) in crew {
            for _ in 0..n {
                let i = if role == Role::Queen { nest.rooms(RoomKind::Queen).next().unwrap_or(0) } else { rooms[rng.random_range(0..rooms.len())] };
                let x = nest.nodes[i].room.as_ref().map_or(nest.door, |r| r.spot(if role == Role::Queen { 0.55 } else { rng.random_range(0.0..1.0) }));
                self.ants.push(new_ant(role, Place::Room(i, x), &nest, &mut rng));
            }
        }
        for i in rooms {
            if let Some(r) = nest.nodes[i].room.as_mut().filter(|_| self.start == 1) {
                match r.kind {
                    RoomKind::Nursery => r.young = (0..6).map(|k| Young { stage: k % 3, age: 3.0 * k as f64, x: rng.random_range(0.1..0.95) }).collect(),
                    RoomKind::Farm => (r.stock, r.ripe) = (6.0, 5.0),
                    RoomKind::Rubbish => r.stock = 9.0,
                    _ => {}
                }
            }
        }
        self.soil = paint_soil(&nest);
        self.clouds = make_clouds(w as usize, nest.ground as i32);
        self.nest = Some(nest);
        self.redraw_in = 0.0;
        self.sky_in = 0.0;
    }

    /// The biggest colony this window has room for.
    fn cap_for(&self, nest: &Nest) -> f64 {
        (self.size * (nest.w * nest.h / (145.0 * 80.0) / (nest.u * nest.u)).clamp(0.22, 2.5)).max(8.0)
    }

    /// Everyone inside: something dangerous is up there.
    fn alarm(&self) -> bool {
        self.rain > 0.0 || self.bird.as_ref().is_some_and(|b| b.up < 14.0) || self.boot.as_ref().is_some_and(|b| !b.done)
    }

    // ── Colony ──────────────────────────────────────────────────────

    fn update_colony(&mut self, nest: &mut Nest, dt: f64, rng: &mut ThreadRng) {
        let grow = dt * self.growth;
        let pop = self.ants.len();
        self.food = (self.food - pop as f64 * 0.0065 * dt).max(0.0);

        // Food turns up outside.
        self.food_in -= dt;
        let most = if nest.w < 60.0 { 1 } else { 3 };
        if self.food_in <= 0.0 && self.foods.len() < most {
            for _ in 0..12 {
                let x = rng.random_range(nest.w * 0.05..nest.w * 0.95);
                let clear = (x - nest.door).abs() > (13.0 * nest.u).min(nest.w * 0.24) && self.foods.iter().all(|f| (f.x - x).abs() > 16.0 * nest.u);
                if clear {
                    let kind = rng.random_range(0..FOODS.len());
                    let full = FOODS[kind].bites;
                    self.foods.push(Food { id: self.next_id, kind, x, drop: nest.ground, left: full, full });
                    self.next_id += 1;
                    break;
                }
            }
            self.food_in = rng.random_range(12.0..26.0);
        }
        for f in &mut self.foods {
            f.drop = (f.drop - 34.0 * nest.u * dt).max(0.0);
        }
        self.foods.retain(|f| f.left > 0.0);

        // Eggs, if there is food and somewhere to put them.
        let nurseries: Vec<usize> = nest.rooms(RoomKind::Nursery).collect();
        let young: usize = nest.nodes.iter().filter(|n| n.alive).filter_map(|n| n.room.as_ref()).map(|r| r.young.len()).sum();
        let homes = 8 + 8 * nest.all_rooms().len();
        let cap = (self.cap_for(nest) as usize).min(homes);
        let queens = nest.rooms(RoomKind::Queen).next();
        self.lay_in -= grow;
        if self.lay_in <= 0.0 && self.food > 3.0 && young < 3 + 8 * nurseries.len() && pop + young < cap {
            if let Some(r) = queens.and_then(|q| nest.nodes[q].room.as_mut()) {
                if r.young.len() < 5 {
                    r.young.push(Young { stage: 0, age: 0.0, x: rng.random_range(0.02..0.24) });
                }
            }
            self.lay_in = rng.random_range(4.0..7.5);
        }

        // Young grow up; fed colonies grow faster.
        let pace = grow * if self.food > 0.0 { 1.0 } else { 0.35 };
        let mut born = Vec::new();
        for (i, n) in nest.nodes.iter_mut().enumerate().filter(|(_, n)| n.alive && n.open >= 1.0) {
            let Some(r) = n.room.as_mut() else { continue };
            let spots: Vec<f64> = r.young.iter().map(|y| y.x).collect();
            r.young.retain_mut(|y| {
                y.age += pace;
                if y.age > [18.0, 22.0, 20.0][y.stage as usize] {
                    y.age = 0.0;
                    y.stage += 1;
                }
                y.stage < 3
            });
            if spots.len() > r.young.len() {
                born.push((i, r.spot(0.5)));
            }
            if r.kind == RoomKind::Farm && r.stock > 0.0 && r.ripe < 9.0 {
                let k = (0.10 * dt).min(r.stock);
                r.stock -= k * 0.5;
                r.ripe += k;
            }
        }
        for (i, x) in born {
            let count = |r: Role| self.ants.iter().filter(|a| a.role == r).count() as f64;
            let role = [Role::Forager, Role::Digger, Role::Nurse, Role::Soldier]
                .into_iter()
                .min_by(|a, b| (count(*a) / a.kind().share).total_cmp(&(count(*b) / b.kind().share)))
                .unwrap_or(Role::Forager);
            self.ants.push(new_ant(role, Place::Room(i, x), nest, rng));
        }

        // Decide what to dig next.
        self.plan_in -= dt;
        if self.plan_in <= 0.0 && self.quake.is_none() {
            self.plan_in = 2.5;
            let works = nest.works();
            if works.len() < 1 + pop / 28 {
                let has = |k: RoomKind| nest.nodes.iter().filter(|n| n.alive && n.room.as_ref().is_some_and(|r| r.kind == k)).count();
                use RoomKind::*;
                let rooms = nest.nodes.iter().filter(|n| n.alive && n.room.is_some()).count();
                let next = [(Pantry, 0), (Nursery, 6), (Farm, 14), (Rubbish, 18)].into_iter().find(|&(k, at)| has(k) == 0 && pop >= at).map(|q| q.0).or_else(|| {
                    // Crowded: more of whatever is shortest.
                    (pop + young > rooms * 4 + 3).then(|| [Nursery, Pantry, Farm].into_iter().min_by_key(|k| has(*k) * if *k == Farm { 3 } else { 2 }).unwrap_or(Nursery))
                });
                if let Some(kind) = next {
                    nest.expand(kind, 0.0, rng);
                }
            }
        }

        // Dead ends nobody uses fill back in.
        for i in nest.leaves() {
            let n = &mut nest.nodes[i];
            if n.room.is_none() && n.dug >= 1.0 {
                n.idle += dt;
                if n.idle > 90.0 && i > 2 {
                    nest.cave_in(i);
                }
            }
        }
        // Places that are caving in.
        let mut gone = false;
        for i in 1..nest.nodes.len() {
            if nest.nodes[i].alive && nest.nodes[i].open < 1.0 {
                nest.nodes[i].open -= dt * 0.9;
                nest.dirty = true;
                if nest.nodes[i].open <= 0.0 {
                    nest.nodes[i].alive = false;
                    gone = true;
                }
            }
        }
        if gone {
            // Nothing may hang off a missing place.
            for _ in 0..nest.nodes.len() {
                for i in 1..nest.nodes.len() {
                    if nest.nodes[i].alive && !nest.nodes[nest.nodes[i].parent].alive {
                        nest.nodes[i].alive = false;
                    }
                }
            }
        }

        nest.hill = (nest.hill - dt * if self.rain > 0.0 { 0.006 } else { 0.0002 }).max(0.08);
        for s in &mut self.scent {
            *s *= 1.0 - 0.055 * dt;
        }
        for n in &mut nest.nodes {
            n.scent *= 1.0 - 0.055 * dt;
        }
    }

    // ── What each ant does ──────────────────────────────────────────

    fn choose(&self, a: &Ant, nest: &Nest, digging: &[usize], taken: &[(usize, f64)], rng: &mut ThreadRng) -> Vec<Step> {
        // The emptiest of a few spots in a room, so ants don't pile up.
        let spot = |i: usize, rng: &mut ThreadRng| {
            let Some(r) = &nest.nodes[i].room else { return Step::Go(Place::Ground(nest.door)) };
            let space = |x: f64| taken.iter().filter(|t| t.0 == i).map(|t| (t.1 - x).abs()).fold(99.0, f64::min);
            let x = (0..6).map(|_| r.spot(rng.random_range(0.0..1.0))).max_by(|a, b| space(*a).total_cmp(&space(*b))).unwrap_or(r.door);
            Step::Go(Place::Room(i, x))
        };
        let near = |x: f64| x.clamp(1.0, nest.w - 2.0);
        let pick = |kind: RoomKind, rng: &mut ThreadRng| {
            let all: Vec<usize> = nest.rooms(kind).collect();
            (!all.is_empty()).then(|| all[rng.random_range(0..all.len())])
        };
        let queen = pick(RoomKind::Queen, rng).unwrap_or(0);
        let store = |rng: &mut ThreadRng| pick(RoomKind::Pantry, rng).unwrap_or(queen);
        let rest = |rng: &mut ThreadRng| {
            // Somewhere dry.
            let line = nest.h - self.water * (nest.h - nest.ground) * 0.45;
            let all: Vec<usize> = nest.all_rooms().into_iter().filter(|&i| nest.nodes[i].y < line - 2.0).collect();
            let crowd = |i: usize| taken.iter().filter(|t| t.0 == i).count();
            let i = (0..3).filter_map(|_| (!all.is_empty()).then(|| all[rng.random_range(0..all.len())])).min_by_key(|i| crowd(*i)).unwrap_or(queen);
            vec![spot(i, rng), Step::Wait(rng.random_range(1.5..5.0))]
        };
        if a.load.is_some() {
            return self.deliver(a, nest, store(rng), queen, rng);
        }
        let alarm = self.alarm();
        if alarm && matches!(a.at, Place::Ground(_)) && a.role != Role::Queen {
            return rest(rng);
        }
        match a.role {
            Role::Queen => vec![Step::Wait(4.0)],
            Role::Soldier => {
                if self.invader.is_some() {
                    return vec![Step::Hunt];
                }
                if !self.hurt.is_empty() && !alarm {
                    return vec![Step::Rescue];
                }
                if !alarm && chance(rng, 0.55) {
                    let x = nest.door + rng.random_range(6.0..26.0) * nest.u * if chance(rng, 0.5) { 1.0 } else { -1.0 };
                    return vec![Step::Go(Place::Ground(near(x))), Step::Wait(rng.random_range(3.0..9.0))];
                }
                rest(rng)
            }
            Role::Digger => {
                let works = nest.works();
                let free = works.into_iter().filter(|w| digging.iter().filter(|d| *d == w).count() < 4).min_by_key(|w| digging.iter().filter(|d| *d == w).count());
                if let Some(w) = free.filter(|_| !alarm) {
                    return vec![Step::Dig(w)];
                }
                if let Some(q) = pick(RoomKind::Rubbish, rng).filter(|_| chance(rng, 0.35)) {
                    return vec![spot(store(rng), rng), Step::Wait(0.8), Step::Take(Load::Scrap), spot(q, rng), Step::Drop];
                }
                rest(rng)
            }
            Role::Forager => {
                let full = 24.0 + 40.0 * nest.rooms(RoomKind::Pantry).count() as f64;
                if alarm || self.food > full {
                    return rest(rng);
                }
                // Follow a scent if there is one, otherwise go and look.
                let smell = self.foods.iter().filter(|f| self.scent.get(f.x as usize).is_some_and(|s| *s > 0.12)).collect::<Vec<_>>();
                if !smell.is_empty() && chance(rng, 0.85) {
                    return vec![Step::Food(smell[rng.random_range(0..smell.len())].id)];
                }
                vec![Step::Scout(near(rng.random_range(0.0..nest.w)))]
            }
            Role::Nurse => {
                let eggs = nest.nodes[queen].room.as_ref().is_some_and(|r| r.young.iter().any(|y| y.stage == 0 && y.age > 2.0));
                let space = nest.rooms(RoomKind::Nursery).find(|&i| nest.nodes[i].room.as_ref().is_some_and(|r| r.young.len() < 9));
                if let Some(to) = space.filter(|_| eggs) {
                    let x = nest.nodes[queen].room.as_ref().map_or(0.0, |r| r.spot(0.15));
                    return vec![Step::Go(Place::Room(queen, x)), Step::Wait(0.6), Step::Take(Load::Egg), spot(to, rng), Step::Drop];
                }
                if let Some(farm) = nest.rooms(RoomKind::Farm).find(|&i| nest.nodes[i].room.as_ref().is_some_and(|r| r.ripe >= 3.0)).filter(|_| chance(rng, 0.5)) {
                    return vec![spot(farm, rng), Step::Wait(1.0), Step::Take(Load::Food((236, 214, 196))), spot(store(rng), rng), Step::Drop];
                }
                let baby = pick(RoomKind::Nursery, rng).filter(|_| chance(rng, 0.6)).unwrap_or(queen);
                vec![spot(store(rng), rng), Step::Wait(0.5), Step::Take(Load::Meal), spot(baby, rng), Step::Wait(1.2), Step::Drop]
            }
        }
    }

    /// Where a load belongs.
    fn deliver(&self, a: &Ant, nest: &Nest, store: usize, queen: usize, rng: &mut ThreadRng) -> Vec<Step> {
        let kind = match a.load {
            Some(Load::Dirt) => {
                let x = nest.door + rng.random_range(3.0..8.0) * nest.u * if chance(rng, 0.5) { 1.0 } else { -1.0 };
                return vec![Step::Go(Place::Ground(x.clamp(1.0, nest.w - 2.0))), Step::Drop];
            }
            Some(Load::Friend(_)) => nest.rooms(RoomKind::Nursery).next().unwrap_or(queen),
            Some(Load::Leaf) => nest.rooms(RoomKind::Farm).next().unwrap_or(store),
            Some(Load::Egg) => nest.rooms(RoomKind::Nursery).next().unwrap_or(queen),
            Some(Load::Scrap) => nest.rooms(RoomKind::Rubbish).next().unwrap_or(store),
            _ => store,
        };
        let x = nest.nodes[kind].room.as_ref().map_or(nest.door, |r| r.spot(rng.random_range(0.1..0.95)));
        vec![Step::Go(Place::Room(kind, x)), Step::Wait(0.3), Step::Drop]
    }

    fn update_ants(&mut self, nest: &mut Nest, dt: f64, rng: &mut ThreadRng) {
        let mut ants = std::mem::take(&mut self.ants);
        let mut digging: Vec<usize> = ants.iter().filter_map(|a| if let Some(Step::Dig(n)) = a.plan.front() { Some(*n) } else { None }).collect();
        let mut taken: Vec<(usize, f64)> = ants
            .iter()
            .filter_map(|a| match (a.plan.iter().rev().find_map(|s| if let Step::Go(p) = s { Some(*p) } else { None }), a.at) {
                (Some(Place::Room(n, x)), _) | (None, Place::Room(n, x)) => Some((n, x)),
                _ => None,
            })
            .collect();
        let alarm = self.alarm();
        let line = nest.h - self.water * (nest.h - nest.ground) * 0.45;
        for a in &mut ants {
            if !nest.valid(a.at) {
                a.at = nest.rescue(a.at);
                a.plan.clear();
            }
            // Drop everything when danger comes.
            let out = matches!(a.at, Place::Ground(_));
            let wet = self.water > 0.05 && a.pos.1 > line && a.role != Role::Queen;
            let heading_out = matches!(a.plan.front(), Some(Step::Scout(_) | Step::Food(_) | Step::Go(Place::Ground(_))));
            if alarm && heading_out && a.role != Role::Queen {
                a.plan.clear();
                if out || a.load == Some(Load::Dirt) {
                    a.load = a.load.filter(|l| *l != Load::Dirt);
                }
            }
            if wet && !matches!(a.plan.front(), Some(Step::Go(_))) {
                a.plan.clear();
            }
            if a.role == Role::Soldier && self.invader.is_some() && !matches!(a.plan.front(), Some(Step::Hunt)) {
                a.plan.clear();
                a.load = None;
            }
            if a.plan.is_empty() {
                a.plan = self.choose(a, nest, &digging, &taken, rng).into();
                a.timer = 0.0;
                if let Some(Step::Go(Place::Room(n, x))) = a.plan.iter().rev().find(|s| matches!(s, Step::Go(_))) {
                    taken.push((*n, *x));
                }
                if let Some(Step::Dig(n)) = a.plan.front() {
                    digging.push(*n);
                }
            }
            self.act(a, nest, dt, rng);

            // Ease the drawn position toward the real one.
            let (p, up, along) = nest.stand(a.at, a.lane);
            let k = (14.0 * dt).min(1.0);
            let (dx, dy) = (p.0 - a.pos.0, p.1 - a.pos.1);
            if a.walking {
                let way = dx * along.0 + dy * along.1;
                if way.abs() > 0.02 {
                    a.face = (along.0 * way.signum(), along.1 * way.signum());
                }
                a.legs += dt * 9.0;
            }
            a.up = up;
            a.pos = (a.pos.0 + dx * k, a.pos.1 + dy * k);
            if a.role != Role::Queen {
                a.life -= dt;
            }
        }
        for (role, at) in std::mem::take(&mut self.healed) {
            let mut a = new_ant(role, at, nest, rng);
            a.plan.push_back(Step::Wait(6.0));
            ants.push(a);
        }
        self.hurt.retain_mut(|h| {
            h.left -= dt;
            h.left > 0.0 && nest.valid(h.at)
        });
        for a in ants.iter().filter(|a| a.life <= 0.0 || a.hp <= 0.0) {
            // Bites hurt; most of the bitten can still be saved.
            if self.invader.is_some() && a.life > 0.0 && !matches!(a.at, Place::Ground(_)) && chance(rng, 0.7) {
                self.hurt.push(Hurt { role: a.role, at: a.at, pos: a.pos, face: a.face, up: a.up, left: 70.0 });
                continue;
            }
            for _ in 0..4 {
                self.bits.push(Bit { x: a.pos.0, y: a.pos.1 - 1.0, vx: rng.random_range(-6.0..6.0), vy: rng.random_range(-9.0..0.0), life: 0.6, col: a.role.kind().body });
            }
        }
        ants.retain(|a| a.life > 0.0 && a.hp > 0.0);
        self.ants = ants;
    }

    /// Carry out the first step of an ant's plan.
    fn act(&mut self, a: &mut Ant, nest: &mut Nest, dt: f64, rng: &mut ThreadRng) {
        let Some(&step) = a.plan.front() else { return };
        let to = match step {
            Step::Go(p) => p,
            Step::Dig(n) if nest.nodes[n].alive => nest.face(n),
            Step::Scout(x) => {
                // Anything tasty close by?
                if let (Place::Ground(at), Some(f)) = (a.at, self.foods.iter().filter(|f| f.drop <= 0.0).min_by(|p, q| (p.x - pos_x(a)).abs().total_cmp(&(q.x - pos_x(a)).abs()))) {
                    if (f.x - at).abs() < 13.0 * nest.u {
                        a.plan = [Step::Food(f.id)].into();
                        return;
                    }
                }
                Place::Ground(x)
            }
            Step::Food(id) => match self.foods.iter().find(|f| f.id == id) {
                Some(f) => {
                    let side = if a.lane > 0.0 { 1.0 } else { -1.0 };
                    Place::Ground((f.x + side * 4.0 * nest.u * hash(id as i32, (a.life * 0.02) as i32, 5)).clamp(1.0, nest.w - 2.0))
                }
                None => {
                    a.plan.clear();
                    return;
                }
            },
            Step::Hunt => match &self.invader {
                Some(v) => v.at,
                None => {
                    a.plan.clear();
                    return;
                }
            },
            Step::Rescue => match self.hurt.iter().min_by(|p, q| (p.pos.0 - a.pos.0).hypot(p.pos.1 - a.pos.1).total_cmp(&(q.pos.0 - a.pos.0).hypot(q.pos.1 - a.pos.1))) {
                Some(h) => h.at,
                None => {
                    a.plan.clear();
                    return;
                }
            },
            Step::Wait(t) => {
                a.walking = false;
                a.timer += dt;
                if a.timer >= t {
                    a.timer = 0.0;
                    a.plan.pop_front();
                }
                return;
            }
            Step::Take(load) => {
                a.load = Some(load);
                a.plan.pop_front();
                let here = if let Place::Room(n, _) = a.at { nest.nodes[n].room.as_mut() } else { None };
                match (load, here) {
                    (Load::Egg, Some(r)) => match r.young.iter().position(|y| y.stage == 0) {
                        Some(i) => {
                            r.young.remove(i);
                        }
                        None => {
                            a.load = None;
                            a.plan.clear();
                        }
                    },
                    (Load::Food(_), Some(r)) => r.ripe = (r.ripe - 1.0).max(0.0),
                    _ => {}
                }
                return;
            }
            Step::Drop => {
                self.drop_load(a, nest, rng);
                a.plan.pop_front();
                return;
            }
            _ => {
                a.plan.clear();
                return;
            }
        };
        if !nest.valid(to) {
            a.plan.clear();
            return;
        }

        let slow = if a.load.is_some() { 0.8 } else { 1.0 } * if self.alarm() || step == Step::Hunt { 1.5 } else { 1.0 };
        let went = nest.walk(&mut a.at, to, a.role.kind().speed * slow * nest.u * dt);
        a.walking = !matches!(went, Went::There);
        // Carriers mark the way home.
        if matches!(a.load, Some(Load::Food(_) | Load::Leaf)) && a.role == Role::Forager {
            match a.at {
                Place::Ground(x) => {
                    let i = (x.max(0.0) as usize).min(self.scent.len().saturating_sub(1));
                    for s in self.scent.iter_mut().skip(i.saturating_sub(1)).take(3) {
                        *s = (*s + 0.9 * dt).min(1.0);
                    }
                }
                Place::Tube(n, _) => nest.nodes[n].scent = (nest.nodes[n].scent + 0.25 * dt).min(1.0),
                _ => {}
            }
        }
        match went {
            Went::Moving => {}
            Went::Stuck(n) => {
                // Anyone can dig through a cave-in.
                a.walking = true;
                if let Some(r) = &mut nest.nodes[n].rubble {
                    r.left -= dt * 0.075;
                    if chance(rng, dt * 3.0) {
                        self.bits.push(Bit { x: a.pos.0, y: a.pos.1, vx: rng.random_range(-8.0..8.0), vy: rng.random_range(-8.0..2.0), life: 0.5, col: (134, 96, 64) });
                    }
                    if r.left < 0.12 {
                        nest.nodes[n].rubble = None;
                    }
                }
                nest.dirty = true;
            }
            Went::There => match step {
                Step::Dig(n) => {
                    a.timer += dt;
                    a.walking = true;
                    if chance(rng, dt * 5.0) {
                        self.bits.push(Bit { x: a.pos.0 + a.face.0 * 3.0, y: a.pos.1 - 1.0, vx: rng.random_range(-6.0..6.0), vy: rng.random_range(-9.0..0.0), life: 0.5, col: (140, 100, 66) });
                    }
                    if a.timer > 1.3 {
                        a.timer = 0.0;
                        a.plan.clear();
                        a.load = Some(Load::Dirt);
                        let u = nest.u;
                        let node = &mut nest.nodes[n];
                        if node.dug < 1.0 {
                            node.dug = (node.dug + 2.0 * u * self.growth / node.len()).min(1.0);
                        } else if let Some(r) = node.room.as_mut() {
                            r.dug = (r.dug + 0.085 * self.growth).min(1.0);
                        }
                        nest.dirty = true;
                    }
                }
                Step::Food(id) => {
                    a.timer += dt;
                    if a.timer > 0.9 {
                        a.timer = 0.0;
                        a.plan.clear();
                        if let Some(f) = self.foods.iter_mut().find(|f| f.id == id && f.drop <= 0.0) {
                            f.left -= 1.0;
                            let k = &FOODS[f.kind];
                            a.load = Some(if k.leaf { Load::Leaf } else { Load::Food(k.crumb) });
                        }
                    }
                }
                Step::Hunt => {
                    if let Some(v) = &mut self.invader {
                        v.hp -= dt;
                        a.walking = true;
                    }
                }
                Step::Rescue => {
                    a.plan.clear();
                    if let Some(i) = self.hurt.iter().position(|h| h.at == a.at) {
                        a.load = Some(Load::Friend(self.hurt.swap_remove(i).role));
                    }
                }
                Step::Scout(_) => {
                    a.plan.clear();
                    if chance(rng, 0.4) {
                        a.plan.push_back(Step::Go(Place::Ground(nest.door)));
                    }
                }
                _ => {
                    a.plan.pop_front();
                }
            },
        }
    }

    fn drop_load(&mut self, a: &mut Ant, nest: &mut Nest, rng: &mut ThreadRng) {
        let here = if let Place::Room(n, _) = a.at { nest.nodes[n].room.as_mut() } else { None };
        match (a.load.take(), here) {
            (Some(Load::Dirt), _) => {
                nest.hill = (nest.hill + 0.012).min(1.0);
                nest.dirty = true;
            }
            (Some(Load::Food(_)), _) => self.food += 1.5,
            (Some(Load::Leaf), Some(r)) if r.kind == RoomKind::Farm => r.stock = (r.stock + 1.5).min(14.0),
            (Some(Load::Leaf), _) => self.food += 1.0,
            (Some(Load::Friend(role)), _) => self.healed.push((role, a.at)),
            (Some(Load::Egg), Some(r)) => r.young.push(Young { stage: 0, age: 4.0, x: rng.random_range(0.06..0.97) }),
            (Some(Load::Meal), Some(r)) => {
                // A meal brings the young on a little.
                if let Some(y) = r.young.iter_mut().find(|y| y.stage == 1) {
                    y.age += 2.0;
                }
            }
            (Some(Load::Scrap), Some(r)) => r.stock = (r.stock + 1.0).min(22.0),
            _ => {}
        }
    }

    // ── Birds and invaders ──────────────────────────────────────────

    fn update_visitors(&mut self, nest: &mut Nest, dt: f64, rng: &mut ThreadRng) {
        let u = nest.u;
        if self.visitors && self.bird.is_none() && self.invader.is_none() && self.rain <= 0.0 && self.quake.is_none() {
            self.visitor_in -= dt;
            if self.visitor_in <= 0.0 && self.ants.len() >= 10 {
                self.visitor_in = rng.random_range(50.0..95.0);
                let night = light_at(cycle_phase(self.time_of_day, self.phase), 0.0).night > 0.6;
                if !night && chance(rng, 0.5) {
                    let off = rng.random_range(8.0..34.0) * u * if chance(rng, 0.5) { 1.0 } else { -1.0 };
                    let x = (nest.door + off).clamp(6.0 * u, (nest.w - 6.0 * u).max(6.0 * u));
                    self.bird = Some(Bird { x, up: nest.ground / u + 12.0, t: 0.0, stay: rng.random_range(9.0..15.0), dir: -off.signum(), hop_to: x, peck: 0.0 });
                } else if self.ants.iter().filter(|a| a.role == Role::Soldier).count() >= 2 {
                    let kind = [Beast::Beetle, Beast::Spider, Beast::Centipede][rng.random_range(0..3)];
                    let x = if chance(rng, 0.5) { -8.0 * u } else { nest.w + 8.0 * u };
                    let rooms: Vec<usize> = nest.all_rooms().into_iter().filter(|&i| !nest.is_queens(i)).collect();
                    let to = if rooms.is_empty() { Place::Ground(nest.door) } else { nest.face(rooms[rng.random_range(0..rooms.len())]) };
                    let hp = 9.0 + self.ants.len() as f64 * 0.14;
                    self.invader = Some(Invader { kind, at: Place::Ground(x), to, pos: (x, nest.ground), face: (1.0, 0.0), up: (0.0, -1.0), legs: 0.0, hp, wait: if kind == Beast::Spider { 9.0 } else { 0.0 } });
                }
            }
        }

        if let Some(b) = &mut self.bird {
            b.t += dt;
            let leaving = b.t > b.stay || self.rain > 0.0 || !self.visitors;
            if leaving {
                b.up += 26.0 * dt;
                b.x += b.dir * 24.0 * u * dt;
            } else if b.up > 0.0 {
                b.up = (b.up - 20.0 * dt).max(0.0);
            } else {
                // Hop after the nearest ant outside.
                let prey = self.ants.iter().filter(|a| matches!(a.at, Place::Ground(_)) && a.hp > 0.0).map(|a| a.pos.0).min_by(|p, q| (p - b.x).abs().total_cmp(&(q - b.x).abs()));
                b.peck = (b.peck - dt).max(0.0);
                if (b.hop_to - b.x).abs() < 0.5 {
                    match prey {
                        Some(p) if (p - b.x).abs() < 40.0 * u => {
                            b.dir = if p > b.x { 1.0 } else { -1.0 };
                            let reach = p - b.dir * 5.0 * u;
                            if (reach - b.x).abs() < 2.0 * u && b.peck <= 0.0 {
                                b.peck = 0.7;
                                if let Some(a) = self.ants.iter_mut().find(|a| matches!(a.at, Place::Ground(_)) && (a.pos.0 - p).abs() < 0.5) {
                                    a.hp = 0.0;
                                }
                            } else if b.peck <= 0.0 {
                                b.hop_to = b.x + (reach - b.x).clamp(-7.0 * u, 7.0 * u);
                            }
                        }
                        _ if chance(rng, dt * 1.2) => {
                            b.dir = if chance(rng, 0.5) { 1.0 } else { -1.0 };
                            b.hop_to = (b.x + b.dir * 6.0 * u).clamp(6.0 * u, (nest.w - 6.0 * u).max(6.0 * u));
                            b.peck = 0.5;
                        }
                        _ => {}
                    }
                } else {
                    b.x += (b.hop_to - b.x).clamp(-17.0 * u * dt, 17.0 * u * dt);
                }
            }
            if leaving && b.up > nest.ground / u + 14.0 {
                self.bird = None;
            }
        }

        if let Some(mut v) = self.invader.take() {
            if !nest.valid(v.at) {
                v.at = nest.rescue(v.at);
            }
            if !nest.valid(v.to) {
                v.to = Place::Ground(nest.door);
            }
            // A spider first waits in the grass near the hole.
            let lurk = v.wait > 0.0;
            let edge = nest.door + (v.pos.0 - nest.door).signum() * 17.0 * u;
            let to = if lurk { Place::Ground(edge.clamp(4.0, nest.w - 4.0)) } else { v.to };
            let fighting = self.ants.iter().filter(|a| a.role == Role::Soldier && (a.pos.0 - v.pos.0).hypot(a.pos.1 - v.pos.1) < 5.0 * u).count();
            let speed = 7.5 * u / (1.0 + fighting as f64 * 0.8);
            let went = nest.walk(&mut v.at, to, speed * dt);
            match went {
                Went::There if lurk => v.wait -= dt,
                Went::There => {
                    // On to another room.
                    let rooms: Vec<usize> = nest.all_rooms().into_iter().filter(|&i| !nest.is_queens(i)).collect();
                    if !rooms.is_empty() && chance(rng, dt * 0.5) {
                        v.to = nest.face(rooms[rng.random_range(0..rooms.len())]);
                    }
                }
                Went::Stuck(n) => {
                    if let Some(r) = &mut nest.nodes[n].rubble {
                        r.left -= dt * 0.2;
                        if r.left < 0.12 {
                            nest.nodes[n].rubble = None;
                        }
                        nest.dirty = true;
                    }
                }
                Went::Moving => {}
            }
            let (p, up, along) = nest.stand(v.at, 0.8);
            let (dx, dy) = (p.0 - v.pos.0, p.1 - v.pos.1);
            let way = dx * along.0 + dy * along.1;
            if way.abs() > 0.02 {
                v.face = (along.0 * way.signum(), along.1 * way.signum());
                v.legs += dt * 7.0;
            }
            v.up = up;
            let k = (10.0 * dt).min(1.0);
            v.pos = (v.pos.0 + dx * k, v.pos.1 + dy * k);
            // It bites whoever is in reach; soldiers can take more.
            for a in self.ants.iter_mut().filter(|a| a.role != Role::Queen && (a.pos.0 - v.pos.0).hypot(a.pos.1 - v.pos.1) < 4.5 * u) {
                if chance(rng, dt * 0.45) {
                    a.hp -= 1.0;
                }
            }
            if fighting > 0 && chance(rng, dt * 8.0) {
                self.bits.push(Bit { x: v.pos.0 + rng.random_range(-3.0..3.0) * u, y: v.pos.1 - 2.0 * u, vx: rng.random_range(-14.0..14.0), vy: rng.random_range(-14.0..0.0), life: 0.35, col: (255, 236, 170) });
            }
            if v.hp > 0.0 && self.visitors {
                self.invader = Some(v);
            } else {
                for _ in 0..16 {
                    self.bits.push(Bit { x: v.pos.0, y: v.pos.1 - 1.0, vx: rng.random_range(-18.0..18.0), vy: rng.random_range(-20.0..0.0), life: 0.8, col: (196, 120, 210) });
                }
                self.food += 6.0;
            }
        }
    }

    // ── Disasters ───────────────────────────────────────────────────

    fn update_disasters(&mut self, nest: &mut Nest, dt: f64, rng: &mut ThreadRng) {
        let u = nest.u;
        let busy = self.boot.is_some() || self.quake.is_some() || self.rain > 0.0 || self.water > 0.02;
        if self.disasters > 0 && !busy {
            self.disaster_in -= dt;
            if self.disaster_in <= 0.0 && nest.all_rooms().len() > 1 {
                self.disaster_in = if self.disasters == 1 { rng.random_range(110.0..200.0) } else { rng.random_range(35.0..70.0) };
                // Never the same thing twice in a row.
                let mut which = rng.random_range(0..3);
                if which == self.last_disaster {
                    which = (which + 1) % 3;
                }
                self.last_disaster = which;
                match which {
                    0 => {
                        let x = nest.door + rng.random_range(-16.0..16.0) * u;
                        self.boot = Some(Boot { x: x.clamp(7.0 * u, (nest.w - 8.0 * u).max(7.0 * u)), t: 0.0, done: false });
                    }
                    1 => self.start_quake(nest, rng),
                    _ => self.rain = 16.0,
                }
            }
        }

        if let Some(mut b) = self.boot.take() {
            let landed = b.t >= 2.2;
            b.t += dt;
            if b.t >= 2.2 && !landed {
                b.done = true;
                self.stomp(nest, b.x, rng);
            }
            if b.t < 4.6 {
                self.boot = Some(b);
            }
        }

        if let Some(q) = &mut self.quake {
            q.t += dt;
            if q.t < 3.0 && chance(rng, dt * 40.0) {
                // Dirt trickles from the ceilings.
                for _ in 0..10 {
                    let (x, y) = (rng.random_range(0.0..nest.w), rng.random_range(nest.ground..nest.h));
                    let i = y as usize * nest.w as usize + x as usize;
                    if self.open.get(i).is_some_and(|o| *o > 0.0) {
                        self.bits.push(Bit { x, y, vx: 0.0, vy: 6.0, life: 0.7, col: (150, 108, 72) });
                        break;
                    }
                }
            }
            if q.t > 7.0 {
                self.quake = None;
            }
        }

        // Rain fills the deepest places for a while.
        if self.rain > 0.0 {
            self.rain -= dt;
            self.water = (self.water + dt * 0.055).min(1.0);
        } else {
            self.water = (self.water - dt * 0.035).max(0.0);
        }
    }

    fn start_quake(&mut self, nest: &mut Nest, rng: &mut ThreadRng) {
        let cracks = (0..(nest.w / 28.0 / nest.u).ceil().max(2.0) as usize)
            .map(|_| {
                let (mut x, mut y) = (rng.random_range(0.0..nest.w), nest.ground);
                let lean = rng.random_range(-0.7..0.7);
                (0..rng.random_range(14..34))
                    .map(|_| {
                        x += (lean + rng.random_range(-1.4..1.4)) * nest.u;
                        y += rng.random_range(0.8..2.2) * nest.u;
                        (x, y)
                    })
                    .collect()
            })
            .collect();
        self.quake = Some(Quake { t: 0.0, cracks });
        // Outer rooms and tunnels fall in, twice over so whole arms can go.
        let rooms = nest.all_rooms().len();
        let mut lost = 0;
        for _ in 0..2 {
            for i in nest.leaves() {
                if !nest.is_queens(i) && i > 2 && lost < rooms.div_ceil(2) && chance(rng, 0.42) {
                    nest.cave_in(i);
                    if nest.nodes[i].room.is_some() {
                        lost += 1;
                        self.food *= 0.88;
                    }
                }
            }
        }
        for i in 1..nest.nodes.len() {
            if nest.nodes[i].ready() && nest.nodes[i].len() > 8.0 && chance(rng, 0.38) {
                self.block(nest, i, rng);
            }
        }
        self.crush(nest, 0.22, rng);
    }

    fn block(&self, nest: &mut Nest, i: usize, rng: &mut ThreadRng) {
        let len = nest.nodes[i].len();
        let half = (rng.random_range(2.5..5.0) * nest.u).min(len * 0.4);
        nest.nodes[i].rubble = Some(Rubble { at: len * rng.random_range(0.35..0.65), half, left: 1.0 });
        nest.dirty = true;
    }

    /// Ants caught in a cave-in: some are lost, the rest scramble out.
    fn crush(&mut self, nest: &Nest, p: f64, rng: &mut ThreadRng) {
        for a in &mut self.ants {
            if !nest.valid(a.at) && a.role != Role::Queen && chance(rng, p) {
                a.hp = 0.0;
            }
        }
    }

    fn stomp(&mut self, nest: &mut Nest, x: f64, rng: &mut ThreadRng) {
        let u = nest.u;
        let half = 8.5 * u;
        for a in self.ants.iter_mut().filter(|a| matches!(a.at, Place::Ground(q) if (q - x).abs() < half)) {
            a.hp = 0.0;
        }
        self.foods.retain(|f| (f.x - x).abs() > half);
        if let Some(b) = &mut self.bird {
            b.t = b.stay;
        }
        if (nest.door - x).abs() < half + 8.0 * u {
            nest.hill = 0.08;
        }
        // Everything shallow under the boot is squeezed shut.
        let deep = nest.ground + (nest.h - nest.ground) * 0.42;
        for i in 1..nest.nodes.len() {
            if !nest.nodes[i].ready() {
                continue;
            }
            let hit = nest.nodes[i].curve.iter().any(|p| (p.0 - x).abs() < half && p.1 < deep);
            let under = nest.nodes[i].room.as_ref().is_some_and(|r| (r.door + r.side * r.half - x).abs() < half + r.half * 0.4 && r.floor < deep);
            if under && !nest.is_queens(i) {
                nest.cave_in(i);
                self.food *= 0.85;
            } else if hit && nest.nodes[i].len() > 5.0 {
                self.block(nest, i, rng);
            }
        }
        self.crush(nest, 0.3, rng);
        for _ in 0..40 {
            let s = if chance(rng, 0.5) { 1.0 } else { -1.0 };
            self.bits.push(Bit { x: x + s * half, y: nest.ground - 1.0, vx: s * rng.random_range(4.0..34.0) * u, vy: rng.random_range(-26.0..-4.0) * u, life: rng.random_range(0.4..1.0), col: if chance(rng, 0.3) { (104, 158, 70) } else { (140, 100, 66) } });
        }
        nest.dirty = true;
    }
}

fn pos_x(a: &Ant) -> f64 {
    if let Place::Ground(x) = a.at { x } else { a.pos.0 }
}

fn new_ant(role: Role, at: Place, nest: &Nest, rng: &mut ThreadRng) -> Ant {
    let lane = if chance(rng, 0.5) { 1.0 } else { -1.0 };
    let (pos, up, _) = nest.stand(at, lane);
    Ant {
        role,
        at,
        plan: VecDeque::new(),
        load: None,
        lane,
        pos,
        face: (lane, 0.0),
        up,
        legs: rng.random_range(0.0..9.0),
        walking: false,
        timer: 0.0,
        life: rng.random_range(420.0..900.0),
        hp: if role == Role::Soldier { 3.0 } else { 1.0 },
    }
}

// ── Drawing: the ground ─────────────────────────────────────────────

/// Untouched soil: layers, stones, roots and a fossil.
fn paint_soil(nest: &Nest) -> Layer {
    let (w, h, u) = (nest.w as i32, nest.h as i32, nest.u);
    let mut out = Layer::new(w as usize, h as usize);
    let deep = nest.h - nest.ground;
    const BANDS: &[(f64, Rgb)] = &[(0.10, (92, 62, 40)), (0.38, (134, 92, 58)), (0.66, (116, 76, 52)), (0.88, (98, 68, 54)), (9.0, (74, 58, 58))];
    for y in 0..h {
        for x in 0..w {
            let (xs, ys) = (x as f64 / u, y as f64 / u);
            let d = (y as f64 - nest.base(x as f64)) / deep + 0.07 * (vnoise1(xs * 0.05, nest.seed + 1) - 0.5) + 0.03 * (vnoise1(xs * 0.2, nest.seed + 2) - 0.5);
            let base = BANDS.iter().find(|b| d < b.0).map_or((74, 58, 58), |b| b.1);
            let k = 0.84 + 0.18 * vnoise2(xs * 0.16, ys * 0.35, nest.seed + 3) + 0.14 * hash(x, y, 4);
            let mut c = scale(base, k);
            let speck = hash(x, y, 5);
            if speck > 0.985 {
                c = scale((168, 146, 120), 0.9);
            } else if speck < 0.012 {
                c = scale(c, 0.7);
            }
            out.set(x, y, c);
        }
    }
    // Stones, lit from above.
    for i in 0..(nest.w * deep / (u * u) / 480.0) as i32 {
        let (cx, cy) = (nest.w * hash(i, 1, nest.seed), nest.ground + deep * (0.16 + 0.8 * hash(i, 2, nest.seed)));
        let r = u * (1.3 + 2.4 * hash(i, 3, nest.seed).powi(2));
        let col = [(136, 130, 126), (152, 138, 120), (116, 114, 122)][(hash(i, 4, nest.seed) * 3.0) as usize % 3];
        for y in (cy - r) as i32..=(cy + r) as i32 {
            for x in (cx - r * 1.6) as i32..=(cx + r * 1.6) as i32 {
                let (dx, dy) = ((x as f64 - cx) / (r * 1.5), (y as f64 - cy) / r);
                if dx.hypot(dy) < 1.0 {
                    out.set(x, y, scale(col, 0.82 - 0.30 * dy + 0.10 * hash(x, y, 6)));
                }
            }
        }
    }
    // Roots.
    for i in 0..(nest.w / u / 16.0) as i32 {
        let mut x = nest.w * hash(i, 5, nest.seed);
        let mut y = nest.base(x) + 1.0;
        for s in 0..(deep * (0.10 + 0.20 * hash(i, 6, nest.seed))) as i32 {
            x += (hash(s, i, nest.seed + 7) - 0.5) * 1.8;
            y += 1.0;
            out.set(x as i32, y as i32, scale((176, 142, 98), 0.95 - 0.012 * s as f64));
        }
    }
    // A coiled fossil and an old bone.
    let (fx, fy) = (nest.w * (0.12 + 0.76 * hash(1, 8, nest.seed)), nest.ground + deep * 0.80);
    for i in 0..90 {
        let t = i as f64 / 90.0;
        let (a, r) = (t * TAU * 2.4, (0.6 + 4.6 * t) * u);
        out.set((fx + a.cos() * r) as i32, (fy + a.sin() * r) as i32, scale((206, 188, 158), if i % 6 < 4 { 1.0 } else { 0.72 }));
    }
    let (bx, by) = (nest.w * (0.10 + 0.8 * hash(1, 9, nest.seed)), nest.ground + deep * 0.55);
    for i in 0..(9.0 * u) as i32 {
        out.set((bx + i as f64) as i32, (by + i as f64 * 0.3) as i32, (222, 212, 190));
        if i < (2.0 * u) as i32 || i >= (7.0 * u) as i32 {
            out.set((bx + i as f64) as i32, (by + i as f64 * 0.3) as i32 + 1, (222, 212, 190));
            out.set((bx + i as f64) as i32, (by + i as f64 * 0.3) as i32 - 1, (222, 212, 190));
        }
    }
    out
}

/// The soil with the nest cut into it, shaded for depth.
fn paint_ground(nest: &Nest, soil: &Layer, open: &[f32], room: &[u8]) -> Layer {
    let (w, h) = (nest.w as i32, nest.h as i32);
    let mut out = Layer::new(w as usize, h as usize);
    let at = |x: i32, y: i32| if x < 0 || y < 0 || x >= w || y >= h { 0.0 } else { open[(y * w + x) as usize] };
    let tints = [RoomKind::Queen, RoomKind::Nursery, RoomKind::Pantry, RoomKind::Farm, RoomKind::Rubbish].map(|k| room_look(k).2);
    for x in 0..w {
        let (top, base) = (nest.surface(x as f64), nest.base(x as f64));
        for y in top as i32..h {
            let i = (y * w + x) as usize;
            let dirt = soil.pix[i];
            let o = open[i] as f64;
            let col = if o > 0.0 {
                // The back wall: darker further in, shadowed under the roof.
                let back = if room[i] > 0 { tints[room[i] as usize - 1] } else { mix(scale(dirt, 0.42), (30, 20, 20), 0.35) };
                let mut c = scale(back, 0.92 - 0.10 * (o / (3.0 * nest.u)).min(1.0) + 0.10 * hash(x, y, 10));
                if at(x, y - 1) <= 0.0 || at(x, y - 2) <= 0.0 {
                    c = scale(c, 0.55);
                } else if at(x, y + 1) <= 0.0 {
                    c = mix(c, dirt, 0.40);
                }
                c
            } else if at(x, y - 1) > 0.0 {
                scale(dirt, 1.26) // floors catch the light
            } else if at(x, y + 1) > 0.0 || at(x - 1, y) > 0.0 || at(x + 1, y) > 0.0 {
                scale(dirt, 0.74)
            } else if (y as f64) < base - 0.5 {
                scale((156, 112, 72), 0.80 + 0.34 * hash(x, y, 11)) // the anthill
            } else {
                dirt
            };
            out.set(x, y, col);
        }
    }
    out
}

// ── Drawing: creatures ──────────────────────────────────────────────

/// Draw letters as pixels standing at `feet`, turned to any of 4 ways, with
/// a dark edge so neighbours stay apart.
fn sprite(c: &mut Canvas, rows: &[&str], feet: (f64, f64), face: (f64, f64), up: (f64, f64), k: f64, ink: impl Fn(u8) -> Option<Rgb>) {
    let snap = |v: (f64, f64)| {
        if v.0.abs() > v.1.abs() { (v.0.signum(), 0.0) } else { (0.0, v.1.signum()) }
    };
    let up = snap(up);
    // Forward is square to up, on the side it is facing.
    let side = if face.0 * -up.1 + face.1 * up.0 >= 0.0 { 1.0 } else { -1.0 };
    let dir = (-up.1 * side, up.0 * side);
    let (w, h) = (rows[0].len() as f64, rows.len() as f64);
    let reach = ((w / 2.0).hypot(h) * k).ceil() as i32 + 1;
    let (x0, y0) = (feet.0.round(), feet.1.round());
    let mut dots = Vec::new();
    for y in y0 as i32 - reach..=y0 as i32 + reach {
        for x in x0 as i32 - reach..=x0 as i32 + reach {
            let (dx, dy) = (x as f64 - x0, y as f64 - y0);
            let a = (dx * dir.0 + dy * dir.1) / k + w / 2.0;
            let b = (dx * up.0 + dy * up.1) / k + 0.5;
            if a < 0.0 || a >= w || b < 0.0 || b >= h {
                continue;
            }
            if let Some(col) = ink(rows[rows.len() - 1 - b as usize].as_bytes()[a as usize]) {
                dots.push((x, y, col));
            }
        }
    }
    for &(x, y, _) in &dots {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            c.blend(x + dx, y + dy, (18, 12, 14), 0.30);
        }
    }
    for (x, y, col) in dots {
        c.set(x, y, col);
    }
}

const BEETLE: [&[&str]; 2] = [&["..bbbbb...", ".bsbbsbbhj", "bbbbbbbbhh", ".l..l..l.."], &["..bbbbb...", ".bsbbsbbhj", "bbbbbbbbhh", "..l..l..l."]];
const SPIDER: [&[&str]; 2] = [&[".l..l.l..l.", "l.lbbbl.l.l", "l.bbsbbhh.l", "l..bbb.eh.l", "l.l.....l.l"], &["l..l...l..l", "l.lbbbl.l.l", ".lbbsbbhhl.", ".l.bbb.eh.l", ".l.l...l.l."]];
const CENTIPEDE: [&[&str]; 2] = [&[".bbsbbsbbsbbh.", "bbbsbbsbbsbbhj", "l.l.l.l.l.l..."], &[".bbsbbsbbsbbh.", "bbbsbbsbbsbbhj", ".l.l.l.l.l.l.."]];
const BIRD: &[&str] = &["......bbb..", ".....bbbkb.", "t....bbbbyy", "tt.bbbbbb..", ".tbbdddbww.", "..bbddbbww.", "...bbbwww..", ".....l.l...", ".....l.l..."];
const BIRD_PECK: &[&str] = &["t..........", "tt.bbbbb...", ".tbbdddbb..", "..bbddbbbb.", "...bbwwbbkb", ".....l.lbbb", ".....l.l.yy"];

fn load_ink(l: Load) -> Rgb {
    match l {
        Load::Dirt => (176, 128, 84),
        Load::Food(c) => c,
        Load::Leaf => (122, 206, 82),
        Load::Egg => (255, 252, 240),
        Load::Meal => (250, 208, 110),
        Load::Scrap => (140, 132, 120),
        Load::Friend(r) => r.kind().body,
    }
}

impl AntColonyMode {
    fn paint(&self, nest: &Nest) -> Canvas {
        let (w, u, t) = (nest.w as i32, nest.u, self.time);
        let k = u.round().max(1.0);
        let storm = smoothstep(0.0, 2.0, self.rain);
        let lt = light_at(cycle_phase(self.time_of_day, self.phase), storm);
        let outside = |c: Rgb| mix(lt.pal.lit(c), c, 0.25);
        let mut c = Canvas::from_layer(&self.sky);
        paint_night_stars(&mut c, nest.ground as i32, t, lt.night * (1.0 - storm));
        paint_clouds(&mut c, &self.clouds, nest.ground as i32, &lt.pal);
        c.stamp(&self.ground);

        // Water standing in the deepest tunnels.
        if self.water > 0.0 {
            let line = nest.h - self.water * (nest.h - nest.ground) * 0.45;
            for y in line as i32..nest.h as i32 {
                for x in 0..w {
                    if self.open[(y * w + x) as usize] > 0.0 && y as f64 >= line + 0.6 * (x as f64 * 0.4 + t * 2.5).sin() {
                        let top = (y as f64) < line + 1.2;
                        c.blend(x, y, if top { (170, 214, 244) } else { (52, 108, 176) }, if top { 0.85 } else { 0.68 });
                    }
                }
            }
        }
        if self.trails {
            for n in nest.nodes.iter().skip(1).filter(|n| n.alive && n.scent > 0.03) {
                for (i, p) in n.curve.iter().enumerate().step_by(3) {
                    let beat = 0.7 + 0.3 * (t * 3.0 + i as f64 * 0.3).sin();
                    c.put(p.0, p.1, (196, 236, 110), (n.scent * 0.8).min(0.5) * beat);
                }
            }
        }
        for n in nest.nodes.iter().filter(|n| n.alive && n.open >= 1.0) {
            if let Some(r) = n.room.as_ref().filter(|r| r.done()) {
                self.paint_room(&mut c, nest, r);
            }
        }

        self.paint_surface(&mut c, nest, &outside);
        if let Some(v) = &self.invader {
            let step = (v.legs as usize) % 2;
            let (rows, body, stripe) = match v.kind {
                Beast::Beetle => (BEETLE[step], (74, 62, 150), (134, 124, 222)),
                Beast::Spider => (SPIDER[step], (92, 80, 92), (214, 70, 70)),
                Beast::Centipede => (CENTIPEDE[step], (206, 92, 52), (120, 44, 34)),
            };
            sprite(&mut c, rows, v.pos, v.face, v.up, k, |q| match q {
                b'b' => Some(body),
                b's' => Some(stripe),
                b'h' => Some(scale(body, 1.25)),
                b'j' | b'e' => Some((250, 226, 120)),
                b'l' => Some(scale(body, 0.75)),
                _ => None,
            });
        }
        // Queen first, so her helpers stand in front of her.
        for a in self.ants.iter().filter(|a| a.role == Role::Queen).chain(self.ants.iter().filter(|a| a.role != Role::Queen)) {
            let kind = a.role.kind();
            let out = matches!(a.at, Place::Ground(_));
            let light = |c: Rgb| if out { mix(outside(c), c, 0.35) } else { c };
            let step = if a.walking { a.legs as usize % 2 } else { 0 };
            // The queen's body swells as an egg comes.
            let pulse = if a.role == Role::Queen { 0.12 * (t * 2.0).sin().max(0.0) } else { 0.0 };
            let size = if a.role == Role::Queen { k.min((nest.w / 40.0).max(0.6)) } else { k };
            sprite(&mut c, kind.looks[step], a.pos, a.face, a.up, size, |q| {
                let col = match q {
                    b'b' => scale(kind.body, 1.0 + pulse),
                    b's' => scale(kind.body, 0.66 + pulse),
                    b't' => scale(kind.body, 0.62),
                    b'h' => kind.head,
                    b'j' => (246, 226, 190),
                    b'l' => scale(kind.body, 0.66),
                    _ => return None,
                };
                Some(light(col))
            });
            if let Some(l) = a.load {
                // Held up in front of the head.
                let reach = kind.looks[0][0].len() as f64 * 0.5 * k + 0.5;
                let (x, y) = (a.pos.0 + a.face.0 * reach + a.up.0 * 1.5 * k, a.pos.1 + a.face.1 * reach + a.up.1 * 1.5 * k);
                let r = (1.6 * k).round().max(2.0) as i32;
                for dy in 0..r {
                    for dx in 0..r {
                        c.set(x.round() as i32 + dx - r / 2, y.round() as i32 + dy - r / 2, light(scale(load_ink(l), 1.0 - 0.14 * dy as f64)));
                    }
                }
            }
        }

        for h in &self.hurt {
            // On its back, legs twitching.
            let kind = h.role.kind();
            let up = (-h.up.0, -h.up.1);
            let feet = (h.pos.0 + h.up.0 * 2.0 * k, h.pos.1 + h.up.1 * 2.0 * k);
            sprite(&mut c, kind.looks[(t * 3.0) as usize % 2], feet, h.face, up, k, |q| match q {
                b'l' => Some(scale(kind.body, 0.62)),
                b'.' => None,
                _ => Some(scale(kind.body, 0.72)),
            });
        }
        for b in &self.bits {
            c.put(b.x, b.y, b.col, (b.life * 3.0).min(1.0));
        }
        if let Some(q) = &self.quake {
            let show = smoothstep(0.0, 0.8, q.t) * (1.0 - smoothstep(4.0, 7.0, q.t));
            for line in &q.cracks {
                let n = (line.len() as f64 * smoothstep(0.0, 1.6, q.t)) as usize;
                for p in line[..n].windows(2) {
                    let steps = (p[1].0 - p[0].0).abs().max(p[1].1 - p[0].1).ceil().max(1.0);
                    for s in 0..steps as i32 {
                        let q = s as f64 / steps;
                        let (x, y) = (p[0].0 + (p[1].0 - p[0].0) * q, p[0].1 + (p[1].1 - p[0].1) * q);
                        c.put(x, y, (22, 14, 14), 0.9 * show);
                        c.put(x + 1.0, y, (22, 14, 14), 0.5 * show);
                    }
                }
            }
        }
        self.paint_boot(&mut c, nest);
        if self.rain > 0.0 {
            for i in 0..(nest.w * 0.9) as i32 {
                let x = nest.w * hash(i, 1, 12);
                let fall = (hash(i, 2, 12) + t * (1.9 + 0.5 * hash(i, 3, 12))).fract();
                let y = fall * nest.surface(x);
                for d in 0..(2.0 * u).max(1.0) as i32 {
                    c.put(x, y - d as f64, (168, 196, 230), 0.55);
                }
            }
        }
        self.shake(&mut c);
        c
    }

    fn shake(&self, c: &mut Canvas) {
        let quake = self.quake.as_ref().map_or(0.0, |q| 1.0 - smoothstep(2.0, 3.2, q.t));
        let boot = self.boot.as_ref().filter(|b| b.done).map_or(0.0, |b| 1.0 - smoothstep(2.2, 2.7, b.t));
        let force = (quake.max(boot) * 2.4 * self.nest.as_ref().map_or(1.0, |n| n.u)).round();
        if force < 1.0 {
            return;
        }
        let (dx, dy) = ((force * (self.time * 41.0).sin()).round() as i32, (force * 0.6 * (self.time * 53.0).sin()).round() as i32);
        let old = c.pix.clone();
        let (w, h) = (c.w as i32, c.h as i32);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = ((x + dx).clamp(0, w - 1), (y + dy).clamp(0, h - 1));
                c.pix[(y * w + x) as usize] = old[(sy * w + sx) as usize];
            }
        }
    }

    fn paint_room(&self, c: &mut Canvas, nest: &Nest, r: &Room) {
        let (u, t) = (nest.u, self.time);
        let wide = r.half * 2.0;
        let x_at = |k: f64| r.door + r.side * wide * k;
        // A heap of bits, highest in the middle.
        let heap = |c: &mut Canvas, full: f64, inks: &[Rgb]| {
            for i in 0..(wide * 0.8) as i32 {
                let q = i as f64 / (wide * 0.8);
                let tall = r.tall * 0.62 * full * (q * PI).sin().powf(0.7) * (0.75 + 0.5 * hash(i, 1, 13));
                let x = x_at(0.12 + 0.78 * q);
                for d in 0..tall.round() as i32 {
                    let ink = inks[(hash(x as i32, d, 14) * inks.len() as f64) as usize % inks.len()];
                    c.put(x, r.floor - d as f64, scale(ink, 0.78 + 0.3 * hash(d, x as i32, 15)), 1.0);
                }
            }
        };
        match r.kind {
            RoomKind::Pantry => {
                let share = self.food / (40.0 * nest.rooms(RoomKind::Pantry).count().max(1) as f64);
                heap(c, share.clamp(0.0, 1.0), &[(238, 190, 92), (226, 92, 78), (250, 232, 176), (206, 148, 76), (150, 190, 82)]);
            }
            RoomKind::Rubbish => {
                heap(c, (r.stock / 22.0).min(1.0) * 0.8, &[(128, 120, 108), (100, 92, 84), (150, 138, 116), (92, 104, 82)]);
                // The beetle that lives here.
                let q = 0.5 + 0.34 * (t * 0.35).sin();
                let face = (r.side * (t * 0.35).cos().signum(), 0.0);
                sprite(c, &[".bb.", "bbbh", "l.l."], (x_at(q), r.floor), face, (0.0, -1.0), u.round().max(1.0), |k| match k {
                    b'b' => Some((62, 150, 132)),
                    b'h' => Some((36, 84, 80)),
                    b'l' => Some((28, 50, 50)),
                    _ => None,
                });
            }
            RoomKind::Farm => {
                for i in 0..(wide * 0.84) as i32 {
                    let x = x_at(0.08) + r.side * i as f64;
                    let k = (r.stock / 8.0).min(1.0);
                    let ink = mix((86, 66, 46), (92, 160, 66), if hash(i, 2, 16) < 0.25 + 0.7 * k { 0.9 } else { 0.1 });
                    c.put(x, r.floor, ink, 1.0);
                    if hash(i, 3, 16) < k * 0.6 {
                        c.put(x, r.floor - 1.0, scale(ink, 1.15), 1.0);
                    }
                }
                for i in 0..r.ripe.ceil() as i32 {
                    let x = x_at(0.12 + 0.76 * (i as f64 * 0.618).fract());
                    let size = (r.ripe - i as f64).min(1.0);
                    let tall = ((1.5 + 2.6 * hash(i, 4, 16)) * u * size).round();
                    for d in 1..=tall as i32 {
                        c.put(x, r.floor - d as f64, (232, 222, 206), 1.0);
                    }
                    let cap = (1.4 * u * size).round() as i32;
                    for dx in -cap..=cap {
                        c.put(x + dx as f64, r.floor - tall - 1.0, if dx == 0 { (255, 214, 200) } else { (222, 118, 104) }, 1.0);
                    }
                    c.put(x, r.floor - tall - 2.0, (236, 142, 126), size);
                }
            }
            _ => {}
        }
        for (i, y) in r.young.iter().enumerate() {
            let x = x_at(0.08 + 0.84 * y.x);
            let lift = if i % 3 == 2 { 1.6 * u } else { 0.0 };
            let foot = r.floor - lift.round();
            let (len, tall, col) = match y.stage {
                0 => (1.4, 1.0, (252, 250, 238)),
                1 => (2.8, 1.6, (250, 232, 190)),
                _ => (3.2, 2.0, (214, 178, 118)),
            };
            let wig = if y.stage == 1 { ((t * 3.0 + i as f64).sin() * 0.7).round() } else { 0.0 };
            for dx in 0..(len * u).round().max(1.0) as i32 {
                for dy in 0..(tall * u).round().max(1.0) as i32 {
                    let ring = if y.stage == 1 && dx % 2 == 1 { 0.86 } else { 1.0 };
                    let bend = if dx == 0 { wig } else { 0.0 };
                    c.put(x + dx as f64, foot - dy as f64 + bend.min(0.0), scale(col, ring * (0.86 + 0.14 * dy as f64)), 1.0);
                }
            }
        }
    }

    fn paint_surface(&self, c: &mut Canvas, nest: &Nest, light: &impl Fn(Rgb) -> Rgb) {
        let (u, t) = (nest.u, self.time);
        // Grass and flowers; bare on the anthill.
        for x in 0..nest.w as i32 {
            let xf = x as f64;
            let base = nest.base(xf);
            if base - nest.surface(xf) > 0.8 || (xf - nest.door).abs() < 4.0 * u {
                continue;
            }
            let green = mix((84, 146, 58), (124, 178, 72), hash(x, 1, 17));
            c.set(x, base as i32, light(green));
            c.set(x, base as i32 + 1, light(scale(green, 0.68)));
            let tall = (hash(x, 2, 17) * 4.0 * u) as i32;
            let lean = (t * 1.4 + xf * 0.14).sin() * 0.7;
            for d in 1..=tall {
                c.put(xf + lean * d as f64 / tall as f64, base - d as f64, light(scale(green, 0.82 + 0.10 * d as f64)), 0.95);
            }
            if hash(x, 3, 17) > 0.955 {
                let top = base - (4.0 + 3.0 * hash(x, 4, 17)) * u;
                for d in top as i32..base as i32 {
                    c.put(xf, d as f64, light((92, 150, 64)), 1.0);
                }
                let petal = [(255, 246, 240), (250, 206, 80), (236, 120, 170)][(hash(x, 5, 17) * 3.0) as usize % 3];
                c.disk(xf + lean, top, 1.3 * u, light(petal), 1.0);
                c.put(xf + lean, top, light((250, 190, 60)), 1.0);
            }
        }
        if self.trails {
            for (x, s) in self.scent.iter().enumerate().filter(|(x, s)| **s > 0.04 && x % 2 == 0) {
                c.put(x as f64, nest.surface(x as f64), (206, 244, 120), (s * 0.9).min(0.75) * (0.75 + 0.25 * (t * 4.0 + x as f64 * 0.4).sin()));
            }
        }
        // Food, eaten from the outside in.
        for f in &self.foods {
            let kind = &FOODS[f.kind];
            let (fw, fh) = (kind.rows[0].len() as f64, kind.rows.len() as f64);
            let k = u.max(0.7);
            let left = (f.left / f.full).clamp(0.0, 1.0);
            let (w, h) = ((fw * k).round() as i32, (fh * k).round() as i32);
            let y1 = (nest.surface(f.x) - f.drop) as i32;
            for py in 0..h {
                for px in 0..w {
                    let (sx, sy) = (((px as f64 + 0.5) / k) as usize, ((py as f64 + 0.5) / k) as usize);
                    let Some(ink) = kind.rows.get(sy).and_then(|r| r.as_bytes().get(sx)).and_then(|q| food_ink(*q)) else { continue };
                    let far = ((sx as f64 + 0.5) / fw - 0.5).hypot((sy as f64 + 0.5) / fh - 1.0) / 1.12;
                    if far * 0.75 + 0.25 * hash(sx as i32, sy as i32, f.id) > left * 1.02 + 0.02 {
                        continue;
                    }
                    c.set(f.x as i32 - w / 2 + px, y1 - h + py, mix(light(ink), ink, 0.4));
                }
            }
        }
        if let Some(b) = &self.bird {
            let y = nest.surface(b.x) - b.up * u;
            let ink = |q: u8| {
                Some(light(match q {
                    b'b' => (74, 116, 190),
                    b'd' => (50, 82, 146),
                    b't' => (44, 66, 116),
                    b'w' => (240, 226, 206),
                    b'k' => (16, 16, 24),
                    b'y' => (246, 184, 60),
                    b'l' => (210, 140, 60),
                    _ => return None,
                }))
            };
            let k = u * (nest.w / u / 60.0).clamp(0.7, 1.15);
            let hop = if (b.hop_to - b.x).abs() > 0.5 { ((b.hop_to - b.x).abs() * 0.8 / u).sin().abs() * 2.0 * u } else { 0.0 };
            let rows = if b.up <= 0.0 && b.peck > 0.25 { BIRD_PECK } else { BIRD };
            sprite(c, if b.up > 1.0 { &BIRD[..7] } else { rows }, (b.x, y - 1.0 - hop), (b.dir, 0.0), (0.0, -1.0), k, ink);
            if b.up > 1.0 {
                // Wings on a sine, as in the other modes.
                let s = (t * 13.0).sin();
                for i in 0..(8.0 * k) as i32 {
                    let q = i as f64 / (8.0 * k);
                    for d in 0..(2.4 * k * (1.0 - q * 0.6)).ceil() as i32 {
                        c.put(b.x - b.dir * (i as f64 * 0.6 + d as f64), y - 4.0 * k - s * q * 7.0 * k + d as f64 * 0.5, light(scale((62, 98, 170), 1.1 - 0.3 * q)), 1.0);
                    }
                }
            }
        }
    }

    fn paint_boot(&self, c: &mut Canvas, nest: &Nest) {
        let Some(b) = &self.boot else { return };
        let u = nest.u;
        let half = 8.0 * u;
        let floor = nest.base(b.x) + 1.0;
        // A growing shadow gives the ants a moment to run.
        let warn = smoothstep(0.0, 1.9, b.t) * (1.0 - smoothstep(3.0, 3.8, b.t));
        for dx in -(half * 1.2) as i32..=(half * 1.2) as i32 {
            let x = b.x + dx as f64;
            for d in -2..3 {
                c.put(x, nest.surface(x) + d as f64, (8, 8, 14), 0.62 * warn * (1.0 - (dx as f64 / half / 1.25).abs()).max(0.0).sqrt());
            }
        }
        let up = if b.t < 2.2 { (1.0 - smoothstep(1.85, 2.2, b.t)) * (nest.ground + 14.0 * u) } else { smoothstep(3.0, 4.5, b.t) * (nest.ground + 14.0 * u) };
        let sole = floor - up;
        for y in 0..=sole.max(-1.0) as i32 {
            let h = (sole - y as f64) / u;
            // Heel at the left, toe at the right, leg going up.
            let (a, z) = if h < 2.0 { (-8.0, 8.0) } else if h < 7.5 { (-7.0, 7.6 - (h - 2.0) * 0.55) } else { (-7.0, 1.6) };
            for x in (b.x + a * u) as i32..=(b.x + z * u) as i32 {
                let q = (x as f64 - b.x) / u;
                let col = if h < 2.0 {
                    if (q * 0.8).rem_euclid(1.0) < 0.3 && h < 1.0 { (30, 26, 26) } else { (54, 46, 44) }
                } else if h < 14.0 {
                    let lace = q > 0.0 && q < 2.4 && h > 6.5 && (h * 0.6).fract() < 0.4;
                    if lace { (236, 220, 180) } else { scale((158, 92, 50), 1.12 - 0.05 * (q + 7.0) + 0.08 * hash(x, y, 18)) }
                } else {
                    scale((62, 84, 134), 1.1 - 0.06 * (q + 7.0) + 0.08 * hash(x, y, 19))
                };
                c.set(x, y, col);
            }
        }
    }
}

impl Mode for AntColonyMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if width < 14 || height < 8 {
            return;
        }
        if self.dims != (width, height) || self.nest.is_none() {
            self.dims = (width, height);
            self.setup(width, height);
        }
        let Some(mut nest) = self.nest.take() else { return };
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.phase = (self.phase + dt / DAY).fract();
        let mut rng = rand::rng();

        self.update_colony(&mut nest, dt, &mut rng);
        self.update_disasters(&mut nest, dt, &mut rng);
        self.update_visitors(&mut nest, dt, &mut rng);
        self.update_ants(&mut nest, dt, &mut rng);
        for b in &mut self.bits {
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            b.vy += 34.0 * nest.u * dt;
            b.life -= dt;
        }
        self.bits.retain(|b| b.life > 0.0);

        drift_clouds(&mut self.clouds, dt, 1.5, width as usize, nest.ground as i32);
        self.sky_in -= dt;
        if self.sky_in <= 0.0 {
            self.sky_in = 0.25;
            let lt = light_at(cycle_phase(self.time_of_day, self.phase), smoothstep(0.0, 2.0, self.rain));
            let mut sky = Layer::new(nest.w as usize, nest.h as usize);
            paint_day_sky(&mut sky, (nest.ground + 4.0 * nest.u) as i32, &lt, if self.rain > 0.0 { 0.2 } else { 1.0 });
            self.sky = sky;
        }
        self.redraw_in -= dt;
        if self.redraw_in <= 0.0 && (nest.dirty || self.open.len() != (nest.w * nest.h) as usize) {
            let (open, room) = nest.hollow();
            self.ground = paint_ground(&nest, &self.soil, &open, &room);
            self.open = open;
            nest.dirty = false;
            self.redraw_in = 0.12;
        }
        self.nest = Some(nest);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        match &self.nest {
            Some(n) if self.dims == (width, height) => self.paint(n).to_half_blocks(),
            _ => blank(width as usize, height as usize),
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("start", "Start with", STARTS, self.start),
            Param::choice("time", "Time of day", CYCLE_TIMES, self.time_of_day),
            Param::slider("size", "Colony size", 15.0, 105.0, 10.0, self.size),
            Param::slider("growth", "Growth speed", 0.5, 4.0, 0.5, self.growth),
            Param::choice("disasters", "Disasters", DISASTERS, self.disasters),
            Param::toggle("visitors", "Birds and invaders", self.visitors),
            Param::toggle("trails", "Show scent trails", self.trails),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        let pick = |n: usize| (value.max(0.0) as usize).min(n - 1);
        match id {
            "start" => {
                self.start = pick(STARTS.len());
                self.nest = None;
            }
            "time" => {
                self.time_of_day = pick(CYCLE_TIMES.len());
                self.sky_in = 0.0;
            }
            "size" => self.size = value.clamp(15.0, 105.0),
            "growth" => self.growth = value.clamp(0.5, 4.0),
            "disasters" => {
                self.disasters = pick(DISASTERS.len());
                self.disaster_in = self.disaster_in.min(if self.disasters == 2 { 20.0 } else { 120.0 });
            }
            "visitors" => self.visitors = value >= 0.5,
            "trails" => self.trails = value >= 0.5,
            _ => {}
        }
    }
}
