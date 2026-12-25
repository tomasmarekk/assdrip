// A skirt wraps both thighs. A flared hem can swing from the pelvis,
// while a closer cut needs support from the legs even in a quiet pose.
// Identify the broad band of shared hip/thigh weights produced by dress.rs.
// Require a front and a back across the middle so two trouser legs, narrow
// straps and rigs without these joints keep their normal skinning.
export function skirtSupport(
  verts: Float32Array,
  table: Float32Array,
  mask: Uint8Array,
  rep: Int32Array,
  particles: Int32Array,
  names: readonly string[],
) {
  const bone = (name: string) =>
    names.findIndex((n) => n.toLowerCase() === name);
  const hip = bone("pelvis"),
    left = bone("thigh_l"),
    right = bone("thigh_r");
  if (hip < 0 || left < 0 || right < 0) return;
  let minX = Infinity,
    maxX = -Infinity,
    front = -Infinity,
    back = Infinity,
    low = Infinity,
    high = -Infinity;
  const amount = new Float32Array(mask.length);
  for (const p of particles) {
    const id = p / 3,
      base = rep[id] * 12;
    if (!mask[id]) continue;
    let h = 0,
      l = 0,
      r = 0;
    const start = 2 * verts[base + 8],
      end = start + 2 * verts[base + 9];
    for (let i = start; i < end; i += 2) {
      if (table[i] === hip) h += table[i + 1];
      if (table[i] === left) l += table[i + 1];
      if (table[i] === right) r += table[i + 1];
    }
    const f = mask[id] / 255;
    amount[id] = f * Math.min(1, h * 10, (l + r) * 8);
    if (amount[id] < 0.35 || h + l + r < 0.92) continue;
    minX = Math.min(minX, verts[base]);
    maxX = Math.max(maxX, verts[base]);
    if (Math.min(l, r) > 0.05) {
      low = Math.min(low, verts[base + 1]);
      high = Math.max(high, verts[base + 1]);
      front = Math.max(front, verts[base + 2]);
      back = Math.min(back, verts[base + 2]);
    }
  }
  if (maxX - minX < 0.35 || front - back < 0.2) return;
  const pelvis = hip * 16;
  const thighs = [left * 16, right * 16];
  const axes = [0, 1, 2, 4, 5, 6, 8, 9, 10];
  const smooth = (fraction: number) => {
    const t = Math.max(0, Math.min(1, fraction));
    return t * t * (3 - 2 * t);
  };
  // Compare rotations in the same skinning palette. A whole-body turn
  // must not open the hem. For two rotations the matrix distance is
  // 2 sqrt(2) sin(angle / 2). Ease into full swing over roughly 19–41°.
  function stride(pose: Float32Array) {
    let distance = 0;
    let bend = 0;
    for (const thigh of thighs) {
      let sum = 0;
      let tilt = 0;
      for (const i of axes) {
        const sq = (pose[pelvis + i] - pose[thigh + i]) ** 2;
        sum += sq;
        if (i >= 4 && i <= 6) tilt += sq;
      }
      distance = Math.max(distance, sum);
      bend = Math.max(bend, tilt);
    }
    // The local vertical is insensitive to twisting about the leg. Its
    // chord length is 2 sin(angle / 2). Release the pull of the pelvis
    // as a thigh lifts, or the front panel drops behind a raised knee.
    return {
      swing: smooth((Math.sqrt(distance) - 0.47) / 0.52),
      lift: smooth((Math.sqrt(bend) - 0.33) / 0.35),
    };
  }
  const shift = new Float32Array(mask.length * 3);
  // Save the LBS pose. The shader needs the difference from that pose,
  // including stack offsets, while the solver uses the new support point.
  function support(
    target: Float32Array,
    pose: Float32Array,
    stack?: ArrayLike<number>,
    bodyHeight?: number,
  ) {
    // Scale by wearer height. A hem spanning a third of the body height
    // hugs the legs more closely than a full, flared skirt. Without a
    // leg envelope, retain the original pose-only support.
    const flare = bodyHeight
      ? smooth(((maxX - minX) / bodyHeight - 0.34) / 0.1)
      : 1;
    const { swing, lift } = stride(pose);
    const carry = bodyHeight ? (0.15 + 0.6 * flare) * (1 - lift) : 0.75;
    shift.set(target);
    for (const p of particles) {
      const f = amount[p / 3];
      if (!f) continue;
      const i = rep[p / 3],
        k = i * 12;
      const x = verts[k] + (stack?.[3 * i] ?? 0),
        y = verts[k + 1] + (stack?.[3 * i + 1] ?? 0),
        z = verts[k + 2] + (stack?.[3 * i + 2] ?? 0);
      for (let j = 0; j < 3; j++) {
        const q = pelvis + j;
        const t =
          pose[q] * x + pose[q + 4] * y + pose[q + 8] * z + pose[q + 12];
        target[p + j] += carry * f * (t - target[p + j]);
      }
    }
    if (flare === 1) return 1;
    const free = 0.18 + 0.82 * swing;
    return free + (1 - free) * flare;
  }
  return { pelvis, amount, shift, support, span: high - low };
}

// Horizontal slices of the moving legs form an inner envelope under the
// fabric. Hands approach from outside. Rasterize their inner faces in two
// side views. All three follow the pelvis horizontally, including yaw.
// Reuse the body contact samples and build the slices once per pose.
const directions = 20,
  cell = 0.018,
  size = 144;
const axisX = Array.from({ length: directions }, (_, i) =>
  Math.cos((2 * Math.PI * i) / directions),
);
const axisZ = Array.from({ length: directions }, (_, i) =>
  Math.sin((2 * Math.PI * i) / directions),
);

export function skirtContacts(
  verts: Float32Array,
  samples: number[],
  centers: Float32Array,
) {
  const inner = new Float32Array(directions * size);
  const outer = new Float32Array(2 * size * size);
  let minX = Infinity,
    maxX = -Infinity,
    floor = Infinity,
    top = -Infinity;
  for (let i = 0; i < verts.length; i += 12) {
    minX = Math.min(minX, verts[i]);
    maxX = Math.max(maxX, verts[i]);
    floor = Math.min(floor, verts[i + 1]);
    top = Math.max(top, verts[i + 1]);
  }
  const mid = (minX + maxX) / 2,
    height = top - floor;
  const legs: number[] = [],
    hands: number[] = [];
  for (let i = 0; i < samples.length; i++) {
    const k = 12 * samples[i];
    const x = Math.abs(verts[k] - mid),
      y = verts[k + 1] - floor;
    if (x < 0.166 * height && y < 0.62 * height) legs.push(3 * i);
    else if (x > 0.21 * height && y < 0.72 * height) hands.push(3 * i);
  }
  // The calf, foot and fingers move farther between frames than the
  // thigh. Allow a larger contact radius for them while retaining room
  // between the palm and hip. Inset samples lie 17 mm below the skin.
  const extremity = 0.038,
    thigh = 0.024;
  const reach = Math.ceil(extremity / cell);
  let ox = 0,
    oy = 0,
    oz = 0,
    c = 1,
    s = 0;
  function build(pose: Float32Array, pelvis: number) {
    const y0 = floor + 0.5 * height;
    ox = mid * pose[pelvis] + y0 * pose[pelvis + 4] + pose[pelvis + 12];
    oy =
      mid * pose[pelvis + 1] +
      y0 * pose[pelvis + 5] +
      pose[pelvis + 13] -
      0.5 * height;
    oz = mid * pose[pelvis + 2] + y0 * pose[pelvis + 6] + pose[pelvis + 14];
    const len = Math.hypot(pose[pelvis], pose[pelvis + 2]);
    c = len > 1e-6 ? pose[pelvis] / len : 1;
    s = len > 1e-6 ? pose[pelvis + 2] / len : 0;
    inner.fill(-Infinity);
    for (const i of legs) {
      const dx = centers[i] - ox,
        dz = centers[i + 2] - oz;
      const x = dx * c + dz * s,
        y = (centers[i + 1] - oy) / cell,
        z = dz * c - dx * s;
      const row = Math.round(y);
      const radius =
        verts[12 * samples[i / 3] + 1] - floor < height * 0.36
          ? extremity
          : thigh;
      for (
        let r = Math.max(0, row - reach);
        r <= Math.min(size - 1, row + reach);
        r++
      ) {
        const sq = radius ** 2 - ((r - y) * cell) ** 2;
        if (sq <= 0) continue;
        const span = Math.sqrt(sq);
        for (let d = 0; d < directions; d++) {
          const k = r * directions + d;
          inner[k] = Math.max(inner[k], x * axisX[d] + z * axisZ[d] + span);
        }
      }
    }
    outer.fill(Infinity);
    for (const i of hands) {
      const dx = centers[i] - ox,
        dz = centers[i + 2] - oz;
      const x = dx * c + dz * s,
        y = (centers[i + 1] - oy) / cell,
        z = (dz * c - dx * s) / cell + size / 2;
      const base = x > 0 ? 0 : size * size;
      const row = Math.round(y),
        col = Math.round(z);
      for (
        let r = Math.max(0, row - reach);
        r <= Math.min(size - 1, row + reach);
        r++
      ) {
        for (
          let u = Math.max(0, col - reach);
          u <= Math.min(size - 1, col + reach);
          u++
        ) {
          const sq = extremity ** 2 - ((r - y) ** 2 + (u - z) ** 2) * cell ** 2;
          if (sq <= 0) continue;
          const key = base + r * size + u;
          outer[key] = Math.min(outer[key], Math.abs(x) - Math.sqrt(sq));
        }
      }
    }
  }
  function drape(world: Float32Array, p: number, f: number) {
    const y = (world[p + 1] - oy) / cell,
      r = Math.floor(y);
    if (r < 0 || r >= size - 1) return;
    const dx = world[p] - ox,
      dz = world[p + 2] - oz;
    const x = dx * c + dz * s,
      z = dz * c - dx * s;
    const u = z / cell + size / 2,
      col = Math.floor(u);
    let offsetX = 0,
      offsetZ = 0;
    if (col >= 0 && col < size - 1) {
      const k = (x > 0 ? 0 : size * size) + r * size + col;
      const a = Math.abs(x);
      const low =
        Math.min(a, outer[k]) * (1 - (u - col)) +
        Math.min(a, outer[k + 1]) * (u - col);
      const high =
        Math.min(a, outer[k + size]) * (1 - (u - col)) +
        Math.min(a, outer[k + size + 1]) * (u - col);
      const push = a - low * (1 - (y - r)) - high * (y - r);
      // A hand far inside the projected silhouette may be on the
      // opposite side of a fold. Do not pull cloth all the way across.
      if (push > 0)
        offsetX =
          -Math.sign(x) * Math.max(0, Math.min(push, 0.5 * f, 0.16 - push));
    }
    let depth = Infinity,
      dir = 0;
    for (let d = 0; d < directions; d++) {
      const k = r * directions + d;
      const limit =
        y === r
          ? inner[k]
          : inner[k] * (1 - (y - r)) + inner[k + directions] * (y - r);
      const gap = limit - ((x + offsetX) * axisX[d] + z * axisZ[d]);
      if (!(gap > 0)) {
        depth = 0;
        break;
      }
      if (gap < depth) {
        depth = gap;
        dir = d;
      }
    }
    // A knee entering the skirt from below lifts it up the slope of
    // the leg. Project onto the local tangent plane using its unscaled
    // normal (axisX, -slope, axisZ), bounding the entire 3D correction.
    let slope = 0;
    if (depth && r > 0 && r + 2 < size) {
      const k = r * directions + dir;
      const a = inner[k - directions],
        b = inner[k + 2 * directions];
      if (Number.isFinite(a) && Number.isFinite(b))
        slope = (b - a) / (3 * cell);
    }
    const normSq = 1 + slope * slope;
    const lift = Math.min(depth / normSq, (0.15 * f) / Math.sqrt(normSq));
    offsetX += lift * axisX[dir];
    offsetZ += lift * axisZ[dir];
    world[p] += offsetX * c - offsetZ * s;
    world[p + 1] -= lift * slope;
    world[p + 2] += offsetX * s + offsetZ * c;
  }
  return {
    build,
    drape,
    height,
    bytes:
      inner.byteLength + outer.byteLength + 8 * (legs.length + hands.length),
  };
}
