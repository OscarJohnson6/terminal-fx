// ===== src/settings.rs =====
//
// THE SETTINGS POP-UP
//
// Opens over the running mode, so every change shows straight away. The
// list is Speed and Theme, then whatever the mode's own `params()` offers,
// the same ones the web page shows. A new mode needs no code here.
//
// `Settings` also remembers what was changed, because a mode is built again
// when its speed changes.

use crossterm::event::KeyCode;
use terminal_fx::color::{ColorMode, ColorProvider};
use terminal_fx::mode_base::{Mode, Param, ParamKind};
use terminal_fx::mode_registry::ModeEntry;

pub const THEMES: [(ColorMode, &str); 5] = [
    (ColorMode::Natural, "No tint"),
    (ColorMode::Rainbow, "Rainbow"),
    (ColorMode::Ocean, "Ocean"),
    (ColorMode::Sunset, "Sunset"),
    (ColorMode::Matrix, "Matrix"),
];

const SPEEDS: [f64; 10] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0];

const BACK: &str = "\x1b[48;2;8;10;18m";
const PICKED: &str = "\x1b[48;2;40;60;100m";
const TEXT: &str = "\x1b[38;2;225;235;245m";
const FAINT: &str = "\x1b[38;2;130;140;158m";
const VALUE: &str = "\x1b[38;2;120;190;255m";

/// Widest the pop-up gets, borders included.
const WIDTH: usize = 52;

#[derive(PartialEq, Eq, Debug)]
pub enum Pressed {
    /// The pop-up used the key.
    Used,
    /// Enter: close it.
    Close,
    /// Esc: close it, or go back to the menu if the mode was just picked.
    Back,
    /// Not one of its keys.
    Ignored,
}

enum Row {
    Speed,
    Theme,
    Mode(Param),
}

pub struct Settings {
    pub entry: &'static ModeEntry,
    pub speed: f64,
    pub theme: ColorMode,
    /// The mode's own settings that were changed.
    changed: Vec<(&'static str, f64)>,
    picked: usize,
}

impl Settings {
    pub fn new(entry: &'static ModeEntry, speed: f64, theme: ColorMode) -> Self {
        Self { entry, speed, theme, changed: Vec::new(), picked: 0 }
    }

    /// The mode, set up the way it was left.
    pub fn build(&self) -> Box<dyn Mode> {
        // Modes draw in their own colours; the theme goes on the finished
        // frame.
        let mut mode = (self.entry.build)(self.speed, ColorProvider::natural(self.speed));
        for &(id, value) in &self.changed {
            mode.set_param(id, value);
        }
        mode
    }

    pub fn theme_name(&self) -> &'static str {
        THEMES.iter().find(|t| t.0 == self.theme).map_or("", |t| t.1)
    }

    pub fn next_theme(&mut self, step: i32) {
        let i = THEMES.iter().position(|t| t.0 == self.theme).unwrap_or(0) as i32;
        self.theme = THEMES[(i + step).rem_euclid(THEMES.len() as i32) as usize].0;
    }

    fn rows(&self, mode: &dyn Mode) -> Vec<Row> {
        let mut rows = vec![Row::Speed, Row::Theme];
        rows.extend(mode.params().into_iter().map(Row::Mode));
        rows
    }

    pub fn key(&mut self, key: KeyCode, mode: &mut Box<dyn Mode>) -> Pressed {
        let mut rows = self.rows(mode.as_ref());
        self.picked = self.picked.min(rows.len() - 1);
        match key {
            KeyCode::Up => self.picked = self.picked.checked_sub(1).unwrap_or(rows.len() - 1),
            KeyCode::Down => self.picked = (self.picked + 1) % rows.len(),
            KeyCode::Home => self.picked = 0,
            KeyCode::End => self.picked = rows.len() - 1,
            KeyCode::Left => self.change(rows.swap_remove(self.picked), -1, mode),
            KeyCode::Right | KeyCode::Char(' ') => self.change(rows.swap_remove(self.picked), 1, mode),
            KeyCode::Char('r' | 'R') => {
                *self = Self { picked: self.picked, ..Self::new(self.entry, 1.0, ColorMode::Natural) };
                *mode = self.build();
            }
            KeyCode::Enter | KeyCode::Char('s' | 'S') => return Pressed::Close,
            KeyCode::Esc => return Pressed::Back,
            _ => return Pressed::Ignored,
        }
        Pressed::Used
    }

    fn change(&mut self, row: Row, step: i32, mode: &mut Box<dyn Mode>) {
        match row {
            Row::Speed => {
                // The next one up or down, wherever the speed is now.
                let next = if step > 0 {
                    SPEEDS.iter().copied().find(|s| *s > self.speed + 1e-6)
                } else {
                    SPEEDS.iter().copied().rfind(|s| *s < self.speed - 1e-6)
                };
                if let Some(speed) = next {
                    self.speed = speed;
                    *mode = self.build();
                }
            }
            Row::Theme => self.next_theme(step),
            Row::Mode(p) => {
                let value = moved(&p, step);
                if value == p.value {
                    return;
                }
                mode.set_param(p.id, value);
                match self.changed.iter_mut().find(|c| c.0 == p.id) {
                    Some(c) => c.1 = value,
                    None => self.changed.push((p.id, value)),
                }
            }
        }
    }

    /// The pop-up as terminal text, placed in the middle of a window of
    /// `cols` x `rows`. `starting` is when the mode was just picked.
    pub fn draw(&self, mode: &dyn Mode, cols: usize, rows: usize, starting: bool) -> String {
        if cols < 24 || rows < 7 {
            return String::new();
        }
        let wide = WIDTH.min(cols - 2);
        let inner = wide - 2;
        let list = self.rows(mode);
        let picked = self.picked.min(list.len() - 1);

        // Every line of the list, headings included.
        let mut lines: Vec<(String, bool)> = Vec::new();
        let mut group = "";
        let mut at = 0;
        for (i, row) in list.iter().enumerate() {
            if let Row::Mode(p) = row {
                if p.group != group {
                    group = p.group;
                    if !group.is_empty() {
                        lines.push((format!("{FAINT}{}", fit(&format!(" {group}"), inner)), false));
                    }
                }
            }
            if i == picked {
                at = lines.len();
            }
            let (label, value) = match row {
                Row::Speed => ("Speed", format!("{}x", trim(self.speed, 2))),
                Row::Theme => ("Theme", self.theme_name().to_string()),
                Row::Mode(p) => (p.label, value_text(p, inner)),
            };
            let value = if i == picked { format!("‹ {value} ›") } else { format!("  {value}  ") };
            let room = inner.saturating_sub(value.chars().count() + 1);
            let value = fit(&value, inner - room - 1);
            lines.push((format!("{TEXT} {}{VALUE}{value}", fit(label, room)), i == picked));
        }

        // Scroll to keep the picked one in view.
        let shown = lines.len().min(rows - 6);
        let top = at.saturating_sub(shown / 2).min(lines.len() - shown);
        let more = |yes: bool, arrow: &str| if yes { format!(" {arrow} more ") } else { String::new() };

        let mut out = String::with_capacity(4096);
        let left = (cols - wide) / 2 + 1;
        let mut y = (rows - shown - 4) / 2 + 1;
        let mut put = |line: String| {
            out.push_str(&format!("\x1b[{y};{left}H{BACK}{TEXT}{line}"));
            y += 1;
        };
        let edge = |a: char, title: &str, more: &str, b: char| {
            let title: String = title.chars().take(inner.saturating_sub(more.chars().count())).collect();
            let dash = inner - title.chars().count() - more.chars().count();
            format!("{a}{title}{}{more}{b}", "─".repeat(dash))
        };
        put(edge('┌', &format!(" {} ", self.entry.name), &more(top > 0, "↑"), '┐'));
        for (line, on) in &lines[top..top + shown] {
            put(format!("│{}{line}{BACK}{TEXT}│", if *on { PICKED } else { "" }));
        }
        put(edge('├', "", &more(top + shown < lines.len(), "↓"), '┤'));
        let keys = if starting { " ←→ change  R reset  Enter start  Esc back" } else { " ←→ change  R reset  Enter close  M menu" };
        put(format!("│{FAINT}{}{TEXT}│", fit(keys, inner)));
        put(edge('└', "", "", '┘'));
        out.push_str("\x1b[0m");
        out
    }
}

/// A setting's value one step on.
fn moved(p: &Param, step: i32) -> f64 {
    match &p.kind {
        ParamKind::Toggle => 1.0 - p.value.round(),
        ParamKind::Choice { options } => (p.value.round() as i32 + step).rem_euclid(options.len() as i32) as f64,
        ParamKind::Slider { min, max, step: size } => {
            // Counted from the bottom, so it cannot drift off the steps.
            let n = ((p.value - min) / size).round() + step as f64;
            (min + n * size).clamp(*min, *max)
        }
    }
}

fn value_text(p: &Param, inner: usize) -> String {
    match &p.kind {
        ParamKind::Toggle => if p.value > 0.5 { "On" } else { "Off" }.to_string(),
        ParamKind::Choice { options } => options.get(p.value.round() as usize).copied().unwrap_or("").to_string(),
        ParamKind::Slider { min, max, step } => {
            let places = if step.fract() == 0.0 { 0 } else if (step * 10.0).fract() == 0.0 { 1 } else { 2 };
            let number = format!("{:>5}", format!("{:.places$}", p.value));
            if inner < 40 {
                return number;
            }
            let on = ((p.value - min) / (max - min) * 10.0).round().clamp(0.0, 10.0) as usize;
            format!("{}{}{number}", "━".repeat(on), "┄".repeat(10 - on))
        }
    }
}

/// A number without zeros at the end.
fn trim(value: f64, places: usize) -> String {
    let s = format!("{value:.places$}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Cut or padded to exactly `wide` characters.
fn fit(s: &str, wide: usize) -> String {
    let cut: String = s.chars().take(wide).collect();
    format!("{cut:<wide$}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use terminal_fx::mode_registry::{find_mode, MODES};

    /// The visible text of each line the pop-up draws, with its position.
    fn seen(text: &str) -> Vec<(usize, usize, String)> {
        let mut out: Vec<(usize, usize, String)> = Vec::new();
        for part in text.split('\x1b').skip(1) {
            let end = part.find(|c: char| c.is_ascii_alphabetic()).unwrap();
            if part[end..].starts_with('H') {
                let (y, x) = part[1..end].split_once(';').unwrap();
                out.push((y.parse().unwrap(), x.parse().unwrap(), String::new()));
            }
            if let Some(line) = out.last_mut() {
                line.2.push_str(&part[end + 1..]);
            }
        }
        out
    }

    #[test]
    fn fits_every_window_and_shows_the_picked_row() {
        for entry in MODES {
            for (cols, rows) in [(145, 40), (80, 24), (50, 12), (24, 7), (30, 60), (10, 3)] {
                let mut s = Settings::new(entry, 1.0, ColorMode::Natural);
                let mut mode = s.build();
                for _ in 0..s.rows(mode.as_ref()).len() {
                    let text = s.draw(mode.as_ref(), cols, rows, true);
                    let lines = seen(&text);
                    let wide = lines.first().map_or(0, |l| l.2.chars().count());
                    for (y, x, line) in &lines {
                        assert_eq!(line.chars().count(), wide, "{} {cols}x{rows}: {line}", entry.id);
                        assert!(*y >= 1 && *y <= rows && x + wide - 1 <= cols, "{} {cols}x{rows}", entry.id);
                    }
                    assert!(lines.is_empty() || text.contains(PICKED), "{} {cols}x{rows}", entry.id);
                    s.key(KeyCode::Down, &mut mode);
                }
            }
        }
    }

    #[test]
    fn every_setting_of_every_mode_can_be_changed() {
        for entry in MODES {
            let mut s = Settings::new(entry, 1.0, ColorMode::Natural);
            let mut mode = s.build();
            mode.update(0.02, 60, 20, 0.0);
            for i in 0..s.rows(mode.as_ref()).len() {
                s.picked = i;
                for key in [KeyCode::Right, KeyCode::Left, KeyCode::Left] {
                    let before = mode.params();
                    assert_eq!(s.key(key, &mut mode), Pressed::Used);
                    if let Some(b) = i.checked_sub(2).and_then(|i| before.get(i)) {
                        let want = moved(b, if key == KeyCode::Right { 1 } else { -1 });
                        let now = mode.params().into_iter().find(|p| p.id == b.id).expect(b.id).value;
                        assert!((now - want).abs() < 1e-6, "{} {}: wanted {want}, got {now}", entry.id, b.id);
                    }
                    mode.update(0.02, 60, 20, 0.1);
                    assert!(!mode.render(60, 20, 0.1).is_empty());
                }
            }
            // A mode built again keeps them, and reset brings them back.
            let values = |m: &dyn Mode| m.params().iter().map(|p| p.value).collect::<Vec<_>>();
            assert_eq!(values(mode.as_ref()), values(s.build().as_ref()), "{}", entry.id);
            s.key(KeyCode::Char('r'), &mut mode);
            assert_eq!(values(mode.as_ref()), values(Settings::new(entry, 1.0, ColorMode::Natural).build().as_ref()), "{}", entry.id);
        }
    }

    #[test]
    fn speed_moves_along_its_steps() {
        let mut s = Settings::new(find_mode("warp").unwrap(), 1.1, ColorMode::Natural);
        let mut mode = s.build();
        s.key(KeyCode::Right, &mut mode);
        assert_eq!(s.speed, 1.25);
        for _ in 0..20 {
            s.key(KeyCode::Left, &mut mode);
        }
        assert_eq!(s.speed, 0.25);
    }
}
