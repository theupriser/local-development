#!/usr/bin/env python3
"""Draws the app icon (standard library only): one entry point routed to three services, on an indigo-teal tile.
Writes packaging/icons/icon-{128,256,512,1024}.png and packaging/macos/AppIcon.icns."""
import os, struct, zlib

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

HUB = (0.31, 0.50)
NODES = [(0.69, 0.29), (0.69, 0.50), (0.69, 0.71)]


def clamp(v):
    return max(0.0, min(1.0, v))


def tile(x, y, dy=0.0):
    """Signed distance to the rounded square (macOS leaves a margin around it)."""
    half, radius = 0.402, 0.18
    qx, qy = abs(x - 0.5) - half + radius, abs(y - 0.5 - dy) - half + radius
    return (max(qx, 0.0) ** 2 + max(qy, 0.0) ** 2) ** 0.5 + min(max(qx, qy), 0.0) - radius


def routes():
    """The lines from the hub to each service: smooth S curves, as points."""
    out = []
    for nx, ny in NODES:
        pts = []
        for i in range(41):
            t = i / 40
            ease = t * t * (3 - 2 * t)
            pts.append((HUB[0] + (nx - HUB[0]) * t, HUB[1] + (ny - HUB[1]) * ease))
        out.extend(zip(pts, pts[1:]))
    return out


ROUTES = routes()


def line_distance(x, y):
    best = 1.0
    for (ax, ay), (bx, by) in ROUTES:
        dx, dy = bx - ax, by - ay
        t = clamp(((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy))
        best = min(best, (x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2)
    return best ** 0.5


def mix(a, b, t):
    return tuple(p + (q - p) * t for p, q in zip(a, b))


def pixel(x, y, px):
    """RGBA at a point of the unit square; `px` is the size of one pixel, for smooth edges."""
    def cover(d):
        return clamp(0.5 - d / px)

    inside = cover(tile(x, y))
    shadow = 0.30 * clamp(1.0 - tile(x, y, 0.012) / 0.035) ** 2
    if inside == 0.0:
        return (0, 0, 0, round(255 * shadow))
    t = clamp(((x - 0.1) + (y - 0.1)) / 1.6)
    c = mix((0x4F, 0x46, 0xE5), (0x0D, 0x94, 0x88), t)
    c = mix(c, (255, 255, 255), 0.16 * clamp(1.0 - ((x - 0.28) ** 2 + (y - 0.18) ** 2) ** 0.5 / 0.6))
    if 0.2 < x < 0.8 and 0.2 < y < 0.8:
        d = line_distance(x, y) - 0.022
        for nx, ny in NODES:
            d = min(d, ((x - nx) ** 2 + (y - ny) ** 2) ** 0.5 - 0.062)
        hub = ((x - HUB[0]) ** 2 + (y - HUB[1]) ** 2) ** 0.5
        d = min(d, hub - 0.105)
        c = mix(c, (255, 255, 255), cover(d))
        c = mix(c, (0x37, 0x30, 0xA3), cover(hub - 0.045))
    alpha = inside + shadow * (1 - inside)
    c = tuple(v * inside / alpha for v in c)
    return (round(c[0]), round(c[1]), round(c[2]), round(255 * alpha))


def png(size):
    rows = bytearray()
    for j in range(size):
        rows.append(0)  # filter: none
        for i in range(size):
            rows.extend(pixel((i + 0.5) / size, (j + 0.5) / size, 1 / size))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")


os.makedirs(os.path.join(root, "packaging/icons"), exist_ok=True)
images = {s: png(s) for s in (16, 32, 64, 128, 256, 512, 1024)}
for s in (128, 256, 512, 1024):
    open(os.path.join(root, f"packaging/icons/icon-{s}.png"), "wb").write(images[s])
# .icns with PNG payloads, including the retina variants
kinds = ((b"icp4", 16), (b"icp5", 32), (b"ic11", 32), (b"ic12", 64), (b"ic07", 128), (b"ic13", 256), (b"ic08", 256), (b"ic14", 512), (b"ic09", 512), (b"ic10", 1024))
chunks = b"".join(t + struct.pack(">I", len(images[s]) + 8) + images[s] for t, s in kinds)
open(os.path.join(root, "packaging/macos/AppIcon.icns"), "wb").write(b"icns" + struct.pack(">I", len(chunks) + 8) + chunks)
print("icons written")
