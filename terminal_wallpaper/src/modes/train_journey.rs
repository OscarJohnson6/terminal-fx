// ===== src/modes/train_journey.rs =====
//
// TrainJourneyMode
//
// A steam train crossing the country, in half-block pixels.
//
//   - An engine with turning side rods pulls a tender, a few cars and a
//     caboose through farmland, pine forest, mountains (with a tunnel),
//     a lake (on a long bridge) and a town.
//   - It brakes for stations. People get on and off, a porter loads a
//     crate, and sometimes a yellow shunter swaps one of the cars.
//   - Birds, a plane with a banner, a balloon and a distant train pass.
//
// How the view works: everything has a place `wx` along the line. The
// ground is a flat plane seen in perspective, where a depth `p` of 1 is
// the track, less is farther away and more is closer. A thing at depth
// `p` is drawn at `centre + (wx - focus) * p`, so lakes, roads, trees
// and houses all slide past at the right speed for their distance.
//
// The line is a list of `Region`s, made ahead of the train and dropped
// behind it. A station sits at the end of each one.
//
// Settings: time of day, train speed, cars, stops, scenery, flybys.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{self, cycle_phase, hash, light_at, mix, scale, smoothstep, vnoise1, Canvas, Cloud, Layer, Light, Rgb, CYCLE_TIMES};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::collections::VecDeque;
use std::f64::consts::TAU;

const STOPS: &[&str] = &["Never", "Rare", "Normal", "Often"];
const STOP_SECS: [f64; 4] = [0.0, 110.0, 60.0, 32.0];
const SCENERY: &[&str] = &["Journey", "Farmland", "Forest", "Mountains", "Lake", "Town"];
const NAMES: &[&str] = &["OAKDALE", "PINEHILL", "LAKESIDE", "STONEY", "MILLTOWN", "ELMWOOD", "REDHILL", "ASHFORD"];
const BANNERS: &[&str] = &["HELLO", "ALL ABOARD", "HAVE FUN"];

/// Cruising speed in pixels per second at normal train speed.
const CRUISE: f64 = 26.0;
/// Seconds for one day and night.
const DAY_SECS: f64 = 240.0;
/// Seconds at a platform, and when a car swap starts during a stop.
/// Depth of the distant line, high enough to see over the train.
const FAR_LINE: f64 = 0.22;
const DWELL: f64 = 13.0;
const SWAP_AT: f64 = 9.0;
const SWAP_SECS: f64 = 13.0;

const STEEL: Rgb = (150, 152, 158);
const COAL: Rgb = (44, 42, 46);
const RED: Rgb = (172, 48, 44);
const GOLD: Rgb = (232, 190, 84);
const SKIN: Rgb = (232, 188, 150);
const COATS: &[Rgb] = &[(200, 70, 70), (70, 110, 190), (230, 190, 80), (90, 150, 90), (150, 90, 160), (240, 240, 235)];
/// Stand-ins inside sprites, replaced when drawn: window glass, a lamp.
const GLASS: Rgb = (1, 2, 3);
const LAMP: Rgb = (1, 2, 4);

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

// ── Tiny font (3 x 5) for station signs and banners ─────────────────

fn glyph(ch: char) -> [u8; 5] {
    match ch {
        'A' => [2, 5, 7, 5, 5],
        'B' => [6, 5, 6, 5, 6],
        'C' => [3, 4, 4, 4, 3],
        'D' => [6, 5, 5, 5, 6],
        'E' => [7, 4, 6, 4, 7],
        'F' => [7, 4, 6, 4, 4],
        'G' => [3, 4, 5, 5, 3],
        'H' => [5, 5, 7, 5, 5],
        'I' => [7, 2, 2, 2, 7],
        'K' => [5, 5, 6, 5, 5],
        'L' => [4, 4, 4, 4, 7],
        'M' => [5, 7, 7, 5, 5],
        'N' => [6, 5, 5, 5, 5],
        'O' => [7, 5, 5, 5, 7],
        'P' => [6, 5, 6, 4, 4],
        'R' => [6, 5, 6, 5, 5],
        'S' => [3, 4, 2, 1, 6],
        'T' => [7, 2, 2, 2, 2],
        'U' => [5, 5, 5, 5, 7],
        'V' => [5, 5, 5, 5, 2],
        'W' => [5, 5, 7, 7, 5],
        'Y' => [5, 5, 2, 2, 2],
        _ => [0; 5],
    }
}

fn text(c: &mut Canvas, x: i32, y: i32, s: &str, col: Rgb) {
    for (i, ch) in s.chars().enumerate() {
        for (dy, bits) in glyph(ch).iter().enumerate() {
            for dx in 0..3 {
                if bits >> (2 - dx) & 1 == 1 {
                    c.set(x + i as i32 * 4 + dx, y + dy as i32, col);
                }
            }
        }
    }
}

fn text_width(s: &str) -> i32 {
    s.len() as i32 * 4 - 1
}

// ── Rolling stock ───────────────────────────────────────────────────

/// Sprites are 17 rows tall; the bottom row stands on the rail.
const CAR_H: usize = 17;
const ENGINE_W: f64 = 32.0;
const TENDER: usize = 10;
const CABOOSE: usize = 9;
const SHUNTER: usize = 11;
const ENGINE: usize = 12;
/// Cars 0-2 carry passengers, 3-8 freight.
const FREIGHT: std::ops::Range<usize> = 3..9;

fn rect(l: &mut Layer, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
    for yy in y..y + h {
        for xx in x..x + w {
            l.set(xx, yy, c);
        }
    }
}

/// A round tank or boiler lying down: light on top, dark below.
fn barrel(l: &mut Layer, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
    for i in 0..h {
        let f = i as f64 / (h - 1) as f64;
        rect(l, x, y + i, w, 1, scale(c, 1.28 - 0.75 * f + if i == 1 { 0.15 } else { 0.0 }));
    }
}

fn small_wheels(l: &mut Layer, xs: &[i32]) {
    for &x in xs {
        rect(l, x - 1, 14, 3, 3, COAL);
        l.set(x, 15, STEEL);
    }
}

fn make_stock() -> Vec<Layer> {
    let mut out = Vec::new();
    let base = |w: usize| {
        let mut l = Layer::new(w, CAR_H);
        rect(&mut l, 0, 13, w as i32, 1, (58, 52, 52));
        small_wheels(&mut l, &if w > 20 { vec![3, 6, 15, 18] } else { vec![3, w as i32 - 4] });
        l
    };
    // 0-2: passenger cars
    for col in [(58, 96, 156), (56, 124, 86), (160, 62, 70)] {
        let mut l = base(22);
        rect(&mut l, 1, 2, 20, 1, (196, 192, 184));
        rect(&mut l, 0, 3, 22, 1, (150, 146, 142));
        rect(&mut l, 0, 4, 22, 9, col);
        rect(&mut l, 0, 5, 22, 1, (236, 222, 190));
        rect(&mut l, 0, 11, 22, 1, GOLD);
        for i in 0..5 {
            let x = 1 + i * 4;
            rect(&mut l, x, 6, 3, 3, GLASS);
            if [0, 1, 3].contains(&i) {
                l.set(x + 1, 7, (96, 70, 60));
                l.set(x + 1, 8, COATS[(i as usize + col.0 as usize) % COATS.len()]);
            }
        }
        out.push(l);
    }
    // 3-5: boxcars
    for col in [(150, 84, 52), (92, 108, 74), (176, 136, 62)] {
        let mut l = base(22);
        rect(&mut l, 0, 3, 22, 1, scale(col, 0.6));
        rect(&mut l, 0, 4, 22, 9, col);
        for x in (0..22).step_by(3) {
            rect(&mut l, x, 4, 1, 9, scale(col, 0.84));
        }
        rect(&mut l, 7, 5, 8, 8, scale(col, 1.22));
        for i in 0..8 {
            l.set(7 + i, 5 + i, scale(col, 0.75));
            l.set(14 - i, 5 + i, scale(col, 0.75));
        }
        out.push(l);
    }
    // 6: tanker
    let mut l = base(22);
    rect(&mut l, 9, 3, 4, 2, (150, 154, 160));
    barrel(&mut l, 1, 5, 20, 8, (188, 192, 198));
    rect(&mut l, 0, 6, 1, 6, (120, 124, 130));
    rect(&mut l, 21, 6, 1, 6, (120, 124, 130));
    rect(&mut l, 1, 8, 20, 1, (214, 96, 54));
    out.push(l);
    // 7: logs
    let mut l = base(22);
    rect(&mut l, 0, 12, 22, 1, (110, 84, 60));
    for (row, x, w) in [(10, 1, 20), (8, 2, 18), (6, 4, 14)] {
        rect(&mut l, x, row, w, 1, (166, 118, 74));
        rect(&mut l, x, row + 1, w, 1, (122, 84, 54));
        rect(&mut l, x + w - 1, row, 1, 2, (226, 188, 134));
    }
    for x in [0, 21] {
        rect(&mut l, x, 6, 1, 6, (80, 74, 72));
    }
    out.push(l);
    // 8: crates
    let mut l = base(22);
    rect(&mut l, 0, 12, 22, 1, (110, 84, 60));
    for (x, y, w, h, col) in [(1, 6, 6, 6, (190, 146, 88)), (8, 8, 5, 4, (90, 130, 170)), (14, 5, 7, 7, (170, 122, 72))] {
        rect(&mut l, x, y, w, h, scale(col, 0.72));
        rect(&mut l, x + 1, y + 1, w - 2, h - 2, col);
    }
    out.push(l);
    // 9: caboose
    let mut l = base(18);
    rect(&mut l, 6, 1, 6, 1, scale(RED, 0.6));
    rect(&mut l, 7, 2, 4, 2, GLASS);
    l.set(6, 2, RED);
    l.set(6, 3, RED);
    l.set(11, 2, RED);
    l.set(11, 3, RED);
    rect(&mut l, 0, 4, 18, 1, scale(RED, 0.6));
    rect(&mut l, 2, 5, 14, 8, RED);
    rect(&mut l, 4, 7, 3, 3, GLASS);
    rect(&mut l, 11, 7, 3, 3, GLASS);
    rect(&mut l, 2, 11, 14, 1, GOLD);
    rect(&mut l, 0, 9, 1, 4, (90, 84, 84));
    rect(&mut l, 17, 9, 1, 4, (90, 84, 84));
    l.set(0, 8, LAMP);
    out.push(l);
    // 10: tender
    let mut l = base(12);
    rect(&mut l, 0, 6, 12, 7, scale(RED, 0.86));
    rect(&mut l, 0, 6, 12, 1, scale(RED, 0.6));
    rect(&mut l, 1, 11, 10, 1, GOLD);
    for x in 1..11 {
        let top = 4 + ((x - 5) as f64).abs() as i32 / 3;
        for y in top..6 {
            l.set(x, y, scale(COAL, 0.8 + 0.7 * hash(x, y, 3)));
        }
    }
    out.push(l);
    // 11: shunter
    let mut l = base(16);
    rect(&mut l, 1, 7, 9, 6, (226, 176, 50));
    rect(&mut l, 9, 3, 6, 10, (226, 176, 50));
    rect(&mut l, 8, 2, 8, 1, COAL);
    rect(&mut l, 11, 5, 3, 3, GLASS);
    rect(&mut l, 1, 11, 14, 1, COAL);
    out.push(l);
    // 12: engine, without its moving wheels
    let mut l = Layer::new(ENGINE_W as usize, CAR_H);
    rect(&mut l, 2, 13, 8, 2, COAL);
    barrel(&mut l, 10, 5, 13, 7, RED);
    for x in [13, 18] {
        rect(&mut l, x, 5, 1, 7, GOLD);
    }
    barrel(&mut l, 22, 5, 5, 7, (66, 64, 70));
    rect(&mut l, 27, 6, 1, 5, STEEL);
    rect(&mut l, 14, 3, 3, 2, GOLD);
    rect(&mut l, 19, 4, 2, 1, STEEL);
    rect(&mut l, 23, 1, 3, 4, COAL);
    rect(&mut l, 22, 0, 5, 1, scale(COAL, 1.5));
    rect(&mut l, 27, 3, 2, 2, LAMP);
    rect(&mut l, 1, 2, 9, 10, RED);
    rect(&mut l, 0, 1, 11, 1, COAL);
    rect(&mut l, 2, 4, 3, 3, GLASS);
    rect(&mut l, 6, 4, 3, 3, GLASS);
    rect(&mut l, 1, 9, 9, 1, GOLD);
    rect(&mut l, 0, 12, 29, 1, scale(RED, 0.62));
    rect(&mut l, 22, 13, 5, 2, STEEL);
    for i in 0..4 {
        rect(&mut l, 27, 13 + i, 2 + i, 1, scale(STEEL, 0.9 - 0.12 * i as f64));
    }
    out.push(l);
    out
}

// ── The line ────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scene {
    Farm,
    Forest,
    Mountain,
    Lake,
    Town,
}

const SCENES: [Scene; 5] = [Scene::Farm, Scene::Forest, Scene::Mountain, Scene::Lake, Scene::Town];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Pine,
    Oak,
    Barn,
    House,
    Block,
    Church,
    Cow,
    Hay,
    Rock,
    Fence,
    Pole,
    Bush,
    Lamp,
    Boat,
}

struct Thing {
    wx: f64,
    p: f64,
    kind: Kind,
    seed: f64,
}

struct Person {
    wx: f64,
    /// Rows in front of the platform's back edge.
    row: i32,
    coat: Rgb,
    goal: Option<f64>,
    wait: f64,
    crate_: bool,
    /// Walks back to this spot once the crate is loaded.
    home: Option<f64>,
}

struct Region {
    start: f64,
    end: f64,
    scene: Scene,
    station: Option<&'static str>,
    lake: Option<(f64, f64)>,
    tunnel: Option<(f64, f64)>,
    road: Option<f64>,
    things: Vec<Thing>,
    people: Vec<Person>,
}

const PLATFORM: (f64, f64) = (-116.0, 18.0);
/// Where the first car's door is when the engine stops at the sign.
const FIRST_DOOR: f64 = -58.0;

fn make_region(rng: &mut ThreadRng, scene: Scene, start: f64, end: f64, station: Option<&'static str>) -> Region {
    let len = end - start;
    let mid = (start + end) * 0.5 - 20.0;
    let lake = (scene == Scene::Lake).then(|| {
        let half = ((len - 380.0) * 0.5).clamp(60.0, 420.0);
        (mid - half, mid + half)
    });
    let tunnel = (scene == Scene::Mountain).then(|| {
        let half = ((len - 400.0) * 0.5).clamp(50.0, 130.0);
        (mid - half, mid + half)
    });
    let road = matches!(scene, Scene::Farm | Scene::Town).then(|| start + len * rng.random_range(0.35..0.6));
    let mut things: Vec<Thing> = Vec::new();
    // `gap` is the average distance between things of a kind.
    let mut scatter = |rng: &mut ThreadRng, kind: Kind, gap: f64, near: f64, far: f64| {
        let mut x = start + rng.random_range(0.0..gap);
        while x < end {
            let p = rng.random_range(far..near);
            let wet = lake.is_some_and(|l| x > l.0 - 14.0 && x < l.1 + 14.0);
            let on_road = road.is_some_and(|r| (x - r).abs() < 14.0);
            let at_station = |s: f64| x > s + PLATFORM.0 - 4.0 && x < s + PLATFORM.1 + 4.0;
            let crowded = p > 0.72 && (station.is_some() && at_station(end) || at_station(start));
            if !wet && !on_road && !crowded {
                things.push(Thing { wx: x, p, kind, seed: rng.random_range(0.0..1.0) });
            }
            x += gap * rng.random_range(0.4..1.6);
        }
    };
    match scene {
        Scene::Farm => {
            scatter(rng, Kind::Barn, 260.0, 0.75, 0.4);
            scatter(rng, Kind::House, 420.0, 0.7, 0.35);
            scatter(rng, Kind::Cow, 26.0, 0.82, 0.4);
            scatter(rng, Kind::Hay, 60.0, 0.8, 0.4);
            scatter(rng, Kind::Oak, 50.0, 0.8, 0.25);
        }
        Scene::Forest => {
            scatter(rng, Kind::Pine, 5.0, 0.55, 0.25);
            scatter(rng, Kind::Pine, 9.0, 0.90, 0.55);
            scatter(rng, Kind::Rock, 90.0, 0.9, 0.5);
        }
        Scene::Mountain => {
            scatter(rng, Kind::Pine, 15.0, 0.9, 0.25);
            scatter(rng, Kind::Rock, 22.0, 0.9, 0.35);
        }
        Scene::Lake => {
            scatter(rng, Kind::Oak, 34.0, 0.88, 0.25);
            scatter(rng, Kind::House, 220.0, 0.6, 0.35);
        }
        Scene::Town => {
            scatter(rng, Kind::Block, 26.0, 0.55, 0.28);
            scatter(rng, Kind::House, 20.0, 0.84, 0.42);
            scatter(rng, Kind::Oak, 36.0, 0.86, 0.3);
            scatter(rng, Kind::Church, 700.0, 0.6, 0.5);
            scatter(rng, Kind::Lamp, 38.0, 0.92, 0.9);
        }
    }
    scatter(rng, Kind::Bush, 34.0, 1.9, 1.35);
    let mut x = start;
    while x < end {
        let wet = lake.is_some_and(|l| x > l.0 - 6.0 && x < l.1 + 6.0);
        let clear = !wet && !road.is_some_and(|r| (x - r).abs() < 12.0);
        let i = ((x - start) / 8.0).round() as i32;
        if clear && i % 6 == 0 {
            things.push(Thing { wx: x, p: 0.93, kind: Kind::Pole, seed: 0.0 });
        }
        if clear && scene == Scene::Farm {
            things.push(Thing { wx: x, p: 0.87, kind: Kind::Fence, seed: 0.0 });
        }
        x += 8.0;
    }
    if let Some((a, b)) = lake {
        for _ in 0..3 {
            things.push(Thing { wx: rng.random_range(a + 20.0..b - 20.0), p: rng.random_range(0.35..0.7), kind: Kind::Boat, seed: rng.random_range(0.0..1.0) });
        }
    }
    let mut people = Vec::new();
    if station.is_some() {
        let coat = |rng: &mut ThreadRng| COATS[rng.random_range(0..COATS.len())];
        for _ in 0..rng.random_range(5..=9) {
            let wx = end + FIRST_DOOR + rng.random_range(-24.0..34.0);
            people.push(Person { wx, row: rng.random_range(0..3), coat: coat(rng), goal: None, wait: rng.random_range(0.8..5.5), crate_: false, home: None });
        }
        let wx = end + FIRST_DOOR - 44.0;
        people.push(Person { wx, row: 1, coat: (60, 70, 110), goal: None, wait: 1.5, crate_: true, home: Some(wx) });
    }
    Region { start, end, scene, station, lake, tunnel, road, things, people }
}

// ── The mode ────────────────────────────────────────────────────────

struct Puff {
    wx: f64,
    y: f64,
    r: f64,
    age: f64,
    life: f64,
    white: bool,
}

enum Flyby {
    Birds { x: f64, y: f64, dir: f64 },
    Plane { x: f64, y: f64, dir: f64, banner: Option<&'static str> },
    Balloon { x: f64, y: f64, seed: f64 },
    /// On the distant line, coming the other way.
    Train { wx: f64 },
}

pub struct TrainJourneyMode {
    speed: f64,
    size: (u16, u16),
    w: usize,
    h: usize,
    /// Vanishing row of the ground plane, and the row of the rail.
    hz: f64,
    ty: i32,
    time: f64,
    day: f64,

    line: VecDeque<Region>,
    made: usize,
    /// The tip of the engine: along the line, and on the screen.
    front: f64,
    screen: f64,
    v: f64,
    /// Seconds into a station stop.
    stop: Option<f64>,
    /// End of the region whose station was served last.
    served: f64,
    swap: bool,
    swapped: bool,
    cars: Vec<usize>,
    stock: Vec<Layer>,

    puffs: Vec<Puff>,
    puff_in: f64,
    clouds: Vec<Cloud>,
    flyby: Option<Flyby>,
    flyby_in: f64,
    sky: Layer,
    sky_key: Option<i32>,

    // Settings
    tod: usize,
    pace: f64,
    car_count: usize,
    stops: usize,
    scenery: usize,
    flybys: bool,
}

/// Everything the painters need for one frame.
struct View {
    lt: Light,
    /// Centre column, and the point of the line that is there.
    xc: f64,
    focus: f64,
}

impl TrainJourneyMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        let mut mode = Self {
            speed,
            size: (0, 0),
            w: 0,
            h: 0,
            hz: 0.0,
            ty: 0,
            time: 0.0,
            day: 0.12,
            line: VecDeque::new(),
            made: 0,
            front: 0.0,
            screen: 0.0,
            v: 0.0,
            stop: None,
            served: 0.0,
            swap: false,
            swapped: false,
            cars: Vec::new(),
            stock: make_stock(),
            puffs: Vec::new(),
            puff_in: 0.0,
            clouds: Vec::new(),
            flyby: None,
            flyby_in: 5.0,
            sky: Layer::new(0, 0),
            sky_key: None,
            tod: 0,
            pace: 1.0,
            car_count: 3,
            stops: 2,
            scenery: 0,
            flybys: true,
        };
        mode.build_cars();
        mode
    }

    fn build_cars(&mut self) {
        let mut rng = rand::rng();
        self.cars = vec![rng.random_range(0..3)];
        for i in 1..self.car_count - 1 {
            // Mostly freight, never the same car twice in a row.
            let mut k = self.cars[i - 1];
            while k == self.cars[i - 1] {
                k = if chance(&mut rng, 0.25) { rng.random_range(0..3) } else { rng.random_range(FREIGHT) };
            }
            self.cars.push(k);
        }
        self.cars.push(CABOOSE);
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.size = (cols, rows);
        self.w = cols as usize;
        self.h = rows as usize * 2;
        self.sky_key = None;
        if !self.ready() {
            return;
        }
        let h = self.h as f64;
        self.ty = (h * 0.80).round() as i32;
        self.hz = (h * 0.58).round();
        self.clouds = pixel::make_clouds(self.w, (h * 0.45) as i32);
        self.screen = self.screen_goal();
    }

    fn ready(&self) -> bool {
        self.w >= 20 && self.h >= 20
    }

    /// Throw the line away and start again at full speed.
    fn restart(&mut self) {
        self.line.clear();
        self.made = 0;
        self.front = 0.0;
        self.served = f64::MIN;
        self.stop = None;
        self.v = CRUISE * self.pace;
        self.puffs.clear();
        self.flyby = None;
        self.size = (0, 0);
    }

    fn extend_line(&mut self) {
        let reach = self.w as f64 * 5.0 + 300.0;
        let mut rng = rand::rng();
        if self.line.is_empty() {
            self.served = f64::MIN;
            self.v = CRUISE * self.pace;
        }
        while self.line.back().is_none_or(|r| r.end < self.front + reach) {
            let scene = match self.scenery {
                0 => SCENES[self.made % SCENES.len()],
                s => SCENES[s - 1],
            };
            let first = self.line.is_empty();
            let start = self.line.back().map_or(self.front - reach, |r| r.end);
            let v = CRUISE * self.pace;
            let secs = if self.stops == 0 { 45.0 } else { STOP_SECS[self.stops] - 12.0 };
            let len = (v * secs * rng.random_range(0.9..1.15)).max(620.0);
            // The first station comes up soon after the start.
            let end = if first { self.front + (v * 20.0).max(300.0) } else { start + len };
            let name = (self.stops > 0).then(|| NAMES[rng.random_range(0..NAMES.len())]);
            let r = make_region(&mut rng, scene, start, end, name);
            self.line.push_back(r);
            self.made += 1;
        }
        while self.line.front().is_some_and(|r| r.end < self.front - reach) {
            self.line.pop_front();
        }
    }

    fn train_len(&self) -> f64 {
        ENGINE_W + 13.0 + self.cars.iter().map(|&k| self.stock[k].w as f64 + 2.0).sum::<f64>()
    }

    /// Left edge of each car along the line, ignoring a swap.
    fn car_spots(&self) -> Vec<f64> {
        let mut x = self.front - ENGINE_W - 13.0;
        self.cars
            .iter()
            .map(|&k| {
                x -= self.stock[k].w as f64 + 2.0;
                x
            })
            .collect()
    }

    /// Where the engine's tip should be on screen. At a station, narrow
    /// screens pan back to show the first car.
    fn screen_goal(&self) -> f64 {
        let w = self.w as f64;
        let ahead = (w * 0.14).max(6.0);
        let x = (self.train_len() + 4.0).clamp(w * 0.62, w - ahead);
        if self.stop.is_some_and(|t| t < self.stop_secs() - 1.0) && w < 100.0 { w * 0.5 - FIRST_DOOR } else { x }
    }

    /// How far left of the screen's edge the last two cars must go.
    fn swap_distance(&self) -> f64 {
        let right = self.car_spots()[self.cars.len() - 2] + 22.0;
        right - (self.front - self.screen) + 6.0
    }

    fn stop_secs(&self) -> f64 {
        if self.swap { SWAP_AT + SWAP_SECS + 2.0 } else { DWELL }
    }

    /// During a swap: how far back the last two cars are, and how far
    /// the shunter is behind them.
    fn swap_offsets(&self) -> Option<(f64, f64)> {
        let q = self.stop? - SWAP_AT;
        if !self.swap || !(0.0..SWAP_SECS).contains(&q) {
            return None;
        }
        let far = self.swap_distance();
        let away = smoothstep(3.0, 6.5, q) * (1.0 - smoothstep(6.5, 10.0, q));
        let shunter = 1.0 - smoothstep(0.0, 2.8, q) + smoothstep(10.2, 13.0, q);
        Some((away * far, shunter * far))
    }

    // ── Updating ──

    fn drive(&mut self, dt: f64) {
        let cruise = CRUISE * self.pace;
        let pull = cruise / 7.0;
        if let Some(t) = self.stop {
            let t = t + dt;
            self.stop = Some(t);
            if self.swap && !self.swapped && t > SWAP_AT + 6.5 {
                self.swapped = true;
                let i = self.cars.len() - 2;
                let mut rng = rand::rng();
                let old = self.cars[i];
                while self.cars[i] == old {
                    self.cars[i] = rng.random_range(FREIGHT);
                }
            }
            if t >= self.stop_secs() {
                self.stop = None;
            }
            return;
        }
        let next = self.line.iter().find(|r| r.station.is_some() && r.end > self.served && r.end >= self.front - 0.5).map(|r| r.end);
        let mut top = cruise;
        if let Some(s) = next {
            let left = (s - self.front).max(0.0);
            top = top.min((2.0 * pull * left).sqrt().max(1.5));
            if left < 0.3 {
                self.arrive(s);
                return;
            }
        }
        self.v = if self.v < top { (self.v + pull * dt).min(top) } else { (self.v - pull * 2.0 * dt).max(top) };
        self.front += self.v * dt;
    }

    fn arrive(&mut self, s: f64) {
        let mut rng = rand::rng();
        self.front = s;
        self.v = 0.0;
        self.served = s;
        self.stop = Some(0.0);
        self.swapped = false;
        // Only swap where it can be seen.
        self.swap = self.cars.len() >= 3 && self.swap_distance() > 20.0 && self.w >= 100 && chance(&mut rng, 0.6);
        let doors: Vec<f64> = self.car_spots().iter().zip(&self.cars).take(self.cars.len().saturating_sub(2).max(1)).filter(|(_, k)| **k < 3).map(|(x, _)| x + 11.0).collect();
        let load = self.car_spots()[if self.cars.len() > 2 { 1 } else { 0 }] + 11.0;
        let Some(r) = self.line.iter_mut().find(|r| r.end == s) else { return };
        for p in &mut r.people {
            let door = doors.iter().copied().min_by(|a, b| (a - p.wx).abs().total_cmp(&(b - p.wx).abs())).unwrap();
            p.goal = Some(if p.crate_ { load } else { door });
        }
        // And some get off, heading for the way out.
        for _ in 0..rng.random_range(2..=5) {
            r.people.push(Person {
                wx: doors[rng.random_range(0..doors.len())],
                row: rng.random_range(0..3),
                coat: COATS[rng.random_range(0..COATS.len())],
                goal: Some(s + PLATFORM.1 - 1.0),
                wait: rng.random_range(3.0..7.5),
                crate_: false,
                home: Some(f64::NAN), // not on the platform until `wait` is over
            });
        }
    }

    fn update_people(&mut self, dt: f64) {
        for r in &mut self.line {
            r.people.retain_mut(|p| {
                let Some(goal) = p.goal else { return true };
                if p.wait > 0.0 {
                    p.wait -= dt;
                    return true;
                }
                if p.home.is_some_and(f64::is_nan) {
                    p.home = None;
                }
                let step = 10.0 * dt;
                if (goal - p.wx).abs() > step {
                    p.wx += (goal - p.wx).signum() * step;
                    return true;
                }
                p.wx = goal;
                if p.crate_ {
                    p.crate_ = false;
                    p.goal = p.home;
                    p.wait = 0.8;
                    return true;
                }
                if p.home == Some(goal) {
                    p.goal = None;
                    return true;
                }
                false
            });
        }
    }

    fn update_smoke(&mut self, dt: f64) {
        let mut rng = rand::rng();
        let cruise = CRUISE * self.pace;
        // Hard work when pulling away: thicker, slower chuffs.
        let effort = if self.stop.is_some() { 0.0 } else { 1.0 - 0.5 * (self.v / cruise).min(1.0) };
        self.puff_in -= dt;
        if self.puff_in <= 0.0 {
            self.puff_in = if self.stop.is_some() { 0.45 } else { 0.10 + 0.14 * effort };
            self.puffs.push(Puff {
                wx: self.front - ENGINE_W + 24.5,
                y: self.ty as f64 - 18.0,
                r: 1.0 + 0.9 * effort,
                age: 0.0,
                life: rng.random_range(3.0..4.6),
                white: false,
            });
        }
        // The whistle, just before leaving, and steam from the cylinders.
        if let Some(t) = self.stop {
            let left = self.stop_secs() - t;
            let whistle = (1.2..1.9).contains(&left) || (0.3..0.8).contains(&left);
            if whistle && chance(&mut rng, dt * 30.0) {
                self.puffs.push(Puff { wx: self.front - ENGINE_W + 15.5, y: self.ty as f64 - 15.0, r: 0.8, age: 0.0, life: 1.3, white: true });
            }
            if left < 0.6 && chance(&mut rng, dt * 25.0) {
                self.puffs.push(Puff { wx: self.front - 6.0, y: self.ty as f64 - 2.0, r: 1.0, age: 0.0, life: 1.6, white: true });
            }
        }
        for p in &mut self.puffs {
            p.age += dt;
            let k = p.age / p.life;
            p.y -= (7.5 - 4.5 * k) * dt;
            p.wx -= 1.2 * dt;
            p.r += if p.white { 1.8 } else { 1.05 } * dt;
        }
        let ceiling = self.ty as f64 - 18.0;
        for r in &self.line {
            if let Some((a, b)) = r.tunnel {
                for p in self.puffs.iter_mut().filter(|p| p.wx > a - 1.0 && p.wx < b + 1.0) {
                    p.y = p.y.max(ceiling);
                    p.r = p.r.min(1.8);
                    p.age += dt;
                }
            }
        }
        self.puffs.retain(|p| p.age < p.life);
    }

    fn update_flyby(&mut self, dt: f64) {
        if !self.flybys {
            self.flyby = None;
            return;
        }
        let (w, h) = (self.w as f64, self.h as f64);
        let drift = self.v * 0.06;
        let focus = self.front - self.screen + w * 0.5;
        let gone = match &mut self.flyby {
            None => false,
            Some(Flyby::Birds { x, dir, .. }) => {
                *x += (*dir * 9.0 - drift) * dt;
                *x < -24.0 || *x > w + 24.0
            }
            Some(Flyby::Plane { x, dir, banner, .. }) => {
                *x += (*dir * 17.0 - drift) * dt;
                let tail = 14.0 + banner.map_or(0.0, |b| text_width(b) as f64 + 10.0);
                *x < -tail - 4.0 || *x > w + tail + 4.0
            }
            Some(Flyby::Balloon { x, .. }) => {
                *x -= (2.5 + drift) * dt;
                *x < -10.0
            }
            Some(Flyby::Train { wx }) => {
                *wx -= 55.0 * dt;
                (*wx - focus) * FAR_LINE < -w * 0.5 - 70.0
            }
        };
        if gone {
            self.flyby = None;
            self.flyby_in = rand::rng().random_range(9.0..20.0);
        }
        if self.flyby.is_none() {
            self.flyby_in -= dt;
            if self.flyby_in <= 0.0 {
                let mut rng = rand::rng();
                let dir = if chance(&mut rng, 0.5) { 1.0 } else { -1.0 };
                let x = if dir > 0.0 { -12.0 } else { w + 12.0 };
                let r = rng.random_range(0.0..1.0);
                self.flyby = Some(if r < 0.35 {
                    Flyby::Birds { x, y: h * rng.random_range(0.12..0.3), dir }
                } else if r < 0.62 {
                    let banner = chance(&mut rng, 0.6).then(|| BANNERS[rng.random_range(0..BANNERS.len())]);
                    Flyby::Plane { x, y: h * rng.random_range(0.10..0.24), dir, banner }
                } else if r < 0.80 {
                    Flyby::Balloon { x: w + 9.0, y: h * rng.random_range(0.16..0.28), seed: rng.random_range(0.0..1.0) }
                } else {
                    Flyby::Train { wx: focus + (w * 0.5 + 6.0) / FAR_LINE }
                });
            }
        }
    }

    // ── Painting ──

    fn region_at(&self, wx: f64) -> usize {
        self.line.iter().position(|r| wx < r.end).unwrap_or(self.line.len() - 1)
    }

    /// The scenery at a point: a scene, the one it is turning into, and
    /// how far (0..1), blending within `soft` of the border.
    fn scene_mix(&self, wx: f64, soft: f64) -> (Scene, Scene, f64) {
        let i = self.region_at(wx);
        let r = &self.line[i];
        if r.end - wx < soft && i + 1 < self.line.len() {
            (r.scene, self.line[i + 1].scene, 0.5 * (1.0 - (r.end - wx) / soft))
        } else if wx - r.start < soft && i > 0 {
            (self.line[i - 1].scene, r.scene, 0.5 + 0.5 * ((wx - r.start) / soft).max(0.0))
        } else {
            (r.scene, r.scene, 0.0)
        }
    }

    /// The row of the ground at depth `p`.
    fn row(&self, p: f64) -> f64 {
        self.hz + (self.ty as f64 - self.hz) * p
    }

    fn wet(&self, wx: f64, y: i32) -> bool {
        let r = &self.line[self.region_at(wx)];
        r.lake.is_some_and(|(a, b)| {
            let edge = 5.0 * (vnoise1(y as f64 * 0.45, 9) - 0.5);
            wx > a + edge && wx < b - edge
        })
    }

    fn in_tunnel(&self, wx: f64) -> bool {
        self.line[self.region_at(wx)].tunnel.is_some_and(|(a, b)| wx > a && wx < b)
    }

    fn paint(&self) -> Canvas {
        let xc = self.w as f64 * 0.5;
        // The train's place on screen is rounded once, here. Rounding it again
        // after the scenery's scroll would make it flip between two pixels.
        let slide = self.front - self.screen.round();
        let v = View { lt: light_at(cycle_phase(self.tod, self.day), 0.0), xc, focus: slide.round() + xc };
        let on_train = View { lt: light_at(cycle_phase(self.tod, self.day), 0.0), xc, focus: slide + xc };
        let mut c = Canvas::from_layer(&self.sky);
        pixel::paint_night_stars(&mut c, self.hz as i32, self.time, (v.lt.night - 0.35) / 0.65);
        pixel::paint_clouds(&mut c, &self.clouds, self.hz as i32, &v.lt.pal);
        self.paint_hills(&mut c, &v);
        self.paint_ground(&mut c, &v);
        self.paint_flyby(&mut c, &v);

        // Everything standing behind the track, farthest first.
        let edge = self.w as f64 * 0.5 + 16.0;
        let mut near: Vec<&Thing> = self.line.iter().flat_map(|r| &r.things).filter(|t| ((t.wx - v.focus) * t.p).abs() < edge).collect();
        near.sort_by(|a, b| a.p.total_cmp(&b.p));
        for t in near.iter().filter(|t| t.p < 1.0) {
            self.paint_thing(&mut c, &v, t);
        }
        for r in &self.line {
            if let Some(name) = r.station {
                self.paint_station(&mut c, &v, r.end, name);
            }
        }
        self.paint_track(&mut c, &v);
        self.paint_train(&mut c, &on_train);
        self.paint_smoke(&mut c, &on_train);
        self.paint_reflection(&mut c, &v);
        for r in &self.line {
            if let Some(road) = r.road {
                self.paint_crossing(&mut c, &v, road);
            }
            if r.station.is_some() {
                self.paint_platform(&mut c, &v, r);
            }
        }
        for t in near.iter().filter(|t| t.p > 1.0) {
            self.paint_thing(&mut c, &v, t);
        }
        c
    }

    fn paint_hills(&self, c: &mut Canvas, v: &View) {
        let pal = &v.lt.pal;
        let h = self.h as f64;
        let (a, b, t) = self.scene_mix(v.focus, 130.0 + self.w as f64 * 0.5);
        // Height as a share of the screen, colour, and how jagged.
        let far = |s: Scene| match s {
            Scene::Farm => (0.13, (96, 128, 120), 0.2),
            Scene::Forest => (0.17, (78, 112, 108), 0.3),
            Scene::Mountain => (0.44, (120, 124, 140), 1.0),
            Scene::Lake => (0.26, (104, 124, 144), 0.7),
            Scene::Town => (0.12, (100, 122, 124), 0.2),
        };
        let close = |s: Scene| match s {
            Scene::Farm => (0.07, (110, 148, 76)),
            Scene::Forest => (0.12, (52, 92, 62)),
            Scene::Mountain => (0.20, (88, 104, 86)),
            Scene::Lake => (0.08, (78, 118, 80)),
            Scene::Town => (0.06, (112, 126, 106)),
        };
        let l = |x: f64, y: f64| x + (y - x) * t;
        let (fa, fb, ca, cb) = (far(a), far(b), close(a), close(b));
        let (fh, fc, jag) = (l(fa.0, fb.0), mix(fa.1, fb.1, t), l(fa.2, fb.2));
        let (ch, cc) = (l(ca.0, cb.0), mix(ca.1, cb.1, t));
        let town = if a == Scene::Town { 1.0 - t } else { 0.0 } + if b == Scene::Town { t } else { 0.0 };
        let bottom = self.row(0.16) as i32;
        let far_off = (v.focus * 0.05).floor();
        let near_off = (v.focus * 0.12).floor();
        for x in 0..self.w as i32 {
            let u = x as f64 + far_off;
            let ridge = 1.0 - (2.0 * vnoise1(u * 0.045, 21) - 1.0).abs();
            let shape = (0.35 + 0.65 * vnoise1(u * 0.03, 22)) * (1.0 - jag) + (0.62 * ridge + 0.38 * vnoise1(u * 0.13, 23)) * jag;
            let top = self.hz - h * fh * shape;
            let snow_line = self.hz - h * (0.25 + 0.03 * (hash(u as i32, 0, 24) - 0.5));
            for y in top.round() as i32..bottom {
                let shade = 0.92 + 0.16 * vnoise1(u * 0.5 + y as f64 * 0.35, 25);
                let col = if (y as f64) < snow_line { scale((240, 244, 252), shade) } else { scale(fc, shade) };
                c.set(x, y, mix(pal.lit(col), pal.sky_hor, 0.45));
            }
            let u = x as f64 + near_off;
            let mut top = self.hz - h * ch * (0.3 + 0.8 * vnoise1(u * 0.05, 31));
            // Treetops, or rooftops in town.
            top -= 1.6 * hash(u as i32, 0, 32) * (1.0 - town);
            let cell = (u / 5.0).floor() as i32;
            let roof = hash(cell, 0, 33);
            let built = town > 0.0 && roof > 0.35;
            if built {
                top -= h * 0.13 * (roof - 0.25) * town;
            }
            for y in top.round() as i32..bottom {
                let mut col = pal.lit(scale(cc, 0.94 + 0.12 * hash(u as i32, y, 34)));
                if built && (y as f64) < self.hz - 1.0 {
                    col = pal.lit(scale((132, 128, 136), 0.75 + 0.4 * hash(cell, 1, 33)));
                    let pane = (u as i32).rem_euclid(5) % 2 == 1 && y % 2 == 0;
                    if pane && v.lt.night > 0.3 && hash(u as i32, y, 35) > 0.5 {
                        col = mix(col, (255, 214, 120), 0.75);
                    }
                }
                c.set(x, y, mix(col, pal.sky_hor, 0.26));
            }
        }
    }

    fn paint_ground(&self, c: &mut Canvas, v: &View) {
        let pal = &v.lt.pal;
        let depth = self.ty as f64 - self.hz;
        for y in self.row(0.16) as i32..self.h as i32 {
            let p = (y as f64 - self.hz).max(0.5) / depth;
            let slide = (v.focus * p).round() as i32;
            for x in 0..self.w as i32 {
                let wx = v.focus + (x as f64 - v.xc) / p;
                let grain = hash(x + slide, y, 41);
                if self.wet(wx, y) {
                    let ripple = (x as f64 * 0.35 / (0.3 + p) + self.time * 1.3 + y as f64 * 1.9).sin() * (y as f64 * 0.9 + self.time * 0.7).sin();
                    let mut col = mix(mix(pal.sea_far, pal.sky_hor, 0.25), pal.sea_near, (p * 0.55).min(0.8));
                    if ripple > 0.72 {
                        col = mix(col, pal.crest, 0.45);
                    }
                    c.set(x, y, col);
                    continue;
                }
                let road = self.line[self.region_at(wx)].road;
                if let Some(d) = road.map(|r| (wx - r).abs()).filter(|d| *d < 6.0) {
                    let dash = d < 0.8 && (y / 2) % 2 == 0;
                    let col = if dash { (220, 210, 170) } else { scale((112, 108, 108), 0.95 + 0.1 * grain) };
                    c.set(x, y, pal.lit(col));
                    continue;
                }
                let soil = |s: Scene| -> Rgb {
                    match s {
                        Scene::Farm if p < 0.84 => {
                            // A patchwork of fields, some with furrows.
                            let patch = hash((wx / 95.0).floor() as i32, (2.4 / p) as i32, 42);
                            let furrow = if (wx / 4.0).floor() as i32 % 2 == 0 && p > 0.4 { 0.9 } else { 1.0 };
                            match (patch * 4.0) as i32 {
                                0 => scale((214, 184, 92), furrow),
                                1 => scale((146, 108, 72), furrow),
                                2 => (128, 172, 78),
                                _ => (104, 154, 70),
                            }
                        }
                        Scene::Farm => (112, 160, 74),
                        Scene::Forest => (74, 116, 62),
                        Scene::Mountain => mix((110, 128, 88), (132, 128, 122), vnoise1(wx * 0.06 + y as f64, 43)),
                        Scene::Lake => (124, 160, 88),
                        Scene::Town => (124, 152, 96),
                    }
                };
                let (a, b, t) = self.scene_mix(wx, 45.0);
                let mut col = if t == 0.0 { soil(a) } else { mix(soil(a), soil(b), t) };
                // Sand along the shore.
                if let Some((l, r)) = self.line[self.region_at(wx)].lake {
                    if wx > l - 9.0 && wx < r + 9.0 {
                        col = (214, 194, 140);
                    }
                }
                col = scale(col, 0.93 + 0.14 * grain);
                c.set(x, y, mix(pal.lit(col), pal.sky_hor, 0.30 * (1.0 - p).max(0.0)));
            }
        }
        // The distant line.
        let y = self.row(FAR_LINE).round() as i32;
        for x in 0..self.w as i32 {
            c.blend(x, y, pal.lit((92, 80, 74)), 0.8);
        }
    }

    fn paint_flyby(&self, c: &mut Canvas, v: &View) {
        let pal = &v.lt.pal;
        let t = self.time;
        match &self.flyby {
            None => {}
            Some(Flyby::Birds { x, y, dir }) => {
                let col = mix(pal.lit((48, 50, 62)), pal.sky_mid, 0.15);
                for i in 0..7 {
                    // A loose V, each bird beating its own wings.
                    let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                    let k = ((i + 1) / 2) as f64;
                    let bx = x - dir * k * 4.0;
                    let phase = t * 7.0 + i as f64 * 0.9;
                    let by = y + side * k * 1.8 - 0.4 * phase.cos();
                    let wing = -phase.sin();
                    c.put(bx, by, col, 1.0);
                    for s in [-1.0, 1.0] {
                        c.put(bx + s, by + wing * 0.6, col, 0.95);
                        c.put(bx + 2.0 * s, by + wing * 1.5, col, 0.75);
                    }
                }
            }
            Some(Flyby::Plane { x, y, dir, banner }) => {
                let (d, px, py) = (*dir as i32, x.round() as i32, (y + 0.8 * (t * 1.1).sin()).round() as i32);
                let (body, wing) = (pal.lit((232, 226, 214)), pal.lit((210, 74, 60)));
                for i in -5..=4 {
                    c.set(px + i * d, py, body);
                }
                for i in -2..=3 {
                    c.set(px + i * d, py + 1, body);
                }
                c.set(px + 2 * d, py - 1, pal.lit((130, 190, 226)));
                c.set(px + d, py - 1, pal.lit((130, 190, 226)));
                for i in -2..=2 {
                    c.set(px + i * d, py + 1, wing);
                }
                c.set(px - 5 * d, py - 1, wing);
                c.set(px - 5 * d, py - 2, wing);
                let blade = ((t * 23.0) as i32).rem_euclid(3) - 1;
                c.set(px + 5 * d, py + blade, pal.lit((90, 88, 92)));
                if v.lt.night > 0.4 && t % 1.0 < 0.25 {
                    c.set(px - 5 * d, py - 2, (255, 80, 70));
                }
                if let Some(b) = banner {
                    let n = text_width(b) + 4;
                    let left = if d > 0 { px - 10 - n } else { px + 10 };
                    for i in 6..10 {
                        c.blend(px - i * d, py, pal.lit((80, 78, 82)), 0.8);
                    }
                    for bx in 0..n {
                        for by in -3..=3 {
                            c.set(left + bx, py + by, pal.lit((244, 238, 222)));
                        }
                    }
                    text(c, left + 2, py - 2, b, pal.lit((190, 50, 50)));
                }
            }
            Some(Flyby::Balloon { x, y, seed }) => {
                let y = y + 1.5 * (t * 0.5).sin();
                let (px, py) = (x.round() as i32, y.round() as i32);
                let main = COATS[(seed * (COATS.len() - 1) as f64) as usize]; // not the white one
                let flame = v.lt.night > 0.3 && (t * 0.9).sin() > 0.2;
                for dy in -5..=6i32 {
                    let half = if dy <= 1 { ((27 - dy * dy) as f64).sqrt() } else { 5.0 - (dy - 1) as f64 * 0.8 };
                    for dx in -(half.round() as i32)..=half.round() as i32 {
                        let stripe = (dx as f64 / half.max(1.0) * 2.4).round() as i32 % 2 == 0;
                        let col = pal.lit(scale(if stripe { main } else { (250, 240, 220) }, 1.05 - 0.05 * (dx + 2).abs() as f64));
                        c.set(px + dx, py + dy, if flame { mix(col, (255, 190, 90), 0.35) } else { col });
                    }
                }
                c.set(px - 1, py + 8, pal.lit((120, 90, 60)));
                for dx in -1..=1 {
                    c.set(px + dx, py + 9, pal.lit((132, 92, 56)));
                    c.set(px + dx, py + 10, pal.lit((112, 78, 48)));
                }
                c.set(px + 1, py + 8, pal.lit((120, 90, 60)));
                if flame {
                    c.set(px, py + 7, (255, 200, 90));
                }
            }
            Some(Flyby::Train { wx }) => {
                let y = self.row(FAR_LINE).round() as i32 - 1;
                let left = (v.xc + (wx - v.focus) * FAR_LINE).round() as i32;
                for car in 0..6 {
                    let x0 = left + car * 10;
                    let col = if car == 0 { (60, 62, 72) } else { [(150, 60, 56), (70, 104, 150), (196, 164, 90)][car as usize % 3] };
                    for dx in 0..9 {
                        for dy in 0..4 {
                            c.set(x0 + dx, y - dy, pal.lit(scale(col, if dy == 3 { 0.7 } else { 1.0 })));
                        }
                        if car > 0 && dx % 2 == 1 {
                            let dark = v.lt.night > 0.3;
                            c.set(x0 + dx, y - 2, if dark { (255, 214, 120) } else { pal.lit((200, 220, 235)) });
                        }
                    }
                }
                c.set(left + 1, y - 4, pal.lit(COAL));
                for i in 0..9 {
                    let k = i as f64 / 9.0;
                    c.disk(left as f64 + 2.0 + i as f64 * 2.6, y as f64 - 6.0 - 3.0 * k, 0.8 + k, pal.lit((225, 225, 230)), 0.6 * (1.0 - k));
                }
            }
        }
    }

    fn paint_thing(&self, c: &mut Canvas, v: &View, t: &Thing) {
        let pal = &v.lt.pal;
        let night = v.lt.night;
        let x = v.xc + (t.wx - v.focus) * t.p;
        let y = self.row(t.p).round();
        let s = t.p;
        let haze = 0.30 * (1.0 - s).max(0.0);
        let tone = |col: Rgb| mix(pal.lit(col), pal.sky_hor, haze);
        let glow = |lit: bool| if lit && night > 0.25 { mix(tone((150, 180, 200)), (255, 212, 120), night) } else { tone((150, 184, 206)) };
        // A box from its left edge and its height above the ground.
        let block = |c: &mut Canvas, dx: f64, up: f64, w: f64, h: f64, col: Rgb| {
            let x0 = (x + dx * s).round() as i32;
            let x1 = ((x + (dx + w) * s).round() as i32).max(x0 + 1);
            let y1 = (y - up * s).round() as i32;
            let y0 = ((y - (up + h) * s).round() as i32).min(y1 - 1);
            for yy in y0..y1 {
                for xx in x0..x1 {
                    c.set(xx, yy, col);
                }
            }
        };
        let gable = |c: &mut Canvas, half: f64, up: f64, h: f64, col: Rgb| {
            let rows = (h * s).round().max(1.0) as i32;
            for i in 0..rows {
                let k = half * s * (1.0 - i as f64 / rows as f64);
                for xx in (x - k).round() as i32..=(x + k).round() as i32 {
                    c.set(xx, (y - up * s).round() as i32 - 1 - i, scale(col, 1.0 - 0.10 * (i % 2) as f64));
                }
            }
        };
        match t.kind {
            Kind::Pine => {
                let h = (13.0 + 8.0 * t.seed) * s;
                let col = mix((46, 92, 58), (72, 118, 66), hash((t.wx * 7.0) as i32, 0, 51));
                block(c, -0.6, 0.0, 1.3, 2.5, tone((96, 70, 50)));
                let rows = h as i32;
                for i in 0..rows {
                    let k = 1.0 - i as f64 / h;
                    let tier = 0.72 + 0.28 * (1.0 - (i as f64 / (3.6 * s).max(1.0)).fract());
                    let half = (4.4 * s * k * tier).max(0.3);
                    for dx in -(half.round() as i32)..=half.round() as i32 {
                        let side = 1.06 - 0.16 * dx as f64 / half.max(1.0);
                        c.set(x.round() as i32 + dx, (y - 2.0 * s) as i32 - i, tone(scale(col, side - 0.12 * (1.0 - tier) * 3.0)));
                    }
                }
            }
            Kind::Oak => {
                block(c, -0.7, 0.0, 1.5, 5.0, tone((108, 80, 56)));
                let col = mix((86, 142, 62), (122, 160, 66), t.seed);
                let r = (4.0 + 1.6 * t.seed) * s;
                for (dx, dy, k) in [(0.4, -7.2, 0.82), (-2.4, -6.6, 0.95), (2.4, -7.0, 1.04), (-0.4, -9.6, 1.14)] {
                    c.disk(x + dx * s, y + dy * s, r * 0.72, tone(scale(col, k)), 1.0);
                }
            }
            Kind::Bush => {
                let col = mix((80, 132, 58), (104, 150, 66), t.seed);
                c.disk(x, y, 2.4, tone(scale(col, 0.85)), 1.0);
                c.disk(x - 1.0, y - 1.0, 1.5, tone(scale(col, 1.05)), 1.0);
                if t.seed > 0.5 {
                    c.put(x + 1.0, y - 1.0, tone(COATS[(t.seed * 11.0) as usize % COATS.len()]), 1.0);
                }
            }
            Kind::Barn => {
                block(c, -8.0, 0.0, 16.0, 9.0, tone((168, 58, 50)));
                gable(c, 9.0, 9.0, 6.0, tone((92, 66, 64)));
                block(c, -3.0, 0.0, 6.0, 6.0, tone((236, 226, 210)));
                block(c, -2.0, 0.0, 4.0, 5.0, tone((112, 44, 42)));
                block(c, 10.0, 0.0, 5.0, 15.0, tone((186, 190, 196)));
                block(c, 10.5, 15.0, 4.0, 1.5, tone((150, 96, 84)));
            }
            Kind::House => {
                let wall = [(236, 220, 190), (206, 150, 120), (190, 206, 214), (224, 196, 140)][(t.seed * 4.0) as usize];
                let roof = [(152, 66, 56), (92, 88, 104), (120, 84, 62)][(t.seed * 31.0) as usize % 3];
                block(c, 2.5, 11.0, 1.8, 5.0, tone((132, 90, 80)));
                block(c, -6.0, 0.0, 12.0, 8.5, tone(wall));
                gable(c, 7.0, 8.0, 5.0, tone(roof));
                block(c, -1.0, 0.0, 2.2, 4.5, tone((110, 72, 52)));
                for (i, dx) in [-4.6, 2.6].into_iter().enumerate() {
                    block(c, dx, 3.5, 2.2, 2.4, glow(hash((t.seed * 999.0) as i32, i as i32, 52) > 0.25));
                }
            }
            Kind::Block => {
                let wall = scale([(172, 126, 108), (168, 164, 164), (196, 176, 146)][(t.seed * 3.0) as usize], 0.95);
                let floors = 3 + (t.seed * 37.0) as i32 % 4;
                let h = floors as f64 * 5.0 + 2.0;
                block(c, -7.0, 0.0, 14.0, h, tone(wall));
                block(c, -7.5, h, 15.0, 1.0, tone(scale(wall, 0.7)));
                for f in 0..floors {
                    for i in 0..3 {
                        block(c, -5.5 + i as f64 * 4.4, 2.0 + f as f64 * 5.0, 2.4, 2.6, glow(hash((t.seed * 999.0) as i32, f * 3 + i, 53) > 0.4));
                    }
                }
            }
            Kind::Church => {
                block(c, -9.0, 0.0, 18.0, 10.0, tone((222, 214, 200)));
                gable(c, 10.0, 10.0, 6.0, tone((104, 92, 100)));
                block(c, -3.0, 0.0, 6.0, 22.0, tone((236, 228, 214)));
                gable(c, 3.6, 22.0, 11.0, tone((86, 110, 116)));
                block(c, -1.0, 15.0, 2.0, 3.0, glow(true));
                block(c, -1.2, 0.0, 2.4, 5.0, tone((110, 72, 52)));
            }
            Kind::Cow => {
                let white = tone((240, 236, 228));
                let patch = tone(if t.seed > 0.5 { (62, 54, 54) } else { (150, 96, 62) });
                let f = if t.seed * 10.0 % 1.0 > 0.5 { 1 } else { -1 };
                let (cx, cy) = (x.round() as i32, y as i32);
                let long = if s > 0.6 { 2 } else { 1 };
                for dx in -long..=long {
                    c.set(cx + dx, cy - 2, if (dx + (t.seed * 9.0) as i32) % 2 == 0 { patch } else { white });
                }
                c.set(cx - long, cy - 1, white);
                c.set(cx + long, cy - 1, white);
                // Grazing, with a look up now and then.
                let up = (self.time * 0.4 + t.seed * TAU).sin() > 0.4;
                c.set(cx + (long + 1) * f, cy - if up { 3 } else { 1 }, patch);
            }
            Kind::Hay => {
                c.disk(x, y - 1.6 * s, 2.3 * s, tone((222, 188, 92)), 1.0);
                c.put(x, y - 1.6 * s, tone((176, 140, 62)), 1.0);
            }
            Kind::Rock => {
                let r = (1.4 + 2.2 * t.seed) * s;
                c.disk(x, y - r * 0.4, r, tone((118, 114, 116)), 1.0);
                c.put(x - r * 0.3, y - r, tone((168, 164, 164)), 1.0);
            }
            Kind::Fence => {
                let col = tone((206, 192, 168));
                block(c, 0.0, 0.0, 1.0, 4.5, col);
                block(c, 0.0, 3.0, 8.4, 0.6, col);
                block(c, 0.0, 1.2, 8.4, 0.6, col);
            }
            Kind::Pole => {
                let wood = tone((104, 80, 62));
                block(c, 0.0, 0.0, 1.0, 24.0, wood);
                block(c, -2.0, 21.5, 5.0, 0.8, wood);
                // Wires sag to the next pole.
                for i in 0..(48.0 * s) as i32 {
                    let q = i as f64 / (48.0 * s);
                    c.put(x + i as f64, y - 21.5 * s + 12.0 * q * (1.0 - q), tone((70, 66, 70)), 0.35);
                }
            }
            Kind::Lamp => {
                block(c, 0.0, 0.0, 1.0, 11.0, tone((70, 72, 80)));
                let (lx, ly) = (x.round() as i32, (y - 11.0 * s).round() as i32 - 1);
                c.set(lx, ly, if night > 0.25 { (255, 226, 150) } else { tone((210, 214, 210)) });
                halo(c, lx, ly, 5, (255, 190, 100), 0.35 * night);
            }
            Kind::Boat => {
                let bob = (self.time * 1.1 + t.seed * TAU).sin() * 0.6;
                let (cx, cy) = (x.round() as i32, (y + bob).round() as i32);
                let half = (4.5 * s).round() as i32;
                for dx in -half..=half {
                    c.set(cx + dx, cy, tone((150, 80, 56)));
                    if dx.abs() < half {
                        c.set(cx + dx, cy + 1, tone((112, 60, 46)));
                    }
                }
                let tall = (11.0 * s) as i32;
                for i in 1..=tall {
                    let k = ((tall - i) as f64 * 0.55) as i32;
                    for dx in 1..=k.max(1) {
                        c.set(cx + dx, cy - i, tone((248, 242, 230)));
                    }
                    for dx in 1..=k / 2 {
                        c.set(cx - dx, cy - i, tone((226, 120, 90)));
                    }
                    c.set(cx, cy - i, tone((110, 84, 60)));
                }
            }
        }
    }

    /// The station house, tall enough to show over the train.
    fn paint_station(&self, c: &mut Canvas, v: &View, s: f64, name: &str) {
        let x0 = (s + FIRST_DOOR - 22.0 - (v.focus - v.xc)).round() as i32;
        if x0 > self.w as i32 + 4 || x0 < -52 {
            return;
        }
        let pal = &v.lt.pal;
        let night = v.lt.night;
        let base = self.ty - 1;
        let mut boxed = |x: i32, up: i32, w: i32, h: i32, col: Rgb| {
            for y in base - up - h..base - up {
                for xx in x0 + x..x0 + x + w {
                    c.set(xx, y, col);
                }
            }
        };
        let brick = pal.lit((186, 112, 84));
        boxed(0, 0, 44, 25, brick);
        boxed(-1, 0, 46, 2, pal.lit((120, 112, 108)));
        boxed(-2, 25, 48, 1, pal.lit((236, 224, 200)));
        for i in 0..4 {
            boxed(-1 + i * 2, 26 + i, 46 - i * 4, 1, pal.lit(scale((92, 100, 118), 1.0 - 0.05 * i as f64)));
        }
        let glass = if night > 0.25 { mix(pal.lit((150, 184, 206)), (255, 212, 120), night) } else { pal.lit((150, 184, 206)) };
        for x in [3, 11, 29, 37] {
            boxed(x, 5, 4, 8, glass);
        }
        boxed(19, 0, 6, 11, pal.lit((96, 62, 48)));
        // Clock tower
        boxed(17, 26, 10, 9, brick);
        boxed(16, 35, 12, 1, pal.lit((236, 224, 200)));
        boxed(18, 36, 8, 1, pal.lit((92, 100, 118)));
        boxed(20, 37, 4, 1, pal.lit((92, 100, 118)));
        boxed(19, 28, 6, 6, if night > 0.25 { (250, 236, 190) } else { pal.lit((248, 244, 232)) });
        // Name board
        let n = text_width(name) + 4;
        boxed(22 - n / 2, 17, n, 7, pal.lit((40, 62, 96)));
        text(c, x0 + 22 - n / 2 + 2, base - 23, name, if night > 0.25 { (255, 236, 180) } else { pal.lit((250, 246, 234)) });
        let a = self.time * 0.1;
        let hub = (x0 as f64 + 21.5, base as f64 - 31.5);
        c.put(hub.0, hub.1, (40, 38, 44), 1.0);
        c.put(hub.0 + 1.6 * a.sin(), hub.1 - 1.6 * a.cos(), (40, 38, 44), 1.0);
        c.put(hub.0 + 1.0 * (a / 12.0).sin(), hub.1 - 1.0 * (a / 12.0).cos(), (40, 38, 44), 1.0);
    }

    fn paint_track(&self, c: &mut Canvas, v: &View) {
        let pal = &v.lt.pal;
        let ty = self.ty;
        let left = (v.focus - v.xc).round();
        for x in 0..self.w as i32 {
            let wx = left + x as f64;
            let step = wx as i64;
            let r = &self.line[self.region_at(wx)];
            if let Some((a, b)) = r.tunnel.filter(|(a, b)| wx > *a && wx < *b) {
                // The hill, cut away to show the train inside.
                let e = (wx - a).min(b - wx);
                let rise = (e * 0.8).min(self.h as f64 * 0.34) * (0.72 + 0.5 * vnoise1(wx * 0.07, 61));
                let top = (ty as f64 - 23.0 - rise).round() as i32;
                for y in top..ty - 19 {
                    let d = (y - top) as f64;
                    let rock = scale((128, 120, 118), 0.72 + 0.42 * vnoise1(wx * 0.16 + y as f64 * 0.3, 62) + 0.10 * hash(step as i32, y, 63) - 0.004 * d);
                    let grassy = d < 2.0 + 3.0 * hash(step as i32, 0, 64);
                    c.set(x, y, pal.lit(if grassy { scale((96, 134, 72), 0.9 + 0.2 * hash(step as i32, y, 65)) } else { rock }));
                }
                let near = (step.rem_euclid(30) - 15).abs() as f64;
                for y in ty - 19..ty {
                    let brick = if (y + (step / 5 % 2) as i32) % 3 == 0 { 0.8 } else { 1.0 };
                    let light = (1.0 - (near * near + ((y - ty + 17) * (y - ty + 17)) as f64).sqrt() / 15.0).max(0.0);
                    c.set(x, y, mix(scale((52, 46, 48), brick), (214, 160, 96), 0.6 * light));
                }
                if near < 1.0 {
                    c.set(x, ty - 18, (255, 226, 150));
                }
                for y in ty - 20..ty - 18 {
                    c.set(x, y, pal.lit((164, 156, 150)));
                }
                if e < 3.0 {
                    for y in ty - 22..ty {
                        c.set(x, y, pal.lit(scale((184, 176, 166), if y % 3 == 0 { 0.8 } else { 1.0 })));
                    }
                }
            }
            c.set(x, ty, pal.lit((176, 172, 170)));
            let bridge = r.lake.is_some_and(|(a, b)| wx > a - 5.0 && wx < b + 5.0);
            if bridge {
                let k = step.rem_euclid(18);
                c.set(x, ty + 1, pal.lit((120, 110, 106)));
                c.set(x, ty + 2, pal.lit((190, 178, 160)));
                let tall = if k < 4 { 6 } else if k == 4 || k == 17 { 3 } else if k == 5 || k == 16 { 2 } else { 1 };
                for i in 0..tall {
                    c.set(x, ty + 3 + i, pal.lit(scale((172, 160, 144), if k == 3 { 0.75 } else { 0.95 })));
                }
            } else {
                let sleeper = step.rem_euclid(4) < 2;
                c.set(x, ty + 1, pal.lit(if sleeper { (92, 66, 48) } else { (136, 128, 122) }));
                c.set(x, ty + 2, pal.lit(scale((136, 128, 122), 0.8 + 0.25 * hash(step as i32, 0, 66))));
            }
        }
    }

    /// Draw one car with its left edge at `wx`, lit by where it is.
    fn paint_car(&self, c: &mut Canvas, v: &View, kind: usize, wx: f64) {
        let l = &self.stock[kind];
        let x0 = (wx - (v.focus - v.xc)).round() as i32;
        if x0 >= self.w as i32 || x0 + l.w as i32 <= 0 {
            return;
        }
        let y0 = self.ty - CAR_H as i32;
        for x in 0..l.w {
            let dark = self.in_tunnel(wx + x as f64);
            let night = if dark { 1.0 } else { v.lt.night };
            for y in 0..l.h {
                let i = y * l.w + x;
                if !l.solid[i] {
                    continue;
                }
                let col = match l.pix[i] {
                    GLASS if night > 0.25 => mix((150, 180, 200), (255, 216, 128), night),
                    GLASS => v.lt.pal.lit((168, 200, 218)),
                    LAMP => if night > 0.25 { (255, 238, 170) } else { v.lt.pal.lit((240, 226, 170)) },
                    p if dark => mix(scale(p, 0.58), (120, 80, 50), 0.12),
                    p => v.lt.pal.lit(p),
                };
                c.set(x0 + x as i32, y0 + y as i32, col);
            }
        }
        // Lit windows spill onto the ballast at night.
        if kind < 3 && v.lt.night > 0.4 {
            for x in 1..l.w as i32 - 1 {
                c.glow(x0 + x, self.ty + 2, (255, 190, 100), 0.10 * v.lt.night);
                c.glow(x0 + x, self.ty + 3, (255, 190, 100), 0.06 * v.lt.night);
            }
        }
    }

    fn paint_train(&self, c: &mut Canvas, v: &View) {
        let left = v.focus - v.xc;
        let couple = |c: &mut Canvas, wx: f64, n: i32| {
            for i in 0..n {
                c.set((wx - left).round() as i32 + i, self.ty - 4, v.lt.pal.lit((60, 56, 58)));
            }
        };
        let spots = self.car_spots();
        let (tail, shunter) = self.swap_offsets().map_or((0.0, None), |(a, b)| (a, Some(b)));
        for (i, (&k, &x)) in self.cars.iter().zip(&spots).enumerate() {
            let back = if i + 2 >= self.cars.len() { tail } else { 0.0 };
            if back == 0.0 || i + 1 == self.cars.len() {
                couple(c, x - back + self.stock[k].w as f64, 2);
            }
            self.paint_car(c, v, k, x - back);
        }
        if let Some(gap) = shunter {
            let x = spots[spots.len() - 1] - tail - gap - 18.0;
            if gap < 0.5 {
                couple(c, x + 16.0, 2);
            }
            self.paint_car(c, v, SHUNTER, x);
        }
        couple(c, self.front - ENGINE_W - 1.0, 1);
        self.paint_car(c, v, TENDER, self.front - ENGINE_W - 13.0);
        self.paint_car(c, v, ENGINE, self.front - ENGINE_W);

        // Driving wheels and rods.
        let x0 = (self.front - ENGINE_W - left).round() as i32;
        let y0 = self.ty - CAR_H as i32;
        let dark = self.in_tunnel(self.front - 16.0);
        let lit = |col: Rgb| if dark { scale(col, 0.6) } else { v.lt.pal.lit(col) };
        let turn = self.front / 3.0;
        for wx in [5, 12, 19] {
            for dy in -3..=3i32 {
                for dx in -3..=3i32 {
                    let d = ((dx * dx + dy * dy) as f64).sqrt();
                    let a = (dy as f64).atan2(dx as f64) - turn;
                    let col = if d > 3.4 {
                        continue;
                    } else if d > 2.3 {
                        (52, 48, 52)
                    } else if d < 0.5 {
                        STEEL
                    } else if (a * 2.0).cos().abs() > 0.72 {
                        (190, 70, 60)
                    } else {
                        (84, 36, 36)
                    };
                    c.set(x0 + wx + dx, y0 + 13 + dy, lit(col));
                }
            }
        }
        for dy in -1..=1 {
            for dx in -1..=1 {
                c.set(x0 + 25 + dx, y0 + 15 + dy, lit(if dx == 0 && dy == 0 { STEEL } else { COAL }));
            }
        }
        let pin = ((1.7 * turn.cos()).round() as i32, (1.7 * turn.sin()).round() as i32);
        for x in 5..=19 {
            c.set(x0 + x + pin.0, y0 + 13 + pin.1, lit((206, 206, 212)));
        }
        for x in 19 + pin.0..=23 {
            let k = (x - 19 - pin.0) as f64 / (4 - pin.0).max(1) as f64;
            c.set(x0 + x, y0 + 13 + (pin.1 as f64 * (1.0 - k)).round() as i32, lit((180, 180, 188)));
        }

        // The headlight.
        let dim = if dark { 0.8 } else { v.lt.night };
        if dim > 0.25 {
            let (lx, ly) = (x0 + 29, y0 + 4);
            for d in 0..52 {
                let half = (0.8 + d as f64 * 0.17) as i32;
                for dy in -half / 2..=half {
                    c.glow(lx + d, ly + dy, (255, 226, 160), 0.5 * dim * (1.0 - d as f64 / 52.0).powi(2) * (1.0 - dy.abs() as f64 / (half + 2) as f64));
                }
            }
            halo(c, lx - 1, ly, 4, (255, 220, 150), 0.4 * dim);
        }
    }

    fn paint_smoke(&self, c: &mut Canvas, v: &View) {
        let left = v.focus - v.xc;
        for p in &self.puffs {
            let k = p.age / p.life;
            let col = if p.white { (250, 250, 252) } else { mix((172, 170, 174), (232, 232, 236), k * 1.6) };
            // Glowing sparks light the smoke by the chimney at night.
            let col = mix(v.lt.pal.lit(col), (255, 170, 90), if p.white { 0.0 } else { 0.35 * v.lt.night * (1.0 - k * 5.0).max(0.0) });
            c.disk(p.wx - left, p.y, p.r, col, 0.72 * (1.0 - k).powf(0.8));
        }
    }

    /// The bridge and train mirrored in the lake.
    fn paint_reflection(&self, c: &mut Canvas, v: &View) {
        let line = self.ty + 7;
        if !self.line.iter().any(|r| r.lake.is_some_and(|(a, b)| b > v.focus - v.xc * 2.0 && a < v.focus + v.xc * 2.0)) {
            return;
        }
        for y in line..self.h as i32 {
            let p = (y as f64 - self.hz) / (self.ty as f64 - self.hz);
            let from = 2 * line - y - 1;
            for x in 0..self.w as i32 {
                if !self.wet(v.focus + (x as f64 - v.xc) / p, y) {
                    continue;
                }
                let wave = ((y as f64 * 1.3 + self.time * 2.0).sin() * 1.2).round() as i32;
                let sx = (x + wave).clamp(0, self.w as i32 - 1);
                // Squash it so the whole train fits in the near water.
                let sy = from - (y - line) * 2;
                if c.inside(sx, sy) {
                    let col = c.pix[sy as usize * self.w + sx as usize];
                    c.blend(x, y, col, 0.34);
                }
            }
        }
    }

    fn paint_crossing(&self, c: &mut Canvas, v: &View, road: f64) {
        let x = (road - (v.focus - v.xc)).round() as i32;
        if x < -40 || x > self.w as i32 + 40 {
            return;
        }
        let pal = &v.lt.pal;
        let ty = self.ty;
        for dx in -6..=6 {
            c.set(x + dx, ty + 1, pal.lit((116, 110, 108)));
            c.set(x + dx, ty + 2, pal.lit((116, 110, 108)));
        }
        let closed = self.front > road - 190.0 && self.front - self.train_len() < road + 6.0;
        // The gate swings down from the left post.
        let near = if closed { ((self.front - road + 190.0) / 40.0).clamp(0.0, 1.0) } else { (1.0 - (self.front - self.train_len() - road - 6.0) / 40.0).clamp(0.0, 1.0) };
        let near = if self.front < road - 190.0 { 0.0 } else { near };
        let (px, py) = (x - 9, ty + 5);
        for i in 0..6 {
            c.set(px, py - i, pal.lit((226, 224, 220)));
        }
        let a = (1.0 - near) * 1.35;
        for i in 1..17 {
            let col = if i / 3 % 2 == 0 { (214, 60, 52) } else { (244, 240, 234) };
            c.put(px as f64 + i as f64 * a.cos(), (py - 4) as f64 - i as f64 * a.sin(), pal.lit(col), 1.0);
        }
        let on = closed && (self.time * 2.4) as i64 % 2 == 0;
        c.set(px - 1, py - 6, if on { (255, 70, 60) } else { pal.lit((96, 40, 40)) });
        c.set(px + 1, py - 6, if closed && !on { (255, 70, 60) } else { pal.lit((96, 40, 40)) });
        // A car waits, seen from behind.
        let p = 1.62;
        let cx = (v.xc + (road - v.focus) * p).round() as i32 + 2;
        let cy = self.row(p).round() as i32;
        let paint = pal.lit(COATS[(hash(road as i32, 0, 71) * COATS.len() as f64) as usize]);
        for dx in -3..=3 {
            c.set(cx + dx, cy - 2, paint);
            c.set(cx + dx, cy - 3, paint);
            if dx.abs() < 3 {
                c.set(cx + dx, cy - 4, if dx.abs() < 2 { pal.lit((120, 160, 186)) } else { paint });
                c.set(cx + dx, cy - 5, paint);
            }
        }
        for dx in [-3, -2, 2, 3] {
            c.set(cx + dx, cy - 1, pal.lit((40, 38, 42)));
        }
        for dx in [-3, 3] {
            c.set(cx + dx, cy - 3, (232, 62, 50));
        }
    }

    /// The near platform with its lamps and people, in front of the train.
    fn paint_platform(&self, c: &mut Canvas, v: &View, r: &Region) {
        let pal = &v.lt.pal;
        let left = v.focus - v.xc;
        let (x0, x1) = ((r.end + PLATFORM.0 - left).round() as i32, (r.end + PLATFORM.1 - left).round() as i32);
        if x0 > self.w as i32 || x1 < 0 {
            return;
        }
        let top = self.ty + 2;
        for x in x0.max(0)..=x1.min(self.w as i32 - 1) {
            c.set(x, top, pal.lit((238, 206, 96)));
            for i in 1..5 {
                let joint = (x - x0) % 8 == 0;
                c.set(x, top + i, pal.lit(scale((184, 178, 170), if joint { 0.86 } else { 1.0 })));
            }
            c.set(x, top + 5, pal.lit((112, 106, 104)));
            c.set(x, top + 6, pal.lit((90, 86, 86)));
        }
        for p in &r.people {
            if p.home.is_some_and(f64::is_nan) {
                continue; // still on the train
            }
            let walking = p.goal.is_some() && p.wait <= 0.0;
            let x = (p.wx - left).round() as i32;
            let y = top + 2 + p.row;
            let step = walking && (self.time * 7.0 + p.wx).sin() > 0.0;
            c.set(x, y - 4, pal.lit(SKIN));
            c.set(x, y - 3, pal.lit(p.coat));
            c.set(x, y - 2, pal.lit(p.coat));
            c.set(x, y - 1, pal.lit((58, 56, 72)));
            c.set(x - i32::from(step), y, pal.lit((58, 56, 72)));
            if p.crate_ {
                for dx in 1..4 {
                    for dy in 1..4 {
                        c.set(x + dx, y - dy, pal.lit(scale((196, 150, 90), if dx == 2 && dy == 2 { 1.0 } else { 0.8 })));
                    }
                }
            }
        }
        for i in 0..4 {
            let x = x0 + 14 + i * 34;
            for k in 0..10 {
                c.set(x, top + 4 - k, pal.lit((64, 78, 84)));
            }
            let on = v.lt.night > 0.25;
            c.set(x, top - 6, if on { (255, 230, 160) } else { pal.lit((220, 222, 214)) });
            halo(c, x, top - 6, 7, (255, 196, 110), 0.4 * v.lt.night);
        }
    }
}

/// Soft light around a lamp.
fn halo(c: &mut Canvas, x: i32, y: i32, r: i32, col: Rgb, a: f64) {
    if a <= 0.02 {
        return;
    }
    for dy in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dy * dy) as f64).sqrt() / r as f64;
            if d < 1.0 {
                c.glow(x + dx, y + dy, col, a * (1.0 - d).powi(2));
            }
        }
    }
}

// ── Mode trait ──────────────────────────────────────────────────────

impl Mode for TrainJourneyMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.size != (width, height) {
            self.resize(width, height);
        }
        if !self.ready() {
            return;
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.day = (self.day + dt / DAY_SECS).fract();
        self.extend_line();
        self.drive(dt);
        self.screen += (self.screen_goal() - self.screen) * (1.0 - (-dt * 0.9).exp());
        self.update_people(dt);
        self.update_smoke(dt);
        self.update_flyby(dt);
        pixel::drift_clouds(&mut self.clouds, dt, 1.5, self.w, (self.h as f64 * 0.45) as i32);

        let key = if self.tod == 0 { (self.day * 600.0) as i32 } else { -(self.tod as i32) };
        if self.sky_key != Some(key) {
            self.sky_key = Some(key);
            let mut sky = Layer::new(self.w, self.h);
            pixel::paint_day_sky(&mut sky, self.h as i32, &light_at(cycle_phase(self.tod, self.day), 0.0), 1.0);
            self.sky = sky;
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        if !self.ready() || self.size != (width, height) || self.sky_key.is_none() || self.line.is_empty() {
            return pixel::blank(width as usize, height as usize);
        }
        self.paint().to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("time", "Time of day", CYCLE_TIMES, self.tod),
            Param::choice("scenery", "Scenery", SCENERY, self.scenery),
            Param::choice("stops", "Station stops", STOPS, self.stops),
            Param::slider("pace", "Train speed", 0.5, 2.0, 0.1, self.pace),
            Param::slider("cars", "Cars", 2.0, 6.0, 1.0, self.car_count as f64),
            Param::toggle("flybys", "Flybys", self.flybys),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "time" => self.tod = (value.round() as usize).min(CYCLE_TIMES.len() - 1),
            "scenery" => {
                let s = (value.round() as usize).min(SCENERY.len() - 1);
                if s != self.scenery {
                    self.scenery = s;
                    self.restart();
                }
            }
            "stops" => {
                let s = (value.round() as usize).min(STOPS.len() - 1);
                if s != self.stops {
                    self.stops = s;
                    self.restart();
                }
            }
            "pace" => self.pace = value.clamp(0.5, 2.0),
            "cars" => {
                let n = (value.round() as usize).clamp(2, 6);
                if n != self.car_count {
                    self.car_count = n;
                    self.build_cars();
                    self.swap = false;
                }
            }
            "flybys" => self.flybys = value >= 0.5,
            _ => {}
        }
    }
}
