# ATHS: porting spec (Python → Rust + React Native)

This document is a complete, exact specification of the **ATHS** visualizer, written so it can be
re-implemented in a Rust + React Native app and look and behave **the same as the Python original**.

It is self-contained: every formula, constant, ordering rule and framework behaviour that affects the
output is written down here, including the parts that live in the Python host framework (`asciiviz`)
rather than in the ATHS folder. The Python files are the ground truth; when this document and the
code disagree, the code wins (and please flag the discrepancy).

---

## 0. Files you were given

| File | What it is |
|---|---|
| `design.py` | The visualizer: image preprocessing, audio analysis, the black element, tone-matched ASCII, and compositing the flowing canvas. |
| `flow.py` | `CanvasFlow`: the particle simulation that turns the white canvas into ASCII and drains it into the black core. |
| `design.toml` | Frame/grid/audio config and every tunable parameter (`[params]`) with its live value. |
| `element.png` | The source image: a blurry black shape on white paper. 534 × 461 px, RGBA. |
| `track.flac` | Example music (44.1 kHz, stereo, 24-bit, ~201 s). Optional; any audio works. |
| `reference/*.png` | Frames rendered by the Python original (see §13) to compare your port against. |

Things in the Python project you do **not** need to port: hot reload, the design-folder loader,
the CLI, keyboard shortcuts (Space pause, F11 fullscreen, F12 screenshot), the synthetic test signal,
and the built-in demo visualizers.

---

## 1. What it looks like (read this first)

A fixed **16:9 frame** (1280 × 720 reference resolution), white background, covered by a grid of
**213 × 60 monospace character cells** (each cell 6 × 12 px). Everything is drawn as characters with a
per-cell foreground grey and background grey. There are no colours: every value is a grey level.

Two layers, drawn into the same grid every frame:

1. **The black element** (`design.py`): the source image, reproduced in ASCII by tone matching.
   Faint areas use sparse glyphs in light-grey ink; darker areas use denser glyphs and darker ink; past
   the densest glyph the *cell background itself* darkens to black. White fades through sparse ASCII,
   then dense ASCII, into a solid black core. Audio drives it:
   - **bass**: the element breathes (scales around its core).
   - **beats**: shockwave rings ripple outward from the core.
   - **loudness**: the soft fades bleed further out.
   - **highs**: glyphs flicker between characters of the same density.
2. **The flowing ASCII canvas** (`flow.py`): the white paper is itself made of light-grey glyphs, about
   35% of cells filled. The **whole canvas drains into the black core**:
   - Glyphs crawl slowly far away, then accelerate (speed ∝ 1/r), spiralling slightly.
   - They get **denser** (`' . :` far out → `& @ # g` near the core) and keep **morphing** between
     characters, faster as they close in.
   - Near the core they become white directional **streaks** (`- \ | /`) with trails, then dissolve.
   - New glyphs enter from beyond the screen edge at the exact rate others drain, so the canvas stays
     evenly filled forever.
   - Louder music pulls harder; big beats cause a surge.

Look at `reference/04_full_t6_silent.png` and `reference/01_element_only.png` now. They are the target.

---

## 2. Fidelity contract

**Must match exactly** (same formulas, constants, order of operations):
- Grid geometry, the glyph masks and how they're composited, the coverage measurement.
- Image preprocessing, element placement, pivot, sampling.
- All audio analysis (spectrum, envelopes, beat detection) and every audio→visual mapping.
- Particle physics, spawn rate, glyph selection, streaks, dissolve, and the compositing rules.

**Allowed to differ:**
- **Random numbers.** Python uses `numpy.random.default_rng(seed=7)`; you do not need to reproduce
  that stream bit-for-bit. Use any good seeded PRNG (e.g. `rand_pcg`/`rand_xoshiro` seeded with 7) and
  keep the *distributions* identical (uniform, Poisson, integer ranges as specified).
- **Font rasterization details.** You will render glyphs with a different rasterizer. That's fine
  *as long as coverage is measured from your own rendered masks at your own cell size* (§4.3). Tone
  matching then self-corrects. Never hard-code the coverage table. (The measured Consolas values are
  given in §13 only as a sanity check.)
- **Rounding at exact .5.** numpy rounds half-to-even; Rust `f32::round` rounds half away from zero.
  A ±1 grey-level difference on exact halves is invisible. Use `round_ties_even()` if you want it exact.

---

## 3. Frame, grid and timing

### 3.1 Frame & grid (from `design.toml`)

```
frame: width = 1280, height = 720, fps = 60, background = #ffffff
grid:  columns = 213, cell_aspect = 2.0
font:  "consolas,dejavusansmono,menlo,couriernew"   (first available system monospace font)
```

Grid layout (`GridLayout.fit`):

```
cell_w  = max(1, frame_w // columns)            = 1280 // 213 = 6 px
cell_h  = max(1, round(cell_w * cell_aspect))   = 12 px
rows    = max(1, frame_h // cell_h)             = 720 // 12  = 60
grid_w  = columns * cell_w = 1278,  grid_h = rows * cell_h = 720
offset  = ((frame_w - grid_w) // 2, (frame_h - grid_h) // 2) = (1, 0)
```

The grid is drawn centred in the frame and the frame is filled with the background (white) first, so
the 1-px margins are white. On screen, the whole frame is **letterboxed** into the window/view: scale
uniformly to fit, centre it, and fill the rest with black.

**Scaling to other resolutions/devices:** keep the grid at **213 × 60 cells** (that's what the design is
tuned for) and scale the *frame*: render at 1280 × 720 and scale the output, or render at a 16:9
multiple (1920 × 1080 → `columns = 213` gives 9 × 18 px cells, 60 rows). Every simulation quantity
is in cell units, so it is resolution-independent as long as `columns`, `rows` and `cell_aspect` are
unchanged.

### 3.2 The cell buffer ("canvas")

Each frame the visualizer fills three `rows × columns` arrays:
- `chars[row][col]`: one character
- `fg[row][col]`: foreground grey 0..255 (R = G = B)
- `bg[row][col]`: background grey 0..255

Before `draw` each frame the host clears the canvas: `chars = ' '`, `fg = 255`, `bg = background (255)`.
(In ASCII style the element layer overwrites every cell anyway; in pixel style `chars` and `fg` stay
cleared except where canvas glyphs land.)

### 3.3 Time

The host loop, every displayed frame:

```
dt = real seconds since previous frame (frame-capped at fps = 60)
if paused: dt = 0
t += dt                          // t = seconds since start, accumulated, NOT wall clock
audio = latest 2048 mono samples (§5.1)
draw(canvas, t, dt, audio)
rasterize(canvas) -> frame image -> letterbox to screen
```

The visualizer itself clamps dt where noted: audio envelopes use `max(dt, 1e-3)`; the flow uses
`min(dt, 0.1)`.

---

## 4. Glyphs and rasterization

### 4.1 Font size

Use the **largest font size whose line height ≤ `cell_h`** (12 px). Python: start at size = cell_h
and decrement until `font.get_height() <= cell_h`. With Consolas this gives a 12 px line height.

**Recommendation:** bundle a monospace `.ttf` in the app (e.g. DejaVu Sans Mono or JetBrains Mono)
rather than depending on system fonts. On mobile there is no Consolas. The Python side can load the
same `.ttf` (`font = "MyFont.ttf"` in `[grid]`, file placed in the ATHS folder), so both
implementations use the same font.

### 4.2 Glyph mask (atlas)

For each character, an 8-bit alpha mask of exactly `cell_w × cell_h` pixels:

1. Render the character anti-aliased, white, with the chosen font. The rendered bitmap is the glyph's
   advance width × the font's line height (pygame `font.render`, i.e. the full line box including
   ascent/descent, *not* a tight bounding box).
2. **Centre** that bitmap in the cell: `dx = (cell_w - glyph_w) // 2`, `dy = (cell_h - glyph_h) // 2`
   (floor division, can be negative), and **clip** whatever overhangs.
3. `' '` is an all-zero mask.

(Python also draws Unicode block characters procedurally. ATHS never uses them, so you can skip it.)

### 4.3 Coverage (critical for tone matching)

```
coverage(ch) = sum(mask[ch]) / (cell_w * cell_h * 255)        // 0..1
```

Measured on **the exact masks you draw with**, at the exact cell size. ATHS uses it in two places:
the element's tone LUT (§7.4) and the canvas density ramp (§8.5). At 6 × 12 px with Consolas, the
densest printable glyph (`g`) covers ≈ 0.33 of its cell.

The charset is **printable ASCII 33..126** (94 characters, no space): `!"#$%&'()*+,-./0-9:;<=>?@A-Z[\]^_`a-z{|}~`.

### 4.4 Compositing (per pixel)

For each cell, for each pixel inside it:

```
a = mask[char][px] / 255
pixel = bg + (fg - bg) * a          // all channels identical (grey)
```

Python implements it as: per-cell fg/bg → tiny `columns × rows` images → nearest-neighbour scale to
grid size → glyph masks become the fg image's alpha → one alpha blit over bg. The result is the
formula above. Implement it however is fastest on your side (see §12 for a GPU approach).

---

## 5. Audio analysis

### 5.1 The sample window

- Decode/play the audio normally. Tap the **exact samples being sent to the output**, downmix to
  mono by **averaging channels**, and push them into a ring buffer of the **latest 2048 samples**
  (float32, −1..1). The buffer starts as zeros.
- Each visual frame, read the whole ring buffer oldest → newest. That's the `AudioFrame`.
- Sample rate is the file's (44100 for the given track). Keep the window at 2048 samples whatever
  the rate; the band edges are in Hz, so the spectrum adapts.
- The track loops when it ends.
- If there is no audio at all, the design treats spectrum = 32 zeros and level = 0.

Keep the tap close to what's actually audible (low latency), otherwise the visuals drift ahead of
the sound. Python taps inside the output callback.

### 5.2 Level (RMS)

```
level = sqrt(mean(samples^2))          // in f64; 0 if no samples
```

### 5.3 Spectrum: 32 log bands, 0..1

```
fn spectrum(samples, sr, bands = 32, fmin = 40, fmax = 16000, floor_db = -60):
    n = len(samples)                                   // 2048
    if n < 2: return zeros(bands)
    w[i] = 0.5 - 0.5*cos(2π i / (n-1))                 // numpy.hanning (symmetric Hann)
    mag  = |rfft(samples * w)| / (n * 0.25)            // n/2+1 bins
    freqs[k] = k * sr / n
    edges = geomspace(fmin, min(fmax, sr/2), bands+1)  // log-spaced, 33 edges
    idx[j] = clamp(searchsorted_left(freqs, edges[j]), 0, len(mag)-1)
    for i in 0..bands:
        lo = idx[i];  hi = max(idx[i+1], idx[i] + 1)
        raw[i] = max(mag[lo..hi])                      // half-open range; PEAK, not mean
    db  = 20*log10(raw + 1e-12)
    out = clamp((db - floor_db) / -floor_db, 0, 1)     // -60 dB -> 0, 0 dBFS -> 1
```

`searchsorted_left(a, v)` = first index `k` with `a[k] >= v`. `geomspace(a, b, n)` =
`a * (b/a)^(i/(n-1))` for i in 0..n.

### 5.4 Envelope follower

Used everywhere for smoothing: fast attack, slower release, frame-rate independent.

```
struct Envelope { attack, release, value = 0 }
fn step(x, dt):
    rate = if x > value { attack } else { release }
    value += (x - value) * (1 - exp(-dt * rate))
    return value
```

### 5.5 Features & beat detection (`Design._listen`, once per frame)

```
dt    = max(frame.dt, 1e-3)
spec  = spectrum(32)            (zeros if no audio)
bass  = env_bass .step(mean(spec[0..5]),  dt)       // Envelope(attack 30, release 6)
slow  = env_slow .step(bass,               dt)      // Envelope(2, 2)
lvl   = env_level.step(min(1, level * 3),  dt)      // Envelope(10, 2)
highs = env_highs.step(mean(spec[18..32]), dt)      // Envelope(20, 4)
beat  = 0
if bass - slow > 0.12 and t - last_beat > 0.25:
    last_beat = t                                    // initial last_beat = -1
    beat = min(1, (bass - slow) * 4)
    if ripple > 0: ripples.push((t, beat))           // start time, strength
return (bass, lvl, highs, beat)
```

Order matters: `slow` is updated with the *new* `bass`.

---

## 6. Image preprocessing (once, at load)

### 6.1 Darkness map: `load_darkness(element.png)`

```
lum   = (R + G + B) / 3 / 255                 // plain mean, NOT perceptual weights
if image has alpha:
    a   = A / 255
    lum = lum * a + (1 - a)                   // composite over white
dark  = 1 - lum                               // (h, w), 0 = white, 1 = black
border = concat(dark[0..8, :], dark[h-8..h, :], dark[:, 0..8], dark[:, w-8..w])   // corners counted twice
paper  = percentile(border, 75)               // numpy linear interpolation; ≈ 0.0549 for element.png
source = clamp((dark - paper) / (1 - paper), 0, 1)   // the paper becomes exactly 0
```

Result: `source`, shape (461, 534), values 0..1.

### 6.2 Pivot: the centre of the solid core

```
wgt   = source^6
pivot = ( Σ x·wgt / Σ wgt ,  Σ y·wgt / Σ wgt )   // x, y = integer pixel indices (column, row)
```
≈ (303.88, 222.42) source px for `element.png`.

### 6.3 Element placement in the grid (`setup(width=213, height=60)`)

```
img_h, img_w = 461, 534
rows_e = max(1, min(H, round(H * scale)))                       // scale = 0.95 -> 57
cols_e = max(1, round(rows_e * cell_aspect * img_w / img_h))     // -> 132
if cols_e > W: cols_e = W; rows_e = max(1, round(cols_e * img_h / (img_w * cell_aspect)))
x0 = (W - cols_e) / 2       // float: 40.5
y0 = (H - rows_e) / 2       // float: 1.5
```

### 6.4 Pre-blurred sampling map

```
map = resample(source, rows_e * 2, cols_e * 2)       // (114, 264): 2× the element's cell resolution
map_scale = (map_w / img_w, map_h / img_h)

fn resample(img, rows, cols):                       // area average
    rows = min(rows, h); cols = min(cols, w)
    ys = floor(linspace(0, h, rows+1)); xs = floor(linspace(0, w, cols+1))   // integer edges
    out[r][c] = mean(img[ys[r]..ys[r+1], xs[c]..xs[c+1]])
```

### 6.5 Per-cell geometry (precomputed, `rows × cols`)

```
cx[col] = (col + 0.5 - x0) / cols_e * img_w      // cell centre in source-image px
cy[row] = (row + 0.5 - y0) / rows_e * img_h
dx = cx - pivot.x;  dy = cy - pivot.y;  dist = hypot(dx, dy)
img_diag = hypot(img_w, img_h)                    // ≈ 705.4
phase[row][col]   = uniform(0, 1)
flicker[row][col] = uniform integer in [0, variants)      // variants = 3
```

### 6.6 Bilinear sampling (`sample_bilinear`)

Samples `map` at float pixel coordinates where map pixel `i` covers `[i, i+1)`; **outside the map is 0
(white)**:

```
p  = map padded by 1 pixel of zeros on every side      // (h+2, w+2)
x' = clamp(x + 0.5, 0, w + 1);   y' = clamp(y + 0.5, 0, h + 1)
x0 = min(floor(x'), w);          y0 = min(floor(y'), h)
fx = x' - x0;  fy = y' - y0
top = p[y0][x0]*(1-fx) + p[y0][x0+1]*fx
bot = p[y0+1][x0]*(1-fx) + p[y0+1][x0+1]*fx
value = top*(1-fy) + bot*fy
```

---

## 7. Layer 1: the black element (`Design.draw`, every frame)

### 7.1 Distortion (pulse + ripples) and sampling

```
(bass, lvl, highs, beat) = listen(frame)
s      = 1 + pulse * bass
factor = 1/s - ripple_offset(t) / max(dist, 1e-3)          // per cell
sx = (pivot.x + dx * factor) * map_scale.x
sy = (pivot.y + dy * factor) * map_scale.y
d  = sample_bilinear(map, sx, sy)                           // per-cell darkness 0..1
```

Sampling closer to the pivot (factor < 1) magnifies, so bass makes the element *grow*. A ripple
pushes the sample point inward along a ring, so the ring shows as an outward bulge.

### 7.2 Ripples (`_ripple_offset`)

```
speed = 0.9 * img_diag      // source px per second
width = 0.04 * img_diag
life  = 1.2 s
offset = zeros(rows, cols)
for (start, strength) in ripples:
    age = t - start
    if age > life: drop it; continue
    ring = speed * age
    fade = (1 - age/life)^2
    amp  = 0.05 * img_diag * ripple * strength * fade
    offset += amp * exp(-((dist - ring) / width)^2)
```

### 7.3 Bleed, gamma, threshold

```
d = 1 - (1 - d)^(1 + bleed * lvl)        // loudness pushes the fades outward
d = clamp(d, 0, 1)^gamma
d[d < threshold] = 0
```

### 7.4 Glyph LUT (built once, after coverage is known)

```
LEVELS = 96, variants = 3
tones[k]  = k / 95                                    // k in 0..96
target[k] = min(tones[k], max(coverage))              // can't exceed the densest glyph
for each k: the `variants` glyphs with smallest |coverage - target[k]|, closest first
            -> lut_chars[k][0..3], lut_cov[k][0..3]
lut_chars[0] = [' ',' ',' '], lut_cov[0] = [0,0,0]   // pure white is empty
```

Python uses `argsort` (not stable) for the "closest" ordering. A stable sort with ties broken by
charset order is fine.

### 7.5 Glyph choice and exact tone (ASCII style)

```
level   = round(d * 95)
rate    = churn * (0.3 + 6 * highs)                              // flicker speed
variant = (flicker + floor(t * rate + phase)) mod variants
ch      = lut_chars[level][variant]
cov     = lut_cov[level][variant]

// exact tone: light cells use grey ink on white; past the densest glyph, darken the background
ink = if d <= cov { d / max(cov, 1e-6) } else { 1 }
bgd = if d >  cov { (d - cov) / max(1 - cov, 1e-6) } else { 0 }

chars = ch
fg    = round(255 * (1 - ink))
bg_lum = 255 * (1 - bgd)          // keep the float: the canvas layer uses it
bg    = round(bg_lum)
```

Why this works: perceived darkness of a cell ≈ `ink·cov + bgd·(1−cov)` (glyph ink over background).
For `d ≤ cov` the ink grey is chosen so `ink·cov = d`; for `d > cov` the glyph is solid black and the
background supplies the rest. Pure black cells (`d = 1`) end up as a black background with black ink.

### 7.6 Pixel style (`style = "pixel"`, alternative, not the default)

```
bg_lum = 255 * (1 - d);  bg = round(bg_lum)     // solid grey cells, chars/fg left cleared
```
then the canvas layer (§8) is drawn on top exactly the same way.

---

## 8. Layer 2: the flowing ASCII canvas (`flow.py` + `Design._draw_flow`)

### 8.1 Coordinate system

The simulation works in **physical units**: `1 unit = one cell width`, a cell is `aspect` (2.0) units
tall. So x ∈ [0, 213), y ∈ [0, 60 · 2 = 120). Converting a particle to a cell:
`col = floor(x)`, `row = floor(y / aspect)`. This keeps motion isotropic on screen (1 unit = 6 px
both ways).

### 8.2 Particle state

Per particle: `pos (x, y)`, `vel (vx, vy)`, `seed ∈ [0,1)`, `uid` (unique, increasing integer from 0),
`tick` (morph clock, starts at uniform [0,1)).
Global: `jitter[4096]`, uniform [0,1), generated once at construction.

### 8.3 Setup (`CanvasFlow.setup`)

Inputs from `Design.setup`:
```
px_to_cells = cols_e / img_w
pivot_c = ( x0 + pivot.x * px_to_cells ,  (y0 + pivot.y * rows_e / img_h) * aspect )   // ≈ (115.62, 58.00)
r_core  = sqrt(count(source > 0.85) / π) * px_to_cells                                 // ≈ 29.55 units
```
(r_core = radius of a disc with the same area as the solid-black region.)

Then:
```
r_core = max(1, r_core)
r_kill = 0.12 * r_core                                        // ≈ 3.55: particles die here
corners = (0,0), (W,0), (0,H*aspect), (W,H*aspect)
r_max  = max distance from pivot_c to a corner + 2            // ≈ 133.19: the spawn rim, just off-screen
rho    = density / aspect                                     // particles per unit² (0.175)
base_c = r_max^2 / (2 * travel)                               // ≈ 633.57

// start full: uniform density over the annulus r_kill..r_max
n = int(rho * π * (r_max^2 - r_kill^2))                       // ≈ 9746
r = sqrt(uniform(r_kill^2, r_max^2))       (n samples)        // sqrt => uniform over AREA
θ = uniform(0, 2π)
add particles at pivot_c + r * (cos θ, sin θ)
```

### 8.4 Physics: why speed = c / r

With radial speed `v(r) = c / r`, the flux through every circle is `ρ · v · 2πr = 2πρc`, the same at
all radii. So a uniform density stays uniform while everything drains, and glyphs crawl at the edge
and rush in at the core. A glyph from the rim reaches the centre in `T = r_max² / (2c)`, which is
where `base_c = r_max² / (2·travel)` comes from.

### 8.5 Update (`CanvasFlow.update(dt, pull, morph_mult)`), every frame, in this order

Called from `_draw_flow`:
```
dt    = min(frame.dt, 0.1)
surge = env_surge.step(beat, max(dt, 1e-3))                   // Envelope(attack 40, release 2.5)
pull  = flow * (1 + 1.5 * lvl + surge_amount * surge)        // surge_amount = param `surge` (2.0)
update(dt, pull, morph_mult = 1 + 3 * highs)
```

Inside `update`:
```
closeness(r) = clamp((r_max - r) / (r_max - r_core), 0, 1)   // 0 at the rim, 1 at the core edge

// 1. morph clock (runs even when the flow is frozen)
if dt > 0 and morph_mult > 0:
    for each particle: r = |pos - pivot_c|
        tick += dt * morph * morph_mult * (1 + 5 * closeness(r)^2)

// 2. frozen?
if pull <= 0 or dt <= 0: vel = 0; return

c = base_c * pull

// 3. spawn at the rim: inflow equals outflow
n_new = Poisson(rho * 2π * c * dt)
for each new: depth = uniform(0,1) * (c / r_max) * dt         // spread across the step
              add particle at radius (r_max - depth), angle uniform(0, 2π)
              (seed = uniform, uid = next, tick = uniform(0,1), vel = 0)

// 4. move ALL particles (new ones included)
for each particle:
    rel    = pos - pivot_c
    r      = max(|rel|, 1e-6)
    inward = -rel / r
    side   = (-inward.y, inward.x)                            // perpendicular: the swirl direction
    speed  = min(c / max(r, 1), 220)
    vel    = (inward + side * swirl) * speed
    pos   += vel * dt

// 5. kill
remove particles with |pos - pivot_c| <= r_kill
```

Note `|vel| = speed · sqrt(1 + swirl²)`, which is what the streak test (§8.7) compares against.

### 8.6 Glyph choice: density ramp + morph (`CanvasFlow.glyphs`)

The **ramp** is the charset sorted by measured coverage, lightest → densest (`set_chars`, built in
`_build_glyphs` from the same coverage as §4.3). `N = 94`.

```
step  = floor(tick)
jit   = jitter[(uid * 7919 + step * 104729) mod 4096] - 0.5          // re-rolls when tick crosses an integer
place = densify * closeness(r) + (1 - densify) * seed
rank  = clamp(place + spread * jit, 0, 1) * (N - 1)
glyph = ramp[round(rank)]
```

So a glyph's character is set by its distance (sparse far out, dense near the core) plus a
per-particle random offset of ±spread/2, and that offset re-rolls every time its morph clock ticks
over. Use `i64` for the hash (uid grows without bound) and a non-negative modulo.

### 8.7 Emitting cells (`CanvasFlow.points`)

```
m   = trail + 1
visible = particles with -m < x < W + m  and  -m < y < H*aspect + m

for each visible particle:
    r      = |pos - pivot_c|
    weight = smoothstep(r_kill, 0.85 * r_core, r)    // 0 at r_kill -> 1 at 0.85·r_core: melts into the core
    head   = glyphs(...)                             // §8.6
    speed  = |vel|
    if speed > streak:                               // streak = 35 units/s
        unit  = vel / speed
        angle = atan2(unit.y, unit.x)                // y points DOWN
        sg    = STREAK[ round(angle / (π/4)) mod 4 ] // STREAK = ['-', '\\', '|', '/'], Euclidean mod
        head  = sg
        length = min(trail, speed / streak)
        for k in 1 .. trail-1:                       // trail = 4 -> k = 1, 2, 3
            emit cell at (pos - unit * k), weight * clamp(1 - k/length, 0, 1), glyph sg
    emit cell at pos, weight, head

smoothstep(e0, e1, x) = t*t*(3 - 2t),  t = clamp((x - e0)/(e1 - e0), 0, 1)
```

For every emitted point: `col = floor(x)`, `row = floor(y / aspect)`. Drop points outside the grid or
with `w <= 0.02`. Then **stable-sort all points by weight ascending** and write them in that order, so
where several land in one cell **the strongest (last written) wins**.

### 8.8 Compositing the canvas onto the cell buffer (`Design._draw_flow`)

`d` and `bg_lum` are the per-cell values from the element layer this frame (§7.3 / §7.5, `d` after the
threshold).

```
weight = zeros(rows, cols)
for (row, col, w, g) in points (weakest first):
    weight[row][col] = w
    chars[row][col]  = g
target = 255 * (1 - (1 - sqrt(d)) * canvas_tone)      // per cell
for cells with weight > 0:
    fg = round(bg_lum + (target - bg_lum) * weight)
// bg is NOT changed
```

What this does:
- On white paper (`d = 0`): `target = 255·(1 − 0.18) ≈ 209`, so light-grey glyphs.
- Over the black (`d → 1`): `target → 255`, so the glyphs turn **white** over the dark core.
- A dissolving glyph (small weight) blends toward the background grey, so it melts away.
- Canvas glyphs **replace** the element's glyph in that cell (the element's background stays).

---

## 9. Per-frame pipeline, end to end

```
frame(t, dt, audio):
    canvas.clear(' ', fg 255, bg 255)
    (bass, lvl, highs, beat) = listen(audio, t, dt)                 §5.5
    d       = sample element through pulse+ripple distortion        §7.1–7.2
    d       = bleed / gamma / threshold                             §7.3
    chars, fg, bg, bg_lum = tone-matched ASCII                      §7.5  (or pixel style §7.6)
    if canvas:
        surge = env_surge(beat);  pull = ...;  flow.update(...)     §8.5
        points = flow.points()                                      §8.6–8.7
        overlay chars + fg                                          §8.8
    rasterize: grid over white frame -> letterbox                   §3.1, §4.4
```

---

## 10. Parameters (`[params]` in `design.toml`)

All defaults in code equal the TOML values below. Expose them as a config struct; ideally keep
loading them from the same TOML so tuning carries over.

| Param | Value | Meaning |
|---|---|---|
| `image` | `"element.png"` | Source image. |
| `style` | `"ascii"` | `"ascii"` or `"pixel"` (solid grey cells). |
| `scale` | 0.95 | Element height as a fraction of the grid height. |
| `threshold` | 0.02 | Darkness below this is blank white. |
| `gamma` | 1.0 | >1 lightens mid-tones, <1 darkens. |
| `charset` | printable 33..126 | Glyphs used by both layers. |
| `variants` | 3 | Glyphs per tone level that the flicker cycles through. |
| `pulse` | 0.05 | Bass scaling of the element. |
| `ripple` | 1.0 | Beat shockwave strength (0 = off). |
| `bleed` | 0.6 | How far loudness pushes the fades out. |
| `churn` | 1.0 | Element glyph flicker rate. |
| `canvas` | true | Draw the flowing ASCII canvas. |
| `density` | 0.35 | Fraction of canvas cells holding a glyph. |
| `canvas_tone` | 0.18 | Greyness of canvas glyphs on white (0 = invisible, 1 = black). |
| `flow` | 1.0 | Drain speed multiplier (0 = frozen). |
| `travel` | 14.0 | Seconds for a glyph to drain from the rim to the core (min 0.5). |
| `swirl` | 0.3 | Spiral of the drain (0 = straight in). |
| `streak` | 35.0 | Speed (units/s) above which glyphs become streaks. |
| `trail` | 4 | Max streak length in cells (min 1). |
| `surge` | 2.0 | Extra pull on big beats. |
| `densify` | 1.0 | 0 = random glyphs, 1 = sparse far out → dense near the core. |
| `spread` | 0.25 | Glyph variety at one distance (fraction of the ramp). |
| `morph` | 1.5 | Canvas glyph changes/second far out (faster near the core and with highs). |
| `seed` | 7 | RNG seed. |

(`font` and `cell_aspect` params exist only for a headless fallback in Python. In your port they are
the grid's font and aspect.)

## 11. Hidden constants (not in the TOML, but part of the look)

| Where | Constant |
|---|---|
| Tone LUT | `LEVELS = 96` |
| Paper detection | 8 px border, 75th percentile |
| Pivot | weights = `source^6` |
| Sampling map | 2× element cell resolution, area-averaged |
| Core size | `source > 0.85` |
| Audio | window 2048, Hann, `/ (n·0.25)`, 32 bands, 40–16000 Hz, floor −60 dB |
| Bands | bass = bands 0–4, highs = bands 18–31 |
| Envelopes (attack, release) | bass (30, 6), slow (2, 2), level (10, 2), highs (20, 4), surge (40, 2.5) |
| Level | `min(1, rms·3)` |
| Beat | `bass − slow > 0.12`, ≥ 0.25 s apart, strength `min(1, (bass−slow)·4)` |
| Ripple | speed 0.9·diag/s, width 0.04·diag, life 1.2 s, amp 0.05·diag, fade `(1−age/life)²` |
| Element flicker | rate `churn·(0.3 + 6·highs)` |
| Flow pull | `flow·(1 + 1.5·lvl + surge·surgeEnv)`, dt clamp 0.1 s |
| Morph | `morph·(1 + 3·highs)·(1 + 5·closeness²)` |
| Flow geometry | r_kill 0.12·r_core, rim = farthest corner + 2, speed cap 220 units/s, dissolve to 0.85·r_core |
| Emission | cutoff weight 0.02, cull margin trail + 1 |
| Hash | table 4096, primes 7919 and 104729 |
| Canvas ink | `255·(1 − (1 − √d)·canvas_tone)` |

---

## 12. Architecture recommendations for Rust + React Native

These are suggestions; fit them to the app's existing structure.

**Put all simulation in Rust.** Per frame the work is ~12.8k cells plus ~10k particles (≈ 9.7k exist,
roughly half on-screen), plus a 2048-point FFT. That's trivial in Rust (well under 1 ms single-threaded
with plain loops; `rustfft` or `realfft` for the FFT). Keep JS out of the per-frame path.

**Output of the core per frame:** three `u8` buffers of `rows × cols` (213 × 60 = 12,780 bytes each):
`glyph_index` (into the atlas, 0 = space), `fg`, `bg`. Pass them via JSI / a shared `ArrayBuffer`,
not JSON over the bridge.

**Rendering, best option (GPU):** one full-screen pass in a shader (Skia `RuntimeEffect` via
`@shopify/react-native-skia`, or wgpu/Metal/GL if the Rust side owns a surface):
- Atlas texture: all glyph masks (A8), laid out in a grid, rendered once at startup from the bundled
  font with the exact centring/clipping of §4.2.
- Per frame, upload three tiny 213 × 60 textures (glyph, fg, bg) with nearest sampling.
- Fragment: `cell = floor(p / cell_px)`, `local = p − cell·cell_px`, fetch glyph/fg/bg for the cell,
  `a = atlas[glyph][local]`, `out = bg + (fg − bg)·a`.
- Render at the 1278 × 720 grid size (or an integer multiple) and letterbox. Don't let the GPU resample
  glyphs at non-integer scales if you want it crisp.

**Rendering, simple option (CPU):** composite into an RGBA buffer in Rust (1280 × 720 × 4 ≈ 3.7 MB)
and hand it to Skia as an image each frame. That's fine on desktop-class hardware but heavier on
mobile.

**Coverage must come from the same masks the renderer uses**, so build the atlas in Rust (e.g.
`fontdue`/`ab_glyph`/`swash` with the bundled TTF), measure coverage from it, and upload the same masks
to the GPU.

**Audio:** you need the PCM of what's actually playing. On mobile, decode the FLAC yourself (e.g.
Symphonia in Rust) and play it through a low-latency output (`cpal`/oboe/AVAudioEngine), tapping
samples in the output callback into a lock-free ring buffer (§5.1). Platform players that don't expose
PCM won't work for this. Mic input is the same pipeline with an input stream.

**Frame pacing:** drive from the display link (`requestAnimationFrame`/CADisplayLink/Choreographer),
compute `dt` from real time, accumulate `t`, pause = `dt = 0`.

---

## 13. Verification

### 13.1 Reference values (1280 × 720, 213 columns, `element.png`)

| Quantity | Value |
|---|---|
| cell | 6 × 12 px, grid 213 × 60, offset (1, 0) |
| source image | 461 rows × 534 cols |
| paper level | 0.0549 |
| pivot (source px) | (303.88, 222.42) |
| element in cells | rows_e 57, cols_e 132, x0 40.5, y0 1.5 |
| sampling map | 114 × 264 |
| fraction of `source > 0.85` | 0.1823 |
| pivot_c (units) | (115.62, 58.00) |
| r_core / r_kill / r_max | 29.55 / 3.55 / 133.19 |
| rho / base_c | 0.175 / 633.57 |
| initial particles | ≈ 9,746 |
| densest glyph coverage (Consolas 12 px) | 0.330 (`g`) |
| LUT row 95 (Consolas) | `g @ &` (cov 0.330, 0.289, 0.271) |
| LUT row 10 (Consolas) | `/ T 7` (cov 0.107, 0.104, 0.107) |

Canvas ramp (Consolas, light → dense). Yours will differ slightly with another font:
```
`'.-":^_,~!T/7\*?;><+()=J|CZrFv][LlI{cf}Yiz35yS1xtj2PsEMVnUouKOGwDkAh4XHW96emdbaN$qR%p08BQ#&@g
```

### 13.2 Reference frames (`reference/`)

Rendered by the Python original **with no audio** (silent: all envelopes 0, no beats), stepping at
60 fps (`dt = 1/60`):

| File | What |
|---|---|
| `01_element_only.png` | `canvas = false`, t = 0. The pure tone-matched element. Should match closely (no randomness beyond flicker variants). |
| `02_pixel_style.png` | `canvas = false, style = "pixel"`, t = 0. The raw darkness field; compare pixel values. |
| `03_full_t0.png` | Full design at t = 0: the canvas freshly filled (random positions differ from yours). |
| `04_full_t6_silent.png` | Full design after 6 s of silent flow: streaks and densification near the core. |

For 03/04, compare *character* (density, grey levels, ramp, streaks), not exact positions.

To make more, in the Python project: `asciiviz still ATHS --time 6 --out x.png` (that uses a
synthetic kick/bass test signal, not silence) or `asciiviz run ATHS` and press **F12** to screenshot
the live window into `ATHS/captures/`.

### 13.3 Checklist / common porting mistakes

- [ ] Coverage measured from **your** masks at **your** cell size, not hard-coded.
- [ ] Glyph bitmap is the full line box, **centred and clipped** in the cell (§4.2), not baseline-aligned
      into a tight box.
- [ ] Darkness uses the plain RGB mean and alpha-over-white, and subtracts the paper level.
- [ ] Bilinear sampling treats outside the map as **0** and uses the +0.5 / pad-by-1 convention.
- [ ] `ink`/`bgd` split exactly as §7.5. Dark areas must have a black **background**, not just black ink.
- [ ] Spectrum uses the **max** within each band, symmetric Hann, `/(n·0.25)`, `-60 dB` floor.
- [ ] `slow` envelope follows the already-updated `bass`; beat refractory 0.25 s.
- [ ] Particle y is in **aspect units** (×2); `row = floor(y / aspect)`. Trails step 1 *unit*
      (= 1 cell horizontally, ½ cell vertically).
- [ ] Spawned particles move in the same step they spawn; kill happens after moving.
- [ ] Morph tick advances even when `pull = 0`.
- [ ] Streak glyph index uses **Euclidean** modulo (`rem_euclid(4)`); angles are with y pointing down.
- [ ] Points written **weakest first** so the strongest wins a cell; canvas never changes `bg`.
- [ ] Canvas target uses `sqrt(d)` of the post-threshold `d`; glyphs over black come out white.
- [ ] dt clamps: `max(dt, 1e-3)` for envelopes, `min(dt, 0.1)` for the flow.
- [ ] 60 fps target. In Python, the full design runs at ~80 fps at 1280 × 720, so performance should
      not be a reason to simplify anything.
