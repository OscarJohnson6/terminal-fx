// ===== src/modes/street_parallax.rs =====
//
// StreetParallaxMode
//
// A drive through a city, seen from the side. The camera follows one car,
// so the road, the pavement, the buildings and the parked things all slide
// past together, and only what is far away moves more slowly.
//
// The drive goes from one district to the next: downtown offices, neon
// streets, the harbor, the suburbs and a park. Crossings have traffic
// lights; the car stops at red, people walk over, and it drives on.
//
// Everything on the ground has a place in the city, in pixels along the
// road. Its place on screen is that minus `self.view`, a whole number, so
// things that stand still in the city never shake against each other.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{CYCLE_TIMES, Canvas, Layer, Light, Rgb, blank, cycle_phase, hash, light_at, mix, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1};
use crate::sprite::Sprite;
use rand::RngExt;

const CARS: &[&str] = &["Red coupe", "Camper van", "Taxi", "Scooter"];
const WEATHER: &[&str] = &["Changing", "Clear", "Rain"];
const DAY_SECS: f64 = 300.0;
/// How fast the car likes to go, in pixels a second.
const CRUISE: f64 = 34.0;
const CROSSING: f64 = 26.0;

// ── The city ────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum District {
    Downtown,
    Neon,
    Harbor,
    Suburbs,
    Park,
}

use District::*;
const ROUTE: &[District] = &[Downtown, Neon, Harbor, Suburbs, Park];

/// Something built beside the road, drawn once when it comes into sight.
struct Lot {
    x: i32,
    art: Layer,
    /// Pixels that shine after dark: lit windows, signs, lamps.
    lights: Vec<Shine>,
}

struct Shine {
    x: i32,
    y: i32,
    color: Rgb,
    /// How far the light spreads around it (0 = only the pixel).
    reach: f64,
    kind: Glow,
}

#[derive(Clone, Copy, PartialEq)]
enum Glow {
    Window,
    Neon,
    Lamp,
}

/// A crossing with traffic lights. `x` is its middle.
struct Crossing {
    x: f64,
    green: bool,
    timer: f64,
}

// ── Who is on the road ──────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Coupe,
    Camper,
    Taxi,
    Scooter,
    Hatch,
    Van,
    Bus,
    Truck,
}

impl Kind {
    // Facing right. b body, B its shaded lower half, w window, l front
    // light, r rear light, t trim, h rider, '.' see-through.
    fn rows(self) -> &'static [&'static str] {
        match self {
            Kind::Coupe => &[
                "......bbbbbb.......",
                "....bbwwbwwwb......",
                "...bbwwwbwwwwb.....",
                "rbbbbbbbbbbbbbbbb..",
                "rbbbbbbbbbbbbbbbbbl",
                "BBBBBBBBBBBBBBBBBBt",
                ".BBBBBBBBBBBBBBBBB.",
            ],
            Kind::Camper => &[
                ".cccccccccccccccc..",
                "cccccccccccccccccc.",
                "ccwwwcwwwcwwwcwwwwc",
                "ccwwwcwwwcwwwcwwwww",
                "cccccccccccccccwwww",
                "bbbbbbbbbbbbbbbbbbb",
                "rbbbbbbbbbbbbbbbbbl",
                "BBBBBBBBBBBBBBBBBBt",
                ".BBBBBBBBBBBBBBBBB.",
            ],
            Kind::Taxi => &[
                "........yyy........",
                ".....bbbbbbbb......",
                "....bwwwbwwwwb.....",
                "...bbwwwbwwwwwb....",
                "rbbbbbbbbbbbbbbbbb.",
                "rkbkbkbkbkbkbkbkbbl",
                "BBBBBBBBBBBBBBBBBBt",
                ".BBBBBBBBBBBBBBBBB.",
            ],
            Kind::Scooter => &[
                "...hhh...",
                "...hhs...",
                "..jjj....",
                "..jjjjj.t",
                "..jjj..tt",
                "bbbpp..bl",
                "rbbbpp.bb",
                ".BBBBBBB.",
            ],
            Kind::Hatch => &[
                "..bbbbbbbb.....",
                ".bwwwbwwwwb....",
                ".bwwwbwwwwwb...",
                "rbbbbbbbbbbbbb.",
                "rbbbbbbbbbbbbbl",
                "BBBBBBBBBBBBBBt",
            ],
            Kind::Van => &[
                "bbbbbbbbbbbbbb...",
                "bbbbbbbbbbbbwwb..",
                "bbbbbbbbbbbbwwwb.",
                "bbbbbbbbbbbbwwwwb",
                "rbbbbbbbbbbbbbbbb",
                "rbbbbbbbbbbbbbbbl",
                "BBBBBBBBBBBBBBBBt",
            ],
            Kind::Bus => &[
                ".bbbbbbbbbbbbbbbbbbbbbbbbbbbb.",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbyyb",
                "bwwwbwwwbwwwbwwwbwwwbwwwbwwwww",
                "bwwwbwwwbwwwbwwwbwwwbwwwbwwwww",
                "bwwwbwwwbwwwbwwwbwwwbwwwbbwwww",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "rccccccccccccccccccccccccccccb",
                "rbbbbbbbbbbbbbbbbbbbbbbbbbbbbl",
                "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBt",
            ],
            Kind::Truck => &[
                "cccccccccccccccccc......",
                "cccccccccccccccccc.bbbb.",
                "cccccccccccccccccc.bwwwb",
                "cccccccccccccccccc.bwwwb",
                "cccccccccccccccccc.bbbbb",
                "rcccccccccccccccccBbbbbb",
                "BBBBBBBBBBBBBBBBBBBbbbbl",
                "BBBBBBBBBBBBBBBBBBBBBBBt",
            ],
        }
    }

    /// Where its wheels are, and how big.
    fn wheels(self) -> (&'static [i32], i32) {
        match self {
            Kind::Coupe | Kind::Camper | Kind::Taxi => (&[4, 14], 2),
            Kind::Scooter => (&[1, 7], 1),
            Kind::Hatch => (&[3, 11], 2),
            Kind::Van => (&[3, 13], 2),
            Kind::Bus => (&[6, 23], 2),
            Kind::Truck => (&[3, 8, 20], 2),
        }
    }

    fn len(self) -> f64 {
        self.rows()[0].len() as f64
    }

    fn color(self, rng: &mut impl RngExt) -> Rgb {
        const PAINT: &[Rgb] = &[(196, 60, 58), (66, 110, 176), (222, 222, 226), (62, 64, 72), (86, 150, 112), (212, 150, 62), (128, 84, 150), (120, 180, 200)];
        match self {
            Kind::Taxi => (238, 188, 52),
            Kind::Bus => [(196, 58, 54), (52, 112, 168), (74, 140, 90)][rng.random_range(0..3)],
            Kind::Camper => (78, 176, 172),
            Kind::Coupe => (214, 52, 50),
            Kind::Scooter => (120, 206, 180),
            _ => PAINT[rng.random_range(0..PAINT.len())],
        }
    }
}

/// Which strip of road. Right-hand traffic: the near lanes go right.
#[derive(Clone, Copy, PartialEq)]
enum Lane {
    Oncoming,
    Passing,
}

struct Car {
    kind: Kind,
    color: Rgb,
    lane: Lane,
    /// Its rear end when going right, its nose when going left.
    x: f64,
    v: f64,
    cruise: f64,
    braking: bool,
}

struct Walker {
    x: f64,
    v: f64,
    coat: Rgb,
    hair: Rgb,
    seed: f64,
    dog: bool,
    /// Walking over the road at a crossing: how far, 0 to 1.
    over: Option<f64>,
}

struct Puff {
    x: f64,
    y: f64,
    age: f64,
}

// ── Layout ──────────────────────────────────────────────────────────

/// The rows of the picture, for a window `h` pixels high.
#[derive(Clone, Copy)]
struct Rows {
    /// Bottom of the buildings and top of the pavement.
    walk: i32,
    road: i32,
    /// Where the wheels touch: oncoming, passing, and our own car.
    lanes: [i32; 3],
    h: i32,
}

fn rows_for(h: usize) -> Rows {
    let hf = h as f64;
    let road_high = (hf * 0.27).max(9.0);
    let road = (hf - road_high).round() as i32;
    let walk = road - (hf * 0.075).round().max(2.0) as i32;
    let lane = |k: f64| road + (road_high * k).round() as i32;
    Rows { walk, road, lanes: [lane(0.24), lane(0.58), lane(0.90)], h: h as i32 }
}

pub struct StreetParallaxMode {
    speed: f64,
    time: f64,
    phase: f64,
    /// Size in pixels of the world, and how much bigger it is shown.
    dims: (usize, usize, usize),

    /// Our car: its rear end in the city, and its speed.
    x: f64,
    v: f64,
    /// The left edge of the screen in the city.
    view: i32,
    lots: Vec<Lot>,
    /// Where the next lot goes and how much of this district is left.
    built_to: i32,
    district: usize,
    left: i32,
    next_crossing: i32,
    crossings: Vec<Crossing>,
    cars: Vec<Car>,
    next_car: f64,
    walkers: Vec<Walker>,
    puffs: Vec<Puff>,
    drops: Vec<(f64, f64, f64)>,
    rain: f64,
    raining: bool,
    rain_timer: f64,
    /// Which district is around the car, for the far background.
    sea: f64,

    car: usize,
    tod: usize,
    weather: usize,
    traffic: usize,
    pace: f64,
}

impl StreetParallaxMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            phase: 0.36,
            dims: (0, 0, 1),
            x: 0.0,
            v: CRUISE,
            view: 0,
            lots: Vec::new(),
            built_to: 0,
            district: 0,
            left: 0,
            next_crossing: 0,
            crossings: Vec::new(),
            cars: Vec::new(),
            next_car: 0.0,
            walkers: Vec::new(),
            puffs: Vec::new(),
            drops: Vec::new(),
            rain: 0.0,
            raining: false,
            rain_timer: 50.0,
            sea: 0.0,
            car: 0,
            tod: 0,
            weather: 0,
            traffic: 5,
            pace: 1.0,
        }
    }

    fn hero(&self) -> Kind {
        [Kind::Coupe, Kind::Camper, Kind::Taxi, Kind::Scooter][self.car]
    }

    fn reset(&mut self, w: usize, h: usize, k: usize) {
        self.dims = (w, h, k);
        self.lots.clear();
        self.crossings.clear();
        self.cars.clear();
        self.walkers.clear();
        self.puffs.clear();
        self.drops.clear();
        self.x = 0.0;
        self.v = CRUISE * self.pace;
        self.view = self.camera();
        self.built_to = self.view - 60;
        self.district = rand::rng().random_range(0..ROUTE.len());
        self.left = 420;
        self.next_crossing = self.view + w as i32 + 90;
        self.extend();
    }

    fn camera(&self) -> i32 {
        // Our car stays about a third of the way across.
        self.x.floor() as i32 - (self.dims.0 as f64 * 0.34 - self.hero().len() / 2.0).max(1.0) as i32
    }

    /// Build the city ahead until it reaches past the screen.
    fn extend(&mut self) {
        let mut rng = rand::rng();
        let rows = rows_for(self.dims.1);
        let end = self.view + self.dims.0 as i32 + 60;
        while self.built_to < end {
            if self.built_to >= self.next_crossing {
                let x = self.built_to as f64 + CROSSING / 2.0;
                self.crossings.push(Crossing { x, green: rng.random_bool(0.4), timer: rng.random_range(4.0..11.0) });
                self.built_to += CROSSING as i32;
                self.next_crossing = self.built_to + rng.random_range(330..560);
                continue;
            }
            if self.left <= 0 {
                self.district = (self.district + 1) % ROUTE.len();
                self.left = rng.random_range(480..760);
            }
            let mut lot = build_lot(ROUTE[self.district], rows, &mut rng);
            lot.x = self.built_to;
            let wide = lot.art.w as i32;
            self.built_to += wide;
            self.left -= wide;
            // Someone out for a walk.
            if rng.random_bool(0.5) {
                self.walkers.push(new_walker(&mut rng, lot.x as f64 + wide as f64 / 2.0));
            }
            self.lots.push(lot);
        }
        let gone = self.view - 90;
        self.lots.retain(|l| l.x + l.art.w as i32 > gone);
        self.crossings.retain(|c| c.x > gone as f64);
        self.walkers.retain(|p| p.x > gone as f64);
    }

    /// The place to stop ahead of `nose` if a light says so.
    fn stop_line(&self, nose: f64, right: bool) -> Option<f64> {
        let half = CROSSING / 2.0 + 3.0;
        self.crossings
            .iter()
            .filter(|c| !c.green)
            .map(|c| if right { c.x - half - nose } else { nose - (c.x + half) })
            .filter(|d| *d > -4.0)
            .min_by(f64::total_cmp)
    }
}

/// Speed up toward `cruise`, or brake to stop within `gap`.
fn drive(v: f64, cruise: f64, gap: Option<f64>, dt: f64) -> (f64, bool) {
    // The speed from which a gentle brake still stops in time.
    let safe = gap.map_or(f64::MAX, |g| (2.0 * 17.0 * (g - 1.0).max(0.0)).sqrt());
    let want = cruise.min(safe);
    if want < v {
        ((v - 46.0 * dt).max(want), v - want > 1.0 || want < 3.0)
    } else {
        ((v + 13.0 * dt).min(want), v < 0.5)
    }
}

fn new_walker(rng: &mut impl RngExt, x: f64) -> Walker {
    const COATS: &[Rgb] = &[(206, 82, 74), (72, 122, 190), (228, 188, 84), (84, 160, 112), (150, 96, 170), (226, 226, 226), (70, 72, 88)];
    const HAIR: &[Rgb] = &[(48, 34, 28), (118, 74, 40), (212, 176, 100), (40, 40, 48), (150, 150, 155)];
    let v = rng.random_range(3.0..6.5);
    Walker {
        x,
        v: if rng.random_bool(0.5) { v } else { -v },
        coat: COATS[rng.random_range(0..COATS.len())],
        hair: HAIR[rng.random_range(0..HAIR.len())],
        seed: rng.random_range(0.0..10.0),
        dog: rng.random_bool(0.18),
        over: None,
    }
}

impl Mode for StreetParallaxMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        // Very big windows show a smaller world with bigger pixels.
        let k = (height as usize * 2 / 90).max(1);
        let (w, h) = ((width as usize).div_ceil(k).max(1), (height as usize * 2).div_ceil(k).max(2));
        if self.dims != (w, h, k) {
            self.reset(w, h, k);
        }
        let dt = (dt * self.speed).min(0.1);
        let mut rng = rand::rng();
        self.time += dt;
        self.phase += dt / DAY_SECS;

        // Weather.
        self.rain_timer -= dt;
        if self.rain_timer <= 0.0 {
            self.raining = !self.raining;
            self.rain_timer = if self.raining { rng.random_range(35.0..60.0) } else { rng.random_range(70.0..140.0) };
        }
        let wet = match self.weather {
            1 => false,
            2 => true,
            _ => self.raining,
        };
        self.rain = (self.rain + if wet { dt } else { -dt } / 5.0).clamp(0.0, 1.0);

        // Traffic lights. A red one near the car lets people over.
        for c in &mut self.crossings {
            c.timer -= dt;
            if c.timer <= 0.0 {
                c.green = !c.green;
                c.timer = if c.green { rng.random_range(11.0..17.0) } else { rng.random_range(7.0..9.0) };
                if !c.green {
                    for i in 0..rng.random_range(1..=4) {
                        let x = c.x + rng.random_range(-6.0..6.0);
                        let mut p = new_walker(&mut rng, x);
                        p.dog = false;
                        p.over = Some(-0.18 - 0.09 * i as f64);
                        self.walkers.push(p);
                    }
                }
            }
        }

        // Our car.
        let kind = self.hero();
        let nose = self.x + kind.len();
        let (v, _) = drive(self.v, CRUISE * self.pace, self.stop_line(nose, true), dt);
        self.v = v;
        self.x += v * dt;
        self.view = self.camera();
        self.extend();

        self.drive_others(dt, &mut rng);

        for p in &mut self.walkers {
            match &mut p.over {
                Some(k) => *k += dt * 0.17,
                None => p.x += p.v * dt,
            }
        }
        self.walkers.retain(|p| p.over.is_none_or(|k| k < 1.15));

        // Exhaust when pulling away.
        if self.v > 0.5 && rng.random_bool((dt * if self.v < 20.0 { 9.0 } else { 1.5 }).min(1.0)) {
            let y = rows_for(h).lanes[2] as f64 - 1.5;
            self.puffs.push(Puff { x: self.x - 1.0, y, age: 0.0 });
        }
        for p in &mut self.puffs {
            p.age += dt;
            p.y -= 2.4 * dt;
        }
        self.puffs.retain(|p| p.age < 1.3);

        let want = (w * h / 60) as f64 * self.rain;
        while (self.drops.len() as f64) < want {
            self.drops.push((rng.random_range(0.0..w as f64 + h as f64 * 0.5), rng.random_range(-(h as f64)..0.0), rng.random_range(0.6..1.0)));
        }
        // Driving into it, the rain slants.
        let slant = 14.0 + self.v * 0.8;
        for d in &mut self.drops {
            d.1 += 95.0 * d.2 * dt;
            d.0 -= slant * d.2 * dt;
        }
        self.drops.retain(|d| d.1 < h as f64);

        let near_sea = self.lots.iter().any(|l| l.x < self.view + w as i32 / 2 && l.x + l.art.w as i32 > self.view + w as i32 / 2 && l.art.w == HARBOR_W);
        self.sea = (self.sea + if near_sea { dt } else { -dt } / 4.0).clamp(0.0, 1.0);
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let (cols, rows) = (width as usize, height as usize);
        let (w, h, k) = self.dims;
        if self.lots.is_empty() || cols.div_ceil(k).max(1) != w || (rows * 2).div_ceil(k).max(2) != h {
            return blank(cols, rows);
        }
        self.paint().enlarged(k, cols, rows * 2).to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("car", "Your car", CARS, self.car),
            Param::choice("tod", "Time of day", CYCLE_TIMES, self.tod),
            Param::choice("weather", "Weather", WEATHER, self.weather),
            Param::slider("traffic", "Traffic", 0.0, 10.0, 1.0, self.traffic as f64),
            Param::slider("pace", "Driving speed", 0.5, 2.0, 0.1, self.pace),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        match id {
            "car" => self.car = (v as usize).min(CARS.len() - 1),
            "tod" => self.tod = (v as usize).min(CYCLE_TIMES.len() - 1),
            "weather" => self.weather = (v as usize).min(WEATHER.len() - 1),
            "traffic" => self.traffic = v.clamp(0.0, 10.0) as usize,
            "pace" => self.pace = v.clamp(0.5, 2.0),
            _ => {}
        }
    }
}

impl StreetParallaxMode {
    fn drive_others(&mut self, dt: f64, rng: &mut rand::rngs::ThreadRng) {
        let w = self.dims.0 as f64;
        self.next_car -= dt;
        if self.next_car <= 0.0 && self.cars.len() < self.traffic {
            self.next_car = rng.random_range(1.0..9.0) / (self.traffic as f64 * 0.4).max(0.5);
            let kind = [Kind::Hatch, Kind::Hatch, Kind::Van, Kind::Taxi, Kind::Bus, Kind::Truck, Kind::Scooter, Kind::Hatch][rng.random_range(0..8)];
            let lane = if rng.random_bool(0.6) { Lane::Oncoming } else { Lane::Passing };
            let (left, right) = (self.view as f64 - kind.len() - 14.0, self.view as f64 + w + 14.0);
            let (x, cruise) = match lane {
                Lane::Oncoming => (right, rng.random_range(24.0..38.0)),
                // Someone faster from behind, or someone slow ahead.
                Lane::Passing if rng.random_bool(0.6) => (left, CRUISE * self.pace + rng.random_range(5.0..14.0)),
                Lane::Passing => (right, (CRUISE * self.pace - rng.random_range(7.0..13.0)).max(8.0)),
            };
            // Only where whoever is behind has room to stop.
            let right = lane == Lane::Passing;
            let free = self.cars.iter().filter(|c| c.lane == lane).all(|c| {
                let behind = if (c.x > x) == right { cruise } else { c.v.max(c.cruise) };
                let between = if c.x > x { c.x - x - kind.len() } else { x - c.x - c.kind.len() };
                between > 8.0 + behind * behind / 34.0
            });
            if free {
                let color = kind.color(rng);
                self.cars.push(Car { kind, color, lane, x, v: cruise * 0.9, cruise, braking: false });
            }
        }
        let spots: Vec<(Lane, f64, f64)> = self.cars.iter().map(|c| (c.lane, c.x, c.kind.len())).collect();
        for i in 0..self.cars.len() {
            let (lane, x, len) = spots[i];
            let right = lane == Lane::Passing;
            let nose = if right { x + len } else { x };
            // The nearest thing to stop for: a red light or the car ahead.
            let mut gap = self.stop_line(nose, right);
            for (j, &(l, ox, olen)) in spots.iter().enumerate() {
                if i != j && l == lane {
                    let d = if right { ox - nose } else { nose - (ox + olen) };
                    if d > -olen && (if right { ox > x } else { ox < x }) {
                        gap = Some(gap.map_or(d - 3.0, |g| g.min(d - 3.0)));
                    }
                }
            }
            let c = &mut self.cars[i];
            let (v, braking) = drive(c.v, c.cruise, gap, dt);
            c.v = v;
            c.braking = braking;
            c.x += if right { v } else { -v } * dt;
        }
        let (a, b) = (self.view as f64 - 90.0, self.view as f64 + w + 90.0);
        let most = self.traffic;
        self.cars.retain(|c| c.x > a && c.x < b);
        if most == 0 {
            self.cars.clear();
        }
    }

    // ── Drawing ─────────────────────────────────────────────────────

    fn paint(&self) -> Canvas {
        let (w, h, _) = self.dims;
        let r = rows_for(h);
        let lt = light_at(cycle_phase(self.tod, self.phase), self.rain * 0.8);
        // Lamps come on before it is fully dark, and in the rain.
        let lamps = smoothstep(0.12, 0.7, lt.night + self.rain * 0.25);

        // Street lamps keep the road and the walls from going black.
        let under_lamps = |more: f64| {
            let mut l = light_at(cycle_phase(self.tod, self.phase), self.rain * 0.8);
            l.pal.ambient += more * lamps;
            l.pal.tint_amt *= 1.0 - 0.4 * lamps;
            l
        };
        let (walls, street) = (under_lamps(0.12), under_lamps(0.30));

        let mut sky = Layer::new(w, h);
        paint_day_sky(&mut sky, r.walk.max(1), &lt, 1.0 - 0.8 * self.rain);
        let mut c = Canvas::from_layer(&sky);
        paint_night_stars(&mut c, r.walk, self.time, lt.night * (1.0 - self.rain));
        self.paint_far(&mut c, r, &lt, lamps);

        for lot in &self.lots {
            c.stamp_at(&lot.art, lot.x - self.view, 0, false, |p| walls.pal.lit(p));
        }
        self.paint_ground(&mut c, r, &street);
        for cr in &self.crossings {
            self.paint_crossing(&mut c, r, &street, cr);
        }
        self.paint_lights(&mut c, lamps);

        for p in self.walkers.iter().filter(|p| p.over.is_none()) {
            self.paint_walker(&mut c, p, r.road as f64 - 1.0, &street);
        }
        let ours = Car { kind: self.hero(), color: self.hero().color(&mut rand::rng()), lane: Lane::Passing, x: self.x, v: self.v, cruise: 0.0, braking: self.stop_line(self.x + self.hero().len(), true).is_some_and(|g| g < 40.0) || self.v < 0.5 };
        for lane in [Lane::Oncoming, Lane::Passing] {
            for car in self.cars.iter().filter(|c| c.lane == lane) {
                self.paint_car(&mut c, car, r.lanes[lane as usize], &street, lamps);
            }
        }
        // People crossing walk toward us, in front of the waiting cars.
        for p in &self.walkers {
            if let Some(k) = p.over {
                let y = r.road as f64 + (r.h - r.road) as f64 * k;
                self.paint_walker(&mut c, p, y + 1.0, &street);
            }
        }
        for p in &self.puffs {
            let a = 0.35 * (1.0 - p.age / 1.3);
            c.disk(p.x - self.view as f64, p.y, 0.8 + p.age, mix((130, 130, 136), street.pal.haze, 0.3), a);
        }
        self.paint_car(&mut c, &ours, r.lanes[2], &street, lamps);
        self.paint_rain(&mut c, r);
        c
    }

    /// The skyline (or the sea) in the distance. It creeps by, so it moves
    /// by parts of a pixel; the two nearest columns are mixed to keep it smooth.
    fn paint_far(&self, c: &mut Canvas, r: Rows, lt: &Light, lamps: f64) {
        let base = r.walk;
        let high = base as f64;
        for (depth, seed, tall, fade) in [(0.10, 5u32, 0.46, 0.62), (0.28, 6, 0.34, 0.36)] {
            let pos = self.x * depth;
            let (step, part) = (pos.floor() as i32, pos.fract());
            let ink = mix(lt.pal.lit((74, 84, 112)), lt.pal.sky_hor, fade);
            let column = |x: i32| -> (f64, bool, i32, i32) {
                // Towers 7 to 13 wide, side by side.
                let cell = x.div_euclid(10);
                let inner = x.rem_euclid(10);
                let n = hash(cell, 0, seed);
                let gap = inner >= 7 + (hash(cell, 1, seed) * 4.0) as i32;
                let top = high * tall * (0.35 + 0.65 * n) * (1.0 - 0.55 * self.sea);
                (if gap { top * 0.45 } else { top }, gap, cell, inner)
            };
            for x in 0..c.w as i32 {
                let (a, b) = (column(x + step), column(x + step + 1));
                for (col, share) in [(a, 1.0 - part), (b, part)] {
                    if share < 0.02 {
                        continue;
                    }
                    let top = base - col.0 as i32;
                    for y in top.max(0)..base {
                        c.blend(x, y, ink, share * if share > 0.98 { 1.0 } else { 0.9 });
                        // Lit windows, a fixed grid on each tower.
                        if !col.1 && lamps > 0.05 && col.3 % 2 == 1 && (y - top) % 3 == 2 && hash(col.2 * 16 + col.3, y - base, seed + 9) > 0.55 {
                            c.blend(x, y, (255, 214, 140), share * lamps * (0.75 - fade * 0.7));
                        }
                    }
                }
            }
        }
        if self.sea > 0.0 {
            // Water behind the harbor.
            let top = base - (high * 0.16) as i32;
            for y in top.max(0)..base {
                for x in 0..c.w as i32 {
                    let d = (y - top) as f64 / (high * 0.16).max(1.0);
                    let wave = (x as f64 * 0.35 + (y * 3) as f64 + self.time * 1.4 + self.view as f64 * 0.12).sin();
                    let col = mix(mix(lt.pal.sea_far, lt.pal.sea_near, d * 0.7), lt.pal.crest, (wave - 0.55).max(0.0));
                    c.blend(x, y, col, smoothstep(0.0, 1.0, self.sea));
                }
            }
        }
    }

    fn paint_ground(&self, c: &mut Canvas, r: Rows, lt: &Light) {
        let w = c.w as i32;
        let wet = self.rain;
        for y in r.walk..r.h {
            for x in 0..w {
                let wx = x + self.view;
                let grit = hash(wx, y, 91);
                let col = if y < r.road - 1 {
                    // Paving slabs.
                    let slab = wx.rem_euclid(9) == 0;
                    scale((142, 138, 134), if slab { 0.80 } else { 0.96 + 0.07 * grit })
                } else if y == r.road - 1 {
                    (176, 172, 166)
                } else if y == r.road {
                    (44, 45, 50)
                } else {
                    scale((68, 70, 77), 0.95 + 0.10 * grit)
                };
                c.set(x, y, lt.pal.lit(scale(col, 1.0 - 0.30 * wet)));
            }
        }
        // Lines: solid yellow between the directions, dashes between our lanes.
        let line = |k: f64| r.road + ((r.h - r.road) as f64 * k) as i32;
        let (mid, dash) = (line(0.33), line(0.68));
        for x in 0..w {
            let wx = x + self.view;
            if self.crossings.iter().any(|cr| (wx as f64 - cr.x).abs() < CROSSING / 2.0 + 2.0) {
                continue;
            }
            c.set(x, mid, lt.pal.lit((206, 164, 62)));
            if wx.rem_euclid(18) < 9 {
                c.set(x, dash, lt.pal.lit((206, 206, 204)));
            }
        }
        // Puddles mirror the sky.
        if wet > 0.2 {
            for y in r.road + 1..r.h {
                for x in 0..w {
                    let wx = (x + self.view) as f64;
                    let n = vnoise1(wx * 0.07, 92 + (y / 2) as u32);
                    if n > 0.66 {
                        c.blend(x, y, mix(lt.pal.sky_mid, (150, 160, 180), 0.25), (n - 0.66) * 2.0 * wet);
                    }
                }
            }
        }
    }

    fn paint_crossing(&self, c: &mut Canvas, r: Rows, lt: &Light, cr: &Crossing) {
        let half = (CROSSING / 2.0) as i32;
        let mid = cr.x.floor() as i32 - self.view;
        if mid < -half - 12 || mid > c.w as i32 + half + 12 {
            return;
        }
        // The side street runs away from us, narrowing.
        let far = r.walk - ((r.walk as f64) * 0.13) as i32;
        for y in far..r.road {
            let t = (y - far) as f64 / (r.road - far).max(1) as f64;
            let reach = (2.0 + (half as f64 - 2.0) * t) as i32;
            for dx in -half..=half {
                let col = if dx.abs() <= reach {
                    if dx == 0 && (y - far) % 4 < 2 { (180, 176, 160) } else { (70, 72, 80) }
                } else {
                    (142, 138, 134)
                };
                // Hazy at the far end.
                c.set(mid + dx, y, mix(lt.pal.lit(scale(col, 1.0 - 0.3 * self.rain)), lt.pal.haze, 0.45 * (1.0 - t)));
            }
        }
        // Stripes for walking over.
        for y in r.road + 1..r.h {
            if (y - r.road) % 4 < 2 {
                for dx in -7..=7 {
                    c.set(mid + dx, y, lt.pal.lit((214, 214, 212)));
                }
            }
        }
        // The lights stand before the crossing.
        let x = mid - half - 2;
        let top = r.road - 17;
        for y in top..r.road {
            c.set(x, y, lt.pal.lit((58, 60, 66)));
        }
        for dy in 0..8 {
            for dx in -1..=1 {
                c.set(x + dx, top + dy, (30, 32, 36));
            }
        }
        let amber = cr.green && cr.timer < 1.6;
        for (i, (col, on)) in [((255, 66, 52), !cr.green), ((255, 184, 50), amber), ((70, 240, 130), cr.green && !amber)].into_iter().enumerate() {
            let y = top + 1 + i as i32 * 2 + i32::from(i == 2);
            c.set(x, y, if on { col } else { scale(col, 0.22) });
            if on {
                light_spot(c, x as f64, y as f64, 5.0, col, 0.30);
            }
        }
    }

    fn paint_lights(&self, c: &mut Canvas, lamps: f64) {
        for lot in &self.lots {
            let ox = lot.x - self.view;
            if ox + (lot.art.w as i32) < -20 || ox > c.w as i32 + 20 {
                continue;
            }
            for s in &lot.lights {
                let (x, y) = (ox + s.x, s.y);
                let k = match s.kind {
                    Glow::Window => lamps * 0.92,
                    // Signs are on all day, just not as bright, and buzz.
                    Glow::Neon => {
                        let buzz = hash(lot.x + s.x / 9, (self.time * 9.0) as i32, 93);
                        (0.40 + 0.60 * lamps) * if buzz > 0.985 { 0.35 } else { 1.0 }
                    }
                    Glow::Lamp => lamps,
                };
                if k > 0.02 {
                    c.blend(x, y, s.color, k);
                    if s.reach > 0.0 && lamps > 0.05 {
                        light_spot(c, x as f64, y as f64, s.reach, s.color, lamps * if s.kind == Glow::Lamp { 0.30 } else { 0.10 });
                    }
                }
            }
        }
    }

    fn paint_walker(&self, c: &mut Canvas, p: &Walker, foot: f64, lt: &Light) {
        let x = if p.over.is_some() { p.x.floor() as i32 } else { p.x.round() as i32 } - self.view;
        if x < -8 || x > c.w as i32 + 8 {
            return;
        }
        let y = foot.round() as i32;
        let lit = |col: Rgb| lt.pal.lit(col);
        let stride = (self.time * p.v.abs() * 1.5 + p.seed).sin();
        let back = if p.v < 0.0 { 1 } else { -1 };
        let legs = scale(p.coat, 0.42);
        if p.over.is_some() || stride.abs() < 0.4 {
            c.set(x, y, lit(legs));
            c.set(x, y - 1, lit(legs));
            if p.over.is_some() && stride > 0.0 {
                c.set(x + 1, y - 1, lit(legs));
            }
        } else {
            c.set(x - 1, y, lit(legs));
            c.set(x + 1, y, lit(legs));
            c.set(x, y - 1, lit(legs));
        }
        for dy in 2..=4 {
            c.set(x, y - dy, lit(p.coat));
            c.set(x + back, y - dy, lit(scale(p.coat, 0.82)));
        }
        c.set(x, y - 5, lit((232, 188, 156)));
        c.set(x + back, y - 5, lit(p.hair));
        c.set(x, y - 6, lit(p.hair));
        c.set(x + back, y - 6, lit(p.hair));
        if self.rain > 0.3 {
            for dx in -2i32..=2 {
                c.set(x + dx, y - 8 + dx.abs() / 2, lit(mix(p.coat, (240, 240, 240), 0.25)));
            }
            c.set(x, y - 7, lit((70, 70, 76)));
        }
        if p.dog {
            let d = x - back * 5;
            let fur = lit(mix((150, 104, 62), (90, 70, 60), p.seed / 10.0));
            for dx in -1..=1 {
                c.set(d + dx, y - 1, fur);
            }
            c.set(d - back * 2, y - 2, fur);
            c.set(d + back * 2, y - 2, fur);
            let step = if stride > 0.0 { 0 } else { 1 };
            c.set(d - 1 + step, y, fur);
            c.set(d + step, y, fur);
        }
    }

    fn paint_car(&self, c: &mut Canvas, car: &Car, ground: i32, lt: &Light, lamps: f64) {
        let rows = car.kind.rows();
        let right = car.lane != Lane::Oncoming;
        let (wide, tall) = (rows[0].len() as i32, rows.len() as i32);
        let x = car.x.floor() as i32 - self.view;
        if x < -wide - 40 || x > c.w as i32 + 40 {
            return;
        }
        let (wheels, size) = car.kind.wheels();
        // The body rides a pixel or two above the road and bobs a little.
        let bob = i32::from(car.v > 4.0 && (self.time * 7.0 + car.x * 0.02).sin() > 0.86);
        let top = ground - tall - size + 1 - bob;
        for dx in 0..wide {
            c.blend(x + dx, ground + 1, (0, 0, 0), 0.35);
        }
        let body = car.color;
        Sprite::at(rows, x, top).flip(!right).draw(c, |ch| {
            Some(match ch {
                b'b' => lt.pal.lit(body),
                b'B' => lt.pal.lit(scale(body, 0.72)),
                b'c' => lt.pal.lit((232, 228, 214)),
                b'w' => mix(lt.pal.lit((66, 88, 110)), (255, 222, 160), 0.22 * lamps),
                b'k' => lt.pal.lit((40, 38, 36)),
                b't' => lt.pal.lit((176, 178, 184)),
                b'h' => lt.pal.lit((232, 232, 236)),
                b's' => lt.pal.lit((226, 180, 148)),
                b'j' => lt.pal.lit((212, 96, 66)),
                b'p' => lt.pal.lit((52, 62, 92)),
                b'y' => mix(lt.pal.lit((236, 220, 150)), (255, 240, 180), lamps),
                b'l' => mix(lt.pal.lit((236, 232, 210)), (255, 246, 214), lamps),
                b'r' => if car.braking { (255, 62, 48) } else { mix(lt.pal.lit((150, 40, 38)), (214, 40, 36), lamps) },
                _ => return None,
            })
        });
        for &wx in wheels {
            let cx = if right { x + wx } else { x + wide - 1 - wx };
            let cy = ground - size + 1;
            for dy in -size..=size {
                for dx in -size..=size {
                    if dx * dx + dy * dy <= size * size + 1 && cy + dy <= ground {
                        c.set(cx + dx, cy + dy, lt.pal.lit((30, 30, 34)));
                    }
                }
            }
            // The hub, and a spoke that turns with the road.
            c.set(cx, cy, lt.pal.lit((168, 170, 176)));
            if size > 1 {
                let turn = ((car.x / 2.0).floor() as i32).rem_euclid(4) as usize;
                let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][turn];
                c.set(cx + dx, cy + dy, lt.pal.lit((112, 114, 122)));
            }
        }
        let (front, rear) = if right { (x + wide - 1, x) } else { (x, x + wide - 1) };
        let ahead = if right { 1 } else { -1 };
        let ly = ground - size - 1;
        if lamps > 0.05 {
            // A beam that widens and fades along the road.
            for i in 1..30 {
                let open = 0.6 + i as f64 * 0.13;
                let k = lamps * 0.34 * (1.0 - i as f64 / 30.0).powf(1.4);
                for dy in -(open as i32)..=(open * 1.4) as i32 {
                    if ly + dy <= ground + 1 {
                        c.glow(front + ahead * i, ly + dy, (255, 232, 176), k * (1.0 - dy.abs() as f64 / (open * 1.4 + 1.0)));
                    }
                }
            }
        }
        if car.braking || lamps > 0.3 {
            light_spot(c, rear as f64, ly as f64, 5.0, (255, 50, 40), if car.braking { 0.34 } else { 0.13 });
        }
        // A wet road shows the lights again below.
        if self.rain > 0.3 {
            for i in 1..5 {
                let k = self.rain * 0.4 * (1.0 - i as f64 / 5.0);
                c.glow(rear, ground + 1 + i, (255, 60, 50), k * if car.braking { 1.0 } else { lamps * 0.6 });
                c.glow(front, ground + 1 + i, (255, 235, 190), k * lamps);
            }
            // Spray behind the wheels.
            if car.v > 14.0 {
                for i in 0..5 {
                    let n = hash(i, (self.time * 24.0) as i32, 95);
                    c.blend(rear - ahead * (1 + (n * 6.0) as i32), ground - (hash(i, (self.time * 24.0) as i32, 96) * 2.5) as i32, (190, 204, 220), 0.32);
                }
            }
        }
    }

    fn paint_rain(&self, c: &mut Canvas, r: Rows) {
        let slant = (14.0 + self.v * 0.8) / 95.0;
        for d in &self.drops {
            for i in 0..4 {
                c.put(d.0 + i as f64 * slant, d.1 - i as f64, (176, 194, 216), 0.36 - 0.07 * i as f64);
            }
        }
        if self.rain > 0.2 {
            let tick = (self.time * 11.0) as i32;
            for x in 0..c.w as i32 {
                if hash(x + self.view, tick, 97) > 1.0 - 0.10 * self.rain {
                    let y = r.walk + (hash(x + self.view, tick, 98) * (r.h - r.walk) as f64) as i32;
                    c.blend(x, y, (200, 214, 230), 0.34);
                }
            }
        }
    }
}

/// A round pool of light.
fn light_spot(c: &mut Canvas, x: f64, y: f64, reach: f64, col: Rgb, power: f64) {
    let n = reach.ceil() as i32;
    let (px, py) = (x.round() as i32, y.round() as i32);
    for dy in -n..=n {
        for dx in -n..=n {
            let d = ((dx * dx + dy * dy) as f64).sqrt() / reach;
            if d < 1.0 {
                c.glow(px + dx, py + dy, col, power * (1.0 - d).powi(2));
            }
        }
    }
}

// ── Building the city ───────────────────────────────────────────────

/// Harbor lots all have this width, which is how the sea knows to show.
const HARBOR_W: usize = 47;
const WARM: Rgb = (255, 214, 142);
const COOL: Rgb = (190, 224, 255);

struct Site {
    art: Layer,
    lights: Vec<Shine>,
    base: i32,
}

impl Site {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.art.set(xx, yy, c);
            }
        }
    }

    fn glow(&mut self, x: i32, y: i32, color: Rgb, reach: f64, kind: Glow) {
        self.lights.push(Shine { x, y, color, reach, kind });
    }

    /// A wall of windows, some with someone home.
    fn windows(&mut self, x: i32, y: i32, w: i32, h: i32, step: (i32, i32), size: (i32, i32), lit: f64, col: Rgb, rng: &mut impl RngExt) {
        let mut yy = y;
        while yy + size.1 <= y + h {
            let mut xx = x;
            while xx + size.0 <= x + w {
                let on = rng.random_bool(lit);
                for dy in 0..size.1 {
                    for dx in 0..size.0 {
                        self.art.set(xx + dx, yy + dy, if dy == 0 { (112, 140, 166) } else { (88, 114, 142) });
                        if on {
                            self.glow(xx + dx, yy + dy, col, 0.0, Glow::Window);
                        }
                    }
                }
                xx += step.0;
            }
            yy += step.1;
        }
    }

    fn tree(&mut self, x: i32, size: f64, rng: &mut impl RngExt) {
        let base = self.base;
        let trunk = (4.0 * size) as i32;
        self.rect(x, base - trunk, 1 + i32::from(size > 1.1), trunk, (92, 66, 46));
        let green = [(74, 124, 66), (92, 140, 62), (60, 112, 72)][rng.random_range(0..3)];
        for (dx, dy, r) in [(-2.2, 1.0, 2.6), (2.4, 1.2, 2.5), (0.0, 3.0, 3.4), (-1.2, 5.6, 2.5), (1.5, 5.4, 2.4)] {
            let (cx, cy, r) = (x as f64 + dx * size, base as f64 - trunk as f64 - dy * size, r * size);
            for yy in (cy - r) as i32..=(cy + r) as i32 {
                for xx in (cx - r) as i32..=(cx + r) as i32 {
                    let (ex, ey) = (xx as f64 - cx, yy as f64 - cy);
                    if ex * ex + ey * ey <= r * r {
                        let up = 1.0 - 0.30 * (ey / r) - 0.12 * (ex / r) + 0.10 * hash(xx, yy, 94);
                        self.art.set(xx, yy, scale(green, up * 0.95));
                    }
                }
            }
        }
    }

    fn lamp_post(&mut self, x: i32) {
        let top = self.base - 15;
        self.rect(x, top, 1, 15 + 3, (62, 66, 74));
        self.rect(x, top, 4, 1, (62, 66, 74));
        self.art.set(x + 3, top + 1, (236, 230, 206));
        self.glow(x + 3, top + 1, (255, 226, 160), 13.0, Glow::Lamp);
    }
}

fn build_lot(d: District, r: Rows, rng: &mut impl RngExt) -> Lot {
    let sky = r.walk as f64;
    let wide = match d {
        Downtown => rng.random_range(20..34),
        Neon => rng.random_range(17..26),
        Harbor => HARBOR_W as i32,
        Suburbs => rng.random_range(34..44),
        Park => rng.random_range(28..46),
    };
    let mut s = Site { art: Layer::new(wide as usize, r.road.max(1) as usize), lights: Vec::new(), base: r.walk };
    match d {
        Downtown => office(&mut s, wide, sky, rng),
        Neon => neon_shop(&mut s, wide, sky, rng),
        Harbor => harbor(&mut s, wide, sky, rng),
        Suburbs => house(&mut s, wide, rng),
        Park => park(&mut s, wide, rng),
    }
    Lot { x: 0, art: s.art, lights: s.lights }
}

fn office(s: &mut Site, w: i32, sky: f64, rng: &mut impl RngExt) {
    const WALL: &[Rgb] = &[(126, 118, 116), (98, 110, 130), (150, 122, 100), (112, 124, 122), (136, 92, 80), (160, 152, 140)];
    let wall = WALL[rng.random_range(0..WALL.len())];
    let high = (sky * rng.random_range(0.52..0.90)) as i32;
    let (base, top) = (s.base, s.base - high);
    s.rect(0, top, w - 1, high, wall);
    s.rect(0, top, 1, high, scale(wall, 1.18));
    s.rect(w - 2, top, 1, high, scale(wall, 0.76));
    s.rect(0, top - 1, w - 1, 2, scale(wall, 1.25));
    // Something on the roof.
    match rng.random_range(0..3) {
        0 => {
            let x = w / 2;
            s.rect(x, top - 9, 1, 8, (92, 94, 102));
            s.glow(x, top - 9, (255, 70, 60), 4.0, Glow::Neon);
        }
        1 => {
            s.rect(w / 3, top - 6, 6, 4, (128, 92, 66));
            s.rect(w / 3 + 1, top - 7, 4, 1, (96, 70, 54));
            s.rect(w / 3, top - 2, 1, 1, (70, 60, 56));
            s.rect(w / 3 + 5, top - 2, 1, 1, (70, 60, 56));
        }
        _ => s.rect(w / 2, top - 4, w / 4, 3, scale(wall, 0.82)),
    }
    let col = if rng.random_bool(0.5) { WARM } else { COOL };
    let step = if rng.random_bool(0.5) { (4, 5) } else { (5, 4) };
    s.windows(3, top + 4, w - 6, high - 15, step, (2, 2), 0.55, col, rng);
    // A shop on the ground floor.
    let trim = [(196, 66, 60), (62, 126, 98), (66, 96, 158), (206, 148, 62)][rng.random_range(0..4)];
    s.rect(1, base - 9, w - 3, 9, scale(wall, 0.62));
    s.rect(2, base - 7, w - 9, 6, (120, 150, 172));
    for x in 2..w - 7 {
        for y in base - 6..base - 1 {
            s.glow(x, y, mix(WARM, (255, 240, 210), 0.3), 0.0, Glow::Window);
        }
    }
    s.rect(w - 6, base - 7, 3, 7, (74, 58, 50));
    for x in 1..w - 2 {
        s.rect(x, base - 9, 1, 2, if x / 2 % 2 == 0 { trim } else { (232, 226, 214) });
    }
    s.glow(w / 2, base - 3, WARM, 9.0, Glow::Lamp);
    if w > 24 {
        s.lamp_post(w - 2);
    }
}

fn neon_shop(s: &mut Site, w: i32, sky: f64, rng: &mut impl RngExt) {
    const NEON: &[Rgb] = &[(255, 72, 150), (74, 220, 255), (255, 170, 60), (150, 110, 255), (96, 255, 170), (255, 84, 74)];
    let wall = [(84, 74, 96), (72, 82, 104), (98, 76, 84), (68, 72, 84)][rng.random_range(0..4)];
    let high = (sky * rng.random_range(0.34..0.68)) as i32;
    let (base, top) = (s.base, s.base - high);
    let a = NEON[rng.random_range(0..NEON.len())];
    let b = NEON[rng.random_range(0..NEON.len())];
    s.rect(0, top, w, high, wall);
    s.rect(0, top, w, 1, scale(wall, 1.4));
    s.rect(w - 1, top, 1, high, scale(wall, 0.7));
    s.windows(3, top + 4, w - 10, high - 18, (5, 5), (3, 2), 0.5, mix(a, WARM, 0.5), rng);
    // Air conditioners and pipes.
    s.rect(1, top + 2, 1, high - 12, scale(wall, 0.65));
    // A tall sign with made-up letters down the side.
    let tall = (high - 13).clamp(6, 26);
    let x = w - 6;
    s.rect(x, base - 12 - tall, 5, tall, (24, 20, 32));
    for y in 0..tall {
        for dx in 0..5 {
            let rim = dx == 0 || dx == 4 || y == 0 || y == tall - 1;
            let letter = (1..4).contains(&dx) && y % 5 != 0 && rng.random_bool(0.58);
            if rim || letter {
                let mid = y % 6 == 3 && dx == 2;
                s.glow(x + dx, base - 12 - tall + y, if rim { a } else { b }, if mid { 9.0 } else { 0.0 }, Glow::Neon);
            }
        }
    }
    // The shop front under a glowing board.
    s.rect(1, base - 10, w - 2, 3, (30, 24, 38));
    for dx in 2..w - 3 {
        if dx % 4 != 0 && rng.random_bool(0.75) {
            s.glow(dx, base - 9, b, if dx % 7 == 3 { 6.0 } else { 0.0 }, Glow::Neon);
        }
    }
    s.rect(1, base - 7, w - 2, 7, (52, 44, 56));
    for x in 2..w - 6 {
        for y in base - 6..base - 1 {
            s.art.set(x, y, (126, 116, 122));
            s.glow(x, y, mix(a, (255, 236, 206), 0.62), 0.0, Glow::Window);
        }
    }
    // Paper lanterns.
    if rng.random_bool(0.5) {
        for i in 0..w / 6 {
            let x = 3 + i * 6;
            s.rect(x, base - 7, 2, 2, (214, 62, 48));
            s.glow(x, base - 7, (255, 110, 66), 4.0, Glow::Lamp);
            s.glow(x + 1, base - 6, (255, 140, 80), 0.0, Glow::Lamp);
        }
    }
}

fn harbor(s: &mut Site, w: i32, sky: f64, rng: &mut impl RngExt) {
    let base = s.base;
    // A railing along the water.
    for x in 0..w {
        s.art.set(x, base - 4, (188, 192, 198));
        s.art.set(x, base - 1, (150, 146, 140));
        if x % 5 == 0 {
            s.rect(x, base - 4, 1, 4, (150, 156, 164));
        }
    }
    match rng.random_range(0..4) {
        0 => {
            // A crane unloading containers.
            let (c, high) = ((222, 120, 48), (sky * 0.62) as i32);
            let x = 13;
            s.rect(x, base - high, 2, high, c);
            s.rect(x + 7, base - high, 2, high, scale(c, 0.8));
            for y in (0..high).step_by(6) {
                for i in 0..7 {
                    s.art.set(x + 1 + i, base - high + (y + i).min(high - 1), scale(c, 0.88));
                }
            }
            s.rect(2, base - high, 38, 2, c);
            s.rect(x + 2, base - high - 4, 5, 4, (232, 226, 214));
            s.rect(34, base - high + 2, 1, high / 3, (70, 72, 80));
            s.rect(30, base - high + 2 + high / 3, 10, 5, (62, 122, 168));
            s.glow(2, base - high, (255, 80, 60), 5.0, Glow::Neon);
            s.glow(x + 4, base - high - 3, WARM, 5.0, Glow::Lamp);
        }
        1 => {
            // A ship behind the railing.
            let hull = [(168, 58, 52), (54, 92, 140), (60, 66, 78)][rng.random_range(0..3)];
            for y in 0..8 {
                s.rect(2 + y / 2, base - 13 + y, w - 5 - y, 1, if y > 5 { (150, 66, 56) } else { hull });
            }
            s.rect(8, base - 21, 11, 8, (232, 230, 224));
            s.rect(12, base - 26, 4, 5, (206, 96, 60));
            s.rect(12, base - 27, 4, 1, (48, 48, 54));
            for x in 0..4 {
                s.art.set(9 + x * 2, base - 19, (80, 104, 130));
                s.glow(9 + x * 2, base - 19, WARM, 0.0, Glow::Window);
            }
            for i in 0..3 {
                s.rect(23 + i * 6, base - 17, 5, 4, [(206, 148, 60), (70, 140, 108), (86, 112, 176)][i as usize]);
            }
            s.glow(14, base - 16, WARM, 8.0, Glow::Lamp);
        }
        2 => {
            // A warehouse.
            let c = [(142, 82, 66), (110, 122, 128)][rng.random_range(0..2)];
            s.rect(4, base - 17, w - 8, 17, c);
            for x in 4..w - 4 {
                let up = 4 - (x - w / 2).abs() * 5 / (w / 2);
                s.rect(x, base - 17 - up.max(0) - 1, 1, up.max(0) + 2, scale(c, 0.72));
                if x % 3 == 0 {
                    s.rect(x, base - 16, 1, 16, scale(c, 0.90));
                }
            }
            s.rect(9, base - 10, 11, 10, (74, 78, 86));
            s.rect(27, base - 10, 11, 10, (74, 78, 86));
            s.glow(23, base - 13, WARM, 11.0, Glow::Lamp);
        }
        _ => {
            // Open water with a sailing boat, and a lamp.
            s.rect(17, base - 7, 13, 2, (238, 236, 228));
            s.rect(18, base - 5, 11, 1, (172, 70, 62));
            s.rect(23, base - 21, 1, 14, (112, 86, 62));
            for y in 0..11 {
                s.rect(24, base - 20 + y, 1 + y * 6 / 11, 1, (244, 240, 230));
                s.rect(22 - y * 4 / 11, base - 18 + y.min(9), 1 + y * 4 / 11, 1, (214, 222, 230));
            }
        }
    }
    s.lamp_post(w - 5);
}

fn house(s: &mut Site, w: i32, rng: &mut impl RngExt) {
    const WALL: &[Rgb] = &[(228, 214, 186), (176, 198, 206), (216, 178, 160), (194, 204, 170), (232, 230, 224)];
    const ROOF: &[Rgb] = &[(146, 72, 60), (88, 92, 108), (110, 82, 66)];
    let wall = WALL[rng.random_range(0..WALL.len())];
    let roof = ROOF[rng.random_range(0..ROOF.len())];
    let base = s.base;
    // Lawn and hedge.
    s.rect(0, base - 2, w, 2, (96, 146, 74));
    let (x, wide) = (4, 21);
    let floors = if rng.random_bool(0.5) { 2 } else { 1 };
    let high = 3 + floors * 7;
    s.rect(x, base - high, wide, high, wall);
    s.rect(x + wide - 1, base - high, 1, high, scale(wall, 0.80));
    // A pitched roof with a chimney.
    s.rect(x + wide - 6, base - high - 9, 2, 6, (142, 92, 78));
    for i in 0..8 {
        let inset = i * 5 / 4;
        s.rect(x - 1 + inset, base - high - 1 - i, wide + 2 - inset * 2, 1, scale(roof, if i % 2 == 0 { 1.0 } else { 0.90 }));
    }
    s.rect(x + 9, base - 7, 3, 7, (112, 66, 52));
    s.art.set(x + 11, base - 4, (232, 206, 120));
    s.glow(x + 13, base - 7, WARM, 6.0, Glow::Lamp);
    for f in 0..floors {
        let y = base - 7 - f * 7;
        s.windows(x + 3, y, 4, 3, (9, 9), (4, 3), 0.75, WARM, rng);
        s.windows(x + 14, y, 4, 3, (9, 9), (4, 3), 0.75, WARM, rng);
        if f == 1 {
            s.windows(x + 9, y, 3, 3, (9, 9), (3, 3), 0.5, WARM, rng);
        }
    }
    for i in 0..3 {
        s.art.set(x + 3 + i, base - 3, [(224, 90, 110), (240, 200, 90), (200, 120, 210)][i as usize]);
    }
    // A tree and a picket fence fill the rest of the plot.
    s.tree(w - 7, rng.random_range(1.0..1.5), rng);
    for fx in x + wide + 1..w {
        s.art.set(fx, base - 3, (232, 230, 222));
        if fx % 2 == 0 {
            s.rect(fx, base - 4, 1, 4, (232, 230, 222));
        }
    }
    if rng.random_bool(0.4) {
        s.lamp_post(1);
    }
}

fn park(s: &mut Site, w: i32, rng: &mut impl RngExt) {
    let base = s.base;
    for x in 0..w {
        let up = 3 + (vnoise1(x as f64 * 0.2, 99) * 2.0) as i32;
        for y in base - up..base {
            s.art.set(x, y, scale((92, 146, 76), 0.88 + 0.2 * hash(x, y, 100)));
        }
    }
    let mut x = rng.random_range(5..9);
    while x < w - 5 {
        s.tree(x, rng.random_range(1.1..2.3), rng);
        x += rng.random_range(8..17);
    }
    // A bench under a lamp.
    let b = w / 2;
    s.rect(b, base - 3, 7, 1, (142, 96, 62));
    s.rect(b, base - 5, 7, 1, (142, 96, 62));
    s.rect(b + 1, base - 2, 1, 2, (66, 68, 74));
    s.rect(b + 5, base - 2, 1, 2, (66, 68, 74));
    s.lamp_post(b - 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_never_jams_or_overlaps() {
        let mut m = StreetParallaxMode::new(1.0, ColorProvider::natural(1.0));
        m.set_param("traffic", 10.0);
        let (mut still, mut longest, mut closest) = (0.0f64, 0.0f64, f64::MAX);
        let mut seen = Vec::new();
        for _ in 0..50 * 60 * 20 {
            m.update(0.02, 145, 40, 0.0);
            still = if m.v < 1.0 { still + 0.02 } else { 0.0 };
            longest = longest.max(still);
            for (i, a) in m.cars.iter().enumerate() {
                for b in m.cars[..i].iter().filter(|b| b.lane == a.lane) {
                    closest = closest.min(if a.x < b.x { b.x - a.x - a.kind.len() } else { a.x - b.x - b.kind.len() });
                }
            }
            let d = ROUTE[m.district];
            if !seen.contains(&d) {
                seen.push(d);
            }
        }
        assert!(longest < 12.0, "stood still for {longest:.0} s");
        assert!(closest > 0.0, "two cars overlap by {closest:.1}");
        assert!(m.x > 20_000.0, "only got {:.0} pixels in 20 minutes", m.x);
        assert_eq!(seen.len(), ROUTE.len());
        println!("longest stop {longest:.1} s, closest {closest:.1}, distance {:.0}", m.x);
    }
}
