from .color import ColorProvider, STATIC_PALETTES, THEME_PATHS
from .ansi import (
    RESET, BRIGHT as BOLD, DIM,
    FG_BRIGHT_CYAN as FG_TITLE,
    FG_BRIGHT_YELLOW as FG_INDEX,
    FG_WHITE as FG_DESC,
    FG_BRIGHT_GREEN as FG_INPUT,
)
import random

# ----------------- Menu helpers -----------------
def ask_mode() -> str:
    # In alphabetical order; the numbers are counted from it.
    modes = [
        ("bounce",      "gravity balls"),
        ("bursts",      "random explosions"),
        ("fire",        "campfire / torch flames"),
        ("fireworks",   "vertical rockets"),
        ("fishtank",    "aquarium with fish + bubbles"),
        ("matrix",      "falling digits"),
        ("meteors",     "meteor shower + fragments"),
        ("nebula",      "swirling space clouds"),
        ("orbitals",    "moving orbiting particles"),
        ("orbs",        "colliding orbs"),
        ("pendulum",    "double-pendulum trace"),
        ("pulse",       "expanding rings"),
        ("sand",        "falling sand piles"),
        ("scroll",      "fake commands + logs"),
        ("stars",       "diagonal shooting stars"),
        ("village",     "tiny villages growing & fighting"),
        ("wave-full",   "full-screen wave"),
        ("wave-line",   "slithering line"),
        ("worm-field",  "flowing worm trails"),
    ]

    print()
    print(FG_TITLE + BOLD + "=== Select Animation Mode ===" + RESET)
    print(DIM + "Type a number, a mode name, or 'q' to quit.\n" + RESET)

    for idx, (name, desc) in enumerate(modes, start=1):
        print(f"  {FG_INDEX}{idx:>2}){RESET} {BOLD}{name:<11}{RESET} "
              f"{DIM}({desc}){RESET}")

    # Map all valid inputs to canonical mode names
    alias_map = {
        "scroll": "scroll", "s": "scroll",
        "wave-full": "wave_full", "wf": "wave_full",
        "wave-line": "wave_line", "wl": "wave_line", "line": "wave_line",
        "m": "matrix", "matrix": "matrix",
        "fw": "fireworks", "firework": "fireworks", "fireworks": "fireworks",
        "burst": "bursts", "b": "bursts",
        "star": "stars",
        "orb": "orbs",
        "bounce": "bounce", "ball": "bounce", "balls": "bounce",
        "pendulum": "pendulum", "pend": "pendulum",
        "pulse": "pulse", "rings": "pulse", "ring": "pulse",
        "worm": "worm", "worms": "worm", "worm-field": "worm",
        "orbitals": "orbitals", "orbit": "orbitals",
        "sand": "sand", "sandfall": "sand",
        "nebula": "nebula",
        "campfire": "fire", "flame": "fire",
        "villages": "village", "worldbox": "village",
        "meteors": "meteors", "meteor": "meteors", "meteor-shower": "meteors", "shower": "meteors",
        "fishtank": "fishtank", "fish-tank": "fishtank", "fish": "fishtank", "aquarium": "fishtank",
    }
    for idx, (name, _) in enumerate(modes, start=1):
        alias_map[str(idx)] = alias_map.setdefault(name, name.replace("-", "_"))

    while True:
        choice = input(FG_INPUT + "> " + RESET).strip().lower()

        if not choice:
            continue

        # Let user quit from the mode menu as well
        if choice in ("q", "quit", "exit"):
            return "q"

        mode = alias_map.get(choice)
        if mode is not None:
            return mode

        print("Please type 1–19, a mode name, or 'q' to quit.")


def ask_speed_factor() -> float:
    print("\nOptional: visual speed multiplier (blank = 1.0)")
    print("  0.5 = slower, 1 = normal, 2 = faster, etc.")
    print("  r   = random speed in a nice range")
    s = input("visual speed> ").strip().lower()
    if not s:
        return 1.0

    if s in ("r", "random"):
        f = random.uniform(0.7, 1.8)
        print(f"Random visual speed selected: {f:.2f}x")
        return f

    try:
        f = float(s)
    except ValueError:
        print("Invalid number, using 1.0.")
        return 1.0
    if f <= 0:
        print("Speed must be positive. Using 1.0 instead.")
        return 1.0
    if f > 10:
        print("That is extremely fast; clamping to 10x.")
        return 10.0
    return f


def ask_color_speed_factor() -> float:
    print("\nOptional: COLOR speed multiplier (blank = 1.0)")
    print("  0   = almost static colors")
    print("  0.5 = slower color changes")
    print("  1   = normal")
    print("  2   = faster, etc.")
    s = input("color speed> ").strip()
    if not s:
        return 1.0
    try:
        f = float(s)
    except ValueError:
        print("Invalid number, using 1.0.")
        return 1.0
    if f < 0:
        print("Color speed cannot be negative. Using 0 (static-ish).")
        return 0.0
    if f > 10:
        print("Very fast color cycling; clamping to 10x.")
        return 10.0
    return f


def ask_color_mode(color_speed_factor: float) -> ColorProvider:
    print("\nColor mode:")
    print("  1) static   (predefined solid palettes)")
    print("  2) rainbow  (moving rainbow)")
    print("  3) spectrum (themes: ocean, fire, forest, dusk, rainbow_slow)")
    while True:
        choice = input("color mode> ").strip().lower()
        if choice in ("1", "static"):
            return ask_static_palette(color_speed_factor)
        if choice in ("2", "rainbow"):
            return ColorProvider("rainbow", None, None, color_speed_factor)
        if choice in ("3", "spectrum"):
            return ask_spectrum(color_speed_factor)
        print("Please type 1/2/3 or static/rainbow/spectrum.")


def ask_static_palette(color_speed_factor: float) -> ColorProvider:
    print("\nStatic palettes:")
    for name in STATIC_PALETTES:
        print(f"  - {name}")
    while True:
        name = input("palette name> ").strip().lower()
        if name in STATIC_PALETTES:
            return ColorProvider("static", name, None, color_speed_factor)
        print("Unknown palette. Available:", ", ".join(STATIC_PALETTES.keys()))


def ask_spectrum(color_speed_factor: float) -> ColorProvider:
    print("\nSpectrum themes:")
    for name in THEME_PATHS:
        print(f"  - {name}")
    while True:
        name = input("spectrum name> ").strip().lower()
        if name in THEME_PATHS:
            return ColorProvider("spectrum", None, name, color_speed_factor)
        print("Unknown spectrum. Available:", ", ".join(THEME_PATHS.keys()))
