/**
 * The visualizer scene, drawn on the GPU (SkSL runtime effect), after
 * "ascii.in.motion": a field of glossy lines lit from the left, parting around
 * a chrome ball, one hot line running into it and a warm trail out behind it —
 * all rendered as braille-style dots (2 × 4 per cell), so it reads as text.
 *
 * Driven by the sound: bass swells the ball and pushes the lines, the kick
 * sends a ripple out, mids make the lines wiggle, highs stir the trail and the
 * sparkle, and the spectrum (bass left → treble right) lifts the lines it
 * passes under. Colours come from the cover.
 *
 * Uniforms: see VizUniforms in Visualizer.tsx. Units are canvas dp.
 */
export const VIZ_SKSL = String.raw`
uniform float2 res;
uniform float t;
uniform float level;
uniform float bass;
uniform float mid;
uniform float high;
uniform float kick;
uniform float bands[12];
uniform float3 cField;
uniform float3 cDeep;
uniform float3 cHot;
uniform float3 cTrail;
uniform float2 ballAt;
uniform float pitch;

const float TAU = 6.2831853;

float hash(float n) { return fract(sin(n * 127.1) * 43758.5453); }

// Spectrum at x (0 = bass … 1 = treble), smoothly interpolated across the 12 bands.
float spectrum(float x) {
  float s = 0.0;
  float w = 0.0;
  for (int i = 0; i < 12; i++) {
    float c = (float(i) + 0.5) / 12.0;
    float d = (x - c) * 9.0;
    float k = exp(-d * d);
    s += bands[i] * k;
    w += k;
  }
  return s / max(w, 0.001);
}

// Colour (rgb) and brightness (a) of the scene at a point, in dp.
float4 scene(float2 xy) {
  float2 q = xy / res;

  /* Ball. */
  float br = 0.12 * res.x * (1.0 + 0.2 * bass + 0.1 * kick);
  float2 bc = ballAt * res;
  float2 bd = (xy - bc) / br;
  float bdist = length(bd);

  /* Lines: diagonal, top-left → bottom-right, a little closer together towards the top (depth). */
  float2 dir = normalize(float2(0.52, 1.0));
  float2 nrm = float2(-dir.y, dir.x);
  float2 r = xy - bc;
  float along = dot(r, dir);
  float across = dot(r, nrm);
  float R = br * 1.12;
  float d2 = max(dot(r, r), 0.01);
  // Flow around a cylinder: lines part smoothly round the ball and close up behind it.
  float psi = across * (1.0 - R * R / max(d2, R * R * 1.02));
  // Kick: a ripple travelling outwards from the ball.
  float rd = sqrt(d2) / res.x;
  psi += kick * 7.0 * sin(rd * 55.0 - t * 9.0) * exp(-rd * 5.0);
  float depth = mix(1.7, 0.85, q.y);
  float spacing = 9.0;
  float li = floor(psi * depth / spacing + 0.5);
  // Each line wiggles to its own beat; mids make them livelier.
  float h1 = hash(li);
  float wig = (1.0 + 7.0 * mid) * sin(along / res.x * (10.0 + h1 * 8.0) - t * (1.2 + h1 * 1.5) + h1 * TAU);
  // Behind the ball the lines are stirred up (highs stir more).
  float behind = smoothstep(0.0, br * 0.8, along) * exp(-abs(across) / (br * 0.9));
  wig += behind * (2.0 + 9.0 * high) * sin(along / res.x * 70.0 - t * 6.0 + li * 1.3);
  float f = fract((psi + wig) * depth / spacing);
  float dl = abs(f - 0.5);

  float spec = spectrum(clamp(q.x, 0.0, 1.0));
  float width = 0.22 + 0.08 * spec;
  float line = smoothstep(width, width * 0.45, dl);
  float ridge = sqrt(max(0.0, 1.0 - (dl / width) * (dl / width)));

  /* Light from the left, fading into the dark at the top; the spectrum lifts what it passes under. */
  float near = mix(0.4, 1.0, smoothstep(-0.05, 0.55, q.y));
  float light = smoothstep(1.35, 0.0, q.x * 0.9 + (1.0 - q.y) * 0.45);
  float lift = 0.7 + 0.55 * spec + 0.2 * level;
  float b = line * (0.35 + 0.65 * ridge) * (0.45 + 0.55 * light) * near * lift;
  float3 col = mix(cDeep, cField, clamp(0.35 + light * 0.65, 0.0, 1.0));
  col = mix(col, float3(1.0), 0.3 * ridge * ridge * light * light);

  /* The hot line running into the ball, and the warm trail coming out of it. */
  float onLine = smoothstep(spacing * 0.75, spacing * 0.25, abs(psi + wig * 0.5)) * smoothstep(-0.25, 0.0, -along / br);
  float hot = onLine * smoothstep(-R * 0.95, -R * 1.25, along);
  float tw = (1.0 + 0.8 * high) * spacing;
  float tail = smoothstep(0.0, res.y * 0.55, along);
  float tr = smoothstep(tw * (1.2 + 2.5 * tail), 0.0, abs(across + (3.0 + 8.0 * high) * sin(along / res.x * 30.0 - t * 4.0) * tail)) * smoothstep(br * 0.6, br * 1.1, along) * (1.0 - tail);
  float3 trailCol = mix(cHot, cTrail, smoothstep(0.0, 0.7, tail));
  col = mix(col, cHot, hot);
  b = max(b, hot * 0.98);
  col = mix(col, trailCol, clamp(tr * 1.5, 0.0, 1.0));
  b = max(b, tr * (0.75 + 0.25 * high));

  /* Ball shadow, down-right. */
  float2 sd = (xy - bc - float2(0.3, 0.75) * br) / (br * float2(1.4, 0.8));
  b *= 1.0 - 0.75 * exp(-dot(sd, sd) * 1.5);

  /* The ball: chrome, reflecting a bright sky above and the coloured field below, banded like the lines. */
  if (bdist < 1.0) {
    float3 n = float3(bd, sqrt(max(0.0, 1.0 - bdist * bdist)));
    float sky = smoothstep(0.35, -0.55, n.y);
    float bandsB = 0.6 + 0.4 * sin(n.y * 30.0 + n.x * 4.0 - t * 0.7);
    float3 L = normalize(float3(-0.5, -0.65, 0.6));
    float hl = pow(max(dot(n, L), 0.0), 28.0);
    float rim = smoothstep(0.8, 1.0, bdist);
    float3 skyCol = float3(0.94, 0.93, 1.0);
    float3 floorCol = mix(cDeep, cField, 0.8);
    float3 bcol = mix(floorCol, skyCol, sky) * bandsB;
    bcol = mix(bcol, cHot, 0.3 * smoothstep(0.3, 0.95, n.y) * (1.0 - rim) * (0.5 + 0.5 * bass));
    bcol += hl;
    float lum = clamp(mix(0.62, 0.98, sky) * bandsB + 1.2 * hl - 0.35 * rim, 0.0, 1.0);
    float edge = smoothstep(1.0, 0.95, bdist);
    col = mix(col, bcol, edge);
    b = mix(b, lum, edge);
  }

  return float4(col, clamp(b, 0.0, 1.0));
}

// 4 × 4 ordered dither threshold.
float bayer(float2 c) {
  float2 m = mod(c, 4.0);
  float x = m.x;
  float y = m.y;
  float v = 0.0;
  if (y < 1.0) v = x < 1.0 ? 0.0 : x < 2.0 ? 8.0 : x < 3.0 ? 2.0 : 10.0;
  else if (y < 2.0) v = x < 1.0 ? 12.0 : x < 2.0 ? 4.0 : x < 3.0 ? 14.0 : 6.0;
  else if (y < 3.0) v = x < 1.0 ? 3.0 : x < 2.0 ? 11.0 : x < 3.0 ? 1.0 : 9.0;
  else v = x < 1.0 ? 15.0 : x < 2.0 ? 7.0 : x < 3.0 ? 13.0 : 5.0;
  return (v + 0.5) / 16.0;
}

half4 main(float2 xy) {
  // Braille layout: dots in pairs of columns and fours of rows, with a wider gap between cells.
  float px = pitch;
  float py = pitch * 1.15;
  float2 cell = floor(float2(xy.x / px, xy.y / py));
  float2 centre = (cell + 0.5) * float2(px, py);
  centre.x += mod(cell.x, 2.0) < 1.0 ? px * 0.12 : -px * 0.12;
  centre.y += mod(cell.y, 4.0) < 2.0 ? py * 0.06 : -py * 0.06;
  float4 s = scene(centre);
  float on = step(bayer(cell) * 0.92 + 0.04, s.a);
  float rad = px * (0.36 + 0.12 * s.a);
  float dot = smoothstep(rad, rad - 0.9, length(xy - centre)) * on;
  float3 bg = cDeep * 0.12;
  // A soft glow under bright parts stands in for bloom.
  float3 c = bg + s.rgb * (dot * (0.7 + 0.55 * s.a) + 0.16 * s.a * s.a);
  return half4(half3(c), 1.0);
}
`;
