import type { Joints } from "./attachment";

export const stretchLimit = 3;

// The immutable render stream repeats points at UV seams. Its point ID
// links each corner to the preview, which has one position per mesh point.
// Compare the local change to the median so unit conversion is strain-free.
export function stretchedEdgePercent(
  source: Float32Array,
  indices: Uint32Array,
  fitted: Float32Array,
  hands?: Joints,
): number | undefined {
  if (source.length % 12 || indices.length % 3 || fitted.length % 3) return;
  const faces = indices.length / 3;
  const count = Math.min(faces, 1024);
  const ratios = new Float64Array(count * 3);
  // Both gloves can be exported on the same origin in different units.
  // Classify by the fitted wrists, never by the magnitude of the change.
  // Keep the original metric if the two parts cannot be separated safely.
  const left = hands?.hand_l;
  const right = hands?.hand_r;
  let paired = !!left && !!right;
  const sides: number[][] = [[], []];
  const side = (i: number) => {
    const distance = ([x, y, z]: number[]) =>
      (fitted[i] - x) ** 2 +
      (fitted[i + 1] - y) ** 2 +
      (fitted[i + 2] - z) ** 2;
    const a = distance(left!);
    const b = distance(right!);
    return 2 * a < b ? 0 : 2 * b < a ? 1 : -1;
  };
  let n = 0;
  for (let i = 0; i < count; i++) {
    // Sample one face per stratum with a deterministic offset. A fixed
    // stride alone could always select the same side of a repeated panel.
    const offset = (i * 0.61803398875) % 1;
    const face = 3 * Math.floor(((i + offset) * faces) / count);
    for (let edge = 0; edge < 3; edge++) {
      const a = 12 * indices[face + edge],
        b = 12 * indices[face + ((edge + 1) % 3)];
      const u = source[a + 10],
        v = source[b + 10];
      if (!Number.isInteger(u) || !Number.isInteger(v)) return;
      const before = length(source, a, b);
      const after = length(fitted, 3 * u, 3 * v);
      if (!Number.isFinite(before) || !Number.isFinite(after)) return;
      if (before > 1e-10) {
        const ratio = after / before;
        ratios[n++] = ratio;
        if (paired) {
          const hand = side(3 * u);
          if (hand < 0 || hand !== side(3 * v)) paired = false;
          else sides[hand].push(ratio);
        }
      }
    }
  }
  // Avoid extrapolating from a single bad triangle or a collapsed source.
  if (n < 96 || n < ratios.length * 0.75) return;
  let severe = 0;
  const groups =
    paired && sides.every((s) => s.length >= 96 && s.length >= n / 4)
      ? sides.map((s) => Float64Array.from(s))
      : [ratios.subarray(0, n)];
  for (const group of groups) {
    const ordered = group.sort();
    const median = ordered[Math.floor(ordered.length / 2)];
    if (median <= 0) return;
    for (const ratio of ordered) if (ratio > stretchLimit * median) severe++;
  }
  if (severe >= 6 && severe * 100 >= n) return Math.round((100 * severe) / n);
}

function length(p: Float32Array, a: number, b: number) {
  return Math.hypot(p[a] - p[b], p[a + 1] - p[b + 1], p[a + 2] - p[b + 2]);
}
