// ===================================================================
//  src/upscale.rs  —  world grid → screen pixels (web only)
// ===================================================================
//
//  Modes draw into a small "world" frame the same size as the
//  terminal's half-block pixel grid, so the web shows exactly what the
//  terminal shows. This module enlarges that frame to the canvas's real
//  screen resolution, so the browser never stretches (and blurs) it.
//
//  HOW A SCREEN PIXEL IS COLOURED
//  Each screen pixel sits somewhere between two world pixels. Along each
//  axis we store, per screen column / row:
//      i0, i1  — the two neighbouring world pixels
//      w       — how far toward i1 to blend (0..=256)
//  The final colour is a 2-D blend of the four neighbours using those
//  weights. The weights depend only on the canvas size, so they are
//  computed once into lookup tables and reused every frame.
//
//  The weight curve is what gives each style its look. With `t` the
//  position between the two world-pixel centres (0..1):
//
//    Square — a hard step at t = 0.5, but anti-aliased over exactly one
//             screen pixel. Blocks are crisp and evenly sized even when
//             the scale isn't a whole number. Looks like the terminal.
//
//    Sine   — 0.5 − 0.5·cos(π·t′), where t′ squeezes t toward the edge:
//                 t′ = clamp((t − 0.5)·k + 0.5, 0, 1)
//             k = 1 is fully soft; larger k keeps each world pixel's own
//             colour over more of its area and slopes only near the
//             edge. `sharpness` (0..1) maps to k between 1 and the
//             screen-pixels-per-world-pixel ratio.
//
//  ADDING A STYLE
//  A new style (for example shape-aware rounding that looks at more
//  neighbours) adds a `PixelStyle` variant and either a weight curve in
//  `weight()` or its own pass in `Upscaler::run`.
// ===================================================================

use crate::canvas::PixelFrame;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelStyle {
    Square,
    Sine,
}

impl PixelStyle {
    pub fn from_idx(idx: u8) -> Self {
        match idx {
            1 => PixelStyle::Sine,
            _ => PixelStyle::Square,
        }
    }
}

/// One axis of the lookup table: for each screen column (or row), the two
/// world pixels it blends and the 0..=256 weight toward the second.
#[derive(Default)]
struct AxisTable {
    i0: Vec<u32>,
    i1: Vec<u32>,
    w:  Vec<u16>,
}

impl AxisTable {
    fn build(src: u32, dst: u32, style: PixelStyle, sharpness: f64) -> Self {
        let mut table = AxisTable {
            i0: Vec::with_capacity(dst as usize),
            i1: Vec::with_capacity(dst as usize),
            w:  Vec::with_capacity(dst as usize),
        };
        if src == 0 || dst == 0 { return table; }

        let ratio = dst as f64 / src as f64; // screen pixels per world pixel
        let last  = src as i64 - 1;

        for d in 0..dst {
            // Centre of this screen pixel, in world-pixel coordinates where
            // world pixel i has its centre at i.
            let s  = (d as f64 + 0.5) / ratio - 0.5;
            let f  = s.floor();
            let t  = s - f;
            let i0 = (f as i64).clamp(0, last) as u32;
            let i1 = (f as i64 + 1).clamp(0, last) as u32;

            let wt = weight(t, style, sharpness, ratio);
            table.i0.push(i0);
            table.i1.push(i1);
            table.w.push((wt * 256.0).round().clamp(0.0, 256.0) as u16);
        }
        table
    }
}

/// Blend weight toward the second world pixel, for position `t` in 0..1.
fn weight(t: f64, style: PixelStyle, sharpness: f64, ratio: f64) -> f64 {
    match style {
        PixelStyle::Square => {
            // Box-filter coverage of the edge at t = 0.5 by a screen pixel
            // 1/ratio world pixels wide. When enlarging (ratio ≥ 1) only
            // the one screen pixel straddling the edge is blended.
            let k = ratio.max(1.0);
            ((t - 0.5) * k + 0.5).clamp(0.0, 1.0)
        }
        PixelStyle::Sine => {
            let k = 1.0 + sharpness.clamp(0.0, 1.0) * (ratio - 1.0).max(0.0);
            let tp = ((t - 0.5) * k + 0.5).clamp(0.0, 1.0);
            0.5 - 0.5 * (std::f64::consts::PI * tp).cos()
        }
    }
}

/// Cached lookup tables for one (world size, screen size, style) setup.
pub struct Upscaler {
    style:     PixelStyle,
    sharpness: f64,
    src:       (u32, u32),
    dst:       (u32, u32),
    xs:        AxisTable,
    ys:        AxisTable,
    /// World rows already widened to screen width (pass 1 output).
    wide:      Vec<u8>,
}

impl Upscaler {
    pub fn new(style: PixelStyle, sharpness: f64) -> Self {
        Self {
            style,
            sharpness,
            src: (0, 0),
            dst: (0, 0),
            xs: AxisTable::default(),
            ys: AxisTable::default(),
            wide: Vec::new(),
        }
    }

    pub fn set_style(&mut self, style: PixelStyle, sharpness: f64) {
        if style != self.style || (sharpness - self.sharpness).abs() > 1e-9 {
            self.style = style;
            self.sharpness = sharpness;
            self.src = (0, 0); // force a rebuild on the next run
        }
    }

    fn ensure_tables(&mut self, src: (u32, u32), dst: (u32, u32)) {
        if self.src == src && self.dst == dst { return; }
        self.xs  = AxisTable::build(src.0, dst.0, self.style, self.sharpness);
        self.ys  = AxisTable::build(src.1, dst.1, self.style, self.sharpness);
        self.src = src;
        self.dst = dst;
    }

    /// Enlarge `src` (the world frame) into `dst` (the screen frame).
    ///
    /// Two passes, so most of the work happens on the small world grid:
    ///   1. Widen every world row to screen width (horizontal blend).
    ///      Only world_h rows, e.g. 80, however tall the screen is.
    ///   2. For each screen row, blend the two widened rows it sits
    ///      between. A screen row entirely inside one world row (weight 0)
    ///      is a plain memory copy, which is most rows in Square style.
    pub fn run(&mut self, src: &PixelFrame, dst: &mut PixelFrame) {
        self.ensure_tables((src.width, src.height), (dst.width, dst.height));

        let sw = src.width as usize;
        let sh = src.height as usize;
        let dw = dst.width as usize;
        let stride = dw * 4;

        // Pass 1: widen each world row into `self.wide` (RGBA, alpha 255).
        self.wide.resize(sh * stride, 255);
        for sy in 0..sh {
            let s_row = &src.pixels[sy * sw * 4..(sy + 1) * sw * 4];
            let w_row = &mut self.wide[sy * stride..(sy + 1) * stride];
            for (dx, out) in w_row.chunks_exact_mut(4).enumerate() {
                let p0 = self.xs.i0[dx] as usize * 4;
                let p1 = self.xs.i1[dx] as usize * 4;
                let wx = self.xs.w[dx] as u32;
                if wx == 0 {
                    out[..3].copy_from_slice(&s_row[p0..p0 + 3]);
                } else if wx == 256 {
                    out[..3].copy_from_slice(&s_row[p1..p1 + 3]);
                } else {
                    let ix = 256 - wx;
                    for c in 0..3 {
                        let v = s_row[p0 + c] as u32 * ix + s_row[p1 + c] as u32 * wx;
                        out[c] = ((v + 128) >> 8) as u8;
                    }
                }
            }
        }

        // Pass 2: blend widened rows vertically into the screen frame.
        for (dy, row) in dst.pixels.chunks_exact_mut(stride).enumerate() {
            let r0 = self.ys.i0[dy] as usize * stride;
            let r1 = self.ys.i1[dy] as usize * stride;
            let wy = self.ys.w[dy] as u32;

            if wy == 0 {
                row.copy_from_slice(&self.wide[r0..r0 + stride]);
            } else if wy == 256 {
                row.copy_from_slice(&self.wide[r1..r1 + stride]);
            } else {
                let iy = 256 - wy;
                let a = &self.wide[r0..r0 + stride];
                let b = &self.wide[r1..r1 + stride];
                for i in 0..stride {
                    // Alpha is 255 in both rows, so it blends to 255 too.
                    row[i] = ((a[i] as u32 * iy + b[i] as u32 * wy + 128) >> 8) as u8;
                }
            }
        }
    }
}
