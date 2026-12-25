import * as T from "three";
import type { Placement, Triple } from "./api";

export type Mode = "translate" | "rotate" | "scale";

export function isIdentityPlacement(p: Placement) {
  return (
    p.scale === 1 &&
    (p.factors ?? []).every((n) => n === 1) &&
    p.degrees.every((n) => n === 0) &&
    p.translation_mm.every((n) => n === 0)
  );
}

export type PlacementDraft = {
  base: Placement;
  value: Placement;
  undo: Placement[];
  redo: Placement[];
  field?: symbol;
};

export function placementDraft(base: Placement): PlacementDraft {
  return { base, value: base, undo: [], redo: [] };
}

// Numeric fields update the preview on each keystroke. A whole field edit
// is one undo step, just like dragging and releasing a viewport handle.
export function editPlacement(
  draft: PlacementDraft,
  value: Placement,
  field?: symbol,
): PlacementDraft {
  if (JSON.stringify(value) === JSON.stringify(draft.value)) return draft;
  const undo =
    field && field === draft.field
      ? draft.undo
      : [...draft.undo.slice(-127), draft.value];
  return { base: draft.base, value, undo, redo: [], field };
}

export function recallPlacement(
  draft: PlacementDraft,
  redo: boolean,
): PlacementDraft {
  const from = redo ? draft.redo : draft.undo;
  const value = from.at(-1);
  if (!value) return draft;
  return {
    base: draft.base,
    value,
    undo: redo ? [...draft.undo, draft.value] : from.slice(0, -1),
    redo: redo ? from.slice(0, -1) : [...draft.redo, draft.value],
  };
}

export function placementMatrix(p: Placement) {
  const [x, y, z] = p.degrees.map(T.MathUtils.degToRad);
  return new T.Matrix4().compose(
    new T.Vector3(...p.translation_mm).multiplyScalar(0.001),
    new T.Quaternion().setFromEuler(new T.Euler(x, y, z, "XYZ")),
    new T.Vector3(...(p.factors ?? [1, 1, 1])).multiplyScalar(p.scale),
  );
}

// Placement handles and the body-area preview write the local matrix
// directly. Rebuilding it from the mesh's stale TRS would erase the edit.
// Studio meshes are direct children of the identity scene. Offsets coming
// back from the solver are vectors, so only invert the linear part.
export function spacingInput(mesh: T.Mesh) {
  if (mesh.matrixAutoUpdate) mesh.updateMatrix();
  const inverse = new T.Matrix3().setFromMatrix4(mesh.matrix).invert();
  const pos = mesh.geometry.getAttribute("position"),
    ids = mesh.geometry.getAttribute("point");
  let count = 0;
  for (let i = 0; i < ids.count; i++) count = Math.max(count, ids.getX(i) + 1);
  const points = new Float32Array(count * 3),
    q = new T.Vector3();
  for (let i = 0; i < pos.count; i++) {
    q.fromBufferAttribute(pos, i)
      .applyMatrix4(mesh.matrix)
      .toArray(points, ids.getX(i) * 3);
  }
  return { points, inverse };
}

const uniformInRange = (value: number) => value >= 0.00001 && value <= 10000;

export function validPlacement(p: Placement) {
  return (
    uniformInRange(p.scale) &&
    (p.factors ?? []).every((n) => n >= 0.01 && n <= 100) &&
    [...p.translation_mm, ...p.degrees].every((n) => Math.abs(n) < 1e9)
  );
}

// Some imports have an extra unit conversion baked into their vertices.
// Keep the exact suggested size and an editable uniform scale by putting
// a common unit multiplier on all axes. Never adjust manual values.
export function suggestedScale(
  scale: number,
): Pick<Placement, "scale" | "factors"> {
  if (uniformInRange(scale)) return { scale };
  for (const factor of [0.1, 0.01, 10, 100]) {
    const uniform = scale / factor;
    if (uniformInRange(uniform))
      return { scale: uniform, factors: [factor, factor, factor] };
  }
  return { scale };
}

// The value shown in Exact values must reproduce the accepted fit. Keep
// relative precision for tiny unit conversions, e.g. a model in millimetres.
export function placementNumber(n: number, scale = false) {
  const value = Number(scale ? n.toPrecision(8) : n.toFixed(5));
  return value === 0 ? 0 : value;
}

// The three fields share a narrow inspector. Keep the usual precision
// where it fits, then drop fractional digits only in the resting label.
// The draft, gizmo and committed transform always use the source number.
export function placementText(value: number, scale = false) {
  const rounded = placementNumber(value, scale);
  const text = String(rounded);
  if (text.length <= 9 && (rounded !== 0 || value === 0)) return text;
  for (let digits = 8; digits > 0; digits--) {
    const short = String(Number(value.toPrecision(digits)));
    if (short.length <= 9) return short;
  }
  return value.toExponential(2);
}

// Numeric rotation and scale use the same local pivot as a viewport drag.
// The stored translation is still measured from the source origin.
export function aroundPivot(
  previous: Placement,
  next: Placement,
  anchor: T.Vector3,
) {
  if (
    !validPlacement(next) ||
    next.translation_mm.some((n, i) => n !== previous.translation_mm[i])
  )
    return next;
  const delta = anchor
    .clone()
    .applyMatrix4(placementMatrix(previous))
    .sub(anchor.clone().applyMatrix4(placementMatrix(next)));
  return {
    ...next,
    translation_mm: previous.translation_mm.map((n, i) =>
      Math.abs(delta.getComponent(i)) < 1e-12
        ? n
        : n + 1000 * delta.getComponent(i),
    ) as Triple,
  };
}

// Rust places original points about the world origin. Drag handles instead
// operate about a point in the garment, even for an off-centre source file.
export function readPivot(
  start: Placement,
  pivot: T.Object3D,
  anchor: T.Vector3,
  mode: Mode,
  uniform: boolean,
  release = false,
) {
  const next = structuredClone(start);
  if (mode === "rotate") {
    const { x, y, z } = new T.Euler().setFromQuaternion(
      pivot.quaternion,
      "XYZ",
    );
    next.degrees = [x, y, z].map(T.MathUtils.radToDeg) as Triple;
  }
  if (mode === "scale") {
    if (uniform) next.scale = pivot.scale.x / (start.factors?.[0] ?? 1);
    else next.factors = pivot.scale.clone().divideScalar(start.scale).toArray();
  }
  // Resolve the centre offset *after* rounding the edited rotation or
  // scale. This preserves the pivot on large off-centre imports.
  if (release && mode === "rotate")
    next.degrees = next.degrees.map((n) => placementNumber(n)) as Triple;
  if (release && mode === "scale") {
    if (uniform) next.scale = placementNumber(next.scale, true);
    else if (next.factors)
      next.factors = next.factors.map((n, i) =>
        Math.abs(n - (start.factors?.[i] ?? 1)) < 1e-12
          ? (start.factors?.[i] ?? 1)
          : placementNumber(n, true),
      ) as Triple;
  }
  next.translation_mm = [0, 0, 0];
  const offset = anchor.clone().applyMatrix4(placementMatrix(next));
  next.translation_mm = pivot.position
    .clone()
    .sub(offset)
    .multiplyScalar(1000)
    .toArray();
  if (release)
    next.translation_mm = next.translation_mm.map((n, i) =>
      Math.abs(n - start.translation_mm[i]) < 1e-9
        ? start.translation_mm[i]
        : placementNumber(n),
    ) as Triple;
  return next;
}
