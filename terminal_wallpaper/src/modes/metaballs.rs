// ===== src/modes/metaballs.rs =====
//
// Lava-lamp metaballs. Each ball contributes field strength = r²/d² to every
// pixel. Above THRESHOLD, pixel is inside a blob, shaded as a dome (lit from
// the upper left with a round highlight). Hue slowly rotates with t_abs.
//
// Two styles: balls floating on their own, or glowing wax in lava lamps
// (see lava_lamp.rs).

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::modes::lava_lamp::{COLORS, LavaLamps};
use crate::pixel::{blank, rows_to_text};
use rand::RngExt;
use std::f64::consts::TAU;

struct Ball {
    x: f64, y: f64,
    vx: f64, vy: f64,
    r: f64,
    hue: f64,
}

pub struct MetaballsMode {
    speed:       f64,
    balls:       Vec<Ball>,
    initialized: bool,
    style:       usize,
    count:       usize,
    lamps:       LavaLamps,
    lamp_count:  usize,
    lamp_color:  usize,
}

const STYLES: &[&str] = &["Floating", "Lava lamp"];

const THRESHOLD:   f64 = 0.85;
const GLOW_THRESH: f64 = 0.45;

impl MetaballsMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            balls: Vec::new(),
            initialized: false,
            style: 0,
            count: 6,
            lamps: LavaLamps::new(),
            lamp_count: 3,
            lamp_color: 0,
        }
    }

    fn init(&mut self, w: usize, ph: usize) {
        let mut rng = rand::rng();
        let n = self.count;
        self.balls = (0..n).map(|i| {
            let angle = rng.random_range(0.0..TAU);
            let spd   = rng.random_range(4.0..12.0) * self.speed;
            Ball {
                x:  rng.random_range(w as f64 * 0.1..w as f64 * 0.9),
                y:  rng.random_range(ph as f64 * 0.1..ph as f64 * 0.9),
                vx: angle.cos() * spd,
                vy: angle.sin() * spd * 0.5,
                // Blobs are now round (not squashed 2:1), so slightly smaller.
                r:  rng.random_range(4.0..13.0),
                hue: i as f64 / n as f64,
            }
        }).collect();
        self.initialized = true;
    }
}

fn hue_rgb(hue: f64) -> (u8, u8, u8) {
    let h6 = (hue * 6.0).rem_euclid(6.0);
    let (r, g, b) = if      h6 < 1.0 { (1.0,        h6,         0.0) }
                    else if h6 < 2.0 { (2.0 - h6,   1.0,        0.0) }
                    else if h6 < 3.0 { (0.0,        1.0,        h6 - 2.0) }
                    else if h6 < 4.0 { (0.0,        4.0 - h6,   1.0) }
                    else if h6 < 5.0 { (h6 - 4.0,   0.0,        1.0) }
                    else             { (1.0,        0.0,        6.0 - h6) };
    let (r, g, b) = ((r * 240.0) as u8, (g * 240.0) as u8, (b * 240.0) as u8);
    (r, g, b)
}

impl Mode for MetaballsMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t: f64) {
        let ph = height as usize * 2;
        let w  = width  as usize;
        if self.style == 1 {
            self.lamps.update((dt * self.speed).min(0.1), w, ph, self.lamp_count, self.lamp_color, self.count.div_ceil(2) + 2);
            return;
        }
        if !self.initialized { self.init(w, ph); return; }
        let dt = dt * self.speed;

        for b in &mut self.balls {
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            if b.x < b.r       || b.x > w  as f64 - b.r { b.vx = -b.vx; b.x = b.x.max(b.r).min(w as f64 - b.r); }
            if b.y < b.r || b.y > ph as f64 - b.r { b.vy = -b.vy; b.y = b.y.max(b.r).min(ph as f64 - b.r); }
        }
    }

    fn render(&self, width: u16, height: u16, t_abs: f64) -> String {
        let w  = width  as usize;
        let h  = height as usize;
        let ph = h * 2;

        if self.style == 1 {
            return match self.lamps.render(w, ph) {
                Some(c) => c.to_half_blocks(),
                None => blank(w, h),
            };
        }
        rows_to_text(&self.build_pixel_grid(w, ph, t_abs), w, h)
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("style", "Style", STYLES, self.style),
            Param::slider("count", "Balls", 2.0, 12.0, 1.0, self.count as f64),
            Param::slider("lamps", "Lamps", 1.0, 3.0, 1.0, self.lamp_count as f64).in_group("Lava lamp"),
            Param::choice("wax", "Wax colour", COLORS, self.lamp_color).in_group("Lava lamp"),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        match id {
            "style" => self.style = (v as usize).min(STYLES.len() - 1),
            "count" => {
                self.count = v.clamp(2.0, 12.0) as usize;
                self.initialized = false;
            }
            "lamps" => self.lamp_count = v.clamp(1.0, 3.0) as usize,
            "wax" => self.lamp_color = (v as usize).min(COLORS.len() - 1),
            _ => {}
        }
    }
}

impl MetaballsMode {
    // ── Shared pixel computation ──────────────────────────────────────────
    //
    // Builds a row-major Rgb grid at any (pw × ph) resolution.
    // The terminal render calls this with pw=cols, ph=rows*2.
    // The canvas render calls this with pw=canvas_px_width, ph=canvas_px_height.

    pub(crate) fn build_pixel_grid(&self, pw: usize, ph: usize, t_abs: f64)
        -> Vec<Vec<(u8, u8, u8)>>
    {
        // Light from the upper left, slightly toward the viewer, and the
        // Blinn half-vector between it and the viewer (0, 0, 1).
        const LIGHT: (f64, f64, f64) = (-0.45, -0.55, 0.70);
        let ll = (LIGHT.0 * LIGHT.0 + LIGHT.1 * LIGHT.1 + LIGHT.2 * LIGHT.2).sqrt();
        let l = (LIGHT.0 / ll, LIGHT.1 / ll, LIGHT.2 / ll);
        let hl = (l.0 * l.0 + l.1 * l.1 + (l.2 + 1.0) * (l.2 + 1.0)).sqrt();
        let half = (l.0 / hl, l.1 / hl, (l.2 + 1.0) / hl);

        let hue_shift = t_abs * 0.05;
        let mut pix = vec![vec![(4u8, 4u8, 12u8); pw]; ph];

        for py in 0..ph {
            for px in 0..pw {
                let mut field      = 0.0_f64;
                let mut dom_hue    = 0.0_f64;
                let mut dom_weight = 0.0_f64;
                let mut gx         = 0.0_f64;
                let mut gy         = 0.0_f64;

                for b in &self.balls {
                    // Half-block pixels are square, so x and y use the same scale.
                    let dx = px as f64 - b.x;
                    let dy = py as f64 - b.y;
                    let d2 = dx * dx + dy * dy;
                    if d2 < 1e-6 { continue; }
                    let contrib = b.r * b.r / d2;
                    field += contrib;
                    if contrib > dom_weight { dom_weight = contrib; dom_hue = b.hue; }
                    gx += -2.0 * b.r * b.r * dx / (d2 * d2);
                    gy += -2.0 * b.r * b.r * dy / (d2 * d2);
                }

                if field >= THRESHOLD {
                    // Shade each blob as a dome. `rho` is how far out from the
                    // middle this pixel is (0 centre, 1 edge); for a lone ball
                    // sqrt(THRESHOLD / field) is exactly distance / edge radius.
                    // The surface faces the viewer in the middle and tilts
                    // outward (away from the field gradient) toward the edge.
                    let rho = (THRESHOLD / field).sqrt().min(1.0);
                    let gn  = (gx * gx + gy * gy).sqrt().max(1e-9);
                    let (ox, oy) = (-gx / gn, -gy / gn);
                    let n = (ox * rho, oy * rho, (1.0 - rho * rho).max(0.0).sqrt());

                    let diff = (n.0 * l.0 + n.1 * l.1 + n.2 * l.2).max(0.0);
                    let spec = (n.0 * half.0 + n.1 * half.1 + n.2 * half.2).max(0.0).powi(24);
                    let base = hue_rgb(dom_hue + hue_shift);
                    let shade = |c: u8| (c as f64 * (0.25 + 0.75 * diff) + spec * 200.0).min(255.0) as u8;
                    pix[py][px] = (shade(base.0), shade(base.1), shade(base.2));
                } else if field >= GLOW_THRESH {
                    let t    = ((field - GLOW_THRESH) / (THRESHOLD - GLOW_THRESH)).powi(2);
                    let base = hue_rgb(dom_hue + hue_shift);
                    let glow = ((base.0 as f64 * 0.4) as u8,
                                (base.1 as f64 * 0.4) as u8,
                                (base.2 as f64 * 0.4) as u8);
                    let bg   = pix[py][px];
                    pix[py][px] = (
                        (bg.0 as f64 + (glow.0 as f64 - bg.0 as f64) * t) as u8,
                        (bg.1 as f64 + (glow.1 as f64 - bg.1 as f64) * t) as u8,
                        (bg.2 as f64 + (glow.2 as f64 - bg.2 as f64) * t) as u8,
                    );
                }
            }
        }
        pix
    }
}
