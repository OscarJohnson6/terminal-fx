// ===== src/modes/potion_lab.rs =====
//
// A stone alchemy lab at night: a cauldron over a fire, shelves of odd
// potions behind it, and a cat keeping an eye on things.
//
// One brew goes: Idle -> Dropping (ingredients float off the shelves into
// the cauldron) -> Brewing (a ladle stirs by itself) -> Result (one of six
// magical things climbs out) -> Cooldown.
//
// The still parts of the room are painted once into `room`. Light from the
// fire and the potion is multiplied into the stone instead of being laid on
// top of it, so the picture stays clear with no haze over it. Every shelf
// bottle has an `Effect` (bubble, fizz, glow, wisp or still) worked out
// from the clock alone.
//
// Settings: potion colour and brewing speed.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, hash, mix, scale, smoothstep, vnoise1, vnoise2, Canvas, Layer, Rgb};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const COLOURS: &[&str] = &["Random", "Purple", "Green", "Blue", "Orange"];
/// Potion colours, in the order of `COLOURS` after "Random".
const POTIONS: [Rgb; 4] = [(176, 72, 240), (92, 214, 70), (56, 156, 255), (255, 140, 40)];
const SHELF_COLOURS: [Rgb; 8] = [
    (232, 64, 92),
    (84, 206, 92),
    (66, 150, 250),
    (250, 186, 52),
    (190, 92, 244),
    (56, 212, 206),
    (250, 122, 190),
    (242, 118, 44),
];

const BREW_TIME: f64 = 7.0;
const RESULT_TIME: f64 = 7.5;
const FLIGHT: f64 = 1.5;

// ── Sprites ─────────────────────────────────────────────────────────
// Bottles: g glass, e empty glass, l liquid, h shine, s shaded liquid, c cork.

const BOTTLES: [&[&str]; 5] = [
    &["..ccc..", "..geg..", "..geg..", ".geeeg.", "glhlllg", "glhlllg", "gllllsg", ".gllsg.", "..ggg.."],
    &[".ccc.", ".geg.", "geeeg", "ghllg", "ghllg", "glllg", "glllg", "gllsg", "ggggg"],
    &["..ccc..", "..geg..", "..geg..", ".geeeg.", ".ghllg.", "ghllllg", "gllllsg", "ggggggg"],
    &[".cccc.", ".geeg.", "geeeeg", "ghlllg", "ghlllg", "gllllg", "glllsg", ".gggg."],
    &[".ccc.", ".geg.", "ghllg", "gllsg", ".ggg."],
];

const PROPS: [&[&str]; 3] = [
    // Books
    &["......mm.", "rr.bb.mm.", "rr.bbnmmn", "yy.bbnmmn", "rr.yynmmn", "rrnbbnyyn", "rrnbbnmmn"],
    // Skull
    &[".ooooo.", "ooooooo", "okkokko", "okkokko", "oookooo", ".ooooo.", ".okoko."],
    // Potted plant
    &[".v...v.", "vVv.vV.", ".vVvVv.", "..vVv..", ".ppppp.", "..ppp..", "..ppp.."],
];

const BOOK: &[&str] = &[".ooooo.ooooo.", "oOOOOoOOOOoo.", "oonnnononnnoo", "mmmmmmmmmmmmm"];
const MORTAR: &[&str] = &[".....qq", "....qq.", "aaaaaaa", ".aaaaA.", "..aaA..", ".aaaaA."];
const CAT_SIT: [&[&str]; 2] = [
    &["a..a.....", "aaaa.....", "yaya.....", "aaaa....t", ".aaaa...t", ".aaaaa..t", ".aaaaaa.t", ".a.aaaat."],
    &["a..a.....", "aaaa.....", "yaya.....", "aaaa.....", ".aaaa..tt", ".aaaaa.t.", ".aaaaaat.", ".a.aaaat."],
];
const CAT_SLEEP: &[&str] = &["......a.a", "..aaaaaaa", ".aaaaaaza", "aaaaaaaaa", "ttttaaaa."];

/// Ingredients: a main, b accent, w white, k dark.
const ITEMS: [(&[&str], Rgb, Rgb); 8] = [
    (&["..a..", ".awa.", "aawab", ".aab.", "..b.."], (110, 214, 255), (52, 130, 210)),
    (&["...aa", ".aaba", "aabaa", "abaa.", "b...."], (104, 212, 84), (48, 130, 52)),
    (&[".aaa.", "awaaa", "aaawa", "..b..", "..b.."], (228, 66, 72), (240, 222, 186)),
    (&["..a..", "..a..", "aawaa", ".aaa.", ".a.a."], (255, 226, 92), (255, 226, 92)),
    (&[".www.", "wwaaw", "wwakw", "wwaaw", ".www."], (96, 170, 90), (96, 170, 90)),
    (&["...aw", "..aaw", ".abaw", ".baa.", "b...."], (206, 200, 240), (130, 120, 180)),
    (&["..a..", ".aa..", ".aba.", "abbba", ".bbb."], (250, 104, 36), (255, 222, 96)),
    (&[".aaa.", "aab..", "aa...", "aab..", ".aaa."], (222, 226, 255), (150, 158, 214)),
];

const GHOST: &[&str] = &[
    "...wwwww...",
    "..wwwwwww..",
    ".wwwwwwwww.",
    ".wwkwwwkww.",
    "wwwkwwwkwww",
    "wwwwwwwwwww",
    "wwwwwkwwwww",
    ".wwwwwwwww.",
    ".wwwwwwwww.",
    ".wwwwwwwwd.",
    ".wwwwwwwdd.",
];

/// Draw a letter sprite with its bottom centre at (x, y), each letter a
/// `k` by `k` block.
fn sprite(c: &mut Canvas, rows: &[&str], x: f64, y: f64, k: i32, alpha: f64, ink: impl Fn(u8) -> Option<Rgb>) {
    let x0 = x.round() as i32 - rows[0].len() as i32 * k / 2;
    let y0 = y.round() as i32 - rows.len() as i32 * k;
    for (r, row) in rows.iter().enumerate() {
        for (i, ch) in row.bytes().enumerate() {
            if let Some(col) = ink(ch) {
                block(c, x0 + i as i32 * k, y0 + r as i32 * k, k, col, alpha);
            }
        }
    }
}

fn block(c: &mut Canvas, x: i32, y: i32, k: i32, col: Rgb, a: f64) {
    for dy in 0..k {
        for dx in 0..k {
            c.blend(x + dx, y + dy, col, a);
        }
    }
}

fn prop_ink(ch: u8) -> Option<Rgb> {
    Some(match ch {
        b'r' => (166, 48, 56),
        b'b' => (52, 86, 158),
        b'm' => (104, 60, 34),
        b'n' => (70, 118, 78),
        b'y' => (226, 180, 76),
        b'o' => (232, 220, 188),
        b'O' => (206, 190, 152),
        b'k' => (34, 26, 38),
        b'v' => (86, 176, 82),
        b'V' => (48, 122, 62),
        b'p' => (182, 96, 60),
        b'q' => (196, 160, 112),
        b'a' => (138, 138, 150),
        b'A' => (98, 98, 112),
        _ => return None,
    })
}

// ── The room ────────────────────────────────────────────────────────

/// Where everything stands, in pixels.
#[derive(Clone, Copy)]
struct Room {
    w: i32,
    h: i32,
    /// Size of one sprite letter.
    k: i32,
    floor: f64,
    cx: f64,
    cy: f64,
    rx: f64,
    ry: f64,
    /// Height of the potion's surface.
    top: f64,
    /// Where the fire sits.
    fire: f64,
    /// Is there space beside the cauldron for tables?
    sides: bool,
}

impl Room {
    fn new(w: i32, h: i32) -> Self {
        let (wf, hf) = (w as f64, h as f64);
        let rx = (wf * 0.26).min(hf * 0.2).max(2.5);
        let ry = rx * 0.72;
        let floor = hf * 0.80;
        let fire = hf * 0.88;
        let cy = fire - ry - rx * 0.28;
        let k = (wf / 145.0).min(hf / 80.0).round().max(1.0) as i32;
        Room { w, h, k, floor, cx: wf / 2.0, cy, rx, ry, top: cy - ry * 0.62, fire, sides: wf / 2.0 - rx * 1.5 > 20.0 * k as f64 && hf >= 44.0 }
    }

    /// Shelves as (left, right, height of the board).
    fn shelves(&self) -> Vec<(f64, f64, f64)> {
        let (w, h) = (self.w as f64, self.h as f64);
        if self.sides {
            let edge = self.cx - self.rx * 1.45;
            let mut v = Vec::new();
            // Short screens only have the height for one shelf a side.
            let rows: &[f64] = if h < 58.0 * self.k as f64 { &[0.36] } else { &[0.26, 0.45] };
            for f in rows {
                v.push((w * 0.03, edge, h * f));
                v.push((w - edge, w * 0.97, h * f));
            }
            v
        } else if h >= 44.0 {
            vec![(1.0, w - 2.0, h * 0.18), (1.0, w - 2.0, h * 0.34)]
        } else {
            let gap = self.cx - self.rx * 1.3;
            vec![(1.0, gap, h * 0.6), (w - gap, w - 2.0, h * 0.6)]
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Effect {
    Bubble,
    Fizz,
    Glow,
    Wisp,
    Still,
}
const EFFECTS: [Effect; 5] = [Effect::Bubble, Effect::Glow, Effect::Fizz, Effect::Wisp, Effect::Still];

struct Bottle {
    shape: usize,
    x: f64,
    y: f64,
    col: Rgb,
    effect: Effect,
    seed: i32,
}

/// The parts of the room that never change, and the light map.
struct Scene {
    room: Room,
    still: Layer,
    /// How strongly the fire and the potion reach each pixel.
    light: Vec<(f32, f32)>,
    bottles: Vec<Bottle>,
    /// Candle flames.
    candles: Vec<(f64, f64)>,
    cat: Option<(f64, f64)>,
}

impl Scene {
    fn new(w: i32, h: i32, rng: &mut ThreadRng) -> Self {
        let room = Room::new(w, h);
        let k = room.k;
        let kf = k as f64;
        let mut c = Canvas { w: w as usize, h: h as usize, pix: vec![(0, 0, 0); (w * h) as usize] };
        paint_stone(&mut c, &room);
        if room.sides {
            paint_window(&mut c, &room);
        }

        let (mut bottles, mut candles) = (Vec::new(), Vec::new());
        let mut n = rng.random_range(0..EFFECTS.len());
        // Backs first, so a lower shelf never covers the board above it.
        for (x0, x1, y) in room.shelves() {
            let deep = (h as f64 * 0.16).max(11.0 * kf);
            for py in (y - deep) as i32..y as i32 {
                for px in x0 as i32..=x1 as i32 {
                    let grain = 0.85 + 0.25 * hash(px / (4 * k), 3, 71);
                    let edge = px == x0 as i32 || px == x1 as i32;
                    let lit = smoothstep(0.0, 3.0, py as f64 - (y - deep));
                    c.set(px, py, if edge { (96, 62, 44) } else { scale((46, 32, 40), grain * (0.6 + 0.4 * lit)) });
                }
            }
        }
        for (x0, x1, y) in room.shelves() {
            for px in x0 as i32 - k..=x1 as i32 + k {
                for d in 0..2 * k {
                    c.set(px, y as i32 + d, scale(if d < k { (158, 106, 64) } else { (100, 62, 42) }, 0.88 + 0.2 * hash(px / 3, d, 5)));
                }
                c.blend(px, y as i32 + 2 * k, (10, 8, 18), 0.5);
            }

            // Fill the shelf from left to right.
            let mut x = x0 + 2.0 * kf;
            let mut last = 99;
            // At most one book, skull or plant a shelf; the rest are potions.
            let mut props = 0;
            loop {
                let pick = rng.random_range(0..13);
                let (rows, shape): (&[&str], usize) = if pick < 10 { (BOTTLES[pick % 5], pick % 5) } else { (PROPS[pick - 10], pick) };
                if shape == last || (shape >= 5 && props > 0) {
                    continue;
                }
                let wide = rows[0].len() as f64 * kf;
                if x + wide > x1 - 1.0 {
                    break;
                }
                last = shape;
                let mid = x + wide / 2.0;
                if shape < 5 {
                    n += 1;
                    let col = SHELF_COLOURS[(n * 3 + rng.random_range(0..2)) % SHELF_COLOURS.len()];
                    bottles.push(Bottle { shape, x: mid, y, col, effect: EFFECTS[n % EFFECTS.len()], seed: rng.random_range(0..9999) });
                } else {
                    props += 1;
                    sprite(&mut c, rows, mid, y, k, 1.0, prop_ink);
                }
                x += wide + rng.random_range(1..=3) as f64 * kf;
            }
        }

        let mut cat = None;
        if room.sides {
            let desk = h as f64 * 0.70;
            let (dx0, dx1) = (room.cx + room.rx * 1.75, w as f64 * 0.95);
            let foot = h as f64 * 0.88;
            for px in dx0 as i32..=dx1 as i32 {
                for d in 0..3 * k {
                    let col = [(172, 116, 70), (136, 88, 54), (88, 54, 38)][(d / k) as usize];
                    c.set(px, desk as i32 + d, scale(col, 0.9 + 0.16 * hash(px / 5, d, 9)));
                }
                let leg = px < dx0 as i32 + 3 * k || px > dx1 as i32 - 3 * k;
                for py in desk as i32 + 3 * k..foot as i32 {
                    if leg {
                        c.set(px, py, (96, 60, 42));
                    } else if py > room.floor as i32 {
                        c.blend(px, py, (8, 6, 16), 0.35);
                    }
                }
            }
            let at = |f: f64| dx0 + (dx1 - dx0) * f;
            sprite(&mut c, BOOK, at(0.30), desk, k, 1.0, prop_ink);
            candle(&mut c, at(0.62), desk, k, &mut candles);
            sprite(&mut c, MORTAR, at(0.84), desk, k, 1.0, prop_ink);

            let bx = room.cx - room.rx * 2.1;
            barrel(&mut c, bx, desk, foot, 7.0 * kf);
            barrel(&mut c, bx - 17.0 * kf, desk + 5.0 * kf, foot, 7.0 * kf);
            candle(&mut c, bx - 17.0 * kf, desk + 5.0 * kf, k, &mut candles);
            cat = Some((bx, desk));
        }

        let mut light = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f64 - room.cx, y as f64);
                let f = (dx / room.rx).hypot((dy - room.fire) / room.rx) / 3.4;
                let p = (dx / room.rx).hypot((dy - room.top) / room.rx) / 3.0;
                light.push(((1.0 - f).max(0.0).powi(2) as f32, (1.0 - p).max(0.0).powi(2) as f32));
            }
        }
        let still = Layer { w: c.w, h: c.h, solid: vec![true; c.pix.len()], pix: c.pix };
        Scene { room, still, light, bottles, candles, cat }
    }
}

fn paint_stone(c: &mut Canvas, r: &Room) {
    let (bw, bh) = (12 * r.k, 6 * r.k);
    for y in 0..r.h {
        for x in 0..r.w {
            let col = if (y as f64) < r.floor {
                let row = y / bh;
                let sx = x + if row % 2 == 0 { 0 } else { bw / 2 } + 900 * bw;
                let (bx, ix, iy) = (sx / bw, sx % bw, y % bh);
                let tone = 0.82 + 0.3 * hash(bx, row, 21) + 0.10 * hash(x, y, 22);
                let mut col = mix((74, 68, 94), (92, 78, 84), hash(bx, row, 23));
                if ix < r.k || iy < r.k {
                    col = (38, 34, 54);
                } else if iy < 2 * r.k {
                    col = scale(col, 1.18);
                }
                // The top of the room is a little darker.
                scale(col, tone * (0.72 + 0.28 * y as f64 / r.floor))
            } else {
                // Floor slabs, wider toward the viewer.
                let d = (y as f64 - r.floor) / (r.h as f64 - r.floor).max(1.0);
                let row = (d.sqrt() * 4.0) as i32;
                let u = (x as f64 - r.cx) / (0.7 + d) / (15.0 * r.k as f64) + if row % 2 == 0 { 0.0 } else { 0.5 };
                let seam = u.rem_euclid(1.0) < 0.07 || (((y as f64 - 1.0 - r.floor).max(0.0) / (r.h as f64 - r.floor).max(1.0)).sqrt() * 4.0) as i32 != row;
                let col = if seam { (44, 36, 46) } else { mix((96, 80, 84), (78, 68, 82), hash(u.floor() as i32, row, 31)) };
                scale(col, (0.75 + 0.3 * d) * (0.94 + 0.12 * hash(x, y, 32)))
            };
            c.set(x, y, col);
        }
    }
}

/// An arched window over the cauldron, with the moon outside.
fn paint_window(c: &mut Canvas, r: &Room) {
    let half = r.rx * 0.72;
    let (y0, y1) = (r.h as f64 * 0.07, r.h as f64 * 0.40);
    let arch = y0 + half;
    let moon = (r.cx + half * 0.35, y0 + half * 0.8);
    for y in y0 as i32 - 3 * r.k..=y1 as i32 + 2 * r.k {
        for x in (r.cx - half) as i32 - 3 * r.k..=(r.cx + half) as i32 + 3 * r.k {
            let (dx, dy) = (x as f64 - r.cx, y as f64);
            let d = if dy < arch { dx.hypot(dy - arch) - half } else { (dx.abs() - half).max(dy - y1) };
            if d < -0.3 {
                let bar = dx.abs() < r.k as f64 * 0.6 || (dy - (arch + (y1 - arch) * 0.4)).abs() < r.k as f64 * 0.6;
                let mut col = mix((12, 16, 52), (52, 56, 118), (dy - y0) / (y1 - y0));
                if hash(x, y, 41) > 0.965 {
                    col = (206, 212, 255);
                }
                let m = (dx + r.cx - moon.0).hypot(dy - moon.1);
                col = mix(col, (244, 240, 214), (half * 0.28 - m + 0.5).clamp(0.0, 1.0));
                c.set(x, y, if bar { (44, 36, 50) } else { col });
            } else if d < 2.2 * r.k as f64 {
                c.set(x, y, scale((128, 116, 134), 0.8 + 0.3 * hash(x / (3 * r.k), y / (3 * r.k), 43)));
            }
        }
    }
}

fn barrel(c: &mut Canvas, x: f64, top: f64, foot: f64, half: f64) {
    for y in top as i32..foot as i32 {
        let v = (y as f64 - top) / (foot - top);
        let r = half * (0.88 + 0.14 * (v * PI).sin());
        for px in (x - r).round() as i32..=(x + r).round() as i32 {
            let u = (px as f64 - x) / r;
            let hoop = (v - 0.2).abs() < 0.07 || (v - 0.78).abs() < 0.07;
            let base = if hoop { (118, 118, 132) } else { mix((156, 100, 58), (128, 78, 46), hash((u * 4.0).floor() as i32, 0, 51)) };
            c.set(px, y, scale(base, 1.08 - 0.5 * (u - 0.25).abs()));
        }
    }
}

fn candle(c: &mut Canvas, x: f64, y: f64, k: i32, flames: &mut Vec<(f64, f64)>) {
    sprite(c, &["ooO", "ooO", "ooO", "ooO"], x, y, k, 1.0, prop_ink);
    flames.push((x, y - 4.0 * k as f64));
}

// ── The mode ────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Idle,
    Dropping,
    Brewing,
    Result,
    Cooldown,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Magic {
    Ghost,
    Slime,
    Crystals,
    Firework,
    Bat,
    Portal,
}
const MAGIC: [Magic; 6] = [Magic::Ghost, Magic::Slime, Magic::Crystals, Magic::Firework, Magic::Bat, Magic::Portal];

/// An ingredient on its way from a shelf to the cauldron.
struct Item {
    kind: usize,
    from: (f64, f64),
    /// Seconds in the air; negative while it waits its turn.
    t: f64,
    done: bool,
}

struct Speck {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    full: f64,
    col: Rgb,
    /// Pull of gravity; steam has a small upward one.
    fall: f64,
    /// Steam puffs grow; sparks do not.
    puff: bool,
}

pub struct PotionLabMode {
    speed: f64,
    // User settings (see `params`).
    colour: usize,
    pace: f64,

    scene: Option<Scene>,
    t: f64,
    phase: Phase,
    phase_t: f64,
    magic: Magic,
    seed: u32,
    /// The potion's colour now, and the one it is turning into.
    potion: Rgb,
    target: Rgb,
    /// How hard it is boiling, 0..1.
    heat: f64,
    items: Vec<Item>,
    specks: Vec<Speck>,
}

impl PotionLabMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        let first = POTIONS[rand::rng().random_range(0..POTIONS.len())];
        Self {
            speed,
            colour: 0,
            pace: 1.0,
            scene: None,
            t: 0.0,
            phase: Phase::Idle,
            phase_t: 0.0,
            magic: Magic::Ghost,
            seed: 1,
            potion: first,
            target: first,
            heat: 0.15,
            items: Vec::new(),
            specks: Vec::new(),
        }
    }

    fn enter(&mut self, phase: Phase, rng: &mut ThreadRng) {
        self.phase = phase;
        self.phase_t = 0.0;
        let Some(scene) = &self.scene else { return };
        let r = scene.room;
        match phase {
            Phase::Dropping => {
                if self.colour == 0 {
                    let others: Vec<Rgb> = POTIONS.iter().copied().filter(|p| *p != self.target).collect();
                    self.target = others[rng.random_range(0..others.len())];
                }
                let shelves = r.shelves();
                let mut kind = rng.random_range(0..ITEMS.len());
                self.items.clear();
                for i in 0..rng.random_range(4..=6) {
                    let s = shelves[rng.random_range(0..shelves.len())];
                    let x = s.0 + (s.1 - s.0) * rng.random_range(0.15..0.85);
                    kind = (kind + rng.random_range(1..ITEMS.len())) % ITEMS.len();
                    self.items.push(Item { kind, from: (x, s.2 - 5.0 * r.k as f64), t: -0.75 * i as f64, done: false });
                }
            }
            Phase::Result => {
                let i = MAGIC.iter().position(|m| *m == self.magic).unwrap_or(0);
                self.magic = MAGIC[(i + rng.random_range(1..MAGIC.len())) % MAGIC.len()];
                self.seed = rng.random_range(0..100_000);
                for _ in 0..26 {
                    self.spark(r.cx, r.top, 1.5, rng);
                }
            }
            _ => {}
        }
    }

    /// A bright drop thrown up from the potion.
    fn spark(&mut self, x: f64, y: f64, force: f64, rng: &mut ThreadRng) {
        let Some(scene) = &self.scene else { return };
        let s = scene.room.rx / 16.0;
        let life = rng.random_range(0.5..1.1);
        let col = mix(self.potion, (255, 255, 235), rng.random_range(0.1..0.6));
        self.specks.push(Speck { x, y, vx: rng.random_range(-11.0..11.0) * s * force, vy: -rng.random_range(10.0..22.0) * s * force, life, full: life, col, fall: 36.0 * s, puff: false });
    }

    fn step_phase(&mut self, dt: f64, rng: &mut ThreadRng) {
        self.phase_t += dt;
        let next = match self.phase {
            Phase::Idle => (self.phase_t > 3.0).then_some(Phase::Dropping),
            Phase::Dropping => {
                let mut landed = Vec::new();
                for it in self.items.iter_mut().filter(|i| !i.done) {
                    it.t += dt;
                    if it.t >= FLIGHT {
                        it.done = true;
                        landed.push(it.kind);
                    }
                }
                let at = self.scene.as_ref().map(|s| (s.room.cx, s.room.top)).unwrap_or_default();
                for kind in landed {
                    self.potion = mix(mix(self.potion, self.target, 0.35), ITEMS[kind].1, 0.12);
                    for _ in 0..9 {
                        self.spark(at.0, at.1, 0.9, rng);
                    }
                }
                self.items.iter().all(|i| i.done).then_some(Phase::Brewing)
            }
            Phase::Brewing => (self.phase_t > BREW_TIME).then_some(Phase::Result),
            Phase::Result => (self.phase_t > RESULT_TIME).then_some(Phase::Cooldown),
            Phase::Cooldown => (self.phase_t > 3.0).then_some(Phase::Idle),
        };
        if let Some(p) = next {
            self.enter(p, rng);
        }
    }
}

impl Mode for PotionLabMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        let (w, h) = (width as i32, height as i32 * 2);
        if w < 4 || h < 8 {
            self.scene = None;
            return;
        }
        let mut rng = rand::rng();
        if self.scene.as_ref().is_none_or(|s| s.room.w != w || s.room.h != h) {
            self.scene = Some(Scene::new(w, h, &mut rng));
            self.items.clear();
            self.specks.clear();
            self.phase = Phase::Idle;
            self.phase_t = 0.0;
        }
        let dt = (dt * self.speed).min(0.1);
        self.t += dt;
        self.step_phase(dt * self.pace, &mut rng);

        let want = match self.phase {
            Phase::Idle => 0.15,
            Phase::Dropping => 0.35,
            Phase::Brewing => 0.45 + 0.55 * (self.phase_t / BREW_TIME).min(1.0),
            Phase::Result => 0.6,
            Phase::Cooldown => 0.2,
        };
        self.heat += (want - self.heat) * (dt * 1.5).min(1.0);
        if self.phase != Phase::Idle {
            self.potion = mix_slow(self.potion, self.target, dt);
        }

        let Some(r) = self.scene.as_ref().map(|s| s.room) else { return };
        let s = r.rx / 16.0;
        if rng.random_bool((dt * self.heat * 9.0).min(1.0)) {
            let x = r.cx + rng.random_range(-0.7..0.7) * r.rx;
            self.spark(x, r.top, 0.45, &mut rng);
        }
        // A few thin puffs of steam, never enough to hide the room.
        if rng.random_bool((dt * (0.4 + self.heat * 2.2)).min(1.0)) {
            let life = rng.random_range(1.8..3.0);
            let x = r.cx + rng.random_range(-0.6..0.6) * r.rx;
            self.specks.push(Speck { x, y: r.top, vx: 0.0, vy: -9.0 * s, life, full: life, col: mix(self.potion, (225, 220, 235), 0.6), fall: 0.0, puff: true });
        }
        // Embers from the fire.
        if rng.random_bool((dt * 1.6).min(1.0)) {
            let life = rng.random_range(0.6..1.4);
            let side = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
            self.specks.push(Speck { x: r.cx + side * r.rx * 0.8, y: r.fire, vx: side * 4.0 * s, vy: -12.0 * s, life, full: life, col: (255, 170, 70), fall: -4.0, puff: false });
        }
        let t = self.t;
        for p in &mut self.specks {
            p.life -= dt;
            p.vy += p.fall * dt;
            if p.puff {
                p.vx = 3.0 * s * (t * 1.3 + p.y * 0.15 / s + p.full * 9.0).sin();
            }
            p.x += p.vx * dt;
            p.y += p.vy * dt;
        }
        // Drops that fall back into the pot are gone.
        self.specks.retain(|p| p.life > 0.0 && !(p.fall > 0.0 && p.vy > 0.0 && p.y > r.top && (p.x - r.cx).abs() < r.rx));
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let scene = match &self.scene {
            Some(s) if s.room.w == width as i32 && s.room.h == height as i32 * 2 => s,
            _ => return blank(width as usize, height as usize),
        };
        let r = &scene.room;
        let mut c = Canvas::from_layer(&scene.still);
        for b in &scene.bottles {
            paint_bottle(&mut c, b, r.k, self.t);
        }
        for &(x, y) in &scene.candles {
            paint_flame(&mut c, x, y, r.k as f64, self.t + x);
        }
        if let Some((x, y)) = scene.cat {
            self.paint_cat(&mut c, x, y, r.k);
        }
        self.paint_light(&mut c, scene);
        self.paint_fire(&mut c, r);
        self.paint_cauldron(&mut c, r);
        for p in self.specks.iter().filter(|p| p.puff) {
            let age = 1.0 - p.life / p.full;
            c.disk(p.x, p.y, (1.0 + 2.6 * age) * r.rx / 16.0, p.col, 0.30 * (1.0 - age));
        }
        if self.phase == Phase::Result {
            self.paint_magic(&mut c, r);
        }
        self.paint_items(&mut c, r);
        for p in self.specks.iter().filter(|p| !p.puff) {
            block(&mut c, p.x.round() as i32, p.y.round() as i32, r.k, p.col, (p.life / p.full * 2.0).min(1.0));
        }
        c.to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("colour", "Potion colour", COLOURS, self.colour),
            Param::slider("pace", "Brewing speed", 0.5, 3.0, 0.25, self.pace),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "colour" => {
                self.colour = (value.max(0.0) as usize).min(COLOURS.len() - 1);
                if self.colour > 0 {
                    self.target = POTIONS[self.colour - 1];
                    self.potion = self.target;
                }
            }
            "pace" => self.pace = value.clamp(0.5, 3.0),
            _ => {}
        }
    }
}

/// `mix` toward a colour, never stalling on rounding.
fn mix_slow(a: Rgb, b: Rgb, dt: f64) -> Rgb {
    let step = (dt * 130.0).ceil() as i32;
    let f = |x: u8, y: u8| (x as i32 + (y as i32 - x as i32).clamp(-step, step)) as u8;
    (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

// ── Drawing ─────────────────────────────────────────────────────────

fn paint_flame(c: &mut Canvas, x: f64, y: f64, k: f64, t: f64) {
    let tall = 2.0 + 1.2 * vnoise1(t * 7.0, 61);
    let lean = (vnoise1(t * 3.0, 62) - 0.5) * 1.2;
    for i in 0..(tall * k).ceil() as i32 {
        let f = i as f64 / (tall * k);
        block(c, (x - k / 2.0 + lean * k * f).round() as i32, y as i32 - 1 - i, k as i32, mix((255, 236, 150), (255, 140, 40), f), 1.0);
    }
    let reach = 6.0 * k;
    let ri = reach as i32;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let d = (dx as f64).hypot(dy as f64) / reach;
            if d < 1.0 {
                c.glow(x as i32 + dx, y as i32 - k as i32 + dy, (255, 150, 60), 0.16 * (1.0 - d));
            }
        }
    }
}

fn paint_bottle(c: &mut Canvas, b: &Bottle, k: i32, t: f64) {
    let rows = BOTTLES[b.shape];
    let (cols, tall) = (rows[0].len() as i32, rows.len() as i32);
    let (x0, y0) = (b.x.round() as i32 - cols * k / 2, b.y.round() as i32 - tall * k);
    let h = |i: i32, n: u32| hash(b.seed, i, n);
    let pulse = 0.5 + 0.5 * (t * (0.9 + 0.8 * h(0, 80)) + h(1, 80) * TAU).sin();

    // A glowing potion lights the shelf around it.
    if b.effect == Effect::Glow {
        let (mx, my) = (b.x.round() as i32, y0 + tall * k * 6 / 10);
        let reach = 9 * k;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let d = (dx as f64).hypot(dy as f64) / reach as f64;
                if d < 1.0 {
                    c.glow(mx + dx, my + dy, b.col, (0.12 + 0.34 * pulse) * (1.0 - d));
                }
            }
        }
    }
    let open = matches!(b.effect, Effect::Fizz | Effect::Wisp);
    let liquid = if b.effect == Effect::Glow { mix(b.col, (255, 255, 240), 0.15 + 0.4 * pulse) } else { b.col };
    for (r, row) in rows.iter().enumerate() {
        for (i, ch) in row.bytes().enumerate() {
            let col = match ch {
                b'g' => mix((176, 200, 214), b.col, 0.25),
                b'e' => (66, 68, 88),
                b'l' => liquid,
                b's' => scale(liquid, 0.68),
                b'h' => mix(liquid, (255, 255, 255), 0.62),
                b'c' if open => continue,
                b'c' => (188, 138, 88),
                _ => continue,
            };
            block(c, x0 + i as i32 * k, y0 + r as i32 * k, k, col, 1.0);
        }
    }
    let wet = |r: i32, i: i32| r >= 0 && r < tall && i >= 0 && i < cols && matches!(rows[r as usize].as_bytes()[i as usize], b'l' | b'h' | b's');
    let first = (0..tall).find(|r| (0..cols).any(|i| wet(*r, i))).unwrap_or(0);
    let bright = mix(b.col, (255, 255, 255), 0.7);
    match b.effect {
        // Bubbles climb through the liquid and pop at the surface.
        Effect::Bubble => {
            for n in 0..4 {
                let run = t * (0.35 + 0.3 * h(n, 81)) + h(n, 82);
                let i = 1 + (hash(b.seed + n, run.floor() as i32, 83) * (cols - 2) as f64) as i32;
                let r = tall - 2 - (run.fract() * (tall - 1 - first) as f64) as i32;
                if wet(r, i) {
                    block(c, x0 + i * k, y0 + r * k, k, bright, 0.9);
                }
            }
        }
        // Foam at the neck and tiny sparks jumping out of it.
        Effect::Fizz => {
            for i in cols / 2 - 1..=cols / 2 + 1 {
                if hash(i, (t * 6.0) as i32, b.seed as u32) > 0.3 {
                    block(c, x0 + i * k, y0, k, mix(b.col, (255, 255, 255), 0.75), 1.0);
                }
            }
            for n in 0..5 {
                let run = t * (1.1 + 0.5 * h(n, 84)) + h(n, 85);
                let f = run.fract();
                let side = hash(b.seed + n, run.floor() as i32, 86) * 2.0 - 1.0;
                let x = b.x + side * 4.0 * k as f64 * f;
                let y = y0 as f64 - (7.0 * f - 6.0 * f * f) * k as f64;
                block(c, x.round() as i32, y.round() as i32, k, bright, 1.0 - f);
            }
        }
        // A thin curl of coloured smoke.
        Effect::Wisp => {
            for n in 0..8 {
                let f = (n as f64 / 8.0 + t * 0.16).fract();
                let x = b.x + (f * 6.0 - t * 1.1 + h(2, 87) * 6.0).sin() * 2.2 * f * k as f64;
                block(c, x.round() as i32, (y0 as f64 + k as f64 - f * 9.0 * k as f64).round() as i32, k, mix(b.col, (220, 220, 235), 0.3), 0.75 * (1.0 - f));
            }
        }
        Effect::Glow | Effect::Still => {}
    }
}

impl PotionLabMode {
    /// Firelight and potion light, multiplied into what they fall on.
    fn paint_light(&self, c: &mut Canvas, scene: &Scene) {
        let fire = 1.15 + 0.35 * vnoise1(self.t * 5.0, 90);
        let glow = 0.35 + 0.9 * self.heat;
        let p = [self.potion.0 as f64 / 255.0, self.potion.1 as f64 / 255.0, self.potion.2 as f64 / 255.0];
        for (px, l) in c.pix.iter_mut().zip(&scene.light) {
            if l.0 <= 0.0 && l.1 <= 0.0 {
                continue;
            }
            let (f, g) = (l.0 as f64 * fire, l.1 as f64 * glow);
            let k = |v: u8, warm: f64, tint: f64| (v as f64 * (1.0 + f * warm + g * tint)).min(255.0) as u8;
            *px = (k(px.0, 1.5, p[0]), k(px.1, 0.75, p[1]), k(px.2, 0.15, p[2]));
        }
    }

    fn paint_cat(&self, c: &mut Canvas, x: f64, y: f64, k: i32) {
        let awake = !matches!(self.phase, Phase::Idle | Phase::Cooldown);
        let blink = (self.t * 0.37).fract() < 0.04;
        let ink = |ch: u8| {
            Some(match ch {
                b'a' => (214, 128, 62),
                b't' => (176, 92, 44),
                b'y' if !blink => (40, 34, 30),
                b'y' | b'z' => (150, 78, 40),
                _ => return None,
            })
        };
        if awake {
            // It faces the cauldron, which is on its right.
            let rows: Vec<String> = CAT_SIT[(self.t * 1.4) as usize % 2].iter().map(|r| r.chars().rev().collect()).collect();
            let rows: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
            sprite(c, &rows, x, y, k, 1.0, ink);
        } else {
            sprite(c, CAT_SLEEP, x, y, k, 1.0, ink);
        }
    }

    fn paint_fire(&self, c: &mut Canvas, r: &Room) {
        let half = r.rx * 0.8;
        let base = r.fire + r.rx * 0.12;
        for x in (r.cx - half) as i32..=(r.cx + half) as i32 {
            let u = (x as f64 - r.cx) / half;
            let n = vnoise2(x as f64 * 5.0 / r.rx, self.t * 3.2, 92);
            let tall = r.rx * (0.18 + 0.75 * n * (1.0 - u * u)) * (0.85 + 0.3 * self.heat);
            for i in 0..tall as i32 {
                let f = i as f64 / tall;
                let col = if f < 0.35 { mix((255, 240, 160), (255, 190, 60), f / 0.35) } else { mix((255, 180, 50), (214, 62, 24), (f - 0.35) / 0.65) };
                c.set(x, base as i32 - i, col);
            }
            // Logs.
            for d in 0..(r.rx * 0.18).ceil() as i32 {
                let col = if hash(x / r.k, d / r.k + (self.t * 1.5) as i32, 93) > 0.86 { (255, 130, 40) } else { scale((104, 62, 40), 1.0 - 0.25 * (d % 2) as f64) };
                c.set(x, base as i32 + d, col);
            }
        }
    }

    fn paint_cauldron(&self, c: &mut Canvas, r: &Room) {
        // Legs, body, then the open top.
        for side in [-1.0, 1.0] {
            let half = (r.rx * 0.07).max(0.5);
            for y in r.cy as i32..=(r.fire + r.rx * 0.14) as i32 {
                let x = r.cx + side * r.rx * (0.62 + 0.10 * (y as f64 - r.cy) / r.ry);
                for px in (x - half).round() as i32..=(x + half).round() as i32 {
                    c.set(px, y, (40, 38, 50));
                }
            }
        }
        for y in r.top as i32..=(r.cy + r.ry).round() as i32 {
            let v = (y as f64 - r.cy) / r.ry;
            let half = r.rx * (1.0 - v * v).max(0.0).sqrt();
            for x in (r.cx - half).round() as i32..=(r.cx + half).round() as i32 {
                let u = (x as f64 - r.cx) / r.rx;
                let shine = (1.0 - ((u + 0.42) * 3.0).hypot((v + 0.1) * 1.7)).max(0.0);
                let mut col = scale((66, 64, 82), 1.1 - 0.55 * u.abs());
                col = mix(col, (168, 172, 198), 0.55 * shine);
                // The fire lights it from below.
                col = mix(col, (220, 104, 44), 0.6 * smoothstep(0.35, 1.0, v));
                c.set(x, y, col);
            }
        }
        let (ox, oy) = (r.rx * 1.02, (r.rx * 0.24).max(1.2));
        let (ix, iy) = (r.rx * 0.88, (r.rx * 0.165).max(0.9));
        let light = mix(self.potion, (255, 255, 255), 0.45);
        for y in (r.top - oy).floor() as i32..=(r.top + oy).ceil() as i32 {
            for x in (r.cx - ox).floor() as i32..=(r.cx + ox).ceil() as i32 {
                let (dx, dy) = (x as f64 - r.cx, y as f64 - r.top);
                if (dx / ix).hypot(dy / iy) <= 1.0 {
                    // Slow swirls in the potion.
                    let a = (dy / iy).atan2(dx / ix);
                    let d = (dx / ix).hypot(dy / iy);
                    let v = (a * 2.0 + d * 5.0 - self.t * (1.0 + 2.5 * self.heat)).sin();
                    let col = if v > 0.55 { light } else { mix(self.potion, scale(self.potion, 0.7), (0.4 - v * 0.6).clamp(0.0, 1.0)) };
                    c.set(x, y, col);
                } else if (dx / ox).hypot(dy / oy) <= 1.0 {
                    c.set(x, y, if dy > 0.0 { mix((142, 142, 164), (92, 90, 110), (dx / ox).abs()) } else { (92, 90, 112) });
                }
            }
        }
        // Fat bubbles swelling on the surface.
        for n in 0..5 {
            let run = self.t * (0.5 + 0.9 * self.heat) + n as f64 * 0.37;
            let f = run.fract();
            if hash(n, run.floor() as i32, 95) > 0.25 + self.heat {
                continue;
            }
            let x = r.cx + (hash(n, run.floor() as i32, 96) * 1.5 - 0.75) * ix;
            let size = r.rx * 0.13 * f + 0.4;
            c.disk(x, r.top - size * 0.5, size, mix(self.potion, (255, 255, 255), 0.25), 0.95);
            if size > 1.3 {
                c.put(x - size * 0.4, r.top - size, (255, 255, 255), 0.9);
            }
        }
        // The ladle stirs by itself while it brews.
        if self.phase == Phase::Brewing {
            let a = self.phase_t * 2.6;
            let rise = r.rx * 1.25 * smoothstep(0.0, 0.6, self.phase_t) * smoothstep(0.0, 0.6, BREW_TIME - self.phase_t);
            let foot = (r.cx + a.cos() * ix * 0.55, r.top + a.sin() * iy * 0.5);
            for i in 0..=(rise as i32 * 2) {
                let f = i as f64 / 2.0;
                let x = foot.0 + f * 0.35 + a.cos() * f * 0.12;
                block(c, x.round() as i32, (foot.1 - f).round() as i32, r.k.max((r.rx / 12.0) as i32), if f > rise - r.rx * 0.2 { (226, 180, 96) } else { (178, 122, 74) }, 1.0);
            }
        }
    }

    fn paint_items(&self, c: &mut Canvas, r: &Room) {
        for it in self.items.iter().filter(|i| !i.done && i.t > 0.0) {
            let f = smoothstep(0.0, 1.0, it.t / FLIGHT) * 0.6 + (it.t / FLIGHT).powi(2) * 0.4;
            let high = it.from.1.min(r.top) - r.h as f64 * 0.12;
            let at = |f: f64| {
                let q = 1.0 - f;
                (q * q * it.from.0 + 2.0 * q * f * (it.from.0 * 0.35 + r.cx * 0.65) + f * f * r.cx, q * q * it.from.1 + 2.0 * q * f * high + f * f * r.top)
            };
            let (rows, a, b) = ITEMS[it.kind];
            for n in 1..7 {
                let p = at((f - n as f64 * 0.045).max(0.0));
                if hash(n, (self.t * 9.0) as i32, 97) > 0.4 {
                    block(c, (p.0 + 3.0 * hash(n, it.kind as i32, 98) - 1.5).round() as i32, p.1.round() as i32, r.k, (255, 244, 190), 0.8 - n as f64 * 0.1);
                }
            }
            let (x, y) = at(f);
            sprite(c, rows, x, y + 2.5 * r.k as f64, r.k, 1.0, |ch| match ch {
                b'a' => Some(a),
                b'b' => Some(b),
                b'w' => Some((250, 250, 255)),
                b'k' => Some((20, 18, 26)),
                _ => None,
            });
        }
    }

    // ── What comes out of the pot ───────────────────────────────────

    fn paint_magic(&self, c: &mut Canvas, r: &Room) {
        let t = self.phase_t;
        // `up` grows it out of the pot, `out` ends it.
        let up = smoothstep(0.0, 1.6, t);
        let out = smoothstep(0.0, 1.3, RESULT_TIME - t);
        let s = r.rx / 16.0;
        let head = r.top - r.h as f64 * 0.04;
        let pale = mix(self.potion, (255, 255, 255), 0.5);
        match self.magic {
            Magic::Ghost => {
                let k = r.k.max((s * 1.6) as i32);
                let x = r.cx + (t * 1.1).sin() * r.rx * 0.8 * up;
                let y = r.top + 6.0 * s - (r.top - r.h as f64 * 0.32) * up + (t * 2.2).sin() * 1.5 * s;
                let look = if (t * 1.1).cos() > 0.0 { 1 } else { -1 };
                let tail = [&["ww.www.ww..", "w...w...w.."], &[".www.www.w.", "..w...w...."]][(t * 4.0) as usize % 2];
                let rows: Vec<&str> = GHOST.iter().chain(tail.iter()).copied().collect();
                let y1 = y + 2.0 * k as f64;
                sprite(c, &rows, x, y1, k, 0.9 * out * up, |ch| match ch {
                    b'w' | b'k' => Some((228, 238, 255)),
                    b'd' => Some((178, 196, 232)),
                    _ => None,
                });
                sprite(c, &rows, x + (look * k / 2) as f64, y1, k, out * up, |ch| (ch == b'k').then_some((30, 28, 54)));
            }
            Magic::Slime => {
                // Oozes up, wobbles, looks about, then sinks back in.
                let grow = up * out;
                let hop = (t * 3.4).sin();
                let (rx, ry) = (11.0 * s * grow * (1.0 + 0.07 * hop), 11.0 * s * grow * (1.0 - 0.10 * hop));
                let base = r.top + 1.5 * s;
                for y in (base - ry) as i32..=base as i32 {
                    let v = (base - y as f64) / ry.max(0.5);
                    let half = rx * (1.0 - v.powf(2.4)).max(0.0).sqrt();
                    for x in (r.cx - half).round() as i32..=(r.cx + half).round() as i32 {
                        let u = (x as f64 - r.cx) / rx.max(0.5);
                        let edge = (x as f64 - r.cx).abs() > half - 1.2 || v > 0.93;
                        let shine = (u + 0.2).hypot((v - 0.84) * 1.5) < 0.12;
                        let col = if shine { (255, 255, 255) } else if edge { scale(self.potion, 0.7) } else { mix(self.potion, pale, v * 0.7) };
                        c.set(x, y, col);
                    }
                }
                if grow > 0.5 {
                    let look = (t * 1.3).sin() * 1.4 * s;
                    for side in [-1.0, 1.0] {
                        let (ex, ey) = (r.cx + side * 4.2 * s, base - ry * 0.55);
                        if (t * 0.45).fract() < 0.05 {
                            continue;
                        }
                        c.disk(ex, ey, 2.0 * s, (250, 252, 255), 1.0);
                        c.disk(ex + look, ey, 1.0 * s, (24, 20, 34), 1.0);
                    }
                }
            }
            Magic::Crystals => {
                // A fan of shards, the outer ones first and shorter.
                for i in [0, 6, 1, 5, 2, 4, 3] {
                    let a = (i as f64 - 3.0) * 0.36;
                    let grow = smoothstep(0.0, 1.2, t - 0.12 * (3 - (i as i32 - 3).abs()) as f64) * out;
                    let long = (25.0 - 2.6 * (i as f64 - 3.0).abs() + 5.0 * hash(i, 1, self.seed)) * s * grow;
                    let wide = (2.6 + 1.2 * hash(i, 2, self.seed)) * s;
                    let (ux, uy) = (a.sin(), -a.cos());
                    let foot = (r.cx + (i as f64 - 3.0) * 2.6 * s, r.top + s);
                    let reach = (long + wide) as i32 + 1;
                    for y in foot.1 as i32 - reach..=foot.1 as i32 {
                        for x in foot.0 as i32 - reach..=foot.0 as i32 + reach {
                            let (dx, dy) = (x as f64 - foot.0, y as f64 - foot.1);
                            let (along, across) = (dx * ux + dy * uy, dx * -uy + dy * ux);
                            let half = if along > long * 0.75 { wide * (long - along) / (long * 0.25).max(0.1) } else { wide };
                            if along >= 0.0 && along <= long && across.abs() <= half {
                                let col = if across < -half * 0.2 { pale } else if across < half * 0.45 { self.potion } else { scale(self.potion, 0.62) };
                                c.set(x, y, col);
                            }
                        }
                    }
                    let f = (t * 0.8 + hash(i, 3, self.seed)).fract();
                    if f < 0.3 && grow > 0.9 {
                        let (x, y) = ((foot.0 + ux * long * 0.7).round() as i32, (foot.1 + uy * long * 0.7).round() as i32);
                        for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                            block(c, x + dx * r.k, y + dy * r.k, r.k, (255, 255, 255), if dx == 0 && dy == 0 { 1.0 } else { 0.7 });
                        }
                    }
                }
            }
            Magic::Firework => {
                for n in 0..7 {
                    let at = t - 0.1 - n as f64 * 0.75;
                    if at < 0.0 {
                        continue;
                    }
                    let h = |i: i32| hash(n, i, self.seed);
                    let col = [pale, (255, 208, 90), (255, 110, 130), (110, 214, 255), self.potion][n as usize % 5];
                    let to = (r.cx + (h(1) * 2.0 - 1.0) * (r.w as f64 * 0.3).min(r.rx * 2.6), r.h as f64 * (0.14 + 0.22 * h(2)));
                    if at < 0.7 {
                        for j in 0..5 {
                            let f = 1.0 - (1.0 - ((at - j as f64 * 0.03) / 0.7).max(0.0)).powi(2);
                            block(c, (r.cx + (to.0 - r.cx) * f).round() as i32, (r.top + (to.1 - r.top) * f).round() as i32, r.k, mix((255, 250, 210), col, j as f64 / 5.0), 1.0 - 0.18 * j as f64);
                        }
                    } else {
                        let b = (at - 0.7) / 1.9;
                        if b < 1.0 {
                            let size = 14.0 * s * (1.0 - (1.0 - b).powi(3));
                            for i in 0..26 {
                                let a = i as f64 * TAU / 26.0;
                                let d = size * if i % 2 == 0 { 1.0 } else { 0.6 };
                                for j in 0..3 {
                                    let d = d * (1.0 - 0.14 * j as f64);
                                    let y = to.1 + a.sin() * d + 6.0 * s * b * b;
                                    block(c, (to.0 + a.cos() * d).round() as i32, y.round() as i32, r.k, if j == 0 { mix(col, (255, 255, 255), 0.6 * (1.0 - b)) } else { col }, (1.0 - b * b) * (1.0 - 0.3 * j as f64));
                                }
                            }
                        }
                    }
                }
            }
            Magic::Bat => {
                // Figure of eight above the pot, wings on a sine.
                let a = t * 1.5;
                let wide = (r.w as f64 * 0.3).min(r.rx * 2.4);
                let home = r.h as f64 * 0.30;
                let x = r.cx + a.sin() * wide * up * out;
                let y = r.top + (home - r.top) * up * out + (a * 2.0).sin() * r.h as f64 * 0.07 * up;
                let flap = (t * 11.0).sin();
                let (body, wing) = ((74, 48, 104), (158, 116, 204));
                let span = 10.0 * s.max(0.6);
                for side in [-1.0, 1.0] {
                    for i in 0..=(span * 1.5) as i32 {
                        let f = i as f64 / (span * 1.5);
                        let wx = x + side * (1.5 * s + f * span);
                        // The tip moves furthest and lags behind the shoulder.
                        let wy = y - flap * 5.0 * s * f.powf(1.4) - (f * PI).sin() * 2.0 * s;
                        let deep = (4.5 * (1.0 - f * 0.6) - 1.4 * (f * 9.0).sin().abs()) * s;
                        for d in 0..=deep.max(0.0) as i32 {
                            c.put(wx, wy + d as f64, if d == 0 { body } else { wing }, 1.0);
                        }
                    }
                    c.disk(x + side * 1.7 * s, y - 3.2 * s, 0.9 * s, body, 1.0);
                }
                c.disk(x, y, 3.0 * s.max(0.6), body, 1.0);
                for side in [-1.0, 1.0] {
                    block(c, (x + side * 1.4 * s - 0.5).round() as i32, (y - 0.6 * s).round() as i32, r.k, (255, 220, 90), 1.0);
                }
            }
            Magic::Portal => {
                // A ring of light with another sky inside it.
                let big = up * out;
                let (rx, ry) = (15.0 * s * big, 12.0 * s * big);
                let (x0, y0) = (r.cx, (head - 13.0 * s).max(ry));
                for y in (y0 - ry * 1.3) as i32..=(y0 + ry * 1.3) as i32 {
                    for x in (x0 - rx * 1.3) as i32..=(x0 + rx * 1.3) as i32 {
                        let (dx, dy) = ((x as f64 - x0) / rx.max(0.5), (y as f64 - y0) / ry.max(0.5));
                        let d = dx.hypot(dy);
                        let a = dy.atan2(dx);
                        let wave = (a * 3.0 + d * 7.0 - t * 5.0).sin();
                        if d < 0.78 {
                            let mut col = mix((14, 10, 40), scale(self.potion, 0.55), (0.5 + 0.5 * (a * 2.0 - d * 6.0 + t * 1.5).sin()) * d);
                            if hash(x, y, self.seed) > 0.95 {
                                col = (240, 240, 255);
                            }
                            c.set(x, y, col);
                        } else if d < 1.0 + 0.10 * wave {
                            c.set(x, y, if wave > 0.2 { pale } else { self.potion });
                        }
                    }
                }
            }
        }
    }
}
