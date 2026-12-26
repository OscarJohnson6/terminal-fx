from ..base_mode import ModeBase
from ..color import ColorProvider
from ..ansi import RESET
from typing import Dict, List, Optional, Tuple
import math
import random

# Fish face right; `mirror` turns them around. Spaces inside a fish are
# solid, spaces around it are see-through.
SMALL = [["><>"], ["><'>"], [">=>"]]
MEDIUM = [["><(((*>"], [">=(((o>"], ["><)))'>"], [">-==[o>"]]
LARGE = [
    ["   ___  ", "\\\\/  o\\ ", "//\\____>"],
    ["   ,/|_   ", ">\\/   o`\\ ", ">/\\__\\_<' "],
    ["     __/\\__    ", "|\\.-\"      `-. ", "|/`-.__\\\\__.o_>"],
]
JELLY = [[" .--. ", "(    )", " )|)( ", " (|() "], [" .--. ", "(____)", " (|() ", " )|)( "]]
CASTLE = ["  |>    ", " _|_ _n_", " |o|_| |", " |  _  |", "_|_|#|_|"]
CHEST_SHUT = [" _____ ", "|__o__|", "|_____|"]
CHEST_OPEN = [" ____/ ", "|$*$*$|", "|_____|"]

MIRROR = str.maketrans("<>()[]{}/\\`'", "><)(][}{\\/'`")

SAND = "\033[38;5;179m"
SAND_DARK = "\033[38;5;137m"
WATER = "\033[38;5;31m"
FOAM = "\033[38;5;117m"
RAY = "\033[38;5;24m"
BUBBLE = "\033[38;5;153m"
WEED = ["\033[38;5;28m", "\033[38;5;34m", "\033[38;5;71m"]
STONE = "\033[38;5;245m"
WOOD = "\033[38;5;130m"
GOLD = "\033[38;5;220m"
CRAB = "\033[38;5;203m"
FLAKE = "\033[38;5;215m"


def mirror(sprite: List[str]) -> List[str]:
    width = max(len(row) for row in sprite)
    return [row.ljust(width)[::-1].translate(MIRROR) for row in sprite]


class FishTankMode(ModeBase):
    """
    An aquarium: fish of three sizes, a school of little ones, a jellyfish,
    swaying seaweed, bubbles, a crab, and a treasure chest that opens now
    and then. Every so often flakes of food fall and the fish go for them.
    """

    def __init__(self, speed_factor: float, color_provider: ColorProvider):
        self.speed_factor = speed_factor
        self.color_provider = color_provider
        self.last_dims: Optional[Tuple[int, int]] = None
        self.time = 0.0

        self.fish: List[Dict] = []
        self.weeds: List[Dict] = []
        self.bubbles: List[Dict] = []
        self.flakes: List[Dict] = []
        self.jelly: Dict = {}
        self.crab: Dict = {}
        self.chest_x = 0
        self.castle_x: Optional[int] = None
        self.next_food = 12.0

    # ----------------- Setup -----------------
    def _add_fish(self, sprite: List[str], x: float, y: float, speed: float, school: Optional[int] = None):
        self.fish.append({
            "right": sprite,
            "left": mirror(sprite),
            "w": max(len(row) for row in sprite),
            "h": len(sprite),
            "x": x,
            "y": y,
            "vx": random.choice((-1, 1)) * speed,
            "vy": 0.0,
            "face": 1,
            "speed": speed,
            "home": y,
            "phase": random.uniform(0, math.tau),
            "seed": random.randint(0, 400),
            "dart": random.uniform(4, 15),
            "school": school,
        })

    def _setup(self, width: int, height: int):
        self.fish.clear()
        self.weeds.clear()
        self.bubbles.clear()
        self.flakes.clear()

        floor = height - 2
        top, low = 3, max(4, floor - 2)
        room = width * height

        for _ in range(max(2, min(9, room // 550))):
            self._add_fish(random.choice(MEDIUM), random.uniform(0, width), random.uniform(top, low), random.uniform(4, 8))
        for _ in range(max(1, min(4, room // 1500)) if height >= 14 else 0):
            self._add_fish(random.choice(LARGE), random.uniform(0, width), random.uniform(top, max(top, low - 3)), random.uniform(2, 4))

        # A school: everyone keeps near the first fish.
        sprite, seed = random.choice(SMALL), random.randint(0, 400)
        lead = len(self.fish)
        x, y = random.uniform(0, width), random.uniform(top, low)
        for i in range(max(3, min(9, width // 12))):
            self._add_fish(sprite, x + random.uniform(-6, 6), y + random.uniform(-2, 2), 9.0, None if i == 0 else lead)
            self.fish[-1]["seed"] = seed + i % 3
            self.fish[-1]["spot"] = (random.uniform(-9, 9), random.uniform(-2.5, 2.5))

        self.castle_x = random.randint(2, width // 4) if width >= 50 and height >= 16 else None
        self.chest_x = random.randint(width // 2, max(width // 2, width - 12))
        x = random.randint(1, 5)
        while x < width - 1:
            tall = random.randint(3, max(3, height // 3))
            self.weeds.append({"x": x, "tall": tall, "phase": random.uniform(0, math.tau), "col": random.choice(WEED)})
            x += random.randint(3, 9)

        self.jelly = {"x": random.uniform(4, max(5, width - 10)), "y": height * 0.4, "vx": 1.2}
        self.crab = {"x": width * 0.3, "vx": 3.0, "wait": 0.0}

    # ----------------- Update -----------------
    def update(self, dt: float, width: int, height: int, t_abs: float):
        if width < 5 or height < 5:
            return
        if (width, height) != self.last_dims:
            self.last_dims = (width, height)
            self._setup(width, height)

        dt = min(dt, 0.1) * self.speed_factor
        self.time += dt
        floor = height - 2

        # Food: a pinch of flakes from the top.
        self.next_food -= dt
        if self.next_food <= 0:
            self.next_food = random.uniform(25, 45)
            x = random.uniform(width * 0.2, width * 0.8)
            for _ in range(random.randint(6, 12)):
                self.flakes.append({"x": x + random.uniform(-5, 5), "y": random.uniform(0.5, 2.5), "phase": random.uniform(0, math.tau)})
        for f in self.flakes:
            f["y"] += 1.3 * dt
            f["x"] += math.sin(self.time * 1.5 + f["phase"]) * 1.2 * dt
        self.flakes = [f for f in self.flakes if f["y"] < floor]

        for fish in self.fish:
            self._swim(fish, dt, width, height)

        self._bubble_up(dt, width, floor)

        # The jellyfish pushes itself up, then sinks slowly.
        j = self.jelly
        push = math.sin(self.time * 1.1)
        j["y"] += (-1.6 * push if push > 0 else 0.75) * dt
        j["y"] = max(2.0, min(floor - 7.0, j["y"])) if floor > 9 else 2.0
        j["x"] += j["vx"] * dt
        if j["x"] < 1 or j["x"] > width - 8:
            j["vx"] = abs(j["vx"]) if j["x"] < 1 else -abs(j["vx"])

        c = self.crab
        if c["wait"] > 0:
            c["wait"] -= dt
        else:
            c["x"] += c["vx"] * dt
            if c["x"] < 1 or c["x"] > width - 8:
                c["vx"] = abs(c["vx"]) if c["x"] < 1 else -abs(c["vx"])
            elif random.random() < 0.25 * dt:
                c["wait"] = random.uniform(1, 4)
                c["vx"] *= random.choice((-1, 1))

    def _swim(self, fish: Dict, dt: float, width: int, height: int):
        speed = fish["speed"]
        mouth = fish["x"] + (fish["w"] if fish["face"] > 0 else 0)
        middle = fish["y"] + fish["h"] / 2

        food = min(self.flakes, key=lambda f: abs(f["x"] - mouth) + 2 * abs(f["y"] - middle), default=None)
        if food is not None and abs(food["x"] - mouth) < width * 0.35:
            dx, dy = food["x"] - mouth, food["y"] - middle
            dist = max(0.1, math.hypot(dx, dy * 2))
            want_x, want_y = dx / dist * speed * 1.8, dy / dist * speed
            if abs(dx) < 1.5 and abs(dy) < 1.2:
                self.flakes.remove(food)
        elif fish["school"] is not None:
            lead = self.fish[fish["school"]]
            gap = lead["x"] + fish["spot"][0] - fish["x"]
            want_x = lead["vx"] + max(-6.0, min(6.0, gap))
            want_y = (lead["y"] + fish["spot"][1] - fish["y"]) * 1.5
        else:
            want_x = math.copysign(speed, fish["vx"])
            # Now and then a quick dart.
            fish["dart"] -= dt
            if fish["dart"] < 0:
                want_x *= 2.6
                if fish["dart"] < -0.8:
                    fish["dart"] = random.uniform(6, 18)
                    fish["home"] = random.uniform(3, max(3, height - 3 - fish["h"]))
            want_y = (fish["home"] - fish["y"]) * 0.4 + 0.7 * math.sin(self.time * 0.9 + fish["phase"])

        # Turn around before the glass.
        if fish["x"] < 1:
            want_x = abs(want_x) + 1
        elif fish["x"] + fish["w"] > width - 1:
            want_x = -abs(want_x) - 1

        ease = min(1.0, 2.5 * dt)
        fish["vx"] += (want_x - fish["vx"]) * ease
        fish["vy"] += (want_y - fish["vy"]) * ease
        fish["x"] += fish["vx"] * dt
        fish["y"] = max(2.0, min(height - 2.0 - fish["h"], fish["y"] + fish["vy"] * dt))
        # Only flip once it is really moving that way, so it never jitters.
        if abs(fish["vx"]) > 0.6:
            fish["face"] = 1 if fish["vx"] > 0 else -1

        if random.random() < 0.06 * dt * fish["h"]:
            self.bubbles.append({"x": mouth, "y": fish["y"], "phase": random.uniform(0, math.tau)})

    def _chest_open(self) -> bool:
        return self.time % 14.0 > 10.5

    def _bubble_up(self, dt: float, width: int, floor: int):
        if self._chest_open() and random.random() < 7 * dt:
            self.bubbles.append({"x": self.chest_x + random.uniform(1, 6), "y": floor - 3.0, "phase": random.uniform(0, math.tau)})
        # A steady string of bubbles from the pump in the corner.
        if self.time % 3.0 < 1.6 and random.random() < 5 * dt:
            self.bubbles.append({"x": width - 3, "y": floor - 1.0, "phase": random.uniform(0, math.tau)})
        for b in self.bubbles:
            b["y"] -= (3.0 + 0.25 * (floor - b["y"])) * dt
            b["x"] += math.sin(self.time * 3 + b["phase"]) * 1.5 * dt
        self.bubbles = [b for b in self.bubbles if b["y"] > 1][-90:]

    # ----------------- Render -----------------
    def render(self, width: int, height: int, t_abs: float) -> str:
        chars = [[" "] * width for _ in range(height)]
        cols = [[""] * width for _ in range(height)]
        if self.last_dims != (width, height):
            return "\n".join("".join(row) for row in chars)
        t = self.time
        floor = height - 2

        def put(x: int, y: int, ch: str, col: str):
            if 0 <= x < width and 0 <= y < height:
                chars[y][x] = ch
                cols[y][x] = col

        def stamp(sprite: List[str], x: int, y: int, col: str):
            for dy, row in enumerate(sprite):
                left = len(row) - len(row.lstrip())
                for dx in range(left, len(row.rstrip())):
                    put(x + dx, y + dy, row[dx], col)

        # Slanting light from the surface.
        for y in range(1, floor):
            for i in range(width // 14 + 1):
                sway = 3 * math.sin(t * 0.25 + i * 1.7)
                if y < floor * (0.45 + 0.35 * math.sin(i * 2.3 + t * 0.2)):
                    put(int(i * 14 + sway + y * 0.6), y, "'" if y % 2 else ".", RAY)

        for x in range(width):
            swell = math.sin(x * 0.35 + t * 1.6) + 0.6 * math.sin(x * 0.13 - t)
            put(x, 0, "~" if swell > 0 else "-", FOAM if swell > 0.7 else WATER)
            # Sand, a little uneven, with pebbles that stay put.
            dune = math.sin(x * 0.21) + math.sin(x * 0.083 + 1) > 1.0
            put(x, height - 2, "_" if dune else ".", SAND)
            speck = (x * 7919) % 23
            put(x, height - 1, "o" if speck == 3 else ":" if speck % 3 else ".", SAND_DARK if speck % 2 else SAND)

        if self.castle_x is not None:
            stamp(CASTLE, self.castle_x, floor - len(CASTLE) + 1, STONE)
        is_open = self._chest_open()
        stamp(CHEST_OPEN if is_open else CHEST_SHUT, self.chest_x, floor - 2, WOOD)
        if is_open:
            for dx in range(1, 6):
                put(self.chest_x + dx, floor - 1, "$" if (dx + int(t * 4)) % 2 else "*", GOLD)

        for weed in self.weeds:
            for i in range(weed["tall"]):
                sway = 1.6 * (i / weed["tall"]) * math.sin(t * 1.2 + weed["phase"] + i * 0.45)
                put(weed["x"] + round(sway), floor - i, ")" if (i + int(sway > 0)) % 2 else "(", weed["col"])

        pulse = 0 if math.sin(t * 1.1) > 0 else 1
        stamp(JELLY[pulse], int(self.jelly["x"]), int(self.jelly["y"]), "\033[38;5;183m")

        # Big fish first, so small ones pass in front.
        for fish in sorted(self.fish, key=lambda f: -f["w"]):
            sprite = fish["right"] if fish["face"] > 0 else fish["left"]
            stamp(sprite, round(fish["x"]), round(fish["y"]), self.color_provider.get(t_abs, fish["seed"]))

        for f in self.flakes:
            put(round(f["x"]), round(f["y"]), "*", FLAKE)
        for b in self.bubbles:
            put(round(b["x"]), round(b["y"]), "O" if b["y"] < height * 0.35 else "o" if b["y"] < height * 0.7 else ".", BUBBLE)

        snap = self.crab["wait"] > 0 and int(t * 4) % 2
        stamp(["\\/)oo(\\/"] if snap else ["\\/_oo_\\/"], int(self.crab["x"]), floor, CRAB)

        # Only write a colour code where the colour changes.
        lines = []
        for row, codes in zip(chars, cols):
            out, last = [], ""
            for ch, code in zip(row, codes):
                if ch != " " and code != last:
                    out.append(code)
                    last = code
                out.append(ch)
            out.append(RESET)
            lines.append("".join(out))
        return "\n".join(lines)
