/**
 * The Element scene on the GPU (SkSL): for every pixel, its cell's element darkness — sampled
 * through the bass pulse and the beat ripples, with bleed, gamma and threshold (PORTING.md §7.1–7.3)
 * — the tone-matched glyph and greys (§7.5, or pixel style §7.6), the canvas glyph that landed in
 * the cell (§8.8), and the composite pixel = bg + (fg − bg) · mask (§4.4). The same maths as
 * cellsCpu() in core.ts, which the tests check against the Python original.
 *
 * The 9:16 frame is letterboxed into the view (black around it); the grid sits in the frame on
 * white paper.
 *
 * Children (data textures are opaque, read with nearest sampling; bytes = round(v · 255)):
 *   map    — the pre-blurred darkness map, mapSize: R·256 + G = darkness · 65535
 *   cells  — cols × rows: R·256 + G = flicker phase · 65535, B = flicker variant
 *   lut    — LEVELS × variants: R = glyph (255 = blank), G·256 + B = coverage · 65535
 *   flow   — cols × rows: R = canvas glyph (255 = none), G·256 + B = weight · 65535
 *   atlas  — glyph masks, white with alpha (16 slots across, (cw + 2) × (ch + 2) each)
 */
export const ASCII_SKSL = String.raw`
uniform shader map;
uniform shader cells;
uniform shader lut;
uniform shader flow;
uniform shader atlas;

uniform float2 origin;     // frame's top-left in the view
uniform float scale;       // view units per frame pixel
uniform float2 frame;      // frame size, frame pixels
uniform float2 cell;       // cell size, frame pixels
uniform float2 gridOff;    // grid offset in the frame
uniform float2 grid;       // cols, rows
uniform float4 place;      // x0, y0, colsE, rowsE
uniform float2 img;        // source image size (px)
uniform float2 pivot;      // core centre (source px)
uniform float2 mapSize;
uniform float2 mapScale;
uniform float rwidth;      // ripple width (source px)
uniform float2 rip[8];     // live ripples: (ring radius, amplitude)
uniform float t;
uniform float bass;
uniform float level;
uniform float rate;        // flicker rate: churn · (0.3 + 6 · highs)
uniform float pulse;
uniform float bleed;
uniform float gamma;
uniform float threshold;
uniform float canvasTone;
uniform float variants;
uniform float pixelStyle;

float byte(half v) { return floor(float(v) * 255.0 + 0.5); }
float word(half hi, half lo) { return (byte(hi) * 256.0 + byte(lo)) / 65535.0; }
float rint(float x) {
  float r = floor(x + 0.5);
  return (r - x == 0.5 && mod(r, 2.0) == 1.0) ? r - 1.0 : r;
}

// map pixel i covers [i, i+1); padded by one zero pixel each side (indices 1..w are the map)
float mapAt(float xi, float yi) {
  if (xi < 1.0 || yi < 1.0 || xi > mapSize.x || yi > mapSize.y) return 0.0;
  half4 m = map.eval(float2(xi - 0.5, yi - 0.5));
  return word(m.r, m.g);
}

float bilinear(float x, float y) {
  x = clamp(x + 0.5, 0.0, mapSize.x + 1.0);
  y = clamp(y + 0.5, 0.0, mapSize.y + 1.0);
  float x0 = min(floor(x), mapSize.x);
  float y0 = min(floor(y), mapSize.y);
  float fx = x - x0;
  float fy = y - y0;
  float top = mapAt(x0, y0) * (1.0 - fx) + mapAt(x0 + 1.0, y0) * fx;
  float bot = mapAt(x0, y0 + 1.0) * (1.0 - fx) + mapAt(x0 + 1.0, y0 + 1.0) * fx;
  return top * (1.0 - fy) + bot * fy;
}

half4 main(float2 xy) {
  float2 fp = (xy - origin) / scale;
  if (fp.x < 0.0 || fp.y < 0.0 || fp.x >= frame.x || fp.y >= frame.y) return half4(0.0, 0.0, 0.0, 1.0);
  float2 gp = fp - gridOff;
  if (gp.x < 0.0 || gp.y < 0.0 || gp.x >= grid.x * cell.x || gp.y >= grid.y * cell.y) return half4(1.0);
  float2 c = floor(gp / cell);
  float2 local = gp - c * cell;

  // the element through the pulse and the ripples (§7.1, §7.2)
  float dx = (c.x + 0.5 - place.x) / place.z * img.x - pivot.x;
  float dy = (c.y + 0.5 - place.y) / place.w * img.y - pivot.y;
  float dist = sqrt(dx * dx + dy * dy);
  float off = 0.0;
  for (int i = 0; i < 8; i++) {
    if (rip[i].y > 0.0) {
      float e = (dist - rip[i].x) / rwidth;
      off += rip[i].y * exp(-e * e);
    }
  }
  float factor = 1.0 / (1.0 + pulse * bass) - off / max(dist, 0.001);
  float d = bilinear((pivot.x + dx * factor) * mapScale.x, (pivot.y + dy * factor) * mapScale.y);
  d = 1.0 - pow(max(1.0 - d, 0.0), 1.0 + bleed * level);   // §7.3
  d = pow(clamp(d, 0.0, 1.0), gamma);
  if (d < threshold) d = 0.0;

  float glyph = 255.0;
  float fg = 255.0;
  float bgLum;
  if (pixelStyle > 0.5) {
    bgLum = 255.0 * (1.0 - d);                               // §7.6
  } else {                                                    // §7.5
    float lv = rint(d * 95.0);
    half4 cs = cells.eval(c + 0.5);
    float phase = word(cs.r, cs.g);
    float variant = mod(byte(cs.b) + floor(t * rate + phase), variants);
    half4 L = lut.eval(float2(lv + 0.5, variant + 0.5));
    glyph = byte(L.r);
    float cov = word(L.g, L.b);
    float ink = d <= cov ? d / max(cov, 0.000001) : 1.0;
    float bgd = d > cov ? (d - cov) / max(1.0 - cov, 0.000001) : 0.0;
    fg = rint(255.0 * (1.0 - ink));
    bgLum = 255.0 * (1.0 - bgd);
  }
  float bg = rint(bgLum);

  // the canvas glyph in this cell (§8.8)
  half4 F = flow.eval(c + 0.5);
  float fgl = byte(F.r);
  float w = word(F.g, F.b);
  if (fgl < 254.5 && w > 0.0) {
    float target = 255.0 * (1.0 - (1.0 - sqrt(d)) * canvasTone);
    glyph = fgl;
    fg = rint(bgLum + (target - bgLum) * w);
  }

  float a = 0.0;
  if (glyph < 254.5) {
    float2 s = float2(mod(glyph, 16.0) * (cell.x + 2.0) + 1.0, floor(glyph / 16.0) * (cell.y + 2.0) + 1.0);
    a = float(atlas.eval(s + local).a);
  }
  return half4(half3((bg + (fg - bg) * a) / 255.0), 1.0);
}
`;
