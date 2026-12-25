import type { BufferGeometry } from "three";

export type SplitAxis = 0 | 1 | 2;
type Split = { axis: SplitAxis; plane: number; below: number; above: number };

// Setup and both thumbnails inspect the same immutable source buffers.
const hints = new WeakMap<
  BufferGeometry,
  {
    positions: ReturnType<BufferGeometry["getAttribute"]>;
    index: BufferGeometry["index"];
    split?: Split;
  }
>();

export function splitHint(geometry: BufferGeometry): Split | undefined {
  const positions = geometry.getAttribute("position");
  const cached = hints.get(geometry);
  if (
    cached &&
    cached.positions === positions &&
    cached.index === geometry.index
  )
    return cached.split;
  const split = detectSplit(geometry);
  if (geometry.index)
    hints.set(geometry, { positions, index: geometry.index, split });
  return split;
}

// Keep in sync with openings::split_plane. Each triangle blocks its whole
// projected interval. A gap between vertices alone might cut a long face.
function detectSplit(geometry: BufferGeometry): Split | undefined {
  const box = geometry.boundingBox;
  const pos = geometry.getAttribute("position");
  const index = geometry.getIndex();
  const count = index?.count ?? pos.count;
  if (!box || count < 6 || count % 3 !== 0) return;
  const min = box.min.toArray(),
    max = box.max.toArray();
  const span = max.map((v, i) => v - min[i]);
  const longest = Math.max(...span);
  let choice: Split | undefined,
    width = 0;
  for (const axis of [2, 0, 1] as const) {
    const length = span[axis];
    if (!(length > 0)) continue;
    const center = min[axis] + length / 2;
    const bin = (v: number) =>
      Math.min(255, Math.floor(((v - min[axis]) * 256) / length));
    const at = (i: number) => pos.getComponent(index?.getX(i) ?? i, axis);
    const edges = new Int32Array(257);
    const ends = new Uint32Array(256);
    let centered = true;
    for (let i = 0; i < count; i += 3) {
      const a = at(i),
        b = at(i + 1),
        c = at(i + 2);
      const lo = Math.min(a, b, c),
        hi = Math.max(a, b, c);
      if (hi >= center - length * 0.08 && lo <= center + length * 0.08)
        centered = false;
      const end = bin(hi);
      edges[bin(lo)]++;
      edges[end + 1]--;
      ends[end]++;
    }
    let depth = 0,
      run = 0,
      best = 0,
      second = 0,
      plane = center;
    for (let i = 0; i < 256; i++) {
      depth += edges[i];
      if (depth === 0) run++;
      else {
        if (run > best) {
          second = best;
          best = run;
          plane = min[axis] + ((i - run / 2) * length) / 256;
        } else second = Math.max(second, run);
        run = 0;
      }
    }
    if (centered) plane = center;
    else if (
      best * length < 25.6 * longest ||
      second * 5 >= best * 4 ||
      best * length <= width
    )
      continue;
    let below = 0;
    for (let i = 0; i < bin(plane); i++) below += ends[i];
    if (below === 0 || below === count / 3) continue;
    choice = { axis, plane, below, above: count / 3 - below };
    if (centered) break;
    width = best * length;
  }
  return choice;
}
