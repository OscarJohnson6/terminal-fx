// ===================================================================
//  src/term_grid.rs  —  terminal frame → pixels + glyphs (web only)
// ===================================================================
//
//  Every mode already renders its frame as a terminal string: rows of
//  characters with ANSI colour codes. This module plays the part of the
//  terminal. It reads that string into a grid of cells, then:
//
//    • turns each cell into two "world" pixels (top half, bottom half),
//      exactly how the terminal shows a half-block (▀ ▄ █) or a space;
//    • for any other character (letters, symbols, emoji) fills both
//      halves with the cell's background and records a glyph, which the
//      web page draws on top as text.
//
//  So the web shows the same thing the terminal does, with no per-mode
//  code: any mode that runs in the terminal runs here.
//
//  SUPPORTED ESCAPES (all the modes use, plus common neighbours)
//    SGR  0 reset · 1 bold · 2 dim · 22 normal · 7/27 reverse
//         30–37 / 90–97 / 39 foreground · 40–47 / 100–107 / 49 background
//         38;2;r;g;b / 48;2;r;g;b true colour · 38;5;n / 48;5;n 256-colour
//    CSI  H / row;colH cursor position (used for labels and HUDs)
//    Other CSI sequences (e.g. ?2026h sync) are skipped.
// ===================================================================

use crate::canvas::PixelFrame;
use crate::color::Grade;

pub type Rgb = (u8, u8, u8);

/// Terminal colours when a mode hasn't set any (a typical dark theme).
pub const DEFAULT_FG: Rgb = (204, 204, 204);
pub const DEFAULT_BG: Rgb = (12, 12, 16);

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    fg: Rgb,
    bg: Rgb,
}

const BLANK: Cell = Cell { ch: ' ', fg: DEFAULT_FG, bg: DEFAULT_BG };
/// Marks the right half of a double-width character.
const WIDE_TAIL: char = '\0';

pub struct TermGrid {
    cols:   usize,
    rows:   usize,
    cells:  Vec<Cell>,
    /// Glyphs for the page to draw: [cell index, code point, 0xRRGGBB] × n.
    glyphs: Vec<u32>,
}

/// Grade a colour, or pass it through when grading is off.
#[inline]
fn graded(grade: &Grade, c: Rgb, x: usize, y: usize) -> Rgb {
    if grade.is_off() { c } else { grade.apply(c, x as i32, y as i32) }
}

impl TermGrid {
    pub fn new(cols: usize, rows: usize) -> Self {
        Self { cols, rows, cells: vec![BLANK; cols * rows], glyphs: Vec::new() }
    }

    pub fn cols(&self) -> usize { self.cols }
    pub fn rows(&self) -> usize { self.rows }
    pub fn glyphs(&self) -> &[u32] { &self.glyphs }

    // ── 1. Parse a terminal frame into cells ─────────────────────────

    pub fn parse(&mut self, frame: &str) {
        self.cells.fill(BLANK);

        let mut fg = DEFAULT_FG;
        let mut bg = DEFAULT_BG;
        let mut bold = false;
        let mut dim = false;
        let mut reverse = false;
        let (mut row, mut col) = (0usize, 0usize);

        let mut chars = frame.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\x1b' => {
                    if chars.peek() != Some(&'[') { continue; }
                    chars.next();
                    // Collect parameter bytes up to the final byte (@..~).
                    let mut params = String::new();
                    let mut fin = '\0';
                    for p in chars.by_ref() {
                        if ('@'..='~').contains(&p) { fin = p; break; }
                        params.push(p);
                    }
                    match fin {
                        'm' => apply_sgr(&params, &mut fg, &mut bg, &mut bold, &mut dim, &mut reverse),
                        'H' | 'f' => {
                            let mut it = params.split(';').map(|v| v.parse::<usize>().unwrap_or(1).max(1));
                            row = it.next().unwrap_or(1) - 1;
                            col = it.next().unwrap_or(1) - 1;
                        }
                        _ => {} // other CSI: ignore
                    }
                }
                '\n' => { row += 1; col = 0; }
                '\r' => { col = 0; }
                '\t' => { col = (col / 8 + 1) * 8; }
                c if (c as u32) < 0x20 => {} // other control chars
                c => {
                    let (mut f, mut b) = (fg, bg);
                    if bold { f = brighten(f); }
                    if dim { f = scale(f, 0.6); }
                    if reverse { std::mem::swap(&mut f, &mut b); }

                    let width = char_width(c);
                    if row < self.rows && col < self.cols {
                        self.cells[row * self.cols + col] = Cell { ch: c, fg: f, bg: b };
                        if width == 2 && col + 1 < self.cols {
                            self.cells[row * self.cols + col + 1] = Cell { ch: WIDE_TAIL, fg: f, bg: b };
                        }
                    }
                    col += width;
                }
            }
        }
    }

    // ── 2. Rasterise cells into world pixels + glyph list ────────────

    /// `frame` must be cols × (rows × 2). Each cell becomes a top and a
    /// bottom pixel. `grade` applies the colour theme (see color.rs).
    pub fn rasterise(&mut self, frame: &mut PixelFrame, grade: &Grade) {
        self.glyphs.clear();
        let w = self.cols;

        for (i, cell) in self.cells.iter().enumerate() {
            let (x, y) = (i % w, i / w);
            let (top, bottom) = match cell.ch {
                ' ' | WIDE_TAIL => (cell.bg, cell.bg),
                '▀' => (cell.fg, cell.bg),
                '▄' => (cell.bg, cell.fg),
                '█' => (cell.fg, cell.fg),
                // Shade blocks become a flat mix of foreground and background.
                '░' => { let m = mix(cell.bg, cell.fg, 0.25); (m, m) }
                '▒' => { let m = mix(cell.bg, cell.fg, 0.50); (m, m) }
                '▓' => { let m = mix(cell.bg, cell.fg, 0.75); (m, m) }
                ch => {
                    let (r, g, b) = graded(grade, cell.fg, x, y * 2);
                    self.glyphs.push(i as u32);
                    self.glyphs.push(ch as u32);
                    self.glyphs.push(((r as u32) << 16) | ((g as u32) << 8) | b as u32);
                    (cell.bg, cell.bg)
                }
            };
            let top = graded(grade, top, x, y * 2);
            let bottom = graded(grade, bottom, x, y * 2 + 1);
            frame.put(x as u32, (y * 2) as u32, top.0, top.1, top.2);
            frame.put(x as u32, (y * 2 + 1) as u32, bottom.0, bottom.1, bottom.2);
        }
    }
}

// ── SGR (colour/style) handling ───────────────────────────────────────

fn apply_sgr(params: &str, fg: &mut Rgb, bg: &mut Rgb, bold: &mut bool, dim: &mut bool, reverse: &mut bool) {
    let nums: Vec<u32> = if params.is_empty() {
        vec![0]
    } else {
        params.split(';').map(|v| v.parse().unwrap_or(0)).collect()
    };

    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => { *fg = DEFAULT_FG; *bg = DEFAULT_BG; *bold = false; *dim = false; *reverse = false; }
            1 => *bold = true,
            2 => *dim = true,
            22 => { *bold = false; *dim = false; }
            7 => *reverse = true,
            27 => *reverse = false,
            n @ 30..=37 => *fg = ansi16(n - 30),
            n @ 90..=97 => *fg = ansi16(n - 90 + 8),
            39 => *fg = DEFAULT_FG,
            n @ 40..=47 => *bg = ansi16(n - 40),
            n @ 100..=107 => *bg = ansi16(n - 100 + 8),
            49 => *bg = DEFAULT_BG,
            n @ (38 | 48) => {
                let target = if n == 38 { &mut *fg } else { &mut *bg };
                match nums.get(i + 1) {
                    Some(2) if i + 4 < nums.len() => {
                        *target = (nums[i + 2] as u8, nums[i + 3] as u8, nums[i + 4] as u8);
                        i += 4;
                    }
                    Some(5) if i + 2 < nums.len() => {
                        *target = ansi256(nums[i + 2] as u8);
                        i += 2;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// The 16 standard terminal colours (Windows Terminal "Campbell" palette).
fn ansi16(n: u32) -> Rgb {
    const PALETTE: [Rgb; 16] = [
        (12, 12, 12), (197, 15, 31), (19, 161, 14), (193, 156, 0),
        (0, 55, 218), (136, 23, 152), (58, 150, 221), (204, 204, 204),
        (118, 118, 118), (231, 72, 86), (22, 198, 12), (249, 241, 165),
        (59, 120, 255), (180, 0, 158), (97, 214, 214), (242, 242, 242),
    ];
    PALETTE[(n as usize).min(15)]
}

/// xterm 256-colour palette: 16 basic, 6×6×6 cube, 24 greys.
fn ansi256(n: u8) -> Rgb {
    match n {
        0..=15 => ansi16(n as u32),
        16..=231 => {
            let i = n - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (n - 232) * 10;
            (v, v, v)
        }
    }
}

// ── Small helpers ─────────────────────────────────────────────────────

/// Terminal cell width: 2 for emoji and East Asian wide characters.
fn char_width(c: char) -> usize {
    let u = c as u32;
    if (0x1F300..=0x1FAFF).contains(&u)
        || (0x2E80..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
    {
        2
    } else {
        1
    }
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

fn scale(c: Rgb, k: f64) -> Rgb {
    ((c.0 as f64 * k) as u8, (c.1 as f64 * k) as u8, (c.2 as f64 * k) as u8)
}

fn brighten(c: Rgb) -> Rgb {
    let up = |v: u8| v.saturating_add(((255 - v) as f64 * 0.25) as u8);
    (up(c.0), up(c.1), up(c.2))
}
