# TerminalFX in Python

The first version of TerminalFX: 19 animations drawn with letters. The [Rust version](../terminal_wallpaper) is newer and more detailed.

Needs Python 3.10 or newer and nothing else.

## Run it

From the folder above this one:

```powershell
python -m wallpaper
```

Or double-click `wallpaper.bat`. Pick a mode by number or name, then a speed and colours. Ctrl+C stops it.

## Modes

| Mode | What you see |
|---|---|
| `bounce` | gravity balls |
| `bursts` | random explosions |
| `fire` | campfire / torch flames |
| `fireworks` | vertical rockets |
| `fishtank` | aquarium with fish + bubbles |
| `matrix` | falling digits |
| `meteors` | meteor shower + fragments |
| `nebula` | swirling space clouds |
| `orbitals` | moving orbiting particles |
| `orbs` | colliding orbs |
| `pendulum` | double-pendulum trace |
| `pulse` | expanding rings |
| `sand` | falling sand piles |
| `scroll` | fake commands + logs |
| `stars` | diagonal shooting stars |
| `village` | tiny villages growing & fighting |
| `wave-full` | full-screen wave |
| `wave-line` | slithering line |
| `worm-field` | flowing worm trails |

## Add a mode

1. Write a class in `modes/` that extends `ModeBase` from `base_mode.py`.
2. Export it in `modes/__init__.py`.
3. Add it to `main.py`, and to the list in `menu.py`, in alphabetical order. The numbers are counted for you.
