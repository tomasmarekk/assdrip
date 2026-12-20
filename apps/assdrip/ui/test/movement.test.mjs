import test from "node:test";
import assert from "node:assert/strict";
import { fabricMotion } from "../src/movement.ts";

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
