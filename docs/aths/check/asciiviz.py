"""Minimal headless stand-in for the asciiviz host, per PORTING.md §3–§5 (for checking the ports)."""
import numpy as np
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
ATLAS = str(HERE / "../../../desktop/tests/aths/atlas-{}x{}.png")  # the app's own DejaVu masks
CHARS = "".join(chr(c) for c in range(33, 127))


class Masks:
    def __init__(self, cw, ch):
        a = np.asarray(Image.open(ATLAS.format(cw, ch)).split()[3])
        pw, ph = cw + 2, ch + 2
        self.cw, self.ch = cw, ch
        self.m = {" ": np.zeros((ch, cw), np.uint8)}
        for i, c in enumerate(CHARS):
            x, y = (i % 16) * pw + 1, (i // 16) * ph + 1
            self.m[c] = a[y : y + ch, x : x + cw]

    def coverage(self, chars):
        return np.array([self.m[c].sum() / (self.cw * self.ch * 255) for c in chars], np.float32)


class Canvas:
    def __init__(self, rows, cols):
        self.chars = np.full((rows, cols), " ", "<U1")
        self.fg = np.full((rows, cols, 3), 255, np.uint8)
        self.bg = np.full((rows, cols, 3), 255, np.uint8)


class Audio:
    def __init__(self, samples, sr):
        self.samples, self.sr = np.asarray(samples, np.float32), sr
        self.level = float(np.sqrt(np.mean(self.samples.astype(np.float64) ** 2))) if len(samples) else 0.0

    def spectrum(self, bands=32, fmin=40.0, fmax=16000.0, floor_db=-60.0):
        x = self.samples
        n = len(x)
        if n < 2:
            return np.zeros(bands)
        mag = np.abs(np.fft.rfft(x * np.hanning(n))) / (n * 0.25)
        freqs = np.fft.rfftfreq(n, 1.0 / self.sr)
        edges = np.geomspace(fmin, min(fmax, self.sr / 2), bands + 1)
        idx = np.clip(np.searchsorted(freqs, edges), 0, len(mag) - 1)
        raw = np.array([mag[idx[i] : max(idx[i + 1], idx[i] + 1)].max() for i in range(bands)])
        db = 20 * np.log10(raw + 1e-12)
        return np.clip((db - floor_db) / -floor_db, 0, 1)


class Frame:
    def __init__(self, t, dt, audio=None):
        self.t, self.dt, self.audio = t, dt, audio


class Visualizer:
    def __init__(self):
        self.cell_size = None
        self.coverage = None

    def setup(self, width, height):
        self.width, self.height = width, height


def raster(canvas, masks, fw, fh):
    rows, cols = canvas.chars.shape
    cw, ch = masks.cw, masks.ch
    img = np.full((fh, fw), 255.0)
    ox, oy = (fw - cols * cw) // 2, (fh - rows * ch) // 2
    for r in range(rows):
        for c in range(cols):
            a = masks.m[canvas.chars[r, c]].astype(np.float64) / 255
            bg, fg = float(canvas.bg[r, c, 0]), float(canvas.fg[r, c, 0])
            img[oy + r * ch : oy + (r + 1) * ch, ox + c * cw : ox + (c + 1) * cw] = bg + (fg - bg) * a
    return Image.fromarray(np.clip(np.round(img), 0, 255).astype(np.uint8))


def run(params=None, cw=6, ch=12, cols=213, fw=1280, fh=720, steps=0, dt=1 / 60, audio=None):
    """Runs design.py headless: returns (design, canvas, masks) after `steps` frames (0 = t=0 frame)."""
    import importlib, sys
    sys.path.insert(0, str(HERE.parent))  # design.py, flow.py
    design = importlib.import_module("design")
    masks = Masks(cw, ch)
    d = design.Design(**(params or {}))
    d.cell_size = (cw, ch)
    d.coverage = masks.coverage
    rows = fh // ch
    d.setup(cols, rows)
    t = 0.0
    canvas = None
    for i in range(steps + 1):
        canvas = Canvas(rows, cols)
        a = audio(t) if audio else None
        d.draw(canvas, Frame(t, dt if i else 0.0, a))  # first frame: dt 0
        t += dt
    return d, canvas, masks
