import * as T from "three";

// A single edit session owns these buffers. Keep the original attributes,
// indices and weight table intact for cancel and for the saved mesh.
export function previewMesh(source: T.BufferGeometry) {
  const geo = source.clone();
  const pos = source.getAttribute("position");
  const attr = () =>
    new T.BufferAttribute(new Float32Array(pos.count * 3), 3).setUsage(
      T.DynamicDrawUsage,
    );
  geo.setAttribute("position", attr());
  geo.setAttribute("normal", attr());
  geo.setAttribute("fitDelta", attr());
  return geo;
}

export function updateFit(
  geo: T.BufferGeometry,
  points: Float32Array,
  inverse: T.Matrix4 | undefined,
  previous: number,
  original?: T.BufferGeometry,
) {
  const attr = geo.getAttribute("position"),
    normals = geo.getAttribute("normal"),
    shift = geo.getAttribute("fitDelta"),
    ids = geo.getAttribute("point");
  const pos = attr.array,
    delta = shift.array,
    normal = normals.array;
  const from = original?.getAttribute("position");
  const box = (geo.boundingBox ??= new T.Box3());
  box.makeEmpty();
  const v = new T.Vector3();
  let largest = 0;
  for (let i = 0, j = 0; i < ids.count; i++, j += 3) {
    const n = ids.getX(i) * 3;
    if (n < 0 || n + 2 >= points.length)
      throw Error("Fitting preview does not match the garment.");
    v.fromArray(points, n);
    if (inverse) v.applyMatrix4(inverse);
    box.expandByPoint(v);
    const x = (from ? from.getX(i) : pos[j] + previous * delta[j]) - v.x,
      y = (from ? from.getY(i) : pos[j + 1] + previous * delta[j + 1]) - v.y,
      z = (from ? from.getZ(i) : pos[j + 2] + previous * delta[j + 2]) - v.z;
    delta[j] = x;
    delta[j + 1] = y;
    delta[j + 2] = z;
    largest = Math.max(largest, x * x + y * y + z * z);
    pos[j] = v.x;
    pos[j + 1] = v.y;
    pos[j + 2] = v.z;
  }
  box.getBoundingSphere((geo.boundingSphere ??= new T.Sphere()));
  // Imports can be in a different unit, pose and orientation. For these,
  // show the last few centimetres of travel as a rigid translation. Never
  // interpolate between a raw scan at the origin and a dressed character.
  if (original?.boundingBox && largest > 0.08 ** 2) {
    const offset = original.boundingBox
      .getCenter(v)
      .sub(box.getCenter(new T.Vector3()))
      .clampLength(0, 0.028);
    for (let i = 0; i < delta.length; i += 3) offset.toArray(delta, i);
    largest = offset.lengthSq();
  }
  // Indexed, area-weighted normals like computeVertexNormals, directly in
  // the contiguous destination buffer. No additional bounds/position scans.
  normal.fill(0);
  const index = geo.index!.array;
  for (let i = 0; i < index.length; i += 3) {
    const a = 3 * index[i],
      b = 3 * index[i + 1],
      c = 3 * index[i + 2];
    const ux = pos[b] - pos[a],
      uy = pos[b + 1] - pos[a + 1],
      uz = pos[b + 2] - pos[a + 2],
      vx = pos[c] - pos[a],
      vy = pos[c + 1] - pos[a + 1],
      vz = pos[c + 2] - pos[a + 2];
    const x = uy * vz - uz * vy,
      y = uz * vx - ux * vz,
      z = ux * vy - uy * vx;
    normal[a] += x;
    normal[a + 1] += y;
    normal[a + 2] += z;
    normal[b] += x;
    normal[b + 1] += y;
    normal[b + 2] += z;
    normal[c] += x;
    normal[c + 1] += y;
    normal[c + 2] += z;
  }
  for (let i = 0; i < normal.length; i += 3)
    v.fromArray(normal, i).normalize().toArray(normal, i);
  attr.needsUpdate = normals.needsUpdate = shift.needsUpdate = true;
  return largest > 1e-12;
}
