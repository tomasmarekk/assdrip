import test from "node:test";
import assert from "node:assert/strict";
import { layerPressure } from "../src/layer-pressure.ts";
import {
  bodyContacts,
  cotton,
  fabricMotion,
  skinGuard,
} from "../src/movement.ts";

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
const weights = Float32Array.of(0, 0.6, 1, 0.4);
const vertex = (x, y, z, id, frozen = 0) => [
  x,
  y,
  z,
  0,
  0,
  1,
  0,
  0,
  0,
  2,
  id,
  frozen,
];

function swing(fps, tuning = {}) {
  const points = [],
    indices = [],
    mask = [];
  for (let i = 0; i < 16; ++i) {
    const a = i * 2;
    for (let j = 0; j < 2; j++) {
      points.push(...vertex(0.04 * j, -0.02 * i, 0, a + j));
      mask.push(i ? 255 : 0);
    }
    if (i) indices.push(a - 2, a - 1, a, a, a - 1, a + 1);
  }
  const motion = fabricMotion(
    Float32Array.from(points),
    weights,
    Uint8Array.from(mask),
    Uint32Array.from(indices),
  );
  const pose = Float32Array.from([...identity, ...identity]);
  const samples = [];
  let peak = 0,
    residual = 0;
  for (let i = 0; i <= fps; i++) {
    const now = i / fps;
    pose[14] = pose[30] =
      now < 0.4 ? 0.04 * Math.sin(now * 2.5 * Math.PI) ** 2 : 0;
    motion.advance(pose, 1 / fps, undefined, undefined, 1, false, {
      ...cotton,
      ...tuning,
    });
    const z = motion.result.at(-1);
    assert.ok(motion.result.subarray(0, 6).every((x) => x === 0));
    peak = Math.max(peak, Math.abs(z));
    if (now >= 0.6) residual = Math.max(residual, Math.abs(z));
    if (i % (fps / 5) === 0) samples.push(z);
  }
  return { samples, peak, residual };
}

test("the same pulse at 15–240 fps agrees within 1.5 mm at common times", () => {
  const { samples } = swing(120);
  assert.ok(samples[1] < -0.015 && samples[2] > 0.02);
  for (const rate of [15, 30, 60, 240]) {
    const actual = swing(rate).samples;
    for (let i = 0; i < actual.length; i++) {
      assert.ok(Math.abs(samples[i] - actual[i]) < 0.0015);
    }
  }
});

test("fabric controls change trailing motion, stiffness and settling independently", () => {
  assert.ok(swing(60, { inertia: 0 }).peak < 1e-6);
  assert.ok(
    swing(60, { stiffness: 100 }).peak < 0.6 * swing(60, { stiffness: 0 }).peak,
  );
  assert.ok(
    swing(60, { damping: 100 }).residual <
      0.25 * swing(60, { damping: 0 }).residual,
  );
});

test("a step behind an inset sample still projects toward the outer surface", () => {
  const body = bodyContacts(Float32Array.from(vertex(0, 0, 0, 0)), weights);
  const pose = Float32Array.from([...identity, ...identity]);
  body.poseBody(pose);
  for (const z of [-0.017, -0.021]) {
    const tip = Float32Array.of(0, 0, z);
    body.pushOut(tip, 0);
    assert.ok(tip[2] > 0.002);
  }
});

test("the closer skin wins even when a more distant inset sphere overlaps it", () => {
  const body = bodyContacts(
    Float32Array.from([...vertex(0, 0, 0, 0), ...vertex(0, 0, 0.022, 1)]),
    weights,
  );
  const pose = Float32Array.from([...identity, ...identity]);
  body.poseBody(pose);
  const tip = Float32Array.of(0, 0.012, 0.006);
  body.support(tip, 0);
  assert.ok(Math.abs(tip[2] - 0.007) < 1e-6);
});

test("a closing arm shares the narrow gap with the torso", () => {
  const arm = vertex(0, 0, 0.0025, 1);
  arm[5] = -1;
  const body = bodyContacts(
    Float32Array.from([...vertex(0, 0, -0.0025, 0), ...arm]),
    weights,
  );
  body.poseBody(Float32Array.from([...identity, ...identity]));
  for (const z of [-0.001, 0.001]) {
    const point = Float32Array.of(0, 0, z);
    body.support(point, 0);
    assert.ok(Math.abs(point[2]) < 1e-6);
  }
});

test("the back of a hand cannot pull a clear garment through the palm", () => {
  const palm = vertex(0, 0, 0.012, 0);
  palm[5] = -1;
  const body = bodyContacts(
    Float32Array.from([...palm, ...vertex(0, 0, 0.034, 1)]),
    weights,
  );
  body.poseBody(Float32Array.from([...identity, ...identity]));
  const tip = Float32Array.of(0, 0, 0);
  body.support(tip, 0);
  assert.equal(tip[2], 0);
  tip[2] = 0.031;
  body.support(tip, 0);
  assert.ok(tip[2] > 0.034);
});

test("a seek clears a painted panel immediately and preserves the pinned row", () => {
  const cloth = Float32Array.from([
    ...vertex(0, 0.05, 0, 0),
    ...vertex(0.01, 0.05, 0, 1),
    ...vertex(0, 0, -0.003, 2),
    ...vertex(0.01, 0, -0.003, 3),
  ]);
  const body = bodyContacts(Float32Array.from(vertex(0, 0, 0, 0)), weights);
  const pose = Float32Array.from([...identity, ...identity]);
  const motion = fabricMotion(
    cloth,
    weights,
    Uint8Array.of(0, 0, 255, 255),
    Uint32Array.of(0, 2, 1, 1, 2, 3),
  );
  body.poseBody(pose);
  motion.advance(pose, 0, body);
  assert.ok(motion.result[8] > 0.003 && motion.result[11] > 0.003);
  assert.ok(motion.result.subarray(0, 6).every((v) => v === 0));
  const paused = motion.result.slice();
  for (let i = 0; i < 10; i++) motion.advance(pose, 1 / 60, body);
  motion.advance(pose, 0, body);
  assert.deepEqual(motion.result, paused);
});

test("skinning preview samples the inside of a long edge, follows spacing and leaves rigid mounts alone", () => {
  const cloth = Float32Array.from([
    ...vertex(-0.04, 0, -0.004, 0),
    ...vertex(0.04, 0, -0.004, 1),
    ...vertex(0, 0.06, 0, 2, 1),
    ...vertex(-0.04, 0, -0.004, 0),
  ]);
  const indices = Uint32Array.of(0, 1, 2);
  const body = bodyContacts(Float32Array.from(vertex(0, 0, 0, 0)), weights);
  const pose = Float32Array.from([...identity, ...identity]);
  const seed = cloth.slice();
  const guard = skinGuard(cloth, weights, indices);
  body.poseBody(pose);
  guard.advance(pose, body);
  assert.ok(guard.result[2] + guard.result[5] > 0.008);
  assert.deepEqual(guard.result.slice(0, 3), guard.result.slice(9));
  assert.ok(guard.result.slice(6, 9).every((x) => x === 0));
  assert.deepEqual(cloth, seed);
  const stack = Float32Array.from(guard.result, (_, i) =>
    i % 3 === 2 ? 0.024 : 0,
  );
  guard.advance(pose, body, stack);
  assert.ok(guard.result.every((x) => Math.abs(x) < 1e-7));
  for (let i = 9; i < cloth.length; i += 12) cloth[i] = 1;
  assert.equal(skinGuard(cloth, Float32Array.of(0, 1), indices), undefined);
});

test("a detached rigid helmet keeps its head transform inside a flexible outfit", () => {
  const head = (x, y, id) => {
    const p = vertex(x, y, -0.003, id);
    p[8] = 2;
    p[9] = 1;
    return p;
  };
  const cloth = Float32Array.from([
    ...vertex(-0.005, 0, -0.003, 0),
    ...vertex(0.005, 0, -0.003, 1),
    ...vertex(0, -0.01, -0.003, 2),
    ...head(-0.005, 0.04, 3),
    ...head(0.005, 0.04, 4),
    ...head(0, 0.05, 5),
  ]);
  const indices = [0, 1, 2, 3, 4, 5];
  const table = Float32Array.of(...weights, 1, 1);
  const pose = Float32Array.of(...identity, ...identity);
  const body = bodyContacts(
    Float32Array.of(...vertex(0, 0, 0, 0), ...vertex(0, 0.04, 0, 1)),
    weights,
  );
  body.poseBody(pose);
  function sample(triangles, bone = "head") {
    const guard = skinGuard(
      cloth,
      table,
      Uint32Array.from(triangles),
      undefined,
      ["neck_02", bone],
    );
    guard.advance(pose, body);
    assert.ok(guard.result[2] > 0);
    return guard;
  }
  const helmet = sample(indices);
  assert.ok(helmet.result.slice(9).every((x) => x === 0));
  assert.deepEqual([...helmet.mask], [88, 88, 88, 0, 0, 0]);
  const suit = {
    verts: cloth,
    indices: Uint32Array.from(indices),
    table,
    thickness: 3,
    movement: helmet,
  };
  const before = helmet.result[2];
  layerPressure([suit], new Map())(pose, {
    support(world, p) {
      world[p + 2] += 0.003;
    },
  });
  assert.ok(helmet.result[2] > before);
  assert.ok(helmet.result.slice(9).every((x) => x === 0));
  // The same mesh must still get support if a face joins it to the
  // collar, if it follows a different joint or if a rim point blends.
  assert.ok(sample([...indices, 0, 1, 3]).result[11] > 0);
  assert.ok(sample(indices, "neck_01").result[11] > 0);
  cloth.set(vertex(0.005, 0.04, -0.003, 4), 4 * 12);
  assert.ok(sample(indices).result[11] > 0);
});

test("opposing fingers move the glove without splitting a 30 micron bevel", () => {
  const pose = Float32Array.from([...identity, ...identity]);
  const finger = vertex(0.002, 0, -0.002, 1);
  finger[5] = -1;
  const body = bodyContacts(
    Float32Array.from([...vertex(-0.002, 0, 0.002, 0), ...finger]),
    weights,
  );
  body.poseBody(pose);
  const edge = 0.00003;
  const cloth = Float32Array.from([
    ...vertex(-edge / 2, 0, 0, 0),
    ...vertex(edge / 2, 0, 0, 1),
    ...vertex(0.012, 0.003, 0, 2),
    ...vertex(-0.012, 0.003, 0, 3),
    ...vertex(-edge / 2, 0, 0, 0),
  ]);
  const indices = Uint32Array.of(0, 1, 2, 4, 2, 3);
  const sample = (names) => {
    const guard = skinGuard(cloth, weights, indices, undefined, names);
    guard.advance(pose, body);
    return guard.result;
  };
  const result = sample(["hand_r", "index_01_r"]);
  assert.ok(result[8] < -0.002 && result[11] > 0.002);
  assert.ok(Math.abs(result[2] - result[5]) < edge);
  assert.deepEqual(result.slice(0, 3), result.slice(12));
  // A stray finger weight must not switch a jacket to the hand field.
  assert.deepEqual(sample(["spine_03", "index_01_r"]), sample());
});

test("a corrective wrist keeps a finger bevel closed beside a pinned trim", () => {
  const pose = Float32Array.from([...identity, ...identity]);
  const edge = 0.000325;
  const cloth = Float32Array.from([
    ...vertex(-edge / 2, 0, 0, 0),
    ...vertex(edge / 2, 0, 0, 1),
    ...vertex(edge, edge, 0, 2),
    ...vertex(0.014, 0.001, 0, 3, 1),
    ...vertex(-edge / 2, 0, 0, 0),
  ]);
  const sample = (names) => {
    const guard = skinGuard(
      cloth,
      weights,
      Uint32Array.of(0, 1, 2, 1, 2, 3),
      undefined,
      names,
    );
    guard.advance(pose, {
      support(world, p) {
        world[p + 2] = Math.max(world[p + 2], world[p] < 0 ? 0.01 : 0.003);
      },
    });
    return guard.result;
  };
  for (const side of ["r", "l"]) {
    for (const bone of ["wrist_inner_", "wrist_outer_"]) {
      const bent = sample([bone + side, "ring_01_" + side]);
      assert.ok(bent[2] > 0.002 && bent[5] > 0.002);
      const length = Math.hypot(
        edge + bent[3] - bent[0],
        bent[4] - bent[1],
        bent[5] - bent[2],
      );
      assert.ok(length < 1.6 * edge);
      assert.deepEqual(bent.slice(0, 3), bent.slice(12));
      assert.ok(bent.slice(9, 12).every((v) => v === 0));
    }
  }
  assert.deepEqual(sample(["wrist_outer_l", "lowerarm_l"]), sample());
});

test("dense skinning preview spreads a local correction while preserving frozen vertices", () => {
  const size = 160;
  const cloth = new Float32Array(size * size * 12);
  const indices = [];
  for (let i = 0; i < size * size; i++) {
    const x = i % size,
      y = Math.floor(i / size);
    cloth.set(
      vertex(x / 1000, y / 1000, -0.003, i, x === 80 && y === 80 ? 1 : 0),
      i * 12,
    );
    if (x && y) indices.push(i - size - 1, i - size, i, i - size - 1, i, i - 1);
  }
  const guard = skinGuard(cloth, weights, Uint32Array.from(indices));
  const body = bodyContacts(
    Float32Array.from(vertex(0.08, 0.08, 0, 0)),
    weights,
  );
  const pose = Float32Array.from([...identity, ...identity]);
  body.poseBody(pose);
  guard.advance(pose, body);
  const centre = 3 * (80 * size + 80) + 2;
  assert.equal(guard.result[centre], 0);
  assert.ok(guard.result[centre + 3] > 0.003);
  assert.equal(guard.result[2], 0);
  assert.ok(guard.result.every(Number.isFinite));
  const outer = guard.result[centre + 3];
  guard.advance(pose, body, undefined, 0.003);
  assert.ok(guard.result[centre + 3] < outer);
});

test("reduced contact rendering preserves hidden supports, split corners and frozen vertices", () => {
  const size = 160,
    n = size * size,
    mid = 80 * size + 80;
  const cloth = new Float32Array((n + 1) * 12);
  for (let i = 0; i < n; i++) {
    // The topological identities are sparse and in reverse order.
    cloth.set(
      vertex(
        (i % size) / 1000,
        Math.floor(i / size) / 1000,
        -0.003,
        2 * (n - i),
        i === mid ? 1 : 0,
      ),
      12 * i,
    );
  }
  cloth.set(cloth.subarray(12 * (mid + 1), 12 * (mid + 2)), n * 12);
  const guard = skinGuard(
    cloth,
    weights,
    Uint32Array.of(mid - 2, mid + 1, mid + 2),
  );
  const body = bodyContacts(
    Float32Array.from(vertex(0.08, 0.08, 0, 0)),
    weights,
  );
  const pose = Float32Array.from([...identity, ...identity]);
  body.poseBody(pose);
  guard.advance(pose, body);
  const ref = guard.result.slice();
  assert.ok(ref[n * 3 + 2] > 0.003);
  const first = Uint32Array.of(mid, mid + 1, n);
  const second = Uint32Array.of(mid - 1, n, mid - 2);
  for (const draw of [first, first, second]) {
    guard.result.fill(99);
    guard.advance(pose, body, undefined, 0.007, false, draw);
    for (const k of draw)
      assert.deepEqual(
        guard.result.slice(k * 3, k * 3 + 3),
        ref.slice(k * 3, k * 3 + 3),
      );
    assert.equal(guard.result[0], 99);
  }
  guard.advance(pose, body);
  assert.deepEqual(guard.result, ref);
  guard.result.fill(99);
  guard.advance(pose, body, undefined, 0.007, true, first);
  assert.deepEqual(guard.result, ref);
});

test("a wide horizontal boot cap cannot drag its clear rim through the ankle", () => {
  const cloth = Float32Array.from([
    ...vertex(-0.055, 0, -0.003, 0),
    ...vertex(0.055, 0, -0.003, 1),
    ...vertex(0, 0.002, 0.09, 2),
  ]);
  const pose = Float32Array.from([...identity, ...identity]);
  const body = bodyContacts(Float32Array.from(vertex(0, 0, 0, 0)), weights);
  body.poseBody(pose);
  const sample = () => {
    const guard = skinGuard(cloth, weights, Uint32Array.of(0, 1, 2));
    guard.advance(pose, body);
    return guard.result;
  };
  assert.ok(sample().every((x) => x === 0));
  // An upright side panel with the same long edge still gets support.
  cloth[25] = 0.09;
  assert.ok(sample()[2] > 0);
});

test("a torso-spanning diagonal cannot pull clear endpoints through the waist", () => {
  const cloth = Float32Array.from([
    ...vertex(-0.12, 0, -0.003, 0),
    ...vertex(0.12, 0, -0.003, 1),
    ...vertex(0, 0.2, 0, 2),
  ]);
  const guard = skinGuard(cloth, weights, Uint32Array.of(0, 1, 2));
  const body = bodyContacts(Float32Array.from(vertex(0, 0, 0, 0)), weights);
  const pose = Float32Array.from([...identity, ...identity]);
  body.poseBody(pose);
  guard.advance(pose, body);
  assert.ok(guard.result.every((x) => x === 0));
});

test("a dense painted panel follows a split pose without a spring kick on seek", () => {
  const size = 96;
  const points = [],
    indices = [];
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const i = y * size + x;
      const v = vertex((x - 48) * 0.006, y * 0.006, 0, i);
      v[8] = x < 48 ? 0 : 1;
      v[9] = 1;
      points.push(...v);
      if (x && y)
        indices.push(i - size - 1, i - size, i - 1, i - 1, i - size, i);
    }
  }
  const bones = Float32Array.of(0, 1, 1, 1);
  const pose = Float32Array.from([...identity, ...identity]);
  const body = bodyContacts(Float32Array.from(vertex(0, 0, -1, 0)), bones);
  const mask = new Uint8Array(size * size).fill(255);
  const pin = (size - 1) * size;
  mask.fill(0, pin);
  const cloth = fabricMotion(
    Float32Array.from(points),
    bones,
    mask,
    Uint32Array.from(indices),
  );
  assert.ok(cloth.contacts);
  // A bind-pose link spanning the two joints used to pull the hem by
  // more than 10 mm on a still frame with gravity turned off.
  for (const delta of [0.1, 0, 0.1]) {
    pose[28] = delta;
    body.poseBody(pose);
    cloth.advance(pose, 0, body, undefined, 0);
    assert.ok(cloth.result.every((x) => Math.abs(x) < 0.0001));
    cloth.advance(pose, 1 / 30, body, undefined, 1);
    assert.ok(cloth.result.some((x) => x < -0.0001));
    assert.ok(cloth.result.subarray(3 * pin).every((x) => x === 0));
  }
});
