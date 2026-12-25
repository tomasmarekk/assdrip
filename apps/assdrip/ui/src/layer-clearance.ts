import { Triangle, Vector3 } from "three";
import type { FabricLayer } from "./movement.ts";

// Final pressure can move the lining past its fitted triangle. Cache
// nearby faces on both sides of each gap, then re-evaluate their shape in
// the displayed pose. Only supplement front-facing contacts. The earlier
// signed-side guard stays in charge of reversed faces and inside linings.
export function panelClearance(
  layers: readonly FabricLayer[],
  world: Float32Array,
  coverage?: Float32Array,
) {
  if (
    layers.length < 2 ||
    layers.some((l) => !l.movement || !l.indices?.length)
  )
    return;
  const count = world.length / 3;
  const rest = new Float32Array(world.length);
  const corner = new Int32Array(count);
  const bins = new Int32Array(65536);
  const next = new Int32Array(count);
  const reach = 0.042;
  const cell = 2 * reach;
  const hash = (x: number, y: number, z: number) =>
    Math.imul(x * 1048576 + y * 1024 + z, 0x9e3779b1) >>> 16;

  // Coordinate offsets are global across the rendered stack. Map UV
  // duplicates to one material point before distributing a face load.
  let base = 0;
  const parts = layers.map(({ verts, stack, indices, movement }) => {
    const ids: number[] = [];
    const map = new Int32Array(movement!.mask.length).fill(-1);
    for (let i = 0; i < verts.length; i += 12) {
      const u = base + i / 4,
        id = verts[i + 10];
      if (map[id] < 0) {
        map[id] = u;
        ids.push(u);
      }
      corner[u / 3] = map[id];
      for (let d = 0; d < 3; d++)
        rest[u + d] = verts[i + d] + (stack?.[i / 4 + d] ?? 0);
    }
    const faces = Int32Array.from(indices!, (i) => corner[base / 3 + i]);
    base += verts.length / 4;
    return { ids: Int32Array.from(ids), faces };
  });

  const p = new Vector3(),
    match = new Vector3(),
    tri = new Triangle(),
    normal = new Vector3();
  const lo = new Vector3(),
    hi = new Vector3();
  // A dense scan or stacks of coincident shells must not cause
  // unbounded bind time or a partially active set of contacts.
  let visits = 4_000_000,
    remaining = 300_000;
  function bind(index: number) {
    const ranges: number[] = [],
      pairs: number[] = [],
      spacing: number[] = [];
    const below = parts.slice(0, index),
      above = [parts[index]];
    // Either an upper corner crosses a lower panel, or an inner corner
    // pokes up through the interior of a coarse covering face.
    for (const toPoint of [true, false]) {
      bins.fill(-1);
      for (const { ids } of toPoint ? above : below)
        for (const u of ids) {
          const bin = hash(
            Math.floor(rest[u] / cell),
            Math.floor(rest[u + 1] / cell),
            Math.floor(rest[u + 2] / cell),
          );
          next[u / 3] = bins[bin];
          bins[bin] = u;
        }
      for (const { faces } of toPoint ? below : above)
        for (let f = 0; f < faces.length; f += 3) {
          const u = faces[f],
            v = faces[f + 1],
            w = faces[f + 2];
          const { a, b, c } = tri;
          a.fromArray(rest, u);
          b.fromArray(rest, v);
          c.fromArray(rest, w);
          tri.getNormal(normal);
          if (!toPoint) normal.negate();
          lo.copy(a).min(b).min(c).subScalar(reach).divideScalar(cell).floor();
          hi.copy(a).max(b).max(c).addScalar(reach).divideScalar(cell).floor();
          const start = pairs.length;
          for (let x = lo.x; x <= hi.x; x++)
            for (let y = lo.y; y <= hi.y; y++)
              for (let z = lo.z; z <= hi.z; z++) {
                if (--visits < 0) return;
                for (let q = bins[hash(x, y, z)]; q >= 0; q = next[q / 3]) {
                  if (--visits < 0) return;
                  p.fromArray(rest, q);
                  const gap =
                    (p.x - a.x) * normal.x +
                    (p.y - a.y) * normal.y +
                    (p.z - a.z) * normal.z;
                  if (gap < 0.00001 || gap > reach) continue;
                  tri.closestPointToPoint(p, match);
                  const sq = match.distanceToSquared(p);
                  if (sq >= reach ** 2 || sq - gap * gap > 0.036 ** 2) continue;
                  if (--remaining < 0) return;
                  // Cache how much of each outer corner rests above
                  // a lining in the fitted stack. Fade from 20 to 32 mm,
                  // independently of the current pose or previous frame.
                  if (toPoint && coverage) {
                    const weight = Math.min(1, (0.032 - Math.sqrt(sq)) / 0.012);
                    coverage[q / 3] = Math.max(coverage[q / 3], weight);
                  }
                  pairs.push(q);
                  spacing.push(gap);
                }
              }
          if (pairs.length > start)
            ranges.push(u, v, w, toPoint ? 1 : 0, pairs.length);
        }
    }
    return {
      ranges: Int32Array.from(ranges),
      pairs: Int32Array.from(pairs),
      spacing: Float32Array.from(spacing),
    };
  }

  const patches: NonNullable<ReturnType<typeof bind>>[] = [];
  let links = 0;
  for (let i = 1; i < layers.length; i++) {
    const patch = bind(i);
    if (!patch) return;
    links += patch.pairs.length;
    patches.push(patch);
  }
  if (!links) return;
  const force = new Float32Array(world.length),
    weights = new Float32Array(count);

  function step(index: number) {
    const { ranges, pairs, spacing } = patches[index - 1];
    // An outer shell over a middle layer needs slightly more separation.
    // Avoid grabbing the back of a folded panel through several layers.
    const clearance = index > 1 ? 0.005 : 0.003;
    const radius = index > 1 ? 0.009 : layers.length > 2 ? 0.012 : 0.008;
    const ids = parts[index].ids;
    for (const p of ids) {
      force[p] = force[p + 1] = force[p + 2] = 0;
      weights[p / 3] = 0;
    }
    let active = false;
    for (let f = 0, k = 0; f < ranges.length; f += 5) {
      const u = ranges[f],
        v = ranges[f + 1],
        w = ranges[f + 2],
        toPoint = ranges[f + 3],
        end = ranges[f + 4];
      const ax = world[u],
        ay = world[u + 1],
        az = world[u + 2];
      const ex = world[v] - ax,
        ey = world[v + 1] - ay,
        ez = world[v + 2] - az;
      const fx = world[w] - ax,
        fy = world[w + 1] - ay,
        fz = world[w + 2] - az;
      const nx = ey * fz - ez * fy,
        ny = ez * fx - ex * fz,
        nz = ex * fy - ey * fx;
      const n2 = nx * nx + ny * ny + nz * nz;
      if (n2 < 1e-14) {
        k = end;
        continue;
      }
      const inv = 1 / Math.sqrt(n2);
      for (; k < end; k++) {
        const q = pairs[k];
        const dx = world[q] - ax,
          dy = world[q + 1] - ay,
          dz = world[q + 2] - az;
        const d = (nx * dx + ny * dy + nz * dz) * inv * (toPoint ? 1 : -1);
        const gap = Math.min(clearance, spacing[k] * 0.95);
        if (d <= -radius || d >= gap) continue;
        // Project onto the current triangle. Taper around the boundary
        // so the neighbouring faces hand over pressure continuously.
        const b =
          ((dy * fz - dz * fy) * nx +
            (dz * fx - dx * fz) * ny +
            (dx * fy - dy * fx) * nz) /
          n2;
        if (b < -0.08 || b > 1.08) continue;
        const c =
          ((ey * dz - ez * dy) * nx +
            (ez * dx - ex * dz) * ny +
            (ex * dy - ey * dx) * nz) /
          n2;
        const a = 1 - b - c;
        if (c < -0.08 || a < -0.08) continue;
        const fade = Math.min(
          1,
          (radius - Math.abs(d)) / 0.006,
          (Math.min(a, b, c) + 0.08) / 0.13,
        );
        // With only two pieces, settle the last millimetre of the gap.
        // Where a middle panel has to yield, keep a little more room.
        const load =
          layers.length === 2 ? Math.min(1, Math.max(0, 1 - d / 0.001)) : 1;
        const gain = load * Math.min(0.012, gap - d) * inv * fade;
        active = true;
        if (toPoint) {
          force[q] += nx * gain;
          force[q + 1] += ny * gain;
          force[q + 2] += nz * gain;
          weights[q / 3] += fade;
        } else
          for (let j = 0; j < 3; j++) {
            const p = ranges[f + j];
            const weight = Math.max(0, j === 0 ? a : j === 1 ? b : c);
            const t = gain * weight;
            force[p] += nx * t;
            force[p + 1] += ny * t;
            force[p + 2] += nz * t;
            weights[p / 3] += weight * fade;
          }
      }
    }
    if (!active) return;
    for (const p of ids) {
      const weight = weights[p / 3];
      if (weight > 0)
        for (let j = 0; j < 3; j++) force[p + j] /= Math.max(0.5, weight);
    }
    return true;
  }
  let start = 0;
  return layers.map((layer, index) => {
    const end = start + layer.verts.length / 4;
    const local = force.subarray(start, end);
    start = end;
    return () => (index > 0 && step(index) ? local : undefined);
  });
}
