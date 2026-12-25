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

test("a fast hem stays on its side of a thin limb and slides along it", () => {
  const { data, table, pose } = ribbon();
  const skin = data.slice(0, 24);
  skin[12] = 0;
  skin[14] = -0.024;
  skin[17] = -1;
  const body = bodyContacts(skin, table);
  body.poseBody(pose);
  const anchor = Float32Array.of(0, 0, 0.023);
  const hem = Float32Array.of(0.012, 0, -0.069);
  body.pushOut(hem, 0, anchor);
  assert.ok(hem[2] > 0.004 && hem[2] < 0.012);
  assert.equal(hem[0], Math.fround(0.012));
  const departing = Float32Array.of(0, 0, 0.075);
  body.pushOut(departing, 0, anchor);
  assert.equal(departing[2], Math.fround(0.075));
});

test("travel follows the fitted gap across cell boundaries and stays independent of pose", () => {
  const { data, table, pose } = ribbon();
  data[0] = -0.001;
  const body = bodyContacts(data.slice(0, 12), table);
  for (const shift of [0, 1]) {
    pose[12] = shift;
    body.poseBody(pose);
    const tight = body.travelLimit(0.001, 0, 0.003);
    const loose = body.travelLimit(0.001, 0, 0.031);
    const free = body.travelLimit(0.001, 0, 0.2);
    assert.ok(tight >= 0.01 && tight < 0.02);
    assert.ok(tight < loose && loose < free);
    assert.ok(Math.abs(free - 0.105) < 1e-6);
  }
});

test("a painted panel contacts the skin between two clear corners", () => {
  const { data, table, pose } = ribbon();
  const skin = data.slice(0, 12);
  const body = bodyContacts(skin, table);
  body.poseBody(pose);
  data[0] = -0.038;
  data[12] = 0.038;
  data[24] = 0;
  data[25] = 0.09;
  const motion = fabricMotion(
    data.slice(0, 36),
    table,
    Uint8Array.of(255, 255, 0),
    Uint32Array.of(0, 1, 2),
  );
  motion.advance(pose, 0, body);
  assert.ok(motion.result[2] > 0.004 && motion.result[5] > 0.004);
  assert.deepEqual([...motion.result.slice(6)], [0, 0, 0]);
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
  for (let i = 0; i < 3; i++) assert.ok(Math.abs(touch[i] - before[i]) < 1e-6);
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

function wideHem({ width = 0.5, shared = true, named = true } = {}) {
  const vertices = new Float32Array(6 * 12);
  const table = [];
  const names = ["thigh_r", "Pelvis", "thigh_l"];
  for (const [i, [x, y, z]] of [
    [-width / 2, 0.6, 0],
    [width / 2, 0.6, 0],
    [0, 0.6, 0.18],
    [0, 0.6, -0.18],
    [0, 0.9, 0],
    [-width / 2, 0.6, 0],
  ].entries()) {
    const weights =
      x === 0 && shared
        ? [1, 0.2, 0, 0.4, 2, 0.4]
        : [1, 0.2, x < 0 ? 2 : 0, 0.8];
    vertices.set(
      [
        x,
        y,
        z,
        0,
        0,
        1,
        0,
        0,
        table.length / 2,
        weights.length / 2,
        i === 5 ? 0 : i,
        0,
      ],
      12 * i,
    );
    table.push(...weights);
  }
  const motion = fabricMotion(
    vertices,
    new Float32Array(table),
    new Uint8Array([255, 255, 255, 255, 0]),
    new Uint32Array([0, 2, 4, 2, 1, 4, 1, 3, 4, 3, 5, 4]),
    named ? names : [],
  );
  const identity = setup().pose;
  const pose = new Float32Array([...identity, ...identity, ...identity]);
  pose[13] = -0.06;
  pose[45] = 0.06;
  return { motion, pose };
}

test("a loose skirt bridges a stride on seek, resets momentum and keeps the waist fixed", () => {
  const { motion, pose } = wideHem();
  assert.ok(motion.draped);
  motion.advance(pose, 0);
  const paused = motion.result.slice();
  assert.ok(paused[1] < -0.03 && paused[4] > 0.03);
  assert.deepEqual(paused.slice(0, 3), paused.slice(15, 18));
  for (let i = 0; i < 12; i++) {
    motion.advance(pose, 1 / 60);
    assert.deepEqual([...motion.result.slice(12, 15)], [0, 0, 0]);
    assert.deepEqual(motion.result.slice(0, 3), motion.result.slice(15, 18));
  }
  assert.notDeepEqual(motion.result, paused);
  motion.advance(pose, 0);
  assert.deepEqual(motion.result, paused);
  motion.reset();
  assert.ok(motion.result.every((n) => n === 0));
  const offset = new Float32Array(18);
  for (let i = 0; i < 6; i++) offset[3 * i + 2] = 0.08;
  motion.advance(pose, 0, undefined, offset);
  assert.ok(motion.result.every((x, i) => Math.abs(x - paused[i]) < 1e-6));
});

test("a closer skirt follows quiet legs without locking a broad hem or a stride", () => {
  // Keep the body envelope away from the test band to measure the
  // effect of leg motion independently of collision projection.
  const surface = new Float32Array(24);
  for (const [i, y] of [0, 1.75].entries())
    surface.set([0, y, 0, 0, 0, 1, 0, 0, 0, 1, i, 0], i * 12);
  const body = bodyContacts(surface, Float32Array.of(1, 1));
  function offset(width, turn, stride) {
    const { motion, pose } = wideHem({ width });
    for (const k of [0, 16, 32]) {
      const angle = turn + (k === 32 ? stride : 0);
      pose[k] = pose[k + 10] = Math.cos(angle);
      pose[k + 2] = -Math.sin(angle);
      pose[k + 8] = Math.sin(angle);
    }
    body.poseBody(pose);
    motion.advance(pose, 0, body);
    assert.deepEqual([...motion.result.slice(12, 15)], [0, 0, 0]);
    return Math.hypot(...motion.result.slice(0, 3));
  }
  const still = offset(0.52, 0, 0);
  assert.ok(still > 0 && still < 0.005);
  assert.ok(Math.abs(offset(0.52, 1, 0) - still) < 1e-6);
  assert.ok(offset(0.85, 0, 0) > 0.03);
  assert.ok(offset(0.52, 0, 0.8) > 0.01);
});

test("narrow strips, independent legs and unknown rigs keep the skinned pose on seek", () => {
  for (const options of [
    { width: 0.065 },
    { shared: false },
    { named: false },
  ]) {
    const { motion, pose } = wideHem(options);
    assert.equal(motion.draped, false);
    motion.advance(pose, 0);
    assert.ok(motion.result.every((x) => x === 0));
  }
});

test("knees support a hem from inside and hands press it from outside as the actor turns", () => {
  const verts = new Float32Array(6 * 12);
  for (const [i, [x, y, z, bone]] of [
    [0, 0, 0, 0],
    [0, 1.8, 0, 0],
    [0.12, 0.702, 0.1, 0],
    [-0.12, 0.702, 0.1, 0],
    [0.45, 0.81, 0, 1],
    [-0.45, 0.81, 0, 0],
  ].entries())
    verts.set([x, y, z, 0, 0, 0, 0, 0, bone, 1, i, 0], i * 12);
  const body = bodyContacts(verts, new Float32Array([0, 1, 1, 1]));
  const identity = setup().pose;
  const pose = new Float32Array([...identity, ...identity]);
  pose[28] = -0.2;
  body.poseBody(pose);
  const drape = body.envelope(pose, 0);
  const knee = new Float32Array([0, 0.702, 0.11]);
  const hand = new Float32Array([0.26, 0.81, 0]);
  drape(knee, 0, 1);
  drape(hand, 0, 1);
  assert.ok(knee[2] > 0.12);
  assert.ok(hand[0] < 0.22 && hand[0] > 0.2);

  const turned = new Float32Array([
    0, 0, 1, 0, 0, 1, 0, 0, -1, 0, 0, 0, 4, 0.2, 3, 1,
  ]);
  pose.set(turned);
  pose.set(turned, 16);
  pose[30] -= 0.2;
  body.poseBody(pose);
  const rotated = body.envelope(pose, 0);
  const point = new Float32Array([4, 1.01, 3.26]);
  rotated(point, 0, 1);
  assert.ok(Math.abs(point[2] - 3 - hand[0]) < 1e-5);
  assert.equal(point[0], 4);
  pose[30] += 0.2;
  body.poseBody(pose);
  point[2] = 3.26;
  body.envelope(pose, 0)(point, 0, 1);
  assert.equal(point[2], Math.fround(3.26));
});

import { fabricBarrier } from "../src/movement.ts";
test("fabric stays on the outer side of a moving inner layer through a fast step, without moving pins", () => {
  const { pose } = setup();
  const layer = (z, bone) => ({
    verts: Float32Array.from([
      0,
      0,
      z,
      0,
      0,
      -1,
      0,
      0,
      0,
      1,
      0,
      0,
      0,
      0,
      z,
      0,
      0,
      -1,
      0,
      0,
      0,
      1,
      0,
      0,
      0.01,
      0,
      z,
      0,
      0,
      1,
      0,
      0,
      0,
      1,
      1,
      0,
    ]),
    table: Float32Array.of(bone, 1),
    movement: { mask: Uint8Array.of(255, 0), result: new Float32Array(9) },
    thickness: 3,
  });
  const inner = layer(0, 0),
    outer = layer(0.01, 1);
  inner.stack = Float32Array.of(0, 0, 0.002, 0, 0, 0.002, 0, 0, 0.002);
  const protect = fabricBarrier(outer, inner);
  const skin = new Float32Array([...pose, ...pose]);
  const extra = outer.movement.result;
  for (let i = 0; i < 50; i++) {
    skin[14] = 0.02 * Math.sin(i / 10);
    inner.movement.result[2] = 0.003;
    extra[2] = -0.04;
    protect(skin);
    assert.ok(0.01 + extra[2] >= skin[14] + 0.002 + 0.003 + 0.0039);
    assert.equal(extra[2], extra[5]);
    assert.equal(extra[8], 0);
  }
  extra[2] = 0.05;
  protect(skin);
  assert.ok(Math.abs(extra[2] - 0.05) < 1e-6);
  assert.equal(fabricBarrier(outer, layer(0.2, 0)), undefined);
});

test("posed thigh sections protect a loose hem beyond the nearest rest point and respect brush limits", () => {
  const { pose } = setup();
  const skin = new Float32Array([...pose, ...pose]);
  const vertex = (x, y, z, id) => [x, y, z, 0, 0, 1, 0, 0, 0, 1, id, 0];
  const inner = {
    bones: ["pelvis", "thigh_twist_01_l"],
    verts: Float32Array.from(
      [
        [-0.13, -0.1],
        [0.13, -0.1],
        [-0.13, 0.1],
        [0.13, 0.1],
      ].flatMap(([x, z], i) => vertex(x, 0.85, z, i)),
    ),
    thickness: 3,
    table: Float32Array.of(1, 1),
  };
  const mask = Uint8Array.of(255, 32, 0);
  const result = new Float32Array(9);
  const outer = {
    verts: Float32Array.from(
      [0, 1, 2].flatMap((id) => vertex(0, 0.85, 0.14, id)),
    ),
    table: Float32Array.of(0, 1),
    thickness: 3,
    movement: { mask, result },
  };
  const protect = fabricBarrier(outer, inner);
  skin[30] = 0.06;
  result[2] = -0.08;
  protect(skin);
  assert.ok(0.14 + result[2] > 0.16);
  assert.ok(Math.hypot(...result.slice(3, 6)) <= (0.105 * 32) / 255 + 1e-6);
  assert.deepEqual([...result.slice(6)], [0, 0, 0]);
  skin[30] = 0;
  result.fill(0);
  protect(skin);
  assert.ok(result.every((v) => v === 0));
});

test("two long legs attached across a waistband do not swing as one pendant", () => {
  const { pose } = setup();
  pose[5] = pose[10] = Math.cos(0.35);
  pose[6] = Math.sin(0.35);
  pose[9] = -pose[6];
  const verts = [],
    ids = [],
    mask = [];
  for (const centre of [-0.12, 0.12]) {
    for (let i = 0; i <= 24; i++) {
      const start = mask.length;
      for (const x of [centre - 0.02, centre + 0.02]) {
        verts.push(x, -0.03 * i, 0, 0, 0, 1, 0, 0, 0, 1, mask.length, 0);
        mask.push(i ? 255 : 0);
      }
      if (i) ids.push(start - 2, start - 1, start, start, start - 1, start + 1);
    }
  }
  const motion = fabricMotion(
    Float32Array.from(verts),
    Float32Array.of(0, 1),
    Uint8Array.from(mask),
    Uint32Array.from(ids),
  );
  for (let i = 0; i < 120; i++) motion.advance(pose, 1 / 60);
  for (const p of [0, 150]) {
    assert.ok(motion.result.slice(p, p + 6).every((x) => x === 0));
    assert.ok(Math.abs(motion.result[p + 149]) < 0.045, motion.result[p + 149]);
  }
});

test("world gravity separates a painted tie from a leaning torso, never the pinned knot", () => {
  const { pose } = setup();
  const c = Math.cos(0.35),
    s = Math.sin(0.35);
  pose[5] = pose[10] = c;
  pose[6] = s;
  pose[9] = -s;
  const verts = [],
    ids = [],
    values = [];
  for (let i = 0; i < 18; i++) {
    for (const x of [-0.01, 0.01]) {
      const id = values.length;
      verts.push(x, -i * 0.02, 0, 0, 0, 1, 0, 0, 0, 1, id, 0);
      values.push(Math.round((255 * i) / 17));
    }
    const j = i * 2;
    if (i) ids.push(j - 2, j - 1, j, j, j - 1, j + 1);
  }
  const v = Float32Array.from(verts),
    t = Float32Array.of(0, 1),
    mask = Uint8Array.from(values);
  const motion = fabricMotion(v, t, mask, Uint32Array.from(ids));
  const trial = (gravity) => {
    motion.reset();
    for (let i = 0; i < 150; i++)
      motion.advance(pose, 1 / 60, undefined, undefined, gravity);
    assert.deepEqual([...motion.result.subarray(0, 6)], [0, 0, 0, 0, 0, 0]);
    return motion.result.at(-1);
  };
  assert.ok(Math.abs(trial(0)) < 0.00001);
  const mild = trial(0.3);
  const full = trial(1);
  assert.ok(full > 0.04 && full > mild && mild > 0.003, [mild, full].join());
  const jacket = v.slice();
  for (let i = 2; i < v.length; i += 12) jacket[i] = 0.012;
  const protect = fabricBarrier(
    { verts: v, table: t, movement: motion, thickness: 3 },
    { verts: jacket, table: t, thickness: 3 },
    true,
  );
  protect(pose);
  assert.ok(Math.abs(motion.result.at(-1)) < 0.009);
});
test("dense fabric keeps the full draw mesh and hard pins under sampled contacts", () => {
  const size = 110;
  const data = [],
    idx = [],
    weights = [];
  for (let i = 0; i < size * size; i++) {
    const x = i % size,
      y = Math.floor(i / size);
    data.push(x * 0.001, y * 0.001, 0, 0, 0, 1, 0, 0, 0, 1, i, 0);
    weights.push(y < size - 1 ? 255 : 0);
    if (x && y) idx.push(i - size - 1, i - size, i, i - size - 1, i, i - 1);
  }
  const { pose } = setup();
  const a = fabricMotion(
    Float32Array.from(data),
    Float32Array.of(0, 1),
    Uint8Array.from(weights),
    Uint32Array.from(idx),
  );
  assert.equal(a.result.length, data.length / 4);
  assert.ok(a.contacts.filter(Boolean).length < weights.length / 5);
  for (let i = 0; i < 12; i++) {
    a.advance(pose, 1 / 30);
    a.settleContacts();
  }
  assert.ok(a.result.every(Number.isFinite));
  assert.ok(a.result.subarray(-size * 3).every((v) => v === 0));
  assert.ok(a.result[1] < 0);
});

test("a local contact spreads over a dense hem without a spike or a pull on the pins", () => {
  const size = 111,
    verts = [],
    faces = [],
    mask = [];
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const i = size * y + x;
      verts.push(x * 0.001, y * 0.001, 0, 0, 0, 1, 0, 0, 0, 1, i, 0);
      if (x && y) faces.push(i - size - 1, i - size, i, i - size - 1, i, i - 1);
      mask.push(y >= size - 4 ? 0 : y < 70 ? 255 : 96);
    }
  }
  const motion = fabricMotion(
    Float32Array.from(verts),
    Float32Array.of(0, 1),
    Uint8Array.from(mask),
    Uint32Array.from(faces),
  );
  // A local support plane moves the centre of the loose panel forward.
  for (let i = 0; i < mask.length; i++) {
    const d = Math.hypot((i % size) - 55, Math.floor(i / size) - 48);
    if (motion.contacts[i] && d < 22) motion.result[3 * i + 2] = 0.09;
  }
  motion.settleContacts();
  let slope = 0,
    peak = 0;
  for (let i = 0; i < mask.length; i++) {
    const z = motion.result[3 * i + 2];
    assert.ok(z >= 0 && z <= (mask[i] * 0.105) / 255 + 1e-8);
    if (!mask[i]) assert.equal(z, 0);
    peak = Math.max(peak, z);
    if (i % size)
      slope = Math.max(slope, Math.abs(z - motion.result[3 * i - 1]));
  }
  assert.ok(peak > 0.01, "support still moves the cloth");
  // At most half a millimetre of differential offset on a 1 mm edge.
  assert.ok(slope < 0.0005, String(slope));
});
