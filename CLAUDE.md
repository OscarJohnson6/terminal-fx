# Notes for an AI working on TerminalFX

Start here, then read only the files your task needs. `README.md` says what the project is; `terminal_wallpaper/README.md` explains the code layout and how to add a mode.

## State of the project (December 2026)

- The Rust version is 1.0.0 with 33 modes, all reviewed and approved by the owner. Do not restyle a mode without being asked.
- The Python version (`wallpaper/`) is kept working but is not being developed.
- `MODE_NOTES.md` holds what the owner decided about each mode. Update a mode's entry when you change it.
- The web page that shows this lives in a separate portfolio repository. It holds built copies of the WebAssembly files, a copy of the Python package and the download zip.

## How the owner likes to work

- Explain the plan before changing code, and wait for a yes. Small fixes they ask for directly can just be done.
- They commit, not you. Finish with the `git add` and `git commit` commands, one commit per finished piece of work.
- Say so when an idea will not work well, and suggest a better one. Keep things simple.
- Look at the result yourself before calling it done.

## Rules in the code

- **Every size works.** Modes must survive any window from 1x1 to 300x90 and being resized while running. Test narrow ones too: phones get about 35 to 50 columns.
- **`render` returns exactly `height` rows** and covers every cell.
- **Use `dt`** for movement, never a fixed step per frame.
- **Draw with `pixel.rs` and `sprite.rs`** instead of writing new helpers. For big windows, paint a small scene and call `Canvas::enlarged`.
- **Round a position once.** Rounding the camera and then the object again makes things jitter.
- **Ids never change.** The page and shortcuts use them. A renamed mode gets its old id added in `find_mode`.
- **Keep the tables alphabetical.** Tests check this.
- **Colours are real colours.** Themes are applied afterwards to the whole frame (`color.rs`), so a mode ignores the `ColorProvider` it is given.
- Source files use CRLF line endings. Do not run `sed -i` or a formatter over them; it changes every line.
- Comments are plain and short, and say why, not what.

## Check your work

From `terminal_wallpaper/`:

```powershell
cargo test --release
python ../tools/snapshot.py my_mode out.png --at 20 --size 145x40 --set some_setting=1
```

Look at the picture, at several times and sizes, with different settings. `snapshot.py` does not draw letters, so for the text modes (`matrix`, `rain`, `spirit_grove`) look at the real program or the page.

Aim for under 3 ms a frame at 145x40.

## Build the web files

`wasm-bindgen` on your PATH must be the same version as in `Cargo.lock`.

```powershell
cargo build --lib --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-name terminal_fx --out-dir <portfolio>/frontend/public/wasm target/wasm32-unknown-unknown/release/terminal_fx.wasm
```

The dev server picks the files up; the browser needs a hard refresh.

## Make a release

1. Set the version in `Cargo.toml` and `assets/terminalfx.rc`, then rebuild the `.res` as that file explains.
2. `cargo build --release`. `.cargo/config.toml` builds the C runtime in, so the program runs on any 64-bit Windows PC.
3. Put `terminal_wallpaper.exe` and a short README in a `RustWallpaper` folder and zip it as `RustWallpaper.zip` for the portfolio's `frontend/public/downloads`.
