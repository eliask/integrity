// Grades two renderings of a text, drawn from the same origin, as identical, shifted or visible.
//
// identical: every RGB value is equal.
// shifted:   the same pieces of ink, each the same shape, where no piece moved against its left
//            neighbour (or the first piece against the start of the line) by more than
//            SHIFT_EM_MAX em.
// visible:   anything else: ink added or removed, a piece whose shape changed, or a move above
//            SHIFT_EM_MAX.
//
// A piece of ink is an 8-connected component of non-white pixels; pieces are ordered by their
// ink-weighted centroid, left to right, and the k-th piece of one rendering is compared with the
// k-th of the other. A piece's displacement is the difference of the two centroids. What a reader
// sees is spacing between neighbours, so the measure is the change in displacement from one piece
// to the next: a narrower space before the last word moves it, and only it, against its neighbour.
// The shape residual is the ink that still differs after moving the piece back by its displacement,
// with bilinear interpolation and a search of a quarter pixel either way, as a fraction of the two
// pieces' ink; above SHAPE_RESIDUAL_MAX, the glyph itself changed.
//
// calibrate.py measures the image pairs whose difference language models judged and records the
// basis of both thresholds.

export const SHIFT_EM_MAX = 0.07;
export const SHAPE_RESIDUAL_MAX = 0.1;

/** Ink per pixel on a white background: 255 minus the darkest channel. */
function inkOf(rgba, w, h) {
  const ink = new Float64Array(w * h);
  for (let i = 0; i < w * h; i++) {
    const o = i * 4;
    ink[i] = 255 - Math.min(rgba[o], rgba[o + 1], rgba[o + 2]);
  }
  return ink;
}

/** The pieces of ink, left to right: {x0, x1, y0, y1, mass, cx, cy, pixels: [index...]}. */
function pieces(ink, w, h) {
  const label = new Int32Array(w * h).fill(-1);
  const comps = [];
  for (let start = 0; start < w * h; start++) {
    if (ink[start] === 0 || label[start] !== -1) continue;
    const id = comps.length;
    const stack = [start];
    label[start] = id;
    const pix = [];
    while (stack.length) {
      const i = stack.pop();
      pix.push(i);
      const x = i % w;
      const y = (i - x) / w;
      for (let dy = -1; dy <= 1; dy++) {
        for (let dx = -1; dx <= 1; dx++) {
          const nx = x + dx;
          const ny = y + dy;
          if (nx < 0 || ny < 0 || nx >= w || ny >= h) continue;
          const j = ny * w + nx;
          if (ink[j] !== 0 && label[j] === -1) {
            label[j] = id;
            stack.push(j);
          }
        }
      }
    }
    comps.push(pix);
  }
  return comps
    .map((pix) => {
      let mass = 0;
      let sx = 0;
      let sy = 0;
      let x0 = Infinity;
      let x1 = -1;
      let y0 = Infinity;
      let y1 = -1;
      for (const i of pix) {
        const x = i % w;
        const y = (i - x) / w;
        mass += ink[i];
        sx += x * ink[i];
        sy += y * ink[i];
        if (x < x0) x0 = x;
        if (x > x1) x1 = x;
        if (y < y0) y0 = y;
        if (y > y1) y1 = y;
      }
      return { x0, x1, y0, y1, mass, cx: sx / mass, cy: sy / mass, pixels: pix };
    })
    .sort((a, b) => a.cx - b.cx || a.cy - b.cy);
}

/** Ink of a piece alone, as a sparse map from pixel index to ink. */
function pieceImage(ink, piece) {
  const m = new Map();
  for (const i of piece.pixels) m.set(i, ink[i]);
  return m;
}

/** Bilinear sample of a sparse piece image at a fractional position. */
function sample(img, w, h, x, y) {
  const x0 = Math.floor(x);
  const y0 = Math.floor(y);
  const fx = x - x0;
  const fy = y - y0;
  const at = (xx, yy) => (xx < 0 || yy < 0 || xx >= w || yy >= h ? 0 : img.get(yy * w + xx) ?? 0);
  return (
    at(x0, y0) * (1 - fx) * (1 - fy) +
    at(x0 + 1, y0) * fx * (1 - fy) +
    at(x0, y0 + 1) * (1 - fx) * fy +
    at(x0 + 1, y0 + 1) * fx * fy
  );
}

/** The ink of piece b that differs from piece a once b is moved back by (dx, dy), over both masses. */
function residual(imgA, pa, imgB, pb, w, h, dx, dy) {
  const x0 = Math.min(pa.x0, Math.floor(pb.x0 - dx)) - 1;
  const x1 = Math.max(pa.x1, Math.ceil(pb.x1 - dx)) + 1;
  const y0 = Math.min(pa.y0, Math.floor(pb.y0 - dy)) - 1;
  const y1 = Math.max(pa.y1, Math.ceil(pb.y1 - dy)) + 1;
  let diff = 0;
  for (let y = y0; y <= y1; y++) {
    for (let x = x0; x <= x1; x++) {
      const a = x < 0 || y < 0 || x >= w || y >= h ? 0 : imgA.get(y * w + x) ?? 0;
      diff += Math.abs(a - sample(imgB, w, h, x + dx, y + dy));
    }
  }
  return diff / (pa.mass + pb.mass);
}

/**
 * Grades rendering b against rendering a, both RGBA arrays of the same w x h, drawn at sizePx.
 * Returns {grade, pixels_differing, pieces, max_shift_em, max_residual, reason}.
 */
export function grade(a, b, w, h, sizePx) {
  let differing = 0;
  for (let i = 0; i < w * h * 4; i += 4) {
    if (a[i] !== b[i] || a[i + 1] !== b[i + 1] || a[i + 2] !== b[i + 2]) differing++;
  }
  if (differing === 0) {
    return { grade: "identical", pixels_differing: 0, pieces: null, max_shift_em: 0, max_residual: 0, reason: "" };
  }
  const inkA = inkOf(a, w, h);
  const inkB = inkOf(b, w, h);
  const pa = pieces(inkA, w, h);
  const pb = pieces(inkB, w, h);
  const base = { pixels_differing: differing, pieces: [pa.length, pb.length] };
  if (pa.length !== pb.length || pa.length === 0) {
    return { ...base, grade: "visible", max_shift_em: null, max_residual: null, reason: "ink added or removed" };
  }
  let maxShift = 0;
  let maxResidual = 0;
  let prevX = 0;
  let prevY = 0;
  for (let k = 0; k < pa.length; k++) {
    const dx = pb[k].cx - pa[k].cx;
    const dy = pb[k].cy - pa[k].cy;
    const imgA = pieceImage(inkA, pa[k]);
    const imgB = pieceImage(inkB, pb[k]);
    // The centroid gives the displacement; a small search absorbs rounding in the rasterizer.
    let best = Infinity;
    for (let sy = -2; sy <= 2; sy++) {
      for (let sx = -2; sx <= 2; sx++) {
        best = Math.min(best, residual(imgA, pa[k], imgB, pb[k], w, h, dx + sx / 8, dy + sy / 8));
      }
    }
    maxResidual = Math.max(maxResidual, best);
    maxShift = Math.max(maxShift, Math.hypot(dx - prevX, dy - prevY) / sizePx);
    prevX = dx;
    prevY = dy;
  }
  const out = { ...base, max_shift_em: round(maxShift), max_residual: round(maxResidual) };
  if (maxResidual > SHAPE_RESIDUAL_MAX) return { ...out, grade: "visible", reason: "a glyph changed shape" };
  if (maxShift > SHIFT_EM_MAX) return { ...out, grade: "visible", reason: "displaced beyond the threshold" };
  return { ...out, grade: "shifted", reason: "" };
}

function round(x) {
  return Math.round(x * 10000) / 10000;
}
