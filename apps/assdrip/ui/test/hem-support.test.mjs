import assert from "node:assert/strict";
import test from "node:test";
import { skirtContacts, skirtSupport } from "../src/drape.ts";
import { bodyContacts, fabricMotion } from "../src/movement.ts";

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
