// Damped follow-through for the Studio preview. The travel budget is painted
// per topological point, so one UV seam cannot split into two particles.
export function fabricMotion(
  verts: Float32Array,
  table: Float32Array,
  mask: Uint8Array,
) {
  const count = verts.length / 12;
  const anchor = new Float32Array(3 * mask.length);
  const local = new Float32Array(3 * mask.length);
  const velocity = new Float32Array(3 * mask.length);
  const result = new Float32Array(3 * count);
  const unique = new Uint8Array(mask.length);
  const active: number[] = [];
  const render: number[] = [];
  for (let i = 0; i < count; i++) {
    const id = verts[12 * i + 10];
    if (id >= mask.length)
      throw Error("The fabric map does not match the garment.");
    if (!mask[id]) continue;
    render.push(i);
    if (!unique[id]) {
      unique[id] = 1;
      active.push(i);
    }
  }
  let initialized = false;
  function reset() {
    initialized = false;
    velocity.fill(0);
    local.fill(0);
    result.fill(0);
  }
  function advance(pose: Float32Array, seconds: number) {
    // Drop discontinuities on seek, loop or window resume. Subdivide long
    // display frames so the spring remains stable at low refresh rates.
    if (!(seconds > 0 && seconds <= 0.1)) reset();
    const steps = initialized ? Math.max(1, Math.ceil(seconds * 120)) : 1;
    const dt = seconds / steps;
    const drag = Math.exp(-10 * dt);
    for (const index of active) {
      const start = index * 12;
      const k = verts[start + 10];
      const f = mask[k] / 255;
      const p = k * 3;
      const x = verts[start],
        y = verts[start + 1],
        z = verts[start + 2];
      let ax = 0,
        ay = 0,
        az = 0;
      const first = verts[start + 8] * 2,
        end = first + 2 * verts[start + 9];
      for (let j = first; j < end; j += 2) {
        const m = table[j] * 16,
          w = table[j + 1];
        ax +=
          w * (x * pose[m] + y * pose[m + 4] + z * pose[m + 8] + pose[m + 12]);
        ay +=
          w *
          (x * pose[m + 1] + y * pose[m + 5] + z * pose[m + 9] + pose[m + 13]);
        az +=
          w *
          (x * pose[m + 2] + y * pose[m + 6] + z * pose[m + 10] + pose[m + 14]);
      }
      if (initialized) {
        const dx = ((ax - anchor[p]) * f) / steps,
          dy = ((ay - anchor[p + 1]) * f) / steps,
          dz = ((az - anchor[p + 2]) * f) / steps;
        let u = local[p],
          v = local[p + 1],
          w = local[p + 2];
        let du = velocity[p],
          dv = velocity[p + 1],
          dw = velocity[p + 2];
        const stiffness = 510 - 310 * f,
          limit = 0.045 * f;
        for (let s = 0; s < steps; s++) {
          u -= dx;
          v -= dy;
          w -= dz;
          du = (du - u * stiffness * dt) * drag;
          dv = (dv - (v * stiffness + 2.4 * f) * dt) * drag;
          dw = (dw - w * stiffness * dt) * drag;
          u += du * dt;
          v += dv * dt;
          w += dw * dt;
          const sq = u * u + v * v + w * w;
          if (sq > limit * limit) {
            const scale = limit / Math.sqrt(sq);
            const outward = Math.max(0, (du * u + dv * v + dw * w) / sq);
            du -= u * outward;
            dv -= v * outward;
            dw -= w * outward;
            u *= scale;
            v *= scale;
            w *= scale;
          }
        }
        local[p] = u;
        local[p + 1] = v;
        local[p + 2] = w;
        velocity[p] = du;
        velocity[p + 1] = dv;
        velocity[p + 2] = dw;
      }
      anchor[p] = ax;
      anchor[p + 1] = ay;
      anchor[p + 2] = az;
    }
    initialized = true;
    for (const i of render) {
      const src = 3 * verts[12 * i + 10],
        dst = 3 * i;
      result[dst] = local[src];
      result[dst + 1] = local[src + 1];
      result[dst + 2] = local[src + 2];
    }
  }
  return {
    advance,
    reset,
    result,
    mask,
    bytes:
      anchor.byteLength * 3 +
      result.byteLength +
      mask.byteLength +
      8 * (render.length + active.length),
  };
}
