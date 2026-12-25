import test from "node:test";
import assert from "node:assert/strict";
import { bodyContacts, skinGuard } from "../src/movement.ts";

const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

function sleeve({
  joint = "upperarm_r",
  gap = 0.03,
  freeze = 0,
  flip = -1,
  size = 0.005,
  rows = 4,
  anchored = true,
} = {}) {
  const names = ["spine_03", joint];
  const shoulder = bodyContacts(
    Float32Array.of(
      0,
      0,
      -gap,
      0,
      0.4,
      0.916515,
      0,
      0,
      0,
      1,
      0,
      0,
      0,
      0,
      gap,
      0,
      0.4,
      flip * 0.916515,
      0,
      0,
      1,
      1,
      1,
      0,
    ),
    Float32Array.of(0, 1, 1, 1),
  );
  const point = (x, y, n, pin = 0) => [x, y, 0, 0, 0, 1, 0, 0, 0, 2, n, pin];
  const strip = [],
    triangles = [];
  for (let y = 0; y < rows; y++) {
    for (let x = 0; x < rows; x++) {
      const n = y * rows + x;
      strip.push(
        ...point((x - 1) * size, (y - 1) * size, n, n === 2 ? freeze : 0),
      );
      if (x && y)
        triangles.push(n - 1, n - rows - 1, n, n - rows - 1, n - rows, n);
    }
  }
  const seam = rows + 1;
  triangles[2] = rows * rows;
  const anchor = point(0, (rows - 1) * size, rows * rows + 1);
  anchor[2] = 0.009;
  if (anchored) {
    anchor[8] = 2;
    anchor[9] = 1;
  }
  triangles.push(rows * (rows - 1), rows * (rows - 1) + 1, rows * rows + 1);
  const cloth = Float32Array.of(...strip, ...point(0, 0, seam), ...anchor);
  const guard = skinGuard(
    cloth,
    Float32Array.of(0, 0.5, 1, 0.5, 1, 1),
    Uint32Array.from(triangles),
    undefined,
    names,
  );
  return function run(close = true, layered = false, clearance = 0.007) {
    const pose = Float32Array.of(...identity, ...identity);
    if (close) {
      pose[14] = gap - 0.0025;
      pose[30] = -pose[14];
    }
    shoulder.poseBody(pose);
    guard.advance(pose, shoulder, undefined, clearance, layered);
    return guard.result.slice();
  };
}

test("a closing shoulder moves the sleeve seam out of the fold without separating its UV copies", () => {
  const pose = sleeve();
  const closed = pose();
  assert.ok(closed[16] > 0.005 && closed[16] < 0.012);
  assert.deepEqual(closed.slice(15, 18), closed.slice(48, 51));
  // Both walls lean away from the seam with increasing height.
  // Check normal distances, including the offset of the moving seam.
  for (const sign of [-1, 1]) {
    const distance = 0.4 * closed[16] + 0.916515 * (0.0025 + sign * closed[17]);
    assert.ok(distance > 0.0025);
  }
  assert.ok(Math.abs(closed[19] - closed[16]) < 0.0025);
  assert.deepEqual(pose(false), new Float32Array(54));
  assert.deepEqual(pose(), closed);
});
test("a pre-existing crease, a passing wrist and a loose sleeve preserve the normal skin response", () => {
  const hand = sleeve({ joint: "hand_r" });
  for (const gap of [0.0025, 0.044])
    assert.deepEqual(sleeve({ gap })(), sleeve({ gap, joint: "hand_r" })());
  const close = sleeve();
  assert.deepEqual(close(true, true), hand(true, true));
  assert.deepEqual(close(true, false, 0.002), hand(true, false, 0.002));
  assert.deepEqual(close(true, false, 0.012), hand(true, false, 0.012));
  assert.deepEqual(
    sleeve({ flip: 1 })(),
    sleeve({ flip: 1, joint: "hand_r" })(),
  );
});
test("the sleeve fold keeps painted anchors and coarse unsupported edges intact", () => {
  assert.deepEqual(
    sleeve({ rows: 3 })(),
    sleeve({ rows: 3, joint: "hand_r" })(),
  );
  const pin = sleeve({ freeze: 1 })();
  assert.deepEqual(pin.slice(6, 9), new Float32Array(3));
  assert.deepEqual(
    sleeve({ anchored: false })(),
    sleeve({ anchored: false, joint: "hand_r" })(),
  );
  assert.deepEqual(
    sleeve({ size: 0.025 })(),
    sleeve({ size: 0.025, joint: "hand_r" })(),
  );
});

test("a sampled sleeve keeps skin support where the arm overlaps the chest beyond its slide", () => {
  const body = bodyContacts(
    Float32Array.of(
      0,
      0,
      -0.03,
      0,
      0.4,
      0.916515,
      0,
      0,
      0,
      1,
      0,
      0,
      0,
      0,
      0.03,
      0,
      0.4,
      -0.916515,
      0,
      0,
      1,
      1,
      1,
      0,
    ),
    Float32Array.of(0, 1, 1, 1),
  );
  const zone = body.shoulderSamples(Int8Array.of(-1, 1));
  const pose = Float32Array.of(...identity, ...identity);
  pose[14] = 0.034;
  pose[30] = -pose[14];
  body.poseBody(pose);
  const supported = new Float32Array(3);
  body.support(supported, 0, 0.007);
  assert.ok(Math.abs(supported[2]) > 0.005);
  const sampled = new Float32Array(3);
  body.support(sampled, 0, 0.007, false, zone, 0.002);
  assert.deepEqual(sampled, supported);
  // A shallower pinch leaves room to move both sides away from the seam.
  pose[14] = 0.031;
  pose[30] = -pose[14];
  body.poseBody(pose);
  sampled.fill(0);
  assert.equal(body.support(sampled, 0, 0.007, false, zone, 0.002), true);
  assert.ok(sampled[1] > 0 && sampled[1] < 0.0021);
});
