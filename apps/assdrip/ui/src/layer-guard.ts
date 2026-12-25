import {
  type FabricLayer,
  fabricBarrier,
  materialGrid,
  skinPoint,
} from "./movement.ts";

// Shared by the guard and the final strain pass of an automatic stack.
// The optional render step includes a middle layer's fitted compression.
export type LayerStart = {
  before?: Float32Array;
  render?: (pose: Float32Array, offset: Float32Array) => Float32Array;
};

// Leave space between the inside and outside of a layered outfit.
export function layerClearance(inner: boolean, outer: boolean) {
  if (inner) return outer ? 0.004 : 0.002;
  return outer ? 0.012 : 0.007;
}

// A fast bend may move a whole inner panel through a gap between the
// shell's contact samples. Transfer its local motion to the covering
// cloth before resolving the individual constraints. The weights live in
// the fitted stack so UV duplicates cannot make a dart exert more force.
function panelSupport(
  upper: FabricLayer,
  lower: FabricLayer,
  particles: Int32Array,
  rep: Int32Array,
  budget: number,
  pressure: number,
) {
  const under = lower.movement?.result;
  if (!under || !budget) return;
  const radius = 0.054;
  const key = (x: number, y: number, z: number) =>
    Math.floor(x / radius) * 1048576 +
    Math.floor(y / radius) * 1024 +
    Math.floor(z / radius);
  const at = (l: FabricLayer, i: number, d: number) =>
    l.verts[12 * i + d] + (l.stack?.[3 * i + d] ?? 0);
  const cells = new Map<number, number[]>();
  const seen = new Set<number>();
  for (let j = 0; j < lower.verts.length / 12; j++) {
    const x = at(lower, j, 0),
      y = at(lower, j, 1),
      z = at(lower, j, 2);
    const sample =
      lower.verts.length > 120000
        ? key(5 * x, 5 * y, 5 * z)
        : lower.verts[12 * j + 10];
    if (seen.has(sample)) continue;
    seen.add(sample);
    const bin = key(x, y, z);
    const list = cells.get(bin);
    if (list) list.push(j);
    else cells.set(bin, [j]);
  }
  const patches: number[] = [],
    indices: number[] = [],
    weights: number[] = [];
  let visits = 8_000_000;
  for (const p of particles) {
    const i = rep[p / 3];
    const x = at(upper, i, 0),
      y = at(upper, i, 1),
      z = at(upper, i, 2);
    const bin = key(x, y, z);
    let sum = 0,
      nearest = -1,
      best = 1;
    const start = weights.length;
    for (let a = -1; a <= 1; a++)
      for (let b = -1; b <= 1; b++)
        for (let c = -1; c <= 1; c++) {
          const list = cells.get(bin + a * 1048576 + b * 1024 + c);
          if (!list) continue;
          for (const j of list) {
            if (--visits < 0 || weights.length >= budget) return;
            const dx = x - at(lower, j, 0),
              dy = y - at(lower, j, 1),
              dz = z - at(lower, j, 2);
            const r2 = (dx * dx + dy * dy + dz * dz) / (radius * radius);
            if (r2 >= 1) continue;
            if (r2 < best) {
              nearest = j;
              best = r2;
            }
            const weight = (1 - r2) ** 2;
            indices.push(3 * j);
            weights.push(weight);
            sum += weight;
          }
        }
    if (nearest < 0) continue;
    // Let isolated contacts fade away smoothly at the edge of support.
    for (let k = start; k < weights.length; k++)
      weights[k] /= Math.max(sum, 0.12);
    patches.push(i, nearest, weights.length);
  }
  if (!patches.length) return;
  const ranges = Int32Array.from(patches);
  const from = Int32Array.from(indices);
  const weight = Float32Array.from(weights);
  const point = new Float32Array(6);
  return {
    count: from.length,
    transfer(pose: Float32Array, carry: Float32Array) {
      for (let k = 0, j = 0; k < ranges.length; k += 3) {
        const i = ranges[k],
          nearest = ranges[k + 1],
          end = ranges[k + 2];
        let x = 0,
          y = 0,
          z = 0,
          energy = 0;
        for (; j < end; j++) {
          const v = from[j],
            w = weight[j];
          const a = under[v],
            b = under[v + 1],
            c = under[v + 2];
          x += w * a;
          y += w * b;
          z += w * c;
          energy += w * (a * a + b * b + c * c);
        }
        if (energy < 1e-10) continue;
        // Do not tether a sleeve to a panel that has slipped away.
        skinPoint(upper.verts, upper.table, pose, i, point, 0, 0, upper.stack);
        skinPoint(
          lower.verts,
          lower.table,
          pose,
          nearest,
          point,
          3,
          0,
          lower.stack,
        );
        const d2 =
          (point[0] - point[3]) ** 2 +
          (point[1] - point[4]) ** 2 +
          (point[2] - point[5]) ** 2;
        if (d2 >= 0.085 ** 2) continue;
        const fade = Math.min(
          1,
          (0.085 ** 2 - d2) / (0.085 ** 2 - radius ** 2),
        );
        // The RMS keeps a moving strip visible among stationary samples.
        // Opposing directions cancel. Never amplify a near-zero mean.
        const gain =
          pressure *
          fade *
          Math.sqrt(energy / Math.max(x * x + y * y + z * z, 0.1 * energy));
        carry[3 * i] += gain * x;
        carry[3 * i + 1] += gain * y;
        carry[3 * i + 2] += gain * z;
      }
    },
  };
}

// Guard corrections apply only to unpainted fitted cloth. Paint masks
// have their own travel limits, which remain under fabricMotion.
export function layerGuard(
  upper: FabricLayer,
  below: FabricLayer[],
  start?: LayerStart,
) {
  if (!upper.movement || !below.length) return;
  const { mask, result } = upper.movement;
  const { verts } = upper;
  const rep = new Int32Array(mask.length).fill(-1);
  const points: number[] = [];
  for (let k = 0; k < verts.length; k += 12) {
    const id = verts[k + 10];
    if (!mask[id] || rep[id] >= 0) continue;
    rep[id] = k / 12;
    points.push(3 * id);
  }
  if (!points.length) return;
  const render = Int32Array.from(points);
  // Don't skin a dense render mesh again for each layer below it.
  // The interpolation stencil runs once after all contacts have settled.
  const sample = points.length > 8000;
  let particles = render;
  const contacts = new Uint8Array(mask.length);
  if (sample) {
    const cells = new Set<number>();
    particles = render.filter((p) => {
      const k = rep[p / 3] * 12;
      const key =
        Math.floor(verts[k] / 0.012) * 1048576 +
        Math.floor(verts[k + 1] / 0.012) * 1024 +
        Math.floor(verts[k + 2] / 0.012);
      if (cells.has(key)) return false;
      cells.add(key);
      contacts[p / 3] = mask[p / 3];
      return true;
    });
  }
  const moving = sample
    ? { ...upper, movement: { mask, result, contacts } }
    : upper;
  // The broad thigh envelope is for loose hems. A fitted sleeve or a
  // trouser leg must follow its own side instead of bridging both hips.
  const automatic = !!start && !sample;
  // A middle panel also yields to the shell above it. Leave an extra
  // 4 mm over its lining so that pressure cannot spend the same gap twice.
  const middle = automatic && !!start.render;
  const allowance = middle ? 0.013 : automatic ? 0.009 : 0.007;
  const barriers = below
    .map((lower) =>
      fabricBarrier(moving, { ...lower, bones: undefined }, false, allowance),
    )
    .filter((fn) => fn !== undefined);
  if (!barriers.length) return;
  // Spread contact across a curved panel before enforcing shape. A
  // direct per-point contribution can turn over a tiny seam triangle.
  const grid = materialGrid(
    verts,
    rep,
    particles,
    sample ? render : undefined,
    automatic,
  );
  const base = new Float32Array(result.length);
  const before = start?.render ? new Float32Array(result.length) : base;
  // Bound cached links across the whole stack. Keep the nearest layers
  // first and leave the ordinary face constraints enabled on overload.
  const supports: NonNullable<ReturnType<typeof panelSupport>>[] = [];
  let budget = 1_000_000;
  for (let i = below.length - 1; i >= 0 && budget > 0; i--) {
    // Let the shell follow the immediately underlying middle panel.
    // More distant layers still contribute their ordinary support.
    const adjacent = automatic && i > 0 && i === below.length - 1;
    const patch = panelSupport(
      upper,
      below[i],
      particles,
      rep,
      budget,
      adjacent ? 2.4 : automatic ? 1.75 : 1.5,
    );
    if (patch) {
      supports.push(patch);
      budget -= patch.count;
    }
  }
  const carry = supports.length ? new Float32Array(result.length) : undefined;
  const delta = new Float32Array(3 * mask.length);
  const spread = new Float32Array(delta.length);
  return (pose: Float32Array) => {
    base.set(result);
    if (start) {
      if (start.render) before.set(start.render(pose, base));
      start.before = before;
    }
    if (carry) {
      carry.fill(0);
      for (const support of supports) support.transfer(pose, carry);
      for (const p of particles) {
        const i = 3 * rep[p / 3];
        const length = carry[i] ** 2 + carry[i + 1] ** 2 + carry[i + 2] ** 2;
        const scale = length > 0.012 ** 2 ? 0.012 / Math.sqrt(length) : 1;
        for (let d = 0; d < 3; d++) result[i + d] += carry[i + d] * scale;
      }
    }
    for (const project of barriers) project(pose);
    for (const p of particles) {
      const i = 3 * rep[p / 3];
      for (let d = 0; d < 3; d++) delta[p + d] = result[i + d] - base[i + d];
      // Feather light touches before spreading. A resting crease should
      // not raise the whole panel by the added allowance.
      if (middle) {
        const sq = delta[p] ** 2 + delta[p + 1] ** 2 + delta[p + 2] ** 2;
        const gain = Math.min(1, Math.sqrt(sq) / 0.008);
        for (let d = 0; d < 3; d++) delta[p + d] *= gain;
      }
    }
    grid.smooth(delta, spread);
    for (let i = 0; i < result.length; i += 3) {
      const id = verts[i * 4 + 10];
      if (!mask[id]) continue;
      const p = 3 * id;
      // Spread pressure across seams. On sparse meshes blend in the
      // direct constraint so a large face cannot flatten out its contacts.
      const share = sample || automatic ? 0 : 0.25;
      let x = delta[p] * share + spread[p] * (1 - share);
      let y = delta[p + 1] * share + spread[p + 1] * (1 - share);
      let z = delta[p + 2] * share + spread[p + 2] * (1 - share);
      // Remove only the component that would undo a skin correction.
      // The seam can still slide sideways along the wearer's arm.
      const used = base[i] ** 2 + base[i + 1] ** 2 + base[i + 2] ** 2;
      let dot = base[i] * x + base[i + 1] * y + base[i + 2] * z;
      if (dot < 0 && used > 1e-12) {
        const k = dot / used;
        x -= k * base[i];
        y -= k * base[i + 1];
        z -= k * base[i + 2];
      }
      dot = Math.max(0, dot);
      // Clip just the layer displacement to the remaining sphere radius.
      const limit = (0.105 * mask[id]) / 255;
      const left = Math.max(0, limit * limit - used);
      const d2 = x * x + y * y + z * z;
      const t =
        d2 + 2 * dot <= left
          ? 1
          : (Math.sqrt(dot * dot + d2 * left) - dot) / d2;
      result[i] = base[i] + t * x;
      result[i + 1] = base[i + 1] + t * y;
      result[i + 2] = base[i + 2] + t * z;
    }
  };
}
