#!/usr/bin/env python3
"""Generate the animated breathing brand mark used in README.md.

This is the README-safe twin of `src/lib/PulseMark.svelte`: the same pulse
glyph (src/lib/icons/paths.ts), the same six lamp hues cycling over 12s, and
the same 3s breath (opacity 0.45 -> 1 -> 0.45, ease-in-out). The in-app
component animates stacked CSS layers; GitHub Markdown cannot run that, so
the animation is baked into assets/breathing-logo.gif (and written as SMIL
in assets/breathing-logo.svg for anywhere an <img> SVG will animate).

The GIF sits on the app's ink tile, like the icon set from gen_icons.py,
because GIF has only 1-bit transparency and a semi-transparent breath needs
a fixed ground to dim against.

Usage: python tools/gen_breathing_logo.py [--svg-only]
Requires Pillow for the GIF (the SVG is written with the stdlib only).
"""
import math
import os
import sys

# --- brand tokens, kept in sync with PulseMark.svelte / gen_icons.py ---
HUES = [(0x4A, 0xDE, 0x80), (0x2D, 0xD4, 0xBF), (0x60, 0xA5, 0xFA),
        (0xA7, 0x8B, 0xFA), (0xF4, 0x72, 0xB6), (0xFB, 0x92, 0x3C)]
CYCLE = 12.0    # seconds for one trip round HUES
BREATH = 3.0    # seconds for one dim-bright-dim; divides CYCLE exactly
BG_TOP = (0x14, 0x18, 0x21)
BG_BOTTOM = (0x0A, 0x0C, 0x11)
# PulseMark's `pulse` glyph (paths.ts), 24px grid, stroke weight 1.8 in-app;
# a logo is drawn bolder so it reads at README size.
PULSE = [(1.6, 12), (6.2, 12), (8, 8.2), (10, 14), (11.9, 3.9), (13.8, 19.8),
         (15.6, 9.6), (17.1, 15.1), (18.8, 8.4), (20.3, 12), (22.4, 12)]
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def hue_opacity(layer, t):
    """Opacity of one hue layer at time t — PulseMark's mark-hue keyframes."""
    phase = ((t - layer * CYCLE / len(HUES)) % CYCLE) / CYCLE
    if phase < 1 / 6:
        return phase * 6
    if phase <= 1 / 3:
        return 1.0
    return 0.0


def blended_hue(t):
    """The colour the eye sees at t: a fading-in hue over the opaque one
    beneath it (PulseMark holds a floor layer so nothing thins out)."""
    rising = None
    for i in range(len(HUES)):
        phase = ((t - i * CYCLE / len(HUES)) % CYCLE) / CYCLE
        if 0 < phase < 1 / 6:
            rising = (i, phase * 6)
    if rising is None:
        for i in range(len(HUES)):
            if hue_opacity(i, t) == 1.0:
                return HUES[i]
        return HUES[0]
    i, a = rising
    below = HUES[(i - 1) % len(HUES)]
    top = HUES[i]
    return tuple(int(top[c] * a + below[c] * (1 - a) + 0.5) for c in range(3))


def breath(t):
    """mark-breath: 0.45 at the ends, 1 at the middle, ease-in-out."""
    return 0.45 + 0.55 * (0.5 - 0.5 * math.cos(2 * math.pi * (t % BREATH) / BREATH))


def svg():
    d = "M" + "L".join(f"{x} {y}" for x, y in PULSE)
    layers = []
    for i, (r, g, b) in enumerate(HUES):
        begin = -i * CYCLE / len(HUES)
        layers.append(
            f'  <path d="{d}" stroke="#{r:02x}{g:02x}{b:02x}" stroke-width="2.4" '
            f'fill="none" stroke-linecap="round" stroke-linejoin="round">\n'
            f'    <animate attributeName="opacity" dur="{CYCLE:.0f}s" begin="{begin:.1f}s" '
            f'repeatCount="indefinite" values="0;1;1;0;0" '
            f'keyTimes="0;0.1667;0.3333;0.334;1"/>\n  </path>')
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">\n'
        f'  <title>Auvyrix breathing pulse mark</title>\n  <g>\n'
        + "\n".join(layers) + "\n"
        '    <animate attributeName="opacity" dur="3s" repeatCount="indefinite" '
        'values="0.45;1;0.45" keyTimes="0;0.5;1" calcMode="spline" '
        'keySplines="0.42 0 0.58 1;0.42 0 0.58 1"/>\n  </g>\n</svg>\n')


def gif(frames_dir):
    from PIL import Image, ImageDraw, ImageFilter

    size, out = 512, 224
    ss = 2
    big = size * ss

    # Ink tile with the icon set's corner radius, supersampled.
    tile = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    px = tile.load()
    radius = 0.2235
    for y in range(big):
        v = (y + 0.5) / big
        row = tuple(int(BG_TOP[c] + (BG_BOTTOM[c] - BG_TOP[c]) * v + 0.5)
                    for c in range(3))
        for x in range(big):
            u = (x + 0.5) / big
            qx, qy = abs(u - 0.5) - (0.5 - radius), abs(v - 0.5) - (0.5 - radius)
            sd = (math.hypot(max(qx, 0), max(qy, 0))
                  + min(max(qx, qy), 0) - radius)
            if sd <= 0:
                px[x, y] = row + (255,)
    tile = tile.resize((size, size), Image.LANCZOS)

    # Glyph silhouette: the pulse scaled into the tile with padding.
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)
    pad, grid = 0.14, 24.0
    pts = [((pad + (1 - 2 * pad)) * size * x / grid,
            (pad + (1 - 2 * pad)) * size * y / grid) for x, y in PULSE]
    draw.line(pts, fill=255, width=max(6, size // 42), joint="curve")
    for x, y in (pts[0], pts[-1]):
        r = max(3, size // 84)
        draw.ellipse([x - r, y - r, x + r, y + r], fill=255)
    glow_mask = mask.filter(ImageFilter.GaussianBlur(size * 0.17))

    fps = 8
    n = int(CYCLE * fps)
    frames = []
    for f in range(n):
        t = f / fps
        hue, b = blended_hue(t), breath(t)
        frame = tile.convert("RGB")
        glow = Image.new("RGB", (size, size), hue)
        frame = Image.composite(
            Image.blend(frame, glow, 0.75 * b), frame, glow_mask.point(
                lambda v, b=b: int(v * b)))
        glyph = Image.new("RGB", (size, size), hue)
        frame = Image.composite(glyph, frame, mask.point(lambda v, b=b: int(v * b)))
        small = frame.resize((out, out), Image.LANCZOS)
        frames.append(small.convert("P", palette=Image.ADAPTIVE, colors=64))
    path = os.path.join(frames_dir, "breathing-logo.gif")
    frames[0].save(path, save_all=True, append_images=frames[1:],
                   duration=int(1000 / fps), loop=0, optimize=True)
    print(f"wrote {path} ({os.path.getsize(path)} bytes, {n} frames)")


def main():
    out_dir = os.path.join(ROOT, "assets")
    os.makedirs(out_dir, exist_ok=True)
    with open(os.path.join(out_dir, "breathing-logo.svg"), "w") as fh:
        fh.write(svg())
    print(f"wrote {os.path.join(out_dir, 'breathing-logo.svg')}")
    if "--svg-only" not in sys.argv:
        gif(out_dir)


if __name__ == "__main__":
    main()
