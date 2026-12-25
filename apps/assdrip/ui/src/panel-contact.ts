import { Triangle, Vector3 } from "three";
import type { FabricLayer } from "./movement.ts";

// A sparse panel can cover a particle even when every one of its corners
// is outside the vertex search radius. Bind to the actual face at rest.
// The signed side survives reversed winding and a fast jump past the face.
export function panelContacts(
  moving: FabricLayer,
  obstacle: FabricLayer,
  active: Uint8Array,
  reach: number,
) {
  const faces = obstacle.indices;
  if (!faces?.length) return;
  const key = (x: number, y: number, z: number) => x * 1048576 + y * 1024 + z;
  const cells = new Map<number, number[]>();
  const p = new Vector3(),
    tri = new Triangle(),
    normal = new Vector3(),
    lo = new Vector3(),
    hi = new Vector3();
  function read(layer: FabricLayer, i: number, v: Vector3) {
    v.fromArray(layer.verts, 12 * i);
    if (layer.stack) {
      v.x += layer.stack[i * 3];
      v.y += layer.stack[i * 3 + 1];
      v.z += layer.stack[i * 3 + 2];
    }
  }
  const seen = new Uint8Array(active.length);
  for (let i = 0; i < moving.verts.length / 12; i++) {
    const id = moving.verts[12 * i + 10];
    if (!active[id] || seen[id]) continue;
    seen[id] = 1;
    read(moving, i, p);
    p.divideScalar(reach).floor();
    const k = key(p.x, p.y, p.z);
    const list = cells.get(k);
    if (list) list.push(i);
    else cells.set(k, [i]);
  }
  if (!cells.size) return;
  const nearest = new Map<number, { face: number; depth: number }>();
  // Dense regions already have closely spaced vertex contacts. Limit
  // work on long slivers and fall back to those contacts on overload.
  let budget = 8_000_000;
  for (let f = 0; f < faces.length; f += 3) {
    const { a, b, c } = tri;
    read(obstacle, faces[f], a);
    read(obstacle, faces[f + 1], b);
    read(obstacle, faces[f + 2], c);
    if (
      Math.max(
        a.distanceToSquared(b),
        b.distanceToSquared(c),
        c.distanceToSquared(a),
      ) <
      0.012 ** 2
    )
      continue;
    lo.copy(a).min(b).min(c).divideScalar(reach).floor().subScalar(1);
    hi.copy(a).max(b).max(c).divideScalar(reach).floor().addScalar(1);
    tri.getNormal(normal);
    for (let x = lo.x; x <= hi.x; x++)
      for (let y = lo.y; y <= hi.y; y++)
        for (let z = lo.z; z <= hi.z; z++) {
          if (--budget < 0) return;
          const list = cells.get(key(x, y, z));
          if (!list) continue;
          for (const i of list) {
            if (--budget < 0) return;
            read(moving, i, p);
            const depth = normal.dot(p) - normal.dot(a);
            if (Math.abs(depth) < 1e-7 || Math.abs(depth) >= reach) continue;
            const match = nearest.get(i);
            if (match && Math.abs(depth) >= Math.abs(match.depth)) continue;
            // containsPoint uses the orthogonal projection.
            if (tri.containsPoint(p)) nearest.set(i, { face: f, depth });
          }
        }
  }
  return nearest;
}

// Project onto the intersection of the contact plane and the painted
// travel sphere. Scaling the entire displacement after projection would
// move the point through the plane again when sliding along a surface.
export function projectContact(
  offset: Float32Array,
  u: number,
  nx: number,
  ny: number,
  nz: number,
  minimum: number,
  limit: number,
) {
  const along = offset[u] * nx + offset[u + 1] * ny + offset[u + 2] * nz;
  if (along >= minimum) return;
  const normal = Math.min(minimum, limit);
  const x = offset[u] - nx * along,
    y = offset[u + 1] - ny * along,
    z = offset[u + 2] - nz * along;
  const slack = Math.max(0, limit * limit - normal * normal);
  const length = x * x + y * y + z * z;
  const scale = length > slack ? Math.sqrt(slack / length) : 1;
  offset[u] = nx * normal + x * scale;
  offset[u + 1] = ny * normal + y * scale;
  offset[u + 2] = nz * normal + z * scale;
}
