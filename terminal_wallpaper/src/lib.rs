// ===================================================================
//  src/lib.rs  —  WASM/Canvas bridge (updated with bounce + oven)
// ===================================================================

use wasm_bindgen::prelude::*;

mod ansi;
mod color;
mod mode_base;
mod canvas;

mod modes {
    pub mod metaballs;
    pub mod plasma;
    pub mod warp;
    pub mod boid_flock;
    pub mod reaction_diffusion;
    pub mod bounce;          // ← new
    pub mod oven_meatballs;  // ← new
}

use canvas::PixelFrame;
use color::{ColorMode, ColorProvider};
use modes::metaballs::MetaballsMode;
use modes::plasma::PlasmaMode;
use modes::warp::WarpMode;
use modes::boid_flock::BoidFlockMode;
use modes::reaction_diffusion::ReactionDiffusionMode;
use modes::bounce::BounceMode;                   // ← new
use modes::oven_meatballs::OvenMeatballsMode;    // ← new

// ── Mode list exposed to JS ───────────────────────────────────────────────────

const CANVAS_MODES: &[(&str, &str)] = &[
    ("metaballs",     "Metaballs"),
    ("plasma",        "Plasma"),
    ("warp",          "Warp Speed"),
    ("rdiffusion",    "Reaction Diffusion"),
    ("flock",         "Boid Flock"),
    ("bounce",        "Bounce"),
    ("oven_meatballs","Oven Meatballs"),
];

// ── Internal canvas trait ─────────────────────────────────────────────────────

trait CanvasRenderable {
    fn canvas_update(&mut self, dt: f64, width: u32, height: u32, t_abs: f64);
    fn canvas_render(&self, frame: &mut PixelFrame, t_abs: f64);
}

// ── Mode discriminant ─────────────────────────────────────────────────────────

enum ActiveMode {
    Metaballs(MetaballsMode),
    Plasma(PlasmaMode),
    Warp(WarpMode),
    ReactionDiffusion(ReactionDiffusionMode),
    Flock(BoidFlockMode),
    Bounce(BounceMode),
    OvenMeatballs(OvenMeatballsMode),
}

impl ActiveMode {
    fn build(id: &str, speed: f64, color_idx: u8) -> Self {
        let mode = ColorMode::from_idx(color_idx);
        let cp   = ColorProvider::new(mode, speed);
        match id {
            "plasma"         => Self::Plasma(PlasmaMode::new(speed, cp)),
            "warp"           => Self::Warp(WarpMode::new(speed, cp)),
            "rdiffusion"     => Self::ReactionDiffusion(ReactionDiffusionMode::new(speed, cp)),
            "flock"          => Self::Flock(BoidFlockMode::new(speed, cp)),
            "bounce"         => Self::Bounce(BounceMode::new(speed, cp)),
            "oven_meatballs" => Self::OvenMeatballs(OvenMeatballsMode::new(speed, cp)),
            _                => Self::Metaballs(MetaballsMode::new(speed, cp)),
        }
    }
}

impl CanvasRenderable for ActiveMode {
    fn canvas_update(&mut self, dt: f64, w: u32, h: u32, t: f64) {
        match self {
            Self::Metaballs(m)         => m.canvas_update(dt, w, h, t),
            Self::Plasma(m)            => m.canvas_update(dt, w, h, t),
            Self::Warp(m)              => m.canvas_update(dt, w, h, t),
            Self::ReactionDiffusion(m) => m.canvas_update(dt, w, h, t),
            Self::Flock(m)             => m.canvas_update(dt, w, h, t),
            Self::Bounce(m)            => m.canvas_update(dt, w, h, t),
            Self::OvenMeatballs(m)     => m.canvas_update(dt, w, h, t),
        }
    }
    fn canvas_render(&self, frame: &mut PixelFrame, t: f64) {
        match self {
            Self::Metaballs(m)         => m.canvas_render(frame, t),
            Self::Plasma(m)            => m.canvas_render(frame, t),
            Self::Warp(m)              => m.canvas_render(frame, t),
            Self::ReactionDiffusion(m) => m.canvas_render(frame, t),
            Self::Flock(m)             => m.canvas_render(frame, t),
            Self::Bounce(m)            => m.canvas_render(frame, t),
            Self::OvenMeatballs(m)     => m.canvas_render(frame, t),
        }
    }
}

// ── CanvasEngine — the single WASM export ─────────────────────────────────────

#[wasm_bindgen]
pub struct CanvasEngine {
    mode_id:   String,
    mode:      ActiveMode,
    frame:     PixelFrame,
    width:     u32,
    height:    u32,
    speed:     f64,
    color_idx: u8,
    t_abs:     f64,
}

#[wasm_bindgen]
impl CanvasEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(mode_id: &str, width: u32, height: u32) -> CanvasEngine {
        #[cfg(feature = "console_error_panic_hook")]
        console_error_panic_hook::set_once();

        let speed     = 1.0_f64;
        let color_idx = 0u8;
        CanvasEngine {
            mode_id: mode_id.to_string(),
            mode:    ActiveMode::build(mode_id, speed, color_idx),
            frame:   PixelFrame::new(width, height),
            width, height, speed, color_idx, t_abs: 0.0,
        }
    }

    pub fn update(&mut self, dt: f64, t_abs: f64) {
        let dt = dt.clamp(0.0, 0.1);
        self.t_abs = t_abs;
        self.mode.canvas_update(dt, self.width, self.height, t_abs);
    }

    pub fn render_pixels(&mut self) -> Vec<u8> {
        self.mode.canvas_render(&mut self.frame, self.t_abs);
        self.frame.pixels.clone()
    }

    pub fn set_mode(&mut self, mode_id: &str) {
        self.mode_id = mode_id.to_string();
        self.mode    = ActiveMode::build(mode_id, self.speed, self.color_idx);
        self.frame   = PixelFrame::new(self.width, self.height);
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed.clamp(0.1, 5.0);
        self.mode  = ActiveMode::build(&self.mode_id, self.speed, self.color_idx);
    }

    pub fn set_color(&mut self, idx: u8) {
        self.color_idx = idx.min(3);
        self.mode      = ActiveMode::build(&self.mode_id, self.speed, self.color_idx);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width  = width;
        self.height = height;
        self.frame  = PixelFrame::new(width, height);
        self.mode   = ActiveMode::build(&self.mode_id, self.speed, self.color_idx);
    }

    pub fn mode_list() -> String {
        let entries: Vec<String> = CANVAS_MODES
            .iter()
            .map(|(id, name)| format!(r#"{{"id":"{id}","name":"{name}"}}"#))
            .collect();
        format!("[{}]", entries.join(","))
    }

    pub fn width(&self)  -> u32 { self.width  }
    pub fn height(&self) -> u32 { self.height }
}