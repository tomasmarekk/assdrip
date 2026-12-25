import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { previewMesh, updateFit } from "../src/fit-mesh.ts";
import { LiveFit } from "../src/live-fit.ts";

function cloth(x = 0) {
  return new Float32Array([x, 0, 0, x + 1, 0, 0, x, 1, 0]);
}
function source() {
  const geo = new T.BufferGeometry();
  geo.setAttribute("position", new T.BufferAttribute(cloth(), 3));
  geo.setAttribute(
    "point",
    new T.BufferAttribute(new Float32Array([0, 1, 2]), 1),
  );
  geo.setIndex([0, 1, 2]);
  geo.computeBoundingBox();
  return geo;
}

test("A second solve starts at the displayed pose and leaves the source untouched", () => {
  const mesh = source(),
    geo = previewMesh(mesh);
  const position = geo.getAttribute("position");
  const live = new LiveFit();
  live.solved(0, updateFit(geo, cloth(0.04), undefined, 0, mesh));
  assert.equal(live.tick(105), true);
  const previous = live.uniforms.fitPrevious.value;
  assert.equal(previous, 0.5);
  updateFit(geo, cloth(0.01), undefined, previous);
  assert.ok(
    Math.abs(position.getX(0) + geo.getAttribute("fitDelta").getX(0) - 0.02) <
      1e-6,
  );
  assert.deepEqual(position.array, cloth(0.01));
  assert.deepEqual(mesh.getAttribute("position").array, cloth());
  assert.equal(mesh.hasAttribute("fitDelta"), false);
  assert.equal(live.tick(210), true);
  assert.equal(live.uniforms.fitPrevious.value, 0);
  assert.equal(live.tick(240), false);
  assert.equal(geo.getAttribute("normal").getZ(1), 1);
});

test("Fit uses handle-local positions, limits distant imports and preserves hard seams", () => {
  const mesh = source(),
    geo = previewMesh(mesh);
  updateFit(geo, cloth(500), undefined, 0, mesh);
  const d = geo.getAttribute("fitDelta");
  assert.ok(Math.abs(d.getX(0)) < 0.029);
  assert.equal(d.getX(0), d.getX(1));
  updateFit(geo, cloth(6), new T.Matrix4().makeTranslation(-6, 0, 0), 0);
  assert.deepEqual(geo.getAttribute("position").array, cloth());
  assert.ok(geo.boundingBox.equals(mesh.boundingBox));
  assert.throws(() => updateFit(geo, cloth().slice(0, 8), undefined, 0));
});

test("Clearance responds before the solve, then settles exactly or cancels immediately", () => {
  const live = new LiveFit();
  const gap = live.uniforms.fitClearance;
  live.clearance(13, 0, true);
  live.tick(65);
  assert.equal(gap.value, 0.0065);
  live.clearance(-13, 65, true);
  assert.equal(gap.value, 0.0065);
  live.tick(195);
  assert.equal(gap.value, -0.013);
  live.solved(200, true);
  live.tick(410);
  assert.equal(gap.value, 0);
  live.clearance(20, 411, true);
  live.tick(550);
  assert.equal(gap.value, 0.013);
  live.solved(560, false);
  assert.equal(gap.value, 0);
  assert.equal(live.tick(561), false);
});
