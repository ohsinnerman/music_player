"""ATHS: the black element as an audio-reactive ASCII visualizer.

Tone matching: every printable ASCII glyph's ink coverage is measured in the actual font, and
each cell picks a glyph whose coverage matches the image's darkness there. Past the densest
glyph, the cell background itself shades toward black, so white fades through sparse ASCII,
then dense ASCII, into a solid black core, like the source image.

Audio:
  bass   -> the element pulses around its core
  beats  -> shockwave ripples travel outward from the core
  level  -> the soft fades bleed further out
  highs  -> glyphs flicker between characters of the same density

Canvas flow (flow.py): the white canvas itself is ASCII, and the whole canvas drains into the
black core: glyphs crawl far out, rush in near the core as white streaks, and melt into the
black. Glyphs are sparse far out and grow denser as they close in, and keep morphing between
characters on the way (faster near the core, and with the highs). Louder music pulls harder;
big beats surge.

Save this file (or design.toml) while the window is open and it reloads instantly.
"""

from pathlib import Path

import numpy as np
import pygame
from flow import CanvasFlow

from asciiviz import Canvas, Frame, Visualizer

HERE = Path(__file__).parent
DEFAULT_FONT = "consolas,dejavusansmono,menlo,couriernew"
PRINTABLE = "".join(chr(c) for c in range(33, 127))
LEVELS = 96  # tone steps in the glyph lookup table


# -- image -------------------------------------------------------------------------------------
def load_darkness(path: Path) -> np.ndarray:
    """Image -> (h, w) darkness 0..1, with the paper colour subtracted so white is exactly 0."""
    surf = pygame.image.load(str(path))
    lum = pygame.surfarray.array3d(surf).astype(np.float32).mean(axis=2).T / 255.0
    if surf.get_flags() & pygame.SRCALPHA:
        alpha = pygame.surfarray.array_alpha(surf).T.astype(np.float32) / 255.0
        lum = lum * alpha + (1.0 - alpha)
    dark = 1.0 - lum
    border = np.concatenate([dark[:8].ravel(), dark[-8:].ravel(), dark[:, :8].ravel(),
                             dark[:, -8:].ravel()])  # fmt: skip
    paper = float(np.percentile(border, 75))
    return np.clip((dark - paper) / (1.0 - paper), 0.0, 1.0)


def resample(img: np.ndarray, rows: int, cols: int) -> np.ndarray:
    """Area-average downscale (each output pixel = mean of the pixels it covers)."""
    h, w = img.shape
    rows, cols = min(rows, h), min(cols, w)
    ys = np.linspace(0, h, rows + 1).astype(int)
    xs = np.linspace(0, w, cols + 1).astype(int)
    out = np.add.reduceat(np.add.reduceat(img, ys[:-1], axis=0), xs[:-1], axis=1)
    return out / np.outer(np.diff(ys), np.diff(xs))


def sample_bilinear(m: np.ndarray, x: np.ndarray, y: np.ndarray) -> np.ndarray:
    """Sample map `m` at float pixel coords (x, y); outside the map is 0 (white)."""
    h, w = m.shape
    p = np.pad(m, 1)
    x = np.clip(x - 0.5 + 1.0, 0.0, w + 1.0)
    y = np.clip(y - 0.5 + 1.0, 0.0, h + 1.0)
    x0 = np.minimum(np.floor(x).astype(np.int32), w)
    y0 = np.minimum(np.floor(y).astype(np.int32), h)
    fx, fy = x - x0, y - y0
    top = p[y0, x0] * (1 - fx) + p[y0, x0 + 1] * fx
    bot = p[y0 + 1, x0] * (1 - fx) + p[y0 + 1, x0 + 1] * fx
    return top * (1 - fy) + bot * fy


# -- glyphs ------------------------------------------------------------------------------------
def glyph_coverage(chars: str, font_name: str, cell_aspect: float) -> np.ndarray:
    """Fraction of a character cell each glyph covers with ink, in the given font."""
    if not pygame.font.get_init():
        pygame.font.init()
    font = pygame.font.SysFont(font_name, 64)
    cell_h = font.get_height()
    cell_w = max(1, round(cell_h / cell_aspect))
    cov = []
    for ch in chars:
        a = pygame.surfarray.array_alpha(font.render(ch, True, (255, 255, 255)))
        a = a.astype(np.float32) / 255.0  # (w, h)
        if a.shape[0] > cell_w:  # the rasterizer centres and clips wide glyphs
            off = (a.shape[0] - cell_w) // 2
            a = a[off : off + cell_w]
        cov.append(a.sum() / (cell_w * cell_h))
    return np.array(cov, dtype=np.float32)


def build_lut(chars: str, cov: np.ndarray, variants: int) -> tuple[np.ndarray, np.ndarray]:
    """For each tone level, the `variants` glyphs whose coverage is closest to it."""
    tones = np.linspace(0.0, 1.0, LEVELS)
    target = np.minimum(tones, cov.max())
    order = np.argsort(np.abs(cov[None, :] - target[:, None]), axis=1)[:, :variants]
    glyphs = np.array(list(chars), dtype="<U1")
    lut_chars, lut_cov = glyphs[order], cov[order]
    lut_chars[0], lut_cov[0] = " ", 0.0  # pure white is empty
    return lut_chars, lut_cov


class Envelope:
    """Follows a signal: fast attack, slower release."""

    def __init__(self, attack: float, release: float) -> None:
        self.attack, self.release, self.value = attack, release, 0.0

    def __call__(self, x: float, dt: float) -> float:
        rate = self.attack if x > self.value else self.release
        self.value += (x - self.value) * (1.0 - np.exp(-dt * rate))
        return self.value


# -- the design --------------------------------------------------------------------------------
class Design(Visualizer):
    def __init__(
        self,
        image: str = "element.png",
        style: str = "ascii",  # "ascii" or "pixel" (solid grey cells)
        scale: float = 0.95,  # element height as a fraction of the screen
        threshold: float = 0.02,  # darkness below this is blank white
        gamma: float = 1.0,  # >1 lightens mid-tones, <1 darkens them
        charset: str = PRINTABLE,  # glyphs allowed in the ASCII
        variants: int = 3,  # glyphs per tone level that the flicker cycles through
        font: str = DEFAULT_FONT,  # keep equal to [grid] font
        cell_aspect: float = 2.0,  # keep equal to [grid] cell_aspect
        pulse: float = 0.05,  # how much bass scales the element
        ripple: float = 1.0,  # shockwave strength on beats (0 = off)
        bleed: float = 0.6,  # how far loudness pushes the fades outward
        churn: float = 1.0,  # glyph flicker rate
        canvas: bool = True,  # draw the white canvas as flowing ASCII
        density: float = 0.35,  # fraction of canvas cells holding a glyph
        canvas_tone: float = 0.18,  # how grey canvas glyphs are on white (0 = invisible)
        flow: float = 1.0,  # drain speed multiplier (0 = canvas stands still)
        travel: float = 14.0,  # seconds for a glyph to drain from the far edge to the core
        swirl: float = 0.3,  # spiral of the drain (0 = straight in)
        streak: float = 35.0,  # speed (cells/s) above which glyphs stretch into streaks
        trail: int = 4,  # max streak length in cells
        surge: float = 2.0,  # extra pull on big beats
        densify: float = 1.0,  # 0 = random glyphs, 1 = sparse far out -> dense near the core
        spread: float = 0.25,  # variety of glyphs at one distance (fraction of the ramp)
        morph: float = 1.5,  # canvas glyph changes per second far out (0 = fixed characters)
        seed: int = 7,
    ) -> None:
        super().__init__()
        self.source = load_darkness(HERE / image)
        self.style = style
        self.scale, self.threshold, self.gamma = scale, threshold, gamma
        self.cell_aspect = cell_aspect
        self.pulse, self.ripple, self.bleed, self.churn = pulse, ripple, bleed, churn
        self.rng = np.random.default_rng(seed)
        self.charset, self.font, self.variants = charset, font, max(1, variants)
        self.canvas_on, self.canvas_tone = canvas, canvas_tone
        self.flow, self.surge_amount = flow, surge
        self.particles = CanvasFlow(
            self.rng,
            density=density,
            travel=travel,
            swirl=swirl,
            streak=streak,
            trail=trail,
            densify=densify,
            spread=spread,
            morph=morph,
        )
        self.surge = Envelope(attack=40, release=2.5)
        self._lut_key = None

        # pivot: the centre of the solid black core, in source-image pixels
        weight = self.source**6
        ys, xs = np.indices(self.source.shape)
        self.pivot = (float((xs * weight).sum() / weight.sum()),
                      float((ys * weight).sum() / weight.sum()))  # fmt: skip

        self.bass = Envelope(attack=30, release=6)
        self.bass_slow = Envelope(attack=2, release=2)
        self.level = Envelope(attack=10, release=2)
        self.highs = Envelope(attack=20, release=4)
        self.ripples: list[tuple[float, float]] = []  # (start time, strength)
        self.last_beat = -1.0

    def _build_glyphs(self) -> None:
        # Measure glyphs exactly as the window draws them; fall back to an estimate headless.
        key = (self.cell_size, self.coverage is not None)
        if key == self._lut_key:
            return
        if self.coverage is not None:
            cov = self.coverage(self.charset)
        else:
            cov = glyph_coverage(self.charset, self.font, self.cell_aspect)
        self.lut_chars, self.lut_cov = build_lut(self.charset, cov, self.variants)
        # the canvas ramp: charset sorted from lightest to densest ink
        self.particles.set_chars("".join(np.array(list(self.charset))[np.argsort(cov)]))
        self._lut_key = key

    def setup(self, width: int, height: int) -> None:
        super().setup(width, height)
        self._build_glyphs()
        img_h, img_w = self.source.shape
        rows = max(1, min(height, round(height * self.scale)))
        cols = max(1, round(rows * self.cell_aspect * img_w / img_h))
        if cols > width:
            cols = width
            rows = max(1, round(cols * img_h / (img_w * self.cell_aspect)))
        x0, y0 = (width - cols) / 2, (height - rows) / 2

        # pre-blurred map at 2x the element's cell resolution: smooth to sample, no aliasing
        self.map = resample(self.source, rows * 2, cols * 2)
        self.map_scale = (self.map.shape[1] / img_w, self.map.shape[0] / img_h)

        # every screen cell's centre in source-image pixels, relative to the pivot
        cx = (np.arange(width) + 0.5 - x0) / cols * img_w
        cy = (np.arange(height) + 0.5 - y0) / rows * img_h
        gx, gy = np.meshgrid(cx, cy)
        self.dx, self.dy = gx - self.pivot[0], gy - self.pivot[1]
        self.dist = np.hypot(self.dx, self.dy)
        self.img_diag = float(np.hypot(img_w, img_h))
        self.phase = self.rng.random((height, width))
        self.flicker = self.rng.integers(0, self.lut_chars.shape[1], (height, width))

        # the flow works in cell-width units; core size = radius of the solid black area
        px_to_cells = cols / img_w
        pivot_cells = (x0 + self.pivot[0] * px_to_cells,
                       (y0 + self.pivot[1] * rows / img_h) * self.cell_aspect)  # fmt: skip
        r_core = np.sqrt((self.source > 0.85).sum() / np.pi) * px_to_cells
        self.particles.setup(width, height, self.cell_aspect, pivot_cells, r_core)

    # -- audio -------------------------------------------------------------------------------
    def _listen(self, frame: Frame) -> tuple[float, float, float, float]:
        dt = max(frame.dt, 1e-3)
        if frame.audio is None:
            spec, level = np.zeros(32), 0.0
        else:
            spec, level = frame.audio.spectrum(32), frame.audio.level
        bass = self.bass(float(spec[:5].mean()), dt)
        slow = self.bass_slow(bass, dt)
        lvl = self.level(min(1.0, level * 3.0), dt)
        highs = self.highs(float(spec[18:].mean()), dt)
        beat = 0.0
        if bass - slow > 0.12 and frame.t - self.last_beat > 0.25:
            self.last_beat = frame.t
            beat = min(1.0, (bass - slow) * 4)
            if self.ripple > 0:
                self.ripples.append((frame.t, beat))
        return bass, lvl, highs, beat

    def _ripple_offset(self, t: float) -> np.ndarray:
        """Radial displacement (source pixels) from all live shockwaves."""
        offset = np.zeros_like(self.dist)
        speed, width, life = 0.9 * self.img_diag, 0.04 * self.img_diag, 1.2
        alive = []
        for start, strength in self.ripples:
            age = t - start
            if age > life:
                continue
            alive.append((start, strength))
            ring = speed * age
            fade = (1.0 - age / life) ** 2
            amp = 0.05 * self.img_diag * self.ripple * strength * fade
            offset += amp * np.exp(-(((self.dist - ring) / width) ** 2))
        self.ripples = alive
        return offset

    # -- drawing -----------------------------------------------------------------------------
    def draw(self, canvas: Canvas, frame: Frame) -> None:
        bass, lvl, highs, beat = self._listen(frame)

        # sample the image through the pulse + ripple distortion
        s = 1.0 + self.pulse * bass
        factor = 1.0 / s - self._ripple_offset(frame.t) / np.maximum(self.dist, 1e-3)
        sx = (self.pivot[0] + self.dx * factor) * self.map_scale[0]
        sy = (self.pivot[1] + self.dy * factor) * self.map_scale[1]
        d = sample_bilinear(self.map, sx, sy)

        d = 1.0 - (1.0 - d) ** (1.0 + self.bleed * lvl)  # loudness spreads the fades
        d = np.clip(d, 0.0, 1.0) ** self.gamma
        d[d < self.threshold] = 0.0

        if self.style == "pixel":
            bg_lum = 255 * (1.0 - d)
            canvas.bg[...] = np.round(bg_lum).astype(np.uint8)[..., None]
            self._draw_flow(canvas, frame, d, bg_lum, lvl, highs, beat)
            return

        # pick glyphs; the flicker steps through same-density variants, faster with highs
        level = np.round(d * (LEVELS - 1)).astype(np.int32)
        rate = self.churn * (0.3 + 6.0 * highs)
        variant = (self.flicker + np.floor(frame.t * rate + self.phase).astype(np.int64)) % (
            self.lut_chars.shape[1]
        )
        chars = self.lut_chars[level, variant]
        cov = self.lut_cov[level, variant]

        # exact tone: light cells use grey ink on white; past the densest glyph, shade the bg
        ink = np.where(d <= cov, d / np.maximum(cov, 1e-6), 1.0)
        bg = np.where(d > cov, (d - cov) / np.maximum(1.0 - cov, 1e-6), 0.0)
        canvas.chars[...] = chars
        canvas.fg[...] = np.round(255 * (1.0 - ink)).astype(np.uint8)[..., None]
        bg_lum = 255 * (1.0 - bg)
        canvas.bg[...] = np.round(bg_lum).astype(np.uint8)[..., None]
        self._draw_flow(canvas, frame, d, bg_lum, lvl, highs, beat)

    def _draw_flow(self, canvas, frame, d, bg_lum, lvl, highs, beat) -> None:
        """Overlay the ASCII canvas: light grey glyphs on white, turning white over the black."""
        if not self.canvas_on:
            return
        dt = min(frame.dt, 0.1)
        surge = self.surge(beat, max(dt, 1e-3))
        pull = self.flow * (1.0 + 1.5 * lvl + self.surge_amount * surge)
        self.particles.update(dt, pull, morph=1.0 + 3.0 * highs)
        rows, cols, w, glyphs = self.particles.points()
        if not len(w):
            return
        weight = np.zeros(d.shape)
        weight[rows, cols] = w  # weakest first, so the strongest glyph wins each cell
        canvas.chars[rows, cols] = glyphs
        # target ink: light grey on the white paper, rising to white over the black
        target = 255 * (1.0 - (1.0 - np.sqrt(d)) * self.canvas_tone)
        ink = bg_lum + (target - bg_lum) * weight  # weak (dissolving) glyphs melt into the bg
        hit = weight > 0
        canvas.fg[hit] = np.round(ink[hit]).astype(np.uint8)[:, None]
