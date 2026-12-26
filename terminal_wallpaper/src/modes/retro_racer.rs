// ===== src/modes/retro_racer.rs =====
//
// An endless race seen from behind the car, in half-block pixels.
//
// THE ROAD
// The track is a queue of short segments, each with a bend, a height and
// things standing beside it. Every frame the segments ahead are projected
// one by one, nearest first. The sideways shift from the bends adds up with
// distance, which is what makes the road curve. A per-column "skyline"
// remembers how high the nearer road already reaches, so hills hide what is
// behind them. Cars and scenery are then drawn far to near.
//
// TWO STYLES
//   Futuristic: hovercraft on a glowing track floating over a city, with
//               banked turns, big drops, rings, tunnels and boost pads.
//   Classic:    open-wheel cars on grey tarmac with kerbs, trees, billboards,
//               grandstands, puddles and pit stops.
//
// THE RACE
// Lights out, five laps, then a fade to a new track. The car drives itself:
// it slows for sharp turns, picks a lane around slower cars and puddles,
// aims for boost pads, and now and then gets knocked into a spin.
//
// Settings: style, time of day, speed, traffic, how twisty the track is,
// and the speed and position display.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, hash, light_at, mix, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1, Canvas, Layer, Light, Rgb};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::collections::VecDeque;
use std::f64::consts::TAU;

const STYLES: &[&str] = &["Futuristic", "Classic"];
const TIMES: &[&str] = &["Auto", "Day", "Sunset", "Night"];

/// Length of one road segment, in metres.
const SEG: f64 = 4.0;
/// Segments drawn ahead.
const VIEW: usize = 130;
/// How far the car is in front of the camera, and the camera's height.
const CAR_AHEAD: f64 = 8.0;
const EYE: f64 = 4.2;
const LAPS: u32 = 5;
/// Height of the futuristic track above the city.
const CITY_DROP: f64 = 130.0;

const CAR_COLORS: &[Rgb] =
    &[(235, 64, 58), (250, 190, 48), (66, 176, 92), (240, 240, 244), (246, 128, 40), (170, 88, 220), (60, 200, 210), (240, 110, 170)];
const NEON: &[Rgb] = &[(255, 70, 190), (70, 230, 255), (255, 200, 80), (150, 110, 255), (110, 255, 160)];

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

fn toward(from: f64, to: f64, step: f64) -> f64 {
    from + (to - from).clamp(-step, step)
}

// ── Track ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Thing {
    Tree,
    Pine,
    Billboard,
    Stand,
    Arrow,
    Tower,
    Holo,
    Ring,
    Arch,
    /// Over the start line.
    Gantry,
}

#[derive(Clone)]
struct Segment {
    /// Sideways bend, metres per segment squared.
    bend: f64,
    /// Height of the far end.
    y: f64,
    /// Things beside the road: (kind, centre in road half-widths, seed).
    things: Vec<(Thing, f64, u32)>,
    /// Boost pad or puddle, as (centre, half width) in road half-widths.
    patch: Option<(f64, f64)>,
    pit: bool,
    start: bool,
    tunnel: bool,
}

/// Builds the track ahead, a section at a time.
struct Builder {
    futuristic: bool,
    twist: f64,
    lap_len: usize,
    /// Segments made so far.
    made: usize,
    y: f64,
}

impl Builder {
    fn extend(&mut self, track: &mut VecDeque<Segment>, rng: &mut ThreadRng) {
        let lap_pos = self.made % self.lap_len;
        let left = self.lap_len - lap_pos;
        // The start and the run up to it are straight and flat.
        if lap_pos < 80 || left < 40 {
            let n = if lap_pos < 80 { 80 - lap_pos } else { left };
            let y = self.y;
            self.section(track, n, 0.0, y, false, rng);
            return;
        }
        let n = rng.random_range(35..100).min(left - 39);
        let bend = if chance(rng, 0.22) {
            0.0
        } else {
            let hard = if self.futuristic { rng.random_range(0.02..0.10) } else { rng.random_range(0.015..0.07) };
            hard * self.twist * if chance(rng, 0.5) { 1.0 } else { -1.0 }
        };
        let high = if self.futuristic { 34.0 } else { 9.0 };
        let steepest = n as f64 * SEG * if self.futuristic { 0.16 } else { 0.05 };
        let goal = if chance(rng, 0.25) { self.y } else { rng.random_range(-high..high) };
        let y = self.y + (goal - self.y).clamp(-steepest, steepest);
        let tunnel = self.futuristic && n > 45 && chance(rng, 0.2);
        self.section(track, n, bend, y, tunnel, rng);
    }

    fn section(&mut self, track: &mut VecDeque<Segment>, n: usize, bend: f64, y1: f64, tunnel: bool, rng: &mut ThreadRng) {
        let y0 = self.y;
        let pad = rng.random_range(12..30.max(n / 2 + 13));
        let patch_x = rng.random_range(-0.55..0.55);
        let has_patch = n > 30 && chance(rng, if self.futuristic { 0.6 } else { 0.35 });
        for i in 0..n {
            let t = (i + 1) as f64 / n as f64;
            // Ease into and out of the bend.
            let ease = smoothstep(0.0, 0.3, t) * (1.0 - smoothstep(0.7, 1.0, t));
            let at = self.made;
            let lap_pos = at % self.lap_len;
            let mut things = Vec::new();
            let seed = rng.random_range(0..100_000);
            let side = if at % 2 == 0 { 1.0 } else { -1.0 };

            if lap_pos == 0 {
                things.push((Thing::Gantry, 0.0, seed));
            } else if self.futuristic {
                if tunnel && i > 3 && i + 3 < n {
                    if i % 3 == 0 {
                        things.push((Thing::Arch, 0.0, (at / 3) as u32));
                    }
                } else if at % 4 == 0 && chance(rng, 0.55) {
                    things.push((Thing::Tower, side * rng.random_range(2.6..8.0), seed));
                } else if at % 14 == 5 && chance(rng, 0.5) {
                    things.push((Thing::Holo, side * 1.7, seed));
                }
                if !tunnel && has_patch && (pad + 8..pad + 26).contains(&i) && i % 5 == 0 {
                    things.push((Thing::Ring, 0.0, (at / 5) as u32));
                }
            } else if (6..70).contains(&lap_pos) || lap_pos + 24 > self.lap_len {
                if at % 8 == 0 {
                    things.push((Thing::Stand, -2.6, seed));
                    if lap_pos > 70 || lap_pos < 6 {
                        things.push((Thing::Stand, 2.8, seed + 1));
                    }
                }
            } else {
                let sharp = bend.abs() > 0.035;
                if sharp && at % 7 == 0 && t < 0.75 {
                    // Chevrons on the outside of the bend.
                    things.push((Thing::Arrow, -1.45 * bend.signum(), if bend > 0.0 { 1 } else { 0 }));
                } else if at % 26 == 9 {
                    things.push((Thing::Billboard, side * 2.0, seed));
                } else if chance(rng, 0.38) {
                    let kind = if hash((at / 60) as i32, 3, 77) > 0.5 { Thing::Pine } else { Thing::Tree };
                    things.push((kind, side * rng.random_range(1.6f64..5.0), seed));
                }
            }

            track.push_back(Segment {
                bend: bend * ease,
                y: y0 + (y1 - y0) * smoothstep(0.0, 1.0, t),
                things,
                patch: (has_patch && (pad..pad + 5).contains(&i)).then_some((patch_x, if self.futuristic { 0.22 } else { 0.3 })),
                pit: !self.futuristic && (8..66).contains(&lap_pos),
                start: lap_pos == 0,
                tunnel,
            });
            self.made += 1;
        }
        self.y = y1;
    }
}

// ── Cars ────────────────────────────────────────────────────────────

struct Rival {
    /// Metres from the start of the race.
    z: f64,
    /// Lane, -1..1 across the road.
    x: f64,
    want_x: f64,
    speed: f64,
    /// How fast this driver is, as a share of full speed.
    skill: f64,
    rethink: f64,
    seed: u32,
    bump: f64,
    boost: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    /// On the grid; seconds until the lights go out.
    Grid(f64),
    Racing,
    /// Seconds since the flag.
    Finished(f64),
}

#[derive(Clone, Copy, PartialEq)]
enum Pit {
    No,
    Entering,
    /// Seconds left in the box.
    Stopped(f64),
    Leaving,
}

struct Particle {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    max: f64,
    size: f64,
    col: Rgb,
}

pub struct RetroRacerMode {
    speed: f64,
    dims: (u16, u16),
    time: f64,

    track: VecDeque<Segment>,
    /// Number of the first segment still in `track`.
    first: usize,
    builder: Builder,

    /// The player's car.
    z: f64,
    x: f64,
    want_x: f64,
    v: f64,
    steer: f64,
    spin: f64,
    boost: f64,
    pit: Pit,
    pitted: u32,
    hop: f64,

    rivals: Vec<Rival>,
    stage: Stage,
    place: usize,
    fade: f64,

    /// How far the scenery on the horizon has turned.
    turned: f64,
    roll: f64,
    pitch: f64,
    in_tunnel: f64,
    phase: f64,
    theme: u32,
    particles: Vec<Particle>,

    // User settings (see `params`).
    style: usize,
    time_of_day: usize,
    pace: f64,
    traffic: usize,
    twist: f64,
    display: bool,
}

impl RetroRacerMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        let mut mode = Self {
            speed,
            dims: (0, 0),
            time: 0.0,
            track: VecDeque::new(),
            first: 0,
            builder: Builder { futuristic: true, twist: 1.0, lap_len: 1000, made: 0, y: 0.0 },
            z: 0.0,
            x: 0.0,
            want_x: 0.0,
            v: 0.0,
            steer: 0.0,
            spin: 0.0,
            boost: 0.0,
            pit: Pit::No,
            pitted: 0,
            hop: 0.0,
            rivals: Vec::new(),
            stage: Stage::Grid(3.6),
            place: 1,
            fade: 1.0,
            turned: 0.0,
            roll: 0.0,
            pitch: 0.0,
            in_tunnel: 0.0,
            phase: 0.24,
            theme: 0,
            particles: Vec::new(),
            style: 0,
            time_of_day: 0,
            pace: 1.0,
            traffic: 29,
            twist: 1.0,
            display: true,
        };
        mode.new_race();
        mode
    }

    fn futuristic(&self) -> bool {
        self.style == 0
    }

    /// Half the road's width, in metres.
    fn half_road(&self) -> f64 {
        if self.futuristic() { 9.0 } else { 7.5 }
    }

    /// Half a car's width, in road half-widths.
    fn half_car(&self) -> f64 {
        (if self.futuristic() { 1.75 } else { 1.35 }) / self.half_road()
    }

    fn top_speed(&self) -> f64 {
        (if self.futuristic() { 118.0 } else { 66.0 }) * self.pace
    }

    fn new_race(&mut self) {
        let mut rng = rand::rng();
        self.builder = Builder {
            futuristic: self.futuristic(),
            twist: self.twist,
            lap_len: if self.futuristic() { 1150 } else { 760 },
            made: 0,
            y: 0.0,
        };
        self.track.clear();
        self.first = 0;
        self.theme = rng.random_range(0..1000);
        self.phase = 0.24;
        self.turned = rng.random_range(0.0..400.0);

        // The grid: two by two, the player at the back.
        let n = self.traffic;
        self.rivals = (0..n)
            .map(|i| Rival {
                z: 14.0 + CAR_AHEAD + ((n - 1 - i) / 2) as f64 * 11.0 + (i % 2) as f64 * 4.0,
                x: if i % 2 == 0 { -0.45 } else { 0.45 },
                want_x: 0.0,
                speed: 0.0,
                skill: rng.random_range(0.80..0.97) + if self.futuristic() { 0.10 } else { 0.0 },
                rethink: rng.random_range(1.0..4.0),
                seed: rng.random_range(0..100_000),
                bump: 0.0,
                boost: 0.0,
            })
            .collect();
        (self.z, self.x, self.want_x, self.v) = (4.0, 0.45, 0.45, 0.0);
        (self.steer, self.spin, self.boost, self.hop) = (0.0, 0.0, 0.0, 0.0);
        self.pit = Pit::No;
        self.pitted = 0;
        self.stage = Stage::Grid(3.6);
        self.place = n + 1;
        self.particles.clear();
        self.build_ahead(&mut rng);
    }

    fn build_ahead(&mut self, rng: &mut ThreadRng) {
        let at = ((self.z - CAR_AHEAD) / SEG).max(0.0) as usize;
        // Keep a few behind, for cars about to overtake.
        while self.first + 12 < at && self.track.len() > 1 {
            self.track.pop_front();
            self.first += 1;
        }
        while self.first + self.track.len() < at + VIEW + 20 {
            self.builder.extend(&mut self.track, rng);
        }
    }

    fn segment(&self, i: usize) -> Option<&Segment> {
        self.track.get(i.checked_sub(self.first)?)
    }

    fn seg_at(&self, z: f64) -> Option<&Segment> {
        self.segment((z.max(0.0) / SEG) as usize)
    }

    /// Road height at a distance.
    fn height(&self, z: f64) -> f64 {
        let i = (z.max(0.0) / SEG) as usize;
        let near = if i == 0 { 0.0 } else { self.segment(i - 1).map_or(0.0, |s| s.y) };
        let far = self.segment(i).map_or(near, |s| s.y);
        near + (far - near) * (z.max(0.0) / SEG).fract()
    }

    /// The sharpest bend in the next stretch, signed.
    fn bend_ahead(&self, z: f64, metres: f64) -> f64 {
        let from = (z / SEG) as usize;
        let mut worst: f64 = 0.0;
        for i in (from..from + (metres / SEG) as usize).step_by(3) {
            if let Some(s) = self.segment(i) {
                if s.bend.abs() > worst.abs() {
                    worst = s.bend;
                }
            }
        }
        worst
    }

    fn lap(&self) -> u32 {
        (self.z / SEG) as u32 / self.builder.lap_len as u32
    }

    // ── Driving ─────────────────────────────────────────────────────

    fn drive(&mut self, dt: f64, rng: &mut ThreadRng) {
        let top = self.top_speed();
        let half_car = self.half_car();
        let bend = self.bend_ahead(self.z, self.v * 1.1 + 20.0);
        let grip = if self.futuristic() { 2.6 } else { 5.2 };
        let mut want_v = top * (1.0 - (bend.abs() * grip).min(0.42));

        // Pick a lane: the inside of the bend, around cars and puddles,
        // toward boost pads.
        let ideal = (bend * 14.0).clamp(-0.55, 0.55);
        let mut best = (f64::MAX, self.want_x);
        for k in -8..=8 {
            let lane = k as f64 * 0.1;
            let mut cost = (lane - ideal).abs() * 0.5 + (lane - self.x).abs() * 0.35;
            for r in &self.rivals {
                let gap = r.z - self.z;
                let closing = (self.v - r.speed).max(2.0);
                if gap > -5.0 && gap < 12.0 + closing * 2.2 {
                    let near = 1.0 - (gap.max(0.0) / (12.0 + closing * 2.2));
                    let side = (r.x - lane).abs() / (half_car * 2.5);
                    if side < 1.0 {
                        cost += (1.0 - side) * near * 6.0;
                    }
                }
            }
            let from = (self.z / SEG) as usize;
            for i in from + 2..from + 24 {
                if let Some((px, half)) = self.segment(i).and_then(|s| s.patch) {
                    if (px - lane).abs() < half + if self.futuristic() { -0.05 } else { half_car } {
                        cost += if self.futuristic() { -0.10 } else { 0.4 };
                    }
                }
            }
            if cost < best.0 {
                best = (cost, lane);
            }
        }
        self.want_x = best.1;

        // Stuck behind someone: match their speed.
        for r in &self.rivals {
            let gap = r.z - self.z;
            if gap > 0.0 && gap < 11.0 && (r.x - self.x).abs() < half_car * 1.9 {
                want_v = want_v.min(r.speed * (0.90 + gap * 0.012));
            }
        }

        // Pit stop on every second lap.
        if !self.futuristic() {
            let lap_z = self.z % (self.builder.lap_len as f64 * SEG);
            let lap = self.lap();
            match self.pit {
                Pit::No if lap > 0 && lap % 2 == 0 && self.pitted != lap && (10.0..60.0).contains(&lap_z) && self.stage == Stage::Racing => {
                    self.pit = Pit::Entering;
                    self.pitted = lap;
                }
                Pit::Entering => {
                    self.want_x = 1.45;
                    let left = 190.0 - lap_z;
                    want_v = (left.max(0.0) * 14.0).sqrt().clamp(3.0, top);
                    if left < 1.0 {
                        self.pit = Pit::Stopped(2.8);
                    }
                }
                Pit::Stopped(left) => {
                    self.want_x = 1.45;
                    want_v = 0.0;
                    self.v = toward(self.v, 0.0, 60.0 * dt);
                    self.pit = if left > dt { Pit::Stopped(left - dt) } else { Pit::Leaving };
                }
                Pit::Leaving => {
                    if lap_z > 235.0 {
                        self.pit = Pit::No;
                    } else {
                        self.want_x = 1.45;
                    }
                }
                _ => {}
            }
        }

        if self.boost > 0.0 {
            self.boost -= dt;
            want_v = top * 1.28;
        }
        if self.spin > 0.0 {
            self.spin -= dt;
            want_v = top * 0.18;
        }
        if let Stage::Finished(_) = self.stage {
            want_v = top * 0.55;
        }
        let rate = if self.spin > 0.0 { 0.9 } else if want_v > self.v { if self.boost > 0.0 { 1.0 } else { 0.30 } } else { 0.75 };
        self.v = toward(self.v, want_v, top * rate * dt);

        // Slide over to the lane; bends push the car outward a little.
        let gain = (self.v / top).clamp(0.15, 1.0);
        let here = self.seg_at(self.z).map_or(0.0, |s| s.bend);
        let drift = -here * 2.2 * gain;
        let side = ((self.want_x - self.x) * 2.2).clamp(-0.95, 0.95) * gain;
        if self.spin <= 0.0 {
            self.x += (side + drift) * dt;
        }
        let edge: f64 = if self.pit == Pit::No { 0.88 } else { 1.6 };
        self.x = self.x.clamp(-0.88, edge.max(self.x - 0.8 * dt));
        self.steer += ((side * 0.9 + here * 10.0).clamp(-1.0, 1.0) - self.steer) * (6.0 * dt).min(1.0);
        self.z += self.v * dt;

        // Patches: boost or splash.
        if let Some((px, half)) = self.seg_at(self.z).and_then(|s| s.patch) {
            if (px - self.x).abs() < half + half_car * 0.5 {
                if self.futuristic() {
                    self.boost = 1.3;
                } else if self.v > 10.0 {
                    self.v *= 1.0 - 0.5 * dt;
                    self.spray(4, (196, 216, 236), 22.0, rng);
                }
            }
        }
    }

    fn drive_rivals(&mut self, dt: f64, rng: &mut ThreadRng) {
        let top = self.top_speed();
        let half_car = self.half_car();
        let going = !matches!(self.stage, Stage::Grid(_));
        for i in 0..self.rivals.len() {
            let (z, x) = (self.rivals[i].z, self.rivals[i].x);
            let bend = self.bend_ahead(z, 70.0);
            // The pack stays around the player: leaders ease off, stragglers push.
            let gap = z - self.z;
            let ease = if self.futuristic() { 0.97 } else { 0.80 };
            let band = (1.0 - gap / 900.0).clamp(ease, 1.16);
            let grip = if self.futuristic() { 2.4 } else { 4.8 };
            let mut want = top * self.rivals[i].skill * band * (1.0 - (bend.abs() * grip).min(0.40));
            let mut lane = self.rivals[i].want_x;

            for (oz, ox, ov) in self
                .rivals
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, r)| (r.z, r.x, r.speed))
                .chain([(self.z, self.x, self.v)])
            {
                let ahead = oz - z;
                if ahead > 0.0 && ahead < 22.0 && (ox - x).abs() < half_car * 2.4 {
                    // Pass on the side with more room.
                    lane = if ox > 0.0 { ox - half_car * 3.0 } else { ox + half_car * 3.0 };
                    if ahead < 9.0 {
                        want = want.min(ov * 0.94);
                    }
                }
            }

            // Rivals use the boost pads too.
            let on_pad = self.futuristic() && self.seg_at(z).and_then(|s| s.patch).is_some_and(|(px, half)| (px - x).abs() < half + half_car);
            let r = &mut self.rivals[i];
            r.boost = if on_pad { 1.3 } else { r.boost - dt };
            if r.boost > 0.0 {
                want = want.max(top * 1.22);
            }
            r.rethink -= dt;
            if r.rethink <= 0.0 {
                r.rethink = rng.random_range(1.5..5.0);
                r.want_x = ((bend * 9.0).clamp(-0.4, 0.4) + rng.random_range(-0.45..0.45)).clamp(-0.8, 0.8);
            }
            if going {
                r.speed = toward(r.speed, want, top * if want > r.speed { 0.27 } else { 0.7 } * dt);
            }
            let lane = lane.clamp(-0.85, 0.85);
            r.x += ((lane - r.x) * 1.6).clamp(-0.7, 0.7) * (r.speed / top).min(1.0) * dt;
            r.z += r.speed * dt;
            r.bump = (r.bump - dt).max(0.0);
        }

        // Far behind is far behind: bring stragglers back into the race so
        // the road never empties.
        let len = self.rivals.len();
        for r in &mut self.rivals {
            if len > 0 && r.z < self.z - 260.0 {
                r.z = self.z - 200.0;
                r.speed = r.speed.max(self.v);
            }
        }

        // Knocks.
        if !going {
            return;
        }
        for i in 0..self.rivals.len() {
            let r = &mut self.rivals[i];
            let (dz, dx) = (r.z - self.z, r.x - self.x);
            if dz.abs() < 3.6 && dx.abs() < half_car * 1.85 && r.bump <= 0.0 {
                let push = if dx >= 0.0 { 1.0 } else { -1.0 };
                r.x += push * 0.10;
                r.bump = 0.6;
                self.x -= push * 0.08;
                if dz > 0.0 {
                    r.speed = r.speed.max(self.v * 0.97);
                    self.v *= 0.93;
                } else {
                    r.speed *= 0.90;
                }
                if chance(rng, 0.12) && self.spin <= 0.0 && self.v > self.top_speed() * 0.5 && self.pit == Pit::No {
                    self.spin = 1.5;
                    self.boost = 0.0;
                }
                self.spray(12, (255, 210, 120), 40.0, rng);
            }
        }
    }

    /// Throw particles up from the player's car.
    fn spray(&mut self, n: usize, col: Rgb, power: f64, rng: &mut ThreadRng) {
        let (cx, y, half) = self.car_on_screen();
        for _ in 0..n {
            let life = rng.random_range(0.2..0.55);
            let side = if chance(rng, 0.5) { 1.0 } else { -1.0 };
            self.particles.push(Particle {
                x: cx + side * half * rng.random_range(0.6..1.0),
                y: y - 1.0,
                vx: side * power * rng.random_range(0.2..1.0),
                vy: -power * rng.random_range(0.2..0.9),
                life,
                max: life,
                size: 0.0,
                col,
            });
        }
    }

    // ── Camera ──────────────────────────────────────────────────────

    /// Pixels per metre at one metre: across and up.
    fn lens(&self) -> (f64, f64) {
        let (w, ph) = (self.dims.0 as f64, self.dims.1 as f64 * 2.0);
        let wide = 1.0 - 0.10 * (self.boost / 1.3).clamp(0.0, 1.0);
        ((w * 0.56).max(ph * 0.44) * wide, ph * 0.92)
    }

    fn horizon(&self) -> f64 {
        self.dims.1 as f64 * 2.0 * 0.40 + self.pitch
    }

    /// Where the player's car sits: centre, road level and half width.
    fn car_on_screen(&self) -> (f64, f64, f64) {
        let (fx, fy) = self.lens();
        let w = self.dims.0 as f64;
        let half_road = self.half_road();
        let cx = w * 0.5 + self.x * 0.45 * half_road * fx / CAR_AHEAD;
        let y = (self.horizon() + EYE * fy / CAR_AHEAD).min(self.dims.1 as f64 * 2.0 - 3.0);
        (cx, y, self.half_car() * half_road * fx / CAR_AHEAD)
    }

    fn light(&self) -> Light {
        let phase = match (self.time_of_day, self.futuristic()) {
            (0, true) | (3, _) => 0.77,
            (0, false) => self.phase,
            (1, _) => 0.24,
            _ => 0.525,
        };
        light_at(phase, 0.0)
    }
}

impl Mode for RetroRacerMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t: f64) {
        if width < 10 || height < 6 {
            return;
        }
        self.dims = (width, height);
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        let mut rng = rand::rng();

        match self.stage {
            Stage::Grid(left) => {
                self.fade = (self.fade - dt * 1.4).max(0.0);
                self.stage = if left > dt { Stage::Grid(left - dt) } else { Stage::Racing };
            }
            Stage::Racing => {
                self.fade = (self.fade - dt * 1.4).max(0.0);
                if self.lap() >= LAPS {
                    self.stage = Stage::Finished(0.0);
                }
            }
            Stage::Finished(t) => {
                self.stage = Stage::Finished(t + dt);
                self.fade = smoothstep(3.6, 4.6, t);
                if t > 4.8 {
                    self.new_race();
                    self.fade = 1.0;
                }
            }
        }

        if !matches!(self.stage, Stage::Grid(_)) {
            self.drive(dt, &mut rng);
        }
        self.drive_rivals(dt, &mut rng);
        self.build_ahead(&mut rng);
        if !matches!(self.stage, Stage::Finished(_)) {
            self.place = 1 + self.rivals.iter().filter(|r| r.z > self.z).count();
        }

        // One slow trip from day into sunset per race.
        self.phase = (self.phase + dt * 0.30 / 260.0).min(0.535);

        let here = self.seg_at(self.z).cloned();
        let bend = here.as_ref().map_or(0.0, |s| s.bend);
        self.turned += bend * self.v * dt * 1.5;
        let lean = if self.futuristic() { 95.0 } else { 16.0 };
        self.roll += ((bend * lean * (self.v / self.top_speed()).min(1.2)).clamp(-9.0, 9.0) - self.roll) * (2.5 * dt).min(1.0);
        let slope = (self.height(self.z + 26.0) - self.height(self.z)) / 26.0;
        let ph = height as f64 * 2.0;
        let pitch = (slope * ph * 0.62).clamp(-ph * 0.13, ph * 0.13);
        self.pitch += (pitch - self.pitch) * (3.5 * dt).min(1.0);
        let inside = here.is_some_and(|s| s.tunnel);
        self.in_tunnel = toward(self.in_tunnel, if inside { 1.0 } else { 0.0 }, 2.5 * dt);
        self.hop = (self.time * 31.0).sin() * 0.35 * (self.v / self.top_speed()).min(1.0);

        // Tyre smoke and scrapes in a spin.
        if self.spin > 0.0 && self.futuristic() {
            self.spray(1, (255, 190, 90), 30.0, &mut rng);
        } else if self.spin > 0.0 || matches!(self.pit, Pit::Stopped(_)) && chance(&mut rng, 4.0 * dt) {
            let (cx, y, half) = self.car_on_screen();
            self.particles.push(Particle {
                x: cx + rng.random_range(-half..half),
                y,
                vx: rng.random_range(-6.0..6.0),
                vy: rng.random_range(-9.0..-3.0),
                life: 0.8,
                max: 0.8,
                size: half * 0.35,
                col: (206, 204, 204),
            });
        }
        for p in &mut self.particles {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            if p.size == 0.0 {
                p.vy += 70.0 * dt;
            } else {
                p.size += 3.0 * dt;
            }
            p.life -= dt;
        }
        self.particles.retain(|p| p.life > 0.0);
    }

    fn render(&self, width: u16, height: u16, _t: f64) -> String {
        if self.dims != (width, height) {
            return blank(width as usize, height as usize);
        }
        let (w, ph) = (width as usize, height as usize * 2);
        let lt = self.light();

        // The world is drawn a little taller than the screen, then tilted
        // in the turns.
        let spare = 10;
        let mut c = Canvas::from_layer(&Layer::new(w, ph + spare * 2));
        self.draw_backdrop(&mut c, spare as i32, &lt);
        self.draw_road(&mut c, spare as i32, &lt);

        let mut out = Canvas::from_layer(&Layer::new(w, ph));
        for x in 0..w {
            let side = (x as f64 / w as f64 - 0.5) * 2.0;
            let shift = (self.roll * side).round() as i32;
            for y in 0..ph {
                let from = (y as i32 + spare as i32 + shift).clamp(0, (ph + spare * 2) as i32 - 1) as usize;
                out.pix[y * w + x] = c.pix[from * w + x];
            }
        }

        self.draw_player(&mut out, &lt);
        for p in &self.particles {
            let f = (p.life / p.max).clamp(0.0, 1.0);
            if p.size > 0.0 {
                out.disk(p.x, p.y, p.size, lt.pal.lit(p.col), 0.55 * f);
            } else {
                out.put(p.x, p.y, p.col, f.sqrt());
            }
        }
        if self.boost > 0.0 {
            self.draw_speed_lines(&mut out);
        }
        if let Stage::Grid(left) = self.stage {
            draw_lights(&mut out, left);
        }
        if self.fade > 0.0 {
            for p in &mut out.pix {
                *p = scale(*p, 1.0 - self.fade);
            }
        }

        let mut text = out.to_half_blocks();
        if self.display && width >= 24 && self.fade < 0.5 {
            text.push_str(&self.readout(width, height));
        }
        text
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("style", "Style", STYLES, self.style),
            Param::choice("time", "Time of day", TIMES, self.time_of_day),
            Param::slider("pace", "Speed", 0.4, 1.6, 0.1, self.pace),
            Param::slider("traffic", "Other cars", 0.0, 30.0, 1.0, self.traffic as f64),
            Param::slider("twist", "Twisty track", 0.0, 1.8, 0.1, self.twist),
            Param::toggle("display", "Speed and position display", self.display),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "style" => {
                let style = (value.max(0.0) as usize).min(STYLES.len() - 1);
                if style != self.style {
                    self.style = style;
                    self.new_race();
                }
            }
            "time" => self.time_of_day = (value.max(0.0) as usize).min(TIMES.len() - 1),
            "pace" => self.pace = value.clamp(0.4, 1.6),
            "traffic" => {
                let n = value.clamp(0.0, 30.0).round() as usize;
                if n != self.traffic {
                    self.traffic = n;
                    self.new_race();
                }
            }
            "twist" => {
                self.twist = value.clamp(0.0, 1.8);
                self.builder.twist = self.twist; // for the track still to come
            }
            "display" => self.display = value >= 0.5,
            _ => {}
        }
    }
}

// ── Backdrop ────────────────────────────────────────────────────────

impl RetroRacerMode {
    fn draw_backdrop(&self, c: &mut Canvas, spare: i32, lt: &Light) {
        let (w, h) = (c.w as i32, c.h as i32);
        let hor = (self.horizon().round() as i32 + spare).clamp(4, h - 2);
        let mut sky = Layer::new(c.w, c.h);
        paint_day_sky(&mut sky, hor, lt, 1.0);
        c.stamp(&sky);
        paint_night_stars(c, hor - 2, self.time, lt.night);
        let turn = self.turned * c.w as f64 / 145.0;

        if self.futuristic() {
            // A glow on the horizon, two rows of city, and lights far below.
            let glow = NEON[self.theme as usize % NEON.len()];
            for y in 0..hor {
                let a = ((y as f64 / hor as f64).powi(4)) * (0.12 + 0.45 * lt.night);
                for x in 0..w {
                    c.blend(x, y, glow, a);
                }
            }
            for (layer, far) in [(0, 0.35), (1, 0.75)] {
                let cell = if layer == 0 { 5.0 } else { 9.0 };
                for x in 0..w {
                    let wx = x as f64 + turn * far * 14.0 + 1000.0;
                    let b = (wx / cell).floor() as i32;
                    let tall = hor as f64 * (0.10 + (0.30 + 0.12 * layer as f64) * hash(b, layer, self.theme).powi(2));
                    let top = hor - tall as i32;
                    let base = mix(scale((78, 84, 126), 1.0 - 0.25 * layer as f64), lt.pal.sky_hor, 0.35 - 0.2 * layer as f64);
                    let body = mix(base, (18, 14, 40), 0.80 * lt.night);
                    for y in top.max(0)..hor {
                        let lit = hash(wx.floor() as i32, y, 60 + b as u32) > 0.80 && y > top;
                        let window = NEON[(hash(b, 9, 5) * NEON.len() as f64) as usize % NEON.len()];
                        c.set(x, y, if lit { mix(body, window, 0.25 + 0.45 * lt.night) } else { body });
                    }
                }
            }
            let (fx, fy) = self.lens();
            for y in hor..h {
                let z = fy * CITY_DROP / (y - hor + 1) as f64;
                let fog = (z / 1500.0).min(1.0);
                let ground = mix(lt.pal.lit((70, 84, 110)), (8, 8, 24), 0.85 * lt.night);
                let base = mix(ground, mix(lt.pal.sky_hor, glow, 0.35 * lt.night), fog * 0.65);
                for x in 0..w {
                    let gx = ((x as f64 - w as f64 * 0.5) * z / fx + turn * 40.0) / 20.0;
                    let gz = (z + self.z) / 20.0;
                    let (ix, iz) = (gx.floor() as i32, gz.floor() as i32);
                    let mut col = base;
                    let street = gx - gx.floor() < 0.22 || gz - gz.floor() < 0.22;
                    if street {
                        col = mix(col, (255, 176, 90), (0.10 + 0.30 * lt.night) * (1.0 - fog));
                    } else if hash(ix, iz, 14) > 0.72 {
                        let n = NEON[(hash(ix, iz, 15) * NEON.len() as f64) as usize % NEON.len()];
                        col = mix(col, n, (0.08 + 0.38 * lt.night) * (1.0 - fog));
                    }
                    c.set(x, y, col);
                }
            }
        } else {
            // One big mountain, and hills all the way round.
            let round = 420.0;
            for x in 0..w {
                let wx = x as f64 + turn * 9.0;
                let m = (wx + 40.0 * self.theme as f64).rem_euclid(round) - round * 0.5;
                let peak = hor as f64 * 0.62;
                let rough = 3.0 * vnoise1(wx * 0.3, 12) - 1.5;
                let tall = peak * (1.0 - (m.abs() / 62.0)).max(0.0).powf(1.25) + rough * 0.6;
                let top = hor - tall as i32;
                for y in top.max(0)..hor {
                    let up = (hor - y) as f64 / peak;
                    let snow = up > 0.62 + 0.10 * (vnoise1(wx * 0.5, 7) - 0.5);
                    let shade = if m > rough * 2.0 { 0.78 } else { 1.0 };
                    let col = scale(if snow { (236, 240, 250) } else { (112, 118, 146) }, shade);
                    c.set(x, y, mix(lt.pal.lit(col), lt.pal.haze, 0.35));
                }
                let hill = hor as f64 * (0.05 + 0.15 * vnoise1(wx * 0.045 + 90.0, 13));
                for y in (hor - hill as i32).max(0)..hor {
                    c.set(x, y, mix(lt.pal.lit((84, 130, 84)), lt.pal.haze, 0.30));
                }
            }
            for y in hor..h {
                for x in 0..w {
                    c.set(x, y, mix(lt.pal.lit((96, 152, 70)), lt.pal.haze, 0.25));
                }
            }
        }

        // Inside a tunnel there is only dark wall.
        if self.in_tunnel > 0.0 {
            for y in 0..h {
                for x in 0..w {
                    c.blend(x, y, (12, 14, 34), 0.94 * self.in_tunnel);
                }
            }
        }
    }

    // ── Road ────────────────────────────────────────────────────────

    fn draw_road(&self, c: &mut Canvas, spare: i32, lt: &Light) {
        let (w, h) = (c.w as i32, c.h as i32);
        let (fx, fy) = self.lens();
        let fut = self.futuristic();
        let half_road = self.half_road();
        let hor = self.horizon() + spare as f64;
        let cam_z = self.z - CAR_AHEAD;
        let eye = self.height(self.z) + EYE;
        let cam_x = self.x * 0.55 * half_road;
        let base = (cam_z / SEG).floor();
        let glow = NEON[self.theme as usize % NEON.len()];
        let glow2 = NEON[(self.theme as usize + 1) % NEON.len()];
        let fog_col = if fut { mix(lt.pal.sky_hor, glow, 0.3 * lt.night) } else { lt.pal.haze };

        // How high the road drawn so far reaches in each column.
        let mut cover = vec![h; w as usize];
        struct Slice {
            index: usize,
            z: f64,
            x: f64,
            y: f64,
            /// The skyline with this segment, and without it.
            cover: Vec<i32>,
            nearer: Vec<i32>,
        }
        let mut slices: Vec<Slice> = Vec::with_capacity(VIEW);

        // The camera looks along the road where the car is.
        let mut bend_x = 0.0;
        let mut bend_dx = 0.0;
        let mut prev: Option<(f64, f64, f64)> = None;

        for n in 0..VIEW as i64 {
            let abs = base as i64 + n;
            let z = ((abs + 1) as f64 * SEG - cam_z).max(0.0);
            let z_near = abs as f64 * SEG - cam_z;
            // Before the start line the road just runs straight on.
            let seg = if abs >= 0 { self.segment(abs as usize) } else { None };
            let (bend, y_far) = seg.map_or((0.0, 0.0), |s| (s.bend, s.y));
            if z_near > CAR_AHEAD * 0.5 {
                bend_dx += bend;
            }
            bend_x += bend_dx;
            if z < 1.4 {
                continue;
            }
            let sx = w as f64 * 0.5 + (bend_x - cam_x) * fx / z;
            let sy = hor + (eye - y_far) * fy / z;
            let half = half_road * fx / z;
            let (px, py, phalf) = prev.unwrap_or((w as f64 * 0.5 - cam_x * fx / 1.0f64.max(z - SEG), h as f64 + 40.0, half_road * fx / 1.0f64.max(z - SEG)));
            prev = Some((sx, sy, half));

            let fog = (z / (VIEW as f64 * SEG)).powf(1.6) * 0.92;
            let detail = (1.0 - z / 260.0).clamp(0.0, 1.0);
            let odd = (abs.div_euclid(4)) % 2 == 0;
            let patch = seg.and_then(|s| s.patch);
            let pit = seg.is_some_and(|s| s.pit);
            let start = seg.is_some_and(|s| s.start);
            let tunnel = seg.is_some_and(|s| s.tunnel);

            let (top, bottom) = (sy.round() as i32, (py.round() as i32).min(h));
            for y in (top.max(0)..bottom.max(0)).rev() {
                let t = if py > sy { (y as f64 - sy) / (py - sy) } else { 0.0 };
                let (cx, hw) = (sx + (px - sx) * t, half + (phalf - half) * t);
                if hw < 0.4 {
                    continue;
                }
                let (from, to) = if fut { ((cx - hw * 1.09) as i32, (cx + hw * 1.09) as i32) } else { (0, w - 1) };
                for x in from.max(0)..=to.min(w - 1) {
                    if y >= cover[x as usize] {
                        continue;
                    }
                    let u = (x as f64 + 0.5 - cx) / hw;
                    let a = u.abs();
                    let col = if fut {
                        let mut col = if odd { (52, 54, 86) } else { (44, 46, 74) };
                        col = mix((48, 50, 80), col, detail);
                        col = mix(lt.pal.lit(scale(col, 1.7)), col, lt.night);
                        if a > 0.94 {
                            // Glowing edge.
                            let beat = 0.75 + 0.25 * (abs as f64 * 0.5 - self.time * 9.0).sin();
                            col = scale(if u < 0.0 { glow } else { glow2 }, beat);
                        } else if a > 0.86 {
                            col = mix(col, if u < 0.0 { glow } else { glow2 }, 0.35);
                        } else if (a - 0.33).abs() < 0.018 + 0.4 / hw && odd && detail > 0.05 {
                            col = mix(col, (150, 200, 255), 0.55 * detail);
                        }
                        if tunnel {
                            col = mix(col, (24, 26, 52), 0.35);
                        }
                        if let Some((p, half_p)) = patch {
                            if (u - p).abs() < half_p {
                                // Chevrons running forward.
                                let v = (abs as f64 + (1.0 - t)) * 1.1 - (u - p).abs() / half_p * 1.6 - self.time * 9.0;
                                col = if v.rem_euclid(2.0) < 1.0 { (255, 240, 140) } else { (255, 128, 50) };
                            }
                        }
                        if start && a < 0.94 {
                            col = check(u * 6.0, t * 3.0);
                        }
                        // Light far tunnels and night roads enough to read.
                        mix(col, fog_col, fog)
                    } else {
                        let pit_side = pit && u > 1.0 && u < 1.9;
                        let col = if a < 1.0 || pit_side {
                            let mut col = if odd { (112, 112, 118) } else { (104, 104, 110) };
                            col = mix((108, 108, 114), col, detail);
                            if pit_side {
                                col = if u > 1.84 || (u < 1.07) { (236, 236, 236) } else { scale(col, 0.88) };
                                // The box, painted on the ground.
                                let box_seg = 190.0 / SEG;
                                let lap_pos = (abs as usize % self.builder.lap_len) as f64;
                                if (lap_pos - box_seg).abs() < 1.5 && u > 1.15 && u < 1.75 {
                                    col = (240, 200, 70);
                                }
                            } else if a > 0.93 && a < 0.965 {
                                col = (232, 232, 232);
                            } else if a < 0.012 + 0.45 / hw && odd {
                                col = mix(col, (236, 236, 236), 0.85 * detail);
                            }
                            // Darker where everyone drives.
                            if (a - 0.38).abs() < 0.10 {
                                col = scale(col, 0.94);
                            }
                            if let Some((p, half_p)) = patch {
                                let e = ((u - p) / half_p).hypot(((abs as f64 + 1.0 - t) - (abs as f64 + 0.5)) * 0.3);
                                if e < 1.0 && !pit_side {
                                    col = mix(col, lt.pal.sky_mid, 0.75);
                                    if hash(x, y, (self.time * 6.0) as u32) > 0.9 {
                                        col = (235, 245, 255);
                                    }
                                }
                            }
                            if start && a < 0.93 {
                                col = check(u * 6.0, t * 3.0);
                            }
                            col
                        } else if a < 1.10 {
                            let red = (abs.div_euclid(2)) % 2 == 0;
                            let k: Rgb = if red { (216, 54, 48) } else { (238, 238, 238) };
                            mix((226, 146, 140), k, detail.max(0.15))
                        } else {
                            let g = if odd { (98, 158, 70) } else { (86, 146, 64) };
                            let g = mix((92, 152, 67), g, detail);
                            scale(g, 0.95 + 0.1 * hash(x / 2, (abs * 3 + (t * 3.0) as i64) as i32, 6) * detail)
                        };
                        mix(lt.pal.lit(col), fog_col, fog)
                    };
                    c.set(x, y, col);
                }
            }
            let has_cars = self.rivals.iter().any(|r| (r.z / SEG) as i64 == abs);
            let nearer = if has_cars { cover.clone() } else { Vec::new() };
            // Raise the skyline, and hang the track's side below it.
            for y_edge in [top.min(bottom)] {
                let (from, to) = if fut { ((px - phalf * 1.09).min(sx - half * 1.09) as i32, (px + phalf * 1.09).max(sx + half * 1.09) as i32) } else { (0, w - 1) };
                for x in from.max(0)..=to.min(w - 1) {
                    // Only as far across as the road is at this height.
                    let i = x as usize;
                    if fut {
                        let inside_far = (x as f64 - sx).abs() <= half * 1.09;
                        let edge = if inside_far {
                            y_edge
                        } else {
                            // Along the slanted edge between the two ends.
                            let (a0, a1) = if (x as f64) < sx { (sx - half * 1.09, px - phalf * 1.09) } else { (sx + half * 1.09, px + phalf * 1.09) };
                            let t = if (a1 - a0).abs() > 0.01 { ((x as f64 - a0) / (a1 - a0)).clamp(0.0, 1.0) } else { 1.0 };
                            (sy + (py - sy) * t).round() as i32
                        };
                        cover[i] = cover[i].min(edge.max(0));
                    } else {
                        cover[i] = cover[i].min(y_edge.max(0));
                    }
                }
            }
            if abs >= 0 {
                slices.push(Slice { index: abs as usize, z, x: sx, y: sy, cover: Vec::new(), nearer });
                let busy = seg.is_some_and(|s| !s.things.is_empty()) || has_cars;
                if busy {
                    if let Some(s) = slices.last_mut() {
                        s.cover = cover.clone();
                    }
                }
            }
        }

        // Things and cars, far to near.
        for (k, s) in slices.iter().enumerate().rev() {
            if s.cover.is_empty() {
                continue;
            }
            let fog = (s.z / (VIEW as f64 * SEG)).powf(1.6) * 0.92;
            let Some(seg) = self.segment(s.index) else { continue };
            for &(thing, at, seed) in &seg.things {
                let m = fx / s.z;
                let art = Art { fut, seed, lt, glow, time: self.time, laps_lit: matches!(self.stage, Stage::Racing) };
                let over = matches!(thing, Thing::Ring | Thing::Arch | Thing::Gantry);
                let (hw, tall) = thing_size(thing, half_road, seed);
                let x = s.x + if over { 0.0 } else { at * half_road * m + at.signum() * hw * m };
                draw_sprite(c, x, s.y, hw * m, tall * m, Some(&s.cover), fog, fog_col, |u, v| art.thing(thing, u, v));
            }
            for r in self.rivals.iter().filter(|r| (r.z / SEG) as usize == s.index) {
                let z = r.z - cam_z;
                if z < CAR_AHEAD * 0.35 {
                    continue;
                }
                let f = (r.z / SEG).fract();
                let x0 = if k > 0 { slices[k - 1].x } else { s.x };
                // Between the two ends of the segment.
                let near = (1.0 - f) * SEG / z;
                let (x, y) = (s.x + (x0 - s.x) * near.min(1.0), hor + (eye - self.height(r.z)) * fy / z);
                let m = fx / z;
                let half = self.half_car() * half_road * m;
                let look = Car { fut, seed: r.seed, color: CAR_COLORS[r.seed as usize % CAR_COLORS.len()], steer: ((r.want_x - r.x) * 1.5).clamp(-0.6, 0.6), push: if r.boost > 0.0 { 1.6 } else { 0.6 }, brake: false, time: self.time, lt };
                self.draw_shadow(c, x + r.x * half_road * m, y, half, Some(&s.nearer));
                let lift = if fut { half * 0.18 } else { 0.0 };
                draw_sprite(c, x + r.x * half_road * m, y - lift, half * 1.15, half * 1.7, Some(&s.nearer), fog, fog_col, |u, v| look.paint(u * 1.15, v * 1.7));
            }
        }
    }

    fn draw_shadow(&self, c: &mut Canvas, x: f64, y: f64, half: f64, cover: Option<&[i32]>) {
        let tall = (half * 0.18).max(0.5);
        let reach = half * 1.1;
        for yy in (y - tall).round() as i32..=(y + tall * 0.6).round() as i32 {
            for xx in (x - reach).round() as i32..=(x + reach).round() as i32 {
                if ((xx as f64 - x) / reach).powi(2) + ((yy as f64 - y) / (tall + 0.5)).powi(2) > 1.0 {
                    continue;
                }
                if cover.is_none_or(|k| xx >= 0 && (xx as usize) < k.len() && yy <= k[xx as usize] + tall as i32 + 1) {
                    c.blend(xx, yy, (6, 6, 14), 0.45);
                }
            }
        }
    }

    // ── The player ──────────────────────────────────────────────────

    fn draw_player(&self, c: &mut Canvas, lt: &Light) {
        let fut = self.futuristic();
        let (x, y, half) = self.car_on_screen();
        let y = y + self.hop;
        let braking = !matches!(self.stage, Stage::Grid(_)) && self.v > self.top_speed() * (1.0 - (self.bend_ahead(self.z, self.v + 20.0).abs() * 5.0).min(0.42)) + 1.0;
        let look = Car {
            fut,
            seed: 3,
            color: if fut { (64, 124, 255) } else { (44, 104, 226) },
            steer: self.steer,
            push: if self.boost > 0.0 { 1.6 } else { 0.4 + 0.6 * (self.v / self.top_speed()).min(1.0) },
            brake: braking,
            time: self.time,
            lt,
        };
        // A spin squeezes and mirrors the car, as if it turned.
        let turn = if self.spin > 0.0 { (self.spin / 1.5 * TAU * 2.0).cos() } else { 1.0 };
        let wide = half * 1.15 * (0.55 + 0.45 * turn.abs());
        self.draw_shadow(c, x, y, wide, None);
        let lift = if fut { half * 0.20 + 0.7 * (self.time * 3.1).sin() } else { 0.0 };
        if fut {
            // Engine light on the road behind.
            let col = if self.boost > 0.0 { (255, 160, 80) } else { (90, 170, 255) };
            for i in 0..(half * 1.2) as i32 {
                for y in y as i32..=(y + half * 0.22) as i32 {
                    c.blend((x - half * 0.6) as i32 + i, y, col, 0.28);
                }
            }
        }
        let lean = if fut { self.steer * 0.32 } else { 0.0 };
        draw_leaning(c, x, y - lift, wide, half * 1.7, lean, |u, v| look.paint(u * 1.15 * if turn < 0.0 { -1.0 } else { 1.0 }, v * 1.7));

        if let Pit::Stopped(left) = self.pit {
            // The crew: one at each corner, up and down with the work.
            for (i, dx) in [-1.55, -1.15, 1.15, 1.55].into_iter().enumerate() {
                let bob = ((self.time * 9.0 + i as f64 * 1.7).sin() * half * 0.06).round();
                let (px, py) = (x + dx * half, y - bob);
                let size = half * 0.30;
                draw_sprite(c, px, py, size, size * 3.4, None, 0.0, (0, 0, 0), |u, v| {
                    let col = if (u / 0.62).powi(2) + ((v - 0.86) / 0.13).powi(2) < 1.0 {
                        (250, 214, 70)
                    } else if v > 0.38 && v < 0.74 && u.abs() < 0.85 {
                        (222, 60, 56)
                    } else if v <= 0.38 && u.abs() < 0.7 && u.abs() > 0.12 {
                        (60, 66, 92)
                    } else {
                        return None;
                    };
                    Some(lt.pal.lit(col))
                });
            }
            let bar = (half * 2.0 * (1.0 - left / 2.8)) as i32;
            for i in 0..(half * 2.0) as i32 {
                c.set((x - half) as i32 + i, (y - half * 2.1) as i32, if i < bar { (120, 235, 120) } else { (50, 54, 60) });
            }
        }
    }

    fn draw_speed_lines(&self, c: &mut Canvas) {
        let (cx, cy) = (c.w as f64 * 0.5, self.horizon());
        let a = (self.boost / 1.3).clamp(0.0, 1.0);
        for i in 0..26 {
            let ang = TAU * hash(i, 1, 90);
            let run = (hash(i, 2, 90) + self.time * 2.6).fract();
            let r0 = c.w as f64 * (0.28 + 0.5 * run);
            for d in 0..(4.0 + 9.0 * run) as i32 {
                let r = r0 + d as f64;
                c.put(cx + ang.cos() * r, cy + ang.sin() * r * 0.8, (220, 240, 255), 0.55 * a * run);
            }
        }
    }

    /// Place, lap and speed, drawn as text over the picture.
    fn readout(&self, width: u16, height: u16) -> String {
        const BACK: &str = "\x1b[48;2;10;10;20m";
        let kmh = self.v * if self.futuristic() { 8.2 } else { 4.6 };
        let lap = (self.lap() + 1).min(LAPS);
        let place = format!(" {}/{} ", self.place, self.rivals.len() + 1);
        let mut out = format!(
            "\x1b[1;2H{BACK}\x1b[38;2;255;215;90m{place}\x1b[38;2;200;215;235mLAP {lap}/{LAPS} \x1b[0m"
        );
        let gauge = if width >= 50 { 12 } else { 0 };
        let full = (self.v / (self.top_speed() * 1.28) * gauge as f64) as usize;
        let bar: String = (0..gauge).map(|i| if i < full { '█' } else { '░' }).collect();
        let col = if self.boost > 0.0 { "\x1b[38;2;255;150;60m" } else { "\x1b[38;2;90;225;255m" };
        out.push_str(&format!("\x1b[{};2H{BACK}{col}{bar}\x1b[38;2;235;240;250m {:>4.0} km/h \x1b[0m", height, kmh));
        let note = match self.stage {
            Stage::Finished(_) => "FINISH",
            _ if matches!(self.pit, Pit::Stopped(_)) => "PIT STOP",
            _ => "",
        };
        if !note.is_empty() {
            let col = (width as usize - note.len() - 2) / 2 + 1;
            out.push_str(&format!("\x1b[{};{}H{BACK}\x1b[38;2;255;240;150m {note} \x1b[0m", height / 4, col));
        }
        out
    }
}

/// Black and white squares.
fn check(a: f64, b: f64) -> Rgb {
    if (a.floor() + b.floor()).rem_euclid(2.0) < 1.0 { (240, 240, 240) } else { (24, 24, 28) }
}

/// Five red lights that come on one by one and go out together.
fn draw_lights(c: &mut Canvas, left: f64) {
    let r = (c.w as f64 / 60.0).clamp(1.0, 2.4);
    let gap = r * 3.0;
    let (cx, cy) = (c.w as f64 * 0.5, c.h as f64 * 0.16);
    let (hw, hh) = (gap * 2.0 + r * 1.8, r * 1.8);
    for y in (cy - hh) as i32..=(cy + hh) as i32 {
        for x in (cx - hw) as i32..=(cx + hw) as i32 {
            c.set(x, y, (20, 20, 26));
        }
    }
    let on = ((3.4 - left) / 0.6) as i32;
    for i in 0..5 {
        let x = cx + (i - 2) as f64 * gap;
        let lit = i < on;
        if lit {
            c.disk(x, cy, r + 1.6, (255, 50, 40), 0.25);
        }
        c.disk(x, cy, r, if lit { (255, 60, 48) } else { (70, 28, 30) }, 1.0);
    }
}

// ── Sprites ─────────────────────────────────────────────────────────

/// Draw a shape standing on (x, y). `paint(u, v)` gives its colour with u
/// from -1 to 1 across and v from 0 at the foot to 1 at the top. Pixels
/// behind nearer road (`cover`) are left out.
fn draw_sprite(c: &mut Canvas, x: f64, y: f64, half: f64, tall: f64, cover: Option<&[i32]>, fog: f64, fog_col: Rgb, paint: impl Fn(f64, f64) -> Option<Rgb>) {
    if half < 0.35 || tall < 0.5 || x + half < 0.0 || x - half > c.w as f64 {
        return;
    }
    // Four samples per pixel for small and medium shapes; big ones don't need it.
    let fine = half < 40.0;
    let y1 = (y.ceil() as i32).min(c.h as i32 - 1);
    let y0 = ((y - tall).floor() as i32).max(0);
    let x0 = ((x - half).floor() as i32).max(0);
    let x1 = ((x + half).ceil() as i32).min(c.w as i32 - 1);
    for py in y0..=y1 {
        for px in x0..=x1 {
            if cover.is_some_and(|k| py > k[px as usize]) {
                continue;
            }
            let at = |ox: f64, oy: f64| {
                let (u, v) = ((px as f64 + ox - x) / half, (y - py as f64 - oy) / tall);
                if u.abs() <= 1.0 && (0.0..=1.0).contains(&v) { paint(u, v) } else { None }
            };
            blend_samples(c, px, py, fine, fog, fog_col, at);
        }
    }
}

/// Like `draw_sprite`, tilted by `lean` radians around its foot.
fn draw_leaning(c: &mut Canvas, x: f64, y: f64, half: f64, tall: f64, lean: f64, paint: impl Fn(f64, f64) -> Option<Rgb>) {
    let (co, si) = (lean.cos(), lean.sin());
    let reach = (half.hypot(tall) + 2.0) as i32;
    // Turn around a point a third of the way up.
    let my = y - tall * 0.3;
    for py in (y as i32 - reach).max(0)..=(y as i32 + reach / 2).min(c.h as i32 - 1) {
        for px in (x as i32 - reach).max(0)..=(x as i32 + reach).min(c.w as i32 - 1) {
            let at = |ox: f64, oy: f64| {
                let (dx, dy) = (px as f64 + ox - x, py as f64 + oy - my);
                let (rx, ry) = (dx * co + dy * si, dy * co - dx * si);
                let (u, v) = (rx / half, (tall * 0.3 - ry) / tall);
                if u.abs() <= 1.0 && (0.0..=1.0).contains(&v) { paint(u, v) } else { None }
            };
            blend_samples(c, px, py, true, 0.0, (0, 0, 0), at);
        }
    }
}

fn blend_samples(c: &mut Canvas, px: i32, py: i32, fine: bool, fog: f64, fog_col: Rgb, at: impl Fn(f64, f64) -> Option<Rgb>) {
    if !fine {
        if let Some(col) = at(0.5, 0.5) {
            c.set(px, py, mix(col, fog_col, fog));
        }
        return;
    }
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
        if let Some(p) = at(ox, oy) {
            r += p.0 as u32;
            g += p.1 as u32;
            b += p.2 as u32;
            n += 1;
        }
    }
    if n > 0 {
        let col = ((r / n) as u8, (g / n) as u8, (b / n) as u8);
        c.blend(px, py, mix(col, fog_col, fog), n as f64 / 4.0);
    }
}

/// A car from behind. Coordinates are in half car widths: u from -1 to 1
/// across the body, v up from the road.
struct Car<'a> {
    fut: bool,
    seed: u32,
    color: Rgb,
    steer: f64,
    /// Engine power, 0..1.6.
    push: f64,
    brake: bool,
    time: f64,
    lt: &'a Light,
}

impl Car<'_> {
    fn paint(&self, u: f64, v: f64) -> Option<Rgb> {
        if self.fut { self.hover(u, v) } else { self.racer(u, v) }
    }

    /// An open-wheel racing car.
    fn racer(&self, u: f64, v: f64) -> Option<Rgb> {
        let lit = |c: Rgb| Some(self.lt.pal.lit(c));
        let a = u.abs();
        let shift = self.steer * 0.10;
        // Rear wheels, with the tread rolling.
        if (0.60..1.0).contains(&a) && v < 0.58 {
            if v > 0.52 || a > 0.96 {
                return lit((40, 40, 46));
            }
            let tread = (v * 9.0 + self.time * 24.0 * self.push).fract() < 0.3;
            return lit(if tread { (52, 52, 58) } else { (28, 28, 34) });
        }
        // Rear wing on two posts.
        if (0.80..0.98).contains(&v) && a < 0.82 {
            return lit(if a > 0.74 { scale(self.color, 0.7) } else if v > 0.92 { mix(self.color, (255, 255, 255), 0.45) } else { self.color });
        }
        if (0.5..0.80).contains(&v) && (0.26..0.36).contains(&a) {
            return lit((70, 74, 84));
        }
        // Helmet above the body.
        let (hx, hy) = (u - shift, v - 1.10);
        if (hx / 0.20).powi(2) + (hy / 0.19).powi(2) < 1.0 {
            return lit(if hy.abs() < 0.05 { (40, 60, 100) } else if self.seed % 2 == 0 { (250, 250, 250) } else { (252, 212, 66) });
        }
        // Body and gearbox.
        if v > 0.12 && v < 0.80 && (u - shift * 0.4).abs() < 0.42 - 0.18 * (v - 0.12) {
            if v < 0.34 && a < 0.30 {
                let lamp = a < 0.10;
                return if lamp && self.brake { Some((255, 70, 60)) } else { lit(if lamp { (120, 30, 30) } else { (54, 56, 64) }) };
            }
            return lit(scale(self.color, if u < 0.0 { 1.05 } else { 0.80 }));
        }
        // Axle.
        ((0.22..0.32).contains(&v) && a < 0.62).then(|| self.lt.pal.lit((84, 88, 98)))
    }

    /// A hovercraft: wedge body, fins and glowing engines.
    fn hover(&self, u: f64, v: f64) -> Option<Rgb> {
        let night = self.lt.night;
        // Metal keeps some shine at night, from all the neon.
        let lit = |c: Rgb| Some(mix(self.lt.pal.lit(c), c, 0.62 * night));
        let a = u.abs();
        let kind = self.seed % 3;
        let engines: &[f64] = match kind {
            0 => &[0.0, 0.52],
            1 => &[0.32],
            _ => &[0.24, 0.66],
        };
        for &e in engines {
            let d = ((a - e) / 0.17).hypot((v - 0.36) / 0.15);
            if d < 1.0 {
                let flick = 0.85 + 0.15 * (self.time * 40.0 + self.seed as f64).sin();
                let hot = mix((255, 150, 60), (150, 225, 255), if self.push > 1.2 { 0.0 } else { 1.0 });
                return Some(mix((255, 255, 255), hot, (d * flick * 1.1 / self.push.max(0.5)).min(1.0)));
            }
            if d < 1.35 {
                return lit((44, 46, 62));
            }
        }
        // Fins.
        let (inner, outer, top) = match kind {
            0 => (0.74, 0.88, 0.98),
            1 => (0.56, 0.70, 0.86),
            _ => (0.84, 0.97, 0.74),
        };
        if (inner..outer).contains(&a) && v > 0.3 && v < top {
            return lit(if v > top - 0.12 { (255, 255, 255) } else { scale(self.color, if u < 0.0 { 1.0 } else { 0.78 }) });
        }
        // Canopy.
        if (u / 0.27).powi(2) + ((v - 0.60) / 0.24).powi(2) < 1.0 && v > 0.56 {
            return lit(if v > 0.72 && u < 0.05 { (214, 240, 255) } else { (54, 74, 128) });
        }
        // Body: widest low down.
        let wide = if v < 0.28 { 0.72 + v } else { 1.0 - (v - 0.28) * 1.55 };
        if v > 0.14 && v < 0.64 && a < wide {
            let stripe = kind != 1 && a < 0.08 && v > 0.5;
            let shade = (1.12 - 0.9 * (0.62 - v).max(0.0)) * if u < 0.0 { 1.0 } else { 0.82 };
            return lit(if stripe { (245, 245, 250) } else { scale(self.color, shade) });
        }
        None
    }
}

/// Half width and height of a roadside thing, in metres.
fn thing_size(t: Thing, half_road: f64, seed: u32) -> (f64, f64) {
    let r = hash(seed as i32, 1, 50);
    match t {
        Thing::Tree => (2.6 + 1.4 * r, 7.0 + 4.0 * r),
        Thing::Pine => (2.0 + r, 8.0 + 6.0 * r),
        Thing::Billboard => (4.6, 6.4),
        Thing::Stand => (6.5, 8.5),
        Thing::Arrow => (1.3, 2.6),
        // Towers stand on the city far below, so only their tops show.
        Thing::Tower => (5.0 + 5.0 * r, 14.0 + 46.0 * hash(seed as i32, 2, 50).powi(2)),
        Thing::Holo => (3.8, 8.0),
        Thing::Ring => (half_road * 1.35, half_road * 2.3),
        Thing::Arch => (half_road * 1.42, half_road * 1.25),
        Thing::Gantry => (half_road * 1.25, 9.0),
    }
}

struct Art<'a> {
    fut: bool,
    seed: u32,
    lt: &'a Light,
    glow: Rgb,
    time: f64,
    laps_lit: bool,
}

impl Art<'_> {
    fn thing(&self, t: Thing, u: f64, v: f64) -> Option<Rgb> {
        let lit = |c: Rgb| Some(self.lt.pal.lit(c));
        let night = self.lt.night;
        let s = self.seed as i32;
        let a = u.abs();
        match t {
            Thing::Tree => {
                // A few round puffs of leaves on a trunk.
                for (cx, cy, r) in [(-0.38, 0.55, 0.30), (0.40, 0.52, 0.28), (0.0, 0.76, 0.26), (0.0, 0.50, 0.30)] {
                    let d = ((u - cx) * 0.62).hypot(v - cy) / r;
                    if d < 1.0 {
                        let leaf = mix((64, 132, 58), (106, 164, 62), hash(s, 3, 51));
                        let light = 0.72 + 0.42 * (v - cy) / r - 0.22 * (u - cx);
                        return lit(scale(leaf, light + 0.16 * hash((u * 9.0) as i32, (v * 14.0) as i32, 52)));
                    }
                }
                (a < 0.10 && v < 0.45).then(|| self.lt.pal.lit((112, 82, 56)))
            }
            Thing::Pine => {
                let tier = ((1.0 - v) * 4.0).fract();
                if v > 0.12 && a < (1.0 - v) * 0.75 + 0.22 * tier {
                    return lit(scale((52, 112, 72), 0.72 + 0.35 * tier - 0.2 * u));
                }
                (a < 0.10 && v <= 0.12).then(|| self.lt.pal.lit((104, 76, 54)))
            }
            Thing::Billboard => {
                if v < 0.36 {
                    return ((a - 0.68).abs() < 0.06).then(|| self.lt.pal.lit((96, 92, 92)));
                }
                if a > 0.96 || !(0.39..0.97).contains(&v) {
                    return lit((232, 230, 224));
                }
                // Made-up adverts: bold shapes in two colours.
                let (p, q) = (CAR_COLORS[s as usize % 8], CAR_COLORS[(s as usize / 8 + 3) % 8]);
                let (x, y) = (u, (v - 0.68) / 0.29);
                let on = match s % 5 {
                    0 => (x * 1.5).hypot(y) < 0.72 && (x * 1.5).hypot(y) > 0.36,
                    1 => (x * 2.4 + y * 0.8).rem_euclid(1.0) < 0.5,
                    2 => (x * 1.4).abs() + y.abs() < 0.8,
                    3 => y.abs() < 0.28 || (x + 0.5).abs() < 0.12,
                    _ => (x * 3.0).floor().rem_euclid(2.0) == ((y * 1.5).floor()).rem_euclid(2.0),
                };
                let col = if on { p } else { mix(q, (30, 32, 60), 0.55) };
                Some(mix(self.lt.pal.lit(col), col, 0.55 * night))
            }
            Thing::Stand => {
                if v > 0.90 {
                    return lit((214, 74, 66)); // roof
                }
                if v > 0.72 {
                    return (a > 0.94).then(|| self.lt.pal.lit((150, 150, 158)));
                }
                if v < 0.16 {
                    return lit((178, 180, 188));
                }
                // The crowd, each row of seats a little shuffled, waving.
                let (cx, cy) = ((u * 12.0).floor() as i32, (v * 16.0).floor() as i32);
                let wave = hash(cx, cy, (self.time * 4.0) as u32 + 7) > 0.86;
                let col = CAR_COLORS[(hash(cx + s, cy, 53) * 8.0) as usize % 8];
                lit(if wave { (255, 244, 220) } else { scale(col, 0.62 + 0.25 * hash(cx, cy, 54)) })
            }
            Thing::Arrow => {
                if v < 0.35 {
                    return (a < 0.10).then(|| self.lt.pal.lit((120, 120, 126)));
                }
                let dir = if self.seed == 1 { 1.0 } else { -1.0 };
                let y = (v - 0.675) / 0.325;
                let k = (u * dir * 1.1 + y.abs() * 0.7 + 4.0).rem_euclid(1.0);
                let col = if k < 0.5 { (232, 52, 46) } else { (246, 244, 240) };
                Some(mix(self.lt.pal.lit(col), col, 0.4 * night))
            }
            Thing::Tower => {
                let step = if v > 0.8 { 0.62 } else { 1.0 };
                if a > step {
                    return None;
                }
                let neon = NEON[s as usize % NEON.len()];
                if v > 0.985 || (v > 0.8 && a > step - 0.10) || (s % 3 == 0 && (u - 0.72).abs() < 0.07) {
                    return Some(mix(self.lt.pal.lit(neon), neon, night));
                }
                let body = mix(self.lt.pal.lit((112, 122, 158)), (24, 22, 50), 0.85 * night);
                let (wx, wy) = (u * 4.0 + 9.0, v * (14.0 + 10.0 * hash(s, 2, 50)));
                let pane = wx.fract() > 0.3 && wy.fract() > 0.45;
                if pane && hash(wx as i32, wy as i32, self.seed) > 0.45 {
                    let w = if hash(wx as i32, wy as i32, self.seed + 1) > 0.7 { neon } else { (255, 224, 160) };
                    return Some(mix(body, w, 0.20 + 0.60 * night));
                }
                Some(scale(body, if u < -0.6 { 1.25 } else { 1.0 }))
            }
            Thing::Holo => {
                if v < 0.30 {
                    return (a < 0.05).then_some((90, 96, 130));
                }
                let neon = NEON[(s as usize + 2) % NEON.len()];
                let (x, y) = (u, (v - 0.65) / 0.35);
                if a > 0.93 || y.abs() > 0.94 {
                    return Some(neon);
                }
                // A scrolling pattern of made-up signs.
                let on = match s % 3 {
                    0 => (y * 3.0 + x.abs() * 1.6 - self.time * 1.8).rem_euclid(1.6) < 0.7,
                    1 => ((x * 1.2).hypot(y) * 3.0 - self.time * 1.5).rem_euclid(1.0) < 0.45,
                    _ => hash((x * 4.0).floor() as i32, ((y + self.time * 0.4) * 5.0).floor() as i32, self.seed) > 0.5,
                };
                Some(if on { mix(neon, (255, 255, 255), 0.25) } else { mix((14, 12, 34), neon, 0.18) })
            }
            Thing::Ring => {
                // A hoop round the track: its centre a bit above the road.
                let d = u.hypot((v - 0.40) / 0.60);
                let beat = 0.6 + 0.4 * (self.time * 6.0 - self.seed as f64).sin();
                if (0.88..1.0).contains(&d) {
                    return Some(mix(scale(self.glow, 0.7), (255, 255, 255), 0.45 * beat));
                }
                None
            }
            Thing::Arch => {
                // One rib of a tunnel, with the wall behind it.
                let d = if v < 0.25 { a } else { a.hypot((v - 0.25) / 0.75) };
                if (0.80..1.0).contains(&d) {
                    let col = NEON[(self.seed / 4) as usize % NEON.len()];
                    let run = (self.seed as f64 * 0.7 - self.time * 5.0).sin() > 0.0;
                    let lamp = (0.80..0.88).contains(&d);
                    return Some(if lamp { scale(col, if run { 1.0 } else { 0.5 }) } else { (26, 28, 58) });
                }
                None
            }
            Thing::Gantry => {
                if a > 0.94 {
                    return if self.fut { Some(scale(self.glow, 0.8)) } else { lit((190, 192, 200)) };
                }
                if v > 0.74 {
                    if !(0.78..0.97).contains(&v) {
                        return Some(if self.fut { self.glow } else { (222, 60, 56) });
                    }
                    let green = self.laps_lit && a < 0.08;
                    return Some(if green { (110, 240, 130) } else { check(u * 14.0, (v - 0.78) * 16.0) });
                }
                None
            }
        }
    }
}
