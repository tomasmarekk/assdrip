import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import {
  aroundPivot,
  editPlacement,
  isIdentityPlacement,
  placementDraft,
  placementMatrix,
  placementNumber,
  placementText,
  readPivot,
  recallPlacement,
  suggestedScale,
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
test("compact axis text fits the inspector without changing transform precision", () => {
  const raw = 30.08153219981;
  assert.equal(placementText(raw), "30.08153");
  assert.equal(placementText(-1289.355182), "-1289.355");
  assert.equal(placementText(-0), "0");
  for (const n of [1e-8, -0.000123456784, 0.0000123456789, 9999.1020061]) {
    const text = placementText(n, true);
    assert.ok(text.length <= 9);
    assert.ok(Math.abs((Number(text) - n) / n) < 0.01);
  }
  assert.equal(placementNumber(raw), 30.08153);
  assert.equal(placementNumber(0.0000123456789, true), 0.000012345679);
});

test("side, height and depth translate in world coordinates after turning the garment", () => {
  for (const degrees of [
    [90, 0, 0],
    [0, -90, 0],
    [0, 0, 180],
    [30, 75, -15],
  ]) {
    const turned = { ...initial, degrees };
    const origin = anchor.clone().applyMatrix4(placementMatrix(turned));
    for (let axis = 0; axis < 3; axis++) {
      const moved = structuredClone(turned);
      moved.translation_mm[axis] += 25;
      const delta = anchor
        .clone()
        .applyMatrix4(placementMatrix(moved))
        .sub(origin);
      const expected = new T.Vector3().setComponent(axis, 0.025);
      assert.ok(delta.distanceTo(expected) < 1e-12);
    }
  }
  const sideways = placementMatrix({ ...initial, degrees: [0, 0, 90] });
  const localX = new T.Vector3(1, 0, 0).transformDirection(sideways);
  assert.ok(localX.distanceTo(new T.Vector3(0, 1, 0)) < 1e-12);
});

test("one numeric edit restores the exact source transform even after an invalid intermediate scale", () => {
  const field = Symbol();
  let draft = placementDraft(initial);
  for (const scale of [0, 0.2, 0.25, 0.256])
    draft = editPlacement(draft, { ...initial, scale }, field);
  assert.equal(draft.undo.length, 1);
  const undone = recallPlacement(draft, false);
  assert.deepEqual(undone.value, initial);
  assert.equal(recallPlacement(undone, true).value.scale, 0.256);
  const changed = editPlacement(undone, { ...initial, scale: 0.5 }, Symbol());
  assert.equal(recallPlacement(changed, true).value.scale, 0.5);
  assert.deepEqual(changed.base, initial);
});
test("independent placement histories preserve redo and unmodified orientations", () => {
  const manual = placementDraft(initial);
  const auto = placementDraft({
    translation_mm: [0, 0, 0],
    degrees: [0, 0, 0],
    scale: 1,
  });
  assert.ok(isIdentityPlacement(auto.value));
  assert.ok(!isIdentityPlacement({ ...auto.value, factors: [1, 0.6, 1] }));
  const moved = editPlacement(manual, {
    ...initial,
    translation_mm: [18, 19, 20],
  });
  const rotated = editPlacement(moved, { ...moved.value, degrees: [0, 90, 0] });
  const previous = recallPlacement(rotated, false);
  assert.deepEqual(previous.value.degrees, initial.degrees);
  assert.deepEqual(recallPlacement(previous, true).value, rotated.value);
  assert.equal(auto.undo.length, 0);
  assert.equal(auto.redo.length, 0);
});

test("suggestions can convert extreme units without weakening manual scale validation", () => {
  for (const scale of [0.0000005, 0.000003, 20000, 300000]) {
    assert.ok(!validPlacement({ ...initial, scale }));
    const suggested = { ...initial, ...suggestedScale(scale) };
    assert.ok(validPlacement(suggested));
    for (const factor of suggested.factors)
      assert.ok(Math.abs((suggested.scale * factor) / scale - 1) < 1e-12);
  }
  assert.deepEqual(suggestedScale(0.001), { scale: 0.001 });
  for (const scale of [0, -1, 1e-10, 1e9, NaN, Infinity])
    assert.ok(!validPlacement({ ...initial, ...suggestedScale(scale) }));
});

test("numeric scale and rotation preserve the same garment pivot as the handles", () => {
  const pivot = anchor.clone().applyMatrix4(world);
  const next = {
    ...initial,
    degrees: [-90, 0, 0],
    factors: [1, 0.75, 1],
    scale: 0.025,
  };
  const p = aroundPivot(initial, next, anchor);
  assert.deepEqual(p.degrees, next.degrees);
  assert.deepEqual(p.factors, next.factors);
  assert.equal(p.scale, next.scale);
  assert.ok(
    anchor.clone().applyMatrix4(placementMatrix(p)).distanceTo(pivot) < 1e-10,
  );
  const moved = { ...p, translation_mm: [0, -20, 0] };
  assert.deepEqual(aroundPivot(p, moved, anchor), moved);
});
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
test("a released surface drag reproduces the visible millimetres and preserves precise unedited values", () => {
  const original = {
    ...initial,
    translation_mm: [0, 0, 0],
    scale: 0.0000123456789,
  };
  const p = new T.Object3D();
  p.position.copy(anchor).applyMatrix4(placementMatrix(original));
  p.position.add(
    new T.Vector3(
      5.933101121409436,
      11.82356648113705,
      -1.0050031508984603,
    ).multiplyScalar(0.001),
  );
  const result = readPivot(original, p, anchor, "translate", false, true);
  assert.deepEqual(result.translation_mm, [5.9331, 11.82357, -1.005]);
  assert.equal(result.scale, original.scale);
  assert.equal(placementNumber(-0.0000001), 0);
});
test("rounding a scale or rotation on release keeps even a distant pivot in place", () => {
  for (const [mode, uniform] of [
    ["rotate", false],
    ["scale", true],
    ["scale", false],
  ]) {
    const far = new T.Vector3(3425, -1450, 5600);
    const p = makePivot();
    p.position.copy(far).applyMatrix4(world);
    if (mode === "rotate") p.rotateX(0.1528469);
    else if (uniform) p.scale.multiplyScalar(0.00001234567891);
    else p.scale.y *= 1.143219678987;
    const result = readPivot(initial, p, far, mode, uniform, true);
    assert.ok(validPlacement(result));
    assert.ok(
      far.clone().applyMatrix4(placementMatrix(result)).distanceTo(p.position) <
        1e-8,
    );
    for (const n of [...result.translation_mm, ...result.degrees])
      assert.equal(n, placementNumber(n));
    for (const n of [result.scale, ...result.factors])
      assert.equal(n, placementNumber(n, true));
  }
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
