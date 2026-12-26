// ===== src/modes/warp.rs =====
//
// Light-speed travel. Stars sit in a box in front of the camera and fly
// toward it; each is drawn as a white line pointing away from the centre,
// from where it is now back to where it was a moment ago. The longer that
// "moment", the longer the streaks.
//
// With jumps on, the trip goes round: calm stars, streaks stretching out,
// the tunnel, a flash, and calm again somewhere new.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, smoothstep, Canvas, Layer, Rgb};
use rand::RngExt;

struct Star {
    /// Position across the view; ±1 is the screen edge at depth 1.
    x: f64,
    y: f64,
    /// Distance ahead, 1 = far.
    z: f64,
    tint: Rgb,
}

const NEAR: f64 = 0.04;
const FAR: f64 = 1.0;

// One round trip, in seconds.
const CALM: f64 = 13.0;
const CHARGE: f64 = 2.5;
const TUNNEL: f64 = 5.0;
const TRIP: f64 = CALM + CHARGE + TUNNEL;
const FLASH: f64 = 0.9;

pub struct WarpMode {
    speed: f64,
    stars: Vec<Star>,
    dims: (u16, u16),
    /// Seconds into the current trip.
    clock: f64,
    /// Seconds left of the arrival flash.
    flash: f64,

    // User settings (see `params`).
    star_count: f64,
    streak: f64,
    jumps: bool,
}

impl WarpMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            stars: Vec::new(),
            dims: (0, 0),
            clock: CALM * 0.5,
            flash: 0.0,
            star_count: 260.0,
            streak: 1.0,
            jumps: true,
        }
    }

    /// 0 = cruising, 1 = full light speed.
    fn boost(&self) -> f64 {
        if !self.jumps { return 0.0; }
        smoothstep(CALM, CALM + CHARGE, self.clock).powi(2)
    }

    fn new_star(aspect: f64, z: f64) -> Star {
        let mut rng = rand::rng();
        // Nothing flies straight at the camera: it would just sit there.
        let (x, y) = loop {
            let (x, y): (f64, f64) = (rng.random_range(-1.0..1.0), rng.random_range(-aspect..aspect));
            if x.hypot(y) > 0.05 { break (x, y); }
        };
        let tint = match rng.random_range(0..10) {
            0..=5 => (255, 255, 255),
            6..=8 => (200, 220, 255),
            _ => (255, 236, 210),
        };
        Star { x, y, z, tint }
    }
}

impl Mode for WarpMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t: f64) {
        if width == 0 || height == 0 { return; }
        let mut rng = rand::rng();
        let (w, ph) = (width as f64, height as f64 * 2.0);
        let aspect = ph / w;
        if self.dims != (width, height) {
            self.dims = (width, height);
            self.stars.clear();
        }

        // The setting is for a normal-sized window; small ones get fewer.
        let count = (self.star_count * (w * ph / 11_600.0).clamp(0.2, 3.0)) as usize;
        self.stars.truncate(count);
        while self.stars.len() < count {
            self.stars.push(Self::new_star(aspect, rng.random_range(NEAR..FAR)));
        }

        let dt = dt * self.speed;
        self.flash = (self.flash - dt).max(0.0);
        self.clock += dt;
        if self.clock >= TRIP {
            self.clock = 0.0;
            if self.jumps {
                // Arrived: a new patch of sky.
                self.flash = FLASH;
                for s in &mut self.stars {
                    *s = Self::new_star(aspect, rng.random_range(NEAR..FAR));
                }
            }
        }

        let boost = self.boost();
        let step = (0.10 + 0.75 * boost) * dt;
        for s in &mut self.stars {
            s.z -= step;
            // Gone once even the far end of a cruising streak is off screen.
            let edge = s.z + 0.02;
            let off = s.x.abs() / edge > 1.0 || s.y.abs() / edge > aspect;
            if s.z < NEAR || (off && boost < 0.3) {
                *s = Self::new_star(aspect, FAR);
            }
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        let (w, h) = (width as usize, height as usize);
        if self.dims != (width, height) { return blank(w, h); }
        let ph = h * 2;
        let boost = self.boost();
        let (cx, cy) = (w as f64 * 0.5, ph as f64 * 0.5);

        // Deep space, with a soft blue light ahead that grows with speed.
        let mut sky = Layer::new(w, ph);
        for y in 0..ph as i32 {
            for x in 0..w as i32 {
                let d = ((x as f64 - cx) / cx).hypot((y as f64 - cy) / cy);
                let g = (1.0 - d).max(0.0).powi(2) * (0.10 + 0.55 * boost);
                sky.set(x, y, ((3.0 + 70.0 * g) as u8, (4.0 + 110.0 * g) as u8, (12.0 + 190.0 * g) as u8));
            }
        }
        let mut c = Canvas::from_layer(&sky);

        let stretch = (0.07 + 0.38 * boost) * self.streak;
        for s in &self.stars {
            let at = |z: f64| (cx + s.x / z * cx, cy + s.y / z * cx);
            let (x1, y1) = at(s.z);
            let (x0, y0) = at(s.z + stretch);
            let (dx, dy) = (x1 - x0, y1 - y0);
            // Far stars are faint, so new ones fade in instead of popping.
            let bright = 0.12 + 0.88 * smoothstep(FAR, 0.45, s.z);

            // Step only along the part that can be on screen.
            let len = dx.abs().max(dy.abs()).max(1.0);
            let reach = (w + ph) as f64;
            let steps = len.min(reach).ceil() as i32;
            for i in 0..=steps {
                let along = i as f64 / len;
                if along > 1.0 { break; }
                let (x, y) = ((x0 + dx * along).round() as i32, (y0 + dy * along).round() as i32);
                if !c.inside(x, y) { if i > 0 { break; } else { continue; } }
                c.blend(x, y, s.tint, bright * (0.25 + 0.75 * along));
            }
        }

        if self.flash > 0.0 {
            let a = (self.flash / FLASH).powi(2) * 0.85;
            for y in 0..ph as i32 {
                for x in 0..w as i32 { c.blend(x, y, (225, 236, 255), a); }
            }
        }
        c.to_half_blocks()
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::slider("stars", "Stars", 60.0, 600.0, 20.0, self.star_count),
            Param::slider("streak", "Streak length", 0.3, 3.0, 0.1, self.streak),
            Param::toggle("jumps", "Light-speed jumps", self.jumps),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "stars" => self.star_count = value.clamp(60.0, 600.0),
            "streak" => self.streak = value.clamp(0.3, 3.0),
            "jumps" => self.jumps = value >= 0.5,
            _ => {}
        }
    }
}
