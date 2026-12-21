import test from "node:test";
import assert from "node:assert/strict";
import { bodyContacts, fabricMotion } from "../src/movement.ts";

function setup() {
  const values = new Float32Array(48);
  for (const [i, id] of [0, 1, 1, 2].entries()) {
    values.set([1, 0, id, 0, 1, 0, 0, i, 0, 1, id, 0], i * 12);
  }
  const motion = fabricMotion(
    values,
    new Float32Array([0, 1]),
    new Uint8Array([0, 255, 128]),
  );
  const pose = new Float32Array([
    1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1,
  ]);
  return { motion, pose };
}

test("pinned points stay fixed, UV copies move together, partial masks limit travel", () => {
  const { motion, pose } = setup();
  motion.advance(pose, 1 / 60);
  pose[12] = 0.5;
  motion.advance(pose, 1 / 60);
  const a = motion.result;
  assert.deepEqual([...a.slice(0, 3)], [0, 0, 0]);
  assert.deepEqual(a.slice(3, 6), a.slice(6, 9));
  assert.ok(a[3] < -0.04 && a[4] < 0);
  assert.ok(Math.hypot(...a.slice(9, 12)) <= (0.045 * 128) / 255 + 1e-8);
  for (let i = 0; i < 180; i++) motion.advance(pose, 1 / 60);
  assert.ok(Math.abs(a[3]) < 1e-5 && a[4] < 0);
  motion.reset();
  assert.ok(a.every((x) => x === 0));
});

test("resuming after a long pause drops old momentum at all preview rates", () => {
  for (const fps of [15, 30, 60, 120, 240]) {
    const { motion, pose } = setup();
    for (let i = 0; i <= fps; i++) {
      pose[12] = Math.sin((i * 10) / fps);
      motion.advance(pose, 1 / fps);
      assert.ok(Math.hypot(...motion.result.slice(3, 6)) <= 0.045001);
    }
    pose[12] = 123;
    motion.advance(pose, 1);
    assert.ok(motion.result.every((x) => x === 0));
  }
});

function ribbon() {
  const data = new Float32Array(6 * 12);
  for (let i = 0; i < 6; i++)
    data.set(
      [
        (i % 2) * 0.01,
        -Math.floor(i / 2) * 0.05,
        0,
        0,
        0,
        1,
        0,
        0,
        i >= 4 ? 1 : 0,
        1,
        i,
        0,
      ],
      12 * i,
    );
  const pose = new Float32Array([
    1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1,
  ]);
  return {
    data,
    table: new Float32Array([0, 1, 1, 1]),
    pose: new Float32Array([...pose, ...pose]),
    mask: new Uint8Array([0, 0, 180, 180, 255, 255]),
    indices: new Uint32Array([0, 2, 1, 1, 2, 3, 2, 4, 3, 3, 4, 5]),
  };
}
test("a moving hem pulls the next row while attachment vertices remain pinned", () => {
  const { data, table, mask, indices, pose } = ribbon();
  const motion = fabricMotion(data, table, mask, indices);
  motion.advance(pose, 1 / 60);
  pose[29] = -0.02;
  for (let i = 0; i < 12; i++) motion.advance(pose, 1 / 60);
  const v = motion.result;
  assert.deepEqual([...v.slice(0, 6)], new Array(6).fill(0));
  assert.ok(v[13] > 0.008, "constrain the stretched bottom edge");
  assert.ok(v[7] < 0 && Math.abs(v[7]) < 0.009);
  assert.ok(Math.abs(v[13] - v[16]) < 0.001);
  const length = 0.05 + v[7] + 0.02 - v[13];
  assert.ok(length < 0.06);
  motion.advance(pose, -0.01);
  assert.ok(v.every((n) => n === 0));
});

test("a loose tip between sparse body samples stays above the skin", () => {
  const { data, table, pose } = ribbon();
  const patch = data.slice(0, 4 * 12);
  for (let i = 0; i < 4; ++i) {
    patch[i * 12] = (i % 2) * 0.023;
    patch[i * 12 + 1] = Math.floor(i / 2) * 0.023;
  }
  const body = bodyContacts(patch, table);
  body.poseBody(pose);
  const tip = new Float32Array([0.0115, 0.0115, -0.001]);
  body.pushOut(tip, 0);
  assert.ok(tip[2] > 0);
  const clear = new Float32Array([0, 0, 0.009]);
  body.pushOut(clear, 0);
  assert.equal(clear[2], Math.fround(0.009));
});

test("contact follows the rig, pushes outward, and resets its spatial bins", () => {
  const { data, table, pose } = ribbon();
  const body = bodyContacts(data.slice(0, 12), table);
  body.poseBody(pose);
  const point = new Float32Array([0, 0, -0.004]);
  body.pushOut(point, 0);
  assert.ok(point[2] > 0.003);
  pose[12] = 0.4;
  body.poseBody(pose);
  point[2] = -0.004;
  body.pushOut(point, 0);
  assert.ok(point[2] < 0);
  point[0] = 0.4;
  body.pushOut(point, 0);
  assert.ok(point[2] > 0.003);
});

test("an isolated contact survives smoothing across a loose panel", () => {
  const { data, table, mask, indices, pose } = ribbon();
  const body = bodyContacts(data.slice(24, 36), table);
  const motion = fabricMotion(data, table, mask, indices);
  body.poseBody(pose);
  motion.advance(pose, 1 / 60, body);
  motion.advance(pose, 1 / 60, body);
  const touch = new Float32Array([
    data[24] + motion.result[6],
    data[25] + motion.result[7],
    data[26] + motion.result[8],
  ]);
  assert.ok(touch[2] > 0.003);
  const before = touch.slice();
  body.pushOut(touch, 0);
  for (let i = 0; i < 3; i++)
    assert.ok(Math.abs(touch[i] - before[i]) < 1e-6);
  assert.deepEqual([...motion.result.slice(0, 6)], new Array(6).fill(0));
});

test("a local contact lifts the adjacent hem without splitting a short edge", () => {
  const { data, table, pose } = ribbon();
  for (let i = 0; i < 4; i++) {
    data[12 * i] = (i % 2) * 0.004;
    data[12 * i + 1] = -Math.floor(i / 2) * 0.03;
  }
  const motion = fabricMotion(
    data.slice(0, 48),
    table,
    new Uint8Array([0, 0, 255, 255]),
    new Uint32Array([0, 2, 1, 1, 2, 3]),
  );
  const contact = {
    pushOut(world, p) {
      if (p === 6) world[8] = 0.018;
    },
  };
  motion.advance(pose, 1 / 60, contact);
  motion.advance(pose, 1 / 60, contact);
  const a = motion.result;
  assert.ok(a[8] > 0.014 && a[11] > 0.009);
  const width = Math.hypot(a[6] - a[9] - 0.004, a[7] - a[10], a[8] - a[11]);
  assert.ok(width < 0.005);
  assert.deepEqual([...a.slice(0, 6)], new Array(6).fill(0));
});

test("coincident independent cuts move together even on different triangulations", () => {
  const { data, table, mask, indices, pose } = ribbon();
  const cut = new Float32Array([...data, ...data.slice(24)]);
  for (let i = 6; i < 10; i++) cut[i * 12 + 10] = i;
  const motion = fabricMotion(
    cut,
    table,
    new Uint8Array([...mask, 180, 180, 255, 255]),
    new Uint32Array([...indices, 6, 7, 9, 6, 9, 8]),
  );
  motion.advance(pose, 1 / 60);
  for (let i = 0; i < 100; i++) {
    pose[28] = 0.03 * Math.sin(i / 8);
    motion.advance(pose, 1 / 60);
    const v = motion.result;
    for (let j = 6; j < 18; j++) assert.ok(Math.abs(v[j] - v[j + 12]) < 1e-6);
  }
});
