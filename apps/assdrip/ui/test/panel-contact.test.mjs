import assert from "node:assert/strict";
import test from "node:test";
import { fabricBarrier } from "../src/movement.ts";
import { layerClearance, layerGuard } from "../src/layer-guard.ts";

const vertex = (x, y, z, id) => [x, y, z, 0, 0, -1, 0, 0, 0, 1, id, 0];
const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
function setup(mask = 255) {
  const pose = Float32Array.from([...identity, ...identity]);
  // None of the obstacle's corners are close to the moving particles.
  const panel = {
    verts: Float32Array.from([
      ...vertex(-0.15, -0.15, 0, 0),
      ...vertex(0.15, -0.15, 0, 1),
      ...vertex(0, 0.15, 0, 2),
    ]),
    indices: Uint32Array.of(0, 2, 1),
    table: Float32Array.of(1, 1),
    stack: Float32Array.from([0, 0, 0.002, 0, 0, 0.002, 0, 0, 0.002]),
    movement: {
      mask: Uint8Array.of(255, 255, 255),
      result: new Float32Array(9),
    },
    thickness: 3,
  };
  const cloth = {
    verts: Float32Array.from([
      ...vertex(0, 0, 0.01, 0),
      ...vertex(0, 0, 0.01, 0),
      ...vertex(0, 0, 0.01, 1),
    ]),
    table: Float32Array.of(0, 1),
    movement: { mask: Uint8Array.of(mask, 0), result: new Float32Array(9) },
    thickness: 3,
  };
  return { pose, cloth, panel, result: cloth.movement.result };
}

test("a coarse reversed triangle protects its interior with stacked, skinned and painted offsets", () => {
  const { pose, cloth, panel, result } = setup();
  const protect = fabricBarrier(cloth, panel);
  for (const z of [0, 0.03, -0.02, 0.01]) {
    pose[30] = z;
    panel.movement.result[8] = 0.012;
    result[2] = -0.06;
    protect(pose);
    // At y=0 the animated plane is at 6 mm + stack + bone translation.
    const gap =
      (0.01 + result[2] - z - 0.008 - result[1] * 0.04) / Math.hypot(1, 0.04);
    assert.ok(Math.abs(gap - 0.004) < 1e-6);
    assert.deepEqual(result.slice(3, 6), result.slice(0, 3));
    assert.deepEqual(result.slice(6), new Float32Array(3));
  }
  pose[28] = 0.4;
  result[2] = -0.03;
  protect(pose);
  assert.ok(Math.abs(result[2] + 0.03) < 1e-6);
});

test("a tight painted limit preserves separation by using less tangential travel", () => {
  const { pose, cloth, panel, result } = setup(64);
  const protect = fabricBarrier(cloth, panel);
  result[0] = 0.025;
  pose[30] = 0.024;
  protect(pose);
  assert.ok(Math.abs(result[2] - 0.02) < 1e-6);
  assert.ok(result[0] > 0.01 && result[0] < 0.025);
  assert.ok(Math.hypot(...result.slice(0, 3)) <= (0.105 * 64) / 255 + 1e-6);
  pose[30] = 0.07;
  protect(pose);
  assert.ok(Math.abs(result[2] - (0.105 * 64) / 255) < 1e-6);
  assert.equal(result[0], 0);
});

test("seeking inside a shell ignores its secondary motion from the previous frame", () => {
  for (const triangle of [true, false]) {
    const { pose, cloth, panel, result } = setup();
    if (!triangle) {
      delete panel.indices;
      panel.verts.set(vertex(0, 0, 0, 0));
    }
    const protect = fabricBarrier(cloth, panel, true);
    const seek = (previous) => {
      panel.movement.result.set([
        0,
        0,
        previous,
        0,
        0,
        previous,
        0,
        0,
        previous,
      ]);
      result.fill(0);
      result[2] = -0.045;
      pose[30] = -0.02;
      protect(pose);
      return result.slice();
    };
    const baseline = seek(0);
    // The posed surfaces are 28 mm apart, with 10 mm reserved.
    assert.ok(Math.abs(baseline[2] + 0.018) < 1e-6);
    assert.deepEqual(seek(0.025), baseline);
    assert.deepEqual(seek(-0.035), baseline);
  }
});

test("an outer shell limits travel into it while allowing a tie to slide", () => {
  const { pose, cloth, panel, result } = setup();
  const protect = fabricBarrier(cloth, panel, true);
  result[0] = 0.02;
  result[2] = -0.025;
  protect(pose);
  assert.ok(Math.abs(result[0] - 0.02) < 1e-6);
  assert.ok(Math.abs(result[2]) < 1e-6);
});

test("hip support and upper panel contacts work on the same pair of garments", () => {
  const { pose, cloth, panel, result } = setup();
  panel.bones = ["pelvis", "upperarm_l"];
  panel.table = Float32Array.of(1, 1, 0, 1);
  const hips = [
    [-0.13, -0.1],
    [0.13, -0.1],
    [-0.13, 0.1],
    [0.13, 0.1],
  ].flatMap(([x, z], i) => {
    const v = vertex(x, -0.55, z, 3 + i);
    v[8] = 1;
    return v;
  });
  panel.verts = Float32Array.from([...panel.verts, ...hips]);
  delete panel.stack;
  delete panel.movement;
  cloth.verts.set(vertex(0, -0.55, 0.14, 1), 24);
  cloth.movement.mask[1] = 255;
  const protect = fabricBarrier(cloth, panel);
  result[2] = result[8] = -0.08;
  protect(pose);
  assert.ok(result[2] + 0.01 >= 0.0039);
  assert.ok(result[8] + 0.14 >= 0.11);
});

test("fitted layers keep the skin correction while separating from all inner pieces", () => {
  const { pose, cloth, panel, result } = setup(88);
  const shirt = setup().panel;
  const below = [panel, shirt];
  const guard = layerGuard(cloth, below);
  below.push(cloth);
  panel.movement.result.set([0, 0, 0.012, 0, 0, 0.012, 0, 0, 0.012]);
  shirt.movement.result.set([0, 0, 0.022, 0, 0, 0.022, 0, 0, 0.022]);
  result.set([0.004, 0, 0.006, 0.004, 0, 0.006]);
  guard(pose);
  assert.ok(result[2] + 0.01 >= 0.0309);
  assert.ok(Math.abs(result[0] - 0.004) < 1e-6);
  assert.deepEqual(result.slice(3, 6), result.slice(0, 3));
  assert.deepEqual(result.slice(6), new Float32Array(3));
  pose[30] = 0.09;
  guard(pose);
  assert.ok(Math.hypot(...result.slice(0, 3)) <= (0.105 * 88) / 255 + 1e-6);
});

test("the middle layer keeps room for the shell and slides tangentially to skin", () => {
  const inside = layerClearance(true, false);
  const middle = layerClearance(true, true);
  const outside = layerClearance(false, true);
  assert.ok(inside < middle && middle < outside);
  assert.equal(layerClearance(false, false), 0.007);
  const { pose, cloth, panel, result } = setup(88);
  const protect = layerGuard(cloth, [panel]);
  // An oblique contact presses toward negative Y and positive Z. The
  // shirt must keep the existing skin lift while gaining room on Z.
  panel.movement.result[8] = 0.024;
  result.set([0, 0.004, 0, 0, 0.004, 0]);
  protect(pose);
  assert.ok(Math.abs(result[1] - 0.004) < 1e-6);
  assert.ok(result[2] > 0.008);
  assert.deepEqual(result.slice(3, 6), result.slice(0, 3));
});

test("a narrow moving strip supports the nearby shell without tying it to a departing sleeve", () => {
  const { pose, cloth, panel, result } = setup(88);
  // The closest vertex stays still. Its adjacent strip slides sideways,
  // beyond the direct normal constraint but inside the contact patch.
  panel.verts.set(vertex(0, 0, 0, 0));
  panel.verts.set(vertex(0.018, 0, 0, 1), 12);
  panel.verts.set(vertex(0, 0.018, 0, 2), 24);
  delete panel.stack;
  const protect = layerGuard(cloth, [panel]);
  panel.movement.result[3] = 0.012;
  protect(pose);
  assert.ok(result[0] > 0.004 && result[0] <= 0.012);
  assert.deepEqual(result.slice(3, 6), result.slice(0, 3));
  assert.deepEqual(result.slice(6), new Float32Array(3));
  result.fill(0);
  panel.movement.result[6] = -0.012;
  protect(pose);
  assert.ok(Math.abs(result[0]) < 1e-6);
  result.fill(0);
  panel.movement.result[6] = 0.08;
  protect(pose);
  assert.ok(Math.abs(result[0] - 0.012) < 1e-6);
  result.fill(0);
  pose[28] = 0.3;
  protect(pose);
  assert.deepEqual(result, new Float32Array(9));
});

test("dense layer contacts transfer to unsampled duplicates without moving frozen points", () => {
  const { pose, cloth, panel } = setup();
  const count = 9000;
  cloth.verts = Float32Array.from(
    Array.from({ length: count }, (_, i) =>
      vertex((i % 40) * 0.0001, 0, 0.01, i),
    ).flat(),
  );
  const mask = new Uint8Array(count).fill(88);
  mask[count - 1] = 0;
  const result = new Float32Array(3 * count);
  cloth.movement = { mask, result };
  const guard = layerGuard(cloth, [panel]);
  pose[30] = 0.02;
  guard(pose);
  assert.ok(result[2] > 0.018 && result.at(-4) > 0.018);
  assert.equal(result.at(-1), 0);
});
