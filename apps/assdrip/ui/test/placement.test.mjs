import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import {
  placementMatrix,
  readPivot,
  validPlacement,
} from "../src/placement.ts";
import { decodeFrame } from "../src/body-preview.ts";

const initial = {
  translation_mm: [30, 280, -90],
  degrees: [12, -25, 67],
  scale: 1.15,
  factors: [0.9, 1, 1.3],
};
const anchor = new T.Vector3(-0.032, 0.64, 0.08);
const world = placementMatrix(initial);
function makePivot() {
  const p = new T.Object3D();
  world.decompose(p.position, p.quaternion, p.scale);
  p.position.copy(anchor).applyMatrix4(world);
  return p;
}
test("a drag preserves the off-axis source pivot and converts metres to millimetres", () => {
  const p = makePivot();
  p.position.y += 0.1;
  const next = readPivot(initial, p, anchor, "translate", false);
  assert.ok(
    new T.Vector3(...next.translation_mm).distanceTo(
      new T.Vector3(30, 380, -90),
    ) < 1e-8,
  );
  assert.deepEqual(next.degrees, initial.degrees);
});
test("rotation and axis scale retain the garment centre with mixed XYZ angles", () => {
  for (const mode of ["scale", "rotate"]) {
    const p = makePivot();
    if (mode === "scale") p.scale.z *= 1.8;
    else p.rotateOnWorldAxis(new T.Vector3(0, 1, 0), Math.PI / 4);
    const next = readPivot(initial, p, anchor, mode, false);
    const matrix = placementMatrix(next);
    assert.ok(
      anchor.clone().applyMatrix4(matrix).distanceTo(p.position) < 1e-9,
    );
    const expected = new T.Vector3(1, 0, 1)
      .multiply(p.scale)
      .applyQuaternion(p.quaternion)
      .add(p.position);
    assert.ok(
      anchor
        .clone()
        .add(new T.Vector3(1, 0, 1))
        .applyMatrix4(matrix)
        .distanceTo(expected) < 1e-9,
    );
  }
});
test("uniform scaling preserves existing axis ratios and invalid factors never apply", () => {
  const p = makePivot();
  p.scale.multiplyScalar(2);
  const next = readPivot(initial, p, anchor, "scale", true);
  assert.ok(Math.abs(next.scale - 2.3) < 1e-10);
  assert.deepEqual(next.factors, initial.factors);
  assert.ok(validPlacement(next));
  for (const bad of [0, -1, Infinity, NaN, 101])
    assert.ok(!validPlacement({ ...next, factors: [1, bad, 1] }));
});
test("a live preview uses a versioned triangle buffer and rejects a stale or truncated payload", () => {
  const h = new TextEncoder().encode(
    JSON.stringify({ fields: [["Height", 170, 120, 210, 180]] }),
  );
  const b = new ArrayBuffer(h.length + 64);
  const d = new DataView(b);
  d.setUint32(0, h.length, true);
  new Uint8Array(b, 4, h.length).set(h);
  [2, 3, 3].forEach((n, i) => d.setUint32(h.length + 4 + 4 * i, n, true));
  [0, 1, 2].forEach((n, i) => d.setUint32(h.length + 52 + 4 * i, n, true));
  assert.equal(decodeFrame(b).fields[0][4], 180);
  assert.throws(() => decodeFrame(b.slice(0, -1)));
  d.setUint32(h.length + 60, 3, true);
  assert.throws(() => decodeFrame(b));
  d.setUint32(h.length + 4, 1, true);
  assert.throws(() => decodeFrame(b));
});
