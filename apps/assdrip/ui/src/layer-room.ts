import { Vector3 } from "three";
import type { Layering } from "./api";
import type { LayerStart } from "./layer-guard.ts";
import { type FabricLayer, materialGrid } from "./movement.ts";
import { layerPressure, patchSize } from "./layer-pressure.ts";

type Surface = FabricLayer & { settings?: Layering };

// An unpainted lining can give up a little of its free space during a
// bend. Never replace a deliberate fit, pressure or tuck setting.
function automatic(layer: Surface) {
  const s = layer.settings;
  return (
    layer.movement &&
    layer.indices &&
    layer.thickness === 3 &&
    (!s ||
      (s.enabled &&
        s.pushOut &&
        !s.tuckIn &&
        !s.underCollar &&
        s.inward === 100 &&
        s.outward === 100))
  );
}

// Bind once per fitted stack. Query a fixed-size patch instead of picking
// one normal at an armpit or a seam. A shared budget bounds pathological
// meshes with many samples at the same location.
const cells = Array.from({ length: 125 }, (_, i) => {
  const x = (i % 5) - 2,
    y = (Math.floor(i / 5) % 5) - 2,
    z = Math.floor(i / 25) - 2;
  return {
    x,
    y,
    z,
    offset: x * 1048576 + y * 1024 + z,
    d2: x * x + y * y + z * z,
  };
}).sort((a, b) => a.d2 - b.d2);

function nearby(verts: Float32Array, reach: number, count: number) {
  const pitch = reach / 2;
  const bins = new Map<number, number[]>();
  const key = (x: number, y: number, z: number) =>
    Math.floor(x / pitch) * 1048576 +
    Math.floor(y / pitch) * 1024 +
    Math.floor(z / pitch);
  for (let i = 0; i < verts.length; i += 12) {
    const cell = key(verts[i], verts[i + 1], verts[i + 2]);
    const list = bins.get(cell);
    if (list) list.push(i);
    else bins.set(cell, [i]);
  }
  const ids = new Int32Array(count);
  const d2 = new Float64Array(count);
  let visits = 8_000_000;
  return (p: Vector3) => {
    const bin = key(p.x, p.y, p.z);
    const x = p.x / pitch - Math.floor(p.x / pitch) - 0.5,
      y = p.y / pitch - Math.floor(p.y / pitch) - 0.5,
      z = p.z / pitch - Math.floor(p.z / pitch) - 0.5;
    let n = 0;
    d2.fill(reach * reach);
    for (const cell of cells) {
      // Start in the containing cell, then skip bins farther away
      // than the patch already found.
      const dx = Math.max(0, Math.abs(x - cell.x) - 0.5),
        dy = Math.max(0, Math.abs(y - cell.y) - 0.5),
        dz = Math.max(0, Math.abs(z - cell.z) - 0.5);
      if ((dx * dx + dy * dy + dz * dz) * pitch * pitch >= d2[count - 1])
        continue;
      const list = bins.get(bin + cell.offset);
      if (!list) continue;
      visits -= list.length;
      if (visits < 0) return;
      for (const i of list) {
        const sq =
          (verts[i] - p.x) ** 2 +
          (verts[i + 1] - p.y) ** 2 +
          (verts[i + 2] - p.z) ** 2;
        if (sq >= d2[count - 1]) continue;
        let j = count - 1;
        while (j > 0 && sq < d2[j - 1]) {
          ids[j] = ids[j - 1];
          d2[j] = d2[j - 1];
          j--;
        }
        ids[j] = i;
        d2[j] = sq;
        if (n < count) n++;
      }
    }
    return { ids, n, nearest: Math.sqrt(d2[0]) };
  };
}

// Smooth the displacement, then feather out near frozen details, tight
// body clearance, fragile edges and slivers. Reject a correction that
// still folds a triangle after the local falloff.
function protect(
  verts: Float32Array,
  indices: Uint32Array,
  delta: Float32Array,
  depth: Float32Array,
) {
  const p = new Vector3(),
    q = new Vector3();
  const edge = [new Vector3(), new Vector3(), new Vector3()];
  const moved = edge.map(() => new Vector3());
  for (let pass = 0; pass <= 3; pass++) {
    const pinned = new Set<number>();
    for (let i = 0; i < depth.length; i++) {
      const length = p.fromArray(delta, 3 * i).length();
      if (length > 1e-8 && length > depth[i] - 0.003) pinned.add(i);
    }
    for (let f = 0; f < indices.length; f += 3) {
      for (let d = 0; d < 3; d++) {
        const a = indices[f + d],
          b = indices[f + ((d + 1) % 3)];
        edge[d].fromArray(verts, 12 * a).sub(p.fromArray(verts, 12 * b));
        moved[d]
          .copy(edge[d])
          .add(p.fromArray(delta, 3 * a))
          .sub(q.fromArray(delta, 3 * b));
        const sq = edge[d].lengthSq();
        if (
          sq > 1e-6 &&
          (moved[d].lengthSq() < 0.78 ** 2 * sq ||
            moved[d].lengthSq() > 1.22 ** 2 * sq)
        ) {
          pinned.add(a);
          pinned.add(b);
        }
      }
      p.crossVectors(edge[0], edge[1]);
      q.crossVectors(moved[0], moved[1]);
      if (
        p.lengthSq() > 1e-24 &&
        p.dot(q) <= 0.25 * Math.sqrt(p.lengthSq() * q.lengthSq())
      ) {
        pinned.add(indices[f]);
        pinned.add(indices[f + 1]);
        pinned.add(indices[f + 2]);
      }
    }
    if (!pinned.size) return true;
    if (pass === 3) return false;
    const fixed = new Float32Array(pinned.size * 12);
    let j = 0;
    for (const i of pinned) {
      p.fromArray(verts, 12 * i).toArray(fixed, j);
      j += 12;
    }
    const nearest = nearby(fixed, 0.06, 1);
    for (let i = 0; i < depth.length; i++) {
      const hit = nearest(p.fromArray(verts, 12 * i));
      if (!hit) return false;
      if (hit.n)
        q.fromArray(delta, 3 * i)
          .multiplyScalar(hit.nearest / 0.06)
          .toArray(delta, 3 * i);
    }
  }
  return false;
}

function bind(
  body: Float32Array,
  skin: ReturnType<typeof nearby>,
  layer: Surface,
  rest: Float32Array,
  above: Float32Array,
  middle: boolean,
) {
  const { verts, table, indices, stack, movement } = layer;
  if (!indices || !movement) return;
  const cover = nearby(above, 0.062, patchSize);
  const count = rest.length / 12;
  const links = new Int32Array(count * patchSize).fill(-1);
  const depth = new Float32Array(count),
    raw = new Float32Array(count * 3);
  const p = new Vector3(),
    normal = new Vector3(),
    center = new Vector3(),
    q = new Vector3();
  let active = false;
  for (let i = 0; i < count; i++) {
    if (!movement.mask[verts[12 * i + 10]]) continue;
    p.fromArray(rest, 12 * i);
    const shell = cover(p);
    if (!shell) return;
    for (let j = 0; j < shell.n; j++) {
      const offset = shell.ids[j];
      if (q.fromArray(above, offset).distanceToSquared(p) > 0.054 ** 2) break;
      links[patchSize * i + j] = offset / 4;
    }
    const hit = skin(p);
    if (!hit) return;
    if (!hit.n) continue;
    normal.set(0, 0, 0);
    center.set(0, 0, 0);
    for (let j = 0; j < hit.n; j++) {
      center.add(q.fromArray(body, hit.ids[j]));
      normal.add(q.fromArray(body, hit.ids[j] + 3));
    }
    normal.normalize();
    center.multiplyScalar(1 / hit.n);
    const radial = q.copy(p).sub(center).normalize();
    if (hit.nearest > 0.01 && radial.dot(normal) > 0.1)
      normal.add(radial).normalize();
    depth[i] = Math.min(hit.nearest, q.copy(p).sub(center).dot(normal));
    const room = depth[i] - (middle ? 0.017 : 0.009);
    if (room <= 0) continue;
    if (!shell.n) continue;
    let gap = Infinity;
    for (let j = 0; j < Math.min(5, shell.n); j++)
      gap = Math.min(gap, q.fromArray(above, shell.ids[j]).sub(p).dot(normal));
    const weight =
      Math.min(1, (0.062 - shell.nearest) / 0.032) *
      Math.max(0, Math.min(1, (0.026 - gap) / 0.02));
    const move = weight * Math.min(middle ? 0.006 : 0.012, 0.7 * room);
    if (move > 0) {
      normal.multiplyScalar(-move).toArray(raw, 3 * i);
      active = true;
    }
  }
  if (!active) return;
  const rep = Int32Array.from({ length: count }, (_, i) => i);
  const points = rep.map((i) => 3 * i);
  const delta = new Float32Array(raw.length);
  materialGrid(rest, rep, points, points, false, 0.032).smooth(raw, delta);
  if (!protect(rest, indices, delta, depth) || !delta.some(Boolean)) return;
  const compressed = delta.map((d, i) => d + (stack?.[i] ?? 0));
  // Keep the remaining motion budget local. A tight collar must not
  // borrow the extra room available to the lower hem.
  const reserve = depth.map((gap, i) =>
    Math.max(
      0,
      gap -
        0.006 -
        Math.hypot(delta[i * 3], delta[i * 3 + 1], delta[i * 3 + 2]),
    ),
  );
  const result = new Float32Array(delta.length);
  return {
    links,
    reserve,
    result,
    stack: compressed,
    clearance: middle ? 0.008 : 0.005,
    // Skin the local change as a vector. Bone translations already act
    // on the unmodified stack. The backing guard buffer stays separate
    // so the next layer sees the shift exactly once.
    render(pose: Float32Array, offset: Float32Array) {
      for (let i = 0; i < delta.length; i += 3) {
        let x = offset[i],
          y = offset[i + 1],
          z = offset[i + 2];
        const a = delta[i],
          b = delta[i + 1],
          c = delta[i + 2];
        const start = 2 * verts[4 * i + 8],
          end = start + 2 * verts[4 * i + 9];
        for (let j = start; j < end; j += 2) {
          const m = 16 * table[j],
            w = table[j + 1];
          x += w * (pose[m] * a + pose[m + 4] * b + pose[m + 8] * c);
          y += w * (pose[m + 1] * a + pose[m + 5] * b + pose[m + 9] * c);
          z += w * (pose[m + 2] * a + pose[m + 6] * b + pose[m + 10] * c);
        }
        const limit = (0.105 * movement.mask[verts[4 * i + 10]]) / 255;
        const sq = x * x + y * y + z * z;
        const t = sq > limit * limit ? limit / Math.sqrt(sq) : 1;
        result[i] = x * t;
        result[i + 1] = y * t;
        result[i + 2] = z * t;
      }
      return result;
    },
  };
}

class Rooms extends Map<Float32Array, NonNullable<ReturnType<typeof bind>>> {
  readonly starts = new Map<Float32Array, LayerStart>();
  settle?: ReturnType<typeof layerPressure>;
}

export function motionRoom(body: Float32Array, layers: readonly Surface[]) {
  const rooms = new Rooms();
  if (layers.length < 2 || !layers.every(automatic)) return rooms;
  // Dense garments already use sampled skin and layer guards. Do not
  // build another full-resolution contact pass for them on the UI thread.
  if (layers.reduce((n, l) => n + l.verts.length / 12, 0) > 24000) return rooms;
  const rest = layers.map(({ verts, stack }) => {
    const v = verts.slice();
    if (stack)
      for (let i = 0; i < v.length; i += 12)
        for (let d = 0; d < 3; d++) v[i + d] += stack[i / 4 + d];
    return v;
  });
  const skin = nearby(body, 0.08, 32);
  for (let i = 0; i < layers.length - 1; i++) {
    const after = rest.slice(i + 1);
    const above = new Float32Array(after.reduce((n, v) => n + v.length, 0));
    let at = 0;
    for (const v of after) {
      above.set(v, at);
      at += v.length;
    }
    const room = bind(body, skin, layers[i], rest[i], above, i > 0);
    if (room) rooms.set(layers[i].verts, room);
  }
  if (rooms.size) {
    for (const { verts } of layers.slice(1))
      rooms.starts.set(verts, { render: rooms.get(verts)?.render });
    rooms.settle = layerPressure(layers, rooms, rooms.starts);
  }
  return rooms;
}
