// ===== src/modes/spirit_grove.rs =====
//
// SpiritGroveMode
//
// A tree-inspired mode, but not just "one tree again":
//   - Several trees grow into a small grove.
//   - The grove cycles through spring growth, mature firefly night,
//     autumn leaf fall, quiet winter, then reseeds.
//   - Tiny animals occasionally cross the ground.
//   - Fireflies, falling leaves, moon/sun glow, and wind sway give it life.
//
// Style:
//   - Mostly symbolic / ASCII like the original tree mode.
//   - Uses full-cell characters, not half-block pixels.
//   - Theme changes the grove mood, but does not rainbow-wash the whole scene.
//   - The backgrounds of the cells carry the light: the sky, the moon and
//     the glow around fireflies and spirits.
//
// The spirits are small lights that drift from tree to tree. At night
// they gather in a ring around one of them, and sometimes a great stag
// made of light walks through the grove.

use crate::ansi::RESET;
use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{Rgb, add, blend, hash, in_bounds, mix, scale, vnoise1};
use std::fmt::Write;
use rand::RngExt;
use std::f64::consts::{FRAC_PI_2, TAU};

/// One character of the picture, with the colour behind it.
#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    fg: Rgb,
    bg: Rgb,
}

type Buf = Vec<Vec<Cell>>;

/// Put a character on whatever is behind it.
fn put(buf: &mut Buf, x: i32, y: i32, ch: char, fg: Rgb) {
    if y >= 0 && x >= 0 {
        if let Some(cell) = buf.get_mut(y as usize).and_then(|r| r.get_mut(x as usize)) {
            cell.ch = ch;
            cell.fg = fg;
        }
    }
}

/// Light up the cells around a spot. A cell is about twice as tall as wide.
fn shine(buf: &mut Buf, x: f64, y: f64, reach: f64, col: Rgb, power: f64) {
    for cy in (y - reach / 2.0).floor() as i32..=(y + reach / 2.0).ceil() as i32 {
        for cx in (x - reach).floor() as i32..=(x + reach).ceil() as i32 {
            let d = ((cx as f64 - x).powi(2) + ((cy as f64 - y) * 2.0).powi(2)).sqrt() / reach;
            if d < 1.0 && cx >= 0 && cy >= 0 {
                if let Some(cell) = buf.get_mut(cy as usize).and_then(|r| r.get_mut(cx as usize)) {
                    let k = (1.0 - d).powi(2) * power;
                    cell.bg = add(cell.bg, col, k);
                    if cell.ch != ' ' {
                        cell.fg = add(cell.fg, col, k * 0.6);
                    }
                }
            }
        }
    }
}

/// A spirit: a small light on its way from one tree to another.
#[derive(Clone, Copy)]
struct Spirit {
    x: f64,
    y: f64,
    /// The tree it is visiting, and for how much longer.
    tree: usize,
    stay: f64,
    phase: f64,
    color: Rgb,
    /// Where it has just been, newest first.
    trail: [(f64, f64); 5],
    trail_t: f64,
}

/// The great stag, facing right. '.' is see-through.
const STAG: &[&[&str]] = &[
    &[
        r"........\_|_/.|/",
        r"..........\|_|/.",
        r"...........(o`\.",
        r"..________/.`-'.",
        r"~(..........)...",
        r"..|.|----|.|....",
        r"..|.|....|.|....",
    ],
    &[
        r"........\_|_/.|/",
        r"..........\|_|/.",
        r"...........(o`\.",
        r"..________/.`-'.",
        r"~(..........)...",
        r"..\.|----/.|....",
        r"...\|.../..|....",
    ],
];

#[derive(Clone, Copy)]
struct Stag {
    x: f64,
    right: bool,
}

const SEASONS: &[&str] = &["Cycle", "Spring", "Summer", "Autumn", "Winter"];

#[derive(Clone, Copy)]
struct Seg {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    depth: u32,
    start_t: f64,
    duration: f64,
}

#[derive(Clone, Copy)]
struct GroveTree {
    base_x: f64,
    base_y: f64,
    seed_t: f64,
    total_t: f64,
    hue_shift: f64,
}

#[derive(Clone, Copy)]
struct Firefly {
    x: f64,
    y: f64,
    vx: f64,
    phase: f64,
}

#[derive(Clone, Copy)]
struct Leaf {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    spin: f64,
    color: (u8, u8, u8),
}

#[derive(Clone, Copy)]
struct Animal {
    x: f64,
    vx: f64,
    kind: AnimalKind,
    phase: f64,
}

#[derive(Clone, Copy)]
enum AnimalKind {
    Fox,
    Deer,
    Rabbit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

pub struct SpiritGroveMode {
    speed: f64,

    time: f64,
    season_time: f64,
    season: Season,

    trees: Vec<GroveTree>,
    segs: Vec<Vec<Seg>>,
    fireflies: Vec<Firefly>,
    leaves: Vec<Leaf>,
    animals: Vec<Animal>,

    spirits: Vec<Spirit>,
    spirit_count: usize,
    /// The tree they gather around and how much longer, if they do.
    ring: Option<(usize, f64)>,
    next_ring: f64,
    stag: Option<Stag>,
    next_stag: f64,
    /// 0 = every season in turn.
    season_choice: usize,

    ground_y: f64,
    last_dims: Option<(u16, u16)>,
}

impl SpiritGroveMode {
    pub fn new(speed: f64, _color_provider: ColorProvider) -> Self {
        Self {
            speed,
            time: 0.0,
            season_time: 0.0,
            season: Season::Spring,
            trees: Vec::new(),
            segs: Vec::new(),
            fireflies: Vec::new(),
            leaves: Vec::new(),
            animals: Vec::new(),
            spirits: Vec::new(),
            spirit_count: 9,
            ring: None,
            next_ring: 24.0,
            stag: None,
            next_stag: 45.0,
            season_choice: 0,
            ground_y: 20.0,
            last_dims: None,
        }
    }

    fn reset_grove(&mut self, width: u16, height: u16) {
        let mut rng = rand::rng();

        self.time = 0.0;
        self.season_time = 0.0;
        self.season = self.chosen().unwrap_or(Season::Spring);
        self.ground_y = height.max(4) as f64 - 3.0;

        self.trees.clear();
        self.segs.clear();
        self.fireflies.clear();
        self.leaves.clear();
        self.animals.clear();

        let w = width.max(20) as f64;
        let h = height.max(10) as f64;
        let tree_count = if width < 70 { 4 } else { 6 };

        for i in 0..tree_count {
            let frac = (i as f64 + 0.55) / tree_count as f64;
            let base_x = frac * w + rng.random_range(-w * 0.045..w * 0.045);
            let scale = rng.random_range(0.72..1.08) * (h / 28.0).clamp(0.72, 1.35);
            let lean = rng.random_range(-0.17..0.17);

            let tree = GroveTree {
                base_x: base_x.clamp(4.0, w - 4.0),
                base_y: self.ground_y,
                seed_t: i as f64 * rng.random_range(0.55..1.05),
                total_t: 0.0,
                hue_shift: rng.random_range(0.0..1.0),
            };

            let mut tree_segs = Vec::new();
            let trunk_len = h * rng.random_range(0.20..0.27) * scale.min(1.05);

            gen_tree(
                &mut tree_segs,
                tree.base_x,
                tree.base_y,
                -FRAC_PI_2 + lean,
                trunk_len,
                0,
                0.0,
                0.0,
                &mut rng,
            );

            let total_t = tree_segs
                .iter()
                .map(|s| s.start_t + s.duration)
                .fold(0.0_f64, f64::max);

            self.trees.push(GroveTree { total_t, ..tree });
            self.segs.push(tree_segs);
        }

        self.ring = None;
        self.stag = None;
        self.make_spirits(w);

        for _ in 0..32 {
            self.fireflies.push(Firefly {
                x: rng.random_range(0.0..w),
                y: rng.random_range(h * 0.22..(self.ground_y - 2.0).max(h * 0.22 + 0.1)),
                vx: rng.random_range(-4.0..4.0),
                phase: rng.random_range(0.0..TAU),
            });
        }

        self.last_dims = Some((width, height));
    }

    fn chosen(&self) -> Option<Season> {
        [None, Some(Season::Spring), Some(Season::Summer), Some(Season::Autumn), Some(Season::Winter)][self.season_choice]
    }

    fn make_spirits(&mut self, w: f64) {
        let mut rng = rand::rng();
        let ground = self.ground_y;
        self.spirits = (0..self.spirit_count)
            .map(|i| {
                let (x, y) = (rng.random_range(0.0..w), (ground * rng.random_range(0.3..0.9)).max(0.0));
                Spirit {
                    x,
                    y,
                    tree: rng.random_range(0..self.trees.len().max(1)),
                    stay: rng.random_range(2.0..9.0),
                    phase: rng.random_range(0.0..TAU),
                    color: [(150, 225, 255), (180, 255, 205), (225, 190, 255)][i % 3],
                    trail: [(x, y); 5],
                    trail_t: 0.0,
                }
            })
            .collect();
    }

    /// Move the spirits: around a tree for a while, then on to the next.
    fn drift_spirits(&mut self, dt: f64) {
        if self.trees.is_empty() {
            return;
        }
        let mut rng = rand::rng();
        self.next_ring -= dt;
        if self.next_ring <= 0.0 && self.ring.is_none() {
            self.ring = Some((rng.random_range(0..self.trees.len()), 13.0));
            self.next_ring = rng.random_range(30.0..55.0);
        }
        if let Some((_, left)) = &mut self.ring {
            *left -= dt;
            if *left <= 0.0 {
                self.ring = None;
            }
        }
        let n = self.spirits.len().max(1) as f64;
        for (i, s) in self.spirits.iter_mut().enumerate() {
            s.phase += dt;
            s.stay -= dt;
            if s.stay <= 0.0 {
                s.tree = rng.random_range(0..self.trees.len());
                s.stay = rng.random_range(7.0..16.0);
            }
            let (tx, ty, pace) = match self.ring {
                Some((tree, _)) => {
                    // Hand in hand around the trunk.
                    let a = self.time * 0.75 + i as f64 * TAU / n;
                    let t = &self.trees[tree.min(self.trees.len() - 1)];
                    (t.base_x + a.cos() * 13.0, t.base_y - 3.2 + a.sin() * 2.0, 1.6)
                }
                None => {
                    let t = &self.trees[s.tree.min(self.trees.len() - 1)];
                    let a = s.phase * 0.42 + i as f64 * 2.4;
                    (t.base_x + a.cos() * 9.0, t.base_y * (0.52 + 0.24 * (a * 0.7).sin()), 0.55)
                }
            };
            let k = (dt * pace).min(1.0);
            // No faster than a slow glide.
            let far = 16.0 * dt * if self.ring.is_some() { 1.6 } else { 1.0 };
            s.x += ((tx - s.x) * k).clamp(-far, far);
            s.y += ((ty - s.y) * k).clamp(-far / 2.0, far / 2.0) + (s.phase * 1.7).sin() * dt * 0.5;
            s.trail_t += dt;
            if s.trail_t > 0.11 {
                s.trail_t = 0.0;
                s.trail.rotate_right(1);
                s.trail[0] = (s.x, s.y);
            }
        }
    }

    fn next_season(&mut self) {
        if self.season_choice > 0 {
            // Stay in the chosen season, fully grown.
            return;
        }
        self.season_time = 0.0;

        self.season = match self.season {
            Season::Spring => Season::Summer,
            Season::Summer => Season::Autumn,
            Season::Autumn => Season::Winter,
            Season::Winter => Season::Spring,
        };

        if self.season == Season::Spring {
            // Spring is a real reseed cycle. The trees are regenerated, but the
            // current terminal size is preserved by update() calling reset_grove.
            self.last_dims = None;
        }
    }

    fn spawn_leaf(&mut self, width: u16) {
        if self.leaves.len() > 150 || self.segs.is_empty() {
            return;
        }

        let mut rng = rand::rng();
        let tree_i = rng.random_range(0..self.segs.len());
        let tips: Vec<&Seg> = self.segs[tree_i].iter().filter(|s| s.depth >= 6).collect();

        if tips.is_empty() {
            return;
        }

        let tip = tips[rng.random_range(0..tips.len())];

        let color = match rng.random_range(0..5) {
            0 => (230, 150, 55),
            1 => (210, 95, 45),
            2 => (190, 130, 45),
            3 => (230, 185, 70),
            _ => (160, 85, 45),
        };

        self.leaves.push(Leaf {
            x: tip.x2.clamp(0.0, width.max(1) as f64 - 1.0),
            y: tip.y2,
            vx: rng.random_range(-4.0..4.0),
            vy: rng.random_range(2.5..7.0),
            spin: rng.random_range(0.0..TAU),
            color,
        });
    }

    fn maybe_spawn_animal(&mut self, width: u16) {
        if self.animals.len() > 2 {
            return;
        }

        let mut rng = rand::rng();
        if rng.random_range(0.0..1.0) > 0.012 {
            return;
        }

        let going_right = rng.random_bool(0.5);
        let kind = match rng.random_range(0..3) {
            0 => AnimalKind::Fox,
            1 => AnimalKind::Rabbit,
            _ => AnimalKind::Deer,
        };

        let speed = match kind {
            AnimalKind::Fox => rng.random_range(7.0..13.0),
            AnimalKind::Rabbit => rng.random_range(9.0..17.0),
            AnimalKind::Deer => rng.random_range(5.0..9.0),
        };

        self.animals.push(Animal {
            x: if going_right { -5.0 } else { width.max(1) as f64 + 5.0 },
            vx: if going_right { speed } else { -speed },
            kind,
            phase: rng.random_range(0.0..TAU),
        });
    }
}

impl Mode for SpiritGroveMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t_abs: f64) {
        if self.last_dims != Some((width, height)) || self.trees.is_empty() {
            self.reset_grove(width, height);
        }

        let dt = (dt * self.speed).min(0.06);
        self.time += dt;
        self.season_time += dt;

        match self.season {
            Season::Spring if self.season_time > 15.0 => self.next_season(),
            Season::Summer if self.season_time > 16.0 => self.next_season(),
            Season::Autumn if self.season_time > 13.0 => self.next_season(),
            Season::Winter if self.season_time > 8.0 => self.next_season(),
            _ => {}
        }

        let w = width.max(1) as f64;
        self.drift_spirits(dt);
        self.next_stag -= dt;
        if self.next_stag <= 0.0 && self.stag.is_none() && width >= 50 && height >= 16 {
            let right = rand::rng().random_bool(0.5);
            self.stag = Some(Stag { x: if right { -18.0 } else { w + 18.0 }, right });
            self.next_stag = rand::rng().random_range(60.0..110.0);
        }
        if let Some(st) = &mut self.stag {
            st.x += if st.right { 6.0 } else { -6.0 } * dt;
            if st.x < -20.0 || st.x > w + 20.0 {
                self.stag = None;
            }
        }

        if self.season == Season::Autumn {
            let mut rng = rand::rng();
            for _ in 0..4 {
                if rng.random_range(0.0..1.0) < 0.45 {
                    self.spawn_leaf(width);
                }
            }
        }

        for leaf in &mut self.leaves {
            leaf.spin += dt * 5.0;
            leaf.vx += (self.time * 1.6 + leaf.y * 0.07).sin() * dt * 4.2;
            leaf.x += leaf.vx * dt;
            leaf.y += leaf.vy * dt;
        }

        let ground = self.ground_y;
        self.leaves
            .retain(|leaf| leaf.y < ground + 0.5 && leaf.x > -3.0 && leaf.x < w + 3.0);

        for f in &mut self.fireflies {
            f.phase += dt * 2.0;
            f.x += (f.vx + (self.time * 1.3 + f.phase).sin() * 3.0) * dt;
            f.y += (self.time * 0.9 + f.phase).cos() * dt * 2.0;

            if f.x < -2.0 {
                f.x = w + 2.0;
            } else if f.x > w + 2.0 {
                f.x = -2.0;
            }

            let top = height.max(5) as f64 * 0.18;
            f.y = f.y.clamp(top, (self.ground_y - 2.0).max(top));
        }

        self.maybe_spawn_animal(width);

        for a in &mut self.animals {
            a.phase += dt * 8.0;
            a.x += a.vx * dt;
        }

        self.animals
            .retain(|a| a.x > -10.0 && a.x < width.max(1) as f64 + 10.0);
    }

    fn render(&self, width: u16, height: u16, t_abs: f64) -> String {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;

        let mut buf: Buf = vec![vec![Cell { ch: ' ', fg: (0, 0, 0), bg: (0, 0, 0) }; w]; h];

        self.paint_sky(&mut buf, w, h, t_abs);
        self.paint_ground(&mut buf, w, h, t_abs);
        self.paint_moon_or_sun(&mut buf, w, h, t_abs);

        let grove_anim_t = match self.season {
            // Even a chosen spring starts by growing.
            Season::Spring => self.season_time,
            _ => 999.0,
        };

        for (i, tree) in self.trees.iter().enumerate() {
            let local_t = grove_anim_t - tree.seed_t;

            if local_t < 0.0 {
                self.paint_seed(&mut buf, w, h, tree.base_x, tree.base_y, i);
                continue;
            }

            self.paint_tree(&mut buf, w, h, i, *tree, local_t, t_abs);
        }

        for leaf in &self.leaves {
            let x = leaf.x.round() as i32;
            let y = leaf.y.round() as i32;
            // One column wide each, so the row never shifts.
            let chars = ['*', '·', '❧', '✦'];
            put(&mut buf, x, y, chars[((leaf.spin * 2.0) as usize) % chars.len()], leaf.color);
        }

        if let Some(st) = self.stag {
            self.paint_stag(&mut buf, st);
        }

        if matches!(self.season, Season::Summer | Season::Autumn) {
            self.paint_fireflies(&mut buf, w, h, t_abs);
        }

        for animal in &self.animals {
            self.paint_animal(&mut buf, *animal);
        }
        self.paint_spirits(&mut buf);

        to_text(&buf)
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::choice("season", "Season", SEASONS, self.season_choice),
            Param::slider("spirits", "Spirits", 0.0, 20.0, 1.0, self.spirit_count as f64),
        ]
    }

    fn set_param(&mut self, id: &str, v: f64) {
        match id {
            "season" => {
                self.season_choice = (v as usize).min(SEASONS.len() - 1);
                self.last_dims = None;
            }
            "spirits" => {
                self.spirit_count = v.clamp(0.0, 20.0) as usize;
                if let Some((w, _)) = self.last_dims {
                    self.make_spirits(w.max(1) as f64);
                }
            }
            _ => {}
        }
    }
}

fn to_text(buf: &Buf) -> String {
    let mut out = String::with_capacity(buf.len() * buf.first().map_or(0, Vec::len) * 16);
    for (y, row) in buf.iter().enumerate() {
        if y > 0 {
            out.push('\n');
        }
        let (mut fg, mut bg) = (None, None);
        for c in row {
            if bg != Some(c.bg) {
                let _ = write!(out, "\x1b[48;2;{};{};{}m", c.bg.0, c.bg.1, c.bg.2);
                bg = Some(c.bg);
            }
            if c.ch != ' ' && fg != Some(c.fg) {
                let _ = write!(out, "\x1b[38;2;{};{};{}m", c.fg.0, c.fg.1, c.fg.2);
                fg = Some(c.fg);
            }
            out.push(c.ch);
        }
        out.push_str(RESET);
    }
    out
}

// ── Tree generation ──────────────────────────────────────────────────────────

fn gen_tree(
    segs: &mut Vec<Seg>,
    x: f64,
    y: f64,
    angle: f64,
    len: f64,
    depth: u32,
    parent_start: f64,
    parent_dur: f64,
    rng: &mut impl RngExt,
) {
    if depth > 8 || len < 1.05 {
        return;
    }

    let start_t = if depth == 0 {
        0.0
    } else {
        parent_start + parent_dur * rng.random_range(0.50..0.78)
    };

    let duration = (len / (8.5 + depth as f64)).max(0.10);
    let ex = x + angle.cos() * len;
    let ey = y + angle.sin() * len;

    segs.push(Seg {
        x1: x,
        y1: y,
        x2: ex,
        y2: ey,
        depth,
        start_t,
        duration,
    });

    let child_count = match depth {
        0 => 2,
        1 | 2 => rng.random_range(2usize..=3),
        3 | 4 => rng.random_range(1usize..=3),
        _ => rng.random_range(1usize..=2),
    };

    let spread = rng.random_range(0.38..0.78);

    for i in 0..child_count {
        let frac = if child_count == 1 {
            0.5
        } else {
            i as f64 / (child_count - 1) as f64
        };

        let off = (frac - 0.5) * spread * 2.0 + rng.random_range(-0.11..0.11);
        let child_len = len * rng.random_range(0.58..0.78);

        gen_tree(
            segs,
            ex,
            ey,
            angle + off,
            child_len,
            depth + 1,
            start_t,
            duration,
            rng,
        );
    }
}

// ── Rendering helpers ────────────────────────────────────────────────────────

impl SpiritGroveMode {
    fn paint_sky(&self, buf: &mut Buf, w: usize, h: usize, t_abs: f64) {
        // Always night here, so the lights show; each season has its own.
        let (top, low): (Rgb, Rgb) = match self.season {
            Season::Spring => ((8, 13, 30), (26, 48, 58)),
            Season::Summer => ((6, 10, 28), (18, 42, 56)),
            Season::Autumn => ((14, 11, 28), (56, 38, 48)),
            Season::Winter => ((12, 17, 32), (46, 58, 76)),
        };
        let ground = self.ground_y.max(1.0);
        for y in 0..h {
            let t = (y as f64 / ground).min(1.0);
            for x in 0..w {
                let mut bg = mix(top, low, t.powf(1.4));
                let hill = ground - 2.0 - vnoise1(x as f64 * 0.045, 81) * ground * 0.26;
                if y as f64 >= hill {
                    bg = mix(scale(bg, 0.72), low, 0.10);
                }
                // Mist lying low between the trees.
                let mist = vnoise1(x as f64 * 0.05 - t_abs * 0.12 + y as f64 * 0.7, 82) * (t - 0.68).max(0.0);
                buf[y][x].bg = mix(bg, (120, 150, 165), mist * 0.75);
                if (y as f64) < hill - 1.0 && t < 0.6 && hash(x as i32, y as i32, 83) > 0.982 {
                    let tw = 0.5 + 0.5 * (t_abs * 1.7 + hash(x as i32, y as i32, 84) * TAU).sin();
                    buf[y][x].ch = if hash(x as i32, y as i32, 85) > 0.8 { '✦' } else { '·' };
                    buf[y][x].fg = mix(bg, (215, 225, 245), 0.35 + 0.5 * tw);
                }
            }
        }
    }

    fn paint_ground(&self, buf: &mut Buf, w: usize, h: usize, t_abs: f64) {
        let ground = self.ground_y.round().clamp(0.0, h.saturating_sub(1) as f64) as usize;
        let (dark, light): (Rgb, Rgb) = match self.season {
            Season::Spring => ((20, 40, 24), (92, 160, 78)),
            Season::Summer => ((16, 38, 24), (66, 140, 70)),
            Season::Autumn => ((40, 28, 22), (176, 108, 52)),
            Season::Winter => ((84, 98, 116), (214, 226, 238)),
        };
        for y in ground..h {
            let d = (y - ground) as f64;
            for x in 0..w {
                let (xi, yi) = (x as i32, y as i32);
                let n = hash(xi, yi, 86);
                let breeze = 0.5 + 0.5 * (x as f64 * 0.22 - t_abs * 1.5 + d).sin();
                let ch = match self.season {
                    Season::Winter => if n > 0.86 { '·' } else { ' ' },
                    Season::Autumn => ['*', '·', '"', ' ', '.', ' '][(n * 6.0) as usize % 6],
                    // Blades lean with the breeze; a few flowers in spring.
                    Season::Spring if n > 0.95 => '✿',
                    _ => if n > 0.72 { ' ' } else if breeze > 0.62 { '/' } else if n > 0.4 { '|' } else { '"' },
                };
                let fg = if ch == '✿' { [(255, 170, 205), (250, 235, 150), (235, 235, 255)][(n * 1000.0) as usize % 3] } else { mix(dark, light, 0.35 + 0.35 * breeze + 0.2 * n) };
                buf[y][x] = Cell { ch, fg, bg: scale(dark, 1.0 - 0.12 * d) };
            }
        }
    }

    fn paint_moon_or_sun(&self, buf: &mut Buf, w: usize, h: usize, _t_abs: f64) {
        if w < 24 || h < 10 {
            return;
        }
        let col: Rgb = match self.season {
            Season::Autumn => (255, 205, 150),
            Season::Winter => (215, 230, 250),
            _ => (245, 240, 210),
        };
        // It stands somewhere else in each season.
        let x = w as f64 * [0.82, 0.62, 0.22, 0.36][self.season as usize];
        let y = (h as f64 * 0.17).max(3.0);
        shine(buf, x, y, (h as f64 * 0.6).min(26.0), col, 0.20);
        for cy in -2i32..=2 {
            for cx in -5i32..=5 {
                let d = ((cx as f64 / 2.0).powi(2) + (cy as f64).powi(2)).sqrt();
                let (px, py) = (x as i32 + cx, y as i32 + cy);
                if d < 2.6 && in_bounds(w, h, px, py) {
                    let cell = &mut buf[py as usize][px as usize];
                    *cell = Cell { ch: ' ', fg: col, bg: mix(cell.bg, scale(col, 0.95), (2.5 - d).clamp(0.0, 1.0)) };
                }
            }
        }
    }

    fn paint_spirits(&self, buf: &mut Buf) {
        for s in &self.spirits {
            let pulse = 0.75 + 0.25 * (s.phase * 2.3).sin();
            for (i, &(x, y)) in s.trail.iter().enumerate().rev() {
                let k = 0.75 - i as f64 * 0.14;
                let (cx, cy) = (x.round() as i32, y.round() as i32);
                if (cx, cy) != (s.x.round() as i32, s.y.round() as i32) {
                    put(buf, cx, cy, if i < 2 { '°' } else { '·' }, scale(s.color, k));
                }
            }
            shine(buf, s.x, s.y, 8.0, s.color, 0.42 * pulse);
            put(buf, s.x.round() as i32, s.y.round() as i32, '●', mix(s.color, (255, 255, 255), 0.55 * pulse));
        }
    }

    fn paint_stag(&self, buf: &mut Buf, st: Stag) {
        let rows = STAG[((self.time * 1.8) as usize) % STAG.len()];
        let wide = 16;
        let left = st.x.round() as i32 - wide / 2;
        let top = self.ground_y.round() as i32 - rows.len() as i32 + 1;
        shine(buf, st.x, self.ground_y - 3.0, 17.0, (130, 215, 255), 0.36);
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate().filter(|c| c.1 != '.') {
                let x = if st.right { x as i32 } else { wide - 1 - x as i32 };
                let ch = match ch {
                    '/' if !st.right => '\\',
                    '\\' if !st.right => '/',
                    '(' if !st.right => ')',
                    ')' if !st.right => '(',
                    c => c,
                };
                let glow = 0.5 + 0.5 * (self.time * 2.0 + x as f64 * 0.4 + y as f64).sin();
                put(buf, left + x, top + y as i32, ch, mix((150, 225, 255), (255, 255, 255), glow * 0.7));
            }
        }
    }

    fn paint_seed(&self, buf: &mut Buf, w: usize, h: usize, x: f64, y: f64, idx: usize) {
        let sx = x.round() as i32;
        let sy = y.round() as i32;
        if in_bounds(w, h, sx, sy) {
            let pulse = ((self.time * 4.0 + idx as f64).sin() + 1.0) * 0.5;
            let col = blend((130, 90, 42), (220, 160, 70), pulse * 0.35);
            put(buf, sx, sy - 1, '●', col);
            shine(buf, x, y - 1.0, 5.0, col, 0.3 * pulse);
        }
    }

    fn paint_tree(
        &self,
        buf: &mut Buf,
        w: usize,
        h: usize,
        tree_i: usize,
        tree: GroveTree,
        local_t: f64,
        t_abs: f64,
    ) {
        let Some(segs) = self.segs.get(tree_i) else {
            return;
        };

        for seg in segs {
            if local_t < seg.start_t {
                continue;
            }

            let progress = ((local_t - seg.start_t) / seg.duration).clamp(0.0, 1.0);
            if progress <= 0.01 {
                continue;
            }

            let mut x2 = seg.x1 + (seg.x2 - seg.x1) * progress;
            let y2 = seg.y1 + (seg.y2 - seg.y1) * progress;

            let sway_amount = match self.season {
                Season::Spring => 0.25,
                Season::Summer => 0.55,
                Season::Autumn => 0.80,
                Season::Winter => 0.18,
            };

            if seg.depth >= 3 {
                x2 += (t_abs * 1.6 + seg.y1 * 0.19 + tree.hue_shift * 5.0).sin()
                    * sway_amount
                    * (seg.depth as f64 - 2.0)
                    * 0.18;
            }

            let col = branch_color(seg.depth, self.season, tree.hue_shift);
            if seg.depth <= 1 {
                paint_trunk(buf, (seg.x1, seg.y1), (x2, y2), seg.depth == 0);
                continue;
            }
            let ch = branch_char(seg.x2 - seg.x1, seg.y2 - seg.y1, seg.depth, self.season);

            draw_seg(buf, seg.x1, seg.y1, x2, y2, col, ch);
        }

        if local_t > tree.total_t * 0.72 {
            self.paint_canopy(buf, w, h, segs, local_t, t_abs, tree.hue_shift);
        }
    }

    fn paint_canopy(
        &self,
        buf: &mut Buf,
        w: usize,
        h: usize,
        segs: &[Seg],
        local_t: f64,
        t_abs: f64,
        hue_shift: f64,
    ) {
        let reveal = ((local_t - 4.0) / 5.0).clamp(0.0, 1.0);
        if reveal <= 0.0 {
            return;
        }

        let leaf_chars = match self.season {
            Season::Spring => ['✿', '·', '*', '✿'],
            Season::Summer => ['✦', '*', '·', '◦'],
            Season::Autumn => ['*', '·', '✦', '·'],
            Season::Winter => ['·', '·', '*', '·'],
        };

        for seg in segs.iter().filter(|s| s.depth >= 6) {
            let x = seg.x2.round() as i32;
            let y = seg.y2.round() as i32;

            if !in_bounds(w, h, x, y) {
                continue;
            }

            let gate = ((seg.x1 * 12.31 + seg.y1 * 7.77 + hue_shift * 99.0).sin() + 1.0) * 0.5;
            if gate > reveal {
                continue;
            }

            let idx = ((t_abs * 1.4 + seg.x1 * 0.31 + seg.y1 * 0.17) as usize) % leaf_chars.len();
            let col = leaf_color(self.season, hue_shift, gate);
            put(buf, x, y, leaf_chars[idx], col);
            // Leaves in shadow behind it, so the crown has some body.
            if self.season != Season::Winter {
                shine(buf, x as f64, y as f64, 3.0, col, 0.075);
            }
        }
    }

    fn paint_fireflies(&self, buf: &mut Buf, w: usize, h: usize, t_abs: f64) {
        for f in &self.fireflies {
            let x = f.x.round() as i32;
            let y = f.y.round() as i32;

            if !in_bounds(w, h, x, y) {
                continue;
            }

            let pulse = ((t_abs * 3.4 + f.phase).sin() + 1.0) * 0.5;
            if pulse < 0.32 {
                continue;
            }

            let col = (230, 255, 130);

            put(buf, x, y, '·', scale(col, 0.5 + 0.5 * pulse));
            shine(buf, f.x, f.y, 3.5, col, 0.22 * pulse);
        }
    }

    fn paint_animal(&self, buf: &mut Buf, animal: Animal) {
        // Facing right, then facing left; the legs take turns.
        let step = animal.phase.sin() > 0.0;
        let right = animal.vx >= 0.0;
        let (rows, color): (&[&str], Rgb) = match (animal.kind, right, step) {
            (AnimalKind::Fox, true, true) => (&["~,__^>", " /  \\ "], (232, 120, 52)),
            (AnimalKind::Fox, true, false) => (&["~,__^>", " \\  / "], (232, 120, 52)),
            (AnimalKind::Fox, false, true) => (&["<^__,~", " /  \\ "], (232, 120, 52)),
            (AnimalKind::Fox, false, false) => (&["<^__,~", " \\  / "], (232, 120, 52)),
            (AnimalKind::Rabbit, true, _) => (&[" //", "o_)"], (226, 220, 206)),
            (AnimalKind::Rabbit, false, _) => (&["\\\\ ", "(_o"], (226, 220, 206)),
            (AnimalKind::Deer, true, true) => (&["     Y ", " ,--/o>", " |\\ /| "], (196, 138, 84)),
            (AnimalKind::Deer, true, false) => (&["     Y ", " ,--/o>", " /| |\\ "], (196, 138, 84)),
            (AnimalKind::Deer, false, true) => (&[" Y     ", "<o\\--, ", " |\\ /| "], (196, 138, 84)),
            (AnimalKind::Deer, false, false) => (&[" Y     ", "<o\\--, ", " /| |\\ "], (196, 138, 84)),
        };
        let hop = if matches!(animal.kind, AnimalKind::Rabbit) && step { 1 } else { 0 };
        let left = animal.x.round() as i32 - rows[0].len() as i32 / 2;
        let top = self.ground_y.round() as i32 - rows.len() as i32 + 1 - hop;
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate().filter(|c| c.1 != ' ') {
                put(buf, left + x as i32, top + y as i32, ch, color);
            }
        }
    }
}

// ── Low-level helpers ────────────────────────────────────────────────────────

fn draw_seg(
    buf: &mut Buf,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    col: (u8, u8, u8),
    ch: char,
) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let steps = (dx.abs().max(dy.abs()) as usize + 1).max(1);

    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let x = (x1 + dx * t).round() as i32;
        let y = (y1 + dy * t).round() as i32;

        put(buf, x, y, ch, col);
    }
}

/// A trunk or a thick branch: bark with colour behind it.
fn paint_trunk(buf: &mut Buf, from: (f64, f64), to: (f64, f64), main: bool) {
    let rows = (to.1 - from.1).abs().ceil().max(1.0) as i32;
    for i in 0..=rows {
        let t = i as f64 / rows as f64;
        let (x, y) = (from.0 + (to.0 - from.0) * t, (from.1 + (to.1 - from.1) * t).round() as i32);
        let half = if main { 1.5 - 0.6 * t } else { 0.75 };
        for cx in (x - half).round() as i32..=(x + half).round() as i32 {
            if y >= 0 && cx >= 0 {
                if let Some(cell) = buf.get_mut(y as usize).and_then(|r| r.get_mut(cx as usize)) {
                    let n = hash(cx, y, 88);
                    let lit = if (cx as f64) < x { 1.25 } else { 0.85 };
                    cell.bg = scale((52, 36, 28), lit);
                    cell.fg = scale((96, 68, 48), lit);
                    cell.ch = if n > 0.6 { '|' } else if n > 0.35 { ':' } else { ' ' };
                }
            }
        }
    }
}

fn branch_char(dx: f64, dy: f64, depth: u32, season: Season) -> char {
    if depth >= 7 {
        return match season {
            Season::Spring => '✿',
            Season::Autumn => '*',
            Season::Winter => '·',
            Season::Summer => '*',
        };
    }

    if depth >= 5 {
        return '·';
    }

    let adx = dx.abs();
    let ady = dy.abs();

    if ady > adx * 2.0 {
        '│'
    } else if adx > ady * 2.0 {
        '─'
    } else if (dx > 0.0) == (dy < 0.0) {
        '/'
    } else {
        '\\'
    }
}

fn branch_color(depth: u32, season: Season, shift: f64) -> (u8, u8, u8) {
    let t = (depth as f64 / 8.0).clamp(0.0, 1.0);

    let trunk = (82, 52, 22);

    let leaf = leaf_color(season, shift, t);
    blend(trunk, leaf, t.powf(1.35))
}

fn leaf_color(season: Season, shift: f64, amount: f64) -> (u8, u8, u8) {
    let base = match season {
        Season::Spring => (85, 220, 95),
        Season::Summer => (35, 180, 65),
        Season::Autumn => {
            let warm = ((shift + amount) * TAU).sin() * 0.5 + 0.5;
            blend((235, 130, 55), (210, 185, 65), warm)
        }
        Season::Winter => (170, 190, 185),
    };

    base
}

