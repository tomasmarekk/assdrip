import { skirtContacts, skirtSupport } from "./drape.ts";
import { panelPairs } from "./lining.ts";
import { panelContacts, projectContact } from "./panel-contact.ts";
import { Triangle, Vector3 } from "three";

export type FabricResponse = {
  stiffness: number;
  damping: number;
  inertia: number;
};
export const cotton: FabricResponse = {
  stiffness: 50,
  damping: 50,
  inertia: 100,
};

// The same joint palette and vertex layout as the vertex shader. Skin only
// moving particles, their fixed neighbours and the body's contact samples.
export function skinPoint(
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

// Moving surface samples with centres inset into the skin. One sample per
// occupied rest voxel. Rebuild a shared broad phase once per pose, never
// once per garment. Contact remains an approximation near tight folds.
export function bodyContacts(verts: Float32Array, table: Float32Array) {
  const field = contactField(verts, table, 0.013, 0.025);
  let fine: ReturnType<typeof contactField> | undefined;
  let prepared: Float32Array | undefined;
  return {
    ...field,
    poseBody(pose: Float32Array) {
      field.poseBody(pose);
      // The animation player can reuse the same palette every frame.
      prepared = undefined;
    },
    // At a fingertip the broad field's 17 mm inset can cross to the
    // other side. Build a finer field only for detailed hand rigs.
    // Keep the entire body available when a hand closes on the torso.
    fingerSupport(pose: Float32Array) {
      fine ??= contactField(verts, table, 0.01, 0.018);
      if (prepared !== pose) {
        fine.poseBody(pose);
        prepared = pose;
      }
      return fine.support;
    },
    get bytes() {
      return field.bytes + (fine?.bytes ?? 0);
    },
  };
}

function contactField(
  verts: Float32Array,
  table: Float32Array,
  pitch: number,
  radius: number,
) {
  const samples: number[] = [];
  const cell = (x: number, y: number, z: number) =>
    Math.floor(x) * 1048576 + Math.floor(y) * 1024 + Math.floor(z);
  const seen = new Set<number>();
  for (let i = 0; i < verts.length; i += 12) {
    const k = cell(
      verts[i] / pitch,
      verts[i + 1] / pitch,
      verts[i + 2] / pitch,
    );
    if (seen.has(k)) continue;
    seen.add(k);
    samples.push(i / 12);
  }
  const centers = new Float32Array(samples.length * 3);
  const surface = new Float32Array(centers.length);
  const normals = new Float32Array(centers.length);
  // The inset biases each broad-phase box towards the body.
  // Check actual depth and opposing surfaces before applying a lift.
  const width = radius * 2;
  // Reuse a flat hash table on every frame. Aliased buckets only add
  // candidates, the sphere distance below still decides each contact.
  const bits = Math.max(
    10,
    Math.min(20, Math.ceil(Math.log2(samples.length * 8))),
  );
  const buckets = new Int32Array(1 << bits);
  const slot = (key: number) => Math.imul(key, 0x9e3779b1) >>> (32 - bits);
  const next = new Int32Array(samples.length * 8);
  // Measure the fitted gap once in material space. A close sleeve has
  // much less room for tangential drift than a free lapel. Keep a 12 mm
  // allowance even on skin and restore full travel at a 50 mm gap.
  const rest = new Int32Array(buckets.length).fill(-1);
  const links = new Int32Array(samples.length);
  for (let i = 0; i < samples.length; i++) {
    const p = samples[i] * 12;
    const h = slot(
      cell(verts[p] / width, verts[p + 1] / width, verts[p + 2] / width),
    );
    links[i] = rest[h];
    rest[h] = i;
  }
  function fittedGapSq(x: number, y: number, z: number) {
    const base = cell(x / width, y / width, z / width);
    let best = width * width;
    for (let i = -1; i <= 1; i++)
      for (let j = -1; j <= 1; j++)
        for (let k = -1; k <= 1; k++) {
          for (
            let n = rest[slot(base + 1048576 * i + 1024 * j + k)];
            n >= 0;
            n = links[n]
          ) {
            const p = samples[n] * 12;
            const sq =
              (x - verts[p]) ** 2 +
              (y - verts[p + 1]) ** 2 +
              (z - verts[p + 2]) ** 2;
            best = Math.min(best, sq);
          }
        }
    return best;
  }
  function travelLimit(x: number, y: number, z: number) {
    const best = fittedGapSq(x, y, z);
    return Math.max(0.012, (0.105 * best) / (width * width));
  }
  const skirt = skirtContacts(verts, samples, centers);
  let prepared = -1;
  function envelope(pose: Float32Array, pelvis: number) {
    if (prepared !== pelvis) skirt.build(pose, pelvis);
    prepared = pelvis;
    return skirt.drape;
  }
  function poseBody(pose: Float32Array) {
    prepared = -1;
    buckets.fill(-1);
    for (let i = 0; i < samples.length; i++) {
      const p = 3 * i;
      skinPoint(verts, table, pose, samples[i], centers, p, radius - 0.008);
      skinPoint(verts, table, pose, samples[i], surface, p);
      const x = surface[p] - centers[p],
        y = surface[p + 1] - centers[p + 1],
        z = surface[p + 2] - centers[p + 2];
      const inverse = 1 / Math.max(1e-8, Math.sqrt(x * x + y * y + z * z));
      normals[p] = x * inverse;
      normals[p + 1] = y * inverse;
      normals[p + 2] = z * inverse;
      const base = cell(
        centers[p] / width - 0.5,
        centers[p + 1] / width - 0.5,
        centers[p + 2] / width - 0.5,
      );
      for (let j = 0; j < 8; j++) {
        const key = base + (j >> 2) * 1048576 + ((j >> 1) & 1) * 1024 + (j & 1);
        const link = i * 8 + j;
        const head = slot(key);
        next[link] = buckets[head];
        buckets[head] = link;
      }
    }
  }
  // An inset sphere on the far side of a thin hand can reach through
  // the palm. Query again at the proposed exit, where both sides are
  // represented. Reject the exit if a closer opposing surface already
  // has at least 6 mm of free space on the garment side.
  function blockedExit(
    nearest: number,
    best: number,
    x: number,
    y: number,
    z: number,
  ) {
    const u = surface[nearest],
      v = surface[nearest + 1],
      w = surface[nearest + 2];
    for (
      let link = buckets[slot(cell(u / width, v / width, w / width))];
      link >= 0;
      link = next[link]
    ) {
      const j = (link >> 3) * 3;
      if (
        Math.abs(u - centers[j]) > radius ||
        Math.abs(v - centers[j + 1]) > radius ||
        Math.abs(w - centers[j + 2]) > radius
      )
        continue;
      const a = surface[j] - x,
        b = surface[j + 1] - y,
        c = surface[j + 2] - z;
      if (a * a + b * b + c * c >= best) continue;
      const alignment =
        normals[j] * normals[nearest] +
        normals[j + 1] * normals[nearest + 1] +
        normals[j + 2] * normals[nearest + 2];
      const depth = a * normals[j] + b * normals[j + 1] + c * normals[j + 2];
      if (alignment < -0.7 && depth < -0.006) return true;
    }
    return false;
  }
  // Mark the two sides of an armpit by a majority of skin weights.
  // A hand crossing the chest must never stand in for the upper arm.
  const sides = new Int8Array(samples.length);
  let marked = false;
  function shoulderSamples(regions: Int8Array) {
    if (marked) return sides;
    for (let n = 0; n < samples.length; n++) {
      const i = 12 * samples[n];
      let arm = 0,
        chest = 0;
      for (
        let j = 2 * verts[i + 8], end = j + 2 * verts[i + 9];
        j < end;
        j += 2
      ) {
        const part = regions[table[j]];
        if (part === 1) arm += table[j + 1];
        if (part === -1) chest += table[j + 1];
      }
      sides[n] = arm > 0.6 ? 1 : chest > 0.6 ? -1 : 0;
    }
    marked = true;
    return sides;
  }
  // Test against the nearest surface. At narrow joints the nearest inset
  // centre can be on the opposite limb.
  function support(
    world: Float32Array,
    p: number,
    clearance = 0.007,
    layered = false,
    fold?: Int8Array,
    travel = 0.012,
  ) {
    const x = world[p],
      y = world[p + 1],
      z = world[p + 2];
    let best = 0.042 ** 2,
      nearest = -1;
    for (
      let link = buckets[slot(cell(x / width, y / width, z / width))];
      link >= 0;
      link = next[link]
    ) {
      const j = (link >> 3) * 3;
      const a = x - surface[j],
        b = y - surface[j + 1],
        c = z - surface[j + 2];
      const sq = a * a + b * b + c * c;
      // Most samples cannot improve the nearest surface. Only check
      // bucket aliases for candidates that can. Keep the box corners
      // where opposing sides of a shoulder can share a bucket.
      if (
        sq < best &&
        Math.abs(x - centers[j]) <= radius &&
        Math.abs(y - centers[j + 1]) <= radius &&
        Math.abs(z - centers[j + 2]) <= radius
      ) {
        nearest = j;
        best = sq;
      }
    }
    if (nearest < 0) return;
    const depth =
      (surface[nearest] - x) * normals[nearest] +
      (surface[nearest + 1] - y) * normals[nearest + 1] +
      (surface[nearest + 2] - z) * normals[nearest + 2];
    if (depth > 0.008 && blockedExit(nearest, best, x, y, z)) return;
    let lift = Math.min(
      depth + clearance,
      0.032,
      3 * (0.042 - Math.sqrt(best)),
    );
    if (lift <= 0) return;
    const requested = lift;
    let opposite = -1,
      distance = 0.018 ** 2,
      alignment = 0;
    // At a closing armpit the usual margin can exceed the entire gap
    // between the torso and the arm. Limit how far the nearer surface
    // may push towards the other one, leaving room on both sides.
    for (
      let link = buckets[slot(cell(x / width, y / width, z / width))];
      link >= 0;
      link = next[link]
    ) {
      const j = (link >> 3) * 3;
      const a = surface[j] - x,
        b = surface[j + 1] - y,
        c = surface[j + 2] - z;
      const sq = a * a + b * b + c * c;
      if (sq > 0.022 ** 2) continue;
      const facing = -(
        normals[j] * normals[nearest] +
        normals[j + 1] * normals[nearest + 1] +
        normals[j + 2] * normals[nearest + 2]
      );
      if (
        facing > 0.48 &&
        sq < distance &&
        (layered || (fold && fold[nearest / 3] * fold[j / 3] < 0))
      ) {
        // A pre-existing crease is not a closing contact. Require
        // samples which were well apart when the garment was fitted.
        const u = 12 * samples[nearest / 3],
          v = 12 * samples[j / 3];
        if (
          !fold ||
          (verts[u] - verts[v]) ** 2 +
            (verts[u + 1] - verts[v + 1]) ** 2 +
            (verts[u + 2] - verts[v + 2]) ** 2 >=
            0.05 ** 2
        ) {
          opposite = j;
          distance = sq;
          alignment = facing;
        }
      }
      if (facing < 0.65) continue;
      const gap = -(a * normals[j] + b * normals[j + 1] + c * normals[j + 2]);
      if (gap < 0) continue;
      const limit = gap / facing;
      if (limit > depth)
        lift = Math.min(lift, Math.max(0, (limit + depth) / 2));
    }
    if (opposite >= 0) {
      // Between an upper arm and the chest, pushing only along the
      // closest normal can trap a whole seam. Equalize the two signed
      // depths along the normal difference. Their sum points out of
      // the narrowing fold and increases both clearances together.
      const m = opposite;
      const other =
        (surface[m] - x) * normals[m] +
        (surface[m + 1] - y) * normals[m + 1] +
        (surface[m + 2] - z) * normals[m + 2];
      const room = -(depth + other) * 0.5;
      // On a densely sampled sleeve this correction is spread over
      // many fine triangles. When the two surfaces already overlap
      // farther than the available slide, centring the fabric there
      // can bury a whole panel. Keep its original skin support instead.
      const floor = fold && travel < 0.5 * clearance ? -travel : -0.007;
      if (room > floor && room < (fold ? 0.004 : clearance)) {
        const across =
          0.5 *
          Math.max(
            -clearance,
            Math.min(requested, (depth - other) / (1 + alignment)),
          );
        // Fade the slide for nearly parallel walls. Exactly opposing
        // normals have no unique escape direction.
        const span = Math.sqrt(Math.max(0.09, 2 - 2 * alignment));
        const slide = Math.min(travel, (2 * (clearance - room)) / span) / span;
        for (let d = 0; d < 3; d++) {
          const a = normals[nearest + d],
            b = normals[m + d];
          world[p + d] += (a - b) * across + (a + b) * slide;
        }
        return true;
      }
    }
    for (let j = 0; j < 3; j++) world[p + j] += normals[nearest + j] * lift;
  }
  // The endpoint of a free particle can be beyond a thin limb in one
  // frame. Trace from the current skinned anchor, so a rapid change of
  // pose doesn't sweep cloth through the previous location of the body.
  const probe = new Float32Array(3);
  function pushOut(
    world: Float32Array,
    p: number,
    anchor?: Float32Array,
    clearance = anchor ? 0.01 : 0.008,
  ) {
    if (!anchor) return support(world, p, clearance);
    const dx = world[p] - anchor[p],
      dy = world[p + 1] - anchor[p + 1],
      dz = world[p + 2] - anchor[p + 2];
    const distance = Math.sqrt(dx * dx + dy * dy + dz * dz);
    const steps = Math.min(7, Math.ceil(distance / 0.016));
    for (let i = 1; i < steps; i++) {
      const t = i / steps;
      probe[0] = anchor[p] + dx * t;
      probe[1] = anchor[p + 1] + dy * t;
      probe[2] = anchor[p + 2] + dz * t;
      const x = probe[0],
        y = probe[1],
        z = probe[2];
      support(probe, 0);
      const a = probe[0] - x,
        b = probe[1] - y,
        c = probe[2] - z;
      const sq = a * a + b * b + c * c;
      const closing = -(a * dx + b * dy + c * dz);
      if (sq < 1e-12 || closing <= 0) continue;
      // Remove only the part of the remaining motion entering the
      // contact plane. Allow sliding along the skin.
      const gain = 1 + ((1 - t) * closing) / sq;
      world[p] += a * gain;
      world[p + 1] += b * gain;
      world[p + 2] += c * gain;
      break;
    }
    support(world, p, clearance);
  }
  return {
    poseBody,
    travelLimit,
    fittedGapSq,
    shoulderSamples,
    restId: Symbol(),
    height: skirt.height,
    pushOut,
    support,
    envelope,
    bytes:
      sides.byteLength +
      links.byteLength +
      rest.byteLength +
      probe.byteLength +
      centers.byteLength +
      surface.byteLength +
      normals.byteLength +
      next.byteLength +
      buckets.byteLength +
      samples.length * 8 +
      skirt.bytes,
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

// Mass shares in pairs sum to the original per-link stiffness. Dynamic
// steps use XPBD compliance, scaled by the squared time step, with a fresh
// multiplier per constraint and substep. Keep separate geometric limits
// for contact projection and direct seeks that have no elapsed time.
type Compliance = {
  lambda: Float32Array;
  stretch: number;
  bend: number;
};
function solveLinks(
  pairs: Float32Array,
  world: Float32Array,
  stretch = 0,
  elastic?: Compliance,
) {
  for (let i = 0; i < pairs.length; i += 5) {
    const a = pairs[i] | 0,
      b = pairs[i + 1] | 0;
    const x = world[a] - world[b],
      y = world[a + 1] - world[b + 1],
      z = world[a + 2] - world[b + 2];
    const length = Math.sqrt(x * x + y * y + z * z);
    if (length < 1e-8) continue;
    const rest = pairs[i + 2];
    if (stretch && length <= stretch * rest) continue;
    const wa = pairs[i + 3],
      wb = pairs[i + 4];
    let relative = 1 - ((stretch || 1) * rest) / length;
    if (elastic) {
      const total = wa + wb;
      const alpha =
        total < 0.5 ? elastic.bend : total < 0.99 ? elastic.stretch : 0;
      const j = i / 5;
      const delta = (rest - length - alpha * elastic.lambda[j]) / (1 + alpha);
      elastic.lambda[j] += delta;
      relative = -delta / (length * total);
    }
    const u = wa * relative,
      v = wb * relative;
    world[a] -= u * x;
    world[a + 1] -= u * y;
    world[a + 2] -= u * z;
    world[b] += v * x;
    world[b + 1] += v * y;
    world[b + 2] += v * z;
  }
}

// Average offsets in the fitted material space, keeping the model's relief.
// During constraints a tetrahedron gives four neighbours per particle.
// A quadratic B-spline keeps the displacement gradient continuous as a
// wide hem bends over a thigh. Use the smaller linear stencil for strips
// and very large selections to limit working memory.
export function materialGrid(
  verts: Float32Array,
  rep: Int32Array,
  particles: Int32Array,
  render?: Int32Array,
  quadratic = false,
  pitch = quadratic ? 0.046 : render ? 0.049 : 0.027,
) {
  const keys = new Map<number, number>();
  const sums: number[] = [];
  const width = quadratic ? 27 : render ? 8 : 4;
  const step = [1048576, 1024, 1];
  function stencil(points: Int32Array, gather: boolean) {
    const nodes = new Int32Array(width * points.length);
    const weights = new Float32Array(nodes.length);
    let at = 0;
    function corner(key: number, weight: number) {
      let i = keys.get(key);
      if (i === undefined) {
        i = keys.size;
        keys.set(key, i);
        sums.push(0);
      }
      nodes[at] = 3 * i;
      weights[at++] = weight;
      if (!gather) sums[i] += weight;
    }
    for (const p of points) {
      const base = rep[p / 3] * 12;
      const x = verts[base] / pitch,
        y = verts[base + 1] / pitch,
        z = verts[base + 2] / pitch;
      const i = Math.floor(x),
        j = Math.floor(y),
        k = Math.floor(z);
      let key = i * step[0] + j * step[1] + k;
      if (quadratic) {
        const d = (u: number) => {
          const t = u - Math.floor(u);
          return [0.5 * (1 - t) ** 2, 0.75 - (t - 0.5) ** 2, 0.5 * t ** 2];
        };
        const X = d(x),
          Y = d(y),
          Z = d(z);
        for (let a = 0; a <= 2; a++) {
          for (let b = 0; b <= 2; b++) {
            const w = X[a] * Y[b];
            const id = key + a * step[0] + b * step[1];
            for (let c = 0; c <= 2; c++) corner(id + c, w * Z[c]);
          }
        }
      } else if (render) {
        for (let a = 0; a <= 1; a++) {
          const u = a ? x - i : 1 - (x - i);
          for (let b = 0; b <= 1; b++) {
            const w = u * (b ? y - j : 1 - (y - j));
            const id = key + a * step[0] + b * step[1];
            corner(id, w * (1 - (z - k)));
            corner(id + 1, w * (z - k));
          }
        }
      } else {
        const f = [x - i, y - j, z - k];
        const [a, b, c] = [0, 1, 2].sort((a, b) => f[b] - f[a]);
        corner(key, 1 - f[a]);
        corner((key += step[a]), f[a] - f[b]);
        corner((key += step[b]), f[b] - f[c]);
        corner(key + step[c], f[c]);
      }
    }
    // A render point can straddle an empty cell at a panel edge.
    // Normalize only over the part of its footprint with samples.
    if (gather) {
      for (let i = 0; i < nodes.length; i += width) {
        let total = 0;
        for (let j = i; j < i + width; j++) {
          if (!sums[nodes[j] / 3]) weights[j] = 0;
          total += weights[j];
        }
        if (total) for (let j = i; j < i + width; j++) weights[j] /= total;
      }
    }
    return { nodes, weights };
  }
  const input = stencil(particles, false);
  const output = render ? stencil(render, true) : input;
  const scatter = input.weights.slice();
  for (let i = 0; i < scatter.length; i++)
    if (scatter[i]) scatter[i] /= sums[input.nodes[i] / 3];
  const data = new Float32Array(3 * sums.length);
  function smooth(
    values: Float32Array,
    dest: Float32Array,
    partial = false,
    slots?: Uint32Array,
  ) {
    data.fill(0);
    let offset = 0;
    for (const p of particles) {
      for (let k = 0; k < width; k++) {
        const j = input.nodes[offset],
          w = scatter[offset++];
        data[j] += w * values[p];
        data[j + 1] += w * values[p + 1];
        data[j + 2] += w * values[p + 2];
      }
    }
    sample(dest, partial, slots);
  }
  function sample(dest: Float32Array, partial = false, slots?: Uint32Array) {
    const gather = partial ? input : output;
    const points = partial ? particles : (render ?? particles);
    const length = slots?.length ?? points.length;
    for (let i = 0; i < length; i++) {
      const row = slots ? slots[i] : i;
      const p = points[row];
      let offset = row * width;
      let a = 0,
        b = 0,
        c = 0;
      for (let k = 0; k < width; k++) {
        const j = gather.nodes[offset],
          w = gather.weights[offset++];
        a += w * data[j];
        b += w * data[j + 1];
        c += w * data[j + 2];
      }
      dest[p] = a;
      dest[p + 1] = b;
      dest[p + 2] = c;
    }
  }
  return {
    smooth,
    data,
    sample,
    output,
    bytes:
      input.nodes.byteLength * 3 +
      (render ? output.nodes.byteLength * 2 : 0) +
      data.byteLength,
  };
}

// A cuff can include forearm twist joints. A jacket with a few stray
// finger influences still needs the larger clearance field for its torso.
function handRig(table: Float32Array, names: readonly string[]) {
  if (!names.length) return;
  const region = names.map((name) =>
    /^(thumb|index|middle|ring|pinky)_/i.test(name)
      ? 2
      : /^(hand|lowerarm)_/i.test(name)
        ? 1
        : /^wrist_(inner|outer)_[lr]$/i.test(name)
          ? 3
          : 0,
  );
  let fingers = false,
    wrist = false;
  for (let i = 0; i < table.length; i += 2) {
    if (!table[i + 1]) continue;
    const joint = region[table[i]];
    if (!joint) return;
    if (joint === 2) fingers = true;
    if (joint === 3) wrist = true;
  }
  if (fingers) return wrist ? "wrist" : "fingers";
}

// An imported suit can contain the same rigid helmet as a standalone
// attachment. Require every head-only point to be above a clear gap and
// reject even a single face bridging it. A hood sharing the neckline or
// blending into the neck must stay flexible.
function rigidHeadStart(
  verts: Float32Array,
  table: Float32Array,
  indices: Uint32Array,
  names: readonly string[],
) {
  const head = names.indexOf("head");
  if (head < 0) return Infinity;
  let low = Infinity,
    high = -Infinity;
  for (let k = 0; k < verts.length; k += 12) {
    const first = 2 * verts[k + 8];
    if (verts[k + 9] === 1 && table[first] === head && table[first + 1] === 1)
      low = Math.min(low, verts[k + 1]);
    else high = Math.max(high, verts[k + 1]);
    if (low - high < 0.001) return Infinity;
  }
  if (!Number.isFinite(low)) return Infinity;
  for (let i = 0; i < indices.length; i += 3) {
    const a = verts[12 * indices[i] + 1] >= low;
    if (
      a !== verts[12 * indices[i + 1] + 1] >= low ||
      a !== verts[12 * indices[i + 2] + 1] >= low
    )
      return Infinity;
  }
  return low;
}

// Correct small skinning errors without deforming rigid attachments,
// frozen points or UV seams. The preview offset is separate from LBS.
export function skinGuard(
  verts: Float32Array,
  table: Float32Array,
  indices: Uint32Array,
  result: Float32Array = new Float32Array(verts.length / 4),
  names: readonly string[] = [],
) {
  let count = 0,
    flexible = false;
  for (let k = 0; k < verts.length; k += 12) {
    count = Math.max(count, verts[k + 10] + 1);
    if (verts[k + 9] > 1) flexible = true;
  }
  if (!flexible) return;
  const rig = handRig(table, names);
  const glove = rig === "fingers";
  const rep = new Int32Array(count).fill(-1);
  const points: number[] = [];
  for (let k = 0; k < verts.length; k += 12) {
    const id = verts[k + 10];
    if (rep[id] >= 0) continue;
    rep[id] = k / 12;
    points.push(3 * id);
  }
  if (!points.length) return;
  const render = Int32Array.from(points);
  const offsets = new Float32Array(3 * count);
  const smooth = new Float32Array(3 * count);
  const posePoints = new Float32Array(3 * count);
  const free = new Uint8Array(count);
  const rigid = rigidHeadStart(verts, table, indices, names);
  for (const p of render) {
    const k = rep[p / 3] * 12;
    // Both body correction and layer pressure use this mobility mask.
    if (verts[k + 1] >= rigid) continue;
    if (!verts[k + 11] && verts[k + 9]) free[p / 3] = glove ? 28 : 88;
  }
  // Keep the full render mesh. On large scans integrate a sparse
  // displacement field, including both ends of every long edge.
  const dense = render.length > 24000;
  const radius = glove ? (dense ? 0.0095 : 0.01) : 0.032;
  const samples = new Set<number>();
  if (dense) {
    const cells = new Set<number>();
    const pitch = glove ? 0.005 : 0.009;
    for (const p of render) {
      const k = rep[p / 3] * 12;
      const key =
        Math.floor(verts[k] / pitch) * 1048576 +
        Math.floor(verts[k + 1] / pitch) * 1024 +
        Math.floor(verts[k + 2] / pitch);
      if (cells.has(key)) continue;
      cells.add(key);
      samples.add(p);
    }
  }
  // On sparse scans a whole edge can cut through a thigh while both ends
  // remain clear. Cache unique spans once in the fitted material space.
  const spans: number[] = [],
    short: number[] = [];
  const visited = new Set<number>();
  for (let k = 0; k < indices.length; k++) {
    const a = indices[k] * 12,
      b = indices[k % 3 === 2 ? k - 2 : k + 1] * 12;
    const u = verts[a + 10],
      v = verts[b + 10];
    if (!free[u] && !free[v]) continue;
    const lengthSq =
      (verts[a] - verts[b]) ** 2 +
      (verts[a + 1] - verts[b + 1]) ** 2 +
      (verts[a + 2] - verts[b + 2]) ** 2;
    // A diagonal through the entire pelvis cannot be wrapped around
    // both sides by moving only its ends. Keep the vertex contacts but
    // don't lever the waistband inward from a distant midpoint.
    if (lengthSq > 0.18 ** 2) continue;
    // Broad, nearly flat end caps can span an entire ankle or cuff.
    // Pushing a midpoint out of a limb would lever the two clear ends
    // across it. Keep the vertex tests and let adjacent side panels
    // contribute their own spans.
    if (lengthSq > (4 * 0.024) ** 2) {
      const c = indices[k % 3 === 0 ? k + 2 : k - 1] * 12;
      const height =
        Math.max(verts[a + 1], verts[b + 1], verts[c + 1]) -
        Math.min(verts[a + 1], verts[b + 1], verts[c + 1]);
      if (height * height < lengthSq * 0.01) continue;
    }
    if ((dense || glove) && lengthSq < 0.024 ** 2) continue;
    const key = Math.min(u, v) * count + Math.max(u, v);
    if (visited.has(key)) continue;
    visited.add(key);
    if (lengthSq < 0.024 ** 2)
      short.push(3 * u, 3 * v, 0.5 * Math.sqrt(lengthSq));
    else {
      spans.push(
        3 * u,
        3 * v,
        Math.min(7, Math.ceil(Math.sqrt(lengthSq) / 0.024)),
      );
      if (dense) {
        samples.add(3 * u);
        samples.add(3 * v);
      }
    }
  }
  const particles = dense ? Int32Array.from(samples) : render;
  const grid = dense
    ? materialGrid(verts, rep, particles, render, false, glove ? 0.0115 : 0.019)
    : glove
      ? materialGrid(verts, rep, particles, undefined, true, 0.009)
      : materialGrid(verts, rep, particles);
  const edges = Int32Array.from(spans);
  const nearby = Float32Array.from(short);
  // Only cloth spanning the chest and arm can be trapped between
  // them. Exclude long unsupported edges and skin-tight material that
  // cannot safely slide. Cache the eligible points for this body.
  const regions = Int8Array.from(names, (n) =>
    /^upperarm_/i.test(n) ? 1 : /^spine_0[345](?:_|$)/i.test(n) ? -1 : 0,
  );
  const zone =
    !rig && regions.includes(1) && regions.includes(-1)
      ? new Uint8Array(count)
      : undefined;
  const pinch = dense ? undefined : zone?.slice();
  const patch = pinch?.slice();
  let fitted: symbol | undefined;
  function bindFold(
    body: ReturnType<typeof bodyContacts>,
    eligible: Uint8Array,
  ) {
    if (fitted === body.restId) return;
    eligible.fill(0);
    let sleeve = false;
    for (const p of particles) {
      if (!free[p / 3]) continue;
      const i = rep[p / 3] * 12;
      let arm = 0,
        chest = 0;
      for (
        let j = 2 * verts[i + 8], end = j + 2 * verts[i + 9];
        j < end;
        j += 2
      ) {
        const part = regions[table[j]];
        if (part === 1) arm += table[j + 1];
        if (part === -1) chest += table[j + 1];
      }
      if (arm >= 0.9) sleeve = true;
      if (Math.min(arm, chest) <= 0.08) continue;
      const gap = body.fittedGapSq(verts[i], verts[i + 1], verts[i + 2]);
      eligible[p / 3] = Number(gap >= 0.021 ** 2 && gap <= 0.04 ** 2);
    }
    // Short spans store half the fitted edge length.
    for (let i = 0; i < nearby.length; i += 3)
      if (nearby[i + 2] > 0.01)
        eligible[nearby[i] / 3] = eligible[nearby[i + 1] / 3] = 0;
    for (let k = 0; k < edges.length; k += 3)
      eligible[edges[k] / 3] = eligible[edges[k + 1] / 3] = 0;
    // An isolated contact can tug an unsupported edge across the arm.
    // Require a connected patch on unsampled meshes and a real sleeve,
    // with cloth anchored firmly on the arm rather than only the torso.
    if (patch) {
      patch.fill(0);
      for (let k = 0; k < nearby.length; k += 3) {
        const a = nearby[k] / 3,
          b = nearby[k + 1] / 3;
        if (!eligible[a] || !eligible[b]) continue;
        if (patch[a] < 255) patch[a]++;
        if (patch[b] < 255) patch[b]++;
      }
      // A couple of coarse triangles cannot distribute this load.
      // Require enough support for a 3 by 3 patch before a first lift.
      let supported = 0;
      for (const p of particles) {
        if (patch[p / 3] < 3) eligible[p / 3] = 0;
        else supported++;
      }
      if (supported < 9) eligible.fill(0);
    }
    if (!sleeve) eligible.fill(0);
    fitted = body.restId;
  }
  const pinned =
    !dense && !glove && render.some((p) => !free[p / 3])
      ? new Float32Array(count)
      : undefined;
  // Later constraints on a free neighbour can pull it right back off a
  // pinned seam. Propagate a travel budget from each pin along the posed
  // edges before the last clamp. Loose pieces across a gap stay separate.
  function seamLimits(pairs: Int32Array | Float32Array, limit: Float32Array) {
    for (let e = 0; e < pairs.length; e += 3) {
      const a = pairs[e],
        b = pairs[e + 1];
      const u = limit[a / 3],
        v = limit[b / 3];
      if (u === v) continue;
      const room =
        0.18 *
        Math.sqrt(
          (posePoints[a] - posePoints[b]) ** 2 +
            (posePoints[a + 1] - posePoints[b + 1]) ** 2 +
            (posePoints[a + 2] - posePoints[b + 2]) ** 2,
        );
      if (u + room < v) limit[b / 3] = u + room;
      else if (v + room < u) limit[a / 3] = v + room;
    }
  }
  const mid = new Float32Array(3);
  // A shared skirt panel may lie farther behind a bent knee than
  // the reach of a point contact. Use the same moving leg envelope
  // as painted cloth, with separate travel only on the free panel.
  function longHem() {
    if (rig || !names.length) return;
    const skirt = skirtSupport(
      verts,
      table,
      free.map((v) => (v ? 255 : 0)),
      rep,
      particles,
      names,
    );
    if (!skirt || skirt.span <= 0) return;
    const { amount, pelvis, span } = skirt;
    const panel = particles.filter((p) => amount[p / 3] > 0);
    // Spread displacement in material space before testing the skin.
    // Moving each contact independently can fold the cloth at the knee.
    const field = materialGrid(verts, rep, panel, panel, false, 0.1);
    function lift(pose: Float32Array, body: ReturnType<typeof bodyContacts>) {
      // Only a band of shared hip and thigh weights extending
      // well below the knees qualifies. Keep short skirts and trousers
      // on the ordinary point contacts.
      if (!body.height || span < 0.37 * body.height) return;
      const drape = body.envelope(pose, pelvis);
      for (const p of panel) {
        drape(offsets, p, 0.6 * amount[p / 3]);
        for (let j = p; j < p + 3; j++) offsets[j] -= posePoints[j];
      }
      // Recover some lost reach after averaging. The contact pass
      // bounds the entire displacement including this correction.
      field.smooth(offsets, smooth);
      for (const p of panel)
        for (let j = p; j < p + 3; j++)
          offsets[j] = posePoints[j] + 1.16 * smooth[j] * amount[p / 3];
      return amount;
    }
    return { lift, bytes: panel.byteLength + amount.byteLength + field.bytes };
  }
  const hem = longHem();
  // Keep the full set of contact samples, including long edges that
  // are no longer drawn. Only the final interpolation and UV copies
  // depend on the draw range. Rebuild once per change of detail.
  let selection:
    | { draw: Uint32Array; slots: Uint32Array; destinations: Uint32Array }
    | undefined;
  function visible(draw: Uint32Array) {
    if (selection?.draw === draw) return selection;
    const seen = new Uint8Array(verts.length / 12);
    const points = new Uint8Array(count);
    let used = 0,
      unique = 0;
    for (const k of draw) {
      if (seen[k]) continue;
      seen[k] = 1;
      used++;
      const id = verts[k * 12 + 10];
      if (!points[id]) unique++;
      points[id] = 1;
    }
    const slots = new Uint32Array(unique);
    const destinations = new Uint32Array(used);
    for (let i = 0, j = 0; i < render.length; i++)
      if (points[render[i] / 3]) slots[j++] = i;
    for (let k = 0, j = 0; k < seen.length; k++)
      if (seen[k]) destinations[j++] = k;
    return (selection = { draw, slots, destinations });
  }
  function spread(partial: boolean, lift?: Float32Array, slots?: Uint32Array) {
    for (const p of particles) {
      offsets[p] -= posePoints[p];
      offsets[p + 1] -= posePoints[p + 1];
      offsets[p + 2] -= posePoints[p + 2];
      const sq = offsets[p] ** 2 + offsets[p + 1] ** 2 + offsets[p + 2] ** 2;
      const limit = lift ? radius + 0.045 * lift[p / 3] : radius;
      if (sq > limit * limit)
        for (let j = 0; j < 3; j++) offsets[p + j] *= limit / Math.sqrt(sq);
    }
    grid.smooth(offsets, smooth, partial, slots);
  }
  // Corrections on the two sides of a pinched seam may point in
  // opposite directions. Spread them across the panel, then bound
  // both relative motion and length change on the actual posed edges.
  function relaxLayer(pairs: Int32Array | Float32Array, local?: Uint8Array) {
    for (let e = 0; e < pairs.length; e += 3) {
      const a = pairs[e],
        b = pairs[e + 1];
      if (local && !local[a / 3] && !local[b / 3]) continue;
      const dx = offsets[a] - offsets[b],
        dy = offsets[a + 1] - offsets[b + 1],
        dz = offsets[a + 2] - offsets[b + 2];
      const sq = dx * dx + dy * dy + dz * dz;
      if (sq < 1e-12) continue;
      const u = posePoints[a] - posePoints[b],
        v = posePoints[a + 1] - posePoints[b + 1],
        w = posePoints[a + 2] - posePoints[b + 2];
      const length = u * u + v * v + w * w;
      const scale = Math.min(
        1,
        Math.sqrt(((local ? 0.25 : 0.45) ** 2 * length) / sq),
      );
      const x = u + dx * scale,
        y = v + dy * scale,
        z = w + dz * scale;
      const ratio = (x * x + y * y + z * z) / Math.max(length, 1e-12);
      const stretch =
        ratio > 1.18 ** 2
          ? 1 - 1.18 / Math.sqrt(ratio)
          : ratio < 0.82 ** 2
            ? 1 - 0.82 / Math.sqrt(Math.max(1e-10, ratio))
            : 0;
      if (scale === 1 && !stretch) continue;
      const share = free[a / 3] && free[b / 3] ? 0.5 : 1;
      const cx = share * (dx * (1 - scale) + x * stretch),
        cy = share * (dy * (1 - scale) + y * stretch),
        cz = share * (dz * (1 - scale) + z * stretch);
      if (free[a / 3]) {
        offsets[a] -= cx;
        offsets[a + 1] -= cy;
        offsets[a + 2] -= cz;
      }
      if (free[b / 3]) {
        offsets[b] += cx;
        offsets[b + 1] += cy;
        offsets[b + 2] += cz;
      }
    }
  }
  // An authored wrist can already have a stretched seam after skinning.
  // The posed length alone would let a submillimetre bevel open into a
  // visible slit. Also constrain the final edge against the fitted hand.
  function relaxFingers() {
    for (let e = 0; e < nearby.length; e += 3) {
      const a = nearby[e],
        b = nearby[e + 1];
      // The short-edge cache stores half the length in material space.
      const limit = 1.6 * 2 * nearby[e + 2];
      const dx = offsets[a] - offsets[b] + posePoints[a] - posePoints[b],
        dy =
          offsets[a + 1] -
          offsets[b + 1] +
          posePoints[a + 1] -
          posePoints[b + 1],
        dz =
          offsets[a + 2] -
          offsets[b + 2] +
          posePoints[a + 2] -
          posePoints[b + 2];
      const sq = dx * dx + dy * dy + dz * dz;
      if (sq <= limit * limit) continue;
      const gain =
        (1 - limit / Math.sqrt(sq)) / (free[a / 3] && free[b / 3] ? 2 : 1);
      if (free[a / 3]) {
        offsets[a] -= gain * dx;
        offsets[a + 1] -= gain * dy;
        offsets[a + 2] -= gain * dz;
      }
      if (free[b / 3]) {
        offsets[b] += gain * dx;
        offsets[b + 1] += gain * dy;
        offsets[b + 2] += gain * dz;
      }
    }
  }
  function writeDense(subset?: ReturnType<typeof visible>) {
    const destinations = subset?.destinations;
    const n = destinations?.length ?? verts.length / 12;
    for (let i = 0; i < n; i++) {
      const k = destinations ? destinations[i] : i;
      const id = verts[12 * k + 10],
        p = 3 * id,
        out = 3 * k;
      const gain = free[id] ? 1.13 : 0;
      result[out] = gain * smooth[p];
      result[out + 1] = gain * smooth[p + 1];
      result[out + 2] = gain * smooth[p + 2];
    }
  }
  // The field lives on the material grid, independently of render detail.
  // Keep the same interpolation, mobility and UV seam rules on replay.
  function replay(draw?: Uint32Array) {
    const subset = draw ? visible(draw) : undefined;
    grid.sample(smooth, false, subset?.slots);
    writeDense(subset);
  }
  function advance(
    pose: Float32Array,
    body: ReturnType<typeof bodyContacts>,
    stack?: ArrayLike<number>,
    clearance = 0.007,
    layered = false,
    draw?: Uint32Array,
  ) {
    const coupled = layered && !glove && !dense;
    const contact =
      dense && glove
        ? (body.fingerSupport?.(pose) ?? body.support)
        : body.support;
    // Only the standalone 7 mm allowance can spend this margin.
    // Layered pieces have their own shared pressure and strain pass.
    const seam =
      !layered && clearance === 0.007 && zone
        ? body.shoulderSamples?.(regions)
        : undefined;
    if (seam && zone) bindFold(body, zone);
    const active = seam ? pinch : undefined;
    // Sparse displacement fields spread a nudge over many dense
    // triangles. Use a smaller slide there to spare compressed folds.
    const travel = seam ? (dense ? 0.002 : 0.006) : 0.012;
    active?.fill(0);
    function support(p: number) {
      const fold = seam && zone?.[p / 3] ? seam : undefined;
      const moved = contact(offsets, p, clearance, coupled, fold, travel);
      if (moved && active) active[p / 3] = 1;
    }
    for (const p of particles) {
      skinPoint(verts, table, pose, rep[p / 3], posePoints, p, 0, stack);
    }
    offsets.set(posePoints);
    const lift = layered ? undefined : hem?.lift(pose, body);
    for (const p of particles) {
      if (free[p / 3]) support(p);
    }
    for (let e = 0; e < edges.length; e += 3) {
      const u = edges[e],
        v = edges[e + 1],
        steps = edges[e + 2];
      for (let step = 1; step < steps; step++) {
        const a = step / steps,
          b = 1 - a;
        for (let j = 0; j < 3; j++)
          mid[j] = a * offsets[u + j] + b * offsets[v + j];
        contact(mid, 0, clearance, coupled);
        for (let j = 0; j < 3; j++) {
          const d =
            (mid[j] - (a * offsets[u + j] + b * offsets[v + j])) /
            (a * a + b * b);
          if (free[u / 3]) offsets[u + j] += d * a;
          if (free[v / 3]) offsets[v + j] += d * b;
        }
      }
    }
    if (glove || !dense) {
      // The shared field can leave a shoulder or finger inside the skin.
      // Re-test the disturbed area before spreading the final correction.
      spread(true, lift);
      for (const p of particles) {
        const movable = free[p / 3];
        const disturbed =
          glove ||
          smooth[p] ** 2 + smooth[p + 1] ** 2 + smooth[p + 2] ** 2 > 1e-8;
        for (let j = p; j < p + 3; j++)
          offsets[j] = posePoints[j] + (movable ? smooth[j] : 0);
        if (movable && disturbed) support(p);
      }
    }
    const subset = dense && draw && !layered ? visible(draw) : undefined;
    spread(false, lift, subset?.slots);
    if (dense) {
      writeDense(subset);
      return;
    }
    const wrist = rig === "wrist" && !dense && !coupled;
    if (coupled || wrist) {
      if (pinned)
        for (const p of render) pinned[p / 3] = (0.105 * free[p / 3]) / 255;
      const local = wrist ? 0.7 : 0.12;
      const shared = wrist ? 0.43 : 1.01;
      for (const p of render)
        for (let j = p; j < p + 3; j++)
          offsets[j] = free[p / 3]
            ? local * offsets[j] + shared * smooth[j]
            : 0;
      for (let pass = 0; pass < (wrist ? 3 : 2); pass++) {
        if (wrist && pass === 1) {
          // A neighbouring finger can push the seam back under the skin.
          // Recheck with the narrow clearance available in the web.
          for (const p of render) {
            if (!free[p / 3]) continue;
            for (let j = 0; j < 3; j++)
              mid[j] = posePoints[p + j] + offsets[p + j];
            body.support(mid, 0, 0.001);
            for (let j = 0; j < 3; j++)
              offsets[p + j] = mid[j] - posePoints[p + j];
          }
        }
        relaxLayer(edges);
        relaxLayer(nearby);
        if (pinned) {
          seamLimits(edges, pinned);
          seamLimits(nearby, pinned);
        }
      }
      if (wrist) for (let pass = 0; pass < 4; pass++) relaxFingers();
      for (let k = 0; k < verts.length; k += 12) {
        const id = verts[k + 10],
          p = 3 * id;
        const sq = offsets[p] ** 2 + offsets[p + 1] ** 2 + offsets[p + 2] ** 2;
        const limit = pinned?.[id] ?? (0.105 * free[id]) / 255;
        const t = sq > limit * limit ? limit / Math.sqrt(sq) : 1;
        for (let d = 0; d < 3; d++) result[k / 4 + d] = offsets[p + d] * t;
      }
      return;
    }
    // Keep fine buttons and seams from tearing when adjacent points
    // straddle the contact boundary. Never relax a frozen endpoint.
    for (let k = 0; k < nearby.length; k += 3) {
      const u = nearby[k],
        v = nearby[k + 1],
        limit = nearby[k + 2];
      const sq =
        (offsets[u] - offsets[v]) ** 2 +
        (offsets[u + 1] - offsets[v + 1]) ** 2 +
        (offsets[u + 2] - offsets[v + 2]) ** 2;
      if (sq <= limit * limit) continue;
      const factor =
        (1 - limit / Math.sqrt(sq)) / (free[u / 3] && free[v / 3] ? 2 : 1);
      for (let j = 0; j < 3; j++) {
        const delta = (offsets[v + j] - offsets[u + j]) * factor;
        if (free[u / 3]) offsets[u + j] += delta;
        if (free[v / 3]) offsets[v + j] -= delta;
      }
    }
    const local = active && patch && active.includes(1) ? patch : undefined;
    if (local && active) {
      // Only relax a trapped seam and the next ring of cloth. Switching
      // the entire shirt to the layered solve can pull the hem inward.
      local.set(active);
      for (let k = 0; k < nearby.length; k += 3) {
        const a = nearby[k] / 3,
          b = nearby[k + 1] / 3;
        if (active[a]) local[b] = 1;
        if (active[b]) local[a] = 1;
      }
      for (const p of particles)
        if (free[p / 3]) {
          const direct = active[p / 3] ? 0.22 : 0.63;
          const shared = active[p / 3] ? 0.91 : 0.5;
          for (let j = p; j < p + 3; j++)
            offsets[j] = direct * offsets[j] + shared * smooth[j];
        }
      for (let pass = 0; pass < 4; pass++) {
        relaxLayer(nearby, local);
      }
    }
    for (let k = 0; k < verts.length; k += 12) {
      const p = 3 * verts[k + 10];
      for (let j = 0; j < 3; j++)
        result[k / 4 + j] = free[p / 3]
          ? glove
            ? 1.13 * smooth[p + j]
            : local
              ? offsets[p + j]
              : 0.63 * offsets[p + j] + 0.5 * smooth[p + j]
          : 0;
    }
  }
  return {
    advance,
    field: dense
      ? { data: grid.data, replay, render, output: grid.output, free }
      : undefined,
    result,
    mask: free,
    bytes:
      result.byteLength +
      rep.byteLength +
      particles.byteLength +
      (dense ? render.byteLength : 0) +
      posePoints.byteLength +
      edges.byteLength +
      nearby.byteLength +
      regions.byteLength +
      (zone?.byteLength ?? 0) +
      (pinch?.byteLength ?? 0) +
      (patch?.byteLength ?? 0) +
      (pinned?.byteLength ?? 0) +
      (hem?.bytes ?? 0) +
      free.byteLength +
      grid.bytes +
      offsets.byteLength +
      smooth.byteLength,
  };
}

// Dense scans often have thousands of submillimetre edges along a folded
// hem. Integrate one particle per small rest-space cell, then interpolate
// displacement over the untouched render mesh. Keep pins out of the cells.
function sampleCloth(
  verts: Float32Array,
  rep: Int32Array,
  moving: Int32Array,
  mask: Uint8Array,
  indices: Uint32Array,
) {
  if (moving.length < 8000 || !indices.length) return;
  const cells = new Map<number, number>();
  const leader = new Int32Array(mask.length);
  const contacts = new Uint8Array(mask.length);
  const pitch = 0.011;
  for (const p of moving) {
    const id = p / 3,
      base = rep[id] * 12;
    const k =
      Math.floor(verts[base] / pitch) * 1048576 +
      Math.floor(verts[base + 1] / pitch) * 1024 +
      Math.floor(verts[base + 2] / pitch);
    const prev = cells.get(k);
    if (prev === undefined || mask[prev] < mask[id]) {
      if (prev !== undefined) contacts[prev] = 0;
      cells.set(k, id);
      contacts[id] = mask[id];
    }
    leader[id] = k;
  }
  if (cells.size > moving.length * 0.65) return;
  for (const p of moving) leader[p / 3] = cells.get(leader[p / 3])!;
  const triangles: number[] = [];
  const point = (i: number) => {
    const id = verts[12 * indices[i] + 10];
    return mask[id] ? leader[id] : id;
  };
  for (let i = 0; i < indices.length; i += 3) {
    const a = point(i),
      b = point(i + 1),
      c = point(i + 2);
    if (
      a === b ||
      b === c ||
      a === c ||
      !(contacts[a] || contacts[b] || contacts[c])
    )
      continue;
    triangles.push(rep[a], rep[b], rep[c]);
  }
  if (!triangles.length) return;
  const ids = Int32Array.from(cells.values(), (id) => id * 3);
  const hanging = suspension(verts, rep, ids, mask);
  // A 27-node render stencil uses 216 bytes per point plus scatter.
  const broad = !hanging && moving.length <= 80_000;
  const stencil = materialGrid(verts, rep, ids, moving, broad);
  const lining = broad
    ? panelPairs(verts, rep, moving, indices, mask)
    : undefined;
  function project(data: Float32Array, partial: boolean) {
    stencil.smooth(data, data, partial);
    for (const p of partial ? ids : moving) {
      // Approach the painted radius smoothly. A hard cut at the
      // boundary can wrench a narrow triangle around its neighbour.
      const limit = (0.105 * mask[p / 3]) / 255;
      const ratio =
        (data[p] ** 2 + data[p + 1] ** 2 + data[p + 2] ** 2) / (limit * limit);
      // Free pendants need the full radius for a coherent swing.
      const scale = hanging
        ? 1 / Math.sqrt(Math.max(1, ratio))
        : 1 / Math.sqrt(Math.cbrt(1 + ratio * ratio * ratio));
      data[p] *= scale;
      data[p + 1] *= scale;
      data[p + 2] *= scale;
    }
  }
  return {
    project,
    hanging,
    lining,
    contacts,
    triangles: new Uint32Array(triangles),
    moving: ids,
    bytes:
      stencil.bytes + moving.byteLength + ids.byteLength + contacts.byteLength,
  };
}

// A painted hanging strip has a common suspension point. Compute the
// rotation towards world down from the *posed* centre line. Adding an
// equal vertical offset to each vertex would only stretch a leaning tie.
function suspension(
  verts: Float32Array,
  rep: Int32Array,
  particles: Int32Array,
  mask: Uint8Array,
) {
  let lo = Infinity,
    hi = -Infinity,
    minX = Infinity,
    maxX = -Infinity,
    minZ = Infinity,
    maxZ = -Infinity;
  for (const p of particles) {
    if (!mask[p / 3]) continue;
    const i = rep[p / 3] * 12;
    lo = Math.min(lo, verts[i + 1]);
    hi = Math.max(hi, verts[i + 1]);
    minX = Math.min(minX, verts[i]);
    maxX = Math.max(maxX, verts[i]);
    minZ = Math.min(minZ, verts[i + 2]);
    maxZ = Math.max(maxZ, verts[i + 2]);
  }
  const span = hi - lo;
  if (span < 0.045 || maxX - minX > span * 0.68 || maxZ - minZ > span * 0.8)
    return;
  const roots: number[] = [],
    tips: number[] = [];
  for (const p of particles) {
    const y = verts[rep[p / 3] * 12 + 1];
    if (y > hi - 0.045 * span) roots.push(p);
    if (y < lo + 0.045 * span) tips.push(p);
  }
  if (!roots.length || !tips.length) return;
  // Painting both legs of a suit produces a long, narrow region too.
  // A necktie can pivot about a single compact attachment. Two trouser
  // legs attached across a waistband cannot.
  let xmin = Infinity,
    xmax = -Infinity,
    zmin = Infinity,
    zmax = -Infinity;
  for (const p of roots) {
    const i = rep[p / 3] * 12;
    xmin = Math.min(xmin, verts[i]);
    xmax = Math.max(xmax, verts[i]);
    zmin = Math.min(zmin, verts[i + 2]);
    zmax = Math.max(zmax, verts[i + 2]);
  }
  if (Math.hypot(xmax - xmin, zmax - zmin) > 0.16) return;
  const pull = new Float32Array(3);
  return (pose: Float32Array) => {
    for (let k = 0; k < 3; k++) {
      let a = 0,
        b = 0;
      for (const i of roots) a += pose[i + k];
      for (const i of tips) b += pose[i + k];
      pull[k] = a / roots.length - b / tips.length;
    }
    const length = Math.hypot(pull[0], pull[1], pull[2]);
    pull[1] -= length;
    return pull;
  };
}

// Painting changes only the mask. Keep the shader buffer stable, and build
// constraints just once when the user requests simulation of this revision.
export function fabricMap(verts: Float32Array, mask: Uint8Array) {
  for (let i = 10; i < verts.length; i += 12) {
    const id = verts[i];
    if (!Number.isInteger(id) || id < 0 || id >= mask.length)
      throw Error("The fabric map does not match the garment.");
  }
  const result = new Float32Array(verts.length / 4);
  let solver: ReturnType<typeof fabricMotion> | undefined;
  return {
    mask,
    result,
    get bytes() {
      return solver?.bytes ?? mask.byteLength + result.byteLength;
    },
    get current() {
      return solver;
    },
    prepare(
      table: Float32Array,
      indices: Uint32Array,
      names?: readonly string[],
    ) {
      return (solver ??= fabricMotion(
        verts,
        table,
        mask,
        indices,
        names,
        result,
      ));
    },
  };
}

export function fabricMotion(
  verts: Float32Array,
  table: Float32Array,
  mask: Uint8Array,
  indices: Uint32Array = new Uint32Array(),
  names: readonly string[] = [],
  result = new Float32Array(verts.length / 4),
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
  const moving = Int32Array.from(
    new Set(render.map((i) => verts[12 * i + 10] * 3)),
  );
  const skirt = indices.length
    ? skirtSupport(verts, table, mask, rep, moving, names)
    : undefined;
  const proxy = skirt
    ? undefined
    : sampleCloth(verts, rep, moving, mask, indices);
  const { pairs, joins } = fabricLinks(
    verts,
    proxy?.triangles ?? indices,
    proxy?.contacts ?? mask,
    rep,
  );
  const involved = new Set<number>(proxy?.moving ?? moving);
  for (let i = 0; i < pairs.length; i += 5) {
    involved.add(pairs[i]);
    involved.add(pairs[i + 1]);
  }
  const particles = Int32Array.from(involved);
  const compliance = {
    lambda: new Float32Array(pairs.length / 5),
    stretch: 0,
    bend: 0,
  };
  const grid = pairs.length ? materialGrid(verts, rep, particles) : null;
  const hanging = proxy
    ? proxy.hanging
    : grid && !skirt
      ? suspension(verts, rep, particles, mask)
      : undefined;
  const lining = proxy?.lining;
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
  const previousHem = skirt ? field() : undefined;
  let sampled: symbol | undefined;
  const radius = new Float32Array(mask.length).fill(
    pairs.length ? 0.105 : 0.045,
  );
  const contact = new Float32Array(3);
  const anchor = field(),
    target = field(),
    spread = field(),
    world = field(),
    velocity = field(),
    local = field();
  let initialized = false;
  function reset() {
    initialized = false;
    velocity.fill(0);
    local.fill(0);
    result.fill(0);
  }
  function slide(
    body: ReturnType<typeof bodyContacts>,
    p: number,
    remaining: number,
  ) {
    // Use skin-relative coordinates for each contact. The body grid
    // is posed at the frame endpoint, so carry both the particle
    // and its local anchor to that frame before testing contact.
    for (let k = p; k < p + 3; k++)
      contact[k - p] = world[k] + remaining * (target[k] - anchor[k]);
    const x = contact[0],
      y = contact[1],
      z = contact[2];
    body.pushOut(contact, 0, undefined, 0.007);
    const a = contact[0] - x,
      b = contact[1] - y,
      c = contact[2] - z;
    const sq = a * a + b * b + c * c;
    if (sq <= 1e-12) return;
    // Coulomb friction bounds tangential drag by the normal lift.
    const u = contact[0] - target[p] - local[p],
      v = contact[1] - target[p + 1] - local[p + 1],
      w = contact[2] - target[p + 2] - local[p + 2];
    const normal = (u * a + v * b + w * c) / sq;
    const tx = u - normal * a,
      ty = v - normal * b,
      tz = w - normal * c;
    const friction = Math.min(
      1,
      0.4 * Math.sqrt(sq / Math.max(1e-12, tx * tx + ty * ty + tz * tz)),
    );
    world[p] += a - friction * tx;
    world[p + 1] += b - friction * ty;
    world[p + 2] += c - friction * tz;
  }
  // An edge can cut through a forearm with both corners clear. Skip
  // virtual bending springs and long diagonals spanning openings.
  function supportEdges(body: ReturnType<typeof bodyContacts>) {
    for (let e = 0; e < supported.length; e += 5) {
      if (
        supported[e + 2] < 0.019 ||
        supported[e + 2] > 0.105 ||
        supported[e + 3] + supported[e + 4] < 0.5
      )
        continue;
      const a = supported[e],
        b = supported[e + 1];
      for (let j = 0; j < 3; j++)
        contact[j] = 0.5 * (world[a + j] + world[b + j]);
      body.pushOut(contact, 0);
      for (let j = 0; j < 3; j++) {
        const delta = contact[j] - 0.5 * (world[a + j] + world[b + j]);
        if (mask[a / 3]) world[a + j] += delta;
        if (mask[b / 3]) world[b + j] += delta;
      }
    }
  }
  function advance(
    pose: Float32Array,
    seconds: number,
    body?: ReturnType<typeof bodyContacts>,
    stack?: ArrayLike<number>,
    gravityScale = 1,
    // With pending layer contacts only the collision samples are read.
    // settleContacts publishes every render corner after the last barrier.
    contactsPending = false,
    response: FabricResponse = cotton,
  ) {
    if (!(seconds > 0 && seconds <= 0.1)) reset();
    for (const p of particles)
      skinPoint(verts, table, pose, rep[p / 3], target, p, 0, stack);
    if (lining)
      for (const p of lining.ids)
        skinPoint(verts, table, pose, rep[p / 3], target, p, 0, stack);
    // A sampled link can bridge several joints. Reusing its bind
    // length would pull the posed hem through the legs even on a seek.
    // Constrain the extra motion around the current skinned shape.
    // Pendant suspension, stitch welds and the full mesh keep their
    // original rest lengths.
    if (proxy && !hanging)
      for (let i = 0; i < pairs.length; i += 5) {
        if (pairs[i + 3] + pairs[i + 4] >= 0.99) continue;
        const a = pairs[i],
          b = pairs[i + 1];
        const x = target[a] - target[b],
          y = target[a + 1] - target[b + 1],
          z = target[a + 2] - target[b + 2];
        pairs[i + 2] = Math.sqrt(x * x + y * y + z * z);
      }
    if (sampled !== body?.restId) {
      if (body && pairs.length && !skirt && !hanging) {
        for (const p of particles) {
          const k = rep[p / 3] * 12;
          if (!mask[p / 3]) continue;
          const travel = body.travelLimit(verts[k], verts[k + 1], verts[k + 2]);
          // A particle stands in for a patch of cloth. Reserve half its
          // travel for unsampled folds between neighbouring particles.
          radius[p / 3] = proxy ? 0.5 * travel : travel;
        }
      } else radius.fill(pairs.length ? 0.105 : 0.045);
      sampled = body?.restId;
    }
    const drape = skirt && body?.envelope(pose, skirt.pelvis);
    let hemFreedom = 1;
    if (skirt) {
      hemFreedom = skirt.support(target, pose, stack, body?.height);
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
    const seek = !initialized;
    if (seek) {
      anchor.set(target);
      initialized = true;
      if (skirt) {
        spread.set(skirt.shift);
        finishHem(spread, hemFreedom, 0, body);
        publish(spread);
      }
      if (skirt || !body || !grid) return;
    }
    // Bound catch-up work on dense scans. A slow frame must not cause
    // progressively more substeps until the preview continually resets.
    const dense = pairs.length > 300_000;
    const steps = Math.min(
      dense ? 4 : 12,
      Math.max(1, Math.ceil(seconds * (dense ? 60 : 120) - 1e-6)),
    );
    // On a direct seek resolve static contacts, without introducing
    // momentum from an unrelated frame or dividing by zero.
    const dt = seek ? 1 / 120 : seconds / steps;
    const stiffnessScale = 4 ** (response.stiffness / 50 - 1);
    const damping = 3 + 0.16 * response.damping;
    const drag = Math.exp(-damping * dt);
    const forceStep = (1 - drag) / damping;
    const timeScale = 1 / (120 * dt) ** 2;
    // Stretch varies less than bending. Soft silk can fold readily
    // without turning the warp and weft into rubber.
    compliance.stretch = (0.025 * timeScale) / Math.sqrt(stiffnessScale);
    compliance.bend = (2 * timeScale) / stiffnessScale;
    const scale = Number.isFinite(gravityScale)
      ? Math.min(2, Math.max(0, gravityScale))
      : 1;
    const pull = hanging?.(target);
    for (let s = 1; !seek && s <= steps; s++) {
      for (const p of particles) {
        const f = mask[p / 3] / 255;
        const inertia = (f * response.inertia) / 100;
        const stiffness = (430 - 295 * f) * stiffnessScale;
        for (let j = p; j < p + 3; j++) {
          const travel = (target[j] - anchor[j]) / steps;
          const relative = local[j] - inertia * travel;
          const gravity =
            scale *
            f *
            (pull ? -stiffness * pull[j - p] : j === p + 1 ? 9.81 : 0);
          velocity[j] =
            velocity[j] * drag - (stiffness * relative + gravity) * forceStep;
          world[j] = anchor[j] + s * travel + relative + velocity[j] * dt;
        }
      }
      compliance.lambda.fill(0);
      for (let iteration = 0; iteration < (dense ? 2 : 3); iteration++)
        solveLinks(pairs, world, 0, compliance);
      for (const p of particles) {
        if (!mask[p / 3]) continue;
        // Resolve at most every other substep and always at the endpoint.
        if (body && (steps - s) % 2 === 0) {
          slide(body, p, (steps - s) / steps);
        }
        const f = mask[p / 3] / 255;
        const inertia = (f * response.inertia) / 100;
        const limit = f * radius[p / 3];
        let sq = 0;
        for (let j = p; j < p + 3; j++) {
          const travel = (target[j] - anchor[j]) / steps;
          const d = world[j] - (anchor[j] + s * travel);
          // Update momentum from the constrained pose, removing imposed
          // anchor motion so an arm swing can settle with the hand at rest.
          velocity[j] = Math.max(
            -3,
            Math.min(3, (d - local[j] + inertia * travel) / dt),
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
        else if (body && mask[p / 3]) body.pushOut(world, p, target);
      }
      for (let it = 0; it < 3; ++it) solveLinks(pairs, world, 1.2);
      if (body && !skirt) {
        for (const p of particles)
          if (mask[p / 3]) body.pushOut(world, p, undefined, 0.009);
        supportEdges(body);
        for (let it = 0; it < 2; ++it) solveLinks(pairs, world, 1.2);
      }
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
    if (skirt) {
      for (const p of particles)
        for (let j = p; j < p + 3; j++) display[j] += skirt.shift[j];
      // The reaction to a change in support trails by at most 35 ms.
      const memory = (response.inertia / 100) * 0.035;
      finishHem(
        display,
        hemFreedom,
        memory > 0 ? Math.exp(-seconds / memory) : 0,
        body,
      );
    }
    publish(display, contactsPending);
  }
  // Filter in displacement space. Rigid motion of the wearer must not
  // pull on the skirt, and layer contacts must not feed back as momentum.
  function finishHem(
    display: Float32Array,
    freedom: number,
    memory: number,
    body?: ReturnType<typeof bodyContacts>,
  ) {
    if (!skirt || !previousHem) return;
    for (const p of particles) {
      if (!skirt.amount[p / 3]) continue;
      for (let j = p; j < p + 3; j++) {
        display[j] *= freedom;
        if (body && memory)
          display[j] += (previousHem[j] - display[j]) * memory;
      }
    }
    if (body) {
      // Distribute abrupt changes of support over neighbouring folds.
      // Here the constrained lengths are differences of offsets, so
      // these passes leave the underlying skin animation intact.
      const dense = supported.length > 300_000;
      const passes = dense ? 2 : 4;
      for (let i = 0; i < passes; i++) solveLinks(supported, display, 0.35);
      // Blending can sink a panel back into a bent thigh. Recheck
      // actual points and edge centres at the displayed pose. Reduce
      // pressure approaching the pins and couple the shortest seams.
      for (let pass = 0; pass < (dense ? 1 : 2); pass++) {
        for (const p of particles) {
          for (let j = p; j < p + 3; j++)
            world[j] = target[j] - skirt.shift[j] + display[j];
          if (skirt.amount[p / 3]) body.pushOut(world, p, undefined, 0.01);
        }
        supportEdges(body);
        for (const p of particles) {
          const gain = Math.min(1, 3 * skirt.amount[p / 3]);
          if (!gain) continue;
          for (let j = p; j < p + 3; j++) {
            const corrected = world[j] - target[j] + skirt.shift[j];
            display[j] += gain * (corrected - display[j]);
          }
        }
        for (let i = 0; i < passes; i++) solveLinks(short, display, 0.35);
      }
    }
    previousHem.set(display);
  }
  function publish(display: Float32Array, partial = false) {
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
    proxy?.project(display, partial);
    if (!partial && initialized && lining)
      lining.correct(display, target, world);
    for (const i of render) {
      const src = 3 * verts[12 * i + 10],
        dst = 3 * i;
      if (partial && proxy && !proxy.contacts[src / 3]) continue;
      result[dst] = display[src];
      result[dst + 1] = display[src + 1];
      result[dst + 2] = display[src + 2];
    }
  }
  // Broadcast the corrected displacement across neighboring folds and
  // duplicate panels without feeding collision energy into the next step.
  function settleContacts() {
    if (!grid) return;
    for (const p of particles) {
      const offset = rep[p / 3] * 3;
      for (let j = 0; j < 3; j++) world[p + j] = result[offset + j];
    }
    grid.smooth(world, spread);
    for (const p of particles) {
      const limit = (0.105 * mask[p / 3]) / 255;
      if (!limit) continue;
      for (let j = p; j < p + 3; j++)
        spread[j] = 0.35 * world[j] + 0.65 * spread[j];
      const length = Math.sqrt(
        spread[p] ** 2 + spread[p + 1] ** 2 + spread[p + 2] ** 2,
      );
      if (length > limit)
        for (let j = p; j < p + 3; j++) spread[j] *= limit / length;
    }
    // A hip contact can push one particle across the edge of a cell.
    // Relax the sampled offsets before the final transfer. Render
    // vertices outside the painted area are never written.
    if (proxy && !hanging) {
      for (let k = 0; k < 2; k++) {
        grid.smooth(spread, world);
        grid.smooth(world, spread);
      }
    }
    publish(spread);
  }
  return {
    settleContacts,
    advance,
    reset,
    result,
    mask,
    draped: !!skirt,
    contacts: proxy?.contacts,
    bytes:
      (proxy?.bytes ?? 0) +
      (lining?.bytes ?? 0) +
      (skirt ? skirt.amount.byteLength + skirt.shift.byteLength : 0) +
      (previousHem?.byteLength ?? 0) +
      (supported === pairs ? 0 : supported.byteLength) +
      (short === pairs ? 0 : short.byteLength) +
      (grid?.bytes ?? 0) +
      contact.byteLength +
      radius.byteLength +
      6 * anchor.byteLength +
      pairs.byteLength +
      compliance.lambda.byteLength +
      joins.byteLength +
      particles.byteLength +
      rep.byteLength +
      result.byteLength +
      mask.byteLength +
      8 * render.length,
  };
}

// A contact follows the *posed* layer underneath, including its painted
// motion. Bind each moving point once in rest space so a fast step cannot
// silently move the point through a thin, double-sided trouser panel.
export type FabricLayer = {
  bones?: readonly string[];
  indices?: Uint32Array;
  verts: Float32Array;
  table: Float32Array;
  stack?: ArrayLike<number>;
  movement?: { result: Float32Array; mask: Uint8Array; contacts?: Uint8Array };
  thickness: number;
};

// Barrier lifetime matches the stack offsets. Pack just the sampled skin
// into contiguous streams so each horizontal section can be accumulated
// without chasing the render mesh and weight table on every frame.
function sampleSkin(layer: FabricLayer, samples: Int32Array) {
  const count = samples.length;
  const { verts, stack, table } = layer;
  const centers = new Float64Array(3 * count);
  const start = new Uint32Array(count + 1);
  const target = new Float32Array(3 * count);
  for (let k = 0; k < count; k++) {
    const i = samples[k];
    start[k + 1] = start[k] + verts[12 * i + 9];
    for (let d = 0; d < 3; d++)
      centers[3 * k + d] = verts[12 * i + d] + (stack?.[3 * i + d] ?? 0);
  }
  const bones = new Uint32Array(start[count]);
  const weights = new Float32Array(start[count]);
  for (let k = 0; k < count; k++) {
    let j = verts[samples[k] * 12 + 8] * 2;
    for (let v = start[k]; v < start[k + 1]; v++) {
      bones[v] = table[j++] * 16;
      weights[v] = table[j++];
    }
  }
  return (pose: Float32Array) => {
    for (let k = 0; k < count; k++) {
      const i = k * 3;
      const x = centers[i],
        y = centers[i + 1],
        z = centers[i + 2];
      const first = start[k],
        last = start[k + 1];
      let a = 0,
        b = 0,
        c = 0;
      for (let j = first; j < last; j++) {
        const m = bones[j],
          w = weights[j];
        a +=
          w * (x * pose[m] + y * pose[m + 4] + z * pose[m + 8] + pose[m + 12]);
        b +=
          w *
          (x * pose[m + 1] + y * pose[m + 5] + z * pose[m + 9] + pose[m + 13]);
        c +=
          w *
          (x * pose[m + 2] + y * pose[m + 6] + z * pose[m + 10] + pose[m + 14]);
      }
      target[i] = last === first ? x : a;
      target[i + 1] = last === first ? y : b;
      target[i + 2] = last === first ? z : c;
    }
    return target;
  };
}

// A hem can slide from one thigh to the other. The nearest point in the
// bind pose stops being useful in that situation. Surround both moving
// legs with horizontal sections of the actual inner garment. Restrict
// this to layers spanning the hips so a belt cannot fill in a sleeve.
function hipBarrier(upper: FabricLayer, lower: FabricLayer, gap: number) {
  const names = lower.bones;
  if (!names || !upper.movement) return;
  const hip = names.findIndex((s) => s.toLowerCase() === "pelvis");
  if (hip < 0) return;
  const central = names.map((s) =>
    /^(pelvis|spine_0[123]|thigh_.*[lr])$/i.test(s),
  );
  const inner = lower.verts,
    outer = upper.verts;
  const members: number[] = [];
  const seen = new Set<number>();
  let lo = Infinity,
    hi = -Infinity,
    minX = Infinity,
    maxX = -Infinity,
    minZ = Infinity,
    maxZ = -Infinity;
  // Thin, overlapping panels share samples. The expansion below includes
  // a margin for the sampling error and vertex interpolation.
  for (let i = 0; i < inner.length; i += 12) {
    const start = inner[i + 8] * 2,
      end = start + inner[i + 9] * 2;
    let weight = 0;
    for (let k = start; k < end; k += 2)
      if (central[lower.table[k]]) weight += lower.table[k + 1];
    if (weight < 0.24) continue;
    const x = inner[i],
      y = inner[i + 1],
      z = inner[i + 2];
    const key =
      Math.floor(x / 0.009) * 1048576 +
      Math.floor(y / 0.009) * 1024 +
      Math.floor(z / 0.009);
    if (seen.has(key)) continue;
    seen.add(key);
    members.push(i / 12);
    lo = Math.min(lo, y);
    hi = Math.max(hi, y);
    minX = Math.min(minX, x);
    maxX = Math.max(maxX, x);
    minZ = Math.min(minZ, z);
    maxZ = Math.max(maxZ, z);
  }
  if (minX > -0.066 || maxX < 0.066 || maxZ - minZ < 0.14) return;
  const { result } = upper.movement;
  const mask = upper.movement.contacts ?? upper.movement.mask;
  const remaining = mask.slice();
  const ids: number[] = [];
  for (let i = 0; i < outer.length; i += 12) {
    if (
      mask[outer[i + 10]] &&
      outer[i + 1] >= lo - 0.12 &&
      outer[i + 1] <= hi + 0.12
    ) {
      ids.push(i / 12);
      remaining[outer[i + 10]] = 0;
    }
  }
  if (!ids.length) return;
  const step = 0.012,
    n = 24;
  const dx = Float32Array.from({ length: n }, (_, i) =>
    Math.cos((2 * Math.PI * i) / n),
  );
  const dz = Float32Array.from({ length: n }, (_, i) =>
    Math.sin((2 * Math.PI * i) / n),
  );
  const hull = new Float32Array(256 * n);
  const slices = new Float64Array(hull.length);
  const padding = upper.movement.contacts ? 0.016 : 0.01;
  const samples = Int32Array.from(members),
    moving = Int32Array.from(ids);
  const underSkin = sampleSkin(lower, samples),
    outerSkin = sampleSkin(upper, moving);
  const protect = (pose: Float32Array) => {
    const origin =
      pose[hip * 16 + 13] + 0.5 * (lo + hi) * pose[hip * 16 + 5] - 128 * step;
    const extra = lower.movement?.result;
    slices.fill(-Infinity);
    const under = underSkin(pose),
      p = outerSkin(pose);
    for (let s = 0; s < samples.length; s++) {
      const i = samples[s];
      const x = under[3 * s] + (extra?.[3 * i] ?? 0),
        z = under[3 * s + 2] + (extra?.[3 * i + 2] ?? 0);
      const y = (under[3 * s + 1] + (extra?.[3 * i + 1] ?? 0) - origin) / step;
      const row = Math.floor(y);
      if (row < 1 || row >= 254) continue;
      for (let d = 0; d < n; d++) {
        // Allow for irregular sampling, diagonal triangles spanning
        // adjacent rows and the seam relaxation after projection.
        const h = x * dx[d] + z * dz[d] + gap + padding;
        const k = row * n + d;
        slices[k] = Math.max(slices[k], h);
      }
    }
    // Expand the support function once per height slice. Taking the
    // maximum commutes with the fixed margin for neighbouring rows.
    for (let k = 0; k < hull.length; k++) {
      hull[k] = Math.max(
        slices[k],
        k >= n ? slices[k - n] : -Infinity,
        k >= 2 * n ? slices[k - 2 * n] - 0.004 : -Infinity,
        k + n < hull.length ? slices[k + n] - 0.004 : -Infinity,
      );
    }
    for (let s = 0; s < moving.length; s++) {
      const i = moving[s];
      const j = 3 * i;
      let depth = 0,
        ax = 0,
        az = 0,
        travel = 1;
      // Use a continuous outward direction for the whole panel rather
      // than letting neighbors escape across opposite sides of a thigh.
      for (let attempt = 0; attempt < 2; attempt++) {
        const x = p[3 * s] + result[j] * travel,
          z = p[3 * s + 2] + result[j + 2] * travel;
        const y = (p[3 * s + 1] + result[j + 1] * travel - origin) / step;
        const row = Math.floor(y);
        depth = 0;
        if (row < 0 || row >= 255) break;
        const t = y - row;
        const start = row * n;
        if (!Number.isFinite(hull[start]) || !Number.isFinite(hull[start + n]))
          break;
        const rx = p[3 * s] - 0.5 * (hull[start] - hull[start + n / 2]);
        const rz =
          p[3 * s + 2] -
          0.5 * (hull[start + n / 4] - hull[start + (3 * n) / 4]);
        const length = Math.sqrt(rx * rx + rz * rz);
        if (length < 1e-5) break;
        ax = rx / length;
        az = rz / length;
        depth = Infinity;
        for (let d = 0; d < n; d++) {
          const k = start + d;
          const h = hull[k] * (1 - t) + hull[k + n] * t;
          const delta = h - x * dx[d] - z * dz[d];
          if (delta <= 0) {
            depth = 0;
            break;
          }
          const speed = ax * dx[d] + az * dz[d];
          if (speed > 0) depth = Math.min(depth, delta / speed);
        }
        // Resist downward travel into a raised leg before allowing an
        // excessive sideways stretch, keeping momentum on free folds.
        if (depth <= 0.016 || attempt) break;
        travel = 0.016 / depth;
      }
      if (!depth && travel === 1) continue;
      const ex = result[j] * travel + depth * ax,
        ey = result[j + 1] * travel,
        ez = result[j + 2] * travel + depth * az;
      const limit = (0.105 * mask[outer[12 * i + 10]]) / 255;
      if (ex * ex + ey * ey + ez * ez <= limit * limit) {
        result[j] = ex;
        result[j + 1] = ey;
        result[j + 2] = ez;
      } else {
        // A knee can stand farther forward than the brush limit. Find
        // the nearest reachable support plane above the knee as well.
        // Prefer a small lift over pulling a point across the thigh.
        let best = Infinity,
          bx = 0,
          by = 0,
          bz = 0;
        const budget = Math.floor(limit / step);
        for (let l = 0; l <= budget; l++) {
          const lift = l * step;
          const y = (p[3 * s + 1] + lift - origin) / step;
          const row = Math.floor(y),
            t = y - row;
          const k = row * n;
          if (
            row < 0 ||
            row >= 255 ||
            !Number.isFinite(hull[k]) ||
            !Number.isFinite(hull[k + n])
          )
            break;
          const allowed = Math.sqrt(Math.max(0, limit * limit - lift * lift));
          for (let d = 0; d < n; d++) {
            const cos = ax * dx[d] + az * dz[d];
            if (cos < 0.45) continue;
            const h = hull[k + d] * (1 - t) + hull[k + n + d] * t;
            const distance = Math.max(
              0,
              h - p[3 * s] * dx[d] - p[3 * s + 2] * dz[d],
            );
            const need = Math.max(0, distance - allowed);
            const score =
              distance * distance +
              lift * lift +
              0.002 * (1 - cos) +
              need * 0.55;
            if (score < best) {
              best = score;
              const delta = Math.min(allowed, distance);
              bx = delta * dx[d];
              by = lift;
              bz = delta * dz[d];
            }
          }
        }
        if (best < Infinity) {
          result[j] = bx;
          result[j + 1] = by;
          result[j + 2] = bz;
        }
      }
    }
  };
  return { protect, remaining };
}

export function fabricBarrier(
  upper: FabricLayer,
  lower: FabricLayer,
  outside = false,
  allowance = 0,
) {
  const moving = upper.movement;
  if (!moving) return;
  const margin =
    Math.max(0.002, (upper.thickness + lower.thickness) * 0.0005) +
    0.001 +
    allowance;
  const wrap = outside ? undefined : hipBarrier(upper, lower, margin);
  // The hip envelope covers the hem, but leaves higher contacts on the
  // very same garment (e.g. cuffs over shirt sleeves) to the panel pass.
  const active = wrap?.remaining ?? moving.contacts ?? moving.mask;
  if (wrap && !active.some(Boolean)) return wrap.protect;
  const inner = lower.verts,
    outer = upper.verts;
  const pitch = outside ? 0.065 : 0.035;
  const cell = (x: number, y: number, z: number) =>
    Math.floor(x / pitch) * 1048576 +
    Math.floor(y / pitch) * 1024 +
    Math.floor(z / pitch);
  const x = (l: FabricLayer, i: number, k: number) =>
    l.verts[i * 12 + k] + (l.stack?.[3 * i + k] ?? 0);
  let minX = Infinity,
    minY = Infinity,
    minZ = Infinity,
    maxX = -Infinity,
    maxY = -Infinity,
    maxZ = -Infinity;
  for (let i = 0; i < outer.length / 12; i++)
    if (active[outer[12 * i + 10]]) {
      const a = x(upper, i, 0),
        b = x(upper, i, 1),
        c = x(upper, i, 2);
      minX = Math.min(minX, a);
      minY = Math.min(minY, b);
      minZ = Math.min(minZ, c);
      maxX = Math.max(maxX, a);
      maxY = Math.max(maxY, b);
      maxZ = Math.max(maxZ, c);
    }
  const grid = new Map<number, number>();
  const links = new Int32Array(inner.length / 12);
  const unique = new Set<number>();
  for (let i = 0; i < links.length; i++) {
    const a = x(lower, i, 0),
      b = x(lower, i, 1),
      c = x(lower, i, 2);
    if (
      a < minX - pitch ||
      a > maxX + pitch ||
      b < minY - pitch ||
      b > maxY + pitch ||
      c < minZ - pitch ||
      c > maxZ + pitch
    )
      continue;
    const id = cell(6 * a, 6 * b, 6 * c);
    if (unique.has(id)) continue;
    unique.add(id);
    const key = cell(x(lower, i, 0), x(lower, i, 1), x(lower, i, 2));
    links[i] = grid.get(key) ?? -1;
    grid.set(key, i);
  }
  const faces = panelContacts(upper, lower, active, pitch);
  if (!grid.size && !faces?.size) return wrap?.protect;
  const matches: number[] = [],
    panels: number[] = [],
    copies: number[] = [];
  const particles = new Map<number, number>();
  for (let i = 0; i < outer.length / 12; i++) {
    const id = outer[12 * i + 10];
    if (!active[id]) continue;
    const prev = particles.get(id);
    if (prev !== undefined) {
      if (prev >= 0) copies.push(i, prev);
      continue;
    }
    const a = x(upper, i, 0),
      b = x(upper, i, 1),
      c = x(upper, i, 2);
    const key = cell(a, b, c);
    let best = pitch * pitch,
      j = -1;
    for (let r = -1; r <= 1; r++)
      for (let s = -1; s <= 1; s++)
        for (let t = -1; t <= 1; t++) {
          for (
            let k = grid.get(key + r * 1048576 + s * 1024 + t) ?? -1;
            k >= 0;
            k = links[k]
          ) {
            const d =
              (a - x(lower, k, 0)) ** 2 +
              (b - x(lower, k, 1)) ** 2 +
              (c - x(lower, k, 2)) ** 2;
            if (d < best) {
              best = d;
              j = k;
            }
          }
        }
    const panel = faces?.get(i);
    if (panel && panel.depth * panel.depth < best && lower.indices) {
      const { face, depth } = panel;
      const indices = lower.indices;
      panels.push(
        i,
        indices[face],
        indices[face + 1],
        indices[face + 2],
        Math.sign(depth),
      );
      particles.set(id, i);
      continue;
    }
    particles.set(id, j < 0 ? -1 : i);
    if (j < 0) continue;
    const dx = a - x(lower, j, 0),
      dy = b - x(lower, j, 1),
      dz = c - x(lower, j, 2);
    // Stabilize the direction on sparse panels. Use the rest separation
    // to orient normals even on linings with inverted winding.
    const nx = inner[j * 12 + 3],
      ny = inner[j * 12 + 4],
      nz = inner[j * 12 + 5];
    const d = nx * dx + ny * dy + nz * dz;
    const amount = Math.sqrt(best);
    if (outside && amount > 1e-6) {
      // A pinned shell is a stop, never an additional source of pressure.
      // Bound the offset by the available room in its current pose.
      matches.push(i, j, dx / amount, dy / amount, dz / amount);
    } else if (Math.abs(d) > amount * 0.32 && Math.abs(d) > 1e-6) {
      const sign = Math.sign(d);
      matches.push(i, j, nx * sign, ny * sign, nz * sign);
    } else if (amount > 1e-6)
      matches.push(i, j, dx / amount, dy / amount, dz / amount);
    else matches.push(i, j, nx, ny, nz);
  }
  if (!matches.length && !panels.length) return wrap?.protect;
  const pairs = Float32Array.from(matches),
    planar = Int32Array.from(panels),
    seams = Uint32Array.from(copies);
  const point = new Float32Array(6);
  const tri = new Triangle(),
    normal = new Vector3(),
    p = new Vector3(),
    near = new Vector3();
  const corners = [tri.a, tri.b, tri.c];
  return (pose: Float32Array) => {
    wrap?.protect(pose);
    // The solve runs inside out. A shell above us still holds offsets
    // from the previous frame or seek. Only the layers below us have
    // already responded to this pose.
    const extra = moving.result,
      under = outside ? undefined : lower.movement?.result;
    for (let k = 0; k < planar.length; k += 5) {
      const i = planar[k],
        u = i * 3;
      skinPoint(outer, upper.table, pose, i, point, 0, 0, upper.stack);
      p.fromArray(point);
      for (let f = 0; f < 3; f++) {
        const j = planar[k + f + 1];
        skinPoint(inner, lower.table, pose, j, point, 0, 0, lower.stack);
        corners[f].fromArray(point);
        if (under) corners[f].add(near.fromArray(under, 3 * j));
      }
      tri.getNormal(normal).multiplyScalar(planar[k + 4]);
      if (!normal.lengthSq()) continue;
      const base = normal.dot(p) - normal.dot(tri.a);
      const reserve = outside
        ? margin + (moving.contacts ? 0.017 : 0.006)
        : margin;
      const minimum = outside ? Math.min(0, reserve - base) : reserve - base;
      // When the particle slides past a cuff, do not bind it to an
      // infinite plane. Keep a small overlap for adjacent panels.
      p.add(near.fromArray(extra, u));
      p.addScaledVector(normal, normal.dot(tri.a) - normal.dot(p));
      if (tri.closestPointToPoint(p, near).distanceToSquared(p) > 0.012 ** 2)
        continue;
      const limit = (0.105 * active[outer[12 * i + 10]]) / 255;
      projectContact(extra, u, normal.x, normal.y, normal.z, minimum, limit);
    }
    for (let k = 0; k < pairs.length; k += 5) {
      const i = pairs[k],
        j = pairs[k + 1];
      skinPoint(outer, upper.table, pose, i, point, 0, 0, upper.stack);
      skinPoint(inner, lower.table, pose, j, point, 3, 0, lower.stack);
      if (outside) {
        const u = i * 3;
        const x = point[0] - point[3],
          y = point[1] - point[4],
          z = point[2] - point[5];
        // Keep room for the contact sample, adjacent faces and the
        // spread of a coarse particle over both sides of a thin strip.
        const clearance = Math.max(
          0,
          Math.sqrt(x * x + y * y + z * z) -
            margin -
            (moving.contacts ? 0.017 : 0.006),
        );
        const length = Math.sqrt(
          extra[u] ** 2 + extra[u + 1] ** 2 + extra[u + 2] ** 2,
        );
        if (length > clearance) {
          const t = clearance / length;
          extra[u] *= t;
          extra[u + 1] *= t;
          extra[u + 2] *= t;
        }
        continue;
      }
      let nx = 0,
        ny = 0,
        nz = 0;
      const a = pairs[k + 2],
        b = pairs[k + 3],
        c = pairs[k + 4];
      const start = inner[j * 12 + 8] * 2,
        end = start + inner[j * 12 + 9] * 2;
      if (start === end) {
        nx = a;
        ny = b;
        nz = c;
      }
      for (let l = start; l < end; l += 2) {
        const m = lower.table[l] * 16,
          w = lower.table[l + 1];
        nx += w * (a * pose[m] + b * pose[m + 4] + c * pose[m + 8]);
        ny += w * (a * pose[m + 1] + b * pose[m + 5] + c * pose[m + 9]);
        nz += w * (a * pose[m + 2] + b * pose[m + 6] + c * pose[m + 10]);
      }
      const inv = 1 / Math.max(1e-6, Math.sqrt(nx * nx + ny * ny + nz * nz));
      nx *= inv;
      ny *= inv;
      nz *= inv;
      const u = i * 3,
        v = j * 3;
      const dx = point[0] + extra[u] - point[3] - (under?.[v] ?? 0);
      const dy = point[1] + extra[u + 1] - point[4] - (under?.[v + 1] ?? 0);
      const dz = point[2] + extra[u + 2] - point[5] - (under?.[v + 2] ?? 0);

      const penetration = margin - (dx * nx + dy * ny + dz * nz);
      if (penetration <= 0) continue;
      // Do not tether a coat to a leg that has moved entirely away.
      const along = margin - penetration;
      if (dx * dx + dy * dy + dz * dz - along * along > 0.105 * 0.105) continue;
      const limit = (0.105 * active[outer[12 * i + 10]]) / 255;
      const required =
        penetration + nx * extra[u] + ny * extra[u + 1] + nz * extra[u + 2];
      projectContact(extra, u, nx, ny, nz, required, limit);
    }
    for (let k = 0; k < seams.length; k += 2) {
      const u = seams[k] * 3,
        v = seams[k + 1] * 3;
      for (let a = 0; a < 3; a++) extra[u + a] = extra[v + a];
    }
  };
}
