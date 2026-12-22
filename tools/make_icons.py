#!/usr/bin/env python3
"""Generates the .ico files in assets/ (Python standard library only).

Run from the repository root:  python tools/make_icons.py

The glyph is two overlapping speech bubbles ("one language -> another"), drawn with signed
distance functions and 4x4 supersampling so it stays crisp at 16 px. Every size is stored PNG-compressed
(supported by Windows Vista and later), which keeps the exe small. The .ico files are what
build.rs embeds; this script only needs to run again if you change the design.
"""

import math
import os
import struct
import zlib

SS = 4  # supersampling per axis


def rounded_rect(px, py, x0, y0, x1, y1, r):
    """Signed distance to a rounded rectangle (negative inside)."""
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    hx, hy = (x1 - x0) / 2 - r, (y1 - y0) / 2 - r
    qx, qy = abs(px - cx) - hx, abs(py - cy) - hy
    outside = math.hypot(max(qx, 0), max(qy, 0))
    return outside + min(max(qx, qy), 0) - r


def segment(px, py, ax, ay, bx, by, w):
    """Signed distance to a line segment with round caps of half-width w."""
    dx, dy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - ax - t * dx, py - ay - t * dy) - w


def triangle(px, py, a, b, c):
    """Signed distance-ish for a triangle (negative inside); good enough for a tiny tail."""
    def edge(p0, p1):
        ex, ey = p1[0] - p0[0], p1[1] - p0[1]
        ln = math.hypot(ex, ey)
        return ((px - p0[0]) * ey - (py - p0[1]) * ex) / ln
    d = [edge(a, b), edge(b, c), edge(c, a)]
    # Orientation-independent: inside when all edges agree in sign.
    if all(v <= 0 for v in d):
        return max(d)
    if all(v >= 0 for v in d):
        return max(-v for v in d)
    return max(abs(v) for v in d)


def glyph(px, py, size):
    """Coverage (0..1 inside) of the glyph at unit coordinates (px, py) for a given pixel size."""
    # Stroke widths grow a little at small sizes so the 16 px icon is not too thin.
    stroke = max(0.075, 1.25 / size)
    gap = max(0.06, 1.0 / size)

    # Back bubble: outlined, top-left, with a tail pointing down-left.
    back = rounded_rect(px, py, 0.04, 0.06, 0.64, 0.56, 0.12)
    back_tail = triangle(px, py, (0.14, 0.50), (0.30, 0.50), (0.10, 0.70))
    back_shape = min(back, back_tail)
    back_ring = abs(back_shape + stroke / 2) - stroke / 2

    # Front bubble: filled, bottom-right, with a tail pointing down-right.
    front = rounded_rect(px, py, 0.34, 0.36, 0.96, 0.88, 0.12)
    front_tail = triangle(px, py, (0.70, 0.84), (0.86, 0.84), (0.92, 1.00))
    front_shape = min(front, front_tail)

    # The back outline is cut away around the front bubble so the two read as separate.
    back_ring = max(back_ring, -(front_shape - gap))

    # Two "text lines" cut out of the front bubble.
    line_w = max(0.045, 0.62 / size)
    lines = min(
        segment(px, py, 0.50, 0.55, 0.80, 0.55, line_w),
        segment(px, py, 0.50, 0.70, 0.70, 0.70, line_w),
    )
    front_cut = max(front_shape, -lines)

    return min(back_ring, front_cut)


def render(size, fg, bg=None, alpha=1.0, inset=0.0):
    """Returns RGBA rows (top to bottom) for one icon size.

    fg/bg are (r, g, b). With bg, the glyph sits on a rounded square of that colour (app icon).
    """
    rows = []
    for y in range(size):
        row = []
        for x in range(size):
            glyph_hits = 0
            bg_hits = 0
            for sy in range(SS):
                for sx in range(SS):
                    ux = (x + (sx + 0.5) / SS) / size
                    uy = (y + (sy + 0.5) / SS) / size
                    if bg is not None:
                        if rounded_rect(ux, uy, 0.0, 0.0, 1.0, 1.0, 0.22) <= 0:
                            bg_hits += 1
                        gx = (ux - inset) / (1 - 2 * inset)
                        gy = (uy - inset) / (1 - 2 * inset)
                        if glyph(gx, gy, size * (1 - 2 * inset)) <= 0:
                            glyph_hits += 1
                    elif glyph(ux, uy, size) <= 0:
                        glyph_hits += 1
            n = SS * SS
            g = glyph_hits / n
            if bg is None:
                row.append((*fg, round(255 * g * alpha)))
            else:
                b = bg_hits / n
                g = min(g, b)
                # Glyph over background, background over transparent.
                r_, g_, b_ = (round(fg[i] * g / b + bg[i] * (1 - g / b)) if b > 0 else 0 for i in range(3))
                row.append((r_, g_, b_, round(255 * b)))
        rows.append(row)
    return rows


def png(rows):
    size = len(rows)
    raw = b"".join(b"\x00" + bytes(c for px in row for c in px) for row in rows)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )



def ico(images):
    """images: list of (size, bytes)."""
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    body = b""
    for size, data in images:
        dim = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset + len(body))
        body += data
    return out + body


def build(path, sizes, **style):
    images = []
    for size in sizes:
        rows = render(size, **style)
        images.append((size, png(rows)))
    with open(path, "wb") as f:
        f.write(ico(images))
    print(f"wrote {path} ({os.path.getsize(path)} bytes)")


# Must match ICON_SIZES in src/linux/tray.rs.
LINUX_TRAY_SIZES = [22, 32, 48]


def main():
    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")
    os.makedirs(out, exist_ok=True)
    tray_sizes = [16, 20, 24, 32, 40, 48]
    white, dark = (255, 255, 255), (28, 28, 28)
    app = dict(fg=white, bg=(37, 99, 235), inset=0.16)
    build(os.path.join(out, "hamzaban.ico"), [16, 20, 24, 32, 40, 48, 64, 256], **app)
    with open(os.path.join(out, "hamzaban.png"), "wb") as f:  # for the README
        f.write(png(render(256, **app)))
    print("wrote assets/hamzaban.png")
    build(os.path.join(out, "tray-dark.ico"), tray_sizes, fg=white)
    build(os.path.join(out, "tray-dark-paused.ico"), tray_sizes, fg=white, alpha=0.4)
    build(os.path.join(out, "tray-light.ico"), tray_sizes, fg=dark)
    build(os.path.join(out, "tray-light-paused.ico"), tray_sizes, fg=dark, alpha=0.4)

    # Linux: the tray icon as raw ARGB (what StatusNotifierItem takes), sizes one after another,
    # and PNGs for the hicolor icon theme.
    argb = b"".join(bytes((a, r, g, b)) for size in LINUX_TRAY_SIZES for row in render(size, **app) for (r, g, b, a) in row)
    with open(os.path.join(out, "tray-linux.argb"), "wb") as f:
        f.write(argb)
    print(f"wrote assets/tray-linux.argb ({len(argb)} bytes)")
    os.makedirs(os.path.join(out, "linux"), exist_ok=True)
    for size in (48, 128):
        with open(os.path.join(out, "linux", f"hamzaban-{size}.png"), "wb") as f:
            f.write(png(render(size, **app)))
        print(f"wrote assets/linux/hamzaban-{size}.png")


if __name__ == "__main__":
    main()
