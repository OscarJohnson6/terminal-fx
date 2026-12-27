// ===================================================================
//  src/modes/boid_flock.rs
// -------------------------------------------------------------------
//  Craig Reynolds' Boids algorithm — emergent flocking from three
//  local rules applied to every agent each frame:
//
//    SEPARATION  steer away from neighbours that are too close
//    ALIGNMENT   match heading with the average heading of neighbours
//    COHESION    steer toward the average position of neighbours
//
//  With ~120 boids these rules produce a convincing murmuration —
//  the flock stretches, splits, spirals, and reforms continuously.
//
//  STYLES
//  Birds: dark birds over a sunset. They keep off the ground and turn
//  back at the edges, and now and then a hawk dives through the flock.
//  Dots: the plain version. Each boid is a dot coloured by its heading,
//  and an invisible predator scatters them.
// ===================================================================

use crate::ansi::RESET;
use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{CYCLE_TIMES, Canvas, Cloud, Layer, blank, cycle_phase, drift_clouds, hash, light_at, make_clouds, mix, paint_clouds, paint_day_sky, paint_night_stars, vnoise1};
use rand::RngExt;

type Rgb = (u8, u8, u8);

// ── Tuning ────────────────────────────────────────────────────────────────────

const MAX_SPEED:      f64   = 18.0;  // pixels/sec
const MIN_SPEED:      f64   = 6.0;
const PERCEPTION:     f64   = 9.0;   // neighbour detection radius (pixels)
const SEP_RADIUS:     f64   = 3.5;   // push away when closer than this
const SEP_WEIGHT:     f64   = 1.8;
const ALIGN_WEIGHT:   f64   = 1.0;
const COHESION_WEIGHT:f64   = 0.9;
const NOISE_WEIGHT:   f64   = 0.25;
const TRAIL_DECAY:    f32   = 2.8;   // trail brightness units per second

// ── Boid ──────────────────────────────────────────────────────────────────────

struct Boid { x: f64, y: f64, vx: f64, vy: f64 }

// ── Mode ──────────────────────────────────────────────────────────────────────

pub struct BoidFlockMode {
    speed:  f64,
    boids:  Vec<Boid>,

    /// Trail grid (pixel-resolution, same dims as the half-block canvas).
    /// Each cell stores a brightness 0..1 and the RGB of the last boid
    /// that visited.
    trail_bright: Vec<f32>,
    trail_rgb:    Vec<Rgb>,
    trail_w:      usize,
    trail_h:      usize,

    scatter_timer: f64,   // time until next scatter event
    scatter_x:    f64,    // predator position (used during scatter)
    scatter_y:    f64,
    scatter_age:  f64,    // how long the current scatter has been active
    initialized:  bool,

    style:  usize,
    count:  usize,
    hawk:   bool,
    tod:    usize,
    /// How fast the hawk is flying, in Birds.
    scatter_vx: f64,
    clouds: Vec<Cloud>,
    phase:  f64,
    t:      f64,
}

const STYLES: &[&str] = &["Birds", "Dots"];
/// How long a scatter lasts, in seconds.
const SCATTER_SECS: f64 = 2.5;
const HAWK_SECS: f64 = 4.0;
/// A whole day in the Cycle setting.
const DAY_SECS: f64 = 240.0;

impl BoidFlockMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            boids: Vec::new(),
            trail_bright: Vec::new(),
            trail_rgb: Vec::new(),
            trail_w: 0, trail_h: 0,
            scatter_timer: 18.0,
            scatter_x: 0.0, scatter_y: 0.0, scatter_age: 0.0,
            initialized: false,
            style: 0,
            count: 130,
            hawk: true,
            tod: 2,
            scatter_vx: 0.0,
            clouds: Vec::new(),
            phase: 0.44,
            t: 0.0,
        }
    }

    fn init(&mut self, pw: usize, ph: usize) {
        self.trail_w = pw;
        self.trail_h = ph;
        self.trail_bright = vec![0.0; pw * ph];
        self.trail_rgb    = vec![(0, 0, 0); pw * ph];

        let mut rng = rand::rng();
        // Spawn boids clustered near the centre
        let cx = pw as f64 / 2.0;
        let cy = ph as f64 / 2.0;
        self.boids = (0..self.count).map(|_| {
            let angle = rng.random_range(0.0..std::f64::consts::TAU);
            let spd   = rng.random_range(MIN_SPEED..MAX_SPEED) * self.speed;
            let r     = rng.random_range(0.0..20.0);
            Boid {
                x:  cx + angle.cos() * r,
                y:  cy + angle.sin() * r * 0.5,
                vx: angle.cos() * spd,
                vy: angle.sin() * spd,
            }
        }).collect();

        let mut rng = rand::rng();
        self.scatter_timer = rng.random_range(14.0..25.0) / self.speed.max(0.5);
        self.scatter_age = 0.0;
        self.clouds = make_clouds(pw, (ph as f64 * 0.8) as i32);
        self.initialized = true;
    }

    /// Derive a colour for a boid with velocity (vx, vy).
    /// Maps heading angle to hue, then applies the ColorProvider tint.
    fn boid_color(&self, vx: f64, vy: f64) -> Rgb {
        // Heading angle 0..2π → hue 0..1
        let angle = vy.atan2(vx).rem_euclid(std::f64::consts::TAU);
        let hue   = angle / std::f64::consts::TAU;

        // Hue → RGB (three-phase cosine)
        // (0.5 + 0.5·cos) is 0..1; scale the whole thing to 0..255.
        let r = ((0.5 + 0.5 * (hue * std::f64::consts::TAU        ).cos()) * 255.0) as u8;
        let g = ((0.5 + 0.5 * (hue * std::f64::consts::TAU + 2.094).cos()) * 255.0) as u8;
        let b = ((0.5 + 0.5 * (hue * std::f64::consts::TAU + 4.189).cos()) * 255.0) as u8;
        let base: Rgb = (r, g, b);

        // Apply vibe tint
        base
    }
}

impl Mode for BoidFlockMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t: f64) {
        let pw = width  as usize;
        let ph = height as usize * 2;

        if !self.initialized || self.trail_w != pw || self.trail_h != ph {
            self.init(pw, ph);
        }

        let dt   = dt * self.speed;
        let mut rng = rand::rng();
        let birds = self.style == 0;
        self.t += dt;
        self.phase += dt / DAY_SECS;
        drift_clouds(&mut self.clouds, dt, 1.0, pw, (ph as f64 * 0.8) as i32);

        // ── Scatter event timer ───────────────────────────────────────────────
        self.scatter_timer -= dt;
        self.scatter_age    = (self.scatter_age - dt).max(0.0);
        if birds && self.scatter_age > 0.0 {
            // The hawk swoops across: down into the flock and up again.
            let q = 1.0 - self.scatter_age / HAWK_SECS;
            self.scatter_x += self.scatter_vx * dt;
            self.scatter_y = ph as f64 * (0.05 + 0.50 * (q * std::f64::consts::PI).sin());
        }
        if self.scatter_timer <= 0.0 && birds {
            self.scatter_timer = rng.random_range(18.0..35.0) / self.speed.max(0.5);
            if self.hawk {
                let across = pw as f64 + 24.0;
                let right = rng.random_bool(0.5);
                self.scatter_age = HAWK_SECS;
                self.scatter_x = if right { -12.0 } else { pw as f64 + 12.0 };
                self.scatter_vx = across / HAWK_SECS * if right { 1.0 } else { -1.0 };
                self.scatter_y = 0.0;
            }
        } else if self.scatter_timer <= 0.0 {
            self.scatter_x   = rng.random_range(pw as f64 * 0.2..pw as f64 * 0.8);
            self.scatter_y   = rng.random_range(ph as f64 * 0.2..ph as f64 * 0.8);
            self.scatter_age = SCATTER_SECS;
            self.scatter_timer = rng.random_range(14.0..30.0) / self.speed.max(0.5);
        }

        // Birds need more room than dots, or their wings overlap.
        let (sight, apart) = if birds { (14.0, 7.5) } else { (PERCEPTION, SEP_RADIUS) };

        // ── Boid physics ──────────────────────────────────────────────────────
        // Pre-snapshot positions to avoid using updated values mid-step.
        let snapshot: Vec<(f64, f64, f64, f64)> =
            self.boids.iter().map(|b| (b.x, b.y, b.vx, b.vy)).collect();

        for (i, b) in self.boids.iter_mut().enumerate() {
            let (bx, by, _bvx, _bvy) = snapshot[i];

            let mut sep_x = 0.0_f64; let mut sep_y = 0.0_f64;
            let mut ali_x = 0.0_f64; let mut ali_y = 0.0_f64;
            let mut coh_x = 0.0_f64; let mut coh_y = 0.0_f64;
            let mut neighbours = 0usize;

            for (j, &(ox, oy, ovx, ovy)) in snapshot.iter().enumerate() {
                if i == j { continue; }
                let dx = ox - bx;
                let dy = oy - by;
                let d2 = dx * dx + dy * dy;
                if d2 > sight * sight { continue; }
                let d = d2.sqrt().max(0.001);
                neighbours += 1;
                // Separation: repel from very-close neighbours
                if d < apart {
                    sep_x -= dx / d;
                    sep_y -= dy / d;
                }
                // Alignment: average velocity of neighbours
                ali_x += ovx; ali_y += ovy;
                // Cohesion: move toward average position
                coh_x += ox;  coh_y += oy;
            }

            let mut ax = 0.0_f64;
            let mut ay = 0.0_f64;

            if neighbours > 0 {
                let n = neighbours as f64;
                // Normalize separation
                let sl = (sep_x * sep_x + sep_y * sep_y).sqrt().max(0.001);
                ax += (sep_x / sl) * SEP_WEIGHT;
                ay += (sep_y / sl) * SEP_WEIGHT;
                // Normalize alignment
                let al = (ali_x * ali_x + ali_y * ali_y).sqrt().max(0.001);
                ax += (ali_x / al) * ALIGN_WEIGHT;
                ay += (ali_y / al) * ALIGN_WEIGHT;
                // Cohesion toward centroid
                let cdx = coh_x / n - bx;
                let cdy = coh_y / n - by;
                let cl = (cdx * cdx + cdy * cdy).sqrt().max(0.001);
                let together = if birds { 0.45 } else { COHESION_WEIGHT };
                ax += (cdx / cl) * together;
                ay += (cdy / cl) * together;
            }

            // Random jitter to prevent locking into perfect circles
            let noise_ang = rng.random_range(0.0..std::f64::consts::TAU);
            ax += noise_ang.cos() * NOISE_WEIGHT;
            ay += noise_ang.sin() * NOISE_WEIGHT;

            // Scatter force from predator
            if self.scatter_age > 0.0 {
                let sdx = bx - self.scatter_x;
                let sdy = by - self.scatter_y;
                let sd  = (sdx * sdx + sdy * sdy).sqrt().max(0.001);
                let force = if birds {
                    (1.0 - sd / 22.0).max(0.0) * 9.0
                } else {
                    (self.scatter_age / SCATTER_SECS) * 6.0
                };
                ax += (sdx / sd) * force;
                ay += (sdy / sd) * force;
            }

            // Birds stay in the open sky and gather around a spot that
            // wanders slowly, so the flock keeps crossing the screen.
            if birds {
                let (wf, hf) = (pw as f64, ph as f64);
                let gx = wf * (0.5 + 0.34 * (self.t * 0.13).sin());
                let gy = hf * (0.36 + 0.17 * (self.t * 0.21).sin());
                let (dx, dy) = ((gx - bx) / wf.max(1.0), (gy - by) / hf.max(1.0));
                ax += dx * 4.0;
                ay += dy * 4.5;
                let low = hf * 0.74;
                if by > low { ay -= 2.5 * (by - low) / (hf * 0.1).max(1.0); }
                let high = hf * 0.10;
                if by < high { ay += 2.5 * (high - by) / high.max(1.0); }
                if bx < 6.0 { ax += 1.5; }
                if bx > wf - 6.0 { ax -= 1.5; }
            }

            // Integrate velocity and clamp speed
            b.vx += ax * dt * 40.0;
            b.vy += ay * dt * 40.0;
            let spd = (b.vx * b.vx + b.vy * b.vy).sqrt().max(0.001);
            let max = MAX_SPEED * self.speed;
            let min = MIN_SPEED * self.speed;
            if spd > max { b.vx = b.vx / spd * max; b.vy = b.vy / spd * max; }
            if spd < min { b.vx = b.vx / spd * min; b.vy = b.vy / spd * min; }

            b.x += b.vx * dt;
            b.y += b.vy * dt;

            if birds {
                b.x = b.x.clamp(-6.0, pw as f64 + 6.0);
                b.y = b.y.clamp(0.0, (ph as f64 * 0.84).max(1.0));
                continue;
            }
            // Wrap around edges
            b.x = b.x.rem_euclid(pw as f64);
            b.y = b.y.rem_euclid(ph as f64);
        }

        // ── Trail decay ───────────────────────────────────────────────────────
        let decay = TRAIL_DECAY * dt as f32;
        for v in &mut self.trail_bright { *v = (*v - decay).max(0.0); }
    }

    fn render(&self, width: u16, height: u16, t_abs: f64) -> String {
        let pw = width  as usize;
        let ph = height as usize * 2;

        if self.style == 0 {
            return self.render_birds(pw, ph);
        }

        // Clone the trail buffer and paint boids into it
        let mut bright = self.trail_bright.clone();
        let mut trgb   = self.trail_rgb.clone();

        for b in &self.boids {
            let px = b.x as usize;
            let py = b.y as usize;
            if px < pw && py < ph {
                let idx = py * pw + px;
                bright[idx] = 1.0;
                trgb[idx]   = self.boid_color(b.vx, b.vy);
            }
        }

        // ── Compose pixels into half-block frame ──────────────────────────────
        let w = width  as usize;
        let h = height as usize;

        // Dark background colour shifts very slowly
        let bg_pulse = (t_abs * 0.06).sin() * 0.5 + 0.5;
        let bg: Rgb  = (
            (5.0 + bg_pulse * 4.0) as u8,
            (6.0 + bg_pulse * 3.0) as u8,
            (18.0 + bg_pulse * 8.0) as u8,
        );

        let mut out = String::with_capacity(w * h * 42);

        for row in 0..h {
            for col in 0..w {
                let ui = row * 2 * pw + col;       // upper pixel
                let li = (row * 2 + 1) * pw + col; // lower pixel

                let (ur, ug, ub) = if ui < bright.len() && bright[ui] > 0.01 {
                    let b = bright[ui].clamp(0.0, 1.0);
                    let (r, g, bv) = trgb[ui];
                    ((r as f64 * b as f64 + bg.0 as f64 * (1.0 - b as f64)) as u8,
                     (g as f64 * b as f64 + bg.1 as f64 * (1.0 - b as f64)) as u8,
                     (bv as f64 * b as f64 + bg.2 as f64 * (1.0 - b as f64)) as u8)
                } else { bg };

                let (lr, lg, lb) = if li < bright.len() && bright[li] > 0.01 {
                    let b = bright[li].clamp(0.0, 1.0);
                    let (r, g, bv) = trgb[li];
                    ((r as f64 * b as f64 + bg.0 as f64 * (1.0 - b as f64)) as u8,
                     (g as f64 * b as f64 + bg.1 as f64 * (1.0 - b as f64)) as u8,
                     (bv as f64 * b as f64 + bg.2 as f64 * (1.0 - b as f64)) as u8)
                } else { bg };

                out.push_str(&format!(
                    "\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m\u{2580}",
                    ur, ug, ub, lr, lg, lb,
                ));
            }
            out.push_str(RESET);
            if row < h - 1 { out.push('\n'); }
        }

        // Scatter-event warning flash
        if self.scatter_age > 0.0 {
            let alpha = (self.scatter_age / SCATTER_SECS).clamp(0.0, 1.0);
            let v     = (alpha * 255.0) as u8;
            let sx    = (self.scatter_x as usize).clamp(1, w) / 2 + 1;
            let sy    = (self.scatter_y as usize).clamp(1, ph) / 2 + 1;
            out.push_str(&format!(
                "\x1b[{};{}H\x1b[38;2;{};0;0m✦",
                sy, sx, v,
            ));
        }

        out.push_str(RESET);
        out
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("style", "Style", STYLES, self.style),
            Param::slider("count", "Flock size", 40.0, 260.0, 10.0, self.count as f64),
            Param::choice("tod", "Time of day", CYCLE_TIMES, self.tod).in_group("Birds"),
            Param::toggle("hawk", "Hawk", self.hawk).in_group("Birds"),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        match id {
            "style" => {
                self.style = (v as usize).min(STYLES.len() - 1);
                self.initialized = false;
            }
            "count" => {
                self.count = v.clamp(40.0, 260.0) as usize;
                self.initialized = false;
            }
            "tod" => self.tod = (v as usize).min(CYCLE_TIMES.len() - 1),
            "hawk" => self.hawk = v >= 0.5,
            _ => {}
        }
    }
}

// ── Birds ─────────────────────────────────────────────────────────────────────

impl BoidFlockMode {
    fn render_birds(&self, w: usize, h: usize) -> String {
        if !self.initialized || (self.trail_w, self.trail_h) != (w, h) {
            return blank(w, h / 2);
        }
        let lt = light_at(cycle_phase(self.tod, self.phase), 0.0);
        let hf = h as f64;
        let land = (hf * 0.84) as i32;
        let mut sky = Layer::new(w, h);
        paint_day_sky(&mut sky, h as i32, &lt, 1.0);
        let mut c = Canvas::from_layer(&sky);
        paint_night_stars(&mut c, land, self.t, ((lt.night - 0.35) / 0.65).max(0.0));
        paint_clouds(&mut c, &self.clouds, land, &lt.pal);

        // Two rows of hills with a tree line on the front one.
        let far = mix(lt.pal.lit((70, 84, 110)), lt.pal.sky_hor, 0.45);
        let near = mix(lt.pal.lit((26, 34, 30)), (8, 9, 16), 0.45);
        for x in 0..w as i32 {
            let xf = x as f64;
            let a = hf * 0.86 - vnoise1(xf * 0.025, 71) * hf * 0.12;
            for y in a as i32..h as i32 {
                c.set(x, y, mix(far, lt.pal.sky_hor, 0.35 * ((y as f64 - a) / (hf * 0.12)).min(1.0)));
            }
            let b = hf * 0.94 - vnoise1(xf * 0.04, 72) * hf * 0.06;
            let trees = vnoise1(xf * 0.09, 73);
            let tall = if trees > 0.45 { (trees - 0.45) * hf * 0.13 + hash(x / 2, 0, 74) * 2.2 } else { hash(x, 0, 75) * 1.2 };
            for y in (b - tall) as i32..h as i32 {
                c.set(x, y, near);
            }
        }

        let ink = mix((16, 14, 24), lt.pal.sky_hor, if lt.night > 0.5 { 0.0 } else { 0.10 });
        let ink = if lt.night > 0.5 { mix(ink, (120, 130, 165), 0.55 * lt.night) } else { ink };
        for (i, b) in self.boids.iter().enumerate() {
            // Some birds are closer, so bigger. Each flaps in its own time,
            // faster when it climbs, and glides now and then.
            let climb = (-b.vy / MAX_SPEED).clamp(-1.0, 1.0);
            let glide = (self.t * 0.7 + i as f64 * 2.1).sin() > 0.55 && climb < 0.2;
            let flap = if glide { -0.25 } else { (self.t * (11.0 + (i % 5) as f64) + i as f64 * 1.7).sin() };
            let half = if i % 9 == 0 { 3 } else if i % 3 == 0 { 1 } else { 2 };
            paint_bird(&mut c, b.x, b.y, half, flap, ink);
        }
        if self.scatter_age > 0.0 {
            let flap = if self.scatter_age > HAWK_SECS * 0.6 { -0.5 } else { (self.t * 8.0).sin() };
            let (x, y) = (self.scatter_x, self.scatter_y);
            let hawk = mix(ink, (70, 40, 26), 0.6);
            paint_bird(&mut c, x, y, 6, flap, hawk);
            paint_bird(&mut c, x, y + 1.0, 3, flap, hawk);
            let nose = self.scatter_vx.signum();
            c.put(x + nose, y + 1.0, hawk, 1.0);
            c.put(x + nose * 2.0, y + 1.0, (214, 170, 80), 1.0);
            c.put(x - nose * 2.0, y + 1.0, hawk, 1.0);
        }
        c.to_half_blocks()
    }
}

/// A bird from the front: a body and two wings that beat with `flap`
/// (1 up, -1 down). The wing tips lag behind, which bends the wing.
fn paint_bird(c: &mut Canvas, x: f64, y: f64, half: i32, flap: f64, ink: Rgb) {
    let (x, y) = (x.round() as i32, y.round() as i32);
    c.set(x, y, ink);
    for d in 1..=half {
        let t = d as f64 / half as f64;
        let lift = (flap * half as f64 * 0.75 * t - (t * t) * 0.35 * half as f64).round() as i32;
        let a = if d == half && half > 1 { 0.7 } else { 1.0 };
        c.blend(x - d, y - lift, ink, a);
        c.blend(x + d, y - lift, ink, a);
    }
}
