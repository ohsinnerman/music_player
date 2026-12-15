"""The white canvas as ASCII, flowing into the black core.

Every canvas glyph is a particle. The whole field drains toward the core with speed ~ 1/r, which
keeps the canvas evenly filled in a steady state (the same number of glyphs cross every circle
around the core each second), and makes glyphs crawl far out and rush in near the core. New
glyphs enter at the outer edge at exactly the rate they drain, so the canvas never empties.

Glyphs are drawn from a ramp sorted light -> dense: far out they are sparse (. ' `), and they
thicken (# @ M W) as they close in on the core. Each glyph also morphs: it keeps re-rolling
its character within its density band, faster the closer it gets.

Positions are in "physical" units: 1 unit = one cell width, a cell is `aspect` units tall.
"""

from __future__ import annotations

import numpy as np

# streak glyph by screen direction (y points down): 0 deg '-', 45 '\', 90 '|', 135 '/'
STREAK_GLYPHS = np.array(["-", "\\", "|", "/"], dtype="<U1")
DEFAULT_CANVAS_CHARS = "".join(chr(c) for c in range(33, 127))


def smoothstep(e0: float, e1: float, x: np.ndarray) -> np.ndarray:
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3 - 2 * t)


class CanvasFlow:
    def __init__(
        self,
        rng: np.random.Generator,
        *,
        density: float = 0.35,  # fraction of canvas cells holding a glyph
        travel: float = 14.0,  # seconds for a glyph to drain from the far edge to the core
        swirl: float = 0.3,  # sideways drift: the drain spirals (0 = straight in)
        streak: float = 35.0,  # speed (cells/s) above which glyphs stretch into streaks
        trail: int = 4,  # max streak length in cells
        densify: float = 1.0,  # 0 = any glyph anywhere, 1 = sparse far out, dense near the core
        spread: float = 0.25,  # width of each density band (fraction of the ramp)
        morph: float = 1.5,  # character changes per second, far out (rises toward the core)
        chars: str = DEFAULT_CANVAS_CHARS,  # sorted light -> dense (see set_chars)
    ) -> None:
        self.rng = rng
        self.density, self.travel, self.swirl = density, max(0.5, travel), swirl
        self.streak, self.trail = streak, max(1, trail)
        self.densify, self.spread, self.morph = densify, spread, morph
        self.set_chars(chars)
        self.jitter = rng.random(4096)  # hash table for per-glyph, per-step re-rolls
        self._next_uid = 0
        self._empty()

    def set_chars(self, chars_light_to_dense: str) -> None:
        self.chars = np.array(list(chars_light_to_dense), dtype="<U1")

    def _empty(self) -> None:
        self.pos = np.zeros((0, 2))
        self.vel = np.zeros((0, 2))
        self.seed = np.zeros(0)  # each glyph's own place on the ramp (used when densify < 1)
        self.uid = np.zeros(0, dtype=np.int64)
        self.tick = np.zeros(0)  # morph clock: the character re-rolls when it passes an integer

    def setup(self, width: int, height: int, aspect: float, pivot: tuple, r_core: float) -> None:
        self.cols, self.rows, self.aspect = width, height, aspect
        self.pivot = np.asarray(pivot, dtype=np.float64)
        self.r_core = max(1.0, r_core)
        self.r_kill = 0.12 * self.r_core
        corners = np.array([[0, 0], [width, 0], [0, height * aspect], [width, height * aspect]])
        self.r_max = float(np.hypot(*(corners - self.pivot).T).max()) + 2.0
        self.rho = self.density / aspect  # glyphs per square unit (a cell is `aspect` units^2)
        self.base_c = self.r_max**2 / (2.0 * self.travel)  # speed = c / r  ->  T = R^2 / 2c
        self._empty()
        # start with a full canvas: uniform density over the whole disc
        n = int(self.rho * np.pi * (self.r_max**2 - self.r_kill**2))
        r = np.sqrt(self.rng.uniform(self.r_kill**2, self.r_max**2, n))
        self._add(r, self.rng.uniform(0, 2 * np.pi, n))

    def _add(self, r: np.ndarray, ang: np.ndarray) -> None:
        pts = self.pivot + np.stack([np.cos(ang), np.sin(ang)], axis=1) * r[:, None]
        self.pos = np.concatenate([self.pos, pts])
        self.vel = np.concatenate([self.vel, np.zeros((len(r), 2))])
        self.seed = np.concatenate([self.seed, self.rng.random(len(r))])
        uid = np.arange(self._next_uid, self._next_uid + len(r))
        self._next_uid += len(r)
        self.uid = np.concatenate([self.uid, uid])
        self.tick = np.concatenate([self.tick, self.rng.random(len(r))])

    def closeness(self, r: np.ndarray) -> np.ndarray:
        """0 at the far edge, 1 at the core's rim."""
        return np.clip((self.r_max - r) / (self.r_max - self.r_core), 0.0, 1.0)

    def update(self, dt: float, pull: float, morph: float = 1.0) -> None:
        """Advance the drain. `pull` scales its speed (1 = calm; music pushes it higher) and
        `morph` scales how fast characters change."""
        if dt > 0 and morph > 0:
            r = np.hypot(*(self.pos - self.pivot).T)
            self.tick += dt * self.morph * morph * (1.0 + 5.0 * self.closeness(r) ** 2)
        if pull <= 0 or dt <= 0:
            self.vel[:] = 0
            return
        c = self.base_c * pull
        # inflow at the rim equals the outflow at the core: rho * v * 2*pi*r = rho * c * 2*pi
        n_new = self.rng.poisson(self.rho * 2 * np.pi * c * dt)
        if n_new:
            depth = self.rng.uniform(0, 1, n_new) * (c / self.r_max) * dt  # spread across the step
            self._add(self.r_max - depth, self.rng.uniform(0, 2 * np.pi, n_new))

        rel = self.pos - self.pivot
        r = np.maximum(np.hypot(rel[:, 0], rel[:, 1]), 1e-6)
        inward = -rel / r[:, None]
        side = np.stack([-inward[:, 1], inward[:, 0]], axis=1)
        speed = np.minimum(c / np.maximum(r, 1.0), 220.0)
        self.vel = (inward + side * self.swirl) * speed[:, None]
        self.pos += self.vel * dt

        keep = np.hypot(*(self.pos - self.pivot).T) > self.r_kill
        self.pos, self.vel = self.pos[keep], self.vel[keep]
        self.seed, self.uid, self.tick = self.seed[keep], self.uid[keep], self.tick[keep]

    def glyphs(self, r: np.ndarray, seed: np.ndarray, uid: np.ndarray, tick: np.ndarray):
        """Each glyph's character: its density band (by distance) plus a re-roll per tick."""
        step = np.floor(tick).astype(np.int64)
        jit = self.jitter[(uid * 7919 + step * 104729) % len(self.jitter)] - 0.5
        place = self.densify * self.closeness(r) + (1.0 - self.densify) * seed
        rank = np.clip(place + self.spread * jit, 0.0, 1.0) * (len(self.chars) - 1)
        return self.chars[np.round(rank).astype(np.int64)]

    def points(self) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
        """(rows, cols, weight 0..1, glyph) per drawn cell, weakest first."""
        # only glyphs on screen (plus a trail's margin) are drawn
        m = self.trail + 1
        x, y = self.pos[:, 0], self.pos[:, 1]
        vis = (x > -m) & (x < self.cols + m) & (y > -m) & (y < self.rows * self.aspect + m)
        pos, vel = self.pos[vis], self.vel[vis]

        r = np.hypot(*(pos - self.pivot).T)
        weight = smoothstep(self.r_kill, 0.85 * self.r_core, r)  # melt into the core
        speed = np.hypot(vel[:, 0], vel[:, 1])
        streaking = speed > self.streak
        head = self.glyphs(r, self.seed[vis], self.uid[vis], self.tick[vis])

        out_x, out_y, out_w, out_g = [pos[:, 0]], [pos[:, 1]], [weight], [head]
        if streaking.any():
            # fast glyphs turn into streaks and leave a trail, longer the faster they go
            sp, vs = speed[streaking], vel[streaking]
            unit = vs / sp[:, None]
            angle = np.arctan2(unit[:, 1], unit[:, 0])
            glyph = STREAK_GLYPHS[np.round(angle / (np.pi / 4)).astype(int) % 4]
            head[streaking] = glyph
            length = np.minimum(self.trail, sp / self.streak)
            k = np.arange(1, self.trail)
            ps = pos[streaking]
            out_x.append((ps[:, None, 0] - unit[:, None, 0] * k).ravel())
            out_y.append((ps[:, None, 1] - unit[:, None, 1] * k).ravel())
            tw = weight[streaking][:, None] * np.clip(1.0 - k / length[:, None], 0.0, 1.0)
            out_w.append(tw.ravel())
            out_g.append(np.repeat(glyph, len(k)))

        cols = np.floor(np.concatenate(out_x)).astype(np.int64)
        rows = np.floor(np.concatenate(out_y) / self.aspect).astype(np.int64)
        w, g = np.concatenate(out_w), np.concatenate(out_g)
        ok = (cols >= 0) & (cols < self.cols) & (rows >= 0) & (rows < self.rows) & (w > 0.02)
        order = np.argsort(w[ok], kind="stable")
        return rows[ok][order], cols[ok][order], w[ok][order], g[ok][order]
