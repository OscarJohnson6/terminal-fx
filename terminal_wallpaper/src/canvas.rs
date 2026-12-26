// ===================================================================
//  src/canvas.rs  —  pixel frame buffer
// ===================================================================
//  PixelFrame is the RGBA buffer the web build fills: term_grid writes
//  the terminal-sized "world" frame into one, and upscale enlarges it
//  into another at the canvas's real pixel size.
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

