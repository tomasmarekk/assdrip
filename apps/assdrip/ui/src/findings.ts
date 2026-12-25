import * as T from "three";
import type { Report } from "./api";
import type { Layer } from "./geometry";

// Only the Tailor action returns this check. Weight transfer can succeed
// even when the garment still cuts through the body in the reference pose.
export function referenceStatus(check: unknown) {
  const result = check as {
    crossings?: number;
    moreOverlaps?: boolean | null;
  } | null;
  const n = result?.crossings;
  if (n === undefined || !Number.isSafeInteger(n) || n < 0)
    return {
      tone: "neutral",
      label: "Weights applied",
      next: "Check fit and motion",
    } as const;
  if (n > 0)
    return {
      tone: "warning",
      label: `${n.toLocaleString("en")} body ${n === 1 ? "crossing" : "crossings"}`,
      next: "Adjust the fit",
    } as const;
  if (result?.moreOverlaps !== false)
    return {
      tone: "warning",
      label: result?.moreOverlaps ? "More overlaps" : "Partial check",
      next: "Inspect folds",
    } as const;
  return {
    tone: "success",
    label: "Weights applied",
    next: "Scan motion next",
  } as const;
}

type Sample = Report["frames"][number];
export type Issue = "contact" | "stretch" | "fold";
export function mostCrossings(report: Report) {
  return report.frames.reduce(
    (best, frame, i, all) => (frame.crossings > all[best].crossings ? i : best),
    0,
  );
}

export type Metric = "depth" | "crossings" | "stretch" | "self";
export const metrics: Record<
  Metric,
  { issue: Issue; label: string; format: (value: number) => string }
> = {
  depth: {
    issue: "contact",
    label: "Depth",
    format: (n) => Number(n.toFixed(2)) + " mm",
  },
  crossings: { issue: "contact", label: "Triangle pairs", format: String },
  stretch: {
    issue: "stretch",
    label: "Edge stretch",
    format: (n) => Math.round((n - 1) * 100) + "%",
  },
  self: { issue: "fold", label: "Self crossings", format: String },
};

// A point may be completely inside the body without a crossing at its face.
// Match the repair solver's definition and skip clear poses in either direction.
export function clippingFrames({ frames }: Report, index: number) {
  let first = -1,
    last = -1,
    previous = -1,
    next = -1,
    affected = 0;
  frames.forEach(({ crossings, depth }, i) => {
    if (!(crossings > 0 || depth > 0)) return;
    affected++;
    if (first < 0) first = i;
    if (i < index) previous = i;
    if (i > index && next < 0) next = i;
    last = i;
  });
  return {
    affected,
    previous: previous < 0 ? last : previous,
    next: next < 0 ? first : next,
  };
}

// Read only the vertices needed for a view, using the GPU palette. The
// caller supplies the result to avoid allocations per vertex when framing.
function reader(
  layer: Pick<Layer, "mesh" | "table">,
  pose: Float32Array | null,
) {
  const geo = layer.mesh.geometry;
  const pos = geo.getAttribute("position"),
    spans = geo.getAttribute("span");
  const matrix = new T.Matrix4(),
    tmp = new T.Vector3(),
    p = new T.Vector3();
  return (i: number, out: T.Vector3) => {
    p.fromBufferAttribute(pos, i);
    if (!pose || !spans.getY(i)) return out.copy(p);
    out.set(0, 0, 0);
    const start = spans.getX(i);
    for (let j = start; j < start + spans.getY(i); j++) {
      matrix.fromArray(pose, layer.table[2 * j] * 16);
      out.addScaledVector(
        tmp.copy(p).applyMatrix4(matrix),
        layer.table[2 * j + 1],
      );
    }
    return out;
  };
}

// Select by rest height so that a raised hem cannot move the camera away
// from the collar. Fit the posed detail in the current viewport aspect.
export function necklineView(
  layer: Pick<Layer, "mesh" | "table">,
  pose: Float32Array | null,
  height: number,
  camera: Pick<T.PerspectiveCamera, "fov" | "aspect">,
  side: boolean,
) {
  const geo = layer.mesh.geometry,
    attr = geo.getAttribute("position");
  if (!geo.boundingBox || !(height > 0) || !(camera.aspect > 0)) return;
  const low = geo.boundingBox.max.y - height * 0.125;
  const read = reader(layer, pose),
    point = new T.Vector3();
  const bounds = new T.Box3();
  const azimuth = side ? 1.16 : 0;
  const rotate = new T.Matrix4().makeRotationY(-azimuth);
  for (let i = 0; i < attr.count; i++) {
    if (attr.getY(i) < low) continue;
    bounds.expandByPoint(
      read(i, point).applyMatrix4(layer.mesh.matrixWorld).applyMatrix4(rotate),
    );
  }
  if (bounds.isEmpty()) return;
  const size = bounds.getSize(new T.Vector3());
  const half = Math.max(size.y, size.x / camera.aspect, height * 0.1) * 0.68;
  const distance =
    half / Math.tan(T.MathUtils.degToRad(camera.fov * 0.5)) + size.z * 0.5;
  const center = bounds
    .getCenter(new T.Vector3())
    .applyMatrix4(rotate.invert());
  const eye = new T.Vector3(Math.sin(azimuth), 0, Math.cos(azimuth))
    .multiplyScalar(distance)
    .add(center);
  return { center, eye };
}

// Compute positions only for the marked points, using the same palette as
// the GPU. A null pose selects the original editable surface.
export function locate(
  layer: Pick<Layer, "mesh" | "table">,
  frame: Sample,
  issue: Issue,
  pose: Float32Array | null,
) {
  const ids = layer.mesh.geometry.getAttribute("point");
  const focus =
    issue === "stretch"
      ? frame.edge
      : issue === "fold"
        ? frame.fold?.[0]
        : (frame.focus ?? frame.marks[0]);
  if (!focus) return;
  const triangles =
    issue === "contact"
      ? frame.marks
      : issue === "fold"
        ? (frame.fold ?? [])
        : [];
  const wanted = new Set([...focus, ...triangles.flat()]);
  const points = new Map<number, T.Vector3>();
  const readVertex = reader(layer, pose);
  for (let i = 0; i < ids.count && wanted.size; i++) {
    const id = ids.getX(i);
    if (wanted.delete(id)) points.set(id, readVertex(i, new T.Vector3()));
  }
  if (wanted.size) return;
  const read = (id: number) => points.get(id)!;
  const primary = focus.map(read);
  const center = primary
    .reduce((sum, v) => sum.add(v), new T.Vector3())
    .divideScalar(primary.length);
  const lines = primary.length === 3 ? [...primary, primary[0]] : primary;
  return { center, lines, faces: triangles.flatMap((tri) => tri.map(read)) };
}

export function marker(
  scene: T.Scene,
  info: NonNullable<ReturnType<typeof locate>>,
  screenPin = false,
) {
  const group = new T.Group();
  // X-ray marks remain readable even when the offending face is under skin.
  const flags = {
    transparent: true,
    depthTest: false,
    depthWrite: false,
    toneMapped: false,
  };
  const fills = new T.Mesh(
    new T.BufferGeometry().setFromPoints(info.faces),
    new T.MeshBasicMaterial({
      ...flags,
      color: 0xff4048,
      side: T.DoubleSide,
      opacity: 0.55,
    }),
  );
  const edge = new T.Line(
    new T.BufferGeometry().setFromPoints(info.lines),
    new T.LineBasicMaterial({ ...flags, color: 0xffed96 }),
  );
  const ring = new T.Mesh(
    new T.RingGeometry(0.012, 0.014, 48),
    new T.MeshBasicMaterial({ ...flags, color: 0xffed96, side: T.DoubleSide }),
  );
  ring.visible = !screenPin;
  ring.position.copy(info.center);
  ring.onBeforeRender = (_renderer, _scene, camera) => {
    ring.quaternion.copy(camera.quaternion);
    ring.updateMatrixWorld();
  };
  fills.renderOrder = 10;
  edge.renderOrder = 11;
  ring.renderOrder = 12;
  group.add(fills, edge, ring);
  scene.add(group);
  return () => {
    group.removeFromParent();
    for (const obj of [fills, edge, ring]) {
      obj.geometry.dispose();
      obj.material.dispose();
    }
  };
}
