// ===== src/modes/clock_tower.rs =====
//
// ClockTowerMode
//
// A town clock that shows the real time, with its works on view. Three big
// wheels do the counting, and each only moves when its hand does:
//
//   - the seconds wheel ticks once a second and goes round once a minute,
//   - the minutes wheel ticks once a minute and goes round once an hour,
//   - the hours wheel ticks once an hour and goes round twice a day.
//
// Small wheels between them spin when the one they drive ticks. On the
// hour the bell rings, the birds fly up and the figures come out. Outside,
// it is as light or as dark as it is where you are.
//
// Two views: the tower over its town, and the works close up.
//
// The wheels are not animated by hand: every angle comes from the time of
// day (see `ticked`), so they can never drift away from the hands.

use crate::clock;
use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{Canvas, Cloud, Layer, Light, Rgb, add, blank, drift_clouds, hash, light_at, make_clouds, mix, paint_clouds, paint_day_sky, paint_night_stars, scale, smoothstep, vnoise1};
use crate::sprite::Sprite;
use rand::RngExt;
use std::f64::consts::{PI, TAU};

const VIEWS: &[&str] = &["Tower", "Clockwork", "Switch"];
const CLOCKS: &[&str] = &["Your time", "Fast (an hour a minute)"];
const FIGURES: &[&str] = &["Every hour", "Every 15 minutes", "Off"];
/// How long the figures stay out, in seconds.
const PARADE: f64 = 34.0;
const DAY: f64 = 86_400.0;

const BRASS: Rgb = (214, 164, 74);
const STEEL: Rgb = (150, 160, 176);
const COPPER: Rgb = (204, 112, 72);
const BRONZE: Rgb = (150, 108, 62);

struct Bird {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    seed: f64,
}

pub struct ClockTowerMode {
    speed: f64,
    time: f64,
    /// Seconds since midnight on the clock.
    now: f64,
    dims: (usize, usize, usize),
    clouds: Vec<Cloud>,
    birds: Vec<Bird>,
    /// How long ago the figures came out, if they are out.
    parade: Option<f64>,
    /// Bell strokes still to come, and the time since the last one.
    strokes: u32,
    since_stroke: f64,
    /// How hard the bell is still swinging.
    swing: f64,
    last_quarter: Option<i64>,
    view_now: usize,
    view_timer: f64,
    fade: f64,

    view: usize,
    clock: usize,
    figures: usize,
    digits: bool,
    full_day: bool,
}

impl ClockTowerMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            now: clock::seconds_today(),
            dims: (0, 0, 1),
            clouds: Vec::new(),
            birds: Vec::new(),
            parade: None,
            strokes: 0,
            since_stroke: 9.0,
            swing: 0.0,
            last_quarter: None,
            view_now: 0,
            view_timer: 0.0,
            fade: 1.0,
            view: 0,
            clock: 0,
            figures: 0,
            digits: true,
            full_day: false,
        }
    }

    /// The clock struck a quarter: 0 is the full hour.
    fn strike(&mut self, quarter: i64) {
        let hour = ((self.now / 3600.0) as u32) % 12;
        let full = quarter == 0;
        self.strokes = if full { if hour == 0 { 12 } else { hour } } else { 1 };
        self.since_stroke = 9.0;
        if (full && self.figures == 0) || self.figures == 1 {
            self.parade = Some(0.0);
        }
        if full {
            // Off fly the birds from the roof.
            let mut rng = rand::rng();
            let (w, h) = (self.dims.0 as f64, self.dims.1 as f64);
            for _ in 0..14 {
                let side = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
                self.birds.push(Bird {
                    x: w / 2.0 + side * rng.random_range(2.0..12.0),
                    y: h * rng.random_range(0.12..0.28),
                    vx: side * rng.random_range(9.0..20.0),
                    vy: rng.random_range(-9.0..-2.0),
                    seed: rng.random_range(0.0..TAU),
                });
            }
        }
    }
}

/// How far a wheel or hand has turned that moves one step every `every`
/// seconds: it stands still, then swings to the next step with a small
/// bounce. The answer is in steps.
fn ticked(now: f64, every: f64, takes: f64) -> f64 {
    let step = (now / every).floor();
    let t = (now - step * every) / takes;
    if t >= 1.0 {
        return step;
    }
    // Overshoots a little and settles.
    step - 1.0 + 1.0 - (1.0 - t).powi(3) * (1.0 - t * 4.2)
}

/// Where the light of the day is at this time: `light_at`'s cycle, with
/// the sun up from about six to about seven in the evening.
fn day_phase(now: f64) -> f64 {
    const MAP: &[(f64, f64)] = &[(0.0, 0.77), (4.5, 0.92), (6.2, 1.0), (8.0, 1.09), (16.5, 1.42), (19.0, 1.52), (20.8, 1.62), (24.0, 1.77)];
    let hour = now / 3600.0;
    let i = MAP.windows(2).position(|m| hour <= m[1].0).unwrap_or(MAP.len() - 2);
    let (a, b) = (MAP[i], MAP[i + 1]);
    (a.1 + (b.1 - a.1) * (hour - a.0) / (b.0 - a.0)).rem_euclid(1.0)
}

impl Mode for ClockTowerMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        let k = (height as usize * 2 / 90).max(1);
        let (w, h) = ((width as usize).div_ceil(k).max(1), (height as usize * 2).div_ceil(k).max(2));
        if self.dims != (w, h, k) {
            self.dims = (w, h, k);
            self.clouds = make_clouds(w, (h as f64 * 0.7) as i32);
            self.birds.clear();
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        self.now = if self.clock == 1 { (self.now + dt * 60.0).rem_euclid(DAY) } else { clock::seconds_today() };
        drift_clouds(&mut self.clouds, dt, 1.0, w, (h as f64 * 0.7) as i32);

        let quarter = (self.now / 900.0).floor() as i64;
        if self.last_quarter.is_some_and(|q| q != quarter) {
            self.strike(quarter % 4);
        }
        self.last_quarter = Some(quarter);

        // The bell.
        self.since_stroke += dt;
        self.swing = (self.swing - dt * 0.35).max(0.0);
        let pause = if self.clock == 1 { 1.0 } else { 1.9 };
        if self.strokes > 0 && self.since_stroke > pause {
            self.strokes -= 1;
            self.since_stroke = 0.0;
            self.swing = 1.0;
        }
        if let Some(p) = &mut self.parade {
            *p += dt;
            if *p > PARADE {
                self.parade = None;
            }
        }
        for b in &mut self.birds {
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            b.vy += (1.0 - b.vy * 0.3 + (self.time * 1.4 + b.seed).sin() * 2.0) * dt;
        }
        self.birds.retain(|b| b.x > -6.0 && b.x < w as f64 + 6.0 && b.y > -6.0);

        // Switching between the views, with a short fade.
        let want = match self.view {
            2 => {
                self.view_timer += dt;
                usize::from(self.view_timer % 60.0 > 30.0 && self.parade.is_none())
            }
            v => v,
        };
        if want != self.view_now {
            self.fade -= dt * 2.5;
            if self.fade <= 0.0 {
                self.view_now = want;
                self.fade = 0.0;
            }
        } else {
            self.fade = (self.fade + dt * 2.5).min(1.0);
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let (cols, rows) = (width as usize, height as usize);
        let (w, h, k) = self.dims;
        if w == 0 || cols.div_ceil(k).max(1) != w || (rows * 2).div_ceil(k).max(2) != h {
            return blank(cols, rows);
        }
        let mut c = if self.view_now == 0 { self.paint_tower() } else { self.paint_works() };
        if self.fade < 1.0 {
            for p in &mut c.pix {
                *p = scale(*p, self.fade);
            }
        }
        c.enlarged(k, cols, rows * 2).to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("view", "View", VIEWS, self.view),
            Param::choice("clock", "Clock", CLOCKS, self.clock),
            Param::choice("figures", "Figures come out", FIGURES, self.figures),
            Param::toggle("digits", "Show the time in numbers", self.digits),
            Param::toggle("full", "24-hour numbers", self.full_day),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        match id {
            "view" => self.view = (v as usize).min(VIEWS.len() - 1),
            "clock" => {
                self.clock = (v as usize).min(CLOCKS.len() - 1);
                self.now = clock::seconds_today();
                self.last_quarter = None;
            }
            "figures" => self.figures = (v as usize).min(FIGURES.len() - 1),
            "digits" => self.digits = v >= 0.5,
            "full" => self.full_day = v >= 0.5,
            _ => {}
        }
    }
}

// ── The works ───────────────────────────────────────────────────────

/// How far each part has turned, in radians.
struct Turns {
    second: f64,
    minute: f64,
    hour: f64,
    /// The hands. The hour hand creeps, as on a real clock.
    second_hand: f64,
    minute_hand: f64,
    hour_hand: f64,
}

struct Wheel {
    x: f64,
    y: f64,
    r: f64,
    teeth: u32,
    turn: f64,
    color: Rgb,
    spokes: u32,
    /// One tooth is painted, so a turn can be followed.
    mark: Option<Rgb>,
}

impl Wheel {
    /// A smaller wheel turned by this one, touching it on the side that
    /// lies at `angle` (0 right, then clockwise). Teeth of the same size, so
    /// it turns the other way and faster.
    fn meshed(&self, r: f64, angle: f64, color: Rgb) -> Wheel {
        let teeth = ((self.teeth as f64 * r / self.r).round() as u32).max(7);
        let ratio = self.teeth as f64 / teeth as f64;
        let depth = (r * 0.12).clamp(1.0, 2.4);
        let apart = self.r + r - depth * 0.8;
        // Where the two touch, a tooth of one has to meet a gap of the other.
        let here = angle + PI / 2.0;
        let there = here + PI;
        let turn = there + (here - self.turn) * ratio + PI / teeth as f64;
        Wheel { x: self.x + angle.cos() * apart, y: self.y + angle.sin() * apart, r, teeth, turn, color, spokes: if r > 6.0 { 4 } else { 3 }, mark: None }
    }
}

impl ClockTowerMode {
    fn turns(&self) -> Turns {
        // In fast time a second is over in a blink, so those just run.
        let fast = self.clock == 1;
        let second = if fast { self.now } else { ticked(self.now, 1.0, 0.34) } * TAU / 60.0;
        let minute = ticked(self.now, 60.0, if fast { 24.0 } else { 0.9 }) * TAU / 60.0;
        let hour = ticked(self.now, 3600.0, if fast { 150.0 } else { 2.6 }) * TAU / 12.0;
        Turns { second, minute, hour, second_hand: second, minute_hand: minute, hour_hand: self.now / 43_200.0 * TAU }
    }

    fn wheel(&self, c: &mut Canvas, g: &Wheel, light: &dyn Fn(Rgb) -> Rgb) {
        let reach = g.r + 2.0;
        let depth = (g.r * 0.12).clamp(1.0, 2.4);
        let rim = (g.r * 0.17).max(1.4);
        let hub = (g.r * 0.17).max(1.2);
        for y in (g.y - reach).floor() as i32..=(g.y + reach).ceil() as i32 {
            for x in (g.x - reach).floor() as i32..=(g.x + reach).ceil() as i32 {
                let (dx, dy) = (x as f64 - g.x, y as f64 - g.y);
                let d = (dx * dx + dy * dy).sqrt();
                if d > g.r + 1.0 {
                    continue;
                }
                let a = dx.atan2(-dy) - g.turn;
                // Teeth stick out where this wave is high.
                let wave = (a * g.teeth as f64).cos();
                let edge = g.r - depth * 0.5 + depth * 0.5 * (wave * 2.6).clamp(-1.0, 1.0);
                let cover = (edge - d + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let ring = d > g.r - depth - rim;
                // The nearest spoke, as a distance sideways from it.
                let part = TAU / g.spokes as f64;
                let off = (a + part / 2.0).rem_euclid(part) - part / 2.0;
                let wide = (g.r * 0.075).max(0.55) * (1.25 - 0.45 * d / g.r);
                let spoke = (off.sin() * d).abs() < wide && off.cos() > 0.0;
                if !(ring || spoke || d < hub) {
                    continue;
                }
                // Light from the upper left, with a lathe-turned sheen.
                let slope = if d > 0.1 { (-dx * 0.6 - dy * 0.8) / d } else { 0.0 };
                let mut k = 0.86 + 0.20 * slope;
                if ring {
                    let into = (g.r - depth - d) / rim;
                    k *= if into < 0.0 { 0.92 } else { 1.12 - 0.30 * into };
                    k += 0.13 * (2.0 * dy.atan2(dx) + 0.9).cos().max(0.0);
                }
                let mut col = scale(g.color, k);
                if let Some(m) = g.mark {
                    let from_top = a.rem_euclid(TAU).min(TAU - a.rem_euclid(TAU));
                    if from_top * d < (g.r * 0.10).max(1.0) && d > hub {
                        col = scale(m, 0.8 + 0.3 * k);
                    }
                }
                if d < hub * 0.45 {
                    col = scale(g.color, 0.42);
                }
                c.blend(x, y, light(col), cover);
            }
        }
    }

    /// The dial with its hands. `glow` lights it from behind.
    fn face(&self, c: &mut Canvas, x: f64, y: f64, r: f64, t: &Turns, light: &dyn Fn(Rgb) -> Rgb, glow: f64, open: bool) {
        let rim = (r * 0.11).max(1.0);
        let n = (r + 1.0).ceil() as i32;
        for py in y as i32 - n..=y as i32 + n {
            for px in x as i32 - n..=x as i32 + n {
                let (dx, dy) = (px as f64 - x, py as f64 - y);
                let d = (dx * dx + dy * dy).sqrt();
                let cover = (r - d + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                if d > r - rim {
                    let slope = (-dx * 0.6 - dy * 0.8) / d;
                    c.blend(px, py, light(scale(BRASS, 0.80 + 0.35 * slope)), cover);
                    continue;
                }
                // An open dial only has a ring for the numbers.
                if open && d < r * 0.66 {
                    c.blend(px, py, light((44, 38, 44)), 0.18);
                    continue;
                }
                let paper = mix(light((238, 230, 206)), (255, 232, 172), glow);
                c.set(px, py, scale(paper, 1.0 - 0.10 * (d / r).powi(3)));
            }
        }
        // Marks for the hours, longer at the quarters.
        for i in 0..60 {
            let a = i as f64 * TAU / 60.0;
            let hour = i % 5 == 0;
            if !hour && r < 24.0 {
                continue;
            }
            let long = if i % 15 == 0 { 0.20 } else if hour { 0.13 } else { 0.03 };
            let ink = mix(light((46, 40, 48)), (52, 38, 34), glow);
            let steps = (r * long).max(1.0) as i32 + i32::from(hour);
            let out = r - rim - 1.2;
            for s in 0..steps {
                let q = out - s as f64;
                c.put(x + a.sin() * q, y - a.cos() * q, ink, if hour { 0.95 } else { 0.5 });
                if i % 15 == 0 && r > 15.0 {
                    c.put(x + a.sin() * q + a.cos(), y - a.cos() * q + a.sin(), ink, 0.9);
                }
            }
        }
        let dark = mix(light((40, 36, 50)), (34, 26, 30), glow);
        if open {
            // Over the works, pale hands with a dark edge read best.
            hand(c, x, y, t.hour_hand, r * 0.54, (r * 0.085).max(1.0) + 1.0, (20, 18, 26));
            hand(c, x, y, t.minute_hand, r * 0.80, (r * 0.055).max(0.8) + 1.0, (20, 18, 26));
            hand(c, x, y, t.hour_hand, r * 0.54, (r * 0.085).max(1.0), light((244, 238, 222)));
            hand(c, x, y, t.minute_hand, r * 0.80, (r * 0.055).max(0.8), light((244, 238, 222)));
        } else {
            hand(c, x, y, t.hour_hand, r * 0.50, (r * 0.09).max(0.8), dark);
            hand(c, x, y, t.minute_hand, r * 0.76, (r * 0.055).max(0.6), dark);
        }
        if r >= 9.0 {
            hand(c, x, y, t.second_hand, r * 0.80, 0.45, (222, 58, 48));
            hand(c, x, y, t.second_hand + PI, r * 0.18, 0.9, (222, 58, 48));
        }
        c.disk(x, y, (r * 0.07).max(0.6), light(BRASS), 1.0);
    }

    fn pendulum(&self) -> f64 {
        // One swing each way every two seconds, in step with the ticking.
        let beat = if self.clock == 1 { self.time } else { self.now };
        (beat * PI + PI / 2.0).sin()
    }

    /// The time as text, like "9:41:07".
    fn label(&self) -> String {
        let s = self.now as u32;
        let (h, m, s) = (s / 3600 % 24, s / 60 % 60, s % 60);
        if self.full_day { format!("{h:02}:{m:02}:{s:02}") } else { format!("{}:{m:02}:{s:02}", if h % 12 == 0 { 12 } else { h % 12 }) }
    }

    // ── View 2: the works close up ──────────────────────────────────

    fn paint_works(&self) -> Canvas {
        let (w, h, _) = self.dims;
        let (wf, hf) = (w as f64, h as f64);
        let t = self.turns();
        let lt = light_at(day_phase(self.now), 0.0);
        let (cx, cy) = (wf / 2.0, hf * 0.46);
        let r = (hf * 0.40).min(wf * 0.40);

        // A brick room, lit by the dial and by lamps on the wall.
        let mut room = Layer::new(w, h);
        let day = mix(lt.pal.sky_hor, (255, 226, 170), lt.night * 0.9);
        let lamps = [cx - r * 1.14, cx + r * 1.14];
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let row = y.div_euclid(4);
                let shift = if row % 2 == 0 { 0 } else { 5 };
                let joint = y.rem_euclid(4) == 0 || (x + shift).rem_euclid(10) == 0;
                let tone = 0.86 + 0.25 * hash((x + shift).div_euclid(10), row, 101);
                let brick = scale(if joint { (40, 32, 36) } else { (74, 52, 50) }, tone);
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                let near = (1.0 - (dx * dx + dy * dy).sqrt() / (r * 2.6)).max(0.0);
                let mut col = add(scale(brick, 0.42 + 0.35 * near), day, 0.12 * near * near);
                for lx in lamps {
                    let d = ((x as f64 - lx).powi(2) + (y as f64 - hf * 0.10).powi(2)).sqrt() / (hf * 0.8);
                    col = add(col, (255, 176, 90), 0.22 * (1.0 - d).max(0.0).powi(2));
                }
                room.set(x, y, col);
            }
        }
        let mut c = Canvas::from_layer(&room);
        for lx in lamps {
            let y = hf * 0.10;
            c.disk(lx, y, 1.6, (255, 226, 160), 1.0);
            c.put(lx, y - 3.0, (70, 62, 60), 1.0);
            c.put(lx, y - 2.0, (70, 62, 60), 1.0);
        }
        let light = |p: Rgb| p;

        // The three that count, meshing with small ones in between. On a
        // narrow screen they all sit behind the dial.
        let roomy = wf > r * 4.2;
        let big = r * 0.62;
        let mut wheels: Vec<Wheel> = Vec::new();
        let main = |x: f64, y: f64, r: f64, teeth: u32, turn: f64, color: Rgb, spokes: u32, mark: Rgb| Wheel { x, y, r, teeth, turn, color, spokes, mark: Some(mark) };
        const RED: Rgb = (236, 66, 52);
        const BLUE: Rgb = (70, 130, 226);
        const GREEN: Rgb = (92, 196, 110);
        if roomy {
            let side = (r * 1.72).min(wf / 2.0 - big - 1.0);
            let sec = main(cx - side, cy - r * 0.16, big, 24, t.second, COPPER, 5, RED);
            let min = main(cx + side, cy - r * 0.50, r * 0.48, 20, t.minute, BRASS, 6, BLUE);
            let hour = main(cx + side, cy + r * 0.64, r * 0.40, 16, t.hour, STEEL, 6, GREEN);
            // Small ones, each touching the wheel that turns it.
            let a = sec.meshed(r * 0.27, 0.95, STEEL);
            let b = a.meshed(r * 0.20, 2.75, BRONZE);
            let link = min.meshed(r * 0.20, 2.00, COPPER);
            let last = link.meshed(r * 0.13, 2.70, BRONZE);
            // And a pair behind the dial that runs with the seconds.
            let slow = Wheel { x: cx - r * 0.18, y: cy + r * 0.12, r: r * 0.42, teeth: 20, turn: -t.second * 2.0, color: BRONZE, spokes: 5, mark: None };
            let quick = slow.meshed(r * 0.24, -0.62, scale(STEEL, 0.85));
            wheels.extend([slow, quick, b, a, last, link, sec, min, hour]);
        } else {
            wheels.push(main(cx - r * 0.26, cy - r * 0.20, r * 0.38, 18, t.second, COPPER, 5, RED));
            wheels.push(main(cx + r * 0.32, cy - r * 0.08, r * 0.29, 16, t.minute, BRASS, 5, BLUE));
            wheels.push(main(cx - r * 0.02, cy + r * 0.36, r * 0.24, 12, t.hour, STEEL, 4, GREEN));
        }
        for g in &wheels {
            // A shadow on whatever is behind.
            shadow(&mut c, g.x + 1.5, g.y + 2.0, g.r);
            self.wheel(&mut c, g, &light);
        }
        self.face(&mut c, cx, cy, r, &t, &light, 0.12 + 0.25 * lt.night, true);

        if roomy {
            for (g, name) in wheels[wheels.len() - 3..].iter().zip(["SEC", "MIN", "HOUR"]) {
                plate(&mut c, g.x, g.y, name);
            }
        }
        if self.digits && hf >= 30.0 {
            digits(&mut c, &self.label(), cx, hf - 8.0);
        }
        c
    }

    // ── View 1: the tower over its town ─────────────────────────────

    fn paint_tower(&self) -> Canvas {
        let (w, h, _) = self.dims;
        let (wf, hf) = (w as f64, h as f64);
        let t = self.turns();
        let lt = light_at(day_phase(self.now), 0.0);
        let mut sky = Layer::new(w, h);
        let land = (hf * 0.86) as i32;
        paint_day_sky(&mut sky, land.max(1), &lt, 1.0);
        for y in land.max(0)..h as i32 {
            for x in 0..w as i32 {
                sky.set(x, y, lt.pal.lit((84, 118, 74)));
            }
        }
        let mut c = Canvas::from_layer(&sky);
        paint_night_stars(&mut c, land, self.time, lt.night);
        paint_clouds(&mut c, &self.clouds, land, &lt.pal);
        self.paint_town(&mut c, &lt);

        let lit = |p: Rgb| {
            // Floodlights at the foot keep the tower from going dark.
            let day = lt.pal.lit(p);
            mix(day, scale(mix(p, (255, 214, 150), 0.18), 0.62), lt.night * 0.75)
        };
        let cx = (wf / 2.0).floor();
        // Half the tower's width; everything else follows from it.
        let half = (hf * 0.215).min(wf * 0.30).max(3.0).round();
        let body_top = (hf * 0.245).round();
        let face_r = (half * 0.80).min(hf * 0.145);
        let face_y = (body_top + face_r + 2.0).round();
        let ledge = (face_y + face_r + 5.0).round();
        let base = hf - 2.0;

        // The spire and the open bell room under it.
        let bell_top = (hf * 0.115).round();
        for y in 1..bell_top as i32 {
            let q = y as f64 / bell_top;
            let reach = half * (0.06 + 0.98 * q.powf(1.35));
            for x in (cx - reach).round() as i32..=(cx + reach).round() as i32 {
                let side = (x as f64 - cx) / reach.max(1.0);
                let tile = if (y + (x + y / 2) % 3) % 3 == 0 { 0.86 } else { 1.0 };
                c.set(x, y, lit(scale((70, 112, 110), (1.05 - 0.35 * side) * tile)));
            }
        }
        c.put(cx, 0.0, lit(BRASS), 1.0);
        let bell_floor = body_top;
        for y in bell_top as i32..bell_floor as i32 {
            for x in (cx - half * 0.86) as i32..=(cx + half * 0.86) as i32 {
                let side = (x as f64 - cx) / (half * 0.86);
                let pillar = side.abs() > 0.80 || (side.abs() - 0.42).abs() < 0.07;
                if pillar || y == bell_top as i32 {
                    c.set(x, y, lit(scale((198, 184, 160), 1.05 - 0.20 * side)));
                } else {
                    c.blend(x, y, mix((40, 34, 44), (255, 190, 100), 0.30 * lt.night), 0.62);
                }
            }
        }
        let lean = self.swing * (self.since_stroke * 5.2).sin() * 0.30;
        self.bell(&mut c, cx, bell_top + 1.0, (bell_floor - bell_top - 2.0).max(2.0), lean, &lit);

        // Stone walls, with the front cut away below the clock.
        let cut_top = ledge + 2.0;
        let cut_low = (base - hf * 0.055).round();
        for y in body_top as i32..=base as i32 {
            let grow = if (y as f64) < body_top + 2.0 || (y as f64 - ledge).abs() < 1.0 { 2.0 } else if y as f64 > base - 3.0 { 1.0 } else { 0.0 };
            let reach = half + grow;
            for x in (cx - reach) as i32..=(cx + reach) as i32 {
                let side = (x as f64 - cx) / reach;
                let inside = side.abs() < 0.84 && y as f64 > cut_top && (y as f64) < cut_low;
                if inside {
                    let glow = 1.0 - (y as f64 - cut_top) / (cut_low - cut_top).max(1.0);
                    let joint = y % 3 == 0 || (x + y / 3 % 2 * 3) % 6 == 0;
                    let wall = if joint { (42, 32, 34) } else { (56, 42, 42) };
                    // Lamplight inside, day and night.
                    c.set(x, y, add(wall, (255, 170, 84), 0.10 + 0.13 * glow));
                    continue;
                }
                let row = y.div_euclid(3);
                let joint = y.rem_euclid(3) == 0 || (x + row % 2 * 3).rem_euclid(7) == 0;
                let tone = 0.94 + 0.12 * hash((x + row % 2 * 3).div_euclid(7), row, 102);
                let stone = scale((190, 176, 152), tone * (1.06 - 0.24 * side) * if joint { 0.86 } else { 1.0 } * if grow > 0.0 { 1.10 } else { 1.0 });
                c.set(x, y, lit(stone));
            }
        }
        let glow = lt.night;
        if glow > 0.05 {
            let n = face_r * 2.1;
            for y in (face_y - n) as i32..=(face_y + n) as i32 {
                for x in (cx - n) as i32..=(cx + n) as i32 {
                    let d = ((x as f64 - cx).powi(2) + (y as f64 - face_y).powi(2)).sqrt() / n;
                    c.glow(x, y, (255, 206, 120), 0.32 * glow * (1.0 - d).max(0.0).powi(2));
                }
            }
        }
        self.face(&mut c, cx, face_y, face_r, &t, &lit, glow * 0.92, false);

        // The three wheels in the cut-away room.
        let room_h = cut_low - cut_top;
        if room_h > 8.0 && half > 6.0 {
            let warm = |p: Rgb| scale(p, 0.96);
            let r1 = (half * 0.42).min(room_h * 0.40);
            let (r2, r3) = (r1 * 0.80, r1 * 0.62);
            let sx = cx - half * 0.36;
            let sy = cut_top + r1 + 1.0;
            let mx = sx + r1 + r2 * 0.74;
            let my = sy + r2 * 0.78;
            let hx = sx + r3 * 0.10;
            let hy = (sy + r1 + r3 * 0.80).min(cut_low - r3);
            // A pendulum behind them, on the right.
            let a = self.pendulum() * 0.30;
            let (px, long) = (cx + half * 0.55, room_h * 0.84);
            rod(&mut c, px, cut_top, px + a.sin() * long, cut_top + a.cos() * long, 0.4, (132, 108, 76));
            c.disk(px + a.sin() * long, cut_top + a.cos() * long, (half * 0.10).max(1.3), BRASS, 1.0);
            for g in [
                Wheel { x: hx, y: hy, r: r3, teeth: 12, turn: t.hour, color: STEEL, spokes: 4, mark: Some((92, 206, 116)) },
                Wheel { x: mx, y: my, r: r2, teeth: 16, turn: t.minute, color: BRASS, spokes: 5, mark: Some((74, 140, 240)) },
                Wheel { x: sx, y: sy, r: r1, teeth: 18, turn: t.second, color: COPPER, spokes: 5, mark: Some((244, 70, 54)) },
            ] {
                shadow(&mut c, g.x + 1.0, g.y + 1.0, g.r);
                self.wheel(&mut c, &g, &warm);
            }
        }

        self.paint_parade(&mut c, cx, half, ledge, &lit);
        for b in &self.birds {
            let flap = (self.time * 13.0 + b.seed).sin();
            let ink = lt.pal.lit((46, 44, 54));
            c.put(b.x, b.y, ink, 1.0);
            for d in [1.0, 2.0] {
                c.put(b.x - d, b.y - flap * d * 0.7, ink, 1.0);
                c.put(b.x + d, b.y - flap * d * 0.7, ink, 1.0);
            }
        }
        // In the corner, if it leaves the wheels in sight.
        let text = self.label();
        let wide = text.len() as f64 * 4.0 + 5.0;
        if self.digits && hf >= 30.0 && cx - half - 4.0 > wide {
            digits(&mut c, &text, 3.0 + wide / 2.0, hf - 9.0);
        }
        c
    }

    fn bell(&self, c: &mut Canvas, x: f64, y: f64, high: f64, lean: f64, light: &dyn Fn(Rgb) -> Rgb) {
        let n = high as i32;
        for i in 0..n {
            let q = i as f64 / high;
            let reach = high * (0.22 + 0.42 * q * q);
            let mx = x + lean * i as f64;
            for px in (mx - reach).round() as i32..=(mx + reach).round() as i32 {
                let side = (px as f64 - mx) / reach.max(0.5);
                c.set(px, (y + i as f64) as i32, light(scale(BRASS, 1.05 - 0.35 * side.abs() - 0.15 * side)));
            }
        }
        c.put(x + lean * high * 1.25, y + high, light((90, 70, 50)), 1.0);
        // Rings of sound.
        if self.since_stroke < 0.9 && self.swing > 0.0 {
            let r = high + self.since_stroke * 24.0;
            let a = 0.30 * (1.0 - self.since_stroke / 0.9);
            for i in 0..(r * 5.0) as i32 {
                let q = i as f64 / (r * 5.0) * TAU;
                if q.cos().abs() > 0.55 {
                    c.put(x + q.cos() * r, y + high * 0.5 + q.sin() * r * 0.7, (255, 232, 170), a);
                }
            }
        }
    }

    /// Figures ride out of one door, across the ledge and in at the other.
    fn paint_parade(&self, c: &mut Canvas, cx: f64, half: f64, ledge: f64, light: &dyn Fn(Rgb) -> Rgb) {
        const KNIGHT: &[&str] = &["..s..", ".gsg.", ".rrr.", "grrrl", ".g.g.", "yyyyy"];
        const KING: &[&str] = &["y.y.y", ".yyy.", ".fff.", "ppppp", ".ppp.", "yyyyy"];
        const QUEEN: &[&str] = &["..y..", ".hfh.", ".hfh.", ".mmm.", "mmmmm", "yyyyy"];
        const DRAGON: &[&str] = &["......vv", ".v...voo", "vvv.vvv.", "vvvvvvv.", "..v..v..", "yyyyyyyy"];
        const BAKER: &[&str] = &[".www.", ".www.", ".fff.", "wwwwn", ".www.", "yyyyy"];
        let ink = |ch: u8| -> Option<Rgb> {
            Some(match ch {
                b's' => (196, 204, 216),
                b'g' => (128, 136, 150),
                b'r' => (204, 56, 52),
                b'l' => (232, 232, 236),
                b'y' => (240, 196, 84),
                b'f' => (236, 192, 160),
                b'p' => (128, 72, 170),
                b'h' => (150, 92, 48),
                b'm' => (222, 92, 138),
                b'v' => (74, 164, 92),
                b'o' => (255, 150, 60),
                b'w' => (240, 238, 232),
                b'n' => (176, 122, 66),
                _ => return None,
            })
        };
        // Two little houses at the ends of the ledge, their doors shut or open.
        let out = half + 7.0;
        let foot = ledge as i32;
        for side in [-1.0, 1.0] {
            let x = (cx + side * out) as i32;
            for dy in 0..10 {
                for dx in -4i32..=4 {
                    let door = dx.abs() <= 2 && dy < 7;
                    let col = if door {
                        if self.parade.is_some() { (30, 24, 32) } else if dx == 0 { (84, 48, 40) } else { (126, 70, 54) }
                    } else {
                        (186, 172, 148)
                    };
                    c.set(x + dx, foot - dy, light(col));
                }
            }
            for i in 0..4 {
                for dx in -5 + i..=5 - i {
                    c.set(x + dx, foot - 10 - i, light((70, 112, 110)));
                }
            }
        }
        for x in (cx - out - 5.0) as i32..=(cx + out + 5.0) as i32 {
            c.set(x, foot + 1, light((206, 192, 166)));
            c.set(x, foot + 2, light((150, 138, 120)));
        }
        let Some(p) = self.parade else { return };
        let travel = out * 2.0;
        for (i, rows) in [KNIGHT, DRAGON, KING, QUEEN, BAKER].into_iter().enumerate() {
            // They ride a turntable: a pause, a jerk, a pause.
            let go = p * 5.0 - i as f64 * 12.0;
            let q = go / (travel / 1.0);
            if !(0.0..=1.0).contains(&q) {
                continue;
            }
            let x = cx - out + travel * q;
            // Stay hidden inside the little houses.
            if (x - cx).abs() > out - 1.0 {
                continue;
            }
            let hop = i32::from((p * 6.0 + i as f64).sin() > 0.55);
            Sprite::standing(rows, x, (foot - hop) as f64, 1.0).draw(c, |ch| ink(ch).map(|p| mix(light(p), p, 0.65)));
        }
    }

    fn paint_town(&self, c: &mut Canvas, lt: &Light) {
        let (w, hf) = (c.w as i32, c.h as f64);
        // Hills, then two rows of houses, the nearer ones bigger.
        for x in 0..w {
            let top = hf * 0.80 - vnoise1(x as f64 * 0.03, 103) * hf * 0.12;
            for y in top as i32..c.h as i32 {
                c.set(x, y, mix(lt.pal.lit((96, 130, 104)), lt.pal.sky_hor, 0.45));
            }
        }
        const WALL: &[Rgb] = &[(226, 208, 176), (206, 160, 130), (186, 190, 176), (222, 190, 140)];
        const ROOF: &[Rgb] = &[(168, 78, 60), (140, 72, 62), (98, 92, 106), (184, 104, 66)];
        let lamps = smoothstep(0.15, 0.7, lt.night);
        let hour = self.now / 3600.0;
        for (row, (foot, size, fade)) in [(0.915, 0.72, 0.30), (1.0, 1.0, 0.0)].into_iter().enumerate() {
            let k = (hf / 80.0).clamp(0.5, 1.4) * size;
            let step = (13.0 * k).max(4.0) as i32;
            for i in -1..=w / step + 1 {
                let n = |s: i32| hash(i * 7 + s, row as i32, 104);
                let x = i * step + (n(0) * 4.0 * k) as i32;
                let (wide, high) = ((10.0 * k + n(1) * 4.0 * k) as i32, ((8.0 + n(2) * 6.0) * k) as i32);
                let base = (hf * foot) as i32;
                let tone = |p: Rgb| mix(lt.pal.lit(p), lt.pal.haze, fade);
                let wall = WALL[(n(3) * 4.0) as usize % 4];
                let roof = ROOF[(n(4) * 4.0) as usize % 4];
                for dy in 0..high {
                    for dx in 0..wide {
                        c.set(x + dx, base - dy, tone(scale(wall, if dx > wide * 2 / 3 { 0.86 } else { 1.0 })));
                    }
                }
                let rh = (5.0 * k) as i32 + 1;
                for r in 0..rh {
                    let inset = r * wide / (rh * 2 + 1);
                    for dx in inset - 1..=wide - inset {
                        c.set(x + dx, base - high - r, tone(scale(roof, if r % 2 == 0 { 1.0 } else { 0.90 })));
                    }
                }
                // Windows: fewer are lit the later it gets.
                let awake = if !(1.0..5.5).contains(&hour) { if (6.0..23.0).contains(&hour) { 0.70 } else { 0.35 } } else { 0.08 };
                let gap = (4.0 * k).max(3.0) as i32;
                for wy in 0..(high - 2) / gap {
                    for wx in 0..(wide - 1) / gap {
                        let (px, py) = (x + 2 + wx * gap, base - high + 2 + wy * gap);
                        let on = hash(i * 31 + wx, wy + row as i32 * 9, 105) < awake;
                        let col = if on { mix(tone((88, 106, 128)), (255, 208, 126), lamps) } else { tone((78, 94, 116)) };
                        c.set(px, py, col);
                        if k > 0.7 {
                            c.set(px, py + 1, col);
                        }
                    }
                }
                // Smoke from some chimneys.
                if n(5) > 0.55 {
                    let sx = x + wide * 3 / 4;
                    let top = base - high - rh;
                    c.set(sx, top + 1, tone((120, 80, 70)));
                    c.set(sx, top, tone((120, 80, 70)));
                    for s in 0..7 {
                        let age = (self.time * 0.35 + s as f64 / 7.0 + n(6)).fract();
                        c.disk(sx as f64 + age * 5.0 + (age * 6.0 + n(7) * 6.0).sin(), top as f64 - 1.0 - age * 9.0, 0.6 + age * 1.5, lt.pal.steam, 0.30 * (1.0 - age));
                    }
                }
            }
        }
    }
}

/// A clock hand: widest near the middle, pointed at the tip.
fn hand(c: &mut Canvas, x: f64, y: f64, a: f64, long: f64, wide: f64, col: Rgb) {
    let (dx, dy) = (a.sin(), -a.cos());
    let n = (long + wide + 1.0).ceil() as i32;
    for py in y as i32 - n..=y as i32 + n {
        for px in x as i32 - n..=x as i32 + n {
            let (ex, ey) = (px as f64 - x, py as f64 - y);
            let along = ex * dx + ey * dy;
            let off = (ex * dy - ey * dx).abs();
            if along < -wide || along > long + 0.5 {
                continue;
            }
            let half = wide * (1.0 - 0.55 * (along / long).max(0.0));
            let a = (half - off + 0.5).clamp(0.0, 1.0);
            if a > 0.0 {
                c.blend(px, py, col, a);
            }
        }
    }
}

fn rod(c: &mut Canvas, x0: f64, y0: f64, x1: f64, y1: f64, wide: f64, col: Rgb) {
    let n = ((x1 - x0).abs().max((y1 - y0).abs()) as i32).max(1);
    for i in 0..=n {
        let t = i as f64 / n as f64;
        let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        c.put(x, y, col, 1.0);
        if wide > 0.6 {
            c.put(x + 1.0, y, scale(col, 0.7), 1.0);
        }
    }
}

fn shadow(c: &mut Canvas, x: f64, y: f64, r: f64) {
    let n = r.ceil() as i32;
    for py in y as i32 - n..=y as i32 + n {
        for px in x as i32 - n..=x as i32 + n {
            let d = ((px as f64 - x).powi(2) + (py as f64 - y).powi(2)).sqrt();
            if d < r && d > r * 0.66 {
                c.blend(px, py, (8, 6, 12), 0.34);
            }
        }
    }
}

/// 3x5 letters, one row of three bits at a time.
fn glyph(ch: char) -> [u8; 5] {
    match ch {
        '0' | 'O' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 3, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' | 'S' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 2, 2],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        ':' => [0, 2, 0, 2, 0],
        'E' => [7, 4, 6, 4, 7],
        'C' => [7, 4, 4, 4, 7],
        'M' => [5, 7, 7, 5, 5],
        'I' => [7, 2, 2, 2, 7],
        'N' => [6, 5, 5, 5, 5],
        'H' => [5, 5, 7, 5, 5],
        'U' => [5, 5, 5, 5, 7],
        'R' => [6, 5, 6, 5, 5],
        _ => [0; 5],
    }
}

fn write(c: &mut Canvas, text: &str, left: i32, top: i32, col: Rgb) {
    for (i, ch) in text.chars().enumerate() {
        for (dy, bits) in glyph(ch).into_iter().enumerate() {
            for dx in 0..3 {
                if bits >> (2 - dx) & 1 == 1 {
                    c.set(left + i as i32 * 4 + dx, top + dy as i32, col);
                }
            }
        }
    }
}

/// The time on a dark plate with a brass edge.
fn digits(c: &mut Canvas, text: &str, x: f64, top: f64) {
    let wide = text.len() as i32 * 4 - 1;
    let (left, top) = (x as i32 - wide / 2, top as i32);
    for y in -2..=6 {
        for dx in -3..wide + 3 {
            let edge = y == -2 || y == 6 || dx == -3 || dx == wide + 2;
            c.blend(left + dx, top + y, if edge { BRASS } else { (22, 18, 26) }, if edge { 0.85 } else { 0.88 });
        }
    }
    write(c, text, left, top, (255, 206, 120));
}

/// A small name plate over the middle of a wheel.
fn plate(c: &mut Canvas, x: f64, y: f64, name: &str) {
    let wide = name.len() as i32 * 4 - 1;
    let (left, top) = (x.round() as i32 - wide / 2, y.round() as i32 - 2);
    for dy in -1..=5 {
        for dx in -1..=wide {
            c.set(left + dx, top + dy, (28, 24, 34));
        }
    }
    write(c, name, left, top, (240, 226, 196));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheels_agree_with_the_clock() {
        // Between ticks a wheel stands exactly on its step.
        assert_eq!(ticked(41.0 + 0.9, 1.0, 0.34), 41.0);
        assert_eq!(ticked(125.0, 60.0, 0.9), 2.0);
        assert_eq!(ticked(3.0 * 3600.0 + 10.0, 3600.0, 2.6), 3.0);
        // A tick starts from the step before, so nothing ever jumps.
        assert!((ticked(42.0, 1.0, 0.34) - 41.0).abs() < 1e-9);
        assert!((ticked(42.0 + 0.3399, 1.0, 0.34) - 42.0).abs() < 1e-3);
    }

    #[test]
    fn the_light_never_jumps() {
        let mut last = day_phase(0.0);
        for m in 1..=1440 {
            let p = day_phase((m * 60) as f64 % DAY);
            let step = (p - last).abs();
            assert!(step.min(1.0 - step) < 0.01, "at minute {m}");
            last = p;
        }
    }
}
