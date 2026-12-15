# ATHS (the "Element" visualizer)

The design as written in Python (`design.py`, `flow.py`, `design.toml`) and its porting spec
(`PORTING.md`). Aura implements it twice:

- Windows: `desktop/src/ascii.rs` — 16:9 frame, 213 × 60 cells.
- Phone: `mobile/src/components/player/viz/ascii/` (TS engine + SkSL compositor) and
  `mobile/modules/aura-audio-route/android/…/Aths.kt` (the sound analysis) — 9:16 frame, 120 × 106
  cells, the same cell size relative to the frame's short side.

`check/` runs `design.py` headless (`asciiviz.py` stands in for the host framework) and writes the
fixtures the ports' tests compare against: geometry, the tone table, pixel-style and tone-matched
cells, and the sound analysis. They use Aura's stand-in image, not the album artwork (which isn't in
the repo: pick it in the app with **Choose image**).

The glyph masks come from `desktop/assets/ascii/gen.py` (DejaVu Sans Mono at 6 × 12, 9 × 18 and
12 × 24 px cells). Both apps measure coverage from those masks, so the tone matching is exact for
the font they draw with; the Python original used Consolas, so individual characters differ
while the tones match (per-cell mean darkness within 0.1 grey levels of `reference/01`).
