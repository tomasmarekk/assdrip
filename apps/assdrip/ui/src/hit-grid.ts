import * as T from "three";

// Reference pose meshes are already in world space. Bucket each triangle by
// its centroid, but bound the whole triangle so long faces remain hittable.
type Cell = { bounds: T.Box3; faces: number[]; slot: number };
const cache = new WeakMap<T.BufferGeometry, Cell[]>();
function cells(geo: T.BufferGeometry) {
  const previous = cache.get(geo);
  if (previous) return previous;
  const pos = geo.getAttribute("position"),
    index = geo.getIndex()!;
  if (!geo.boundingBox) geo.computeBoundingBox();
  const bounds = geo.boundingBox!,
    size = bounds.getSize(new T.Vector3()).clampScalar(0.00001, Infinity);
  const a = new T.Vector3(),
    b = new T.Vector3(),
    c = new T.Vector3(),
    p = new T.Vector3();
  const buckets = new Map<number, Cell>();
  const n = Math.max(2, Math.min(24, Math.ceil(Math.cbrt(index.count / 35))));
  for (const { start, count, materialIndex: slot = 0 } of geo.groups.length
    ? geo.groups
    : [{ start: 0, count: index.count, materialIndex: 0 }]) {
    for (let i = start; i < start + count; i += 3) {
      a.fromBufferAttribute(pos, index.getX(i));
      b.fromBufferAttribute(pos, index.getX(i + 1));
      c.fromBufferAttribute(pos, index.getX(i + 2));
      p.copy(a)
        .add(b)
        .add(c)
        .multiplyScalar(1 / 3)
        .sub(bounds.min)
        .divide(size)
        .multiplyScalar(n - 1)
        .floor();
      const key = p.x + n * (p.y + n * (p.z + n * slot));
      let cell = buckets.get(key);
      if (!cell) {
        cell = { bounds: new T.Box3(), faces: [], slot };
        buckets.set(key, cell);
      }
      cell.faces.push(i);
      cell.bounds.expandByPoint(a).expandByPoint(b).expandByPoint(c);
    }
  }
  const list = Array.from(buckets.values());
  cache.set(geo, list);
  return list;
}
export function closestHit(
  ray: T.Ray,
  targets: { object: T.Mesh; geo: T.BufferGeometry }[],
) {
  let distance = Infinity,
    hit:
      | {
          object: T.Mesh;
          point: T.Vector3;
          face: { a: number; b: number; c: number };
        }
      | undefined;
  const va = new T.Vector3(),
    vb = new T.Vector3(),
    vc = new T.Vector3(),
    p = new T.Vector3();
  for (const { object, geo } of targets) {
    if (!object.visible) continue;
    const pos = geo.getAttribute("position"),
      idx = geo.getIndex()!;
    for (const cell of cells(geo)) {
      const m = Array.isArray(object.material)
        ? object.material[cell.slot]
        : object.material;
      if (!m?.visible || !ray.intersectsBox(cell.bounds)) continue;
      for (const i of cell.faces) {
        const a = idx.getX(i),
          b = idx.getX(i + 1),
          c = idx.getX(i + 2);
        va.fromBufferAttribute(pos, a);
        vb.fromBufferAttribute(pos, b);
        vc.fromBufferAttribute(pos, c);
        if (!ray.intersectTriangle(va, vb, vc, false, p)) continue;
        const d = p.distanceToSquared(ray.origin);
        if (d >= distance) continue;
        distance = d;
        hit = { object, point: p.clone(), face: { a, b, c } };
      }
    }
  }
  return hit;
}
