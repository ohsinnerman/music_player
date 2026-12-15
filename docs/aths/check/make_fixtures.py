"""Ground truth from the Python original (../design.py + ../flow.py, run on the headless host in
asciiviz.py) for the ports' tests, using the stand-in image. Needs numpy, pygame and Pillow:

    cd docs/aths/check && python make_fixtures.py

then copy fixtures/* to desktop/tests/aths/, mobile/src/components/player/viz/ascii/__fixtures__/
and fixtures/aths.json to mobile/modules/aura-audio-route/test/aths/."""
import json, shutil, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import numpy as np, asciiviz as av
from PIL import Image

OUT = str(HERE / "fixtures")
Path(OUT).mkdir(exist_ok=True)
shutil.copy(HERE / "../../../desktop/assets/ascii/element-default.png", HERE.parent / "standin.png")
out = {}
for name, cols, fw, fh in [("16x9", 213, 1280, 720), ("9x16", 120, 720, 1280)]:
    d, c, m = av.run({"image": "standin.png", "canvas": False, "style": "pixel"}, cols=cols, fw=fw, fh=fh)
    Image.fromarray(c.bg[..., 0]).save(f"{OUT}/pixel-{name}.png")
    # element-only ASCII with flicker 0 / phase 0 (the random parts pinned)
    d2, c2, m2 = av.run({"image": "standin.png", "canvas": False}, cols=cols, fw=fw, fh=fh)
    d2.flicker[...] = 0
    d2.phase[...] = 0.0
    c2 = av.Canvas(*c2.chars.shape)
    d2.draw(c2, av.Frame(0.0, 0.0, None))
    code = np.vectorize(lambda s: 0 if s == " " else ord(s))(c2.chars).astype(np.uint8)
    Image.fromarray(np.stack([code, c2.fg[..., 0], c2.bg[..., 0]], -1)).save(f"{OUT}/ascii-{name}.png")
    rows_e, cols_e = d.map.shape[0] // 2, d.map.shape[1] // 2
    out[name] = {
        "cols": cols, "rows": c.bg.shape[0],
        "pivot": list(d.pivot), "map": [d.map.shape[1], d.map.shape[0]],
        "flowPivot": list(map(float, d.particles.pivot)), "rCore": d.particles.r_core,
        "rMax": d.particles.r_max, "baseC": d.particles.base_c, "initial": len(d.particles.pos),
        "lutCov": d2.lut_cov.tolist(),
        "lutChars": ["".join(r) for r in d2.lut_chars.tolist()],
        "ramp": "".join(d2.particles.chars.tolist()),
    }

# audio: a synthetic track (kick every 0.5 s + bass + hats), 44.1 kHz, frames at 60 fps
sr = 44100
def signal(n0, n):
    t = (np.arange(n0, n0 + n)) / sr
    ph = t % 0.5
    kick = np.sin(2 * np.pi * (50 + 60 * np.exp(-ph * 30)) * ph) * np.exp(-ph * 9)
    bass = 0.25 * np.sin(2 * np.pi * 82.4 * t)
    hats = 0.08 * np.sin(2 * np.pi * 9000 * t) * (np.sin(2 * np.pi * 8 * t) > 0.6)
    return (0.6 * kick + bass + hats).astype(np.float32)

def audio_at(t):
    end = int(round(t * sr))
    s = signal(end - 2048, 2048) if end >= 2048 else np.concatenate([np.zeros(2048 - end, np.float32), signal(0, end)])
    return av.Audio(s, sr)

d = av.run({"image": "standin.png", "canvas": False}, steps=0)[0]
frames = []
t = 0.0
for i in range(150):
    dt = 1 / 60
    t += dt
    a = audio_at(t)
    spec = a.spectrum(32)
    bass, lvl, highs, beat = d._listen(av.Frame(t, dt, a))
    frames.append({"t": t, "level": a.level, "spec": spec.tolist(), "bass": bass, "lvl": lvl, "highs": highs, "beat": beat})
out["audio"] = {"rate": sr, "frames": frames}
json.dump(out, open(f"{OUT}/aths.json", "w"))
print({k: (v["initial"], v["rCore"]) for k, v in out.items() if k != "audio"},
      "beats", [round(f["t"], 3) for f in frames if f["beat"] > 0])
