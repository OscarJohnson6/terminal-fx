"""Save a picture of a Rust mode, without opening a terminal.

    python tools/snapshot.py clock_tower docs/screenshots/clock.png --at 20
    python tools/snapshot.py rebirth city.png --at 60 --set tod=3 pace=4

Setting names are the ids in each mode's params(). Choices are numbers,
counted from 0. Needs Rust and Python, nothing else.
"""
import argparse
import os
import struct
import subprocess
import tempfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def write_png(path, w, h, rows):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
    body = zlib.compress(b"".join(b"\0" + r for r in rows), 9)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", body) + chunk(b"IEND", b""))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode")
    p.add_argument("png")
    p.add_argument("--at", default="10", help="seconds into the animation")
    p.add_argument("--size", default="160x45", help="terminal columns x rows")
    p.add_argument("--zoom", type=int, default=5)
    p.add_argument("--set", nargs="*", default=[], metavar="ID=NUMBER")
    a = p.parse_args()
    cols, rows = a.size.split("x")

    with tempfile.TemporaryDirectory() as tmp:
        ppm = os.path.join(tmp, "frame.ppm")
        run = ["cargo", "run", "--release", "--quiet", "--example", "snapshot", "--"]
        subprocess.run(run + [a.mode, cols, rows, a.at, ppm] + a.set, cwd=os.path.join(ROOT, "terminal_wallpaper"), check=True)
        with open(ppm, "rb") as f:
            data = f.read()
    _, size, _, px = data.split(b"\n", 3)
    w, h = map(int, size.split())
    out = []
    for y in range(h):
        row = b"".join(px[i : i + 3] * a.zoom for i in range(y * w * 3, (y + 1) * w * 3, 3))
        out += [row] * a.zoom
    write_png(a.png, w * a.zoom, h * a.zoom, out)
    print("saved", a.png)


if __name__ == "__main__":
    main()
