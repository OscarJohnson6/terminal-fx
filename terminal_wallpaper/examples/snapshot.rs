// Runs a mode for a while without a terminal and saves one frame as a .ppm
// picture. `tools/snapshot.py` calls this and turns the result into a PNG:
//
//   python tools/snapshot.py clock_tower docs/screenshots/clock.png --at 20
//
// Only half-block pixels are drawn. In the modes that write letters, each
// letter shows as an empty cell.

use terminal_fx::color::ColorProvider;
use terminal_fx::mode_registry::find_mode;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [id, cols, rows, secs, out, sets @ ..] = args.as_slice() else {
        eprintln!("snapshot <mode> <columns> <rows> <seconds> <file.ppm> [setting=value ...]");
        std::process::exit(2);
    };
    let entry = find_mode(id).unwrap_or_else(|| panic!("no mode called {id}"));
    let (w, h): (u16, u16) = (cols.parse().unwrap(), rows.parse().unwrap());
    let mut mode = (entry.build)(1.0, ColorProvider::natural(1.0));
    for set in sets {
        let (name, value) = set.split_once('=').expect("settings look like name=number");
        assert!(mode.params().iter().any(|p| p.id == name), "{id} has no setting called {name}");
        mode.set_param(name, value.parse().unwrap());
    }
    let mut t = 0.0;
    while t < secs.parse().unwrap() {
        mode.update(0.02, w, h, t);
        t += 0.02;
    }

    // Read the frame like a terminal would: colours, then characters.
    let frame = mode.render(w, h, t);
    let mut pixels = vec![[0u8; 3]; w as usize * h as usize * 2];
    for (row, line) in frame.split('\n').enumerate() {
        let (mut fg, mut bg, mut x) = ([0u8; 3], [0u8; 3], 0);
        let mut chars = line.chars();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                let code: String = chars.by_ref().skip(1).take_while(|c| *c != 'm').collect();
                let n: Vec<u8> = code.split(';').filter_map(|v| v.parse().ok()).collect();
                match n.as_slice() {
                    [38, 2, r, g, b] => fg = [*r, *g, *b],
                    [48, 2, r, g, b] => bg = [*r, *g, *b],
                    [0] => (fg, bg) = ([0; 3], [0; 3]),
                    _ => {}
                }
            } else {
                if x < w as usize && row < h as usize {
                    pixels[row * 2 * w as usize + x] = if ch == '\u{2580}' { fg } else { bg };
                    pixels[(row * 2 + 1) * w as usize + x] = bg;
                }
                x += 1;
            }
        }
    }
    let mut file = format!("P6\n{} {}\n255\n", w, h as usize * 2).into_bytes();
    file.extend(pixels.iter().flatten());
    std::fs::write(out, file).unwrap();
}
