// ===== src/leaf.rs =====
//
// Leaves whose shape and colour come from a few numbers.
//
// A `LeafKind` describes one sort of leaf: how many lobes it has, how
// deep they cut, how long and narrow it is, and its colours through the
// year. One formula turns that into pixels at any size and angle, so a
// new kind of tree only needs a new `LeafKind`, not new drawing code.
//
// The year runs 0..1: spring from 0, summer from 0.25, autumn from 0.5,
// winter from 0.75.

use crate::pixel::{mix, Canvas, Rgb};

pub struct LeafKind {
    /// Lobes around the edge (0 = smooth).
    pub lobes: f64,
    /// How deep the gaps between lobes cut in, 0..1.
    pub cut: f64,
    /// Length divided by width.
    pub length: f64,
    pub spring: Rgb,
    pub summer: Rgb,
    /// Each leaf picks somewhere along these.
    pub autumn: [Rgb; 4],
}

pub const OAK: LeafKind = LeafKind {
    lobes: 5.0,
    cut: 0.35,
    length: 1.35,
    spring: (158, 206, 88),
    summer: (72, 142, 58),
    autumn: [(228, 188, 62), (232, 140, 44), (206, 78, 40), (150, 74, 44)],
};

/// Spring blossom: a five-petalled flower is a "leaf" that never changes.
pub const BLOSSOM: LeafKind = LeafKind {
    lobes: 5.0,
    cut: 0.45,
    length: 1.0,
    spring: (255, 206, 222),
    summer: (255, 232, 238),
    autumn: [(255, 206, 222); 4],
};

impl LeafKind {
    /// How much of the pixel at (dx, dy) from the leaf's centre it
    /// covers, 0..1, for a leaf of this `size` (radius) and `angle`.
    pub fn cover(&self, dx: f64, dy: f64, size: f64, angle: f64) -> f64 {
        let (s, c) = angle.sin_cos();
        let u = (dx * c + dy * s) / self.length.sqrt();
        let v = (dy * c - dx * s) * self.length.sqrt();
        let r = (u * u + v * v).sqrt();
        let edge = size * (1.0 - self.cut * (0.5 - 0.5 * (self.lobes * v.atan2(u)).cos()));
        (edge - r + 0.5).clamp(0.0, 1.0)
    }

    /// The leaf's colour at a point in the year. `turn` is when this
    /// leaf starts to change and `pick` (0..1) its own autumn shade.
    pub fn color(&self, year: f64, turn: f64, pick: f64) -> Rgb {
        let green = mix(self.spring, self.summer, (year - 0.14) / 0.16);
        let p = pick.clamp(0.0, 0.999) * 3.0;
        let i = p as usize;
        let autumn = mix(self.autumn[i], self.autumn[i + 1], p - i as f64);
        mix(green, autumn, (year - turn) / 0.06)
    }

    pub fn paint(&self, c: &mut Canvas, x: f64, y: f64, size: f64, angle: f64, col: Rgb, alpha: f64) {
        let reach = (size * self.length.sqrt() + 0.5).ceil() as i32;
        let (cx, cy) = (x.round() as i32, y.round() as i32);
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let (px, py) = (cx + dx, cy + dy);
                let k = self.cover(px as f64 - x, py as f64 - y, size, angle);
                if k > 0.05 {
                    c.blend(px, py, col, k * alpha);
                }
            }
        }
    }
}
