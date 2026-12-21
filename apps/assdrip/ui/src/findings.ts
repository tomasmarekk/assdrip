import * as T from "three";
import type { Report } from "./api";
import type { Layer } from "./geometry";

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
    label: "Penetration depth",
    format: (n) => n.toFixed(2) + " mm",
  },
  crossings: { issue: "contact", label: "Crossing pairs", format: String },
  stretch: {
    issue: "stretch",
    label: "Edge stretch",
    format: (n) => n.toFixed(2) + "×",
  },
  self: { issue: "fold", label: "Self-intersections", format: String },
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

// Compute positions only for the marked points, using the same palette as
// the GPU. A null pose selects the original editable surface.
export function locate(
  layer: Pick<Layer, "mesh" | "table">,
  frame: Sample,
  issue: Issue,
  pose: Float32Array | null,
) {
  const geo = layer.mesh.geometry;
  const ids = geo.getAttribute("point"),
    pos = geo.getAttribute("position"),
    spans = geo.getAttribute("span");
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
  const matrix = new T.Matrix4(),
    tmp = new T.Vector3();
  for (let i = 0; i < ids.count && wanted.size; i++) {
    const id = ids.getX(i);
    if (!wanted.delete(id)) continue;
    const p = new T.Vector3().fromBufferAttribute(pos, i);
    if (!pose || !spans.getY(i)) points.set(id, p);
    else {
      const q = new T.Vector3();
      const start = spans.getX(i);
      for (let j = start; j < start + spans.getY(i); j++) {
        matrix.fromArray(pose, layer.table[2 * j] * 16);
        q.addScaledVector(
          tmp.copy(p).applyMatrix4(matrix),
          layer.table[2 * j + 1],
        );
      }
      points.set(id, q);
    }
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
