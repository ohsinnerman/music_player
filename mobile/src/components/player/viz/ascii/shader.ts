/**
 * The Element scene on the GPU (SkSL): every pixel finds its cell, samples the element through
 * the bass pulse and the beat ripples, picks a glyph whose ink coverage matches the darkness
 * (tone LUT), shades the cell background past the densest glyph, and overlays the canvas-flow
 * glyph for that cell (from the JS particle simulation). Same maths as desktop/src/ascii.rs.
 *
 * Children, in order:
 *   element — darkness map (R), image pixels; decal outside (white paper)
 *   lut     — LEVELS × VARIANTS: R = glyph index (255 = blank), G = coverage
 *   atlas   — 16 × 6 glyphs, 32 × 64 px each, white on transparent
 *   flow    — cols × rows: R = canvas glyph (255 = none), G = weight
 */
export const ASCII_SKSL = String.raw`
uniform shader element;
uniform shader lut;
uniform shader atlas;
uniform shader flow;

uniform float2 res;
uniform float2 grid;      // cols, rows
uniform float2 cell;      // cell w, h in px
uniform float4 place;     // ex, ey, ecols, erows (cells)
uniform float2 img;       // element image size (px)
uniform float2 pivot;     // element pivot (image px)
uniform float t;
uniform float bass;
uniform float level;
uniform float highs;
uniform float2 rip[6];    // ripples: (age, strength)
uniform float pulse;
uniform float ripple;
uniform float bleed;
uniform float gamma;
uniform float threshold;
uniform float churn;
uniform float canvasTone;

float hash(float2 p, float s) {
  return fract(sin(dot(p, float2(127.1, 311.7)) + s * 74.7) * 43758.5453);
}

half4 main(float2 xy) {
  float oy = (res.y - grid.y * cell.y) * 0.5;
  float2 g = float2(xy.x / cell.x, (xy.y - oy) / cell.y);
  if (g.y < 0.0 || g.y >= grid.y || g.x >= grid.x) return half4(1.0);
  float2 c = floor(g);
  float2 inCell = g - c;

  // The element, seen through the pulse and the ripples.
  float2 gp = float2((c.x + 0.5 - place.x) / place.z * img.x, (c.y + 0.5 - place.y) / place.w * img.y);
  float2 dl = gp - pivot;
  float dist = max(length(dl), 0.001);
  float diag = length(img);
  float off = 0.0;
  for (int i = 0; i < 6; i++) {
    float age = rip[i].x;
    float st = rip[i].y;
    if (st > 0.0 && age >= 0.0 && age <= 1.2) {
      float fade = (1.0 - age / 1.2) * (1.0 - age / 1.2);
      float amp = 0.05 * diag * ripple * st * fade;
      float e = (dist - 0.9 * diag * age) / (0.04 * diag);
      off += amp * exp(-e * e);
    }
  }
  float factor = 1.0 / (1.0 + pulse * bass) - off / dist;
  float d = element.eval(pivot + dl * factor).r;
  d = 1.0 - pow(1.0 - clamp(d, 0.0, 1.0), 1.0 + bleed * level);
  d = pow(clamp(d, 0.0, 1.0), gamma);
  if (d < threshold) d = 0.0;

  // Tone-matched glyph; the flicker steps through same-density variants, faster with highs.
  float lv = floor(d * 95.0 + 0.5);
  float rate = churn * (0.3 + 6.0 * highs);
  float variant = mod(floor(hash(c, 6.0) * 3.0) + floor(t * rate + hash(c, 5.0)), 3.0);
  half4 L = lut.eval(float2(lv + 0.5, variant + 0.5));
  float gi = floor(L.r * 255.0 + 0.5);
  float cov = L.g;
  float ink = d <= cov ? d / max(cov, 0.000001) : 1.0;
  float bgd = d > cov ? (d - cov) / max(1.0 - cov, 0.000001) : 0.0;
  float bg = 1.0 - bgd;
  float fg = 1.0 - ink;

  // The canvas glyph draining through this cell, if any.
  half4 F = flow.eval(c + 0.5);
  float fgi = floor(F.r * 255.0 + 0.5);
  if (fgi < 254.5) {
    float w = F.g;
    float target = 1.0 - (1.0 - sqrt(d)) * canvasTone;
    gi = fgi;
    fg = bg + (target - bg) * w;
  }
  if (gi > 254.5) return half4(half3(bg), 1.0);
  float2 a = float2(mod(gi, 16.0), floor(gi / 16.0));
  float alpha = atlas.eval((a + inCell) * float2(32.0, 64.0)).a;
  return half4(half3(mix(bg, fg, alpha)), 1.0);
}
`;
