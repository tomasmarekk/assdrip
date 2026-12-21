import * as T from "three";

// Cache by immutable reference mesh. Vertex splits in the renderer must not
// break a brush at a UV boundary, nor connect two coincident panels.
const cache = new WeakMap<T.BufferGeometry, Surface>();
const sculptCache = new WeakMap<T.BufferGeometry, Surface>();
class Surface {
  points = new Map<number, T.Vector3>();
  frozen = new Set<number>();
  splits = new Map<number, number[]>();
  normals = new Map<number, T.Vector3>();
  edges = new Map<number, Set<number>>();

  private readonly source: T.BufferGeometry;
  readonly ids: T.BufferAttribute | T.InterleavedBufferAttribute;
  private limits?: Map<number, number>;

  // Build once, only for Relax. Match Patch::relax using point IDs so a
  // split UV corner is still an interior point of the physical surface.
  relaxLimit(id: number) {
    if (!this.limits) {
      const ids = this.ids,
        index = this.source.getIndex()!,
        counts = new Map<number, number>(),
        limits = new Map<number, number>();
      const u = new T.Vector3(),
        v = new T.Vector3();
      let stride = 1;
      for (const point of this.points.keys())
        stride = Math.max(stride, point + 1);
      const record = (a: number, b: number, step: number) => {
        const key = Math.min(a, b) * stride + Math.max(a, b);
        counts.set(key, (counts.get(key) ?? 0) + 1);
        limits.set(a, Math.min(limits.get(a) ?? Infinity, step));
      };
      for (let i = 0; i < index.count; i += 3) {
        const a = ids.getX(index.getX(i)),
          b = ids.getX(index.getX(i + 1)),
          c = ids.getX(index.getX(i + 2));
        const p = this.points.get(a)!,
          q = this.points.get(b)!,
          r = this.points.get(c)!;
        u.subVectors(q, p);
        v.subVectors(r, p);
        const longest = Math.max(
          u.lengthSq(),
          v.lengthSq(),
          q.distanceToSquared(r),
        );
        const step =
          longest > 0 ? (0.2 * u.cross(v).length()) / Math.sqrt(longest) : 0;
        record(a, b, step);
        record(b, c, step);
        record(c, a, step);
      }
      for (const [edge, count] of counts)
        if (count !== 2) {
          limits.set(Math.floor(edge / stride), 0);
          limits.set(edge % stride, 0);
        }
      this.limits = limits;
    }
    return this.limits.get(id) ?? 0;
  }

  constructor(geometry: T.BufferGeometry, sculpt: boolean) {
    this.source = geometry;
    const ids = (this.ids = geometry.getAttribute(
      sculpt ? "sculptPoint" : "point",
    ));
    const pos = geometry.getAttribute("position");
    const frozen = geometry.getAttribute("frozen");
    const index = geometry.getIndex()!;
    for (let i = 0; i < ids.count; i++) {
      const id = ids.getX(i);
      if (frozen.getX(i)) this.frozen.add(id);
      const existing = this.splits.get(id);
      if (existing) {
        existing.push(i);
        continue;
      }
      this.splits.set(id, [i]);
      this.normals.set(id, new T.Vector3());
      this.points.set(id, new T.Vector3().fromBufferAttribute(pos, i));
      this.edges.set(id, new Set());
    }
    const normal = new T.Vector3(),
      edge = new T.Vector3();
    for (let i = 0; i < index.count; i += 3) {
      const a = ids.getX(index.getX(i));
      const b = ids.getX(index.getX(i + 1));
      const c = ids.getX(index.getX(i + 2));
      const p = this.points.get(a)!;
      normal
        .subVectors(this.points.get(b)!, p)
        .cross(edge.subVectors(this.points.get(c)!, p));
      this.normals.get(a)!.add(normal);
      this.normals.get(b)!.add(normal);
      this.normals.get(c)!.add(normal);
      this.edges.get(a)!.add(b).add(c);
      this.edges.get(b)!.add(a).add(c);
      this.edges.get(c)!.add(a).add(b);
    }
    for (const n of this.normals.values()) n.normalize();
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
    const mark = (id: number, t: number) => {
      if (this.frozen.has(id) !== (reach.tool === "thaw")) return;
      if (
        reach.tool === "relax" &&
        (!this.relaxLimit(id) || !this.normals.get(id)?.lengthSq())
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
          const p = this.points.get(id)!;
          if (below.has(id) || p.y > cap) continue;
          below.add(id);
          bounds.expandByPoint(p);
          const width = Math.max(
            bounds.max.x - bounds.min.x,
            bounds.max.z - bounds.min.z,
          );
          if (width > 0.16) return;
          for (const n of this.edges.get(id)!) ids.push(n);
        }
        const size = bounds.getSize(new T.Vector3());
        if (Math.max(size.x, size.z) > (center.y - bounds.min.y) * 0.85 + 0.012)
          return;
      } else {
        for (const [id, p] of this.points) if (p.y <= cap) below.add(id);
      }
      let length = 0;
      for (const id of below)
        length = Math.max(length, center.y - this.points.get(id)!.y);
      if (length < 0.012) return;
      const pinned = Math.min(0.004, length * 0.12);
      for (const id of below) {
        const d = center.y - this.points.get(id)!.y;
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
          for (const v of this.edges.get(id)!) {
            if (
              !below.has(v) &&
              this.points.get(v)!.y > cap &&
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
      for (const [id, point] of this.points) {
        const d2 = point.distanceToSquared(center);
        if (d2 < radius * radius) mark(id, Math.sqrt(d2) / radius);
      }
      return;
    }
    const distance = new Map<number, number>();
    const queue: number[] = [];
    function visit(id: number, d: number) {
      if (d >= (distance.get(id) ?? radius)) return;
      queue.push(id);
      distance.set(id, d);
    }
    for (const id of vertices)
      visit(id, reach.island ? 0 : this.points.get(id)!.distanceTo(center));
    for (let i = 0; i < queue.length; i++) {
      const id = queue[i],
        p = this.points.get(id)!;
      const d = distance.get(id)!;
      for (const next of this.edges.get(id)!)
        visit(
          next,
          reach.island ? 0 : d + p.distanceTo(this.points.get(next)!),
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
      new Float32Array(3 * surface.points.size),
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
  function show(delta: number[] = [0, 0, 0]) {
    let n = 0;
    for (const [id, weight] of values) {
      const p = surface.points.get(id)!;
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
      for (const i of surface.splits.get(id)!)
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
      const p = surface.points.get(id)!;
      if (tool === "move") offset.fromArray(delta);
      else if (tool === "smooth" || tool === "relax") {
        const edges = surface.edges.get(id)!;
        if (!edges.size) continue;
        offset.setScalar(0);
        for (const other of edges) offset.add(surface.points.get(other)!);
        offset.divideScalar(edges.size).sub(p);
        if (tool === "relax") {
          const normal = surface.normals.get(id)!;
          if (!normal.lengthSq()) continue;
          offset
            .addScaledVector(normal, -normal.dot(offset))
            .clampLength(0, surface.relaxLimit(id));
        }
        offset.multiplyScalar(strength);
      } else
        offset
          .copy(surface.normals.get(id)!)
          .multiplyScalar(amount * (tool === "inflate" ? 0.001 : -0.001));
      next.copy(p).addScaledVector(offset, w);
      for (const i of surface.splits.get(id)!)
        pos.setXYZ(i, next.x, next.y, next.z);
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
