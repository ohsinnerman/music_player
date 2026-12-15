"""Build the shared ASCII assets: glyph atlas, coverage table, tone LUT, stand-in element."""
import json, math, random
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
CHARS = "".join(chr(c) for c in range(33, 127))  # 94 printable
CW, CH = 32, 64
COLS = 16
ROWS = math.ceil(len(CHARS) / COLS)
LEVELS, VARIANTS = 96, 3

font = ImageFont.truetype(FONT, 52)
asc, desc = font.getmetrics()
atlas = Image.new("L", (COLS * CW, ROWS * CH), 0)
cov = []
for i, ch in enumerate(CHARS):
    cell = Image.new("L", (CW, CH), 0)
    d = ImageDraw.Draw(cell)
    w = font.getlength(ch)
    top = (CH - (asc + desc)) // 2
    d.text(((CW - w) / 2, top), ch, font=font, fill=255)
    a = np.asarray(cell, dtype=np.float32) / 255.0
    cov.append(float(a.sum() / (CW * CH)))
    atlas.paste(cell, ((i % COLS) * CW, (i // COLS) * CH))
cov = np.array(cov, dtype=np.float32)
# White glyphs on transparent (RGBA) so they can be tinted.
rgba = Image.merge("RGBA", (Image.new("L", atlas.size, 255),) * 3 + (atlas,))
rgba.save("ascii-atlas.png", optimize=True)

# Tone LUT: for each tone level, the VARIANTS glyphs whose coverage is closest.
tones = np.linspace(0.0, 1.0, LEVELS)
target = np.minimum(tones, cov.max())
order = np.argsort(np.abs(cov[None, :] - target[:, None]), axis=1)[:, :VARIANTS]
lut = np.zeros((VARIANTS, LEVELS, 4), dtype=np.uint8)
for lv in range(LEVELS):
    for v in range(VARIANTS):
        gi, c = (255, 0.0) if lv == 0 else (int(order[lv, v]), float(cov[order[lv, v]]))
        lut[v, lv] = [gi, int(round(c * 255)), 0, 255]
Image.fromarray(lut, "RGBA").save("ascii-lut.png")

# Canvas ramp: glyph indices sorted lightest -> densest.
ramp = [int(i) for i in np.argsort(cov)]
json.dump({"chars": CHARS, "coverage": [round(float(c), 4) for c in cov], "ramp": ramp,
           "cell": [CW, CH], "cols": COLS, "levels": LEVELS, "variants": VARIANTS,
           "maxCoverage": round(float(cov.max()), 4)}, open("ascii-glyphs.json", "w"))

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
img.save("element-default.png", optimize=True)
print("max coverage", cov.max(), "atlas", rgba.size, "lightest", CHARS[ramp[0]], "densest", CHARS[ramp[-1]])
