import * as T from "three";
import type { Placement, Triple } from "./api";

export type Mode = "translate" | "rotate" | "scale";

export function placementMatrix(p: Placement) {
  const [x, y, z] = p.degrees.map(T.MathUtils.degToRad);
  return new T.Matrix4().compose(
    new T.Vector3(...p.translation_mm).multiplyScalar(0.001),
    new T.Quaternion().setFromEuler(new T.Euler(x, y, z, "XYZ")),
    new T.Vector3(...(p.factors ?? [1, 1, 1])).multiplyScalar(p.scale),
  );
}

export function validPlacement(p: Placement) {
  return (
    p.scale >= 0.00001 &&
    p.scale <= 10000 &&
    (p.factors ?? []).every((n) => n >= 0.01 && n <= 100) &&
    [...p.translation_mm, ...p.degrees].every((n) => Math.abs(n) < 1e9)
  );
}

// Rust places original points about the world origin. Drag handles instead
// operate about a point in the garment, even for an off-centre source file.
export function readPivot(
  start: Placement,
  pivot: T.Object3D,
  anchor: T.Vector3,
  mode: Mode,
  uniform: boolean,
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
  next.translation_mm = [0, 0, 0];
  const offset = anchor.clone().applyMatrix4(placementMatrix(next));
  next.translation_mm = pivot.position
    .clone()
    .sub(offset)
    .multiplyScalar(1000)
    .toArray();
  return next;
}
