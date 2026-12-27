// ===== src/modes/factory_supply_run.rs =====
//
// A factory builds one thing at a time, and small bots carry in the parts.
//
// One shift: the lights come on at one side and its door opens. Bots roll
// out, catch a part from the chute, cross the floor and hand it to the
// crane, which adds it to the product. A finished product is shipped out of
// the far door, and the next shift starts from that side.
//
// Between the bots and the crane are the traps. Every trap goes round
// Safe -> Warn (its lamp blinks amber) -> Active (red), and an active one
// always stops a bot that touches it: the press, steam and saw break it, it
// falls down the hatch, and the magnet carries it off. Careful bots (blue)
// go when there is time to get across, but get impatient. Brave ones (red)
// cut it fine, follow each other in, and now and then just run for it.
//
// Positions along the lane are kept as `u`, counted from the side the shift
// starts on, so the same code runs in both directions (`x_at` turns it into
// a column). Large windows draw the same world with bigger pixels.
//
// Settings: number of bots, trap speed, and a switch for each trap.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, hash, mix, scale, smoothstep, Canvas, Layer, Rgb};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::TAU;

/// Trips needed for each of a product's six pieces.
const LOADS: usize = 2;
const PIECES: usize = 6;
const WARN: f64 = 0.9;
const ACTIVE: f64 = 1.1;
const LOAD_SECS: f64 = 0.9;
const LIFT_SECS: f64 = 1.1;
const JUMP_SECS: f64 = 0.75;
const FALL_SECS: f64 = 0.8;
/// How long the magnet is away with a bot, there and back.
const HAUL_SECS: f64 = 3.4;
/// Room one trap needs, with a waiting place beside it.
const TRAP_ROOM: f64 = 17.0;

// ── Products ────────────────────────────────────────────────────────
// Letters are pieces a-f, put on in order. Capitals are the same piece in
// its second colour.

struct Product {
    rows: &'static [&'static str],
    order: &'static str,
    cols: [(Rgb, Rgb); PIECES],
}

const PRODUCTS: [Product; 4] = [
    // Rocket
    Product {
        rows: &[
            "......aa......",
            ".....aaaa.....",
            ".....aAaa.....",
            "....aaaaaa....",
            "....bbbbbb....",
            "....bccccb....",
            "....bcCccb....",
            "....bccccb....",
            "....bbbbbb....",
            "....dddddd....",
            "....dDDDDd....",
            "...eddddddf...",
            "..eeddddddff..",
            ".eeedDDDDdfff.",
            "eEeeddddddffFf",
        ],
        order: "defbca",
        cols: [
            ((226, 62, 60), (255, 150, 140)),
            ((226, 230, 236), (190, 196, 206)),
            ((70, 190, 250), (200, 240, 255)),
            ((206, 212, 222), (226, 62, 60)),
            ((226, 62, 60), (160, 36, 44)),
            ((226, 62, 60), (160, 36, 44)),
        ],
    },
    // Car
    Product {
        rows: &[
            ".......cccccc.......",
            "fff...cCCcCCCc......",
            ".f...cCCCcCCCCc.....",
            "aaaaaaaaabbbbbbbbb..",
            "aAAAAAAAabbbbbbbbBB.",
            "aaaaaaaaabbbbbbbbbbb",
            "aaaddddaaabbbeeeebbb",
            "..ddDDdd....eeEEee..",
            "..ddDDdd....eeEEee..",
            "...dddd......eeee...",
        ],
        order: "deabcf",
        cols: [
            ((250, 186, 40), (255, 226, 130)),
            ((250, 186, 40), (255, 250, 210)),
            ((240, 160, 30), (130, 210, 250)),
            ((44, 46, 56), (196, 200, 210)),
            ((44, 46, 56), (196, 200, 210)),
            ((226, 70, 50), (160, 40, 40)),
        ],
    },
    // Robot
    Product {
        rows: &[
            "......A.......",
            "....aaaaaa....",
            "....aAaaAa....",
            "....aaaaaa....",
            "......bb......",
            "eebbbbbbbbbbff",
            "eebbBBBBBBbbff",
            "ee.bBccccBb.ff",
            "ee.bBcCCcBb.ff",
            "ee.bbbbbbbb.ff",
            "EE..bbbbbb..FF",
            "....dd..dd....",
            "....dd..dd....",
            "...ddd..ddd...",
            "...DDD..DDD...",
        ],
        order: "dbefca",
        cols: [
            ((120, 214, 170), (255, 236, 120)),
            ((70, 176, 140), (44, 120, 104)),
            ((250, 120, 90), (255, 230, 150)),
            ((120, 214, 170), (54, 96, 96)),
            ((120, 214, 170), (250, 190, 70)),
            ((120, 214, 170), (250, 190, 70)),
        ],
    },
    // Submarine
    Product {
        rows: &[
            "........cC..........",
            "........c...........",
            ".......cccc.........",
            ".......cccc.........",
            "f...aaaaabbbbbb.....",
            "ff.aaaaaabbbbbbbb...",
            "ffaaaeeaabbddbbbbb..",
            "FFaaeEEeabdDDdbbbbB.",
            "ffaaaeeaabbddbbbbb..",
            "ff.aaaaaabbbbbbbb...",
            "f...aaaaabbbbbb.....",
        ],
        order: "abfedc",
        cols: [
            ((244, 126, 168), (255, 190, 210)),
            ((244, 126, 168), (255, 246, 190)),
            ((206, 84, 136), (180, 230, 250)),
            ((250, 226, 120), (120, 220, 250)),
            ((250, 226, 120), (120, 220, 250)),
            ((150, 90, 190), (250, 226, 120)),
        ],
    },
];

impl Product {
    fn piece(ch: u8) -> usize {
        (ch.to_ascii_lowercase() - b'a') as usize
    }

    fn colour(&self, ch: u8) -> Rgb {
        let (a, b) = self.cols[Self::piece(ch)];
        if ch.is_ascii_uppercase() { b } else { a }
    }

    fn width(&self) -> i32 {
        self.rows[0].len() as i32
    }

    /// Left, top, right and bottom of a piece.
    fn bounds(&self, p: usize) -> (usize, usize, usize, usize) {
        let mut b = (usize::MAX, usize::MAX, 0, 0);
        for (y, row) in self.rows.iter().enumerate() {
            for (x, ch) in row.bytes().enumerate() {
                if ch != b'.' && Self::piece(ch) == p {
                    b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
                }
            }
        }
        b
    }

    /// A piece shrunk to something a bot can carry.
    fn small(&self, p: usize) -> Layer {
        let (x0, y0, x1, y1) = self.bounds(p);
        let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
        let (w, h) = (bw.min(7), bh.min(5));
        let mut l = Layer::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let ch = self.rows[y0 + (2 * y + 1) * bh / (2 * h)].as_bytes()[x0 + (2 * x + 1) * bw / (2 * w)];
                if ch != b'.' && Self::piece(ch) == p {
                    l.set(x as i32, y as i32, self.colour(ch));
                }
            }
        }
        l
    }
}

// ── Traps ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Press,
    Steam,
    Saw,
    Magnet,
    Hatch,
}

/// Every trap, with its setting.
const KINDS: [(Kind, &str, &str); 5] = [
    (Kind::Press, "press", "Trap: press"),
    (Kind::Steam, "steam", "Trap: steam"),
    (Kind::Saw, "saw", "Trap: saw"),
    (Kind::Magnet, "magnet", "Trap: magnet"),
    (Kind::Hatch, "hatch", "Trap: floor hatch"),
];

impl Kind {
    /// Half the width of the part that is dangerous.
    fn half(self) -> f64 {
        match self {
            Kind::Press | Kind::Magnet => 4.5,
            Kind::Steam => 3.0,
            Kind::Saw => 4.0,
            Kind::Hatch => 5.0,
        }
    }
}

/// Where a trap is in its round. Safe holds the seconds left, the others
/// how far through they are (0..1).
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Safe(f64),
    Warn(f64),
    Active(f64),
}

struct Trap {
    kind: Kind,
    u: f64,
    clock: f64,
    safe: f64,
    /// Seconds since the magnet caught a bot.
    haul: Option<f64>,
}

impl Trap {
    fn stage(&self) -> Stage {
        if self.haul.is_some() {
            Stage::Safe(self.safe)
        } else if self.clock < self.safe {
            Stage::Safe(self.safe - self.clock)
        } else if self.clock < self.safe + WARN {
            Stage::Warn((self.clock - self.safe) / WARN)
        } else {
            Stage::Active(((self.clock - self.safe - WARN) / ACTIVE).min(1.0))
        }
    }

    /// Trap-clock seconds until it is dangerous.
    fn time_left(&self) -> f64 {
        match self.stage() {
            Stage::Safe(s) => s + WARN,
            Stage::Warn(q) => (1.0 - q) * WARN,
            Stage::Active(_) => 0.0,
        }
    }

    fn is_active(&self) -> bool {
        matches!(self.stage(), Stage::Active(_))
    }

    /// Where a bot stops in front of it.
    fn wait_at(&self) -> f64 {
        self.u - self.kind.half() - 4.5
    }

    fn clear_at(&self) -> f64 {
        self.u + self.kind.half() + 4.0
    }
}

// ── Bots ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Doing {
    Roll,
    /// Under the chute, catching a part.
    Load(f64),
    /// In the air over the hatch, from `.1`.
    Jump(f64, f64),
    Fall(f64),
    /// Stuck to the magnet.
    Caught(f64),
}

struct Bot {
    u: f64,
    v: f64,
    top: f64,
    brave: bool,
    /// How much of the time it needs a bot insists on having. Below 1 it
    /// can be caught.
    nerve: f64,
    /// Forgets to jump the open hatch.
    late: bool,
    /// The trap it last sized up, and whether it will run it blind.
    dare: (usize, bool),
    /// Seconds spent waiting at that trap.
    waited: f64,
    doing: Doing,
    piece: usize,
    carrying: bool,
    delivered: bool,
    waiting: bool,
    seed: f64,
}

impl Bot {
    fn on_lane(&self) -> bool {
        !matches!(self.doing, Doing::Fall(_) | Doing::Caught(_))
    }
}

struct Bit {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    age: f64,
    life: f64,
    col: Rgb,
    /// Smoke rises and spreads; scrap bounces on the floor.
    smoke: bool,
    size: i32,
}

/// The crane moving a part from a bot to the product.
struct Lift {
    t: f64,
    piece: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shift {
    /// The lights come on and the door opens.
    Lights,
    Work,
    /// The product is finished and rolls away.
    Ship,
}

// ── The mode ────────────────────────────────────────────────────────

struct Scene {
    cols: u16,
    rows: u16,
    /// Pixels per world pixel.
    k: usize,
    w: f64,
    floor: i32,
    /// Where the bots' wheels touch the floor.
    lane: i32,
    /// The beam the traps hang from.
    rail: i32,
    /// Width kept free of traps at each end.
    margin: f64,
    room: Layer,
}

pub struct FactorySupplyRunMode {
    speed: f64,
    time: f64,
    scene: Option<Scene>,

    /// The shift runs left to right.
    from_left: bool,
    shift: Shift,
    shift_t: f64,
    product: usize,
    small: Vec<Layer>,
    /// Pieces still to be fetched, next one last.
    todo: Vec<usize>,
    done: [usize; PIECES],
    traps: Vec<Trap>,
    bots: Vec<Bot>,
    bits: Vec<Bit>,
    lift: Option<Lift>,
    next_bot: f64,
    alarm: f64,
    /// Left and right: how lit, and how open the door is.
    lamps: [f64; 2],
    doors: [f64; 2],
    delivered: u32,
    lost: u32,

    // User settings (see `params`)
    bot_count: usize,
    trap_speed: f64,
    enabled: [bool; 5],
}

impl FactorySupplyRunMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            scene: None,
            from_left: true,
            shift: Shift::Lights,
            shift_t: 0.0,
            product: 0,
            small: Vec::new(),
            todo: Vec::new(),
            done: [0; PIECES],
            traps: Vec::new(),
            bots: Vec::new(),
            bits: Vec::new(),
            lift: None,
            next_bot: 0.0,
            alarm: 0.0,
            lamps: [0.0; 2],
            doors: [0.0; 2],
            delivered: 0,
            lost: 0,
            bot_count: 5,
            trap_speed: 1.0,
            enabled: [true; 5],
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let (pw, ph) = (cols as usize, rows as usize * 2);
        let k = if ph >= 130 && pw >= 200 { 2 } else { 1 };
        let (w, h) = (pw.div_ceil(k), ph.div_ceil(k));
        let floor = (h as f64 * 0.78).round() as i32;
        let lane = floor + ((h as i32 - floor) * 2 / 5).max(1);
        let rail = (lane - 34).max(1);
        let margin = (w as f64 * 0.2).clamp(8.0, 28.0);
        let room = paint_room(w, h, floor, rail);
        self.scene = Some(Scene { cols, rows, k, w: w as f64, floor, lane, rail, margin, room });
        self.from_left = true;
        self.lamps = [0.0; 2];
        self.doors = [0.0; 2];
        self.start_shift();
    }

    fn start_shift(&mut self) {
        let mut rng = rand::rng();
        self.shift = Shift::Lights;
        self.shift_t = 0.0;
        self.product = (self.product + rng.random_range(1..PRODUCTS.len())) % PRODUCTS.len();
        let p = &PRODUCTS[self.product];
        self.small = (0..PIECES).map(|i| p.small(i)).collect();
        self.todo = p.order.bytes().rev().flat_map(|c| [Product::piece(c); LOADS]).collect();
        self.done = [0; PIECES];
        self.bots.clear();
        self.lift = None;
        self.next_bot = 0.0;
        self.place_traps();
    }

    /// Share the floor out between the traps that are switched on.
    fn place_traps(&mut self) {
        let mut rng = rand::rng();
        self.traps.clear();
        let Some(s) = &self.scene else { return };
        let on: Vec<Kind> = KINDS.iter().zip(self.enabled).filter(|(_, e)| *e).map(|(k, _)| k.0).collect();
        let span = s.w - s.margin * 2.0;
        let n = ((span / TRAP_ROOM) as usize).min(on.len() * 2);
        let mut bag: Vec<Kind> = Vec::new();
        for i in 0..n {
            if bag.is_empty() {
                bag = on.clone();
            }
            let kind = bag.swap_remove(rng.random_range(0..bag.len()));
            let safe = rng.random_range(2.4..3.8);
            self.traps.push(Trap { kind, u: s.margin + span * (i as f64 + 0.5) / n as f64, clock: rng.random_range(0.0..safe * 0.6), safe, haul: None });
        }
    }

    fn x_at(&self, u: f64) -> f64 {
        match &self.scene {
            Some(s) if !self.from_left => s.w - 1.0 - u,
            _ => u,
        }
    }

    /// Where bots catch a part, and where they hand it over.
    fn stops(s: &Scene) -> (f64, f64) {
        ((s.margin * 0.5).max(4.0), s.w - (s.margin - 1.0).max(7.0))
    }

    /// Middle of the product being built.
    fn stand(s: &Scene) -> f64 {
        s.w - (s.margin * 0.46).max(10.0)
    }

    // ── Updating ──

    fn run_shift(&mut self, dt: f64) {
        self.shift_t += dt;
        let (start, end) = if self.from_left { (0, 1) } else { (1, 0) };
        let w = self.scene.as_ref().map_or(0.0, |s| s.w);
        let working = self.shift != Shift::Ship;
        let mut lamp = [0.0, 0.0];
        lamp[start] = if working { 1.0 } else { 0.0 };
        lamp[end] = if self.shift == Shift::Ship { 0.7 } else { 0.15 };
        let mut door = [0.0, 0.0];
        door[start] = f64::from(working && (self.shift_t > 1.4 || self.shift == Shift::Work) && !(self.todo.is_empty() && self.bots.iter().all(|b| b.u > 14.0)));
        door[end] = f64::from(self.shift == Shift::Ship && self.shift_t > 1.4 || self.bots.iter().any(|b| b.delivered && b.u > w - 24.0));
        for i in 0..2 {
            self.lamps[i] += (lamp[i] - self.lamps[i]).clamp(-dt * 1.2, dt * 1.6);
            self.doors[i] += (door[i] - self.doors[i]).clamp(-dt * 1.6, dt * 1.8);
        }
        match self.shift {
            Shift::Lights if self.shift_t > 2.2 => {
                self.shift = Shift::Work;
                self.shift_t = 0.0;
            }
            Shift::Work if self.done.iter().all(|&d| d >= LOADS) && self.lift.is_none() && self.bots.is_empty() => {
                self.shift = Shift::Ship;
                self.shift_t = 0.0;
                self.confetti();
            }
            Shift::Ship if self.shift_t > 6.0 => {
                self.from_left = !self.from_left;
                self.start_shift();
            }
            _ => {}
        }
    }

    fn confetti(&mut self) {
        let mut rng = rand::rng();
        let Some(s) = &self.scene else { return };
        let (x, y) = (self.x_at(Self::stand(s)), s.floor as f64 - 14.0);
        for i in 0..36 {
            let col = [(255, 90, 110), (90, 210, 255), (255, 220, 90), (130, 240, 140)][i % 4];
            self.bits.push(Bit {
                x: x + rng.random_range(-8.0..8.0),
                y,
                vx: rng.random_range(-14.0..14.0),
                vy: rng.random_range(-30.0..-8.0),
                age: 0.0,
                life: rng.random_range(1.4..2.6),
                col,
                smoke: false,
                size: 1,
            });
        }
    }

    fn run_traps(&mut self, dt: f64) {
        for t in &mut self.traps {
            if let Some(h) = &mut t.haul {
                *h += dt;
                if *h > HAUL_SECS {
                    t.haul = None;
                    t.clock = 0.0;
                }
                continue;
            }
            t.clock += dt * self.trap_speed;
            if t.clock > t.safe + WARN + ACTIVE {
                t.clock = 0.0;
            }
        }
    }

    fn run_bots(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let Some(s) = &self.scene else { return };
        let (chute, hand_over) = Self::stops(s);
        let (w, lane) = (s.w, s.lane as f64);

        self.next_bot -= dt;
        let busy = self.bots.iter().filter(|b| b.on_lane()).count();
        // Hold the next one back while there is a queue at the first trap.
        let first = self.traps.first().map_or(0.0, |t| t.wait_at() + 1.0);
        let queue = self.bots.iter().filter(|b| b.on_lane() && b.u < first).count();
        let room = queue < 2 && self.bots.iter().all(|b| b.u > chute + 9.0 || !b.on_lane());
        if self.shift == Shift::Work && self.next_bot <= 0.0 && busy < self.bot_count && room {
            if let Some(piece) = self.todo.pop() {
                let brave = rng.random_range(0.0..1.0) < 0.6;
                self.bots.push(Bot {
                    u: -5.0,
                    v: 0.0,
                    top: if brave { rng.random_range(21.0..25.0) } else { rng.random_range(16.0..20.0) },
                    brave,
                    nerve: if brave { rng.random_range(0.0..0.6) } else { 1.3 },
                    late: brave && rng.random_range(0.0..1.0) < 0.3,
                    dare: (usize::MAX, false),
                    waited: 0.0,
                    doing: Doing::Roll,
                    piece,
                    carrying: false,
                    delivered: false,
                    waiting: false,
                    seed: rng.random_range(0.0..TAU),
                });
                self.next_bot = 1.1;
            }
        }

        let mut broken: Vec<(usize, Kind)> = Vec::new();
        // Bots never pass each other, so the list stays in order: first out,
        // farthest along.
        let mut ahead = f64::INFINITY;
        let mut ahead_v = 0.0;
        for i in 0..self.bots.len() {
            let b = &mut self.bots[i];
            match &mut b.doing {
                Doing::Fall(t) | Doing::Caught(t) => {
                    *t += dt;
                    continue;
                }
                Doing::Load(t) => {
                    *t += dt;
                    b.v = 0.0;
                    if *t > LOAD_SECS {
                        b.carrying = true;
                        b.doing = Doing::Roll;
                    }
                }
                Doing::Jump(t, from) => {
                    *t += dt;
                    let q = (*t / JUMP_SECS).min(1.0);
                    b.u = *from + q * 17.0;
                    if q >= 1.0 {
                        b.doing = Doing::Roll;
                        b.v = b.top;
                    }
                }
                Doing::Roll => {
                    // The farthest it may go this frame, and how fast.
                    let mut limit = ahead - 8.5;
                    let mut top = b.top;
                    b.waiting = false;
                    if !b.carrying && !b.delivered {
                        limit = limit.min(chute);
                    }
                    if b.carrying {
                        limit = limit.min(hand_over);
                    }
                    for (n, t) in self.traps.iter().enumerate() {
                        if b.u > t.clear_at() || limit < t.wait_at() {
                            continue;
                        }
                        let at = t.wait_at();
                        if b.u > at + 0.2 {
                            // Already in it: hurry if it is about to go off.
                            if !matches!(t.stage(), Stage::Safe(_)) {
                                top *= 1.5;
                            }
                            continue;
                        }
                        let near = b.u >= at - 0.4;
                        if b.dare.0 != n && b.u >= at - 10.0 {
                            let odds = if b.brave { 0.16 } else { 0.03 };
                            b.dare = (n, rng.random_range(0.0..1.0) < odds);
                            b.waited = 0.0;
                        }
                        let dare = b.dare == (n, true);
                        // Brave ones follow close behind a bot that is moving.
                        let space = ahead > t.clear_at() + 9.0 || b.brave && t.kind != Kind::Hatch && ahead_v > 8.0 && ahead > t.clear_at();
                        let nerve = (b.nerve - b.waited * 0.35).max(0.0);
                        let need = ((t.clear_at() - at) / b.top + 0.2) * nerve;
                        let go = space && !t.is_active() && t.time_left() / self.trap_speed > need;
                        if dare && space && t.kind != Kind::Hatch {
                            // Eyes shut and full speed.
                            if near {
                                top *= 1.5;
                            }
                            continue;
                        }
                        if t.kind == Kind::Hatch && space && !go && near {
                            if !(b.late && t.is_active()) {
                                b.doing = Doing::Jump(0.0, b.u);
                            }
                            continue;
                        }
                        if !go && !(t.kind == Kind::Hatch && b.late && t.is_active() && space) {
                            limit = limit.min(at);
                            b.waiting = near;
                            if near {
                                b.waited += dt;
                            }
                        }
                    }
                    let gap = (limit - b.u).max(0.0);
                    top = top.min(gap * 9.0);
                    b.v = if b.v < top { (b.v + 90.0 * dt).min(top) } else { top };
                    b.u += (b.v * dt).min(gap);
                    if !b.carrying && !b.delivered && b.u > chute - 0.4 {
                        b.doing = Doing::Load(0.0);
                    }
                    if b.carrying && b.u > hand_over - 0.4 && self.lift.is_none() {
                        self.lift = Some(Lift { t: 0.0, piece: b.piece });
                        b.carrying = false;
                        b.delivered = true;
                    }
                }
            }
            if b.doing == Doing::Roll {
                for t in &mut self.traps {
                    let reach = t.kind.half() + if t.kind == Kind::Hatch { -1.5 } else { 2.5 };
                    if !t.is_active() || (b.u - t.u).abs() >= reach {
                        continue;
                    }
                    match t.kind {
                        Kind::Hatch => b.doing = Doing::Fall(0.0),
                        Kind::Magnet => {
                            b.doing = Doing::Caught(0.0);
                            t.haul = Some(0.0);
                            b.u = t.u;
                        }
                        _ => {}
                    }
                    broken.push((i, t.kind));
                    break;
                }
            }
            if self.bots[i].on_lane() {
                ahead = self.bots[i].u;
                ahead_v = self.bots[i].v;
            }
        }

        for (i, kind) in broken.iter().rev() {
            self.lost += 1;
            self.alarm = 1.6;
            let (u, piece, brave) = (self.bots[*i].u, self.bots[*i].piece, self.bots[*i].brave);
            let x = self.x_at(u);
            self.todo.push(piece);
            if matches!(kind, Kind::Hatch | Kind::Magnet) {
                continue;
            }
            self.bots.remove(*i);
            let body = body_colour(brave);
            let lift = if *kind == Kind::Steam { 26.0 } else { 14.0 };
            for n in 0..16 {
                let col = [body, (150, 156, 168), (44, 46, 56), PRODUCTS[self.product].cols[piece].0][n % 4];
                self.bits.push(Bit {
                    x: x + rng.random_range(-3.0..3.0),
                    y: lane - rng.random_range(2.0..7.0),
                    vx: rng.random_range(-16.0..16.0),
                    vy: rng.random_range(-lift..-4.0),
                    age: 0.0,
                    life: rng.random_range(1.8..3.4),
                    col,
                    smoke: false,
                    size: if n < 5 { 2 } else { 1 },
                });
            }
            for _ in 0..6 {
                self.bits.push(smoke_bit(&mut rng, x, lane - 3.0, (96, 96, 104)));
            }
        }
        self.bots.retain(|b| match b.doing {
            Doing::Fall(t) => t < FALL_SECS,
            Doing::Caught(t) => t < HAUL_SECS * 0.5,
            _ => b.u < w + 6.0,
        });
    }

    fn run_lift(&mut self, dt: f64) {
        let Some(l) = &mut self.lift else { return };
        l.t += dt;
        if l.t < LIFT_SECS {
            return;
        }
        let piece = l.piece;
        self.lift = None;
        self.done[piece] += 1;
        self.delivered += 1;
        // A few sparks where it was welded on.
        let mut rng = rand::rng();
        let (x, y) = self.piece_spot(piece);
        for _ in 0..8 {
            self.bits.push(Bit {
                x,
                y,
                vx: rng.random_range(-10.0..10.0),
                vy: rng.random_range(-12.0..2.0),
                age: 0.0,
                life: rng.random_range(0.3..0.7),
                col: (255, 232, 150),
                smoke: false,
                size: 1,
            });
        }
    }

    /// Middle of a piece on the product, on screen.
    fn piece_spot(&self, piece: usize) -> (f64, f64) {
        let Some(s) = &self.scene else { return (0.0, 0.0) };
        let p = &PRODUCTS[self.product];
        let (x0, y0, x1, y1) = p.bounds(piece);
        let left = self.x_at(Self::stand(s)) - p.width() as f64 / 2.0;
        let top = (s.floor - 3 - p.rows.len() as i32) as f64;
        (left + (x0 + x1) as f64 / 2.0, top + (y0 + y1) as f64 / 2.0)
    }

    fn run_bits(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let Some(s) = &self.scene else { return };
        let ground = s.lane as f64;
        for b in &mut self.bits {
            b.age += dt;
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            if b.smoke {
                b.vx *= 1.0 - dt;
            } else {
                b.vy += 60.0 * dt;
                if b.y > ground {
                    b.y = ground;
                    b.vy *= -0.35;
                    b.vx *= 0.5;
                }
            }
        }
        self.bits.retain(|b| b.age < b.life);
        // Steam before and during a blast.
        for t in &self.traps {
            let rate = match (t.kind, t.stage()) {
                (Kind::Steam, Stage::Warn(_)) => 9.0,
                (Kind::Steam, Stage::Active(_)) => 26.0,
                _ => continue,
            };
            if rng.random_range(0.0..1.0) < rate * dt && self.bits.len() < 400 {
                let strong = rate > 10.0;
                let u = t.u + rng.random_range(-1.5..1.5);
                let x = if self.from_left { u } else { s.w - 1.0 - u };
                let mut b = smoke_bit(&mut rng, x, ground - if strong { 19.0 } else { 2.0 }, (206, 212, 220));
                b.life = if strong { 1.0 } else { 0.6 };
                self.bits.push(b);
            }
        }
    }

    // ── Painting ──

    fn paint(&self) -> Option<Canvas> {
        let s = self.scene.as_ref()?;
        let mut c = Canvas::from_layer(&s.room);
        let w = c.w;

        // Light from each side falls off across the floor.
        let blink = |i: usize| if self.lamps[i] < 0.95 && self.lamps[i] > 0.2 && hash((self.time * 14.0) as i32, i as i32, 3) > 0.6 { 0.55 } else { 1.0 };
        let side = [self.lamps[0] * blink(0), self.lamps[1] * blink(1)];
        let light: Vec<f64> = (0..w)
            .map(|x| {
                let f = x as f64 / (w.max(2) - 1) as f64;
                0.62 + 0.62 * side[0] * (1.0 - f).powf(0.8) + 0.62 * side[1] * f.powf(0.8)
            })
            .collect();
        for y in 0..c.h {
            for (x, l) in light.iter().enumerate() {
                let i = y * w + x;
                c.pix[i] = scale(c.pix[i], *l);
            }
        }
        let at = |x: f64| light[(x.max(0.0) as usize).min(w - 1)];

        self.paint_gears(&mut c, s, &light);
        self.paint_belt(&mut c, s, &light);
        for i in 0..2 {
            self.paint_door(&mut c, s, i);
        }
        self.paint_lamps(&mut c, s, side);
        self.paint_product(&mut c, s, at(self.x_at(Self::stand(s))));
        self.paint_chute(&mut c, s);
        for t in &self.traps {
            self.paint_trap_back(&mut c, s, t);
        }
        for b in &self.bots {
            self.paint_bot(&mut c, s, b, at(self.x_at(b.u)));
        }
        for t in &self.traps {
            self.paint_trap_front(&mut c, s, t);
        }
        self.paint_crane(&mut c, s);
        for b in &self.bits {
            let k = b.age / b.life;
            if b.smoke {
                c.disk(b.x, b.y, 1.0 + 1.8 * k, b.col, 0.6 * (1.0 - k));
            } else if k < 0.75 || (b.age * 12.0) as i32 % 2 == 0 {
                for d in 0..b.size {
                    c.set(b.x as i32 + d, b.y as i32, b.col);
                    c.set(b.x as i32 + d, b.y as i32 - b.size + 1, b.col);
                }
            }
        }
        Some(c)
    }

    fn paint_gears(&self, c: &mut Canvas, s: &Scene, light: &[f64]) {
        if s.rail < 24 {
            return;
        }
        let cx = s.w * 0.5;
        let cy = s.rail as f64 * 0.42;
        let r = (s.rail as f64 * 0.26).min(9.0);
        let turn = self.time * 0.35;
        for (dx, dy, r, a, col) in [(-r * 0.9, 0.0, r, turn, (112, 98, 78)), (r * 0.98, r * 0.42, r * 0.72, -turn * 1.39 + 0.2, (92, 100, 116))] {
            let teeth = (r * 1.4).round();
            let e = r as i32 + 2;
            for y in -e..=e {
                for x in -e..=e {
                    let d = ((x * x + y * y) as f64).sqrt();
                    let ang = (y as f64).atan2(x as f64) + a;
                    let rim = r + if (ang * teeth).cos() > 0.0 { 1.2 } else { -0.4 };
                    let (px, py) = ((cx + dx) as i32 + x, (cy + dy) as i32 + y);
                    if d > rim || !c.inside(px, py) {
                        continue;
                    }
                    let hole = d > r * 0.34 && d < r * 0.7 && (ang * 4.0).cos() < 0.55;
                    if !hole {
                        let shade = if d < r * 0.2 { 0.6 } else { 1.0 - 0.16 * (x + y) as f64 / r };
                        c.set(px, py, scale(col, shade * light[px as usize]));
                    }
                }
            }
        }
    }

    /// Crates riding along the top towards the chute that is in use.
    fn paint_belt(&self, c: &mut Canvas, s: &Scene, light: &[f64]) {
        let y = s.rail - 6;
        if y < 14 {
            return;
        }
        let slide = self.time * 5.0;
        for x in 0..c.w as i32 {
            let l = light[x as usize];
            c.set(x, y, scale((92, 96, 106), l));
            let along = if self.from_left { x as f64 + slide } else { x as f64 - slide };
            let mark = along.rem_euclid(4.0) < 1.0;
            c.set(x, y + 1, scale(if mark { (84, 86, 94) } else { (38, 40, 48) }, l));
        }
        let gap = 19.0;
        let first = (slide / gap).floor() as i32;
        for i in 0..(s.w / gap) as i32 + 3 {
            let n = first + i;
            let u = n as f64 * gap - slide;
            let x = (s.w - 1.0 - self.x_at(s.w - 1.0 - u)).round() as i32;
            let col = [(214, 150, 84), (110, 170, 214), (206, 96, 92), (130, 184, 110)][n.rem_euclid(4) as usize];
            let h = 4 + (hash(n, 0, 5) * 2.0) as i32;
            for yy in 0..h {
                for xx in 0..6 {
                    if x + xx < 0 || x + xx >= c.w as i32 {
                        continue;
                    }
                    let k = if xx == 0 || yy == h - 1 { 1.12 } else if xx == 2 { 0.72 } else { 0.92 };
                    c.set(x + xx, y - 1 - yy, scale(col, k * light[(x + xx) as usize]));
                }
            }
        }
    }

    fn paint_door(&self, c: &mut Canvas, s: &Scene, i: usize) {
        let dw = (s.margin * 0.36) as i32;
        let top = (s.floor - 21).max(2);
        let open = smoothstep(0.0, 1.0, self.doors[i]);
        let h = s.floor - top;
        let shut = ((1.0 - open) * h as f64).round() as i32;
        let lum = 0.7 + 0.45 * self.lamps[i];
        for x in 0..dw + 2 {
            let px = if i == 0 { x } else { c.w as i32 - 1 - x };
            for y in top - 2..s.floor {
                let col = if x >= dw || y < top {
                    scale(if (x + y) % 6 < 3 { (236, 186, 52) } else { (46, 46, 54) }, lum)
                } else if y - top < shut {
                    scale(if (y - top - shut).rem_euclid(3) == 0 { (76, 84, 98) } else { (122, 130, 146) }, lum)
                } else {
                    let glow = 1.0 - x as f64 / dw as f64 * 0.35;
                    scale((255, 222, 150), glow)
                };
                c.set(px, y, col);
            }
            // Light spills out over the floor.
            for y in s.floor..(s.floor + 6).min(c.h as i32) {
                c.glow(px, y, (255, 214, 140), 0.35 * open * (1.0 - (y - s.floor) as f64 / 7.0));
            }
        }
        // The beacon turns red when a bot is lost.
        let start = if self.from_left { 0 } else { 1 };
        let bx = if i == 0 { dw / 2 } else { c.w as i32 - 1 - dw / 2 };
        let on = i == start && self.alarm > 0.0 && (self.time * 5.0) as i32 % 2 == 0;
        let col = if on { (255, 60, 50) } else if i == start && self.lamps[i] > 0.5 { (90, 230, 120) } else { (70, 60, 62) };
        for (dx, dy) in [(0, -3), (1, -3), (0, -4), (1, -4)] {
            c.set(bx + dx, top + dy, col);
        }
        if on {
            c.disk(bx as f64, top as f64 - 3.0, 5.0, (255, 60, 50), 0.22);
        }
    }

    fn paint_lamps(&self, c: &mut Canvas, s: &Scene, side: [f64; 2]) {
        let y = (s.rail - 13).max(3);
        if s.rail < 18 {
            return;
        }
        let n = ((s.w / 26.0) as i32).max(2);
        for i in 0..n {
            let x = (s.w * (i as f64 + 0.5) / n as f64) as i32;
            let on = side[usize::from(i * 2 >= n)];
            for yy in 0..y {
                c.set(x, yy, (34, 36, 44));
            }
            for dx in -3..=3 {
                c.set(x + dx, y, (60, 70, 78));
                if dx.abs() < 3 {
                    c.set(x + dx, y - 1, (74, 86, 94));
                    c.set(x + dx, y + 1, mix((70, 66, 60), (255, 244, 200), on));
                }
            }
            c.disk(x as f64, y as f64 + 2.0, 4.0, (255, 226, 160), 0.13 * on);
        }
    }

    fn paint_product(&self, c: &mut Canvas, s: &Scene, lum: f64) {
        let p = &PRODUCTS[self.product];
        let mut u = Self::stand(s);
        let mut pop = 0.0;
        if self.shift == Shift::Ship {
            u += ((self.shift_t - 2.2).max(0.0)).powi(2) * 4.0;
            pop = (1.0 - self.shift_t / 1.2).max(0.0);
        }
        let left = (self.x_at(u) - p.width() as f64 / 2.0).round() as i32;
        let base = s.floor - 3;
        let top = base - p.rows.len() as i32;
        let lum = (lum + 0.15).min(1.15);
        let rise = smoothstep(0.0, 1.6, if self.shift == Shift::Lights { self.shift_t } else { 9.0 });
        // The cart.
        let (a, b) = (left - 2, left + p.width() + 1);
        for x in a..=b {
            c.set(x, base, scale((236, 186, 52), lum));
            c.set(x, base + 1, scale((150, 112, 34), lum));
        }
        for x in [a + 3, a + 4, b - 4, b - 3] {
            c.set(x, base + 2, (30, 32, 38));
            c.set(x, base + 3, (30, 32, 38));
        }
        for (y, row) in p.rows.iter().enumerate() {
            for (x, ch) in row.bytes().enumerate() {
                if ch == b'.' {
                    continue;
                }
                let piece = Product::piece(ch);
                let (_, y0, _, y1) = p.bounds(piece);
                let (px, py) = (left + x as i32, top + y as i32);
                // Each load fills the piece in from the bottom.
                let from_top = (y - y0) as f64 / (y1 - y0 + 1) as f64;
                if from_top >= 1.0 - self.done[piece] as f64 / LOADS as f64 {
                    let edge = if y > 0 && p.rows[y - 1].as_bytes()[x] == b'.' { 1.14 } else { 1.0 };
                    c.set(px, py, mix(scale(p.colour(ch), lum * edge), (255, 255, 255), pop * 0.6));
                } else {
                    // What is missing shows as a blueprint.
                    let line = (x + y + (self.time * 3.0) as usize) % 4 == 0;
                    c.blend(px, py, (90, 170, 250), rise * if line { 0.62 } else { 0.32 });
                }
            }
        }
    }

    fn paint_chute(&self, c: &mut Canvas, s: &Scene) {
        let (u, _) = Self::stops(s);
        let mouth = s.lane - 19;
        let from = if s.rail - 6 >= 14 { s.rail - 4 } else { 0 };
        let x = self.x_at(u).round() as i32;
        for y in from..mouth {
            for dx in -3..=3i32 {
                let k = 1.0 - 0.13 * (dx + 3) as f64;
                let col = if y >= mouth - 2 { (236, 186, 52) } else if (y - from) % 6 == 0 { (96, 108, 124) } else { (140, 154, 172) };
                c.set(x + dx, y, scale(col, k));
            }
        }
        // The part on its way down.
        for b in &self.bots {
            if let Doing::Load(t) = b.doing {
                let q = (t / LOAD_SECS).clamp(0.0, 1.0);
                let l = &self.small[b.piece];
                let end = s.lane - 8 - l.h as i32;
                let y = mouth - l.h as i32 + ((end - mouth + l.h as i32) as f64 * q * q) as i32;
                c.stamp_at(l, x - l.w as i32 / 2, y, false, |p| p);
                // Hidden while still inside the pipe.
                for yy in y..mouth {
                    for dx in -3..=3i32 {
                        c.set(x + dx, yy, scale(if yy >= mouth - 2 { (236, 186, 52) } else { (140, 154, 172) }, 1.0 - 0.13 * (dx + 3) as f64));
                    }
                }
            }
        }
    }

    fn paint_bot(&self, c: &mut Canvas, s: &Scene, b: &Bot, lum: f64) {
        let lum = (lum + 0.2).min(1.15);
        let dir = if self.from_left { 1 } else { -1 };
        let x = self.x_at(b.u).round() as i32;
        let mut y = s.lane;
        let mut clip = i32::MAX;
        match b.doing {
            Doing::Jump(t, _) => y -= (9.0 * 4.0 * (t / JUMP_SECS) * (1.0 - t / JUMP_SECS)).round() as i32,
            Doing::Fall(t) => {
                y += (60.0 * t * t).round() as i32;
                clip = s.lane + 1;
            }
            Doing::Caught(t) => y = (self.magnet_y(s, Some(t)) + 10).min(s.lane - (t * 40.0) as i32),
            _ => {}
        }
        let col = scale(body_colour(b.brave), lum);
        let dark = scale(body_colour(b.brave), lum * 0.7);
        let mut dot = |dx: i32, dy: i32, p: Rgb| {
            if y - dy < clip {
                c.set(x + dx, y - dy, p);
            }
        };
        // Shadow, wheels, body and face.
        let spin = (b.u * 0.9) as i32 % 2 == 0;
        for wx in [-2, 2] {
            for dx in -1..=1i32 {
                dot(wx + dx, 0, (28, 30, 36));
                dot(wx + dx, 1, if (dx == 0) == spin { (168, 172, 182) } else { (28, 30, 36) });
            }
        }
        for dy in 2..=6 {
            for dx in -3..=3i32 {
                if dy == 6 && dx.abs() == 3 {
                    continue;
                }
                let screen = (3..=5).contains(&dy) && dx.abs() <= 2;
                dot(dx, dy, if screen { (24, 30, 42) } else if dy == 2 { dark } else { col });
            }
        }
        let blink = (self.time * 0.9 + b.seed).rem_euclid(3.0) < 0.12;
        let scared = matches!(b.doing, Doing::Fall(_) | Doing::Caught(_) | Doing::Jump(..));
        let eye = if scared { (255, 244, 170) } else if b.delivered { (130, 255, 160) } else if b.brave { (255, 206, 110) } else { (140, 236, 255) };
        for ex in [-1, 1] {
            let ex = ex + if b.waiting { 0 } else { dir };
            if !blink {
                dot(ex, 4, eye);
                if scared || b.waiting {
                    dot(ex, 5, eye);
                }
            }
        }
        // Arms hold the part up; empty ones hang down.
        let up = b.carrying || matches!(b.doing, Doing::Load(_) | Doing::Fall(_) | Doing::Caught(_));
        for dx in [-4, 4] {
            for dy in if up { 5..=8 } else { 3..=4 } {
                dot(dx, dy, (170, 176, 188));
            }
        }
        if b.carrying {
            let l = &self.small[b.piece];
            let bob = i32::from(b.v > 4.0 && (self.time * 7.0 + b.seed).sin() > 0.4);
            for yy in 0..l.h {
                for xx in 0..l.w {
                    if l.solid[yy * l.w + xx] {
                        dot(xx as i32 - l.w as i32 / 2, 8 + bob + (l.h - 1 - yy) as i32, scale(l.pix[yy * l.w + xx], lum));
                    }
                }
            }
        } else if !matches!(b.doing, Doing::Load(_)) {
            dot(0, 7, (170, 176, 188));
            dot(0, 8, eye);
        }
        if b.waiting && b.carrying && (self.time * 3.0) as i32 % 2 == 0 {
            let up = 9 + self.small[b.piece].h as i32 + 1;
            for dy in [0, 2, 3, 4] {
                dot(0, up + dy, (255, 214, 90));
            }
        }
    }

    /// Bottom of the magnet; it goes up out of sight with a bot on it.
    fn magnet_y(&self, s: &Scene, haul: Option<f64>) -> i32 {
        let low = s.lane - 18;
        let Some(h) = haul else { return low };
        let away = smoothstep(0.35, HAUL_SECS * 0.5, h) * (1.0 - smoothstep(HAUL_SECS * 0.5, HAUL_SECS, h));
        low - (away * (low + 14) as f64) as i32
    }

    fn paint_trap_back(&self, c: &mut Canvas, s: &Scene, t: &Trap) {
        let x = self.x_at(t.u).round() as i32;
        let stage = t.stage();
        if t.kind == Kind::Hatch {
            let open = match stage {
                Stage::Active(q) => (q * 8.0).min(1.0).min((1.0 - q) * 8.0),
                _ => 0.0,
            };
            let hw: i32 = 5;
            let shake = i32::from(matches!(stage, Stage::Warn(_)) && (self.time * 16.0) as i32 % 2 == 0);
            let gone = (open * hw as f64).round() as i32;
            for dy in -2..=2i32 {
                for dx in -hw - 1..=hw + 1 {
                    let col = if dx.abs() > hw || dy.abs() == 2 {
                        if (dx + dy).rem_euclid(4) < 2 { (240, 190, 50) } else { (40, 40, 48) }
                    } else if dx.abs() <= gone && gone > 0 {
                        mix((10, 10, 16), (54, 34, 34), (dy + 1) as f64 / 6.0)
                    } else if dx == 0 {
                        (40, 42, 50)
                    } else {
                        (122, 128, 142)
                    };
                    c.set(x + dx, s.lane + dy + shake, col);
                }
            }
        }
        if matches!(t.kind, Kind::Steam | Kind::Saw) {
            // The slot in the floor.
            let hw = t.kind.half() as i32;
            for dx in -hw - 1..=hw + 1 {
                let end = dx.abs() > hw;
                c.set(x + dx, s.lane, if end { (240, 190, 50) } else { (22, 24, 30) });
                c.set(x + dx, s.lane + 1, if end { (240, 190, 50) } else if t.kind == Kind::Steam && dx % 2 == 0 { (150, 156, 168) } else { (30, 32, 40) });
            }
        }
        // Its place on the rail, with the warning lamp.
        let y = s.rail;
        for dx in -4..=4i32 {
            for dy in 0..4 {
                c.set(x + dx, y + dy, if dy == 0 || dy == 3 { (188, 142, 34) } else { (240, 190, 50) });
            }
        }
        let col = match stage {
            Stage::Safe(_) => (60, 190, 100),
            Stage::Warn(_) => if (self.time * 8.0) as i32 % 2 == 0 { (255, 236, 120) } else { (120, 84, 20) },
            Stage::Active(_) => (255, 60, 48),
        };
        for (dx, dy) in [(0, 1), (0, 2), (1, 1), (1, 2), (-1, 1), (-1, 2)] {
            c.set(x + dx, y + dy, col);
        }
        if !matches!(stage, Stage::Safe(_)) {
            c.disk(x as f64, y as f64 + 1.5, 4.5, col, 0.25);
        }
    }

    fn paint_trap_front(&self, c: &mut Canvas, s: &Scene, t: &Trap) {
        let x = self.x_at(t.u).round() as i32;
        let stage = t.stage();
        let from = s.rail + 4;
        let rod = |c: &mut Canvas, dx: i32, to: i32| {
            for y in from..to {
                c.set(x + dx, y, if dx <= 0 { (178, 184, 196) } else { (112, 118, 132) });
            }
        };
        match t.kind {
            Kind::Press => {
                let up = from + 6;
                let down = s.lane;
                let bottom = match stage {
                    Stage::Active(q) => up + ((down - up) as f64 * (q / 0.08).min(1.0).min((1.0 - q) / 0.4)).round() as i32,
                    Stage::Warn(_) => up + (self.time * 18.0) as i32 % 2,
                    _ => up,
                };
                rod(c, -1, bottom - 5);
                rod(c, 0, bottom - 5);
                rod(c, 1, bottom - 5);
                for dy in 0..6 {
                    for dx in -4..=4i32 {
                        let stripe = dy < 2 && (dx + dy).rem_euclid(4) < 2;
                        let col = if stripe { (240, 190, 50) } else if dy < 2 { (44, 44, 52) } else { scale((150, 158, 174), 1.08 - 0.05 * (dx + 4) as f64) };
                        c.set(x + dx, bottom - dy, col);
                    }
                }
                if matches!(stage, Stage::Warn(_)) {
                    for dx in -4..=4 {
                        c.blend(x + dx, s.lane + 1, (10, 10, 14), 0.45);
                    }
                }
            }
            Kind::Steam => {
                if let Stage::Active(q) = stage {
                    let power = (q * 10.0).min(1.0).min((1.0 - q) * 6.0);
                    let h = (20.0 * power) as i32;
                    for dy in 0..h {
                        let half = 2.4 + dy as f64 * 0.09;
                        for dx in -5..=5i32 {
                            let e = 1.0 - dx.abs() as f64 / half;
                            if e > 0.0 {
                                let wave = hash(dx, dy + (self.time * 34.0) as i32, 9);
                                c.blend(x + dx, s.lane - dy, mix((176, 190, 206), (255, 255, 255), wave), (0.55 + e * 0.6) * (1.0 - 0.5 * dy as f64 / 20.0));
                            }
                        }
                    }
                }
            }
            Kind::Saw => {
                let up = match stage {
                    Stage::Active(q) => (q * 9.0).min(1.0).min((1.0 - q) * 9.0),
                    Stage::Warn(q) => 0.22 * (q * 4.0).min(1.0),
                    _ => 0.0,
                };
                if up > 0.0 {
                    let cy = s.lane as f64 + 6.0 - up * 7.0;
                    for y in -6..=6i32 {
                        for dx in -6..=6i32 {
                            let py = (cy + y as f64).round() as i32;
                            let d = ((dx * dx + y * y) as f64).sqrt();
                            let a = (y as f64).atan2(dx as f64) + self.time * 16.0;
                            if py >= s.lane || d > 4.6 + if (a * 7.0).sin() > 0.0 { 1.2 } else { 0.0 } {
                                continue;
                            }
                            let col = if d < 1.2 { (210, 70, 60) } else if d > 4.4 { (236, 240, 246) } else { scale((176, 184, 198), 1.0 + 0.12 * (a * 2.0).cos()) };
                            c.set(x + dx, py, col);
                        }
                    }
                    if up > 0.9 {
                        for i in 0..4 {
                            let h = hash(i, (self.time * 20.0) as i32, 4);
                            c.set(x - 7 + (h * 14.0) as i32, s.lane - (h * 37.0) as i32 % 4, (255, 210, 110));
                        }
                    }
                }
            }
            Kind::Magnet => {
                let y = self.magnet_y(s, t.haul);
                rod(c, 0, y - 6);
                for dy in 0..7 {
                    for dx in -4..=4i32 {
                        // A horseshoe with silver tips, pointing down.
                        if dy < 4 && dx.abs() < 2 || dy == 6 && dx.abs() == 4 {
                            continue;
                        }
                        let col = if dy < 2 { (220, 226, 236) } else if dx < 0 { (232, 58, 58) } else { (190, 40, 48) };
                        c.set(x + dx, y - dy, col);
                    }
                }
                let pull = match stage {
                    Stage::Warn(q) => q * 0.4,
                    Stage::Active(_) => 1.0,
                    _ => if t.haul.is_some_and(|h| h < HAUL_SECS * 0.5) { 1.0 } else { 0.0 },
                };
                if pull > 0.0 {
                    for dy in 1..=(s.lane - y).max(1) {
                        let ring = (dy as f64 + self.time * 22.0).rem_euclid(5.0) < 1.4;
                        let half = 3 + dy / 7;
                        for dx in -half..=half {
                            let arc = if ring { 0.6 } else { 0.10 };
                            c.blend(x + dx, y + dy, (120, 190, 255), arc * pull * (1.0 - 0.4 * dx.abs() as f64 / half as f64));
                        }
                    }
                }
            }
            Kind::Hatch => {}
        }
    }

    /// The arm that takes parts from bots and fits them on.
    fn paint_crane(&self, c: &mut Canvas, s: &Scene) {
        let (_, hand_over) = Self::stops(s);
        let rest = (self.x_at(Self::stand(s)), (s.rail + 7) as f64);
        let top_of_bot = (s.lane - 13) as f64;
        let mut hold = None;
        let (x, y) = match &self.lift {
            Some(l) => {
                let q = l.t / LIFT_SECS;
                let from = (self.x_at(hand_over), top_of_bot);
                let to = self.piece_spot(l.piece);
                let part = &self.small[l.piece];
                hold = Some(part);
                let k = smoothstep(0.25, 0.9, q);
                let hop = (k * std::f64::consts::PI).sin() * 7.0;
                (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - 2.0 - from.1) * k - hop)
            }
            None => rest,
        };
        let (x, y) = (x.round() as i32, y.round() as i32);
        for yy in s.rail..y {
            c.set(x, yy, (150, 156, 170));
        }
        for dx in -2..=2 {
            c.set(x + dx, s.rail, (240, 190, 50));
            c.set(x + dx, s.rail + 1, (188, 142, 34));
            c.set(x + dx, y, (240, 190, 50));
        }
        for dx in [-3, 3] {
            c.set(x + dx, y + 1, (200, 204, 214));
            c.set(x + dx, y + 2, (200, 204, 214));
        }
        if let Some(l) = hold {
            c.stamp_at(l, x - l.w as i32 / 2, y + 1, false, |p| p);
        }
    }
}

fn body_colour(brave: bool) -> Rgb {
    if brave { (240, 96, 72) } else { (72, 166, 236) }
}

fn smoke_bit(rng: &mut ThreadRng, x: f64, y: f64, col: Rgb) -> Bit {
    Bit {
        x: x + rng.random_range(-2.0..2.0),
        y,
        vx: rng.random_range(-3.0..3.0),
        vy: rng.random_range(-9.0..-4.0),
        age: 0.0,
        life: rng.random_range(0.9..1.7),
        col,
        smoke: true,
        size: 1,
    }
}

/// The still part of the factory: wall, windows, pipes, rail and floor.
fn paint_room(w: usize, h: usize, floor: i32, rail: i32) -> Layer {
    let mut l = Layer::new(w, h);
    let (wi, hi) = (w as i32, h as i32);
    for y in 0..hi {
        for x in 0..wi {
            let col = if y < floor {
                // Steel panels, darker towards the ceiling.
                let (px, py) = (x.rem_euclid(14), (floor - 1 - y).rem_euclid(11));
                let tone = 0.94 + 0.12 * hash(x / 14, (floor - 1 - y) / 11, 1);
                let base = mix((50, 58, 74), (82, 92, 110), y as f64 / floor.max(1) as f64);
                let k = if px == 0 || py == 0 {
                    0.78
                } else if px == 1 || py == 10 {
                    1.08
                } else if (px == 3 || px == 11) && (py == 2 || py == 8) {
                    0.86
                } else {
                    1.0
                };
                scale(base, k * tone)
            } else {
                // Floor plates that widen towards the viewer.
                let d = (y - floor) as f64 / (hi - floor).max(1) as f64;
                let p = 0.7 + d;
                let seam = ((x as f64 - w as f64 / 2.0) / p).rem_euclid(16.0) < 1.0 / p;
                let base = mix((112, 106, 104), (88, 84, 86), d);
                let speck = 0.97 + 0.06 * hash(x, y, 2);
                scale(base, speck * if y == floor { 1.25 } else if seam { 0.8 } else { 1.0 })
            };
            l.set(x, y, col);
        }
    }
    // Tall windows onto the night, between the pipes.
    if rail > 16 {
        let n = (w / 48).max(1);
        for i in 0..n {
            let cx = (w as f64 * (i as f64 + 0.5) / n as f64) as i32 ;
            if n % 2 == 1 && i == n / 2 && w > 60 {
                continue; // the gears go here
            }
            for y in 4..(rail - 14).max(5) {
                for dx in -9..=9i32 {
                    let frame = dx.abs() == 9 || y == 4 || y == (rail - 14).max(5) - 1 || dx % 6 == 0;
                    let sky = mix((26, 38, 78), (66, 74, 120), y as f64 / rail as f64);
                    let star = hash(cx + dx, y, 6) > 0.96;
                    l.set(cx + dx, y, if frame { (40, 44, 54) } else if star { (190, 200, 236) } else { sky });
                }
            }
        }
    }
    // Pipes along the wall, and the rail.
    if rail > 10 {
        for x in 0..wi {
            for (y, col) in [(rail + 9, (150, 98, 74)), (rail + 10, (112, 70, 56)), (rail + 13, (86, 118, 120)), (rail + 14, (62, 88, 92))] {
                if y < floor - 4 {
                    l.set(x, y, if x % 23 < 2 { scale(col, 1.3) } else { col });
                }
            }
        }
    }
    for x in 0..wi {
        l.set(x, rail, (128, 134, 148));
        l.set(x, rail + 1, if x % 6 < 3 { (92, 98, 112) } else { (70, 76, 90) });
        l.set(x, rail + 2, (56, 60, 72));
    }
    l
}

impl Mode for FactorySupplyRunMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if width == 0 || height == 0 {
            return;
        }
        if self.scene.as_ref().is_none_or(|s| (s.cols, s.rows) != (width, height)) {
            self.resize(width, height);
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.alarm = (self.alarm - dt).max(0.0);
        self.run_shift(dt);
        self.run_traps(dt);
        self.run_bots(dt);
        self.run_lift(dt);
        self.run_bits(dt);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        match (&self.scene, self.paint()) {
            (Some(s), Some(c)) if (s.cols, s.rows) == (width, height) => c.enlarged(s.k, width as usize, height as usize * 2).to_half_blocks(),
            _ => blank(width as usize, height as usize),
        }
    }

    fn params(&self) -> Vec<Param> {
        let mut p = vec![
            Param::slider("bots", "Bots", 1.0, 8.0, 1.0, self.bot_count as f64),
            Param::slider("traps", "Trap speed", 0.5, 1.5, 0.1, self.trap_speed),
        ];
        p.extend(KINDS.iter().zip(self.enabled).map(|(k, on)| Param::toggle(k.1, k.2, on)));
        p
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "bots" => self.bot_count = (value.round() as usize).clamp(1, 8),
            "traps" => self.trap_speed = value.clamp(0.5, 1.5),
            _ => {
                if let Some(i) = KINDS.iter().position(|k| k.1 == id) {
                    if self.enabled[i] != (value > 0.5) {
                        self.enabled[i] = value > 0.5;
                        self.place_traps();
                    }
                }
            }
        }
    }
}
