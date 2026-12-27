// ===== src/modes/aurora_city.rs =====
//
// A quiet city on another world: planets and moons hang in a deep space
// sky, slow curtains of aurora light drift under them, and water in front
// mirrors it all.
//
// The sky and the buildings are painted once into layers. Each frame adds
// what moves: the moons on their orbits, the aurora, windows that change
// every minute or so, and a little traffic. The water is the finished
// picture above it, flipped and rippled.
//
// TRAFFIC
// Cars keep to two lanes. When one passes a free landing spot (a deck
// around the planet-shaped restaurant, or a rooftop pad) it may pull in:
// Cruise -> Fly to the spot -> Parked -> Fly back to its lane -> Cruise.
//
// Settings: aurora strength, traffic, and shooting stars.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{add, blank, hash, mix, scale, smoothstep, vnoise1, vnoise2, Canvas, Layer, Rgb};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const CAR: &[&str] = &["..www..", "bbbwwbb", "tbbbbbh", ".uuuuu."];
const CAR_COLOURS: [Rgb; 6] = [(240, 96, 104), (250, 196, 84), (110, 214, 240), (206, 140, 250), (236, 240, 250), (120, 226, 160)];
/// Pixel letters for the restaurant's sign.
const SIGN: &[&str] = &["###.###.###", "#...#.#..#.", "##..###..#.", "#...#.#..#.", "###.#.#..#."];
/// Seconds to fly between a lane and a landing spot.
const FLY: f64 = 3.6;

// ── Layout ──────────────────────────────────────────────────────────

/// Where everything stands, in pixels.
#[derive(Clone, Copy)]
struct Place {
    w: i32,
    h: i32,
    /// Size of one sprite letter.
    k: i32,
    /// Where the water starts.
    shore: i32,
    /// The big ringed planet: centre and radius.
    planet: (f64, f64, f64),
    /// The restaurant: centre and radius of its globe.
    cafe: (f64, f64, f64),
    /// The tower with the rooftop pad: left, right and roof.
    pad: (i32, i32, i32),
    lanes: [f64; 2],
}

impl Place {
    fn new(w: i32, h: i32) -> Self {
        let (wf, hf) = (w as f64, h as f64);
        let k = (wf / 145.0).min(hf / 80.0).round().max(1.0) as i32;
        let pad_half = (6 * k).min(w / 7);
        let pad_x = (wf * 0.79) as i32;
        Place {
            w,
            h,
            k,
            shore: (hf * 0.81) as i32,
            planet: (wf * 0.70, hf * 0.21, (wf * 0.11).min(hf * 0.16).max(1.5)),
            cafe: (wf * 0.29, hf * 0.40, (wf * 0.11).min(hf * 0.085).max(1.5)),
            pad: (pad_x - pad_half, pad_x + pad_half, (hf * 0.50) as i32),
            lanes: [hf * 0.56, hf * 0.65],
        }
    }

    /// Landing spots (bottom centre of a parked car): two on the
    /// restaurant's deck, one on the roof.
    fn spots(&self) -> [(f64, f64); 3] {
        let (cx, cy, r) = self.cafe;
        let deck = cy + r * 0.30 + 1.0;
        [(cx - r * 1.62, deck), (cx + r * 1.62, deck), ((self.pad.0 + self.pad.1) as f64 / 2.0, self.pad.2 as f64)]
    }
}

struct Window {
    x: i32,
    y: i32,
    col: Rgb,
    seed: i32,
}

struct Scene {
    place: Place,
    sky: Layer,
    town: Layer,
    windows: Vec<Window>,
    /// Stars that twinkle.
    stars: Vec<(i32, i32)>,
}

impl Scene {
    fn new(w: i32, h: i32) -> Self {
        let place = Place::new(w, h);
        let mut c = Canvas { w: w as usize, h: h as usize, pix: vec![(0, 0, 0); (w * h) as usize] };
        let stars = paint_space(&mut c, &place);
        let sky = Layer { w: c.w, h: c.h, solid: vec![true; c.pix.len()], pix: c.pix };
        let mut town = Layer::new(w as usize, h as usize);
        let windows = build_town(&mut town, &place);
        Scene { place, sky, town, windows, stars }
    }
}

/// Deep space, a band of galaxy dust, stars and two planets.
fn paint_space(c: &mut Canvas, p: &Place) -> Vec<(i32, i32)> {
    let (w, h) = (p.w as f64, p.h as f64);
    let mut twinkle = Vec::new();
    for y in 0..p.h {
        let f = (y as f64 / p.shore as f64).min(1.0);
        for x in 0..p.w {
            let mut col = if f < 0.6 { mix((5, 5, 20), (14, 14, 46), f / 0.6) } else { mix((14, 14, 46), (38, 40, 88), (f - 0.6) / 0.4) };
            // The galaxy runs from the lower left to the upper right.
            let off = (y as f64 - h * (0.52 - 0.5 * x as f64 / w)) / (h * 0.15);
            let s = 26.0 * p.k as f64;
            let dust = vnoise2(x as f64 / s, y as f64 * 2.0 / s, 11) * 0.65 + vnoise2(x as f64 * 3.0 / s, y as f64 * 5.0 / s, 12) * 0.35;
            let band = (-off * off).exp() * smoothstep(0.25, 0.85, dust);
            col = add(col, mix((96, 58, 150), (60, 92, 168), vnoise2(x as f64 / s, y as f64 / s, 13)), band * 0.62);
            let n = hash(x, y, 14);
            if n > 0.990 - 0.022 * band {
                let bright = hash(x, y, 15);
                col = mix(col, mix((180, 196, 255), (255, 236, 214), hash(x, y, 16)), 0.25 + 0.6 * bright * bright);
                if bright > 0.86 {
                    twinkle.push((x, y));
                }
            }
            c.set(x, y, col);
        }
    }

    // A small blue world, far away.
    let r = p.planet.2;
    ball(c, w * 0.09, h * 0.15, r * 0.42, |u, v| mix((64, 150, 196), (214, 236, 240), smoothstep(0.52, 0.66, vnoise2(u * 2.5 + 9.0, v * 5.0 + 4.0, 17))));

    // The ringed giant. The rings pass behind the top and in front below.
    let (px, py, r) = p.planet;
    let ring = |c: &mut Canvas, front: bool| {
        let (sin, cos) = (-0.32f64).sin_cos();
        let reach = (r * 2.2) as i32 + 1;
        for y in -reach..=reach {
            for x in -reach..=reach {
                let (rx, ry) = (x as f64 * cos + y as f64 * sin, -x as f64 * sin + y as f64 * cos);
                let d = rx.hypot(ry / 0.24) / r;
                if (ry > 0.0) != front || !(1.32..2.12).contains(&d) || (1.70..1.76).contains(&d) {
                    continue;
                }
                let tone = 0.62 + 0.38 * vnoise1(d * 11.0, 18);
                // The planet's shadow falls across the far side.
                let dark = if !front && rx > 0.0 && rx < r * 1.1 { 0.45 } else { 1.0 };
                let edge = smoothstep(1.32, 1.42, d) * smoothstep(2.12, 2.0, d);
                c.blend(px as i32 + x, py as i32 + y, scale((236, 206, 168), tone * dark), 0.88 * edge);
            }
        }
    };
    ring(c, false);
    ball(c, px, py, r, |u, v| {
        let band = vnoise1((v + 0.32 * u) * 5.5 + 0.35 * vnoise2(u * 3.0, v * 6.0, 19) + 20.0, 20);
        let base = mix((196, 104, 84), (246, 194, 134), band);
        // One storm, like Jupiter's.
        mix(base, (232, 96, 76), smoothstep(0.24, 0.14, (u - 0.18).hypot((v - 0.34) * 1.9)))
    });
    ring(c, true);
    twinkle.retain(|&(x, y)| (x as f64 - px).hypot(y as f64 - py) > r * 2.2);
    twinkle
}

/// A planet lit from the upper left; `skin` gives its colour from -1..1
/// coordinates.
fn ball(c: &mut Canvas, cx: f64, cy: f64, r: f64, skin: impl Fn(f64, f64) -> Rgb) {
    let ri = r.ceil() as i32 + 1;
    let (px, py) = (cx.round() as i32, cy.round() as i32);
    for y in -ri..=ri {
        for x in -ri..=ri {
            let (u, v) = (x as f64 / r, y as f64 / r);
            let d = u.hypot(v);
            let edge = ((1.0 - d) * r + 0.5).clamp(0.0, 1.0);
            if edge > 0.0 {
                let n = (1.0 - d * d).max(0.0).sqrt();
                let light = (-0.58 * u - 0.45 * v + 0.62 * n).clamp(0.0, 1.0);
                c.blend(px + x, py + y, scale(skin(u, v), 0.14 + 1.0 * light), edge);
            }
        }
    }
}

/// Two rows of far, hazy towers and one near row with windows.
fn build_town(town: &mut Layer, p: &Place) -> Vec<Window> {
    let k = p.k;
    let mut windows = Vec::new();
    for (row, tall, col) in [(0, 0.30, (44, 48, 98)), (1, 0.24, (30, 34, 76)), (2, 0.20, (17, 20, 48))] {
        let mut x = -(hash(row, 0, 30) * 6.0) as i32 * k;
        let mut n = 0;
        while x < p.w {
            n += 1;
            let h = |i: i32| hash(row * 1000 + n, i, 31);
            let wide = (6 + (h(0) * 8.0) as i32) * k;
            let mut top = p.shore - ((0.30 + 0.70 * h(1)) * tall * p.h as f64) as i32;
            // Keep the near row clear of the pad tower.
            if row == 2 && x + wide > p.pad.0 - k && x < p.pad.1 + k {
                top = top.max(p.pad.2 + 8 * k);
            }
            tower(town, p, (x, x + wide - 1, top), col, (h(2) * 5.0) as i32, row);
            if row > 0 {
                add_windows(&mut windows, p, (x, x + wide - 1, top), row * 1000 + n);
            }
            x += wide + if row == 2 && h(3) > 0.6 { 2 * k } else { 0 };
        }
    }

    // The tower with the landing pad.
    let (x0, x1, roof) = p.pad;
    tower(town, p, (x0 + 2 * k, x1 - 2 * k, roof + k), (24, 28, 62), 0, 2);
    windows.retain(|w| w.x < x0 + 2 * k || w.x > x1 - 2 * k || w.y < roof);
    add_windows(&mut windows, p, (x0 + 2 * k, x1 - 2 * k, roof + 3 * k), 5000);
    for x in x0..=x1 {
        for d in 0..2 * k {
            let inset = if d < k { 0 } else { k };
            if x >= x0 + inset && x <= x1 - inset {
                town.set(x, roof + d, if d < k { (128, 138, 176) } else { (72, 80, 120) });
            }
        }
    }

    paint_cafe(town, p);
    // A stone quay along the water.
    for x in 0..p.w {
        for y in p.shore - k..p.shore {
            town.set(x, y, (12, 14, 34));
        }
    }
    windows
}

fn tower(town: &mut Layer, p: &Place, (x0, x1, top): (i32, i32, i32), col: Rgb, roof: i32, row: i32) {
    let k = p.k;
    let half = (x1 - x0 + 1) as f64 / 2.0;
    let mid = (x0 + x1) as f64 / 2.0;
    let cap = half.min(7.0 * k as f64);
    for x in x0..=x1 {
        let u = (x as f64 - mid) / half;
        // Domes, slants, points and steps, so the skyline is not all boxes.
        let rise = match roof {
            1 => cap * (1.0 - u * u).max(0.0).sqrt(),
            2 => cap * (u + 1.0) / 2.0,
            3 => cap * 1.4 * (1.0 - u.abs()),
            4 if u.abs() < 0.5 => 3.0 * k as f64,
            _ => 0.0,
        };
        for y in top - rise as i32..p.shore {
            // Haze gathers near the ground; the left edge catches the light.
            let f = (y - top) as f64 / (p.shore - top).max(1) as f64;
            let mut c = mix(col, (58, 56, 112), f.max(0.0) * [0.55, 0.40, 0.15][row as usize]);
            if x < x0 + k {
                c = mix(c, (130, 150, 210), 0.22);
            }
            town.set(x, y, c);
        }
    }
    if matches!(roof, 0 | 4) && row != 1 && half > 4.0 * k as f64 {
        for y in top - 7 * k..top {
            for d in 0..k {
                town.set(mid as i32 + d, y, mix(col, (120, 130, 180), 0.25));
            }
        }
    }
}

fn add_windows(out: &mut Vec<Window>, p: &Place, (x0, x1, top): (i32, i32, i32), id: i32) {
    let k = p.k;
    let row = id / 1000;
    // Nearer buildings hide windows behind them.
    out.retain(|w| w.x < x0 || w.x > x1 || w.y < top || w.seed / 1_000_000 == row);
    let warm = hash(id, 0, 40);
    let col = if warm > 0.35 { (255, 206, 128) } else { (142, 214, 255) };
    let mut y = top + 2 * k;
    while y < p.shore - 3 * k {
        let mut x = x0 + 2 * k;
        while x <= x1 - 2 * k {
            let seed = row * 1_000_000 + (id % 1000) * 997 + (x * 31 + y * 17).rem_euclid(997);
            out.push(Window { x, y, col: scale(col, if row == 2 { 1.0 } else { 0.62 }), seed });
            x += 2 * k;
        }
        y += 3 * k;
    }
}

/// The planet-shaped restaurant on its stem, with a landing deck for rings.
fn paint_cafe(town: &mut Layer, p: &Place) {
    let (cx, cy, r) = p.cafe;
    let k = p.k as f64;
    // Stem, wider at the foot.
    for y in (cy + r * 0.8) as i32..p.shore {
        let f = (y as f64 - cy) / (p.shore as f64 - cy);
        let half = (0.9 + 2.6 * f.powi(3)) * k;
        for x in (cx - half).round() as i32..=(cx + half).round() as i32 {
            town.set(x, y, if (x as f64) < cx { (118, 128, 172) } else { (74, 82, 124) });
        }
    }
    let (rx, ry) = (r * 2.35, (r * 0.42).max(1.0));
    let deck = cy + r * 0.30;
    let on_deck = |x: f64, y: f64| ((x - cx) / rx).hypot((y - deck) / ry) <= 1.0;
    for y in (cy - r - 1.0) as i32..=(cy + r + ry + k) as i32 {
        for x in (cx - rx - 1.0) as i32..=(cx + rx + 1.0) as i32 {
            let (xf, yf) = (x as f64, y as f64);
            let (u, v) = ((xf - cx) / r, (yf - cy) / r);
            let globe = u.hypot(v) <= 1.0;
            if on_deck(xf, yf) && (yf > deck || !globe) {
                // The deck passes in front of the lower half of the globe.
                let rim = !on_deck(xf, yf + k);
                town.set(x, y, if rim { (92, 102, 148) } else { mix((186, 196, 226), (132, 142, 184), (xf - cx).abs() / rx) });
            } else if on_deck(xf, yf - k) && yf > deck {
                town.set(x, y, (58, 64, 104));
            } else if globe {
                let light = (0.72 - 0.42 * u - 0.38 * v).clamp(0.3, 1.15);
                let base = if (-0.28..0.12).contains(&v) {
                    // The dining room windows.
                    if (x / p.k).rem_euclid(3) == 0 { (150, 84, 70) } else { (255, 226, 150) }
                } else if vnoise1(v * 4.0 + 7.0, 45) > 0.5 {
                    (240, 126, 92)
                } else {
                    (206, 88, 104)
                };
                town.set(x, y, if base == (255, 226, 150) { base } else { scale(base, light) });
            }
        }
    }
}

// ── Traffic ─────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum State {
    Cruise,
    /// On the way to a spot, then away from it. The position runs along a
    /// smooth curve from `a` (speed `va`) to `b` (speed `vb`).
    Fly { a: (f64, f64), va: f64, b: (f64, f64), vb: f64, t: f64, landing: bool },
    /// Seconds parked, and how long it will stay.
    Parked(f64, f64),
}

struct Car {
    lane: usize,
    x: f64,
    y: f64,
    col: Rgb,
    spot: Option<usize>,
    /// Spots it has already passed up or visited on this trip.
    skip: [bool; 3],
    state: State,
}

/// Lane 0 goes right, lane 1 goes left.
fn heading(lane: usize) -> f64 {
    if lane == 0 { 1.0 } else { -1.0 }
}

struct Meteor {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
}

pub struct AuroraCityMode {
    speed: f64,
    // User settings (see `params`).
    glow: f64,
    traffic: f64,
    shooting: bool,

    scene: Option<Scene>,
    t: f64,
    cars: Vec<Car>,
    next_car: f64,
    meteor: Option<Meteor>,
    next_meteor: f64,
}

impl AuroraCityMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            glow: 1.0,
            traffic: 5.0,
            shooting: true,
            scene: None,
            t: rand::rng().random_range(0.0..500.0),
            cars: Vec::new(),
            next_car: 0.0,
            meteor: None,
            next_meteor: 6.0,
        }
    }

    fn drive(&mut self, p: &Place, dt: f64, rng: &mut ThreadRng) {
        let k = p.k as f64;
        let pace = [10.0 * k, 8.0 * k];
        let room = 12.0 * k;
        let spots = p.spots();

        self.next_car -= dt;
        if self.next_car <= 0.0 && self.cars.len() < self.traffic as usize {
            self.next_car = rng.random_range(1.5..5.0);
            let lane = rng.random_range(0..2);
            let x = if lane == 0 { -5.0 * k } else { p.w as f64 + 5.0 * k };
            if self.lane_free(lane, x, room, pace) {
                self.cars.push(new_car(lane, x, p, rng));
            }
        }

        for i in 0..self.cars.len() {
            let (lane, x) = (self.cars[i].lane, self.cars[i].x);
            let dir = heading(lane);
            let v = pace[lane] * dir;
            match self.cars[i].state {
                State::Cruise => {
                    // Something free coming up that it wants to visit?
                    for (s, spot) in spots.iter().enumerate() {
                        let ahead = (spot.0 - x) * dir;
                        if self.cars[i].skip[s] || !(8.0 * k..22.0 * k).contains(&ahead) || self.cars[i].spot.is_some() {
                            continue;
                        }
                        self.cars[i].skip[s] = true;
                        if self.cars.iter().all(|c| c.spot != Some(s)) && rng.random_bool(0.6) {
                            self.cars[i].spot = Some(s);
                            self.cars[i].state = State::Fly { a: (x, self.cars[i].y), va: v, b: *spot, vb: 0.0, t: 0.0, landing: true };
                        }
                    }
                    self.cars[i].x += v * dt;
                }
                State::Fly { a, va, b, vb, t, landing } => {
                    let t = t + dt;
                    let f = (t / FLY).min(1.0);
                    let (f2, f3) = (f * f, f * f * f);
                    let car = &mut self.cars[i];
                    car.x = (2.0 * f3 - 3.0 * f2 + 1.0) * a.0 + (f3 - 2.0 * f2 + f) * va * FLY + (3.0 * f2 - 2.0 * f3) * b.0 + (f3 - f2) * vb * FLY;
                    // It rises a little above the spot, then settles or lifts.
                    let hop = 4.0 * k * if landing { (f * PI).sin() * f } else { (f * PI).sin() * (1.0 - f) };
                    car.y = a.1 + (b.1 - a.1) * smoothstep(0.0, 1.0, if landing { f * 1.15 } else { (f - 0.13) * 1.15 }) - hop;
                    car.state = if f < 1.0 {
                        State::Fly { a, va, b, vb, t, landing }
                    } else if landing {
                        State::Parked(0.0, rng.random_range(9.0..24.0))
                    } else {
                        car.spot = None;
                        State::Cruise
                    };
                }
                State::Parked(t, stay) => {
                    self.cars[i].state = State::Parked(t + dt, stay);
                    if t > stay {
                        // Leave only when there is a gap to join.
                        let to = x + dir * 26.0 * k;
                        if self.lane_free(lane, to - v * FLY, room, pace) {
                            self.cars[i].state = State::Fly { a: (x, self.cars[i].y), va: 0.0, b: (to, p.lanes[lane]), vb: v, t: 0.0, landing: false };
                        }
                    }
                }
            }
        }
        let far = p.w as f64 + 8.0 * k;
        self.cars.retain(|c| c.x > -8.0 * k && c.x < far);
    }

    /// Would a car at `x` keep its distance from everyone in the lane?
    fn lane_free(&self, lane: usize, x: f64, room: f64, pace: [f64; 2]) -> bool {
        self.cars.iter().filter(|c| c.lane == lane).all(|c| match c.state {
            State::Cruise => (c.x - x).abs() > room,
            // Where it would be now if it had been in the lane all along.
            State::Fly { b, t, landing: false, .. } => (b.0 - heading(lane) * pace[lane] * (FLY - t) - x).abs() > room,
            _ => true,
        })
    }
}

fn new_car(lane: usize, x: f64, p: &Place, rng: &mut ThreadRng) -> Car {
    Car { lane, x, y: p.lanes[lane], col: CAR_COLOURS[rng.random_range(0..CAR_COLOURS.len())], spot: None, skip: [false; 3], state: State::Cruise }
}

impl Mode for AuroraCityMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        let (w, h) = (width as i32, height as i32 * 2);
        if w < 4 || h < 8 {
            self.scene = None;
            return;
        }
        let mut rng = rand::rng();
        if self.scene.as_ref().is_none_or(|s| s.place.w != w || s.place.h != h) {
            let scene = Scene::new(w, h);
            self.cars.clear();
            self.meteor = None;
            // Start with someone already at the restaurant.
            if self.traffic >= 1.0 {
                let spot = scene.place.spots()[1];
                let mut car = new_car(0, spot.0, &scene.place, &mut rng);
                car.y = spot.1;
                car.spot = Some(1);
                car.skip = [true, true, false];
                car.state = State::Parked(3.0, 12.0);
                self.cars.push(car);
            }
            self.scene = Some(scene);
        }
        let dt = (dt * self.speed).min(0.1);
        self.t += dt;
        let Some(p) = self.scene.as_ref().map(|s| s.place) else { return };
        self.drive(&p, dt, &mut rng);

        if let Some(m) = &mut self.meteor {
            m.x += m.vx * dt;
            m.y += m.vy * dt;
            m.life -= dt;
            if m.life <= 0.0 {
                self.meteor = None;
            }
        } else if self.shooting {
            self.next_meteor -= dt;
            if self.next_meteor <= 0.0 {
                self.next_meteor = rng.random_range(12.0..28.0);
                let dir = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
                let v = h as f64 * rng.random_range(0.45..0.7);
                self.meteor = Some(Meteor { x: w as f64 * rng.random_range(0.2..0.8), y: h as f64 * 0.02, vx: v * dir, vy: v * 0.36, life: 0.9 });
            }
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let scene = match &self.scene {
            Some(s) if s.place.w == width as i32 && s.place.h == height as i32 * 2 => s,
            _ => return blank(width as usize, height as usize),
        };
        let p = &scene.place;
        let mut c = Canvas::from_layer(&scene.sky);
        for &(x, y) in &scene.stars {
            let a = 0.5 + 0.5 * (self.t * (0.5 + hash(x, y, 50)) + hash(x, y, 51) * TAU).sin();
            c.blend(x, y, (236, 240, 255), 0.7 * a);
        }
        self.paint_moons(&mut c, p);
        if let Some(m) = &self.meteor {
            let fade = (m.life / 0.35).min(1.0);
            for i in 0..14 * p.k {
                let f = i as f64 / (14 * p.k) as f64;
                let v = m.vx.hypot(m.vy);
                c.put(m.x - m.vx / v * i as f64, m.y - m.vy / v * i as f64, (236, 244, 255), fade * (1.0 - f).powi(2));
            }
        }
        self.paint_aurora(&mut c, p);
        c.stamp(&scene.town);
        self.paint_lights(&mut c, scene);
        for car in &self.cars {
            self.paint_car(&mut c, car, p);
        }
        self.paint_water(&mut c, p);
        c.to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::slider("glow", "Aurora strength", 0.0, 1.5, 0.1, self.glow),
            Param::slider("traffic", "Flying cars", 0.0, 10.0, 1.0, self.traffic),
            Param::toggle("shooting", "Shooting stars", self.shooting),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "glow" => self.glow = value.clamp(0.0, 1.5),
            "traffic" => {
                self.traffic = value.clamp(0.0, 10.0).round();
                self.cars.truncate(self.traffic as usize);
            }
            "shooting" => self.shooting = value >= 0.5,
            _ => {}
        }
    }
}

// ── Drawing ─────────────────────────────────────────────────────────

impl AuroraCityMode {
    /// Moons circling the ringed planet, passing behind it and in front.
    fn paint_moons(&self, c: &mut Canvas, p: &Place) {
        let (px, py, r) = p.planet;
        let moons: [(f64, f64, f64, f64, Rgb); 3] =
            [(2.75, 0.070, 0.0, 0.20, (206, 210, 224)), (3.5, 0.045, 2.4, 0.28, (150, 196, 190)), (2.4, 0.105, 4.2, 0.13, (232, 190, 150))];
        for (n, (far, pace, start, size, col)) in moons.into_iter().enumerate() {
            let a = self.t * pace + start;
            let (dx, dy) = (a.cos() * far * r, a.sin() * far * r * 0.24);
            // The same tilt as the rings.
            let (sin, cos) = (-0.32f64).sin_cos();
            let (x, y) = (px + dx * cos - dy * sin, py + dx * sin + dy * cos);
            let hidden = a.sin() < 0.0 && (x - px).hypot(y - py) < r * 1.1;
            if !hidden {
                ball(c, x, y, (size * r).max(1.2), |u, v| if vnoise2(u * 2.0 + 5.0, v * 2.0 + 5.0, 52 + n as u32) > 0.62 { scale(col, 0.72) } else { col });
            }
        }
    }

    /// Two slow curtains: bright along the foot, fading upward in rays.
    fn paint_aurora(&self, c: &mut Canvas, p: &Place) {
        if self.glow <= 0.0 {
            return;
        }
        let (w, h, t) = (p.w as f64, p.h as f64, self.t);
        let curtains: [(f64, f64, u32, [Rgb; 3]); 2] =
            [(0.43, 0.30, 60, [(70, 90, 220), (90, 70, 210), (150, 60, 190)]), (0.52, 0.34, 70, [(70, 240, 150), (50, 190, 190), (130, 80, 220)])];
        for (n, (foot, tall, seed, cols)) in curtains.into_iter().enumerate() {
            let way = if n == 0 { 1.0 } else { -1.0 };
            for x in 0..p.w {
                let u = x as f64 / w;
                let base = h * (foot + 0.055 * (u * 5.2 + t * 0.06 * way + n as f64 * 2.0).sin() + 0.030 * (u * 12.0 - t * 0.10 * way).sin());
                // Folds are wide and slow; rays are the fine stripes in them.
                let fold = vnoise1(u * 5.0 + t * 0.035 * way + 50.0, seed);
                let ray = vnoise1(x as f64 / (2.6 * p.k as f64) + t * 0.22 * way + 500.0, seed + 1);
                let power = smoothstep(0.22, 0.75, fold) * (0.45 + 0.55 * ray) * self.glow;
                if power < 0.02 {
                    continue;
                }
                let long = h * tall * (0.55 + 0.45 * ray) * (0.6 + 0.4 * fold);
                for y in ((base - long).max(0.0) as i32)..=(base + 2.0 * p.k as f64) as i32 {
                    let up = (base - y as f64) / long;
                    let a = if up < 0.0 { 1.0 + up * long / (2.5 * p.k as f64) } else { (1.0 - up).max(0.0).powf(1.5) };
                    let col = if up < 0.45 { mix(cols[0], cols[1], up / 0.45) } else { mix(cols[1], cols[2], (up - 0.45) / 0.55) };
                    c.glow(x, y, col, (a * power * 0.62).clamp(0.0, 0.9));
                }
            }
        }
    }

    /// Windows, the restaurant's sign and the landing lights.
    fn paint_lights(&self, c: &mut Canvas, scene: &Scene) {
        let p = &scene.place;
        let k = p.k;
        for w in &scene.windows {
            // Each window makes up its mind again about once a minute, and
            // fades rather than flicks.
            let run = self.t / 60.0 + hash(w.seed, 1, 80);
            let lit = |n: i32| if hash(w.seed, n, 81) > 0.58 { 1.0 } else { 0.0 };
            let n = run.floor() as i32;
            let a = lit(n) + (lit(n + 1) - lit(n)) * smoothstep(0.97, 1.0, run.fract());
            if a > 0.0 {
                for dy in 0..k {
                    for dx in 0..k {
                        c.blend(w.x + dx, w.y + dy, w.col, 0.80 * a);
                    }
                }
            }
        }

        let (cx, cy, r) = p.cafe;
        // The sign, on a mast over the globe.
        let foot = cy - r;
        if p.h >= 40 {
            let (sx, sy) = (cx.round() as i32 - 5 * k, foot as i32 - 8 * k);
            for y in sy + 5 * k..=foot as i32 {
                for d in 0..k {
                    c.set(cx.round() as i32 + d, y, (110, 118, 160));
                }
            }
            for y in -2 * k..7 * k {
                for x in -2 * k..13 * k {
                    let cell = |x: i32, y: i32| {
                        let (i, j) = (x.div_euclid(k), y.div_euclid(k));
                        (0..5).contains(&j) && (0..11).contains(&i) && SIGN[j as usize].as_bytes()[i as usize] == b'#'
                    };
                    if cell(x, y) {
                        c.set(sx + x, sy + y, (255, 214, 236));
                    } else {
                        c.glow(sx + x, sy + y, (255, 70, 160), 0.22);
                    }
                }
            }
        }
        // Lights around the deck and on the pad breathe slowly.
        let beat = 0.55 + 0.45 * (self.t * 1.3).sin();
        for i in 0..7 {
            let a = (i as f64 + 0.5) / 7.0 * PI;
            c.put(cx + a.cos() * r * 2.2, cy + r * 0.30 + a.sin() * r * 0.36, (130, 240, 255), 0.35 + 0.6 * beat);
        }
        for x in [p.pad.0, p.pad.1] {
            c.put(x as f64, p.pad.2 as f64 - 1.0, (255, 120, 110), 0.3 + 0.7 * beat);
        }
    }

    fn paint_car(&self, c: &mut Canvas, car: &Car, p: &Place) {
        let k = p.k;
        let right = heading(car.lane) > 0.0;
        let parked = matches!(car.state, State::Parked(..));
        let (x0, y0) = (car.x.round() as i32 - 3 * k - k / 2, car.y.round() as i32 - if parked { 3 * k } else { 4 * k });
        for (r, row) in CAR.iter().enumerate() {
            for (i, ch) in row.bytes().enumerate() {
                let i = if right { i } else { row.len() - 1 - i } as i32;
                let (col, a) = match ch {
                    b'b' => (if r == 1 { mix(car.col, (255, 255, 255), 0.2) } else { scale(car.col, 0.82) }, 1.0),
                    b'w' => ((66, 84, 128), 1.0),
                    b'h' => ((255, 250, 214), 1.0),
                    b't' => ((255, 66, 60), 1.0),
                    b'u' if !parked => ((120, 220, 255), 0.55 + 0.15 * (self.t * 9.0 + car.x).sin()),
                    _ => continue,
                };
                for dy in 0..k {
                    for dx in 0..k {
                        c.blend(x0 + i * k + dx, y0 + r as i32 * k + dy, col, a);
                    }
                }
            }
        }
        match car.state {
            // A short beam of headlight.
            State::Cruise | State::Fly { .. } => {
                for i in 0..6 * k {
                    let x = if right { x0 + 7 * k + i } else { x0 - 1 - i };
                    for d in 0..k {
                        c.glow(x, y0 + 2 * k + d, (255, 244, 200), 0.34 * (1.0 - i as f64 / (6 * k) as f64));
                    }
                }
            }
            // Its driver walks in to eat, and back out before it leaves.
            State::Parked(t, stay) if car.spot != Some(2) => {
                let walk = 2.2;
                let f = if t < walk { t / walk } else { (stay - t) / walk };
                if (0.0..1.0).contains(&f) {
                    let (cx, _, r) = p.cafe;
                    let door = cx + (car.x - cx).signum() * r * 0.4;
                    let x = (car.x + (door - car.x) * f).round() as i32;
                    let y = car.y.round() as i32 + k;
                    for d in 0..k {
                        for e in 0..k {
                            c.set(x + d, y - 3 * k + e, (250, 214, 180));
                            c.set(x + d, y - 2 * k + e, scale(car.col, 0.9));
                            c.set(x + d, y - k + e, (40, 44, 78));
                        }
                    }
                }
            }
            State::Parked(..) => {}
        }
    }

    /// The picture above, upside down in dark, slowly moving water.
    fn paint_water(&self, c: &mut Canvas, p: &Place) {
        let deep = (p.h - p.shore).max(1) as f64;
        for y in p.shore..p.h {
            let d = (y - p.shore) as f64;
            // Squeezed, so the planet and the aurora show in it too.
            let from = p.shore as f64 - 1.0 - d * (p.shore as f64 * 0.92 / deep).min(3.4);
            let wave = (d * 1.7 / p.k as f64 - self.t * 0.9).sin() + 0.6 * (d * 0.8 / p.k as f64 + self.t * 0.55).sin();
            for x in 0..p.w {
                let sway = wave * (0.5 + 1.6 * d / deep) * p.k as f64 + (x as f64 * 0.16 / p.k as f64 + self.t * 0.5 + d).sin() * 0.8;
                let sx = (x + sway.round() as i32).clamp(0, p.w - 1);
                let above = c.pix[(from.max(0.0) as i32 * p.w + sx) as usize];
                let mut col = mix(scale(above, 0.72), (8, 16, 44), 0.30 + 0.12 * d / deep);
                // Thin crests that come and go.
                let crest = vnoise2(x as f64 * 0.10 / p.k as f64 + self.t * 0.12, d * 0.9 / p.k as f64 - self.t * 0.25, 85);
                if crest > 0.74 {
                    col = mix(col, (96, 132, 190), 0.30);
                }
                c.set(x, y, col);
            }
        }
    }
}
