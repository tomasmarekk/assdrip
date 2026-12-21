// Contact against trousers can squeeze a double-sided hem until the lining
// is visible through a coarse triangle. Match opposing surfaces once on
// the fitted mesh, then verify the projection again in the animated pose.
// This pass only adjusts the render transfer on fully painted triangles.
export function panelPairs(
  verts: Float32Array,
  rep: Int32Array,
  moving: Int32Array,
  indices: Uint32Array,
  mask: Uint8Array,
) {
  const pitch = 0.024;
  const cell = (x: number, y: number, z: number) =>
    Math.floor(x / pitch) * 1048576 +
    Math.floor(y / pitch) * 1024 +
    Math.floor(z / pitch);
  const grid = new Map<number, number>();
  const list = new Int32Array(mask.length);
  for (const p of moving) {
    const id = p / 3,
      i = rep[id] * 12,
      k = cell(verts[i], verts[i + 1], verts[i + 2]);
    list[id] = grid.get(k) ?? -1;
    grid.set(k, id);
  }
  const pairs: number[] = [];
  // Limit work on pathological scans. Never apply a partial binding.
  let budget = 2_000_000;
  const safe = new Float32Array(mask.length).fill(0.002);

  const corner = (k: number) => verts[12 * indices[k] + 10];
  for (let i = 0; i < indices.length; i += 3) {
    const a = corner(i),
      b = corner(i + 1),
      c = corner(i + 2);
    if (!mask[a] && !mask[b] && !mask[c]) continue;
    const A = 12 * rep[a],
      B = 12 * rep[b],
      C = 12 * rep[c];
    const x = verts[A],
      y = verts[A + 1],
      z = verts[A + 2];
    const u = verts[B] - x,
      v = verts[B + 1] - y,
      w = verts[B + 2] - z;
    const r = verts[C] - x,
      s = verts[C + 1] - y,
      t = verts[C + 2] - z;
    const uu = u * u + v * v + w * w,
      rr = r * r + s * s + t * t,
      ur = u * r + v * s + w * t;
    const length = Math.max(uu, rr, uu + rr - 2 * ur);
    // One quarter of the shortest adjacent altitude, including thin trim.
    const limit =
      Math.sqrt(Math.max(0, uu * rr - ur * ur) / Math.max(1e-12, length)) *
      0.25;
    safe[a] = Math.min(safe[a], limit);
    safe[b] = Math.min(safe[b], limit);
    safe[c] = Math.min(safe[c], limit);
    if (
      length < 0.022 ** 2 ||
      length > 0.08 ** 2 ||
      !mask[a] ||
      !mask[b] ||
      !mask[c]
    )
      continue;
    const det = uu * rr - ur * ur;
    if (det < 1e-10) continue;
    const norm = 1 / Math.sqrt(det);
    const nx = (v * t - s * w) * norm,
      ny = (w * r - t * u) * norm,
      nz = (u * s - v * r) * norm;
    const ox = x + (u + r) / 3,
      oy = y + (v + s) / 3,
      oz = z + (w + t) / 3;
    const start = cell(ox, oy, oz);
    const bound = Math.ceil((Math.sqrt(length) * 0.67 + 0.001) / pitch);
    let count = 0;
    cells: for (let I = -bound; I <= bound; I++)
      for (let J = -bound; J <= bound; J++)
        for (let K = -bound; K <= bound; K++) {
          if (--budget < 0) return;
          for (
            let d = grid.get(start + I * 1048576 + J * 1024 + K) ?? -1;
            d >= 0;
            d = list[d]
          ) {
            if (--budget < 0) return;
            const D = rep[d] * 12;
            if (
              verts[D + 3] * nx + verts[D + 4] * ny + verts[D + 5] * nz >
              -0.75
            )
              continue;
            const dx = verts[D] - x,
              dy = verts[D + 1] - y,
              dz = verts[D + 2] - z;
            const gap = -(dx * nx + dy * ny + dz * nz);
            if (gap < 0.001 || gap > 0.006) continue;
            const du = dx * u + dy * v + dz * w,
              dr = dx * r + dy * s + dz * t;
            const beta = (du * rr - dr * ur) / det,
              gamma = (dr * uu - du * ur) / det;
            if (beta < -0.045 || gamma < -0.045 || beta + gamma > 1.045)
              continue;
            pairs.push(a, b, c, d);
            if (pairs.length > 4 * 32768) return;
            if (++count >= 16) break cells;
          }
        }
  }
  // A single short edge shared with another face can rule out a
  // correction. Wait until all incident faces have been examined.
  const selected: number[] = [],
    points = new Set<number>();
  for (let j = 0; j < pairs.length; j += 4) {
    const limit = Math.min(
      safe[pairs[j]],
      safe[pairs[j + 1]],
      safe[pairs[j + 2]],
    );
    if (limit < 0.00045) continue;
    for (let k = 0; k < 4; k++) {
      const offset = 3 * pairs[j + k];
      selected.push(offset);
      points.add(offset);
    }
    selected.push(limit);
  }
  if (!selected.length) return;
  const links = Float32Array.from(selected),
    ids = Int32Array.from(points);
  const caps = Float32Array.from(ids, (p) => safe[p / 3]);
  function correct(
    display: Float32Array,
    base: Float32Array,
    world: Float32Array,
  ) {
    for (const i of ids) {
      world[i] = base[i] + display[i];
      world[i + 1] = base[i + 1] + display[i + 1];
      world[i + 2] = base[i + 2] + display[i + 2];
    }
    for (let j = 0; j < links.length; j += 5) {
      const a = links[j] | 0,
        b = links[j + 1] | 0,
        c = links[j + 2] | 0,
        d = links[j + 3] | 0;
      const x = world[a],
        y = world[a + 1],
        z = world[a + 2];
      const u = world[b] - x,
        v = world[b + 1] - y,
        w = world[b + 2] - z;
      const r = world[c] - x,
        s = world[c + 1] - y,
        t = world[c + 2] - z;
      const nx = v * t - s * w,
        ny = w * r - t * u,
        nz = u * s - v * r;
      const len = Math.sqrt(nx * nx + ny * ny + nz * nz);
      if (len < 1e-6) continue;
      const dx = world[d] - x,
        dy = world[d + 1] - y,
        dz = world[d + 2] - z;
      const offset = (dx * nx + dy * ny + dz * nz) / len;
      if (offset < -0.0009 || offset > 0.005) continue;
      const uu = u * u + v * v + w * w,
        rr = r * r + s * s + t * t,
        ur = u * r + v * s + w * t;
      const du = dx * u + dy * v + dz * w,
        dr = dx * r + dy * s + dz * t;
      const beta = (du * rr - dr * ur) / (len * len),
        gamma = (dr * uu - du * ur) / (len * len);
      if (beta < -0.05 || gamma < -0.05 || beta + gamma > 1.05) continue;
      const gain = Math.min(links[j + 4], offset + 0.0009) / len;
      for (let m = 0; m < 3; m++) {
        const p = links[j + m] | 0;
        world[p] += nx * gain;
        world[p + 1] += ny * gain;
        world[p + 2] += nz * gain;
      }
    }
    // Multiple faces can share a vertex. Bound the total correction,
    // then enforce that vertex's original painted travel limit.
    for (let i = 0; i < ids.length; i++) {
      const p = ids[i];
      const dx = world[p] - (base[p] + display[p]),
        dy = world[p + 1] - (base[p + 1] + display[p + 1]),
        dz = world[p + 2] - (base[p + 2] + display[p + 2]);
      const sq = dx * dx + dy * dy + dz * dz;
      if (sq < 1e-14) continue;
      const scale = Math.min(1, caps[i] / Math.sqrt(sq));
      const x = display[p] + scale * dx,
        y = display[p + 1] + scale * dy,
        z = display[p + 2] + scale * dz;
      const f = Math.min(
        1,
        (0.105 * mask[p / 3]) /
          255 /
          Math.max(1e-8, Math.sqrt(x * x + y * y + z * z)),
      );
      display[p] = x * f;
      display[p + 1] = y * f;
      display[p + 2] = z * f;
    }
  }
  return {
    correct,
    ids,
    bytes: ids.byteLength + caps.byteLength + links.byteLength,
  };
}
