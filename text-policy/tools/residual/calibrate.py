"""Grade the judged image pairs with the ink-shift measure and record what sets its thresholds.

Run from the repository root, after prepare.py:
    nice -n 19 uv run --offline --no-project python -I text-policy/tools/residual/calibrate.py

The pairs are text-policy/docs/evidence/residual/calibration-pairs.json: every pair of the
context sweep's bundles and audit-case renderings that differs by at least one pixel and that
language models judged, with the text drawn with and without the character, the font, the size,
the pixels the sweep counted and the models' answers. Each pair is drawn again here as the sweep
drew it; a pixel count other than the recorded one stops the run, since the models' answers would
then be about other images. The grades and answers go to calibration.json beside it.
"""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]
EVIDENCE = ROOT / "text-policy/docs/evidence/residual"


def text(points):
    return "".join(chr(int(p[2:], 16)) for p in points.split())


def main():
    pairs = json.loads((EVIDENCE / "calibration-pairs.json").read_text())["pairs"]
    spec = {"size": 48, "coverage": False,
            "pairs": [{"id": p["pair"], "a": text(p["without"]), "b": text(p["with"]),
                       "stacks": {p["font"]: [p["font"]]}} for p in pairs]}
    with tempfile.TemporaryDirectory() as tmp:
        spec_path, out_path = Path(tmp, "spec.json"), Path(tmp, "out.json")
        spec_path.write_text(json.dumps(spec))
        subprocess.run(["node", str(ROOT / "text-policy/tools/residual/render.mjs"), str(spec_path), str(out_path)],
                       check=True)
        rendered = json.loads(out_path.read_text())
    graded = {r["id"]: r for r in rendered["results"]}
    rows = []
    for p in pairs:
        g = graded[p["pair"]]
        if g["pixels_differing"] != p["pixels_differing"]:
            sys.exit(f"{p['pair']}: {g['pixels_differing']} pixels differ here, {p['pixels_differing']} when judged")
        rows.append({"pair": p["pair"], "source": p["source"], "font": p["font"],
                     "pixels_differing": g["pixels_differing"], "grade": g["grade"], "reason": g["reason"],
                     "max_shift_em": g["max_shift_em"], "max_residual": g["max_residual"],
                     "votes": p["votes"]})
    displaced = sorted((r for r in rows if r["reason"] in ("", "displaced beyond the threshold")),
                       key=lambda r: r["max_shift_em"])
    summary = {}
    for r in displaced:
        s = summary.setdefault(f"{r['max_shift_em']:.4f}", {"pairs": 0, "same": 0, "differs": 0, "cant_tell": 0})
        s["pairs"] += 1
        for k in ("same", "differs", "cant_tell"):
            s[k] += r["votes"][k]
    shape = [r["max_residual"] for r in rows if r["reason"] == "a glyph changed shape"]
    out = {"browser": rendered["browser"], "size_px": 48,
           "pure_displacements_by_shift_em": summary,
           "smallest_residual_of_a_changed_shape": min(shape),
           "largest_residual_of_a_pure_displacement": max(r["max_residual"] for r in displaced),
           "pairs": rows}
    (EVIDENCE / "calibration.json").write_text(json.dumps(out, indent=1, ensure_ascii=True) + "\n")
    print(f"{len(rows)} pairs reproduced pixel for pixel with {rendered['browser']}")
    for shift, s in summary.items():
        print(f"  displacement {shift} em: {s['pairs']} pairs, answers same {s['same']}, "
              f"differs {s['differs']}, can't tell {s['cant_tell']}")
    print(f"  residual of a pure displacement at most {out['largest_residual_of_a_pure_displacement']}; "
          f"of a changed shape at least {out['smallest_residual_of_a_changed_shape']}")


if __name__ == "__main__":
    main()
