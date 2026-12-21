import { skirtContacts, skirtSupport } from "./drape.ts";

// The same joint palette and vertex layout as the vertex shader. Skin only
// moving particles, their fixed neighbours and the body's contact samples.
function skinPoint(
  verts: Float32Array,
  table: Float32Array,
  pose: Float32Array,
  index: number,
  dest: Float32Array,
  p: number,
  inset = 0,
  stack?: ArrayLike<number>,
) {
  const i = index * 12;
  const x = verts[i] - inset * verts[i + 3] + (stack?.[index * 3] ?? 0);
  const y = verts[i + 1] - inset * verts[i + 4] + (stack?.[index * 3 + 1] ?? 0);
  const z = verts[i + 2] - inset * verts[i + 5] + (stack?.[index * 3 + 2] ?? 0);
  let a = 0,
    b = 0,
    c = 0;
  const first = verts[i + 8] * 2,
    end = first + 2 * verts[i + 9];
  for (let j = first; j < end; j += 2) {
    const m = table[j] * 16,
      w = table[j + 1];
    a += w * (x * pose[m] + y * pose[m + 4] + z * pose[m + 8] + pose[m + 12]);
    b +=
      w * (x * pose[m + 1] + y * pose[m + 5] + z * pose[m + 9] + pose[m + 13]);
    c +=
      w * (x * pose[m + 2] + y * pose[m + 6] + z * pose[m + 10] + pose[m + 14]);
  }
  dest[p] = end === first ? x : a;
  dest[p + 1] = end === first ? y : b;
  dest[p + 2] = end === first ? z : c;
}

// Moving, overlapping spheres offset into the skin. Use one sample per
// occupied rest voxel. Rebuild a shared broad phase once per pose, never
// once per garment. Contact remains an approximation near tight folds.
export function bodyContacts(verts: Float32Array, table: Float32Array) {
  const samples: number[] = [];
  const cell = (x: number, y: number, z: number) =>
    Math.floor(x) * 1048576 + Math.floor(y) * 1024 + Math.floor(z);
  const seen = new Set<number>();
  for (let i = 0; i < verts.length; i += 12) {
    const k = cell(
      verts[i] / 0.016,
      verts[i + 1] / 0.016,
      verts[i + 2] / 0.016,
    );
    if (seen.has(k)) continue;
    seen.add(k);
    samples.push(i / 12);
  }
  const centers = new Float32Array(samples.length * 3);
  // With a 17 mm inset these spheres cover an 18 mm radius at the skin
  // plane, spanning gaps between samples without lifting cloth over 8 mm.
  const radius = 0.025,
    width = radius * 2;
  const buckets = new Map<number, number>();
  const next = new Int32Array(samples.length * 8);
  const skirt = skirtContacts(verts, samples, centers);
  let prepared = -1;
  function envelope(pose: Float32Array, pelvis: number) {
    if (prepared !== pelvis) skirt.build(pose, pelvis);
    prepared = pelvis;
    return skirt.drape;
  }
  function poseBody(pose: Float32Array) {
    prepared = -1;
    buckets.clear();
    for (let i = 0; i < samples.length; i++) {
      const p = 3 * i;
      skinPoint(verts, table, pose, samples[i], centers, p, radius - 0.008);
      const base = cell(
        centers[p] / width - 0.5,
        centers[p + 1] / width - 0.5,
        centers[p + 2] / width - 0.5,
      );
      for (let j = 0; j < 8; j++) {
        const key = base + (j >> 2) * 1048576 + ((j >> 1) & 1) * 1024 + (j & 1);
        const link = i * 8 + j;
        next[link] = buckets.get(key) ?? -1;
        buckets.set(key, link);
      }
    }
  }
  function pushOut(world: Float32Array, p: number) {
    const x = world[p],
      y = world[p + 1],
      z = world[p + 2];
    let best = radius * radius,
      nearest = -1;
    for (
      let link = buckets.get(cell(x / width, y / width, z / width)) ?? -1;
      link >= 0;
      link = next[link]
    ) {
      const j = (link >> 3) * 3;
      const a = x - centers[j],
        b = y - centers[j + 1],
        c = z - centers[j + 2];
      const sq = a * a + b * b + c * c;
      if (sq < best) {
        best = sq;
        nearest = j;
      }
    }
    if (nearest < 0 || best < 1e-14) return;
    const gain = radius / Math.sqrt(best) - 1;
    for (let j = 0; j < 3; j++)
      world[p + j] += (world[p + j] - centers[nearest + j]) * gain;
  }
  return {
    poseBody,
    pushOut,
    envelope,
    bytes:
      centers.byteLength + next.byteLength + samples.length * 8 + skirt.bytes,
  };
}

// Stretch constraints on triangle edges, softer bending constraints between
// opposite tips of adjacent faces. Split render vertices share one particle.
function fabricLinks(
  verts: Float32Array,
  indices: Uint32Array,
  mask: Uint8Array,
  rep: Int32Array,
) {
  const edges = new Map<number, number>();
  const pairs: number[] = [];
  function link(a: number, b: number, stiffness: number) {
    if (a === b || !(mask[a] || mask[b])) return;
    const i = rep[a] * 12,
      j = rep[b] * 12;
    const length = Math.hypot(
      verts[i] - verts[j],
      verts[i + 1] - verts[j + 1],
      verts[i + 2] - verts[j + 2],
    );
    // Do not impose long diagonal springs across open or degenerate cuts.
    if (stiffness < 0.5 && length > 0.12) return;
    const wa = mask[a] ** 2,
      wb = mask[b] ** 2;
    pairs.push(
      3 * a,
      3 * b,
      length,
      (stiffness * wa) / (wa + wb),
      (stiffness * wb) / (wa + wb),
    );
  }
  function edge(a: number, b: number, tip: number) {
    if (a === b) return;
    const key = Math.min(a, b) * mask.length + Math.max(a, b);
    const opposite = edges.get(key);
    if (opposite === undefined) {
      edges.set(key, tip);
      link(a, b, 0.88);
    } else link(opposite, tip, 0.16);
  }
  for (let i = 0; i < indices.length; i += 3) {
    const a = verts[12 * indices[i] + 10],
      b = verts[12 * indices[i + 1] + 10],
      c = verts[12 * indices[i + 2] + 10];
    edge(a, b, c);
    edge(b, c, a);
    edge(c, a, b);
  }
  // Also couple coincident cuts from source meshes that duplicate points
  // at UV seams. A deliberately painted boundary must remain independent.
  const weld = new Map<string, number>();
  const seams = new Map<number, number[]>();
  for (let id = 0; id < rep.length; id++) {
    if (!mask[id] || rep[id] < 0) continue;
    const i = rep[id] * 12;
    const key = [verts[i], verts[i + 1], verts[i + 2]]
      .map((u) => Math.round(u * 10000))
      .join("/");
    const group = key + "/" + mask[id];
    const other = weld.get(group);
    if (other === undefined) weld.set(group, id);
    else {
      link(other, id, 1);
      const points = seams.get(other) ?? [other * 3];
      points.push(id * 3);
      seams.set(other, points);
    }
  }
  const joins: number[] = [];
  for (const points of seams.values()) {
    joins.push(points.length);
    for (const p of points) joins.push(p);
  }
  return { pairs: new Float32Array(pairs), joins: new Uint32Array(joins) };
}

function solveLinks(
  pairs: Float32Array,
  world: Float32Array,
  stretch = 0,
) {
  for (let i = 0; i < pairs.length; i += 5) {
    const a = pairs[i],
      b = pairs[i + 1];
    const x = world[a] - world[b],
      y = world[a + 1] - world[b + 1],
      z = world[a + 2] - world[b + 2];
    const length = Math.sqrt(x * x + y * y + z * z);
    if (length < 1e-8) continue;
    const rest = pairs[i + 2];
    if (stretch && length <= stretch * rest) continue;
    const relative = 1 - ((stretch || 1) * rest) / length;
    const u = pairs[i + 3] * relative,
      v = pairs[i + 4] * relative;
    world[a] -= u * x;
    world[a + 1] -= u * y;
    world[a + 2] -= u * z;
    world[b] += v * x;
    world[b + 1] += v * y;
    world[b + 2] += v * z;
  }
}

// Average displacement (never position) on a sparse grid in material space.
// This keeps unwelded lace panels together without pulling folds flat or
// changing the original mesh. A tetrahedral stencil touches four nodes.
function materialGrid(
  verts: Float32Array,
  rep: Int32Array,
  particles: Int32Array,
) {
  const keys = new Map<number, number>();
  const nodes = new Int32Array(4 * particles.length);
  const bary = new Float32Array(nodes.length);
  const sums: number[] = [];
  let i = 0;
  function corner(key: number, w: number) {
    let j = keys.get(key);
    if (j === undefined) {
      j = keys.size;
      keys.set(key, j);
      sums.push(0);
    }
    nodes[i] = j * 3;
    bary[i++] = w;
    sums[j] += w;
  }
  for (const p of particles) {
    const base = rep[p / 3] * 12;
    const c = [0, 1, 2].map((j) => verts[base + j] / 0.027);
    const fract = c.map((t) => t - Math.floor(t));
    const [x, y, z] = [0, 1, 2].sort((a, b) => fract[b] - fract[a]);
    const step = [1048576, 1024, 1];
    let key =
      Math.floor(c[0]) * step[0] +
      Math.floor(c[1]) * step[1] +
      Math.floor(c[2]);
    corner(key, 1 - fract[x]);
    corner((key += step[x]), fract[x] - fract[y]);
    corner((key += step[y]), fract[y] - fract[z]);
    corner(key + step[z], fract[z]);
  }
  const scatter = bary.map((w, k) => (w ? w / sums[nodes[k] / 3] : 0));
  const data = new Float32Array(3 * sums.length);
  function smooth(values: Float32Array, dest: Float32Array) {
    data.fill(0);
    let offset = 0;
    for (const p of particles) {
      for (let k = 0; k < 4; k++) {
        const j = nodes[offset],
          w = scatter[offset++];
        data[j] += w * values[p];
        data[j + 1] += w * values[p + 1];
        data[j + 2] += w * values[p + 2];
      }
    }
    offset = 0;
    for (const p of particles) {
      let a = 0,
        b = 0,
        c = 0;
      for (let k = 0; k < 4; k++) {
        const j = nodes[offset],
          w = bary[offset++];
        a += w * data[j];
        b += w * data[j + 1];
        c += w * data[j + 2];
      }
      dest[p] = a;
      dest[p + 1] = b;
      dest[p + 2] = c;
    }
  }
  return { smooth, bytes: nodes.byteLength * 3 + data.byteLength };
}

export function fabricMotion(
  verts: Float32Array,
  table: Float32Array,
  mask: Uint8Array,
  indices: Uint32Array = new Uint32Array(),
  names: readonly string[] = [],
) {
  const count = verts.length / 12;
  const rep = new Int32Array(mask.length).fill(-1);
  const render: number[] = [];
  for (let i = 0; i < count; i++) {
    const id = verts[12 * i + 10];
    if (!Number.isInteger(id) || id < 0 || id >= mask.length)
      throw Error("The fabric map does not match the garment.");
    if (mask[id]) render.push(i);
    rep[id] = i;
  }
  const { pairs, joins } = fabricLinks(verts, indices, mask, rep);
  const involved = new Set<number>(render.map((i) => verts[12 * i + 10] * 3));
  for (let i = 0; i < pairs.length; i += 5) {
    involved.add(pairs[i]);
    involved.add(pairs[i + 1]);
  }
  const particles = Int32Array.from(involved);
  const grid = pairs.length ? materialGrid(verts, rep, particles) : null;
  const skirt = pairs.length
    ? skirtSupport(verts, table, mask, rep, particles, names)
    : undefined;
  // Limit the added passes to the skirt. A garment can also contain
  // unrelated moving details, such as a bow on the bodice.
  function subset(match: (i: number) => boolean) {
    const out: number[] = [];
    for (let i = 0; i < pairs.length; i += 5)
      if (match(i)) for (let j = i; j < i + 5; j++) out.push(pairs[j]);
    return out.length === pairs.length ? pairs : new Float32Array(out);
  }
  const onSkirt = (i: number) =>
    !!(skirt?.amount[pairs[i] / 3] || skirt?.amount[pairs[i + 1] / 3]);
  const supported = skirt ? subset(onSkirt) : pairs;
  const short = skirt
    ? subset((i) => pairs[i + 2] < 0.012 && onSkirt(i))
    : pairs;
  // A contact can span many tiny triangles of folded trim. Resolve the
  // shortest edges separately instead of iterating on the whole panel.
  function settle(points: Float32Array) {
    for (let i = 0; i < 8; i++) solveLinks(short, points, 1.3);
  }
  const field = () => new Float32Array(mask.length * 3);
  const anchor = field(),
    target = field(),
    spread = field(),
    world = field(),
    velocity = field(),
    local = field();
  const result = new Float32Array(3 * count);
  let initialized = false;
  function reset() {
    initialized = false;
    velocity.fill(0);
    local.fill(0);
    result.fill(0);
  }
  function advance(
    pose: Float32Array,
    seconds: number,
    body?: ReturnType<typeof bodyContacts>,
    stack?: ArrayLike<number>,
  ) {
    if (!(seconds > 0 && seconds <= 0.1)) reset();
    for (const p of particles)
      skinPoint(verts, table, pose, rep[p / 3], target, p, 0, stack);
    const drape = skirt && body?.envelope(pose, skirt.pelvis);
    if (skirt) {
      skirt.support(target, pose, stack);
      // On a direct seek there are no preceding substeps. Converge on
      // the new pose without carrying inertia over from a distant frame.
      const passes = initialized || !drape ? 1 : 3;
      for (let it = 0; it < passes; it++) {
        if (drape)
          for (const p of particles) {
            const f = skirt.amount[p / 3];
            if (f) drape(target, p, f);
          }
        for (let i = 0; i < 3; i++) solveLinks(supported, target, 1.2);
      }
      settle(target);
      for (const p of particles)
        for (let j = p; j < p + 3; j++)
          skirt.shift[j] = target[j] - skirt.shift[j];
    }
    if (!initialized) {
      anchor.set(target);
      initialized = true;
      if (skirt) publish(skirt.shift);
      return;
    }
    const steps = Math.max(1, Math.ceil(seconds * 90 - 1e-6));
    const dt = seconds / steps;
    const drag = Math.exp(-11 * dt);
    for (let s = 1; s <= steps; s++) {
      for (const p of particles) {
        const f = mask[p / 3] / 255;
        const stiffness = 430 - 295 * f;
        for (let j = p; j < p + 3; j++) {
          const travel = (target[j] - anchor[j]) / steps;
          const relative = local[j] - f * travel;
          const gravity = j === p + 1 ? 9.81 * f : 0;
          velocity[j] =
            (velocity[j] - (stiffness * relative + gravity) * dt) * drag;
          world[j] = anchor[j] + s * travel + relative + velocity[j] * dt;
        }
      }
      for (let iteration = 0; iteration < 3; iteration++)
        solveLinks(pairs, world);
      for (const p of particles) {
        if (!mask[p / 3]) continue;
        if (body && s === steps) body.pushOut(world, p);
        const f = mask[p / 3] / 255;
        const limit = f * (pairs.length ? 0.105 : 0.045);
        let sq = 0;
        for (let j = p; j < p + 3; j++) {
          const travel = (target[j] - anchor[j]) / steps;
          const d = world[j] - (anchor[j] + s * travel);
          // Update momentum from the constrained pose, removing imposed
          // anchor motion so an arm swing can settle with the hand at rest.
          velocity[j] = Math.max(
            -3,
            Math.min(3, (d - local[j] + f * travel) / dt),
          );
          local[j] = d;
          sq += d * d;
        }
        if (sq > limit * limit) {
          const ratio = limit / Math.sqrt(sq);
          const outward = Math.max(
            0,
            (velocity[p] * local[p] +
              velocity[p + 1] * local[p + 1] +
              velocity[p + 2] * local[p + 2]) /
              sq,
          );
          for (let j = p; j < p + 3; j++) {
            velocity[j] -= local[j] * outward;
            local[j] *= ratio;
          }
        }
      }
    }
    if (grid) {
      grid.smooth(local, spread);
      // Smoothing can push a fold back into the body. Project again in
      // world space, then distribute local pulls over the panel. Only
      // taut edges need this second solve. Leave slack folds untouched.
      for (const p of particles) {
        for (let j = p; j < p + 3; j++)
          world[j] = target[j] + (mask[p / 3] ? spread[j] : 0);
        const f = skirt?.amount[p / 3];
        if (drape && f) drape(world, p, f);
        else if (body && mask[p / 3]) body.pushOut(world, p);
      }
      for (let it = 0; it < 3; ++it) solveLinks(pairs, world, 1.2);
      if (drape && skirt) {
        for (const p of particles) {
          const f = skirt.amount[p / 3];
          if (f) drape(world, p, f);
        }
        for (let it = 0; it < 4; it++) solveLinks(supported, world, 1.3);
        settle(world);
      }
      for (const p of particles) {
        for (let j = p; j < p + 3; j++) spread[j] = world[j] - target[j];
        const limit = (0.105 * mask[p / 3]) / 255;
        const len = Math.sqrt(
          spread[p] ** 2 + spread[p + 1] ** 2 + spread[p + 2] ** 2,
        );
        if (len > limit)
          for (let k = p; k < p + 3; k++) spread[k] *= limit / len;
      }
    }
    const display = grid ? spread : local;
    anchor.set(target);
    if (skirt)
      for (const p of particles)
        for (let j = p; j < p + 3; j++) display[j] += skirt.shift[j];
    publish(display);
  }
  function publish(display: Float32Array) {
    // A contact can move the two sides of a UV seam differently.
    // Share the final offset only within equal-weight stitch groups.
    for (let i = 0; i < joins.length;) {
      const count = joins[i++];
      for (let axis = 0; axis < 3; axis++) {
        let sum = 0;
        for (let j = 0; j < count; j++) sum += display[joins[i + j] + axis];
        const value = sum / count;
        for (let j = 0; j < count; j++) display[joins[i + j] + axis] = value;
      }
      i += count;
    }
    for (const i of render) {
      const src = 3 * verts[12 * i + 10],
        dst = 3 * i;
      result[dst] = display[src];
      result[dst + 1] = display[src + 1];
      result[dst + 2] = display[src + 2];
    }
  }
  return {
    advance,
    reset,
    result,
    mask,
    draped: !!skirt,
    bytes:
      (skirt ? skirt.amount.byteLength + skirt.shift.byteLength : 0) +
      (supported === pairs ? 0 : supported.byteLength) +
      (short === pairs ? 0 : short.byteLength) +
      (grid?.bytes ?? 0) +
      6 * anchor.byteLength +
      pairs.byteLength +
      joins.byteLength +
      particles.byteLength +
      rep.byteLength +
      result.byteLength +
      mask.byteLength +
      8 * render.length,
  };
}
