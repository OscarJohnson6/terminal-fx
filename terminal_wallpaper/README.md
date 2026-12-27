# TerminalFX in Rust

33 animated scenes for the terminal. The [main README](../README.md) lists them all.

## Run it

```powershell
cargo run --release
cargo run --release -- --mode clock_tower --theme ocean
```

Always use `--release`; the debug build is too slow to look smooth.

| Option | What it does |
|---|---|
| `--mode <id>` | Start a mode straight away |
| `--theme <name>` | `none`, `rainbow`, `ocean`, `sunset` or `matrix` |
| `--speed <value>` | `slow`, `normal`, `fast`, `ludicrous` or a number |
| `--fps <number>` | Change the frame rate |
| `--list` | List every mode |
| `--version` | Show the version |

The finished program is `target/release/terminal_wallpaper.exe`. It needs nothing else installed, so you can copy it to another Windows PC on its own.

## How it works

Every frame, a mode moves its world on (`update`) and draws it as one string (`render`). The character `▀` has a text colour and a background colour, so each cell shows two pixels. `main.rs` writes that string in one go, which is what stops it flickering. The web version reads the same string and draws it on a canvas.

```
src/
├── main.rs           The terminal program: options, keys, the frame loop
├── menu.rs           The list of modes
├── settings.rs       The settings pop-up
├── lib.rs            The web version (WebAssembly)
├── mode_base.rs      The `Mode` trait and its settings (`Param`)
├── mode_registry.rs  The table of modes
├── pixel.rs          Canvas, colours, noise, day and night, sky, sea, clouds
├── sprite.rs         Small pictures made of letters, and the `Look` trait
├── fire.rs leaf.rs town.rs clock.rs    Parts shared by a few modes
├── color.rs          Colour themes
├── term_grid.rs upscale.rs canvas.rs   Web only: text back into pixels
└── modes/            One file per mode
```

## Add a mode

1. Write `src/modes/my_mode.rs`:

   ```rust
   use crate::color::ColorProvider;
   use crate::mode_base::Mode;
   use crate::pixel::Canvas;

   pub struct MyMode { speed: f64, x: f64 }

   impl MyMode {
       pub fn new(speed: f64, _color: ColorProvider) -> Self {
           Self { speed, x: 0.0 }
       }
   }

   impl Mode for MyMode {
       fn update(&mut self, dt: f64, width: u16, _height: u16, _t_abs: f64) {
           self.x = (self.x + 20.0 * dt * self.speed) % width.max(1) as f64;
       }

       fn render(&self, width: u16, height: u16, _t_abs: f64) -> String {
           let (w, h) = (width as usize, height as usize * 2);
           let mut c = Canvas { w, h, pix: vec![(12, 14, 30); w * h] };
           c.disk(self.x, h as f64 / 2.0, 5.0, (255, 180, 80), 1.0);
           c.to_half_blocks()
       }
   }
   ```

2. Add `pub mod my_mode;` to `src/modes/mod.rs`.
3. Add one line to the table in `src/mode_registry.rs`, in alphabetical order:

   ```rust
   my_mode::MyMode => "my_mode", "My Mode", 60, pixels, "What you see";
   ```

For settings, add `params()` and `set_param()`. The pop-up and the web page both read them, so there is no menu code to write.

## Check it

```powershell
cargo test --release
python ../tools/snapshot.py my_mode my_mode.png --at 20
```

The second one saves a picture of the mode after 20 seconds.
