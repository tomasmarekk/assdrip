import * as T from "three";

// Fit the lower edge around the scalp in bind space. Hats and the groom
// both use the same head matrix, so a walk needs no per-strand CPU update.
export function scalp(verts: Float32Array) {
  let top = -Infinity,
    low = Infinity;
  for (let i = 1; i < verts.length; i += 12) {
    top = Math.max(top, verts[i]);
    low = Math.min(low, verts[i]);
  }
  const scale = (top - low) / 1.75;
  let left = Infinity,
    right = -Infinity,
    back = Infinity,
    front = -Infinity;
  for (let i = 0; i < verts.length; i += 12) {
    if (verts[i + 1] < top - 0.087 * scale) continue;
    left = Math.min(left, verts[i]);
    right = Math.max(right, verts[i]);
    back = Math.min(back, verts[i + 2]);
    front = Math.max(front, verts[i + 2]);
  }
  return { x: (left + right) / 2, z: (front + back) / 2, top, scale };
}

// An attachment to the face alone (for example glasses) cannot cover
// the crown. Sample the inner brim instead of the full bounding box,
// which includes peaks, feathers, wide curled rims and hanging straps.
export function brimPlane(head: ReturnType<typeof scalp>, mesh: T.Mesh) {
  const pos = mesh.geometry.getAttribute("position");
  const spacing = mesh.geometry.getAttribute("stackOffset");
  const n = 32;
  const heights = new Float64Array(n).fill(Infinity);
  const x = new Float64Array(n),
    z = new Float64Array(n);
  const p = new T.Vector3(),
    v = new T.Vector3();
  const { scale, top } = head;
  let crown = 0;
  mesh.updateWorldMatrix(true, false);
  // Sample large scans evenly. The angular bins are much wider than
  // a render triangle, and placement handles must stay responsive.
  const stride = Math.max(1, Math.floor(pos.count / 24000));
  for (let i = 0; i < pos.count; i += stride) {
    p.fromBufferAttribute(pos, i);
    if (spacing) p.add(v.fromBufferAttribute(spacing, i));
    p.applyMatrix4(mesh.matrixWorld);
    const u = p.x - head.x,
      w = p.z - head.z;
    const r2 = u * u + w * w;
    if (r2 > (0.14 * scale) ** 2 || p.y < top - 0.155 * scale) continue;
    if (p.y >= top - 0.003 * scale && r2 < (0.095 * scale) ** 2) crown++;
    if (r2 < (0.048 * scale) ** 2 || p.y > top + 0.015 * scale) continue;
    const slot = (Math.floor((Math.atan2(w, u) * n) / (Math.PI * 2)) + n) % n;
    if (p.y >= heights[slot]) continue;
    heights[slot] = p.y;
    x[slot] = u;
    z[slot] = w;
  }
  if (!crown) return;
  // Opposing sectors cancel the tilt when finding the wearing height.
  const bands: number[] = [],
    xs: number[] = [],
    zs: number[] = [];
  for (let i = 0; i < n / 2; i++) {
    const j = i + n / 2;
    if (!Number.isFinite(heights[i] + heights[j])) continue;
    const dx = x[i] - x[j],
      dz = z[i] - z[j],
      dy = heights[i] - heights[j];
    if (Math.abs(dx) > 2 * Math.abs(dz)) xs.push(dy / dx);
    if (Math.abs(dz) > 2 * Math.abs(dx)) zs.push(dy / dz);
  }
  const median = (values: number[]) =>
    values.sort((a, b) => a - b)[values.length >> 1] ?? 0;
  const tilt = (values: number[]) =>
    T.MathUtils.clamp(median(values), -0.62, 0.62);
  const a = tilt(xs),
    b = tilt(zs);
  for (let i = 0; i < n; i++)
    if (Number.isFinite(heights[i]))
      bands.push(heights[i] - a * x[i] - b * z[i]);
  if (bands.length < 0.7 * n) return;
  bands.sort((a, b) => a - b);
  const y = bands[Math.floor(bands.length * 0.2)] - 0.004 * scale;
  if (y > top || y < top - 0.155 * scale) return;
  return new T.Vector4(-a, 1, -b, a * head.x + b * head.z - y);
}

export function followsHead(
  verts: Float32Array,
  table: Float32Array,
  head: number,
) {
  if (head < 0 || !verts.length) return false;
  for (let i = 0; i < verts.length; i += 12) {
    const k = 2 * verts[i + 8];
    if (verts[i + 9] !== 1 || table[k] !== head || table[k + 1] < 0.999)
      return false;
  }
  return true;
}

export class HatMask {
  private head?: ReturnType<typeof scalp>;
  private source?: Float32Array;
  private bands = new WeakMap<
    T.BufferGeometry,
    { version: number; stack: number; matrix: T.Matrix4; plane?: T.Vector4 }
  >();
  private rigid = new WeakMap<Float32Array, boolean>();
  plane(
    body: Float32Array,
    hat: {
      mesh: T.Mesh;
      verts: Float32Array;
      table: Float32Array;
      boneNames?: readonly string[];
    },
    draft: boolean,
  ) {
    if (this.source !== body) {
      this.source = body;
      this.head = scalp(body);
      this.bands = new WeakMap();
      this.rigid = new WeakMap();
    }
    const { mesh, verts, table, boneNames } = hat;
    if (!draft) {
      let rigid = this.rigid.get(verts);
      if (rigid === undefined) {
        rigid = followsHead(
          verts,
          table,
          boneNames?.findIndex((b) => b.toLowerCase() === "head") ?? -1,
        );
        this.rigid.set(verts, rigid);
      }
      if (!rigid) return;
    }
    mesh.updateWorldMatrix(true, false);
    const geo = mesh.geometry;
    const previous = this.bands.get(geo);
    const position = geo.getAttribute("position");
    const version =
      "data" in position ? position.data.version : position.version;
    const stack =
      (geo.getAttribute("stackOffset") as T.BufferAttribute | undefined)
        ?.version ?? 0;
    if (
      previous &&
      previous.version === version &&
      previous.stack === stack &&
      previous.matrix.equals(mesh.matrixWorld)
    )
      return previous.plane;
    const plane = brimPlane(this.head!, mesh);
    this.bands.set(geo, {
      version,
      stack,
      matrix: mesh.matrixWorld.clone(),
      plane,
    });
    return plane;
  }
}
