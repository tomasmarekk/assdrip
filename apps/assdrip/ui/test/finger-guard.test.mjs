import test from "node:test";
import assert from "node:assert/strict";
import { bodyContacts, skinGuard } from "../src/movement.ts";

const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

test("a dense glove distinguishes the opposed fingertip and follows the next pose", () => {
  // Both skin points are in one 13 mm voxel. Only the second surface
  // faces the nearby glove. Its initial clearance is already 8 mm.
  const body = bodyContacts(
    Float32Array.of(
      0.001,
      0,
      0.005,
      0,
      0,
      1,
      0,
      0,
      0,
      1,
      0,
      0,
      0.011,
      0,
      0.009,
      0,
      0,
      -1,
      0,
      0,
      1,
      1,
      1,
      0,
    ),
    Float32Array.of(0, 1, 1, 1),
  );
  const pose = Float32Array.of(...identity, ...identity);
  const bytes = body.bytes;
  const n = 24001;
  const cloth = new Float32Array((n + 1) * 12);
  for (let i = 0; i < n; i++) {
    const x = 0.0105 + (i % 160) * 0.000005;
    const y = Math.floor(i / 160) * 0.000005;
    cloth.set([x, y, 0.001, 0, 0, -1, 0, 0, 0, 2, i, 0], i * 12);
  }
  cloth.copyWithin(12 * n, 0, 12);
  const sample = (name) =>
    skinGuard(
      cloth,
      Float32Array.of(0, 0.95, 1, 0.05),
      Uint32Array.of(n, 1, 160),
      undefined,
      [name, "index_01_r"],
    );
  body.poseBody(pose);
  const jacket = sample("spine_03");
  jacket.advance(pose, body);
  assert.ok(jacket.result[2] > 0.001);
  assert.equal(bytes, body.bytes);

  const glove = sample("hand_r");
  glove.advance(pose, body);
  assert.ok(glove.result.every((x) => x === 0));
  const fine = body.bytes;
  assert.ok(fine > bytes);
  pose[30] = -0.01;
  body.poseBody(pose);
  glove.advance(pose, body);
  assert.ok(glove.result[2] < -0.001);
  assert.equal(glove.result[2], glove.result[3 * n + 2]);
  assert.equal(fine, body.bytes);
  pose[30] = 0;
  body.poseBody(pose);
  glove.advance(pose, body);
  assert.ok(glove.result.every((x) => x === 0));
  jacket.advance(pose, body);
  assert.ok(jacket.result[2] > 0.001);
});
