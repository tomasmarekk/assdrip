import {
  type FabricLayer,
  type bodyContacts,
  materialGrid,
  skinPoint,
} from "./movement.ts";
import { Vector3 } from "three";
import type { LayerStart } from "./layer-guard.ts";
import { closingPanels } from "./layer-closing.ts";

type Skin = Pick<ReturnType<typeof bodyContacts>, "support">;
type Room = { links: Int32Array; result: Float32Array; reserve: Float32Array };
export const patchSize = 10;

// Bound the difference in displacement across each edge in the *posed*
// mesh. A short pleat should not receive the full pressure of a sleeve.
function strainLimit(
  layer: FabricLayer,
  rep: Int32Array,
  mask: Uint8Array,
  raw: Float32Array,
  clearance: number,
) {
  const { indices, verts } = layer;
  const edges: number[] = [];
  const seen = new Set<number>();
  if (indices)
    for (let f = 0; f < indices.length; f++) {
      const a = verts[indices[f] * 12 + 10];
      const b = verts[indices[f % 3 === 2 ? f - 2 : f + 1] * 12 + 10];
      if (a === b || (!mask[a] && !mask[b])) continue;
      const id = Math.min(a, b) * mask.length + Math.max(a, b);
      if (seen.has(id)) continue;
      seen.add(id);
      edges.push(a * 3, b * 3);
    }
  // Solve the shortest spans last. Otherwise a neighbouring long edge
  // can immediately stretch apart the two sides of a tiny pleat.
  const length = new Float32Array(edges.length / 2);
  for (let i = 0; i < edges.length; i += 2) {
    const a = 12 * rep[edges[i] / 3],
      b = 12 * rep[edges[i + 1] / 3];
    length[i / 2] =
      (verts[a] - verts[b]) ** 2 +
      (verts[a + 1] - verts[b + 1]) ** 2 +
      (verts[a + 2] - verts[b + 2]) ** 2;
  }
  const order = Int32Array.from({ length: length.length }, (_, i) => i);
  order.sort((a, b) => length[b] - length[a]);
  const pairs = Int32Array.from(
    edges,
    (_, i) => edges[2 * order[i >> 1] + (i % 2)],
  );
  const narrow = order.findIndex((i) => length[i] < 0.012 ** 2);
  const limits = new Float32Array(order.length);
  const mid = new Float32Array(3);
  return (world: Float32Array, delta: Float32Array, body: Skin) => {
    // The posed lengths stay fixed throughout the projection. Reuse
    // them on every sweep, particularly around short triangulated hems.
    for (let j = 0; j < pairs.length; j += 2) {
      const u = 3 * rep[pairs[j] / 3],
        v = 3 * rep[pairs[j + 1] / 3];
      limits[j >> 1] =
        0.13 ** 2 *
        ((world[u] - world[v]) ** 2 +
          (world[u + 1] - world[v + 1]) ** 2 +
          (world[u + 2] - world[v + 2]) ** 2);
      if (!clearance) continue;

      // On a covering layer the skin and the lining have already moved
      // the endpoints independently. Share half the excess stretch or
      // compression beyond 4% of the skinned length before limiting shear.
      const a = pairs[j],
        b = pairs[j + 1];
      const rest =
        (raw[u] - raw[v]) ** 2 +
        (raw[u + 1] - raw[v + 1]) ** 2 +
        (raw[u + 2] - raw[v + 2]) ** 2;
      if (rest < 0.001 ** 2) continue;
      const x = world[u] - world[v] + delta[a] - delta[b],
        y = world[u + 1] - world[v + 1] + delta[a + 1] - delta[b + 1],
        z = world[u + 2] - world[v + 2] + delta[a + 2] - delta[b + 2];
      const sq = x * x + y * y + z * z;
      if (sq < 1e-12 || (sq < 1.04 ** 2 * rest && sq > 0.96 ** 2 * rest))
        continue;
      const ratio = sq > rest ? 1.04 : 0.96;
      const k =
        (1 - ratio * Math.sqrt(rest / sq)) *
        (mask[a / 3] && mask[b / 3] ? 0.25 : 0.5);
      if (mask[a / 3]) {
        delta[a] -= k * x;
        delta[a + 1] -= k * y;
        delta[a + 2] -= k * z;
      }
      if (mask[b / 3]) {
        delta[b] += k * x;
        delta[b + 1] += k * y;
        delta[b + 2] += k * z;
      }

      // A stretched edge can cut through a sleeve or collar even when
      // both endpoints cleared the skin. Recheck only long, moving edges.
      // The order is fixed at bind time, independent of previous frames.
      const long = limits[j >> 1] / (0.13 * 0.025) ** 2;
      if (long <= 1 || j >= 2 * 4096) continue;
      const travel =
        delta[a] ** 2 +
        delta[a + 1] ** 2 +
        delta[a + 2] ** 2 +
        delta[b] ** 2 +
        delta[b + 1] ** 2 +
        delta[b + 2] ** 2;
      if (travel <= 0.002 ** 2) continue;
      for (let d = 0; d < 3; d++)
        mid[d] =
          0.5 * (world[u + d] + delta[a + d] + world[v + d] + delta[b + d]);
      const px = mid[0],
        py = mid[1],
        pz = mid[2];
      body.support(mid, 0, clearance, true);
      const dx = mid[0] - px,
        dy = mid[1] - py,
        dz = mid[2] - pz;
      const lift = dx * dx + dy * dy + dz * dz;
      if (lift < 1e-10) continue;
      // Fade at the thresholds to avoid a visible step on entering contact.
      const weight = Math.min(
        1,
        Math.abs(k) * 65,
        (travel - 0.002 ** 2) / (0.005 ** 2 - 0.002 ** 2),
        (long - 1) * 3,
      );
      const gain = 0.8 * weight * Math.min(1, 0.007 / Math.sqrt(lift));
      if (mask[a / 3]) {
        delta[a] += gain * dx;
        delta[a + 1] += gain * dy;
        delta[a + 2] += gain * dz;
      }
      if (mask[b / 3]) {
        delta[b] += gain * dx;
        delta[b + 1] += gain * dy;
        delta[b + 2] += gain * dz;
      }
    }
    for (let pass = 0; pass < (narrow < 0 ? 6 : 12); pass++) {
      let changed = false;
      for (let j = pass < 6 ? 0 : narrow * 2; j < pairs.length; j += 2) {
        const a = pairs[j],
          b = pairs[j + 1];
        const dx = delta[a] - delta[b],
          dy = delta[a + 1] - delta[b + 1],
          dz = delta[a + 2] - delta[b + 2];
        const sq = dx * dx + dy * dy + dz * dz;
        const limit = limits[j >> 1];
        if (sq < 1e-12 || sq <= limit) continue;
        if (sq > limit * 1.0001) changed = true;
        const scale =
          (1 - Math.sqrt(limit / sq)) / (mask[a / 3] && mask[b / 3] ? 2 : 1);
        if (mask[a / 3]) {
          delta[a] -= scale * dx;
          delta[a + 1] -= scale * dy;
          delta[a + 2] -= scale * dz;
        }
        if (mask[b / 3]) {
          delta[b] += scale * dx;
          delta[b + 1] += scale * dy;
          delta[b + 2] += scale * dz;
        }
      }
      if (!changed) break;
    }
  };
}

// On thin slivers all three edge lengths can stay close to the original
// while the face turns inside out. Project only along the signed area
// gradient, keeping tangential motion and locked corners intact.
function faces(layer: FabricLayer, mask: Uint8Array, raw: Float32Array) {
  const { indices, verts } = layer;
  const a = new Vector3(),
    b = new Vector3(),
    c = new Vector3(),
    n = new Vector3(),
    m = new Vector3(),
    tmp = new Vector3();
  const u = new Vector3(),
    v = new Vector3(),
    w = new Vector3();
  return (world: Float32Array, delta: Float32Array) => {
    if (!indices) return false;
    let changed = false;
    for (let f = 0; f < indices.length; f += 3) {
      const i = indices[f] * 3,
        j = indices[f + 1] * 3,
        k = indices[f + 2] * 3;
      const x = verts[i * 4 + 10] * 3,
        y = verts[j * 4 + 10] * 3,
        z = verts[k * 4 + 10] * 3;
      a.fromArray(world, i);
      b.fromArray(world, j).sub(a);
      c.fromArray(world, k).sub(a);
      n.crossVectors(b, c);
      if (n.lengthSq() < 1e-20) continue;
      a.fromArray(delta, x);
      b.add(tmp.fromArray(delta, y)).sub(a);
      c.add(tmp.fromArray(delta, z)).sub(a);
      m.crossVectors(b, c);
      let area = n.dot(m);
      let target = 0.6;
      if (area > 0.25 * n.lengthSq()) {
        // A tight skin correction can already have tilted a sliver.
        // Check the original skinned normal as well, but do not force
        // a crease back through the protected skin to undo an old flip.
        u.fromArray(raw, i);
        v.fromArray(raw, j).sub(u);
        w.fromArray(raw, k).sub(u);
        u.crossVectors(v, w);
        const size = u.lengthSq();
        if (size < 1e-20) continue;
        area = u.dot(m);
        if (
          area > 0.05 * size ||
          u.dot(n) < 0.1 * Math.sqrt(size * n.lengthSq())
        )
          continue;
        n.copy(u);
        target = 0.13;
      }
      changed = true;
      v.crossVectors(c, n);
      w.crossVectors(n, b);
      u.addVectors(v, w).negate();
      if (!mask[x / 3]) u.set(0, 0, 0);
      if (!mask[y / 3]) v.set(0, 0, 0);
      if (!mask[z / 3]) w.set(0, 0, 0);
      const scale =
        (target * n.lengthSq() - area) /
        Math.max(1e-36, u.lengthSq() + v.lengthSq() + w.lengthSq());
      a.addScaledVector(u, scale).toArray(delta, x);
      tmp.fromArray(delta, y).addScaledVector(v, scale).toArray(delta, y);
      tmp.fromArray(delta, z).addScaledVector(w, scale).toArray(delta, z);
    }
    return changed;
  };
}

function panel(
  layer: FabricLayer,
  room: Room | undefined,
  world: Float32Array,
  above: Float32Array,
  raw: Float32Array,
  closing: Float32Array,
  coversMiddle: boolean,
  start?: LayerStart,
) {
  const { verts, table, stack } = layer;
  const { mask } = layer.movement!;
  const offset = room?.result ?? layer.movement!.result;
  const rep = new Int32Array(mask.length).fill(-1);
  const points: number[] = [];
  for (let i = 0; i < verts.length; i += 12) {
    const id = verts[i + 10];
    if (rep[id] >= 0) continue;
    rep[id] = i / 12;
    if (mask[id]) points.push(id * 3);
  }
  const ids = Int32Array.from(points);
  // A lining already within its own thickness of the skin across most
  // of the garment has no safe room for additional inward pressure.
  const tight =
    room &&
    ids.reduce(
      (n, p) => n + Number(room.reserve[rep[p / 3]] < layer.thickness * 0.001),
      0,
    ) *
      2 >
      ids.length;
  const limit = strainLimit(
    layer,
    rep,
    mask,
    raw,
    start ? (room ? 0.002 : 0.008) : 0,
  );
  const protect = faces(layer, mask, raw);
  const grid = room
    ? materialGrid(verts, rep, ids, ids, false, 0.03)
    : undefined;
  const delta = new Float32Array(3 * mask.length);
  const smooth = new Float32Array(delta.length);
  const point = new Float32Array(3);
  const original = start ? new Float32Array(world.length) : world;

  function sample(pose: Float32Array) {
    for (let i = 0; i < world.length; i += 3) {
      skinPoint(verts, table, pose, i / 3, raw, i, 0, stack);
      world[i] = raw[i] + offset[i];
      world[i + 1] = raw[i + 1] + offset[i + 1];
      world[i + 2] = raw[i + 2] + offset[i + 2];
    }
  }

  function capChanges(reference: Float32Array) {
    for (const p of ids) {
      const i = 3 * rep[p / 3];
      const dx = reference[i] + delta[p],
        dy = reference[i + 1] + delta[p + 1],
        dz = reference[i + 2] + delta[p + 2];
      const max = (0.105 * mask[p / 3]) / 255;
      const sq = dx * dx + dy * dy + dz * dz;
      if (sq > max * max) {
        const k = max / Math.sqrt(sq);
        delta[p] = dx * k - reference[i];
        delta[p + 1] = dy * k - reference[i + 1];
        delta[p + 2] = dz * k - reference[i + 2];
      }
    }
  }

  function solve(pose: Float32Array, body: Skin) {
    const reference = start?.before ?? offset;
    if (start) start.before = undefined;
    delta.fill(0);
    if (room && grid && !tight) {
      // Re-evaluate the gap over a local patch of the covering panels.
      // Fade as the layers slide apart. An unrelated hand reaching the
      // chest cannot pick up a new constraint across the whole garment.
      const { links } = room;
      for (const p of ids) {
        const i = rep[p / 3],
          first = i * patchSize;
        if (links[first] < 0) continue;
        const u = 3 * i,
          x = world[u],
          y = world[u + 1],
          z = world[u + 2];
        skinPoint(verts, table, pose, i, point, 0, 1, stack);
        const a = x - offset[u] - point[0],
          b = y - offset[u + 1] - point[1],
          c = z - offset[u + 2] - point[2];
        const scale = 1 / Math.max(0.01, Math.sqrt(a * a + b * b + c * c));
        const nx = a * scale,
          ny = b * scale,
          nz = c * scale;
        let push = 0;
        for (let l = first; l < first + patchSize; l++) {
          const v = links[l];
          if (v < 0) break;
          const dx = above[v] - x,
            dy = above[v + 1] - y,
            dz = above[v + 2] - z;
          const depth = nx * dx + ny * dy + nz * dz;
          if (depth > 0.012 || depth < -0.042) continue;
          const radial =
            (dx * dx + dy * dy + dz * dz - depth * depth) / 0.032 ** 2;
          if (radial >= 1) continue;
          const fade =
            Math.min(1, 2 * (1 - radial)) *
            Math.min(1, (depth + 0.042) / 0.012);
          push = Math.max(push, Math.min(0.016, 1.3 * (0.012 - depth)) * fade);
        }
        push = Math.min(push, room.reserve[i]);
        delta[p] = -nx * push;
        delta[p + 1] = -ny * push;
        delta[p + 2] = -nz * push;
      }
      grid.smooth(delta, smooth);
    }
    // Pressure and skin can oppose one another in the same pose. Check
    // the proposed location against the body before limiting strain.
    for (const p of ids) {
      const i = 3 * rep[p / 3];
      const length = smooth[p] ** 2 + smooth[p + 1] ** 2 + smooth[p + 2] ** 2;
      const reserve = room?.reserve[i / 3] ?? 0;
      const scale =
        length > reserve * reserve ? reserve / Math.sqrt(length) : 1;
      // The innermost lining has less space to give up than a middle
      // panel. Fade the new pressure as its fitted skin gap runs out.
      // A middle lining cannot yield as much as the only lining in a
      // two-piece stack. Let its shell take more of the closing motion.
      const share = room
        ? (start ? 1 : 0.5) * Math.min(1, reserve / 0.02)
        : coversMiddle
          ? 1.25
          : 1;
      for (let d = 0; d < 3; d++) {
        delta[p + d] = smooth[p + d] * scale + share * closing[i + d];
        point[d] = world[i + d] + delta[p + d];
      }
      const x = point[0],
        y = point[1],
        z = point[2];
      // The outside needs space for the lining as well as the skin.
      let clearance =
        !room && reference !== offset ? 0.016 : tight ? 0.005 : 0.006;
      if (room) {
        // Keep a small skin allowance where moving cloth is pressing in.
        const pressure =
          closing[i] ** 2 + closing[i + 1] ** 2 + closing[i + 2] ** 2;
        clearance += 0.00055 * Math.min(1, Math.sqrt(pressure / 0.005 ** 2));
      }
      body.support(point, 0, clearance, !!room || !!start);
      const a = point[0] - x,
        b = point[1] - y,
        c = point[2] - z;
      const t = Math.min(0.95, 0.01 / Math.sqrt(a * a + b * b + c * c));
      delta[p] += t * a;
      delta[p + 1] += t * b;
      delta[p + 2] += t * c;
    }
    // Include the guard's displacement in this same strain solve. Using
    // the already lifted shell as the reference would preserve creases
    // and inversions from an individual contact. Keep the world snapshot
    // for other layers intact, and consume only this pose's baseline.
    const shape = reference === offset ? world : original;
    if (reference !== offset) {
      for (const p of ids) {
        const i = 3 * rep[p / 3];
        for (let d = 0; d < 3; d++)
          delta[p + d] += offset[i + d] - reference[i + d];
      }
      for (let i = 0; i < world.length; i++)
        shape[i] = world[i] - (offset[i] - reference[i]);
    }
    capChanges(reference);
    limit(shape, delta, body);
    for (let pass = 0; pass < 8; pass++) {
      capChanges(reference);
      if (!protect(shape, delta)) break;
    }
    for (let i = 0; i < offset.length; i += 3) {
      const id = verts[4 * i + 10];
      if (!mask[id]) continue;
      const p = 3 * id;
      const x = reference[i] + delta[p],
        y = reference[i + 1] + delta[p + 1],
        z = reference[i + 2] + delta[p + 2];
      const max = (0.105 * mask[id]) / 255;
      const sq = x * x + y * y + z * z;
      const t = sq > max * max ? max / Math.sqrt(sq) : 1;
      offset[i] = x * t;
      offset[i + 1] = y * t;
      offset[i + 2] = z * t;
    }
  }
  return { sample, solve };
}

// All offsets refer to the current frame. The first pass takes an
// immutable snapshot, so solving a lining cannot depend on the update
// order of its shell or on the previous frame before a seek.
export function layerPressure(
  layers: readonly FabricLayer[],
  rooms: ReadonlyMap<Float32Array, Room>,
  starts?: ReadonlyMap<Float32Array, LayerStart>,
) {
  const world = new Float32Array(
    layers.reduce((n, l) => n + l.verts.length / 4, 0),
  );
  const raw = new Float32Array(world.length);
  const closing = closingPanels(layers, world, raw);
  let start = 0;
  const panels = layers.map((layer, index) => {
    const end = start + layer.verts.length / 4;
    const cloth = panel(
      layer,
      rooms.get(layer.verts),
      world.subarray(start, end),
      world.subarray(end),
      raw.subarray(start, end),
      closing.motion.subarray(start, end),
      index > 1 && rooms.has(layers[index - 1].verts),
      starts?.get(layer.verts),
    );
    start = end;
    return cloth;
  });
  return (pose: Float32Array, body: Skin) => {
    for (const cloth of panels) cloth.sample(pose);
    closing.step(pose);
    for (const cloth of panels) cloth.solve(pose, body);
  };
}
