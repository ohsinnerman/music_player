"""Builds the shared ATHS assets (PORTING.md §4): glyph masks for the ASCII grid, and an original
stand-in element.

Masks are drawn the way pygame's font.render does it: the largest font size whose line height fits
the cell, each glyph rendered anti-aliased as its advance width x the full line box (not a tight box),
then centred in the cell with floor division and clipped. Both apps measure coverage from these
exact masks at load (never a hard-coded table), so tone matching self-corrects for the font.

Atlas layout: 16 x 6 slots of (cell_w + 2) x (cell_h + 2) px, the glyph at +1,+1 (a 1-px clear
gutter so scaled drawing never bleeds into a neighbour). Slot i = chr(33 + i). White, alpha = mask.

Run with Python 3 + Pillow + numpy from this folder; copies go to ../../../mobile/assets/ascii.
"""
import math, shutil
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"  # DejaVu Sans Mono (free licence)
CHARS = "".join(chr(c) for c in range(33, 127))  # printable ASCII, no space
COLS, ROWS = 16, math.ceil(len(CHARS) / 16)
SIZES = [(6, 12), (9, 18), (12, 24)]  # cell w x h (cell_aspect 2)
HERE = Path(__file__).parent
MOBILE = HERE / "../../../mobile/assets/ascii"


def font_for(cell_h: int) -> ImageFont.FreeTypeFont:
    size = cell_h
    while size > 1:
        f = ImageFont.truetype(FONT, size)
        a, d = f.getmetrics()
        if a + d <= cell_h:
            return f
        size -= 1
    return ImageFont.truetype(FONT, 1)


def mask(f: ImageFont.FreeTypeFont, ch: str, cw: int, chh: int) -> np.ndarray:
    a, d = f.getmetrics()
    gw, gh = max(1, round(f.getlength(ch))), a + d
    g = Image.new("L", (gw, gh), 0)
    ImageDraw.Draw(g).text((0, 0), ch, font=f, fill=255)  # anchor "la": top of the line box
    cell = Image.new("L", (cw, chh), 0)
    cell.paste(g, ((cw - gw) // 2, (chh - gh) // 2))  # centred, overhang clipped
    return np.asarray(cell)


for cw, chh in SIZES:
    f = font_for(chh)
    pw, ph = cw + 2, chh + 2
    atlas = np.zeros((ROWS * ph, COLS * pw), np.uint8)
    cov = []
    for i, ch in enumerate(CHARS):
        m = mask(f, ch, cw, chh)
        x, y = (i % COLS) * pw + 1, (i // COLS) * ph + 1
        atlas[y : y + chh, x : x + cw] = m
        cov.append(m.sum() / (cw * chh * 255))
    a = Image.fromarray(atlas)
    rgba = Image.merge("RGBA", (Image.new("L", a.size, 255),) * 3 + (a,))
    name = f"ascii-atlas-{cw}x{chh}.png"
    rgba.save(HERE / name)
    shutil.copy(HERE / name, MOBILE / name)
    cov = np.array(cov)
    ramp = "".join(CHARS[i] for i in np.argsort(cov, kind="stable"))
    print(f"{cw}x{chh}: font {f.size}px, densest {CHARS[int(cov.argmax())]} {cov.max():.3f}")
    print("  ramp", ramp)

# Stand-in element (original): a soft black body with a warped edge and a fading halo.
S = 512
yy, xx = np.mgrid[0:S, 0:S].astype(np.float32) / S
rng = np.random.default_rng(3)
def noise(scale, seed):
    g = np.random.default_rng(seed).random((scale + 1, scale + 1)).astype(np.float32)
    im = Image.fromarray((g * 255).astype(np.uint8)).resize((S, S), Image.BICUBIC)
    return np.asarray(im, dtype=np.float32) / 255.0
n = 0.55 * noise(6, 1) + 0.3 * noise(13, 2) + 0.15 * noise(29, 3)
ang = np.arctan2(yy - 0.5, xx - 0.5)
r = np.hypot(xx - 0.5, (yy - 0.52) * 1.08)
edge = 0.22 + 0.07 * (n - 0.5) * 2 + 0.025 * np.sin(ang * 5 + 1.3)
dark = np.clip(1.0 - (r - edge) / 0.17, 0.0, 1.0) ** 1.6
dark = np.where(r < edge, 1.0, dark)
img = Image.fromarray((255 * (1.0 - dark)).astype(np.uint8)).filter(ImageFilter.GaussianBlur(2))
img.save(HERE / "element-default.png", optimize=True)

shutil.copy(HERE / "element-default.png", MOBILE / "element-default.png")
