#!/usr/bin/env python3
"""Generate the Auvyrix app icon set.

The mark is five stadium-shaped bars whose heights form a symmetric peak -- an
abstract spectrum reading as an "A" apex -- in the aurora-teal gradient on an
ink tile. Rendered analytically from signed distance fields so it stays crisp
at 16px, with no third-party dependencies (pure zlib + struct).

Usage: python tools/gen_icons.py [output_dir]
"""
import math
import os
import struct
import sys
import zlib

# --- brand tokens (keep in sync with src/lib/styles/tokens.css) ---
BG_TOP = (0x14, 0x18, 0x21)
BG_BOTTOM = (0x0A, 0x0C, 0x11)
ACCENT_TOP = (0x22, 0xD3, 0xEE)      # cyan
ACCENT_BOTTOM = (0x2D, 0xD4, 0xBF)   # aurora teal

TILE_RADIUS = 0.2235               # fraction of canvas edge
BAR_HEIGHTS = (0.28, 0.50, 0.72, 0.50, 0.28)
BAR_WIDTH = 0.088
BAR_GAP = 0.047
SUPERSAMPLE = 3


def sd_round_rect(px, py, cx, cy, hw, hh, r):
    """Signed distance to a rounded rectangle; negative inside."""
    r = min(r, hw, hh)
    qx = abs(px - cx) - (hw - r)
    qy = abs(py - cy) - (hh - r)
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r


def lerp(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def render(size):
    """Render one RGBA frame at `size` px using box-filtered supersampling."""
    ss = SUPERSAMPLE
    n = size * ss
    span = len(BAR_HEIGHTS) * BAR_WIDTH + (len(BAR_HEIGHTS) - 1) * BAR_GAP
    bar_x0 = (1.0 - span) / 2.0
    bars = []
    for i, h in enumerate(BAR_HEIGHTS):
        cx = bar_x0 + i * (BAR_WIDTH + BAR_GAP) + BAR_WIDTH / 2.0
        bars.append((cx, BAR_WIDTH / 2.0, h / 2.0))

    # Accumulate supersampled coverage/colour per output pixel. The accumulator
    # must be float: rounding each subsample individually quantises the result
    # to multiples of ss^2 and bands the background gradient visibly.
    acc = [0.0] * (size * size * 4)
    inv = 1.0 / n
    weight = 1.0 / (ss * ss)
    # Precompute per-subrow accent gradient and background gradient.
    for sy in range(n):
        v = (sy + 0.5) * inv
        bg = lerp(BG_TOP, BG_BOTTOM, v)
        oy = sy // ss
        for sx in range(n):
            u = (sx + 0.5) * inv
            # Tile: everything outside the rounded square is transparent.
            if sd_round_rect(u, v, 0.5, 0.5, 0.5, 0.5, TILE_RADIUS) > 0.0:
                continue
            r, g, b = bg
            a = 255.0
            for cx, hw, hh in bars:
                if sd_round_rect(u, v, cx, 0.5, hw, hh, hw) <= 0.0:
                    # Gradient runs across the mark, not each bar, so the set
                    # reads as one object.
                    t = (v - (0.5 - BAR_HEIGHTS[2] / 2.0)) / BAR_HEIGHTS[2]
                    r, g, b = lerp(ACCENT_TOP, ACCENT_BOTTOM, min(max(t, 0.0), 1.0))
                    break
            ox = sx // ss
            i = (oy * size + ox) * 4
            acc[i] += r * weight
            acc[i + 1] += g * weight
            acc[i + 2] += b * weight
            acc[i + 3] += a * weight
    return bytes(min(255, int(c + 0.5)) for c in acc)


def png_bytes(size, rgba):
    raw = bytearray()
    stride = size * 4
    for y in range(size):
        raw.append(0)  # filter type 0 (None)
        raw += rgba[y * stride:(y + 1) * stride]

    def chunk(tag, data):
        return (struct.pack('>I', len(data)) + tag + data
                + struct.pack('>I', zlib.crc32(tag + data) & 0xFFFFFFFF))

    return (b'\x89PNG\r\n\x1a\n'
            + chunk(b'IHDR', struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(bytes(raw), 9))
            + chunk(b'IEND', b''))


def ico_bytes(frames):
    """Pack PNG-compressed frames into an .ico (Vista+ supports PNG entries)."""
    header = struct.pack('<HHH', 0, 1, len(frames))
    offset = len(header) + 16 * len(frames)
    entries, blobs = b'', b''
    for size, data in frames:
        dim = 0 if size >= 256 else size
        entries += struct.pack('<BBBBHHII', dim, dim, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    return header + entries + blobs


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else 'src-tauri/icons'
    os.makedirs(out_dir, exist_ok=True)

    cache = {}

    def frame(size):
        if size not in cache:
            print(f'  rendering {size}x{size}...', flush=True)
            cache[size] = png_bytes(size, render(size))
        return cache[size]

    named = {
        '32x32.png': 32,
        '128x128.png': 128,
        '128x128@2x.png': 256,
        'icon.png': 512,
        'Square30x30Logo.png': 30,
        'Square44x44Logo.png': 44,
        'Square71x71Logo.png': 71,
        'Square89x89Logo.png': 89,
        'Square107x107Logo.png': 107,
        'Square142x142Logo.png': 142,
        'Square150x150Logo.png': 150,
        'Square284x284Logo.png': 284,
        'Square310x310Logo.png': 310,
        'StoreLogo.png': 50,
    }
    for name, size in named.items():
        with open(os.path.join(out_dir, name), 'wb') as fh:
            fh.write(frame(size))
        print(f'  wrote {name}')

    ico = ico_bytes([(s, frame(s)) for s in (16, 32, 48, 64, 128, 256)])
    with open(os.path.join(out_dir, 'icon.ico'), 'wb') as fh:
        fh.write(ico)
    print(f'  wrote icon.ico ({len(ico)} bytes)')


if __name__ == '__main__':
    main()
