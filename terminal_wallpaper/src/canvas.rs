// ===================================================================
//  src/canvas.rs  —  pixel frame buffer
// ===================================================================
//  PixelFrame is the render target for canvas/WASM modes.
//  It replaces the ANSI String that terminal modes return.
//
//  Modes that already build a Vec<Vec<Rgb>> internally (metaballs,
//  plasma, warp, etc.) implement canvas_render() by filling this
//  frame instead of encoding half-block ANSI characters.
// ===================================================================

pub type Rgb = (u8, u8, u8);

/// Flat RGBA pixel frame — width * height * 4 bytes.
/// Directly constructible into a browser ImageData object.
pub struct PixelFrame {
    pub width:  u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl PixelFrame {
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width * height * 4) as usize;
        let mut pixels = vec![0u8; len];
        // Pre-fill alpha to 255 — modes only need to write RGB
        for i in (3..len).step_by(4) { pixels[i] = 255; }
        Self { width, height, pixels }
    }

    /// Write one pixel. Bounds-checked; silently ignores out-of-range.
    #[inline]
    pub fn put(&mut self, x: u32, y: u32, r: u8, g: u8, b: u8) {
        if x < self.width && y < self.height {
            let i = ((y * self.width + x) * 4) as usize;
            self.pixels[i    ] = r;
            self.pixels[i + 1] = g;
            self.pixels[i + 2] = b;
            // alpha already 255 from init
        }
    }

    /// Fill with a solid colour (background clear).
    pub fn clear(&mut self, r: u8, g: u8, b: u8) {
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk[0] = r; chunk[1] = g; chunk[2] = b;
        }
    }

    pub fn as_ptr(&self) -> *const u8 { self.pixels.as_ptr() }
    pub fn byte_len(&self) -> usize    { self.pixels.len()    }
}

// ── Helper: convert a row-major Rgb grid into a PixelFrame ───────────────────
//
// Most Rust modes build `pix: Vec<Vec<Rgb>>` at terminal resolution
// (cols × rows*2 for half-blocks).  This helper scales that grid to
// fill the canvas frame, correctly averaging the two half-block rows.

pub fn grid_into_frame(grid: &[Vec<Rgb>], frame: &mut PixelFrame) {
    let gh = grid.len() as u32;
    let gw = grid.first().map_or(0, |r| r.len()) as u32;
    if gw == 0 || gh == 0 { return; }

    let fw = frame.width;
    let fh = frame.height;
    let two_rows = gh == fh * 2; // half-block grid

    for fy in 0..fh {
        for fx in 0..fw {
            let gx = ((fx as f64 / fw as f64) * gw as f64) as usize;
            let gy = ((fy as f64 / fh as f64) * gh as f64) as usize;

            let (r, g, b) = if two_rows {
                let (r1, g1, b1) = grid[gy.min(gh as usize - 1)][gx.min(gw as usize - 1)];
                let gy2          = (gy + 1).min(gh as usize - 1);
                let (r2, g2, b2) = grid[gy2][gx.min(gw as usize - 1)];
                (
                    ((r1 as u16 + r2 as u16) >> 1) as u8,
                    ((g1 as u16 + g2 as u16) >> 1) as u8,
                    ((b1 as u16 + b2 as u16) >> 1) as u8,
                )
            } else {
                grid[gy.min(gh as usize - 1)][gx.min(gw as usize - 1)]
            };

            frame.put(fx, fy, r, g, b);
        }
    }
}
