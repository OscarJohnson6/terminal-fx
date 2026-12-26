// ===== src/modes/space_ship.rs =====
//
// A fighter hunts saucers through an asteroid field, in half-block pixels.
//
// PREDICTIVE PATHFINDING
// Asteroids move from grid cell to grid cell on a fixed timer. Before every
// search we block the cells each asteroid covers NOW and the ones it will
// cover AFTER its next move, then run a breadth-first search to the nearest
// alien. On screen an asteroid glides between those two spots, so the route
// is safe the whole way. If the ship ever ends up inside a blocked area it
// first heads for the closest open cell.
//
// With a clear line to its target the ship turns its nose and fires.
//
// UNITS: positions are in cells (x) and rows (y), like the search grid. One
// row is two pixels tall, so distances double y first.
//
// Settings: asteroids, aliens, route line.

use crate::color::ColorProvider;
use crate::mode_base::{Mode, Param};
use crate::pixel::{blank, hash, mix, scale, smoothstep, vnoise2, Canvas, Layer, Rgb};
use rand::rngs::ThreadRng;
use rand::RngExt;
use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};

/// Clear space kept around asteroids, in pixels.
const MARGIN: f64 = 3.0;
const SHIP_SPEED: f64 = 17.0;
const LASER_SPEED: f64 = 95.0;
const LASER_RANGE: f64 = 34.0;
/// Where the light comes from (up, left, toward the viewer).
const LIGHT: (f64, f64, f64) = (-0.55, -0.60, 0.58);

const ROCKS: &[Rgb] = &[(158, 140, 124), (132, 134, 146), (164, 126, 100), (120, 126, 118)];

fn chance(rng: &mut ThreadRng, p: f64) -> bool {
    rng.random_range(0.0..1.0) < p
}

/// Shortest turn from angle `a` to angle `b`.
fn turn(a: f64, b: f64) -> f64 {
    (b - a + PI).rem_euclid(TAU) - PI
}

// ── Things in space ─────────────────────────────────────────────────

struct Star {
    x: f64,
    y: f64,
    /// 0 = far, 1 = near; near ones drift faster and shine brighter.
    near: f64,
    phase: f64,
}

struct Asteroid {
    /// Current and next grid cell: the search avoids both.
    gx: i32,
    gy: i32,
    ngx: i32,
    ngy: i32,
    vgx: i32,
    vgy: i32,
    interval: f64,
    timer: f64,
    /// Radius in pixels.
    radius: f64,
    angle: f64,
    spin: f64,
    seed: i32,
    color: Rgb,
}

impl Asteroid {
    /// Where it is on screen, in pixels: part-way between its two cells.
    fn pos(&self) -> (f64, f64) {
        let t = (1.0 - self.timer / self.interval).clamp(0.0, 1.0);
        let x = self.gx as f64 + (self.ngx - self.gx) as f64 * t;
        let y = self.gy as f64 + (self.ngy - self.gy) as f64 * t;
        (x, y * 2.0)
    }

    fn plan_next(&mut self, w: i32, h: i32) {
        if self.gx + self.vgx < 1 || self.gx + self.vgx > w - 2 {
            self.vgx = -self.vgx;
        }
        if self.gy + self.vgy < 1 || self.gy + self.vgy > h - 2 {
            self.vgy = -self.vgy;
        }
        self.ngx = (self.gx + self.vgx).clamp(0, w - 1);
        self.ngy = (self.gy + self.vgy).clamp(0, h - 1);
    }
}

struct Alien {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    turn_in: f64,
    big: bool,
    hp: i32,
    /// Seconds since it appeared, for the arrival.
    age: f64,
    /// Seconds left of the white flash after a hit.
    flash: f64,
    phase: f64,
}

/// A laser bolt, in pixels.
struct Bolt {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
}

struct Particle {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    life: f64,
    max: f64,
    col: Rgb,
}

/// An expanding shock wave.
struct Ring {
    x: f64,
    y: f64,
    age: f64,
    size: f64,
    col: Rgb,
}

// ── Route planning ──────────────────────────────────────────────────

struct Grid {
    w: usize,
    h: usize,
    blocked: Vec<bool>,
}

impl Grid {
    /// Block every cell within `r` pixels of a cell.
    fn mark(&mut self, cx: i32, cy: i32, r: f64) {
        let (rx, ry) = (r.ceil() as i32, (r / 2.0).ceil() as i32);
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let (x, y) = (cx + dx, cy + dy);
                if (dx as f64).hypot(dy as f64 * 2.0) <= r && x >= 0 && y >= 0 && x < self.w as i32 && y < self.h as i32 {
                    self.blocked[y as usize * self.w + x as usize] = true;
                }
            }
        }
    }

    /// Breadth-first search from `start` to the nearest cell `goal` accepts.
    /// `free` also walks through blocked cells.
    fn search(&self, start: usize, free: bool, goal: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
        const DIRS: &[(i32, i32)] = &[(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];
        let mut from = vec![usize::MAX; self.blocked.len()];
        let mut queue = VecDeque::from([start]);
        from[start] = start;
        while let Some(i) = queue.pop_front() {
            if i != start && goal(i) {
                let mut path = Vec::new();
                let mut at = i;
                while at != start {
                    path.push((at % self.w, at / self.w));
                    at = from[at];
                }
                path.reverse();
                return path;
            }
            let (x, y) = ((i % self.w) as i32, (i / self.w) as i32);
            for &(dx, dy) in DIRS {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= self.w as i32 || ny >= self.h as i32 {
                    continue;
                }
                let n = ny as usize * self.w + nx as usize;
                if from[n] == usize::MAX && (free || !self.blocked[n]) {
                    from[n] = i;
                    queue.push_back(n);
                }
            }
        }
        Vec::new()
    }
}

// ── The mode ────────────────────────────────────────────────────────

pub struct SpaceShipMode {
    speed: f64,
    dims: (u16, u16),
    time: f64,
    space: Layer,
    stars: Vec<Star>,
    asteroids: Vec<Asteroid>,
    aliens: Vec<Alien>,
    bolts: Vec<Bolt>,
    particles: Vec<Particle>,
    rings: Vec<Ring>,

    ship_x: f64,
    ship_y: f64,
    heading: f64,
    /// Current speed as a share of full speed.
    throttle: f64,
    gun: f64,
    gun_side: f64,
    /// Seconds the shield still glows after a knock.
    shield: f64,
    path: Vec<(usize, usize)>,
    path_step: usize,
    path_timer: f64,
    escaping: bool,
    /// Seconds spent boxed in; the ship squeezes through tighter gaps then.
    boxed: f64,
    target: Option<usize>,
    kills: u32,
    since_big: u32,

    // User settings (see `params`).
    asteroid_count: usize,
    alien_count: usize,
    show_route: bool,
}

impl SpaceShipMode {
    pub fn new(speed: f64, _color: ColorProvider) -> Self {
        Self {
            speed,
            dims: (0, 0),
            time: 0.0,
            space: Layer::new(1, 1),
            stars: Vec::new(),
            asteroids: Vec::new(),
            aliens: Vec::new(),
            bolts: Vec::new(),
            particles: Vec::new(),
            rings: Vec::new(),
            ship_x: 0.0,
            ship_y: 0.0,
            heading: 0.0,
            throttle: 0.0,
            gun: 0.0,
            gun_side: 1.0,
            shield: 0.0,
            path: Vec::new(),
            path_step: 0,
            path_timer: 0.0,
            escaping: false,
            boxed: 0.0,
            target: None,
            kills: 0,
            since_big: 0,
            asteroid_count: 14,
            alien_count: 4,
            show_route: true,
        }
    }

    fn setup(&mut self, width: u16, height: u16) {
        let mut rng = rand::rng();
        let (w, h) = (width as f64, height as f64);
        self.space = paint_space(width as usize, height as usize * 2, rng.random_range(0..10_000));
        self.stars = (0..(w * h / 32.0) as usize)
            .map(|_| Star {
                x: rng.random_range(0.0..w),
                y: rng.random_range(0.0..h * 2.0),
                near: rng.random_range(0.0f64..1.0).powi(2),
                phase: rng.random_range(0.0..TAU),
            })
            .collect();
        self.ship_x = w * 0.15;
        self.ship_y = h * 0.5;
        self.asteroids.clear();
        self.aliens.clear();
        self.bolts.clear();
        self.particles.clear();
        self.rings.clear();
        self.path.clear();
    }

    /// Small windows get fewer asteroids than the setting says.
    fn wanted_asteroids(&self) -> usize {
        let room = self.dims.0 as f64 * self.dims.1 as f64 / 5800.0;
        (self.asteroid_count as f64 * room.clamp(0.15, 2.5)).round() as usize
    }

    fn spawn_asteroid(&mut self, rng: &mut ThreadRng) {
        let (w, h) = (self.dims.0 as i32, self.dims.1 as i32);
        let small = if self.dims.0 < 60 { 0.75 } else { 1.0 };
        let radius = [2.6, 2.6, 4.2, 4.2, 6.2][rng.random_range(0..5)] * small * rng.random_range(0.9..1.12);
        // A spot away from the ship and the other rocks.
        for _ in 0..30 {
            let (gx, gy) = (rng.random_range(1..w - 1), rng.random_range(1..h - 1));
            let far = (gx as f64 - self.ship_x).hypot((gy as f64 - self.ship_y) * 2.0) > radius + 12.0;
            let apart = self
                .asteroids
                .iter()
                .all(|a| ((gx - a.gx) as f64).hypot((gy - a.gy) as f64 * 2.0) > radius + a.radius + 2.0);
            if !far || !apart {
                continue;
            }
            let (vgx, vgy) = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)][rng.random_range(0..8)];
            let interval = rng.random_range(0.35..0.8) * (0.7 + radius * 0.08);
            let mut a = Asteroid {
                gx,
                gy,
                ngx: gx,
                ngy: gy,
                vgx,
                vgy,
                interval,
                timer: rng.random_range(0.0..interval),
                radius,
                angle: rng.random_range(0.0..TAU),
                spin: rng.random_range(-0.9..0.9),
                seed: rng.random_range(0..10_000),
                color: ROCKS[rng.random_range(0..ROCKS.len())],
            };
            a.plan_next(w, h);
            self.asteroids.push(a);
            return;
        }
    }

    fn spawn_alien(&mut self, rng: &mut ThreadRng) {
        let (w, h) = (self.dims.0 as f64, self.dims.1 as f64);
        let big = self.since_big >= 14 && !self.aliens.iter().any(|a| a.big);
        if big {
            self.since_big = 0;
        }
        let mut spot = (w * 0.8, h * 0.5);
        for _ in 0..20 {
            spot = (rng.random_range(4.0..(w - 4.0).max(5.0)), rng.random_range(2.0..(h - 2.0).max(3.0)));
            let far = (spot.0 - self.ship_x).hypot((spot.1 - self.ship_y) * 2.0) > w.min(h * 2.0) * 0.4;
            if far && self.asteroids.iter().all(|a| (spot.0 - a.gx as f64).hypot((spot.1 - a.gy as f64) * 2.0) > a.radius + 5.0) {
                break;
            }
        }
        self.aliens.push(Alien {
            x: spot.0,
            y: spot.1,
            vx: 0.0,
            vy: 0.0,
            turn_in: 0.5,
            big,
            hp: if big { 6 } else { 1 },
            age: 0.0,
            flash: 0.0,
            phase: rng.random_range(0.0..TAU),
        });
        self.rings.push(Ring { x: spot.0, y: spot.1 * 2.0, age: 0.0, size: 7.0, col: (120, 255, 170) });
    }

    fn move_asteroids(&mut self, dt: f64) {
        let (w, h) = (self.dims.0 as i32, self.dims.1 as i32);
        for i in 0..self.asteroids.len() {
            let a = &mut self.asteroids[i];
            a.angle += a.spin * dt;
            a.timer -= dt;
            if a.timer > 0.0 {
                continue;
            }
            a.timer += a.interval;
            a.timer = a.timer.max(0.0);
            (a.gx, a.gy) = (a.ngx, a.ngy);
            a.plan_next(w, h);
            // Turn back rather than drift into another rock.
            for attempt in 0..2 {
                let a = &self.asteroids[i];
                let crash = self.asteroids.iter().enumerate().any(|(j, b)| {
                    let gap = |x: i32, y: i32| ((x - b.ngx) as f64).hypot((y - b.ngy) as f64 * 2.0);
                    j != i && gap(a.ngx, a.ngy) < a.radius + b.radius + 1.0 && gap(a.ngx, a.ngy) < gap(a.gx, a.gy)
                });
                if !crash {
                    break;
                }
                let a = &mut self.asteroids[i];
                if attempt == 0 {
                    (a.vgx, a.vgy) = (-a.vgx, -a.vgy);
                    a.plan_next(w, h);
                } else {
                    (a.ngx, a.ngy) = (a.gx, a.gy);
                }
            }
        }
    }

    fn rebuild_path(&mut self) {
        let (w, h) = (self.dims.0 as usize, self.dims.1 as usize);
        let cell = |x: f64, y: f64| (y.round().max(0.0) as usize).min(h - 1) * w + (x.round().max(0.0) as usize).min(w - 1);
        self.path_step = 0;
        self.path.clear();

        let mut grid = Grid { w, h, blocked: vec![false; w * h] };
        let margin = if self.boxed > 3.0 { 1.0 } else { MARGIN };
        for a in &self.asteroids {
            grid.mark(a.gx, a.gy, a.radius + margin);
            grid.mark(a.ngx, a.ngy, a.radius + margin);
        }

        let near = |a: &Alien| (a.x - self.ship_x).hypot((a.y - self.ship_y) * 2.0);
        self.target = (0..self.aliens.len()).min_by(|&a, &b| near(&self.aliens[a]).total_cmp(&near(&self.aliens[b])));

        let start = cell(self.ship_x, self.ship_y);
        self.escaping = grid.blocked[start];
        if self.escaping {
            self.path = grid.search(start, true, |i| !grid.blocked[i]);
            return;
        }
        if let Some(t) = self.target {
            let goal = cell(self.aliens[t].x, self.aliens[t].y);
            grid.blocked[goal] = false;
            self.path = grid.search(start, false, |i| i == goal);
        }
    }

    /// Is there anything between the ship and a point (in pixels)?
    fn clear_line(&self, tx: f64, ty: f64) -> bool {
        let (x0, y0) = (self.ship_x, self.ship_y * 2.0);
        let (dx, dy) = (tx - x0, ty - y0);
        let len2 = (dx * dx + dy * dy).max(0.01);
        self.asteroids.iter().all(|a| {
            let (ax, ay) = a.pos();
            let t = (((ax - x0) * dx + (ay - y0) * dy) / len2).clamp(0.0, 1.0);
            (x0 + dx * t - ax).hypot(y0 + dy * t - ay) > a.radius + 0.8
        })
    }

    fn fly(&mut self, dt: f64, rng: &mut ThreadRng) {
        self.path_timer -= dt;
        if self.path_timer <= 0.0 || self.path_step >= self.path.len() {
            self.rebuild_path();
            self.path_timer = 0.3;
        }

        let stuck = self.escaping || self.path.is_empty();
        self.boxed = (self.boxed + if stuck { dt } else { -dt }).clamp(0.0, 6.0);

        // Take aim if the target is close and in the open.
        let mut aim = None;
        let mut close = false;
        if let Some(a) = self.target.and_then(|t| self.aliens.get(t)) {
            let (tx, ty) = (a.x, a.y * 2.0);
            let (dx, dy) = (tx - self.ship_x, ty - self.ship_y * 2.0);
            let dist = dx.hypot(dy);
            if dist < LASER_RANGE && a.age > 0.8 && self.clear_line(tx, ty) {
                // Lead the target a little.
                let lead = dist / LASER_SPEED;
                aim = Some((dy + a.vy * 2.0 * lead).atan2(dx + a.vx * lead));
                close = dist < 15.0;
            }
        }

        // Fly along the route, cutting the grid's corners a little.
        let mut want = 0.0;
        let mut course = self.heading;
        if self.path_step < self.path.len() && (!close || self.escaping) {
            let ahead = if self.escaping { 0 } else { 2 };
            let (px, py) = self.path[(self.path_step + ahead).min(self.path.len() - 1)];
            let (dx, dy) = (px as f64 - self.ship_x, (py as f64 - self.ship_y) * 2.0);
            course = dy.atan2(dx);
            want = 1.0;
            let mv = (SHIP_SPEED * self.throttle.max(0.25) * dt).min(dx.hypot(dy));
            self.ship_x += course.cos() * mv;
            self.ship_y += course.sin() * mv / 2.0;
            while self.path_step < self.path.len() {
                let (nx, ny) = self.path[self.path_step];
                if (nx as f64 - self.ship_x).hypot((ny as f64 - self.ship_y) * 2.0) > 2.3 {
                    break;
                }
                self.path_step += 1;
            }
        }
        self.throttle += (want - self.throttle) * (4.0 * dt).min(1.0);
        self.ship_x = self.ship_x.clamp(1.0, self.dims.0 as f64 - 2.0);
        self.ship_y = self.ship_y.clamp(0.5, self.dims.1 as f64 - 1.5);

        let face = aim.unwrap_or(course);
        self.heading += turn(self.heading, face).clamp(-7.0 * dt, 7.0 * dt);

        self.gun -= dt;
        if let Some(a) = aim {
            if self.gun <= 0.0 && turn(self.heading, a).abs() < 0.15 {
                self.gun = 0.22;
                self.gun_side = -self.gun_side;
                let (c, s) = (self.heading.cos(), self.heading.sin());
                let side = self.gun_side * 1.6;
                self.bolts.push(Bolt {
                    x: self.ship_x + c * 4.0 - s * side,
                    y: self.ship_y * 2.0 + s * 4.0 + c * side,
                    vx: a.cos() * LASER_SPEED,
                    vy: a.sin() * LASER_SPEED,
                    life: 0.8,
                });
            }
        }

        // Exhaust.
        if chance(rng, 45.0 * self.throttle * dt) {
            let back = self.heading + PI + rng.random_range(-0.25..0.25);
            let v = rng.random_range(8.0..18.0);
            let life = rng.random_range(0.15..0.45);
            self.particles.push(Particle {
                x: self.ship_x + back.cos() * 4.5,
                y: self.ship_y * 2.0 + back.sin() * 4.5,
                vx: back.cos() * v,
                vy: back.sin() * v,
                life,
                max: life,
                col: [(255, 210, 120), (255, 140, 50), (120, 190, 255)][rng.random_range(0..3)],
            });
        }

        // A knock only lights up the shield.
        let hit = self.asteroids.iter().any(|a| {
            let (ax, ay) = a.pos();
            (ax - self.ship_x).hypot(ay - self.ship_y * 2.0) < a.radius + 1.5
        });
        self.shield = if hit { 0.5 } else { (self.shield - dt).max(0.0) };
    }

    fn sparks(&mut self, x: f64, y: f64, n: usize, power: f64, cols: &[Rgb], rng: &mut ThreadRng) {
        for _ in 0..n {
            let a: f64 = rng.random_range(0.0..TAU);
            let v = power * rng.random_range(0.2f64..1.0);
            let life = rng.random_range(0.25..0.9);
            self.particles.push(Particle {
                x,
                y,
                vx: a.cos() * v,
                vy: a.sin() * v,
                life,
                max: life,
                col: cols[rng.random_range(0..cols.len())],
            });
        }
    }

    fn move_bolts(&mut self, dt: f64, rng: &mut ThreadRng) {
        let mut chips = Vec::new();
        let (aliens, asteroids) = (&mut self.aliens, &self.asteroids);
        self.bolts.retain_mut(|b| {
            b.life -= dt;
            for _ in 0..3 {
                b.x += b.vx * dt / 3.0;
                b.y += b.vy * dt / 3.0;
                for a in aliens.iter_mut() {
                    let r = if a.big { 6.0 } else { 3.8 };
                    if a.hp > 0 && (a.x - b.x).hypot((a.y * 2.0 - b.y) * 1.4) < r {
                        a.hp -= 1;
                        a.flash = 0.12;
                        return false;
                    }
                }
                for a in asteroids {
                    let (ax, ay) = a.pos();
                    if (ax - b.x).hypot(ay - b.y) < a.radius {
                        chips.push((b.x, b.y));
                        return false;
                    }
                }
            }
            b.life > 0.0
        });
        for (x, y) in chips {
            self.sparks(x, y, 5, 12.0, &[(190, 170, 150), (120, 110, 100)], rng);
        }

        let mut i = 0;
        while i < self.aliens.len() {
            if self.aliens[i].hp > 0 {
                i += 1;
                continue;
            }
            let a = self.aliens.remove(i);
            self.kills += 1;
            self.since_big += 1;
            self.path_timer = 0.0;
            let (n, power, size) = if a.big { (70, 42.0, 16.0) } else { (30, 28.0, 9.0) };
            let green: &[Rgb] = if a.big { &[(255, 240, 200), (255, 120, 220), (170, 90, 255)] } else { &[(255, 250, 200), (255, 170, 60), (110, 255, 150)] };
            self.sparks(a.x, a.y * 2.0, n, power, green, rng);
            self.rings.push(Ring { x: a.x, y: a.y * 2.0, age: 0.0, size, col: green[2] });
        }
        // The target index may be stale now.
        self.target = None;
    }

    fn move_aliens(&mut self, dt: f64, rng: &mut ThreadRng) {
        let (w, h) = (self.dims.0 as f64, self.dims.1 as f64);
        for a in &mut self.aliens {
            a.age += dt;
            a.flash = (a.flash - dt).max(0.0);
            a.turn_in -= dt;
            if a.turn_in <= 0.0 {
                let ang: f64 = rng.random_range(0.0..TAU);
                let v = rng.random_range(2.0..5.0) * if a.big { 0.6 } else { 1.0 };
                (a.vx, a.vy) = (ang.cos() * v, ang.sin() * v * 0.5);
                a.turn_in = rng.random_range(1.5..4.5);
            }
            // Slide around rocks.
            for r in &self.asteroids {
                let (ax, ay) = r.pos();
                let (dx, dy) = (a.x - ax, a.y * 2.0 - ay);
                let d = dx.hypot(dy).max(0.1);
                if d < r.radius + 4.5 {
                    a.x += dx / d * 7.0 * dt;
                    a.y += dy / d * 3.5 * dt;
                }
            }
            a.x += a.vx * dt;
            a.y += a.vy * dt;
            if a.x < 4.0 || a.x > w - 5.0 {
                a.vx = -a.vx;
                a.x = a.x.clamp(4.0, (w - 5.0).max(4.0));
            }
            if a.y < 2.5 || a.y > h - 3.0 {
                a.vy = -a.vy;
                a.y = a.y.clamp(2.5, (h - 3.0).max(2.5));
            }
        }
    }
}

impl Mode for SpaceShipMode {
    fn update(&mut self, dt: f64, width: u16, height: u16, _t: f64) {
        if width < 12 || height < 6 {
            return;
        }
        if self.dims != (width, height) {
            self.dims = (width, height);
            self.setup(width, height);
        }
        let dt = (dt * self.speed).min(0.1);
        self.time += dt;
        let mut rng = rand::rng();

        let want = self.wanted_asteroids();
        self.asteroids.truncate(want);
        if self.asteroids.len() < want {
            self.spawn_asteroid(&mut rng);
        }
        let most = self.alien_count.min((width as usize / 14).max(1));
        self.aliens.truncate(most);
        if self.aliens.len() < most && (self.aliens.is_empty() || chance(&mut rng, 0.6 * dt)) {
            self.spawn_alien(&mut rng);
        }

        for s in &mut self.stars {
            s.x -= (0.15 + 1.6 * s.near) * dt;
            if s.x < 0.0 {
                s.x += width as f64;
            }
        }
        self.move_asteroids(dt);
        self.move_aliens(dt, &mut rng);
        self.fly(dt, &mut rng);
        let target = self.target;
        let before = self.aliens.len();
        self.move_bolts(dt, &mut rng);
        if self.aliens.len() == before {
            self.target = target;
        }

        for p in &mut self.particles {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vx *= 1.0 - 1.2 * dt;
            p.vy *= 1.0 - 1.2 * dt;
            p.life -= dt;
        }
        self.particles.retain(|p| p.life > 0.0);
        for r in &mut self.rings {
            r.age += dt;
        }
        self.rings.retain(|r| r.age < 0.6);
    }

    fn render(&self, width: u16, height: u16, _t: f64) -> String {
        if self.dims != (width, height) {
            return blank(width as usize, height as usize);
        }
        let mut c = Canvas::from_layer(&self.space);
        for s in &self.stars {
            // Not in front of the planet.
            let i = (s.y as usize * self.space.w + s.x as usize).min(self.space.pix.len() - 1);
            let p = self.space.pix[i];
            if p.0 as u32 + p.1 as u32 + p.2 as u32 > 230 || p.0 > p.2 && p.0 > 24 {
                continue;
            }
            let tw = 0.65 + 0.35 * (self.time * 1.7 + s.phase).sin();
            let col = if s.phase > 5.0 { (255, 220, 190) } else if s.phase > 3.8 { (190, 210, 255) } else { (240, 240, 250) };
            c.put(s.x, s.y, col, (0.18 + 0.8 * s.near) * tw);
        }

        if self.show_route {
            self.draw_route(&mut c);
        }
        for a in &self.asteroids {
            draw_asteroid(&mut c, a);
        }
        for a in &self.aliens {
            self.draw_alien(&mut c, a);
        }
        for b in &self.bolts {
            for i in 0..5 {
                let back = i as f64 / LASER_SPEED;
                let col = if i < 2 { (220, 255, 255) } else { (70, 210, 255) };
                c.put(b.x - b.vx * back, b.y - b.vy * back, col, 1.0 - i as f64 * 0.17);
            }
        }
        for p in &self.particles {
            let f = (p.life / p.max).clamp(0.0, 1.0);
            c.put(p.x, p.y, mix((120, 30, 30), p.col, f), f.sqrt());
        }
        for r in &self.rings {
            let t = r.age / 0.6;
            let radius = r.size * (1.0 - (1.0 - t).powi(2));
            let n = (radius * 7.0).max(8.0) as i32;
            for i in 0..n {
                let a = TAU * i as f64 / n as f64;
                c.put(r.x + a.cos() * radius, r.y + a.sin() * radius, r.col, 0.7 * (1.0 - t));
            }
        }
        self.draw_ship(&mut c);

        // Status text over the top-left corner.
        let state = if self.escaping {
            ("EVADING", "\x1b[38;2;255;150;90m")
        } else if self.path.is_empty() {
            ("SCANNING", "\x1b[38;2;150;170;200m")
        } else {
            ("HUNTING", "\x1b[38;2;110;230;150m")
        };
        let mut out = c.to_half_blocks();
        if width >= 30 {
            out.push_str(&format!(
                "\x1b[1;2H\x1b[48;2;6;8;20m{}{:<9}\x1b[38;2;255;215;110mKILLS {:03}\x1b[0m",
                state.1, state.0, self.kills
            ));
        }
        out
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::slider("asteroids", "Asteroids", 0.0, 30.0, 1.0, self.asteroid_count as f64),
            Param::slider("aliens", "Aliens", 1.0, 8.0, 1.0, self.alien_count as f64),
            Param::toggle("route", "Show planned route", self.show_route),
        ]
    }

    fn set_param(&mut self, id: &str, value: f64) {
        match id {
            "asteroids" => self.asteroid_count = value.clamp(0.0, 30.0).round() as usize,
            "aliens" => self.alien_count = value.clamp(1.0, 8.0).round() as usize,
            "route" => self.show_route = value >= 0.5,
            _ => {}
        }
    }
}

// ── Drawing ─────────────────────────────────────────────────────────

/// The still backdrop: a nebula and a distant ringed planet.
fn paint_space(w: usize, ph: usize, seed: u32) -> Layer {
    let mut sky = Layer::new(w, ph);
    let (a, b) = [((92, 40, 130), (24, 84, 130)), ((20, 96, 110), (70, 44, 140)), ((130, 48, 76), (52, 44, 130))][seed as usize % 3];
    let size = (w.min(ph) as f64 * 0.17).clamp(4.0, 16.0);
    let (px, py) = (w as f64 * 0.80, ph as f64 * 0.26);
    let tilt = -0.35f64;
    for y in 0..ph as i32 {
        for x in 0..w as i32 {
            let (xf, yf) = (x as f64, y as f64);
            let n = 0.55 * vnoise2(xf / 26.0, yf / 20.0, seed) + 0.3 * vnoise2(xf / 11.0, yf / 9.0, seed + 1) + 0.15 * vnoise2(xf / 5.0, yf / 5.0, seed + 2);
            let hue = vnoise2(xf / 40.0, yf / 34.0, seed + 3);
            let mut col = mix((5, 6, 18), mix(a, b, hue), 0.55 * smoothstep(0.48, 0.85, n));

            let (dx, dy) = ((xf - px) / size, (yf - py) / size);
            // The ring passes behind the top of the planet and in front below.
            let (rx, ry) = (dx * tilt.cos() - dy * tilt.sin(), (dx * tilt.sin() + dy * tilt.cos()) * 3.6);
            let ring = rx.hypot(ry);
            let d = dx.hypot(dy);
            if d < 1.0 {
                let z = (1.0 - d * d).sqrt();
                let light = (dx * LIGHT.0 + dy * LIGHT.1 + z * LIGHT.2).max(0.0);
                let band = 0.5 + 0.5 * ((rx * 0.6 + ry * 1.9) + vnoise2(rx * 3.0, ry * 2.0, seed) * 1.5).sin();
                let base = mix((214, 158, 112), (164, 98, 92), band);
                let edge = smoothstep(1.0, 0.94, d);
                col = mix(col, scale(base, 0.10 + 0.80 * light), edge);
            }
            if (1.35..2.0).contains(&ring) && (d > 1.0 || ry > 0.0) {
                let gap = if (1.62..1.70).contains(&ring) { 0.15 } else { 0.5 };
                col = mix(col, (204, 182, 158), gap);
            }
            sky.set(x, y, col);
        }
    }
    sky
}

fn draw_asteroid(c: &mut Canvas, a: &Asteroid) {
    let (cx, cy) = a.pos();
    let reach = (a.radius * 1.3 + 1.0).ceil() as i32;
    let craters: Vec<(f64, f64, f64)> = (0..if a.radius > 5.0 { 5 } else { 3 })
        .map(|i| {
            let ang = a.angle + TAU * hash(a.seed, i, 41);
            let r = 0.75 * hash(a.seed, i, 42).sqrt();
            (ang.cos() * r, ang.sin() * r, 0.16 + 0.16 * hash(a.seed, i, 43))
        })
        .collect();
    let (x0, y0) = (cx.round() as i32, cy.round() as i32);
    for y in y0 - reach..=y0 + reach {
        for x in x0 - reach..=x0 + reach {
            let (dx, dy) = ((x as f64 - cx) / a.radius, (y as f64 - cy) / a.radius);
            let d = dx.hypot(dy);
            // A lumpy outline that turns with the rock.
            let th = dy.atan2(dx) - a.angle;
            let s = a.seed as f64;
            let edge = 1.0 + 0.11 * (3.0 * th + s).sin() + 0.07 * (5.0 * th + s * 1.7).sin();
            let cover = ((edge - d) * a.radius + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let k = (d / edge).min(1.0);
            let z = (1.0 - k * k).sqrt();
            let mut light = (dx * LIGHT.0 + dy * LIGHT.1 + z * LIGHT.2).max(0.0);
            for &(kx, ky, kr) in &craters {
                let (ex, ey) = (dx - kx, dy - ky);
                let e = ex.hypot(ey) / kr;
                if e < 1.0 {
                    // The far wall of a crater catches the light.
                    light *= 0.62 - 0.45 * (ex * LIGHT.0 + ey * LIGHT.1) / kr;
                } else if e < 1.5 && a.radius > 3.5 {
                    light *= 1.12;
                }
            }
            let (ca, sa) = (a.angle.cos(), a.angle.sin());
            let grain = vnoise2((dx * ca + dy * sa) * a.radius * 0.8 + 50.0, (dy * ca - dx * sa) * a.radius * 0.8 + 50.0, a.seed as u32);
            c.blend(x, y, scale(a.color, (0.16 + 1.02 * light) * (0.85 + 0.3 * grain)), cover);
        }
    }
}

/// Draw a turned shape. `paint(u, v)` gives the colour at a point in the
/// shape's own pixels, u forward and v to its right. Four samples per pixel
/// keep it smooth at any angle.
fn draw_turned(c: &mut Canvas, cx: f64, cy: f64, heading: f64, reach: f64, paint: impl Fn(f64, f64) -> Option<Rgb>) {
    let (co, si) = (heading.cos(), heading.sin());
    let r = reach.ceil() as i32 + 1;
    let (x0, y0) = (cx.round() as i32, cy.round() as i32);
    for y in y0 - r..=y0 + r {
        for x in x0 - r..=x0 + r {
            let (mut sum, mut n) = ((0.0, 0.0, 0.0), 0.0);
            for (ox, oy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                let (dx, dy) = (x as f64 + ox - cx, y as f64 + oy - cy);
                if let Some(p) = paint(dx * co + dy * si, dy * co - dx * si) {
                    sum = (sum.0 + p.0 as f64, sum.1 + p.1 as f64, sum.2 + p.2 as f64);
                    n += 1.0;
                }
            }
            if n > 0.0 {
                c.blend(x, y, ((sum.0 / n) as u8, (sum.1 / n) as u8, (sum.2 / n) as u8), n / 4.0);
            }
        }
    }
}

impl SpaceShipMode {
    fn draw_ship(&self, c: &mut Canvas) {
        let (x, y) = (self.ship_x, self.ship_y * 2.0);
        let (co, si) = (self.heading.cos(), self.heading.sin());

        // Flame, longer at speed.
        let flicker = 0.75 + 0.25 * (self.time * 47.0).sin();
        let len = (1.5 + 5.5 * self.throttle) * flicker;
        c.disk(x - co * 5.0, y - si * 5.0, 3.2, (255, 130, 40), 0.22 * self.throttle);
        for i in 0..(len * 2.0) as i32 {
            let d = i as f64 / 2.0;
            let col = mix((255, 246, 200), (255, 96, 30), d / len.max(0.1));
            for side in [-0.9, 0.9] {
                c.put(x - co * (4.0 + d) - si * side, y - si * (4.0 + d) + co * side, col, 1.0 - 0.7 * d / len);
            }
        }

        draw_turned(c, x, y, self.heading, 7.0, |u, v| {
            let side = v.abs();
            // Shade the wing that faces away from the light.
            let light = 0.92 - 0.16 * v.signum() * (co * LIGHT.1 - si * LIGHT.0).signum() * -1.0;
            if ((u - 0.9) / 1.7).powi(2) + (side / 0.95).powi(2) < 1.0 {
                return Some((96, 214, 255));
            }
            if (-4.2..6.0).contains(&u) && side < 1.7 * (1.0 - ((u + 1.0) / 7.2).max(0.0)) {
                return Some(scale((226, 230, 240), light));
            }
            if (-4.0..1.2).contains(&u) && side < 4.8 - (u + 4.0) * 0.85 {
                return Some(if side > 3.3 && u < -1.5 { (232, 70, 62) } else { scale((150, 160, 182), light) });
            }
            // Gun barrels.
            ((1.2..3.0).contains(&u) && (1.5..2.1).contains(&side)).then_some((110, 118, 138))
        });

        if self.shield > 0.0 {
            for i in 0..44 {
                let a = TAU * i as f64 / 44.0;
                c.put(x + a.cos() * 7.0, y + a.sin() * 7.0, (110, 200, 255), 0.9 * (self.shield / 0.5));
            }
        }
    }

    fn draw_alien(&self, c: &mut Canvas, a: &Alien) {
        let size = if a.big { 1.75 } else { 1.0 } * smoothstep(0.2, 0.8, a.age);
        if size < 0.15 {
            return;
        }
        let (x, y) = (a.x, a.y * 2.0 + 0.6 * (self.time * 2.2 + a.phase).sin());
        let tilt = (a.vx * 0.035).clamp(-0.2, 0.2);
        let (hull, dome, lamp): (Rgb, Rgb, Rgb) =
            if a.big { ((158, 116, 196), (255, 170, 230), (255, 90, 200)) } else { ((120, 176, 142), (170, 255, 214), (130, 255, 120)) };
        draw_turned(c, x, y, tilt, 6.0 * size, |u, v| {
            let (u, v) = (u / size, v / size);
            let col = if (u / 5.0).powi(2) + ((v - 0.4) / 1.55).powi(2) < 1.0 {
                if (0.5..1.3).contains(&v) && (u * 0.62 + 10.0).fract() < 0.45 {
                    // Lights run around the rim.
                    let i = (u * 0.62 + 10.0).floor() as i32;
                    let on = (i + (self.time * 5.0 + a.phase) as i32).rem_euclid(3) == 0;
                    if on { mix(lamp, (255, 255, 255), 0.4) } else { scale(lamp, 0.45) }
                } else {
                    scale(hull, 1.05 - 0.28 * (v + 0.6) - 0.05 * u)
                }
            } else if v < 0.0 && (u / 2.3).powi(2) + ((v + 0.5) / 2.3).powi(2) < 1.0 {
                if u < -0.4 && v < -1.2 { (240, 255, 250) } else { scale(dome, 0.85 + 0.1 * -u) }
            } else {
                return None;
            };
            Some(if a.flash > 0.0 { mix(col, (255, 255, 255), 0.75) } else { col })
        });
    }

    fn draw_route(&self, c: &mut Canvas) {
        if self.path_step < self.path.len() {
            let flow = (self.time * 9.0) as usize;
            for (i, &(x, y)) in self.path[self.path_step..].iter().enumerate().skip(4) {
                if (i + 400 - flow % 4) % 4 == 0 {
                    c.put(x as f64, y as f64 * 2.0, (90, 170, 235), 0.6);
                }
            }
        }
        // Corner brackets around the target.
        if let Some(a) = self.target.and_then(|t| self.aliens.get(t)) {
            let r = if a.big { 11.0 } else { 7.0 } + 0.8 * (self.time * 5.0).sin();
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                for d in [0.0, 1.0, 2.0] {
                    let (x, y) = (a.x + sx * r, a.y * 2.0 + sy * r * 0.8);
                    c.put(x - sx * d, y, (255, 110, 90), 0.75);
                    c.put(x, y - sy * d, (255, 110, 90), 0.75);
                }
            }
        }
    }
}
