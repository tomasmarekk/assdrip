import assert from "node:assert/strict";
import test from "node:test";
import { skirtContacts, skirtSupport } from "../src/drape.ts";
import { bodyContacts, fabricMotion, skinGuard } from "../src/movement.ts";

const names = ["pelvis", "thigh_l", "thigh_r"];
const identity = Float32Array.of(
  1,
  0,
  0,
  0,
  0,
  1,
  0,
  0,
  0,
  0,
  1,
  0,
  0,
  0,
  0,
  1,
);
const rest = () => Float32Array.of(...identity, ...identity, ...identity);
const verts = new Float32Array(5 * 12);
for (const [i, point] of [
  [-0.24, 0.6, 0],
  [0.24, 0.6, 0],
  [0, 0.6, 0.18],
  [0, 0.6, -0.18],
  [0, 0.9, 0],
].entries()) {
  verts.set([...point, 0, 0, 1, 0, 0, 0, 3, i, 0], i * 12);
}
const mask = Uint8Array.of(255, 255, 255, 255, 0);
const weights = Float32Array.of(0, 0.2, 1, 0.4, 2, 0.4);
const faces = Uint32Array.of(0, 2, 4, 2, 1, 4, 1, 3, 4, 3, 0, 4);

test("a raised thigh releases the pull towards the hip, a leg twist alone does not", () => {
  const skirt = skirtSupport(
    verts,
    weights,
    mask,
    Int32Array.of(0, 1, 2, 3, 4),
    Int32Array.of(0, 3, 6, 9),
    names,
  );
  const twist = rest();
  twist.set([0, 0, 1, 0, 0, 1, 0, 0, -1, 0, 0, 0], 16);
  const raised = rest();
  raised.set([1, 0, 0, 0, 0, 0, 1, 0, 0, -1, 0, 0], 16);
  function pull(pose, height) {
    const target = new Float32Array(15);
    target[8] = 0.27;
    skirt.support(target, pose, undefined, height);
    return skirt.shift[8] - target[8];
  }
  assert.ok(pull(twist, 1.75) > 0.01);
  assert.equal(pull(raised, 1.75), 0);
  assert.ok(pull(raised, undefined) > 0.06);
});

test("a sloping knee lifts the hem, with a bounded 3D correction at a weakly painted edge", () => {
  const points = [
    [0, 0, 0],
    [0, 1.75, 0],
  ];
  for (let i = -10; i <= 10; i++)
    for (const x of [-0.12, 0, 0.12]) {
      points.push([x, 0.612 + i * 0.018, 0.2 - i * 0.009]);
      points.push([x, 0.612 + i * 0.018, 0.06 - i * 0.009]);
    }
  const surface = new Float32Array(points.length * 12);
  for (const [i, p] of points.entries()) surface.set(p, 12 * i);
  const leg = skirtContacts(
    surface,
    [...points.keys()],
    Float32Array.from(points.flat()),
  );
  leg.build(rest(), 0);
  const point = Float32Array.of(0, 0.612, 0.18);
  leg.drape(point, 0, 0.1);
  assert.ok(point[2] > 0.19 && point[1] > 0.615);
  assert.ok(Math.hypot(point[0], point[1] - 0.612, point[2] - 0.18) < 0.01501);
});

test("a close hem clears the knee after blending, also on direct seek and replay", () => {
  const surface = new Float32Array(3 * 12);
  for (const [i, p] of [
    [0, 0, 0],
    [0, 1.75, 0],
    [0, 0.6, 0.19],
  ].entries())
    surface.set([...p, 0, 0, 1, 0, 0, 0, 1, i, 0], 12 * i);
  const body = bodyContacts(surface, Float32Array.of(0, 1));
  const motion = fabricMotion(verts, weights, mask, faces, names);
  assert.ok(motion.draped);
  const pose = rest();
  body.poseBody(pose);
  motion.advance(pose, 0, body);
  const start = motion.result.slice();
  assert.ok(0.18 + start[8] > 0.19);
  for (let frame = 0; frame < 8; frame++) {
    motion.advance(pose, 1 / 60, body);
    assert.ok(0.18 + motion.result[8] > 0.19);
    assert.deepEqual([...motion.result.slice(12)], [0, 0, 0]);
  }
  const settled = motion.result.slice();
  motion.advance(pose, 0, body);
  assert.deepEqual(motion.result, start);
  for (let frame = 0; frame < 8; frame++) motion.advance(pose, 1 / 60, body);
  assert.deepEqual(motion.result, settled);
});

test("a long common panel clears a deep knee while pins, layers and short hems stay fixed", () => {
  const surface = new Float32Array(14 * 12);
  for (const [i, p] of [
    [0, 0, 0],
    [0, 1.75, 0],
    ...[-0.14, 0, 0.14].flatMap((x) =>
      [0.07, 0.24].flatMap((z) => [0.59, 0.61].map((y) => [x, y, z])),
    ),
  ].entries())
    surface.set([...p, 0, 0, 1, 0, 0, 0, 1, i, 0], 12 * i);
  const body = bodyContacts(surface, Float32Array.of(0, 1));
  const pose = rest();
  body.poseBody(pose);
  function drape(hem, split = false, layered = false) {
    const data = new Float32Array(9 * 12);
    data.set(verts);
    data[4 * 12 + 11] = 1;
    data.set([0, hem, 0.18, 0, 0, 1, 0, 0, split ? 3 : 0, 3, 5, 0], 5 * 12);
    data.set([0, 0.9, 0.18, 0, 0, 1, 0, 0, 0, 3, 6, 0], 6 * 12);
    data.set(data.slice(24, 36), 7 * 12);
    data.set([0.11, 0.6, 0.18, 0, 0, 1, 0, 0, 0, 3, 7, 1], 8 * 12);
    const table = Float32Array.of(...weights, 0, 0.2, 1, 0.8, 2, 0);
    const guard = skinGuard(data, table, faces, undefined, names);
    guard.advance(pose, body, undefined, 0.007, layered);
    assert.deepEqual(guard.result.slice(6, 9), guard.result.slice(21, 24));
    assert.deepEqual([...guard.result.slice(24)], [0, 0, 0]);
    return guard.result[8];
  }
  assert.ok(drape(0.1) > 0.06);
  assert.equal(drape(0.55), 0);
  assert.equal(drape(0.1, true), 0);
  assert.equal(drape(0.1, false, true), 0);
});
