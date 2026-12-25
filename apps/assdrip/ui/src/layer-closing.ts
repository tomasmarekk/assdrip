import type { FabricLayer } from "./movement.ts";

// The fitted contacts describe adjacent panels. At a bend a sleeve can
// instead catch a vest hem that was far away in the fitting pose. Find
// those new neighbours from this frame, including after a seek.
export function closingPanels(
  layers: readonly FabricLayer[],
  world: Float32Array,
  raw: Float32Array,
) {
  const count = world.length / 3;
  const rest = new Float32Array(world.length);
  const motion = new Float32Array(world.length);
  const joint = new Int32Array(count).fill(-1);
  const weights = new Float32Array(count);
  const bins = new Int32Array(32768),
    next = new Int32Array(count);
  const hash = (k: number) => Math.imul(k, 0x9e3779b1) >>> 17;
  const radius = 0.027;
  const width = radius * 2;
  const cell = (x: number, y: number, z: number) =>
    Math.floor(x) * 1048576 + Math.floor(y) * 1024 + Math.floor(z);
  // Keep just the first render corner at each material point. This
  // is the same representative consumed by the pressure pass.
  let base = 0;
  const panels = layers.map(({ verts, table, stack }) => {
    const seen = new Set<number>(),
      ids: number[] = [];
    for (let i = 0; i < verts.length; i += 12) {
      const id = verts[i + 10];
      if (seen.has(id)) continue;
      seen.add(id);
      const p = base + i / 4;
      ids.push(p);
      for (let d = 0; d < 3; d++)
        rest[p + d] = verts[i + d] + (stack?.[i / 4 + d] ?? 0);
      // The dominant bone carries the closing direction through turns
      // without blending away the normal on a strongly twisted sleeve.
      let best = 0;
      for (
        let k = 2 * verts[i + 8], end = k + 2 * verts[i + 9];
        k < end;
        k += 2
      ) {
        if (table[k + 1] > best) {
          best = table[k + 1];
          joint[p / 3] = 16 * table[k];
        }
      }
    }
    base += verts.length / 4;
    return Int32Array.from(ids);
  });
  const radiusSq = radius * radius;

  function step(pose: Float32Array) {
    bins.fill(-1);
    weights.fill(0);
    motion.fill(0);
    let remaining = 2_000_000;
    for (let i = 0; i < panels.length; i++) {
      const points = panels[i];
      if (i > 0)
        for (const p of points) {
          const x = world[p],
            y = world[p + 1],
            z = world[p + 2];
          // With bin width twice the search radius the eight neighbouring
          // cells cover the whole search sphere, including negative axes.
          const start = cell(x / width - 0.5, y / width - 0.5, z / width - 0.5);
          const m = joint[p / 3];
          for (let v = 0; v < 8; v++) {
            const h = hash(
              start + (v >> 2) * 1048576 + ((v >> 1) & 1) * 1024 + (v & 1),
            );
            for (let q = bins[h]; q >= 0; q = next[q / 3]) {
              // Bounded work even on coincident scans. Keep the existing
              // fitted contacts on overload, never a partial correction.
              if (--remaining < 0) {
                motion.fill(0);
                return;
              }
              const dx = x - world[q],
                dy = y - world[q + 1],
                dz = z - world[q + 2];
              const sq = dx * dx + dy * dy + dz * dz;
              if (sq >= radiusSq) continue;
              const a = rest[p] - rest[q],
                b = rest[p + 1] - rest[q + 1],
                c = rest[p + 2] - rest[q + 2];
              const span = a * a + b * b + c * c;
              if (span < 0.049 ** 2) continue;
              // Keep the side of the original gap even if the sleeve has
              // already passed through. Bone translations cancel here.
              const nx =
                  m < 0 ? a : pose[m] * a + pose[m + 4] * b + pose[m + 8] * c,
                ny =
                  m < 0
                    ? b
                    : pose[m + 1] * a + pose[m + 5] * b + pose[m + 9] * c,
                nz =
                  m < 0
                    ? c
                    : pose[m + 2] * a + pose[m + 6] * b + pose[m + 10] * c;
              const inv =
                1 / Math.sqrt(Math.max(1e-10, nx * nx + ny * ny + nz * nz));
              const depth = 0.021 - (nx * dx + ny * dy + nz * dz) * inv;
              if (depth <= 0) continue;
              // Skinning alone must have closed some of the distance.
              // Two nearby points pushed together by the fitted guard
              // should not trigger another repulsion at a static pose.
              const approach =
                Math.sqrt(span) -
                ((raw[p] - raw[q]) * nx +
                  (raw[p + 1] - raw[q + 1]) * ny +
                  (raw[p + 2] - raw[q + 2]) * nz) *
                  inv;
              if (approach <= 0.02) continue;
              const falloff = Math.min(1, (approach - 0.02) / 0.03);
              const w = (1 - sq / radiusSq) ** 2 * falloff;
              const k = Math.min(0.023, 1.15 * depth) * w * inv;
              motion[p] += k * nx;
              motion[p + 1] += k * ny;
              motion[p + 2] += k * nz;
              weights[p / 3] += w;
              motion[q] -= k * nx * (2 / 3);
              motion[q + 1] -= k * ny * (2 / 3);
              motion[q + 2] -= k * nz * (2 / 3);
              weights[q / 3] += w;
            }
          }
        }
      if (i + 1 < panels.length)
        for (const p of points) {
          const h = hash(
            cell(world[p] / width, world[p + 1] / width, world[p + 2] / width),
          );
          next[p / 3] = bins[h];
          bins[h] = p;
        }
    }
    for (const points of panels)
      for (const p of points) {
        const w = weights[p / 3];
        if (!w) continue;
        // Share the pressure 60:40 and feather isolated contacts.
        const k = 0.6 / Math.max(0.5, w);
        for (let d = 0; d < 3; d++) motion[p + d] *= k;
      }
  }
  return { motion, step };
}
