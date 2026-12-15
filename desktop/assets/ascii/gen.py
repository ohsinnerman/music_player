"""Builds the stand-in element the tests use (a soft black shape on white; original).

The glyph masks are rendered by the app itself from the design's font (Consolas from Windows, else
fonts/DejaVuSansMono.ttf) at the cell size of the screen: see `Masks::from_font` in src/ascii.rs.
"""
from pathlib import Path
import numpy as np
from PIL import Image, ImageFilter

HERE = Path(__file__).parent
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

