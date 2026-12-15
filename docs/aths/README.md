# ATHS (the "Element" visualizer)

The design as written in Python (`design.py`, `flow.py`, `design.toml`, `element.png` in the app's
assets) and its porting spec (`PORTING.md`). Aura for Windows implements it in
`desktop/src/ascii.rs`:

- The grid fills the Now playing view at the screen's own pixels: 213 columns across → whole-pixel
  1:2 cells (9 × 18 at 1920 px wide), as many rows as fit; the design lays itself out on that grid
  the way its host would.
- Glyph masks are rendered from the design's font list — Consolas from Windows, else the bundled
  DejaVu Sans Mono (`desktop/assets/ascii/fonts/`) — the way pygame/SDL_ttf renders them, at exactly
  the cell size used, and coverage is measured from those masks.

`check/` runs `design.py` headless (`asciiviz.py` stands in for the host framework) and writes the
fixtures `ascii.rs`'s tests compare against: geometry, the tone table, pixel-style and tone-matched
cells, and the sound analysis (on a stand-in image and the 6 × 12 DejaVu masks).
