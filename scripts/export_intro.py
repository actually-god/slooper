"""Rebuild the embedded paths from the original Manim sources (not needed at runtime).

    python scripts/export_intro.py /path/to/slooper-intro assets/intro-flight.bin

Run in a Manim environment. Uses the supplied script.py and geometry.py;
keep the scene setup in sync with SloopIntro.construct.

Blob layout (little-endian):
  magic b"SLIF" | u16 version=1 | u16 n_lines
  per line: u8 name_len | name bytes | u8 flags(bit0=bold)
            f32 width, head0, total, length, start, dur
            8xf32 final curve control points (x,y pairs, original orientation)
            u16 n_pts | n_pts x (f32 x, f32 y, f32 dense-arc-length s)

"""
import random
import struct
import sys
from pathlib import Path

import numpy as np

source, output = map(Path, sys.argv[1:])
sys.path.insert(0, str(source.resolve()))
import script
from geometry import BOLD, LINES

TOL = 0.003  # scene units (~0.4 px at 1080p)

tx = script.to_scene()
rng = random.Random(11)
finals = {n: tx(c) for n, c in LINES.items()}
where = script.spawns(finals)
flights = [script.Flight(n, finals[n], *where[n], rng) for n in LINES]
widths = [script.BOLD_W if n in BOLD else script.MESH_W for n in LINES]
first = min(f.start for f in flights)
for f in flights:
    f.start -= first  # something moves on frame one (script.py law)

assert len(flights) == len(LINES) == 38, (len(flights), len(LINES))


def douglas_peucker(pts, tol):
    """Boolean keep-mask; endpoints always kept."""
    keep = np.zeros(len(pts), dtype=bool)
    keep[0] = keep[-1] = True
    stack = [(0, len(pts) - 1)]
    while stack:
        i, j = stack.pop()
        if j <= i + 1:
            continue
        seg = pts[j] - pts[i]
        L = float(np.linalg.norm(seg))
        if L < 1e-12:
            d = np.linalg.norm(pts[i + 1:j] - pts[i], axis=1)
        else:
            u = seg / L
            d = np.abs((pts[i + 1:j] - pts[i]) @ np.array([-u[1], u[0]]))
        k = int(np.argmax(d))
        if d[k] > tol:
            keep[i + 1 + k] = True
            stack.append((i, i + 1 + k))
            stack.append((i + 1 + k, j))
    return keep


blob = [b"SLIF", struct.pack("<HH", 1, len(flights))]
total_pts = 0
for name, f, w in zip(LINES, flights, widths):
    pts, s = f.pts, f.s
    keep = douglas_peucker(pts, TOL)
    kp, ks = pts[keep], s[keep]
    total_pts += len(kp)
    nb = name.encode("ascii")
    blob.append(struct.pack("<B", len(nb)) + nb + struct.pack("<B", 1 if name in BOLD else 0))
    blob.append(struct.pack("<ffffff", w, f.head0, f.total, f.length, f.start, f.dur))
    blob.append(struct.pack("<8f", *[v for xy in finals[name] for v in xy]))
    blob.append(struct.pack("<H", len(kp)))
    blob.append(b"".join(struct.pack("<fff", float(x), float(y), float(sv))
                         for (x, y), sv in zip(kp, ks)))

output.write_bytes(b"".join(blob))
print(f"{len(flights)} lines, {total_pts} points, {output.stat().st_size} bytes")
