// ===== src/modes/fireside.rs =====
//
// A log fire, on its own or in the fireplace of a dark room.
//
// The flames and the burning logs are in `fire.rs`; this file is what is
// round them. The room is painted once without light (`room`), with a
// second grid saying how much firelight reaches each pixel (`reach`), so
// the walls and furniture really flicker with the fire. Very large windows
// draw the same picture with bigger pixels.
//
// Settings: view, fire size, burn speed, flame colour, wind.

use crate::color::ColorProvider;
use crate::fire::{Fire, Settings, FLAMES};
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, hash, mix, scale, smoothstep, vnoise1, Canvas, Layer, Rgb};
use std::f64::consts::TAU;

const VIEWS: &[&str] = &["Just fire", "Fireplace"];

/// The dog, asleep with its nose on its paws. b coat, d shaded coat,
/// l light coat, k nose and closed eye, e ear.
const DOG: [&str; 8] = [
    "........bbbbbbb.....",
    "......bbbbbbbbbbb...",
    "..bbbbbbbbbbbbbbbb..",
    ".bbbeebbbbbbbbbbbbb.",
    "lbkbeebbbbbbddbbbbbb",
    "kllbeebbbbbddbbbbbbd",
    "lllllbdbbbbdbbbbbbdd",
    "..llllll.dlllllddddd",
];

struct Scene {
    cols: u16,
    rows: u16,
    k: usize,
    w: usize,
    h: usize,
    /// Corner of the fire's box.
    fx: i32,
    fy: i32,
    room: Layer,
    reach: Vec<f64>,
    /// Things that move, if there is room for them.
    window: Option<(i32, i32, i32, i32)>,
    clock: Option<(i32, i32)>,
    candles: Vec<(i32, i32)>,
    dog: Option<(i32, i32)>,
    fire: Fire,
}

pub struct FiresideMode {
    speed: f64,
    time: f64,
    scene: Option<Scene>,

    // User settings (see `params`)
    view: usize,
    set: Settings,
}

impl FiresideMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self { speed, time: 0.0, scene: None, view: 0, set: Settings { size: 1.0, burn: 1.0, wind: 0.2, flames: 0 } }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let (pw, ph) = (cols as usize, rows as usize * 2);
        let k = if ph >= 130 && pw >= 130 { 2 } else { 1 };
        let (w, h) = (pw.div_ceil(k), ph.div_ceil(k));
        self.scene = Some(if self.view == 0 { bare(cols, rows, k, w, h, &self.set) } else { fireplace(cols, rows, k, w, h, &self.set) });
    }

    fn paint(&self) -> Option<Canvas> {
        let s = self.scene.as_ref()?;
        let mut c = Canvas::from_layer(&s.room);
        if let Some(win) = s.window {
            self.paint_window(&mut c, win);
        }
        let glow = s.fire.glow();
        let light = s.fire.light();
        let dim = if self.view == 0 { (16, 16, 20) } else { (50, 52, 72) };
        for (p, r) in c.pix.iter_mut().zip(&s.reach) {
            if *r < 0.0 {
                continue; // it has its own light
            }
            let k = r * glow;
            let l = |a: u8, d: u8, f: u8| (a as f64 * (d as f64 + f as f64 * k) / 255.0).min(255.0) as u8;
            *p = (l(p.0, dim.0, light.0), l(p.1, dim.1, light.1), l(p.2, dim.2, light.2));
        }
        s.fire.paint(&mut c, s.fx, s.fy);
        let lit = |p: Rgb, x: i32, y: i32| {
            let r = s.reach[(y.clamp(0, s.h as i32 - 1) as usize) * s.w + x.clamp(0, s.w as i32 - 1) as usize].max(0.3) * glow * 0.88;
            let l = |a: u8, f: u8| (a as f64 * (0.24 + f as f64 / 255.0 * r)).min(255.0) as u8;
            (l(p.0, light.0), l(p.1, light.1), l(p.2, light.2))
        };
        if let Some((x, y)) = s.clock {
            self.paint_clock(&mut c, x, y);
        }
        for (i, &(x, y)) in s.candles.iter().enumerate() {
            let t = self.time * 5.0 + i as f64 * 3.0;
            let lean = ((vnoise1(t, 7) - 0.5) * 2.4).round() as i32;
            c.disk(x as f64, y as f64 - 1.0, 4.0, (255, 180, 90), 0.10);
            c.set(x, y, (255, 190, 80));
            c.set(x, y - 1, (255, 236, 170));
            if vnoise1(t * 1.3, 8) > 0.35 {
                c.set(x + lean, y - 2, (255, 200, 100));
            }
        }
        if let Some((x, y)) = s.dog {
            // Breathing lifts the back by a pixel.
            let breath = (self.time * TAU / 4.2).sin() > 0.1;
            let ear = (self.time * 0.13).fract() < 0.012;
            for (j, row) in DOG.iter().enumerate() {
                for (i, ch) in row.bytes().enumerate() {
                    let col = match ch {
                        b'b' => (206, 142, 82),
                        b'd' => (160, 102, 58),
                        b'l' => (240, 206, 160),
                        b'k' => (50, 34, 34),
                        b'e' => (134, 82, 50),
                        _ => continue,
                    };
                    let up = i32::from(breath && j < 3 && i > 5) + i32::from(ear && ch == b'e');
                    let (px, py) = (x + i as i32, y + j as i32);
                    c.set(px, py - up, lit(col, px, py));
                    if up > 0 && ch != b'e' {
                        c.set(px, py, lit(col, px, py));
                    }
                }
            }
        }
        Some(c)
    }

    /// Snow falling past the glass at night.
    fn paint_window(&self, c: &mut Canvas, (x0, y0, x1, y1): (i32, i32, i32, i32)) {
        let h = (y1 - y0).max(1);
        for i in 0..(x1 - x0) * h / 14 {
            let r = |k: u32| hash(i, 2, k);
            let fall = 4.0 + r(1) * 5.0;
            let y = (r(2) * h as f64 + self.time * fall).rem_euclid(h as f64);
            let x = r(3) * (x1 - x0) as f64 + (self.time * (0.5 + r(4)) + r(5) * TAU).sin() * 1.5;
            let (x, y) = (x0 + x.round() as i32, y0 + y as i32);
            // Not over the bars.
            if x > x0 && x < x1 && y > y0 && y < y1 && x != (x0 + x1) / 2 && y != (y0 + y1) / 2 {
                c.set(x, y, scale((226, 234, 250), 0.6 + 0.4 * r(6)));
            }
        }
    }

    fn paint_clock(&self, c: &mut Canvas, x: i32, y: i32) {
        let hand = |c: &mut Canvas, turn: f64, len: f64, col: Rgb| {
            for i in 1..=(len * 2.0) as i32 {
                let r = i as f64 / 2.0;
                c.put(x as f64 + (turn * TAU).sin() * r, y as f64 - (turn * TAU).cos() * r, col, 1.0);
            }
        };
        // Starts at ten past nine and keeps real time.
        let t = self.time / 3600.0 + 1.0 / 6.0;
        hand(c, (9.0 + t) / 12.0, 1.6, (60, 44, 40));
        hand(c, t, 2.6, (60, 44, 40));
        // The pendulum.
        let swing = (self.time * TAU / 2.0).sin() * 1.6;
        c.put(x as f64 + swing, y as f64 + 6.0, (244, 200, 96), 1.0);
    }
}

// ── The two views ───────────────────────────────────────────────────

/// Only the fire: dark all round, with its light on the ground.
fn bare(cols: u16, rows: u16, k: usize, w: usize, h: usize, set: &Settings) -> Scene {
    let mut room = Layer::new(w, h);
    let mut reach = vec![0.0; w * h];
    let hearth = h as f64 * 0.90;
    let (cx, cy) = (w as f64 / 2.0, h as f64 * 0.78);
    for y in 0..h {
        for x in 0..w {
            let (xf, yf) = (x as f64, y as f64);
            let d = ((xf - cx) / (h as f64 * 1.25)).hypot((yf - cy) / (h as f64 * 0.95));
            let i = y * w + x;
            if yf >= hearth {
                // Flat stones, wider towards the front.
                let p = 0.8 + (yf - hearth) / (h as f64 - hearth).max(1.0);
                let row = ((yf - hearth) / 3.5) as i32;
                let along = (xf - cx) / p + if row % 2 == 0 { 0.0 } else { 7.0 };
                let gap = along.rem_euclid(14.0) < 0.9 || (yf - hearth).rem_euclid(3.5) < 0.9;
                let tone = 0.85 + 0.3 * hash((along / 14.0).floor() as i32, row, 3);
                room.set(x as i32, y as i32, scale((150, 132, 124), if gap { 0.5 } else { tone }));
                reach[i] = 1.25 * (1.0 - d).max(0.0);
            } else {
                room.set(x as i32, y as i32, (120, 74, 66));
                reach[i] = 0.62 * (1.0 - d).max(0.0).powf(1.6);
            }
        }
    }
    let fh = (h as f64 * 0.96).round() as usize;
    Scene { cols, rows, k, w, h, fx: 0, fy: 0, room, reach, window: None, clock: None, candles: Vec::new(), dog: None, fire: Fire::new(w, fh.max(1), set) }
}

struct Painter<'a> {
    l: &'a mut Layer,
}

impl Painter<'_> {
    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, f: impl Fn(i32, i32) -> Rgb) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.l.set(x, y, f(x, y));
            }
        }
    }
}

/// The fire in its fireplace, and as much of the room as fits.
fn fireplace(cols: u16, rows: u16, k: usize, w: usize, h: usize, set: &Settings) -> Scene {
    let (wi, hi) = (w as i32, h as i32);
    let hf = h as f64;
    let mut room = Layer::new(w, h);
    let mut p = Painter { l: &mut room };
    let cx = wi / 2;
    let floor = (hf * 0.80).round() as i32;

    // Papered wall over wood panels, and a plank floor.
    let rail = (hf * 0.52) as i32;
    p.rect(0, 0, wi - 1, floor - 1, |x, y| {
        if y < rail {
            let (a, b) = ((x + 4 * (y / 8 % 2)).rem_euclid(8), y.rem_euclid(8));
            let leaf = matches!((a, b), (3, 2) | (3, 3) | (2, 3) | (4, 3) | (3, 4));
            if leaf { (176, 92, 84) } else { (146, 66, 68) }
        } else if y < rail + 2 {
            (150, 98, 62)
        } else {
            let a = x.rem_euclid(12);
            scale((118, 74, 48), if a == 0 || y == floor - 1 { 0.6 } else if a == 1 { 1.2 } else { 0.95 + 0.1 * hash(x, y / 5, 5) })
        }
    });
    p.rect(0, floor, wi - 1, hi - 1, |x, y| {
        let d = (y - floor) as f64;
        let board = (d / 3.6) as i32;
        let joint = (x + board * 17).rem_euclid(34) == 0;
        let seam = d.rem_euclid(3.6) < 0.95;
        scale((164, 104, 64), if seam || joint { 0.62 } else { 0.92 + 0.16 * hash(x / 5, board, 6) })
    });

    // Sizes of the fireplace.
    let half = ((hf * 0.34) as i32).min(wi / 2 - 6).max(3);
    let open_h = ((hf * 0.42) as i32).max(3);
    let base = floor + (hf * 0.03) as i32;
    let top = base - open_h;
    let side = ((hf * 0.09) as i32).max(1);
    let mantel = top - side - 1;
    let stone = |x: i32, y: i32| {
        let row = (y + 200).div_euclid(4);
        let a = x + 400 + if row % 2 == 0 { 0 } else { 4 };
        let gap = (y + 200).rem_euclid(4) == 0 || a.rem_euclid(8) == 0;
        let top_edge = (y + 200).rem_euclid(4) == 1;
        scale((166, 154, 150), if gap { 0.55 } else { 0.82 + 0.26 * hash(a / 8, row, 7) + if top_edge { 0.08 } else { 0.0 } })
    };
    // Chimney breast, surround, and the mantel shelf.
    p.rect(cx - half - side + 2, 0, cx + half + side - 2, mantel, |x, y| scale(stone(x, y), 0.8));
    p.rect(cx - half - side, mantel, cx + half + side, base, stone);
    p.rect(cx - half - side - 3, mantel - 2, cx + half + side + 3, mantel, |x, y| {
        scale((150, 92, 54), if y == mantel - 2 { 1.25 } else if y == mantel { 0.7 } else { 0.95 + 0.1 * hash(x / 4, 0, 8) })
    });
    // The opening, with a slightly arched top and sooty bricks inside.
    let arch = |x: i32| top + (((x - cx) as f64 / half as f64).powi(2) * hf * 0.05).round() as i32;
    for x in cx - half..=cx + half {
        for y in arch(x)..=base {
            let brick = (y.rem_euclid(3) == 0) || (x + (y / 3 % 2) * 3).rem_euclid(6) == 0;
            let soot = 0.35 + 0.5 * (y - top) as f64 / open_h as f64;
            p.l.set(x, y, scale((132, 74, 60), soot * if brick { 0.6 } else { 1.0 }));
        }
        p.l.set(x, arch(x) - 1, (214, 200, 188));
    }
    // The hearth stone in front.
    p.rect(cx - half - side - 4, base + 1, cx + half + side + 4, base + 3, |x, y| scale((176, 164, 158), if y == base + 1 { 1.1 } else if x.rem_euclid(13) == 0 { 0.6 } else { 0.8 }));

    // Along the shelf.
    let shelf = mantel - 3;
    let mut clock = None;
    let mut candles = Vec::new();
    if shelf > 13 && half > 14 {
        for dy in 0..12 {
            for dx in -5..=5i32 {
                if dy > 8 && dx.abs() > 14 - dy {
                    continue;
                }
                let r2 = dx * dx + (dy - 7) * (dy - 7);
                let col = if r2 <= 11 { (240, 230, 206) } else if dy < 3 && dx.abs() < 3 { (60, 36, 28) } else { (136, 78, 44) };
                p.l.set(cx + dx, shelf - dy, col);
            }
        }
        clock = Some((cx, shelf - 7));
        for (i, dx) in [-half + 2, -half + 7, half - 4].into_iter().enumerate() {
            let tall = [6, 4, 5][i];
            for dy in 0..tall {
                p.l.set(cx + dx, shelf - dy, (238, 228, 208));
                p.l.set(cx + dx + 1, shelf - dy, (200, 186, 166));
            }
            p.l.set(cx + dx - 1, shelf, (208, 164, 72));
            p.l.set(cx + dx + 2, shelf, (208, 164, 72));
            candles.push((cx + dx, shelf - tall));
        }
        // A plant in a pot.
        let px = cx + half - 11;
        p.rect(px - 2, shelf - 2, px + 2, shelf, |_, _| (90, 120, 160));
        for (dx, dy) in [(0, 3), (0, 4), (0, 5), (-1, 4), (1, 5), (-2, 5), (2, 4), (-3, 4), (3, 3), (-1, 6), (1, 7), (-2, 6)] {
            p.l.set(px + dx, shelf - dy, if (dx + dy) % 2 == 0 { (96, 160, 90) } else { (64, 126, 74) });
        }
    }

    // Beside it: a window on the left, bookshelves on the right.
    let left = cx - half - side - 6;
    let right = cx + half + side + 7;
    let mut window = None;
    if left > 24 {
        let (x0, x1) = (left / 2 - 11, left / 2 + 11);
        let (y0, y1) = ((hf * 0.10) as i32, (hf * 0.47) as i32);
        p.rect(x0 - 2, y0 - 2, x1 + 2, y1 + 2, |_, _| (186, 150, 108));
        p.rect(x0, y0, x1, y1, |x, y| {
            if x == (x0 + x1) / 2 || y == (y0 + y1) / 2 {
                return (170, 134, 94);
            }
            // Night over snowy hills.
            let hill = y1 as f64 - 5.0 - 3.0 * (x as f64 * 0.22).sin();
            if y as f64 >= hill { (150, 168, 204) } else { mix((22, 30, 66), (54, 66, 112), (y - y0) as f64 / (y1 - y0) as f64) }
        });
        p.rect(x0 - 4, y1 + 2, x1 + 4, y1 + 3, |_, y| if y == y1 + 2 { (210, 176, 130) } else { (140, 104, 70) });
        for x in x0..=x1 {
            if x != (x0 + x1) / 2 {
                p.l.set(x, y1, (226, 234, 250));
                if hash(x, 0, 9) > 0.35 {
                    p.l.set(x, y1 - 1, (214, 224, 244));
                }
            }
        }
        // Curtains.
        for y in y0 - 4..=y1 + 5 {
            let pull = ((y - y0) as f64 / (y1 - y0) as f64 * 3.0).clamp(0.0, 2.5) as i32;
            for i in 0..6 - pull {
                let col = scale((196, 70, 72), [1.0, 0.8, 1.1, 0.85, 1.05, 0.75][i as usize]);
                p.l.set(x0 - 4 + i, y, col);
                p.l.set(x1 + 4 - i, y, col);
            }
        }
        p.rect(x0 - 6, y0 - 5, x1 + 6, y0 - 5, |_, _| (214, 170, 80));
        window = Some((x0, y0, x1, y1));
    }
    if wi - right > 24 {
        let mid = (right + wi) / 2;
        let (x0, x1) = (mid - 13, mid + 13);
        let y0 = (hf * 0.10) as i32;
        p.rect(x0, y0, x1, floor, |x, y| scale((120, 72, 44), if x == x0 || y == y0 { 1.25 } else { 0.95 }));
        let tall = 11;
        let mut y = y0 + 2;
        let mut n = 0;
        while y + tall - 2 < floor {
            p.rect(x0 + 2, y, x1 - 2, y + tall - 3, |_, _| (52, 32, 26));
            let mut x = x0 + 2;
            while x < x1 - 2 {
                n += 1;
                let book = n;
                let r = |k: u32| hash(book, y, k);
                let wide = 1 + (r(1) * 2.4) as i32;
                if r(2) < 0.10 {
                    x += 3;
                    continue;
                }
                let high = 5 + (r(3) * 4.0) as i32;
                let col = [(196, 74, 66), (70, 118, 170), (90, 146, 96), (214, 168, 80), (150, 96, 160), (212, 196, 168)][(r(4) * 6.0) as usize % 6];
                for xx in x..(x + wide).min(x1 - 1) {
                    for i in 0..high {
                        p.l.set(xx, y + tall - 3 - i, scale(col, if i == high - 2 { 1.3 } else if xx == x { 1.0 } else { 0.82 }));
                    }
                }
                x += wide;
            }
            y += tall;
        }
    }

    // A rug, a basket of logs, and the dog.
    let rug = (base + 5).min(hi - 1);
    let rug_half = (half as f64 * 1.5).min(cx as f64 - 1.0);
    for y in rug..hi {
        let wide = rug_half + (y - rug) as f64 * 1.2;
        for x in (cx as f64 - wide) as i32..=(cx as f64 + wide) as i32 {
            let e = 1.0 - ((x - cx) as f64 / wide).abs();
            let line = y == rug || e * wide < 2.0;
            let mark = (x - cx + 300).rem_euclid(12) - 6;
            let gem = mark.abs() + (y - rug - 5).abs() * 2 < 6;
            p.l.set(x, y, if line { (232, 200, 140) } else if gem { (226, 170, 90) } else if e * wide < 5.0 { (70, 90, 130) } else { (168, 52, 58) });
        }
    }
    let mut dog = None;
    if left > 14 {
        let bx = cx + half + side + 8;
        for dy in 0..7 {
            for dx in 0..13 {
                p.l.set(bx + dx, base + 2 - dy, scale((170, 120, 70), if (dx + dy) % 2 == 0 { 1.05 } else { 0.7 }));
            }
        }
        for (i, (dx, dy)) in [(2, 8), (6, 8), (10, 8), (4, 11), (8, 11)].into_iter().enumerate() {
            for y in -1..=1i32 {
                for x in -1..=1i32 {
                    let edge = x.abs() + y.abs() == 2;
                    p.l.set(bx + dx + x, base + 2 - dy + y, if edge { (110, 72, 48) } else if x == 0 && y == 0 { (180, 134, 84) } else { scale((220, 176, 116), 1.0 - 0.06 * i as f64) });
                }
            }
        }
        dog = Some((cx - half - side - 2, (base + 4).min(hi - 9)));
    } else if wi > 30 && hi - base > 13 {
        dog = Some((cx - 10, base + 6));
    }

    // How much of the fire's light reaches each place.
    let mut reach = vec![0.0; w * h];
    let (lx, ly) = (cx as f64, base as f64 - open_h as f64 * 0.35);
    for y in 0..hi {
        for x in 0..wi {
            let (dx, dy) = (x as f64 - lx, y as f64 - ly);
            let i = (y * wi + x) as usize;
            let inside = (x - cx).abs() <= half && y >= arch(x) && y <= base;
            reach[i] = if inside {
                1.15 * (1.0 - 0.6 * (dx.hypot(dy) / open_h as f64).min(1.0))
            } else if y > base {
                1.35 * (1.0 - (dx.hypot(dy * 0.8) / (hf * 1.15)).min(1.0)).powf(1.2) + 0.08
            } else {
                // The wall round the opening is lit from the side.
                let near = 1.0 - (dx.abs().max(dy.abs() * 1.1) - half as f64).max(0.0) / (hf * 0.95);
                0.70 * near.max(0.0).powf(1.5) + 0.10 * smoothstep(1.0, 0.0, y as f64 / hf)
            };
        }
    }
    if let Some((x0, y0, x1, y1)) = window {
        for y in y0..=y1 {
            for x in x0..=x1 {
                if x != (x0 + x1) / 2 && y != (y0 + y1) / 2 {
                    reach[(y * wi + x) as usize] = -1.0;
                }
            }
        }
    }
    let fw = (half * 2 - 1).max(1) as usize;
    let fh = open_h.max(1) as usize;
    Scene { cols, rows, k, w, h, fx: cx - half + 1, fy: top + 1, room, reach, window, clock, candles, dog, fire: Fire::new(fw, fh, set) }
}

impl Mode for FiresideMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if width == 0 || height == 0 {
            return;
        }
        if self.scene.as_ref().is_none_or(|s| (s.cols, s.rows) != (width, height)) {
            self.resize(width, height);
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        if let Some(s) = &mut self.scene {
            s.fire.update(dt, &self.set);
        }
    }

    fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
        match (&self.scene, self.paint()) {
            (Some(s), Some(c)) if (s.cols, s.rows) == (width, height) => c.enlarged(s.k, width as usize, height as usize * 2).to_half_blocks(),
            _ => blank(width as usize, height as usize),
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("view", "View", VIEWS, self.view),
            Param::slider("size", "Fire size", 0.5, 1.5, 0.1, self.set.size),
            Param::slider("burn", "Burn speed", 0.5, 5.0, 0.5, self.set.burn),
            Param::choice("flames", "Flame colour", FLAMES, self.set.flames),
            Param::slider("wind", "Wind", 0.0, 1.0, 0.1, self.set.wind),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "view" => {
                let v = (value.round() as usize).min(VIEWS.len() - 1);
                if v != self.view {
                    self.view = v;
                    self.scene = None;
                }
            }
            "size" => self.set.size = value.clamp(0.5, 1.5),
            "burn" => self.set.burn = value.clamp(0.5, 5.0),
            "flames" => self.set.flames = (value.round() as usize).min(FLAMES.len() - 1),
            "wind" => self.set.wind = value.clamp(0.0, 1.0),
            _ => {}
        }
    }
}
