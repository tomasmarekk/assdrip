import * as T from "three";
import type { surfaceFor } from "./footprint";
type Surface = ReturnType<typeof surfaceFor>;

// A buckle, loop or short facing can obscure the actual strap. Work with
// connected components of the original mesh, never screen-space proximity.
// Only Strap uses this lookup. All other brushes keep the visible triangle.
type Island = { bounds: T.Box3; faces: number[] };
const cache = new WeakMap<T.BufferGeometry, ReturnType<typeof indexCords>>();

function indexCords(geometry: T.BufferGeometry, surface: Surface) {
  const point = new T.Vector3();
  const owners = new Map<number, Island>();
  const cords = new Set<Island>();
  const size = new T.Vector3();
  for (const id of surface.points) {
    if (owners.has(id)) continue;
    const island: Island = { bounds: new T.Box3(), faces: [] };
    const todo = [id];
    owners.set(id, island);
    while (todo.length) {
      const current = todo.pop()!;
      island.bounds.expandByPoint(surface.point(current, point));
      for (const n of surface.neighbors(current)) {
        if (owners.has(n)) continue;
        owners.set(n, island);
        todo.push(n);
      }
    }
    island.bounds.getSize(size);
    const width = Math.max(size.x, size.z);
    if (size.y >= 0.075 && width <= Math.min(0.16, size.y * 0.65))
      cords.add(island);
  }
  const index = geometry.getIndex()!;
  const ids = geometry.getAttribute("point");
  for (let i = 0; i < index.count; i += 3) {
    const owner = owners.get(ids.getX(index.getX(i)))!;
    if (cords.has(owner)) owner.faces.push(i);
  }
  return { owners, cords };
}

export function strapUnderTrim(
  geometry: T.BufferGeometry,
  surface: Surface,
  first: number,
  point: T.Vector3,
) {
  const { frozen } = surface;
  if (frozen.has(first)) return;
  let stored = cache.get(geometry);
  if (!stored) {
    stored = indexCords(geometry, surface);
    cache.set(geometry, stored);
  }
  const trim = stored.owners.get(first);
  if (!trim || stored.cords.has(trim)) return;
  const size = trim.bounds.getSize(new T.Vector3());
  if (Math.max(size.x, size.y, size.z) > 0.08) return;

  // Return an actual face and its matching barycentric hit for both the
  // overlay and the native edit. Leave hardware pinned and never merge
  // neighboring straps. A tie within 1 mm needs a more precise click.
  const index = geometry.getIndex()!;
  const pos = geometry.getAttribute("position");
  const ids = geometry.getAttribute("point");
  const tri = new T.Triangle();
  const near = new T.Vector3();
  let best: { face: number; point: T.Vector3; distance: number } | undefined;
  let next = Infinity;
  for (const { bounds, faces } of stored.cords) {
    if (
      bounds.distanceToPoint(point) > 0.016 ||
      bounds.max.y - point.y >
        Math.min(0.08, (bounds.max.y - bounds.min.y) * 0.3)
    )
      continue;
    let distance = 0.016;
    let face = -1;
    const projected = new T.Vector3();
    for (const i of faces) {
      tri.a.fromBufferAttribute(pos, index.getX(i));
      tri.b.fromBufferAttribute(pos, index.getX(i + 1));
      tri.c.fromBufferAttribute(pos, index.getX(i + 2));
      if (tri.getArea() < 1e-12) continue;
      tri.closestPointToPoint(point, near);
      const d = near.distanceTo(point);
      if (d < distance) {
        face = i;
        projected.copy(near);
        distance = d;
      }
    }
    if (face < 0) continue;
    if (!best || distance < best.distance) {
      next = best?.distance ?? Infinity;
      best = { face, point: projected, distance };
    } else next = Math.min(next, distance);
  }
  if (!best || next - best.distance < 0.001) return;
  const [a, b, c] = [best.face, best.face + 1, best.face + 2].map((i) =>
    index.getX(i),
  );
  if ([a, b, c].some((i) => frozen.has(ids.getX(i)))) return;
  return { a, b, c, point: best.point };
}

// For a pair of hanging straps, compare whole islands before projecting a
// second pick. This avoids jumping to a nearby torso, lining or buckle.
// Use the same fraction along each drop so uneven attachments stay pinned.
export function oppositeStrap(
  geometry: T.BufferGeometry,
  surface: Surface,
  first: number,
  point: T.Vector3,
) {
  let stored = cache.get(geometry);
  if (!stored) {
    stored = indexCords(geometry, surface);
    cache.set(geometry, stored);
  }
  const picked = stored.owners.get(first);
  if (!picked || !stored.cords.has(picked) || surface.frozen.has(first)) return;
  const { min, max } = picked.bounds;
  if (min.x * max.x <= 0) return;
  const drop = max.y - min.y;
  const fraction = (max.y - point.y) / drop;
  const index = geometry.getIndex()!;
  const ids = geometry.getAttribute("point");
  const pos = geometry.getAttribute("position");
  const tri = new T.Triangle();
  const near = new T.Vector3();
  let best:
    | { a: number; b: number; c: number; point: T.Vector3; score: number }
    | undefined;
  let second = Infinity;
  for (const other of stored.cords) {
    const { min: lo, max: hi } = other.bounds;
    if (lo.x * hi.x <= 0 || lo.x * min.x >= 0) continue;
    const length = hi.y - lo.y;
    if (
      Math.min(length, drop) < Math.max(length, drop) * 0.78 ||
      Math.abs(max.y - hi.y) > 0.035 ||
      Math.abs(min.y - lo.y) > 0.05 ||
      Math.abs((min.x + max.x + lo.x + hi.x) / 2) > 0.045 ||
      Math.abs((min.z + max.z - lo.z - hi.z) / 2) > 0.035
    )
      continue;
    const target = new T.Vector3(-point.x, hi.y - length * fraction, point.z);
    let distance = 0.036;
    let match;
    for (const i of other.faces) {
      const a = index.getX(i),
        b = index.getX(i + 1),
        c = index.getX(i + 2);
      tri.a.fromBufferAttribute(pos, a);
      tri.b.fromBufferAttribute(pos, b);
      tri.c.fromBufferAttribute(pos, c);
      if (tri.getArea() < 1e-12) continue;
      tri.closestPointToPoint(target, near);
      const d = near.distanceTo(target);
      if (d >= distance) continue;
      distance = d;
      match = {
        a,
        b,
        c,
        point: near.clone(),
        score: d + Math.abs(length - drop) * 0.25,
      };
    }
    if (!match) continue;
    if (!best || match.score < best.score) {
      second = best?.score ?? Infinity;
      best = match;
    } else second = Math.min(second, match.score);
  }
  if (!best || second - best.score < 0.004) return;
  if ([best.a, best.b, best.c].some((i) => surface.frozen.has(ids.getX(i))))
    return;
  return best;
}
