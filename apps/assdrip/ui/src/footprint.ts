import * as T from "three";

// Cache by immutable reference mesh. Vertex splits in the renderer must not
// break a brush at a UV boundary, nor connect two coincident panels.
const cache = new WeakMap<T.BufferGeometry, Surface>();
const sculptCache = new WeakMap<T.BufferGeometry, Surface>();
// Group render corners and face corners independently by physical point.
// The input IDs are indices into the original mesh, with gaps at seams.
// Offsets avoid allocating a JS object and a Set for every point on entry.
function groupByPoint(ids: Uint32Array, count: number) {
  const starts = new Uint32Array(count + 1);
  for (const id of ids) starts[id + 1]++;
  for (let i = 1; i <= count; i++) starts[i] += starts[i - 1];
  const next = starts.slice();
  const data = new Uint32Array(ids.length);
  for (let i = 0; i < ids.length; i++) data[next[ids[i]]++] = i;
  return { starts, data };
}

class Surface {
  readonly points: Uint32Array;
  readonly frozen = new Set<number>();
  readonly ids: T.BufferAttribute | T.InterleavedBufferAttribute;
  private readonly copies: ReturnType<typeof groupByPoint>;
  private readonly incident: ReturnType<typeof groupByPoint>;
  private readonly faces: Uint32Array;
  private readonly positions: T.BufferAttribute | T.InterleavedBufferAttribute;
  private readonly adjacent = new Map<number, number[]>();
  private readonly normals = new Map<number, T.Vector3>();
  private readonly limits = new Map<number, number>();

  constructor(geometry: T.BufferGeometry, sculpt: boolean) {
    const ids = (this.ids = geometry.getAttribute(
      sculpt ? "sculptPoint" : "point",
    ));
    this.positions = geometry.getAttribute("position");
    const frozen = geometry.getAttribute("frozen");
    const index = geometry.getIndex()!;
    const corners = new Uint32Array(ids.count);
    let count = 0;
    for (let i = 0; i < ids.count; i++) {
      const id = (corners[i] = ids.getX(i));
      if (frozen.getX(i)) this.frozen.add(id);
      count = Math.max(count, id + 1);
    }
    const copies = (this.copies = groupByPoint(corners, count));
    const points = new Uint32Array(ids.count);
    let n = 0;
    for (let i = 0; i < ids.count; i++) {
      const id = corners[i];
      if (copies.data[copies.starts[id]] === i) points[n++] = id;
    }
    this.points = points.subarray(0, n);
    const faces = (this.faces = new Uint32Array(index.count));
    for (let i = 0; i < index.count; i++) faces[i] = corners[index.getX(i)];
    this.incident = groupByPoint(faces, count);
  }

  point(id: number, into = new T.Vector3()) {
    return into.fromBufferAttribute(
      this.positions,
      this.copies.data[this.copies.starts[id]],
    );
  }
  splits(id: number) {
    const { starts, data } = this.copies;
    return data.subarray(starts[id], starts[id + 1]);
  }

  // Only materialise neighborhoods touched by the current tool. Keep the
  // same face order as Rust, including both sides of a stitched UV seam.
  neighbors(id: number) {
    let list = this.adjacent.get(id);
    if (!list) {
      const { starts, data } = this.incident;
      const unique = new Set<number>();
      for (let i = starts[id]; i < starts[id + 1]; i++) {
        const k = data[i],
          first = k - (k % 3);
        unique.add(this.faces[first + ((k + 1) % 3)]);
        unique.add(this.faces[first + ((k + 2) % 3)]);
      }
      list = [...unique];
      this.adjacent.set(id, list);
    }
    return list;
  }

  // Compute area-weighted normals and the shortest altitude only where a
  // sculpt tool needs them. A boundary or non-manifold edge blocks Relax.
  normal(id: number) {
    const cached = this.normals.get(id);
    if (cached) return cached;
    const { starts, data } = this.incident;
    const p = this.point(id),
      u = new T.Vector3(),
      v = new T.Vector3();
    const normal = new T.Vector3(),
      counts = new Map<number, number>();
    let limit = Infinity;
    for (let i = starts[id]; i < starts[id + 1]; i++) {
      const k = data[i],
        first = k - (k % 3);
      const a = this.faces[first + ((k + 1) % 3)],
        b = this.faces[first + ((k + 2) % 3)];
      counts.set(a, (counts.get(a) ?? 0) + 1);
      counts.set(b, (counts.get(b) ?? 0) + 1);
      this.point(a, u).sub(p);
      this.point(b, v).sub(p);
      const longest = Math.max(
        u.lengthSq(),
        v.lengthSq(),
        u.distanceToSquared(v),
      );
      normal.add(u.cross(v));
      limit = Math.min(
        limit,
        longest > 0 ? (0.2 * u.length()) / Math.sqrt(longest) : 0,
      );
    }
    for (const n of counts.values()) if (n !== 2) limit = 0;
    this.limits.set(id, Number.isFinite(limit) ? limit : 0);
    this.normals.set(id, normal.normalize());
    return normal;
  }
  relaxLimit(id: number) {
    if (!this.limits.has(id)) this.normal(id);
    return this.limits.get(id)!;
  }

  // Bounded shortest paths on triangle edges, as in Patch::footprint.
  // With positive edge lengths only improved distances need another visit.
  stamp(
    vertices: number[],
    center: T.Vector3,
    reach: { through: boolean; island: boolean; radius: number; tool: string },
    values: Map<number, number>,
    movement?: Uint8Array,
  ) {
    const radius = reach.radius * 0.001;
    const scratch = new T.Vector3();
    const mark = (id: number, t: number) => {
      if (this.frozen.has(id) !== (reach.tool === "thaw")) return;
      if (
        reach.tool === "relax" &&
        (!this.relaxLimit(id) || !this.normal(id).lengthSq())
      )
        return;
      const w = (1 - t) ** 2 * (1 + 2 * t);
      if (w > (values.get(id) ?? 0)) values.set(id, w);
    };
    if (anchorTool(reach.tool)) {
      const cord = ["cord", "fixCord", "pair", "fixPair"].includes(reach.tool);
      const cap = center.y + 0.001;
      const below = new Set<number>();
      if (cord) {
        const ids = vertices.slice();
        const bounds = new T.Box3();
        while (ids.length) {
          const id = ids.pop()!;
          const p = this.point(id);
          if (below.has(id) || p.y > cap) continue;
          below.add(id);
          bounds.expandByPoint(p);
          const width = Math.max(
            bounds.max.x - bounds.min.x,
            bounds.max.z - bounds.min.z,
          );
          if (width > 0.16) return;
          for (const n of this.neighbors(id)) ids.push(n);
        }
        const size = bounds.getSize(new T.Vector3());
        if (Math.max(size.x, size.z) > (center.y - bounds.min.y) * 0.85 + 0.012)
          return;
      } else {
        const q = new T.Vector3();
        for (const id of this.points)
          if (this.point(id, q).y <= cap) below.add(id);
      }
      let length = 0;
      for (const id of below)
        length = Math.max(length, center.y - this.point(id, scratch).y);
      if (length < 0.012) return;
      const pinned = Math.min(0.004, length * 0.12);
      for (const id of below) {
        const d = center.y - this.point(id, scratch).y;
        const f = T.MathUtils.clamp(
          (d - pinned) / ((length - pinned) * (cord ? 0.72 : 1)),
          0,
          1,
        );
        mark(id, 1 - f);
        if (!f && movement?.[id] && !this.frozen.has(id)) values.set(id, 0);
      }
      if (movement && !reach.tool.startsWith("fix")) {
        // Match repin_above. Set iteration visits new points added uphill.
        for (const id of below) {
          if (!movement[id] || this.frozen.has(id)) continue;
          for (const v of this.neighbors(id)) {
            if (
              !below.has(v) &&
              this.point(v, scratch).y > cap &&
              movement[v] > 0 &&
              movement[v] <= movement[id] &&
              !this.frozen.has(v)
            ) {
              below.add(v);
              values.set(v, 0);
            }
          }
        }
      }
      return;
    }
    if (reach.through) {
      const q = new T.Vector3();
      for (const id of this.points) {
        const d2 = this.point(id, q).distanceToSquared(center);
        if (d2 < radius * radius) mark(id, Math.sqrt(d2) / radius);
      }
      return;
    }
    const distance = new Map<number, number>();
    const from = new T.Vector3();
    const queue: number[] = [];
    function visit(id: number, d: number) {
      if (d >= (distance.get(id) ?? radius)) return;
      queue.push(id);
      distance.set(id, d);
    }
    for (const id of vertices)
      visit(id, reach.island ? 0 : this.point(id).distanceTo(center));
    for (let i = 0; i < queue.length; i++) {
      const id = queue[i],
        p = this.point(id, from);
      const d = distance.get(id)!;
      for (const next of this.neighbors(id))
        visit(
          next,
          reach.island ? 0 : d + p.distanceTo(this.point(next, scratch)),
        );
    }
    for (const [id, d] of distance) mark(id, d / radius);
  }
}

export function surfaceFor(geometry: T.BufferGeometry, sculpt = false) {
  const stitched = sculpt && geometry.hasAttribute("sculptPoint");
  const map = stitched ? sculptCache : cache;
  let surface = map.get(geometry);
  if (!surface) {
    surface = new Surface(geometry, stitched);
    map.set(geometry, surface);
  }
  return surface;
}

const reverse: Record<string, string> = {
  inflate: "deflate",
  deflate: "inflate",
  freeze: "thaw",
  thaw: "freeze",
  add: "subtract",
  subtract: "add",
  cord: "fixCord",
  pair: "fixPair",
  hem: "fixHem",
  pin: "loosen",
  loosen: "pin",
};

export function anchorTool(tool: string) {
  return ["cord", "pair", "hem", "fixCord", "fixPair", "fixHem"].includes(tool);
}

export function brushTool(tool: string, shift: boolean) {
  return shift ? (reverse[tool] ?? tool) : tool;
}

// This overlay is disposable preview data. Rust checks the original hit
// triangles and recomputes the stroke on the accepted revision at release.
export function footprintOverlay(
  mesh: T.Mesh,
  draw: () => void,
  movement?: Uint8Array,
  sculpt = false,
) {
  const surface = surfaceFor(mesh.geometry, sculpt);
  const values = new Map<number, number>();
  const geometry = new T.BufferGeometry();
  const attr = (name: string) => {
    const a = new T.BufferAttribute(
      new Float32Array(3 * surface.points.length),
      3,
    );
    geometry.setAttribute(name, a.setUsage(T.DynamicDrawUsage));
    return a;
  };
  const pos = attr("position"),
    color = attr("color");
  const material = new T.PointsMaterial({
    vertexColors: true,
    size: 4,
    sizeAttenuation: false,
    depthWrite: false,
    transparent: true,
    toneMapped: false,
  });
  const dots = new T.Points(geometry, material);
  dots.frustumCulled = false;
  dots.visible = false;
  mesh.add(dots);
  const tint = new T.Color();
  const cursor = new T.Vector3();
  function show(delta: number[] = [0, 0, 0]) {
    let n = 0;
    for (const [id, weight] of values) {
      const p = surface.point(id, cursor);
      pos.setXYZ(
        n,
        p.x + weight * delta[0],
        p.y + weight * delta[1],
        p.z + weight * delta[2],
      );
      tint.setHSL(0.14 + 0.31 * (1 - weight), 1, 0.45 + weight * 0.27);
      color.setXYZ(n++, tint.r, tint.g, tint.b);
    }
    for (const a of [pos, color]) {
      a.clearUpdateRanges();
      if (n) {
        a.addUpdateRange(0, 3 * n);
        a.needsUpdate = true;
      }
    }
    geometry.setDrawRange(0, n);
    dots.visible = n > 0;
    draw();
    return n;
  }
  // Anchored selections can cover an entire skirt. Show a continuous
  // preview on the temporary heat map instead of drawing thousands of dots.
  const colors = mesh.geometry.getAttribute("color");
  let saved: Float32Array | undefined;
  function previewRegion(pin: boolean) {
    if (!colors) return show();
    if (!saved) saved = Float32Array.from(colors.array);
    colors.array.set(saved);
    for (const [id, w] of values) {
      if (pin || w === 0) tint.set("#77b2ff");
      else tint.setHSL(0.46 - 0.29 * w, 0.91, 0.35 + 0.13 * w);
      for (const i of surface.splits(id))
        colors.setXYZ(i, tint.r, tint.g, tint.b);
    }
    colors.needsUpdate = true;
    draw();
    return values.size;
  }
  function restoreRegion() {
    if (!saved) return;
    colors.array.set(saved);
    colors.needsUpdate = true;
    saved = undefined;
    draw();
  }
  function hide() {
    restoreRegion();
    values.clear();
    if (dots.visible) draw();
    dots.visible = false;
  }
  return {
    stamp(
      vertices: number[],
      point: T.Vector3,
      reach: Parameters<Surface["stamp"]>[2],
      accumulate: boolean,
      mate?: { vertices: number[]; point: T.Vector3 },
    ) {
      if (!accumulate) values.clear();
      surface.stamp(vertices, point, reach, values, movement);
      if (reach.tool === "pair" || reach.tool === "fixPair") {
        const n = values.size;
        if (mate && n)
          surface.stamp(mate.vertices, mate.point, reach, values, movement);
        if (values.size === n) {
          hide();
          return 0;
        }
      }
      if (reach.tool === "rigid") return previewRegion(false);
      if (anchorTool(reach.tool))
        return previewRegion(reach.tool.startsWith("fix"));
      restoreRegion();
      return show();
    },
    show,
    values,
    hide,
    dispose() {
      restoreRegion();
      dots.removeFromParent();
      geometry.dispose();
      material.dispose();
    },
  };
}

// Preview on a disposable copy. The hit grid, dab barycentrics, topology,
// and all successive falloffs still refer to the unmodified reference.
export function liveSculpt(
  mesh: T.Mesh,
  values: Map<number, number>,
  draw: () => void,
) {
  const original = mesh.geometry,
    surface = surfaceFor(original, true);
  let preview: T.BufferGeometry | undefined;
  const base = new T.Vector3(),
    neighbor = new T.Vector3();
  const next = new T.Vector3(),
    offset = new T.Vector3();
  function update(
    tool: string,
    amount: number,
    strength: number,
    delta: number[],
  ) {
    if (
      !["move", "inflate", "deflate", "smooth", "relax"].includes(tool) ||
      !values.size
    )
      return;
    if (!preview) mesh.geometry = preview = original.clone();
    const pos = preview.getAttribute("position");
    for (const [id, w] of values) {
      const p = surface.point(id, base);
      if (tool === "move") offset.fromArray(delta);
      else if (tool === "smooth" || tool === "relax") {
        const edges = surface.neighbors(id);
        if (!edges.length) continue;
        offset.setScalar(0);
        for (const other of edges) offset.add(surface.point(other, neighbor));
        offset.divideScalar(edges.length).sub(p);
        if (tool === "relax") {
          const normal = surface.normal(id);
          if (!normal.lengthSq()) continue;
          offset
            .addScaledVector(normal, -normal.dot(offset))
            .clampLength(0, surface.relaxLimit(id));
        }
        offset.multiplyScalar(strength);
      } else
        offset
          .copy(surface.normal(id))
          .multiplyScalar(amount * (tool === "inflate" ? 0.001 : -0.001));
      next.copy(p).addScaledVector(offset, w);
      for (const i of surface.splits(id)) pos.setXYZ(i, next.x, next.y, next.z);
    }
    pos.needsUpdate = true;
    draw();
  }
  function restore() {
    if (!preview) return;
    if (mesh.geometry === preview) mesh.geometry = original;
    preview.dispose();
    preview = undefined;
    draw();
  }
  return { update, restore };
}
