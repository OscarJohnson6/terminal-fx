// ===================================================================
//  src/lib.rs  —  WASM/Canvas bridge
// ===================================================================
//
//  EVERY MODE, ONE PATH
//  Modes come straight from `mode_registry.rs`, the same list the exe
//  uses, so the web has every mode with the same IDs. Each frame:
//
//    1. mode.update() / mode.render()  → the terminal frame string,
//       exactly as the exe would print it (cols × rows cells).
//    2. term_grid parses it like a terminal and rasterises it:
//         world  (cols × rows·2)  — half-block pixels, as the terminal
//                                   shows them;
//         glyphs                  — any text characters, for the page to
//                                   draw on top.
//       The colour theme (color.rs `Grade`) is applied here too.
//    3. upscale enlarges the world frame to the canvas's real pixel size
//       in the chosen pixel style (Square / Sine).
//
//  JS reads the screen frame and glyph list straight from WASM memory
//  (`frame_ptr`, `glyph_ptr`) with no per-frame copy.
// ===================================================================

use wasm_bindgen::prelude::*;

// The public ones are what the terminal program (main.rs) uses.
pub mod ansi;
mod canvas;
mod clock;
pub mod color;
mod fire;
mod leaf;
pub mod mode_base;
pub mod mode_registry;
mod modes;
mod pixel;
mod sprite;
mod term_grid;
mod town;
mod upscale;

use canvas::PixelFrame;
use color::{ColorMode, ColorProvider, Grade};
use mode_base::{Mode, Param, ParamKind};
use mode_registry::{find_mode, ModeEntry, MODES};
use term_grid::TermGrid;
use upscale::{PixelStyle, Upscaler};

const MIN_COLS: u32 = 16;
const MIN_ROWS: u32 = 8;
const MAX_CELLS: u32 = 512;
const MAX_SCREEN: u32 = 8192;

/// Look a mode up by ID, accepting the web's older IDs too.
fn lookup(id: &str) -> &'static ModeEntry {
    let id = match id {
        "rdiffusion"     => "reaction_diffusion",
        "flock"          => "boid_flock",
        "oven_meatballs" => "meatballs",
        other            => other,
    };
    find_mode(id)
        .or_else(|| find_mode("metaballs"))
        .unwrap_or(&MODES[0])
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

// ── CanvasEngine — the single WASM export ─────────────────────────────────────

#[wasm_bindgen]
pub struct CanvasEngine {
    entry:     &'static ModeEntry,
    mode:      Box<dyn Mode>,
    grid:      TermGrid,
    world:     PixelFrame,
    screen:    PixelFrame,
    upscaler:  Upscaler,
    grade:     Grade,
    speed:     f64,
    /// Settings the user changed, re-applied whenever the mode is rebuilt.
    overrides: Vec<(String, f64)>,
    t_abs:     f64,
}

#[wasm_bindgen]
impl CanvasEngine {
    /// `world_w` × `world_h` is the pixel grid: terminal columns ×
    /// terminal rows × 2. Call `set_output_size` with the canvas's pixel
    /// size afterwards.
    #[wasm_bindgen(constructor)]
    pub fn new(mode_id: &str, world_w: u32, world_h: u32) -> CanvasEngine {
        #[cfg(feature = "console_error_panic_hook")]
        console_error_panic_hook::set_once();

        let (cols, rows) = grid_size(world_w, world_h);
        let entry = lookup(mode_id);
        CanvasEngine {
            entry,
            mode:      build(entry, 1.0),
            grid:      TermGrid::new(cols as usize, rows as usize),
            world:     PixelFrame::new(cols, rows * 2),
            screen:    PixelFrame::new(cols, rows * 2),
            upscaler:  Upscaler::new(PixelStyle::Square, 0.5),
            grade:     Grade::new(ColorMode::Natural, 0.0),
            speed:     1.0,
            overrides: Vec::new(),
            t_abs:     0.0,
        }
    }

    pub fn update(&mut self, dt: f64, t_abs: f64) {
        let dt = dt.clamp(0.0, 0.1);
        self.t_abs = t_abs;
        let (cols, rows) = (self.grid.cols() as u16, self.grid.rows() as u16);
        self.mode.update(dt, cols, rows, t_abs);
    }

    /// Render the mode's terminal frame, rasterise it, and enlarge it to
    /// the screen frame. Read the results with `frame_ptr()` and
    /// `glyph_ptr()`.
    pub fn render(&mut self) {
        let (cols, rows) = (self.grid.cols() as u16, self.grid.rows() as u16);
        let text = self.mode.render(cols, rows, self.t_abs);
        self.grid.parse(&text);
        self.grade.time = self.t_abs;
        self.grid.rasterise(&mut self.world, &self.grade);
        self.upscaler.run(&self.world, &mut self.screen);
    }

    pub fn frame_ptr(&self) -> *const u8 { self.screen.as_ptr() }
    pub fn frame_len(&self) -> usize    { self.screen.byte_len() }

    /// Text glyphs to draw over the frame: `glyph_count()` entries of
    /// three u32s each — cell index (row × cols + col), Unicode code
    /// point, colour as 0xRRGGBB.
    pub fn glyph_ptr(&self) -> *const u32 { self.grid.glyphs().as_ptr() }
    pub fn glyph_count(&self) -> usize    { self.grid.glyphs().len() / 3 }

    pub fn set_mode(&mut self, mode_id: &str) {
        self.entry = lookup(mode_id);
        self.overrides.clear();
        self.rebuild();
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed.clamp(0.1, 5.0);
        self.rebuild();
    }

    /// Colour theme: 0 = no tint, 1 = Rainbow, 2 = Ocean, 3 = Sunset,
    /// 4 = Matrix. `strength` 0..1. Does not restart the mode.
    pub fn set_tint(&mut self, theme: u8, strength: f64) {
        self.grade = Grade::new(ColorMode::from_idx(theme), strength);
    }

    /// The running mode's settings as JSON:
    /// `[{"id","label","group","kind":"slider"|"toggle"|"choice",
    ///    "min","max","step" | "options":[..], "value"}, ...]`.
    pub fn mode_params(&self) -> String {
        let items: Vec<String> = self.mode.params().iter().map(param_json).collect();
        format!("[{}]", items.join(","))
    }

    /// Change one of the running mode's settings. Kept across restarts
    /// until the mode is switched.
    pub fn set_param(&mut self, id: &str, value: f64) {
        self.mode.set_param(id, value);
        match self.overrides.iter_mut().find(|(k, _)| k == id) {
            Some(entry) => entry.1 = value,
            None => self.overrides.push((id.to_string(), value)),
        }
    }

    /// Forget changed settings and restart the mode with its defaults.
    pub fn reset_params(&mut self) {
        self.overrides.clear();
        self.rebuild();
    }

    /// Change the grid. Restarts the mode, like resizing the terminal.
    pub fn resize(&mut self, world_w: u32, world_h: u32) {
        let (cols, rows) = grid_size(world_w, world_h);
        if cols as usize == self.grid.cols() && rows as usize == self.grid.rows() { return; }
        self.grid  = TermGrid::new(cols as usize, rows as usize);
        self.world = PixelFrame::new(cols, rows * 2);
        self.rebuild();
    }

    /// Set the screen frame to the canvas's pixel size. Does not touch
    /// the simulation.
    pub fn set_output_size(&mut self, out_w: u32, out_h: u32) {
        let (w, h) = (out_w.clamp(1, MAX_SCREEN), out_h.clamp(1, MAX_SCREEN));
        if w == self.screen.width && h == self.screen.height { return; }
        self.screen = PixelFrame::new(w, h);
    }

    /// 0 = Square (terminal blocks), 1 = Sine (soft slopes at edges).
    /// `sharpness` (0..1) only affects Sine: 0 fully soft, 1 nearly square.
    pub fn set_pixel_style(&mut self, style: u8, sharpness: f64) {
        self.upscaler.set_style(PixelStyle::from_idx(style), sharpness.clamp(0.0, 1.0));
    }

    /// JSON list of every mode: `[{"id","name","desc","text"}, ...]`.
    /// `text` is true when the mode draws only text characters.
    pub fn mode_list() -> String {
        let entries: Vec<String> = MODES
            .iter()
            .map(|e| format!(
                r#"{{"id":"{}","name":"{}","desc":"{}","text":{}}}"#,
                json_escape(e.id), json_escape(e.name), json_escape(e.desc), e.text_only,
            ))
            .collect();
        format!("[{}]", entries.join(","))
    }

    /// The ID actually running (after aliases / fallback).
    pub fn mode_id(&self) -> String { self.entry.id.to_string() }

    /// Screen frame size in pixels.
    pub fn width(&self)  -> u32 { self.screen.width  }
    pub fn height(&self) -> u32 { self.screen.height }
    /// Pixel grid size (cols × rows·2).
    pub fn world_width(&self)  -> u32 { self.world.width  }
    pub fn world_height(&self) -> u32 { self.world.height }
    /// Terminal grid size in cells.
    pub fn cols(&self) -> u32 { self.grid.cols() as u32 }
    pub fn rows(&self) -> u32 { self.grid.rows() as u32 }
}

impl CanvasEngine {
    fn rebuild(&mut self) {
        self.mode = build(self.entry, self.speed);
        for (id, value) in &self.overrides {
            self.mode.set_param(id, *value);
        }
    }
}

/// Modes always draw in their own colours; themes are applied by `Grade`.
fn build(entry: &'static ModeEntry, speed: f64) -> Box<dyn Mode> {
    (entry.build)(speed, ColorProvider::natural(speed))
}

fn param_json(p: &Param) -> String {
    let kind = match &p.kind {
        ParamKind::Slider { min, max, step } =>
            format!(r#""kind":"slider","min":{},"max":{},"step":{}"#, min, max, step),
        ParamKind::Toggle => r#""kind":"toggle""#.to_string(),
        ParamKind::Choice { options } => {
            let opts: Vec<String> = options.iter().map(|o| format!("\"{}\"", json_escape(o))).collect();
            format!(r#""kind":"choice","options":[{}]"#, opts.join(","))
        }
    };
    format!(
        r#"{{"id":"{}","label":"{}","group":"{}",{},"value":{}}}"#,
        json_escape(p.id), json_escape(p.label), json_escape(p.group), kind, p.value,
    )
}

/// World pixel size → terminal cells (rows are two pixels tall).
fn grid_size(world_w: u32, world_h: u32) -> (u32, u32) {
    let cols = world_w.clamp(MIN_COLS, MAX_CELLS);
    let rows = (world_h / 2).clamp(MIN_ROWS, MAX_CELLS);
    (cols, rows)
}
