// ===== modes/matrix.rs =====
//
// Falling code. Each drop only lights up the cells it passes; the letter in
// a cell belongs to the cell and changes every second or so, which keeps the
// text readable instead of flickering every frame.

use crate::ansi::{rgb, RESET};
use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{hash, scale, Rgb};
use rand::RngExt;

struct Drop {
    x: i32,
    y: f64,
    speed: f64,
    length: f64,
    seed: i32,
}

const CHARSET_NAMES: &[&str] = &["Classic", "Katakana", "Binary", "Hex"];
const CHARSETS: &[&str] = &[
    "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ@#$%&*",
    "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ0123456789",
    "01",
    "0123456789ABCDEF",
];

pub struct MatrixMode {
    speed_factor: f64,
    color_provider: ColorProvider,
    drops: Vec<Drop>,
    dims: (u16, u16),

    // User settings (see `params`).
    /// Drops per column.
    density: f64,
    trail: f64,
    charset: usize,
}

impl MatrixMode {
    pub fn new(speed_factor: f64, color_provider: ColorProvider) -> Self {
        Self {
            speed_factor,
            color_provider,
            drops: Vec::new(),
            dims: (0, 0),
            density: 1.5,
            trail: 18.0,
            charset: 0,
        }
    }

    fn new_drop(&self, x: i32, y: f64) -> Drop {
        let mut rng = rand::rng();
        Drop {
            x,
            y,
            speed: rng.random_range(10.0..25.0) * self.speed_factor,
            length: (self.trail * rng.random_range(0.6..1.4)).max(2.0),
            seed: rng.random_range(0..10000),
        }
    }

    fn populate_drops(&mut self, width: u16, height: u16) {
        let mut rng = rand::rng();
        let count = ((width as f64 * self.density) as usize).max(1);
        // Spread evenly over the columns, and start anywhere so the screen
        // is not empty at first.
        self.drops = (0..count)
            .map(|i| {
                let x = ((i as f64 + rng.random_range(0.0..1.0)) / self.density) as i32 % width.max(1) as i32;
                self.new_drop(x, rng.random_range(-(height as f64)..height as f64))
            })
            .collect();
    }
}

impl Mode for MatrixMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.dims != (width, height) || self.drops.is_empty() {
            self.dims = (width, height);
            self.populate_drops(width, height);
        }

        let mut rng = rand::rng();
        for i in 0..self.drops.len() {
            let drop = &mut self.drops[i];
            drop.y += drop.speed * dt;
            // Back to the top once its tail fully clears the bottom.
            if drop.y - drop.length > height as f64 {
                let x = drop.x;
                self.drops[i] = self.new_drop(x, rng.random_range(-12.0..-1.0));
            }
        }
    }

    fn render(&self, width: u16, height: u16, t_abs: f64) -> String {
        let (w, h) = (width as usize, height as usize);
        // Brightness and colour of each cell; the brightest drop wins.
        let mut lit: Vec<(f64, Rgb)> = vec![(0.0, (0, 0, 0)); w * h];

        for drop in &self.drops {
            let base = self.color_provider.get_rgb(t_abs, drop.seed);
            let head = drop.y.floor() as i32;
            for i in 0..drop.length as i32 {
                let y = head - i;
                if drop.x < 0 || drop.x >= w as i32 || y < 0 || y >= h as i32 { continue; }
                let fade = 1.0 - i as f64 / drop.length;
                let cell = &mut lit[y as usize * w + drop.x as usize];
                if i == 0 {
                    *cell = (2.0, (240, 255, 245));
                } else if fade > cell.0 {
                    *cell = (fade, scale(base, 0.15 + 0.85 * fade));
                }
            }
        }

        let chars: Vec<char> = CHARSETS[self.charset].chars().collect();
        let mut out = String::with_capacity(w * h * 8);
        for y in 0..h {
            if y > 0 { out.push('\n'); }
            for x in 0..w {
                let (level, color) = lit[y * w + x];
                if level <= 0.0 {
                    out.push(' ');
                    continue;
                }
                // Each cell changes letter at its own pace, every 0.7–2.5 s.
                let (cx, cy) = (x as i32, y as i32);
                let period = 0.7 + 1.8 * hash(cx, cy, 1);
                let turn = (t_abs * self.speed_factor / period + hash(cx, cy, 2)) as u32;
                let pick = (hash(cx, cy, 3 + turn) * chars.len() as f64) as usize;
                out.push_str(&rgb(color.0, color.1, color.2));
                out.push(chars[pick.min(chars.len() - 1)]);
            }
            out.push_str(RESET);
        }
        out
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("charset", "Characters", CHARSET_NAMES, self.charset),
            Param::slider("density", "Density", 0.2, 3.0, 0.1, self.density),
            Param::slider("trail", "Trail length", 4.0, 40.0, 1.0, self.trail),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "charset" => self.charset = (value.round().max(0.0) as usize).min(CHARSETS.len() - 1),
            "density" => {
                self.density = value.clamp(0.2, 3.0);
                self.drops.clear(); // refilled on the next update
            }
            "trail" => {
                let next = value.clamp(4.0, 40.0);
                for d in &mut self.drops { d.length = (d.length * next / self.trail).max(2.0); }
                self.trail = next;
            }
            _ => {}
        }
    }
}
