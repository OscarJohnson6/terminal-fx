// ===== src/sprite.rs =====
//
// SMALL PICTURES MADE OF LETTERS
//
// A picture is a list of rows, facing right. Each letter stands for a
// colour, and '.' (or any letter without one) is see-through:
//
//   const FISH: &[&str] = &["t.bbb.", "ttbbeb", "t.bbb."];
//
// `Sprite` says where and how to draw one picture. `Look` is for anything
// that has a look of its own: an animal, a villager, a kind of ant. Each
// one only says which picture and which colours it has:
//
//   impl Look for Animal {
//       fn rows(&self, _t: f64) -> &'static [&'static str] { FISH }
//       fn ink(&self, ch: u8) -> Option<Ink> { ... }
//   }
//
// and gets `draw` for free. What it does and where it goes stays in the
// mode, because that is different every time.

use crate::pixel::{Canvas, Rgb};

/// One picture, ready to draw.
#[derive(Clone, Copy)]
pub struct Sprite<'a> {
    rows: &'a [&'a str],
    left: i32,
    top: i32,
    size: f64,
    flip: bool,
    alpha: f64,
}

impl<'a> Sprite<'a> {
    /// With its top-left corner at a pixel.
    pub fn at(rows: &'a [&'a str], left: i32, top: i32) -> Self {
        Self { rows, left, top, size: 1.0, flip: false, alpha: 1.0 }
    }

    /// With its middle at (x, y).
    pub fn centred(rows: &'a [&'a str], x: f64, y: f64) -> Self {
        let (w, h) = (rows[0].len() as f64, rows.len() as f64);
        Self::at(rows, (x - w / 2.0).round() as i32, (y - h / 2.0).round() as i32)
    }

    /// `size` times as big, with its feet at (x, y).
    pub fn standing(rows: &'a [&'a str], x: f64, y: f64, size: f64) -> Self {
        let mut s = Self::at(rows, 0, 0).size(size);
        let (w, h) = s.pixels();
        s.left = (x - w as f64 / 2.0).round() as i32;
        s.top = y.round() as i32 - h + 1;
        s
    }

    pub fn size(mut self, size: f64) -> Self {
        self.size = size;
        self
    }

    /// Face left instead.
    pub fn flip(mut self, flip: bool) -> Self {
        self.flip = flip;
        self
    }

    pub fn alpha(mut self, alpha: f64) -> Self {
        self.alpha = alpha;
        self
    }

    /// Its width and height on screen.
    fn pixels(&self) -> (i32, i32) {
        let grow = |n: usize| (n as f64 * self.size).round().max(1.0) as i32;
        (grow(self.rows[0].len()), grow(self.rows.len()))
    }

    pub fn draw(self, c: &mut Canvas, ink: impl Fn(u8) -> Option<Rgb>) {
        self.draw_waving(c, |_| 0.0, ink);
    }

    /// Draw with every column moved down by `wave`, which is given how far
    /// back the column is: 0 at the nose, 1 at the tail.
    pub fn draw_waving(self, c: &mut Canvas, wave: impl Fn(f64) -> f64, ink: impl Fn(u8) -> Option<Rgb>) {
        let (w, h) = self.pixels();
        // Which letter covers the middle of pixel `i`.
        let pick = |i: i32, pixels: i32, letters: usize| (((i as f64 + 0.5) / pixels as f64 * letters as f64) as usize).min(letters - 1);
        for px in 0..w {
            let i = pick(px, w, self.rows[0].len());
            let i = if self.flip { self.rows[0].len() - 1 - i } else { i };
            let down = wave(1.0 - i as f64 / self.rows[0].len() as f64).round() as i32;
            for py in 0..h {
                let row = self.rows[pick(py, h, self.rows.len())].as_bytes();
                if let Some(col) = row.get(i).and_then(|&ch| ink(ch)) {
                    c.blend(self.left + px, self.top + py + down, col, self.alpha);
                }
            }
        }
    }
}

/// A colour of a `Look`.
#[derive(Clone, Copy)]
pub enum Ink {
    /// Lit by whatever light there is.
    Lit(Rgb),
    /// Always this bright: eyes, lamps, windows.
    Bright(Rgb),
}

pub trait Look {
    /// Its picture at time `t`. Return different ones to animate it.
    fn rows(&self, t: f64) -> &'static [&'static str];

    /// The colour of a letter, or None to see through it.
    fn ink(&self, ch: u8) -> Option<Ink>;

    /// How far down the part `back` of the way to the tail is bent.
    fn wave(&self, _t: f64, _back: f64) -> f64 {
        0.0
    }

    /// Draw it with its middle at (x, y), its colours put through `light`.
    fn draw(&self, c: &mut Canvas, x: f64, y: f64, right: bool, t: f64, light: impl Fn(Rgb) -> Rgb) {
        Sprite::centred(self.rows(t), x, y).flip(!right).draw_waving(
            c,
            |back| self.wave(t, back),
            |ch| {
                self.ink(ch).map(|ink| match ink {
                    Ink::Lit(p) => light(p),
                    Ink::Bright(p) => p,
                })
            },
        );
    }
}
