#!/usr/bin/env python3
"""Generate the WhoUsedMyData app icon (original artwork, drawn from shapes).

Concept: a rounded white network-monitor slab carrying a graphite clock
dial with a blue second hand — "who used my data, and when". Rendered as
a glossy product shot on a transparent background. All shapes are drawn
in code with Pillow; no reference image is traced, copied, or embedded.

Usage:  python tools/make_icon.py
Writes app/app-icon.png (1024x1024, transparent). Then, in app/:
  npx tauri icon app-icon.png
which produces all platform sizes (png/ico/icns) into src-tauri/icons/.
Requires Pillow (pip install pillow).
"""
import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "app" / "app-icon.png"
SS = 4                      # supersampling factor for smooth edges
SIZE = 1024 * SS
SLAB_TOP = (252, 252, 253)
SLAB_MID = (228, 230, 234)
SLAB_DARK = (176, 182, 190)
SLAB_EDGE = (120, 127, 136)
BLUE = (37, 99, 235)        # blue accent (second hand, LED, rim ring)
BLUE_LIGHT = (147, 197, 253)
DIAL = (44, 47, 52)         # graphite dial
DIAL_EDGE = (24, 26, 30)
CREAM = (245, 246, 248)
RIM = (209, 213, 219)


def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def vertical_gradient(w, h, top, mid, bottom):
    img = Image.new("RGB", (w, h))
    px = img.load()
    for y in range(h):
        t = y / max(h - 1, 1)
        c = lerp(top, mid, t * 2) if t < 0.5 else lerp(mid, bottom, (t - 0.5) * 2)
        for x in range(w):
            px[x, y] = c
    return img


def rounded_mask(w, h, box, radius):
    m = Image.new("L", (w, h), 0)
    ImageDraw.Draw(m).rounded_rectangle(box, radius=radius, fill=255)
    return m


def hand(draw, cx, cy, angle_deg, length, width, color, tail=28):
    """Draw a clock hand pointing at angle_deg (0 = 12 o'clock, clockwise)."""
    a = math.radians(angle_deg)
    tip = (cx + length * math.sin(a), cy - length * math.cos(a))
    back = (cx - tail * math.sin(a), cy + tail * math.cos(a))
    draw.line([back, tip], fill=color, width=width)
    r = width * 0.62
    draw.ellipse([tip[0] - r, tip[1] - r, tip[0] + r, tip[1] + r], fill=color)


def main() -> None:
    w = h = SIZE
    layer = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)

    # --- slab body: white rounded-rect (unrotated; rotated at the end) ---
    mx, my = int(0.13 * w), int(0.17 * h)
    box = [mx, my, w - mx, h - my]
    radius = int(0.16 * w)
    depth = int(0.055 * h)

    # side/thickness (3D slab edge), darker gray, offset down
    side_box = [box[0], box[1] + depth, box[2], box[3] + depth]
    d.rounded_rectangle(side_box, radius=radius, fill=SLAB_DARK + (255,))
    d.rounded_rectangle(side_box, radius=radius, outline=SLAB_EDGE + (255,), width=max(2, int(0.006 * w)))

    # top face: white gradient clipped to the rounded rect
    grad = vertical_gradient(w, h, SLAB_TOP, SLAB_MID, SLAB_DARK).convert("RGBA")
    mask = rounded_mask(w, h, box, radius)
    layer.paste(grad, (0, 0), mask)
    d = ImageDraw.Draw(layer)
    d.rounded_rectangle(box, radius=radius, outline=(255, 255, 255, 220), width=max(2, int(0.005 * w)))

    # ventilation slots on the lower edge of the top face
    slot_y0 = box[3] - int(0.105 * h)
    slot_y1 = box[3] - int(0.062 * h)
    for i in range(7):
        x = box[0] + int(0.07 * w) + i * int(0.045 * w)
        d.rounded_rectangle([x, slot_y0, x + int(0.018 * w), slot_y1],
                            radius=int(0.009 * w), fill=(130, 137, 147, 200))

    # corner screws
    screw_r = int(0.021 * w)
    inset = int(0.075 * w)
    for sx in (box[0] + inset, box[2] - inset):
        for sy in (box[1] + inset, box[3] - inset):
            d.ellipse([sx - screw_r, sy - screw_r, sx + screw_r, sy + screw_r],
                      fill=(196, 202, 210, 255), outline=(120, 127, 136, 255), width=max(2, int(0.004 * w)))
            d.line([sx - screw_r * 0.55, sy, sx + screw_r * 0.55, sy],
                   fill=(120, 127, 136, 255), width=max(2, int(0.006 * w)))

    # status LEDs (blue + gray), bottom-right of the top face, clear of the screw
    led_y = box[3] - int(0.092 * h)
    for i, c in enumerate((BLUE, SLAB_DARK, BLUE_LIGHT)):
        cx = box[2] - int(0.215 * w) + i * int(0.055 * w)
        r = int(0.013 * w)
        d.ellipse([cx - r, led_y - r, cx + r, led_y + r], fill=c + (255,),
                  outline=(110, 115, 122, 255), width=max(2, int(0.003 * w)))

    # --- graphite clock dial ---
    cx, cy = w // 2, h // 2
    dial_r = int(0.285 * w)
    # blue accent outer ring, then silver rim, then graphite dial
    d.ellipse([cx - dial_r - int(0.016 * w), cy - dial_r - int(0.016 * w),
               cx + dial_r + int(0.016 * w), cy + dial_r + int(0.016 * w)], fill=BLUE + (235,))
    d.ellipse([cx - dial_r, cy - dial_r, cx + dial_r, cy + dial_r], fill=RIM + (255,))
    inner = dial_r - int(0.014 * w)
    d.ellipse([cx - inner, cy - inner, cx + inner, cy + inner], fill=DIAL + (255,))

    # tick marks: 60 minutes, majors at hours
    for i in range(60):
        a = math.radians(i * 6)
        major = i % 5 == 0
        r1 = inner - (int(0.075 * w) if major else int(0.045 * w))
        r2 = inner - int(0.018 * w)
        col = CREAM if major else (170, 176, 184)
        width = max(2, int(0.016 * w)) if major else max(2, int(0.007 * w))
        p1 = (cx + r1 * math.sin(a), cy - r1 * math.cos(a))
        p2 = (cx + r2 * math.sin(a), cy - r2 * math.cos(a))
        d.line([p1, p2], fill=col + (255,), width=width)

    # brand dot at 12 (blue), hands: ~10:09 and blue second hand at 37s
    hand(d, cx, cy, 304, int(0.52 * inner), max(3, int(0.042 * w)), CREAM + (255,))          # hour ~10:09
    hand(d, cx, cy, 54, int(0.74 * inner), max(3, int(0.030 * w)), (225, 228, 232) + (255,))  # minute 9
    hand(d, cx, cy, 222, int(0.82 * inner), max(2, int(0.011 * w)), BLUE + (255,), tail=int(0.16 * inner))  # seconds 37
    hub = int(0.045 * w)
    d.ellipse([cx - hub, cy - hub, cx + hub, cy + hub], fill=BLUE + (255,), outline=CREAM + (255,), width=max(2, int(0.006 * w)))
    d.ellipse([cx - hub // 2, cy - hub // 2, cx + hub // 2, cy + hub // 2], fill=DIAL_EDGE + (255,))

    # --- mac-style gloss: soft white highlight, top-left, clipped to body ---
    gloss = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    gd = ImageDraw.Draw(gloss)
    gd.ellipse([box[0] - int(0.05 * w), box[1] - int(0.10 * h),
                box[0] + int(0.55 * w), box[1] + int(0.34 * h)], fill=(255, 255, 255, 52))
    gloss = gloss.filter(ImageFilter.GaussianBlur(int(0.02 * w)))
    body_mask = rounded_mask(w, h, box, radius)
    gloss.putalpha(Image.composite(gloss.split()[3], Image.new("L", (w, h), 0), body_mask))
    layer.alpha_composite(gloss)

    # --- rotate the whole slab for a dynamic diagonal (like a product shot) ---
    rotated = layer.rotate(-24, resample=Image.BICUBIC, expand=False)

    # downscale to final icon size (1024) with transparency preserved
    final = rotated.resize((1024, 1024), Image.LANCZOS)
    OUT.parent.mkdir(parents=True, exist_ok=True)
    final.save(OUT)
    print(f"Wrote {OUT} (1024x1024, transparent). Next: cd app && npx tauri icon app-icon.png")


if __name__ == "__main__":
    main()
