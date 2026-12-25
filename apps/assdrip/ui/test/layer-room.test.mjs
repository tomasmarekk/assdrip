import assert from "node:assert/strict";
import test from "node:test";
import { motionRoom } from "../src/layer-room.ts";
import { layerPressure, patchSize } from "../src/layer-pressure.ts";
import { closingPanels } from "../src/layer-closing.ts";
import { layerGuard } from "../src/layer-guard.ts";
import { bodyContacts, skinGuard } from "../src/movement.ts";

function panel(z) {
  const verts = [],
    indices = [];
  for (let y = -5; y <= 5; y++)
    for (let x = -5; x <= 5; x++) {
      const i = verts.length / 12;
      verts.push(x * 0.012, y * 0.012, z, 0, 0, 1, 0, 0, 0, 1, i, 0);
      if (x > -5 && y > -5) indices.push(i - 12, i - 11, i, i - 12, i, i - 1);
    }
  const n = verts.length / 12;
  return {
    verts: Float32Array.from(verts),
    indices: Uint32Array.from(indices),
    table: Float32Array.of(0, 1),
    stack: new Float32Array(n * 3),
    thickness: 3,
    movement: {
      mask: new Uint8Array(n).fill(88),
      result: new Float32Array(n * 3),
    },
  };
}

test("reserve uses covered free space and leaves the fitted stack intact", () => {
  const body = panel(0),
    shirt = panel(0.023),
    vest = panel(0.033),
    coat = panel(0.045);
  for (let i = 2; i < shirt.stack.length; i += 3) shirt.stack[i] = 0.002;
  const saved = shirt.stack.slice();
  const rooms = motionRoom(body.verts, [shirt, vest, coat]);
  const room = rooms.get(shirt.verts);
  assert.ok(room);
  assert.ok(rooms.get(vest.verts));
  assert.ok(!rooms.has(coat.verts));
  const center = 60 * 3;
  const dz = room.stack[center + 2] - shirt.stack[center + 2];
  assert.ok(dz < -0.005 && dz >= -0.012001);
  assert.ok(rooms.get(vest.verts).stack[center + 2] >= -0.006001);
  // Rotate +Z to +X and translate. Only the rotated displacement is
  // added to the GPU offset, with no second copy of the translation.
  const pose = Float32Array.of(0, 0, -1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 4, 7, 9, 1);
  const guard = shirt.movement.result;
  guard[center] = 0.003;
  const shown = room.render(pose, guard);
  assert.ok(Math.abs(shown[center] - dz - 0.003) < 1e-6);
  assert.ok(Math.abs(guard[center] - 0.003) < 1e-6);
  const first = shown.slice();
  assert.deepEqual(room.render(pose, guard), first);
  assert.deepEqual(shirt.stack, saved);
});

test("frozen points and collisions respect the per-point travel limit", () => {
  const shirt = panel(0.021);
  shirt.movement.mask[60] = 0;
  const room = motionRoom(panel(0).verts, [shirt, panel(0.03)]).get(
    shirt.verts,
  );
  assert.ok(room);
  assert.deepEqual(room.stack.slice(180, 183), new Float32Array(3));
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  const offset = room.render(pose, shirt.movement.result.fill(0.08));
  assert.deepEqual(offset.slice(180, 183), new Float32Array(3));
  for (let i = 0; i < offset.length; i += 3)
    assert.ok(
      Math.hypot(...offset.slice(i, i + 3)) <= (0.105 * 88) / 255 + 1e-7,
    );
});

test("bare skin, a distant coat, manual settings and painted movement stay untouched", () => {
  const body = panel(0).verts,
    shirt = panel(0.025),
    coat = panel(0.034);
  const check = (...layers) => {
    const rooms = motionRoom(body, layers);
    assert.equal(rooms.size, 0);
    assert.equal(rooms.starts.size, 0);
    assert.equal(rooms.settle, undefined);
  };
  check(shirt);
  check(panel(0.004), coat);
  check(shirt, panel(0.25));
  // Painted or rigid pieces have no unpainted skin guard.
  check({ ...shirt, movement: undefined }, coat);
  check(shirt, { ...coat, movement: undefined });
  check(shirt, { ...coat, thickness: 5 });
  const settings = { enabled: true, pushOut: true, inward: 100, outward: 100 };
  for (const custom of [
    { enabled: false },
    { pushOut: false },
    { inward: 50 },
    { outward: 0 },
    { tuckIn: true },
    { underCollar: true },
  ])
    check({ ...shirt, settings: { ...settings, ...custom } }, coat);
});

test("the final solve catches an inversion from a sliding lining next to a pinned seam", () => {
  const shirt = panel(0.021),
    coat = panel(0.03);
  coat.indices = Uint32Array.of(0, 1, 2);
  coat.verts.set([-0.02, 0, 0.03], 0);
  coat.verts.set([0.02, 0, 0.03], 12);
  coat.verts.set([0, 0.0001, 0.03], 24);
  // Two render corners on the same material point.
  coat.verts.set(coat.verts.slice(24, 36), 36);
  coat.movement.mask.fill(0);
  coat.movement.mask[2] = 88;
  const rooms = motionRoom(panel(0).verts, [shirt, coat]);
  const start = rooms.starts.get(coat.verts);
  const lining = rooms.get(shirt.verts);
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  const guard = layerGuard(coat, [{ ...shirt, stack: lining.stack }], start);
  for (let i = 1; i < shirt.movement.result.length; i += 3)
    shirt.movement.result[i] = -0.008;
  lining.render(pose, shirt.movement.result);
  guard(pose);
  const result = coat.movement.result;
  assert.ok(result[7] < -0.0001);
  assert.equal(start.before[7], 0);
  rooms.settle(pose, { support() {} });
  assert.ok(result[7] > -0.0001 && result[7] < 0);
  assert.deepEqual(result.slice(0, 6), new Float32Array(6));
  assert.deepEqual(result.slice(6, 9), result.slice(9, 12));
  assert.ok(Math.hypot(...result.slice(6, 9)) <= (0.105 * 88) / 255 + 1e-7);
  assert.equal(start.before, undefined);
});

test("a middle panel includes its own compression exactly once in the strain reference", () => {
  const shirt = panel(0.023),
    vest = panel(0.033),
    coat = panel(0.045);
  const rooms = motionRoom(panel(0).verts, [shirt, vest, coat]);
  const start = rooms.starts.get(vest.verts);
  const middle = rooms.get(vest.verts);
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  const guard = layerGuard(
    { ...vest, stack: middle.stack },
    [{ ...shirt, stack: rooms.get(shirt.verts).stack }],
    start,
  );
  const result = vest.movement.result;
  for (const z of [0.004, -0.035, 0.004]) {
    result.fill(0);
    result[182] = z;
    const expected = middle.render(pose, result).slice();
    assert.notEqual(expected[182], z);
    guard(pose);
    middle.render(pose, result);
    assert.deepEqual(start.before, expected);
    rooms.settle(pose, { support() {} });
    assert.equal(start.before, undefined);
  }
});

test("the lining yields to the current shell pose and releases when it slides away", () => {
  const shirt = panel(0.025),
    coat = panel(0.035);
  const rooms = motionRoom(panel(0).verts, [shirt, coat]);
  const room = rooms.get(shirt.verts);
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  const at = (x, z, floor = 0) => {
    for (let i = 0; i < coat.movement.result.length; i += 3) {
      coat.movement.result[i] = x;
      coat.movement.result[i + 2] = z;
    }
    const result = room.render(pose, shirt.movement.result);
    rooms.settle(pose, {
      support(world, p) {
        world[p + 2] = Math.max(floor, world[p + 2]);
      },
    });
    return result[182];
  };
  const rest = at(0, 0);
  const pressed = at(0, -0.021);
  assert.ok(pressed < rest - 0.003);
  assert.ok(0.025 + at(0, -0.021, 0.012) > 0.011);
  assert.equal(at(0.15, -0.021), rest);
  assert.equal(at(0, -0.021), pressed);
  assert.equal(at(0, 0), rest);
});

test("signed area survives a corrective push on a narrow face with a locked edge", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.02, 0, 0.03], 0);
  cloth.verts.set([0.02, 0, 0.03], 12);
  cloth.verts.set([0, 0.0001, 0.03], 24);
  cloth.movement.mask.fill(0);
  cloth.movement.mask[2] = 88;
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  layerPressure([cloth], new Map())(pose, {
    support(world, p) {
      world[p + 1] -= 0.005;
    },
  });
  const result = cloth.movement.result;
  assert.deepEqual(result.slice(0, 6), new Float32Array(6));
  assert.ok(result[7] < 0 && result[7] > -0.0001);
});

test("a closing arm and chest let the layered seam slide out of the narrowing gap", () => {
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  const contact = (slope, layered) => {
    const verts = new Float32Array(24);
    for (const [k, sign] of [
      [0, 1],
      [12, -1],
    ]) {
      verts[k] = -sign * 0.002;
      verts[k + 3] = sign * Math.sqrt(1 - slope * slope);
      verts[k + 4] = slope;
      verts[k + 9] = 1;
    }
    const body = bodyContacts(verts, Float32Array.of(0, 1));
    body.poseBody(pose);
    const point = new Float32Array(3);
    body.support(point, 0, 0.006, layered);
    return point;
  };
  const [x, y, z] = contact(0.2, true);
  assert.ok(Math.abs(x) < 1e-7 && y > 0.01 && y <= 0.012001 && z === 0);
  assert.ok(contact(0.2)[1] < 0.001);
  // Parallel opposing sides give no preferred direction for a slide.
  assert.deepEqual(contact(0, true), new Float32Array(3));
});

test("a layered body correction respects the pinned seam, UV split and travel budget", () => {
  const { verts, indices } = panel(0);
  for (let k = 0; k < verts.length; k += 12) verts[k + 9] = 2;
  verts[60 * 12 + 11] = 1;
  const corners = new Float32Array(verts.length + 24);
  corners.set(verts);
  // An unrelated material point at the same position as the pin.
  corners.set(verts.subarray(60 * 12, 62 * 12), verts.length);
  corners[verts.length + 10] = verts.length / 12;
  corners[verts.length + 11] = 0;
  const guard = skinGuard(corners, Float32Array.of(0, 0.5, 1, 0.5), indices);
  const eye = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  const pose = Float32Array.of(...eye, ...eye);
  const body = {
    support(world, p, clearance, layered) {
      if (layered) world[p] += clearance * 6;
    },
  };
  guard.advance(pose, body, undefined, 0.006, true);
  const offset = guard.result;
  assert.deepEqual(offset.slice(180, 183), new Float32Array(3));
  assert.deepEqual(offset.slice(183, 186), offset.slice(-3));
  for (const steps of [1, 2]) {
    const p = 180 + steps * 3;
    const dist = Math.hypot(...offset.slice(p, p + 3));
    assert.ok(dist > 0 && dist <= steps * 0.012 * 0.18 + 1e-7);
  }
  assert.ok(offset.at(-6) > 0.03);
  for (let i = 0; i < offset.length; i += 3)
    assert.ok(
      Math.hypot(...offset.slice(i, i + 3)) <= (0.105 * 88) / 255 + 1e-7,
    );
  // Switching the stack off must not reuse the previous contact offset.
  guard.advance(pose, body);
  assert.deepEqual(offset, new Float32Array(offset.length));
});

test("a sleeve bent onto another panel keeps the side of its fitted gap across a seek", () => {
  const shirt = panel(0.021),
    sleeve = panel(0.032);
  sleeve.table = Float32Array.of(0, 1, 1, 1);
  // One side rests over the shirt. The other lies outside every fitted
  // patch, then moves under the shirt in a single change of pose.
  for (let k = 0; k < sleeve.verts.length; k += 12) {
    if (sleeve.verts[k] > 0) {
      sleeve.verts[k + 2] += 0.1;
      sleeve.verts[k + 8] = 1;
    }
  }
  // Keep the two sides of a UV seam together and a separate pin still.
  const point = 65;
  const split = new Float32Array(sleeve.verts.length + 12);
  split.set(sleeve.verts);
  split.set(
    sleeve.verts.subarray(12 * point, 12 * point + 12),
    sleeve.verts.length,
  );
  sleeve.verts = split;
  sleeve.stack = new Float32Array(split.length / 4);
  sleeve.movement.result = new Float32Array(split.length / 4);
  sleeve.movement.mask[120] = 0;
  const rooms = motionRoom(panel(0).verts, [shirt, sleeve]);
  const lining = rooms.get(shirt.verts);
  assert.ok(lining);
  assert.equal(lining.links[patchSize * point], -1);
  const eye = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  function step(shift) {
    const pose = Float32Array.of(...eye, ...eye);
    pose[30] = shift;
    sleeve.movement.result.fill(0);
    lining.render(pose, shirt.movement.result);
    rooms.settle(pose, { support() {} });
    const offset = sleeve.movement.result;
    const sample = offset.slice(point * 3, point * 3 + 3);
    assert.deepEqual(sample, offset.slice(-3));
    assert.deepEqual(offset.slice(360, 363), new Float32Array(3));
    return sample;
  }
  const open = step(0);
  assert.deepEqual(open, new Float32Array(3));
  const contact = step(-0.115);
  assert.ok(contact[2] > 0.004 && contact[2] < 0.014);
  assert.deepEqual(step(0), open);
  assert.deepEqual(step(-0.115), contact);
});

test("closing pressure follows the joint turn, ignores a stationary guard and shares travel", () => {
  const layer = (z) => {
    const verts = new Float32Array(12);
    verts[2] = z;
    verts[9] = 1;
    return { verts, table: Float32Array.of(0, 1) };
  };
  const layers = [layer(0), layer(0.08)];
  const raw = Float32Array.of(0, 0, 0, 0.08, 0, 0);
  const world = Float32Array.of(0, 0, 0, -0.002, 0, 0);
  const pose = Float32Array.of(0, 0, -1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 4, 0, 0, 1);
  const contacts = closingPanels(layers, world, raw);
  contacts.step(pose);
  assert.deepEqual(contacts.motion, new Float32Array(6));
  raw.set(world);
  contacts.step(pose);
  assert.ok(contacts.motion[0] < -0.007 && contacts.motion[3] > 0.01);
  assert.equal(contacts.motion[5], 0);
  world[3] = 0.05;
  contacts.step(pose);
  assert.deepEqual(contacts.motion, new Float32Array(6));
});

test("a tilted skin correction cannot hide a new fold relative to the skinned panel", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.02, 0, 0.03], 0);
  cloth.verts.set([0.02, 0, 0.03], 12);
  cloth.verts.set([0, 0.0001, 0.03], 24);
  cloth.movement.mask.fill(0);
  cloth.movement.mask[2] = 88;
  const offset = cloth.movement.result;
  // The skin guard has already tilted this edge steeply out of plane.
  offset[7] = -0.00003;
  offset[8] = 0.0002;
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  layerPressure([cloth], new Map())(pose, {
    support(world, p) {
      world[p + 1] -= 0.00011;
    },
  });
  assert.ok(0.0001 + offset[7] > 0);
  assert.ok(offset[8] > 0.0001);
  assert.deepEqual(offset.slice(0, 6), new Float32Array(6));
});

test("the middle layer keeps a moving shirt under the vest across a seek", () => {
  const levels = [0.023, 0.033, 0.045];
  const layers = levels.map(panel);
  layers.forEach((layer, i) => {
    layer.table = Float32Array.of(i, 1);
  });
  const rooms = motionRoom(panel(0).verts, layers);
  const panels = layers.map((layer) => {
    const room = rooms.get(layer.verts);
    return { ...layer, room, stack: room?.stack ?? layer.stack };
  });
  const guards = panels.map((layer, i) =>
    layerGuard(layer, panels.slice(0, i), rooms.starts.get(layer.verts)),
  );
  const eye = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  const centerZ = 60 * 3 + 2;
  const step = (shift, bump) => {
    const pose = Float32Array.of(...eye, ...eye, ...eye);
    pose[14] = shift;
    for (const layer of panels) layer.movement.result.fill(0);
    // Skinning moves the shirt out. A local skin contact raises its centre further.
    panels[0].movement.result[centerZ] = bump;
    for (const [i, layer] of panels.entries()) {
      guards[i]?.(pose);
      layer.room?.render(pose, layer.movement.result);
    }
    rooms.settle(pose, { support() {} });
    return panels.map(({ room, movement }, i) => {
      const dz = (room?.result ?? movement.result)[centerZ];
      assert.ok(Math.abs(dz) <= (0.105 * movement.mask[60]) / 255 + 1e-7);
      return levels[i] + (i === 0 ? shift : 0) + dz;
    });
  };
  const rest = step(0, 0);
  const pressed = step(0.014, 0.016);
  const [shirt, vest, coat] = pressed;
  assert.ok(vest > shirt + 0.001 && coat > vest + 0.001);
  // With a larger contact, the shirt reaches the middle panel only
  // after its own correction has settled. Recheck that displayed pose.
  const loaded = step(0.014, 0.019);
  assert.ok(loaded[1] > loaded[0] + 0.0005 && loaded[2] > loaded[1] + 0.001);
  // The vest can bend over the raised shirt even when the coat limits
  // travel. Restricting all bending like stretch used to invert the gap.
  const bent = step(0.02, 0.02);
  assert.ok(bent[1] > bent[0] + 0.0005 && bent[2] > bent[1] + 0.001);
  assert.deepEqual(step(0, 0), rest);
  assert.deepEqual(step(0.014, 0.016), pressed);
  assert.deepEqual(step(0.014, 0.019), loaded);
  assert.deepEqual(step(0.02, 0.02), bent);
});

test("a loaded long edge responds to a narrow skin ridge between vertices without moving the pin", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.02, 0, 0.03], 0);
  cloth.verts.set([0.02, 0, 0.03], 12);
  cloth.verts.set([-0.02, 0.04, 0.03], 24);
  cloth.movement.mask.fill(0);
  cloth.movement.mask.fill(88, 0, 2);
  const offset = cloth.movement.result;
  const start = { before: offset.slice() };
  const settle = layerPressure(
    [cloth],
    new Map(),
    new Map([[cloth.verts, start]]),
  );
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  offset[3] = 0.006;
  settle(pose, {
    support(world, p) {
      if (Math.abs(world[p]) < 0.006 && Math.abs(world[p + 1]) < 0.001)
        world[p + 2] = Math.max(0.038, world[p + 2]);
    },
  });
  // Lift partway instead of stretching the entire triangle over a single contact.
  const lift = (offset[2] + offset[5]) * 0.5;
  assert.ok(lift > 0.002 && lift < 0.008);
  assert.ok(offset[3] - offset[0] < 0.005);
  assert.deepEqual(offset.slice(6, 9), new Float32Array(3));
});

test("the centre of a moving shell catches a ridge clear of its corners and edges", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.03, -0.02, 0.03], 0);
  cloth.verts.set([0.03, -0.02, 0.03], 12);
  cloth.verts.set([0, 0.04, 0.03], 24);
  cloth.movement.mask.fill(0, 3);
  const offset = cloth.movement.result;
  const start = {};
  const settle = layerPressure(
    [cloth],
    new Map(),
    new Map([[cloth.verts, start]]),
  );
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  function lift(z) {
    offset[2] = offset[5] = offset[8] = z;
    start.before = offset.slice();
    settle(pose, {
      support(world, p) {
        if (Math.hypot(world[p], world[p + 1]) < 0.003)
          world[p + 2] = Math.max(0.046, world[p + 2]);
      },
    });
    assert.equal(offset[2], offset[5]);
    assert.equal(offset[2], offset[8]);
    return offset[2];
  }
  const raised = lift(0.012);
  assert.ok(raised > 0.014 && raised < 0.016);
  assert.equal(lift(0), 0);
  assert.equal(lift(0.012), raised);
});

test("a lifted trim just past perpendicular recovers its winding without dropping through the skin", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.02, 0, 0.03], 0);
  cloth.verts.set([0.02, 0, 0.03], 12);
  cloth.verts.set([0, 0.0001, 0.03], 24);
  cloth.movement.mask.fill(0);
  cloth.movement.mask[2] = 88;
  const offset = cloth.movement.result;
  offset[7] = -0.000115;
  offset[8] = 0.0002;
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  layerPressure([cloth], new Map())(pose, { support() {} });
  assert.ok(0.0001 + offset[7] > 0 && offset[8] > 0.00019);
  assert.deepEqual(offset.slice(0, 6), new Float32Array(6));
});

test("conflicting area corrections cannot push a rolled hem through its supported edge", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 4, 3, 2, 4);
  cloth.verts.set([-0.02, 0.0001, 0.03], 0);
  cloth.verts.set([0.02, 0.0001, 0.03], 12);
  cloth.verts.set([-0.02, 0, 0.03], 24);
  cloth.verts.set([0.02, 0, 0.03], 36);
  cloth.verts.set([0, 0.001, 0.03], 48);
  cloth.movement.mask.fill(0);
  cloth.movement.mask[4] = 88;
  const offset = cloth.movement.result;
  // The skin has tucked the tip between two fixed edges 0.1 mm apart.
  // Restoring 13% of the lower face alone would cross the upper edge.
  offset[13] = -0.00099;
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  layerPressure([cloth], new Map())(pose, { support() {} });
  const y = cloth.verts[49] + offset[13];
  assert.ok(y > 0 && y < cloth.verts[1]);
  assert.deepEqual(offset.slice(0, 12), new Float32Array(12));
});

test("a shell can bend over a moving ridge without stretching its pinned seam", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.04, 0, 0.03], 0);
  cloth.verts.set([0.04, 0, 0.03], 12);
  cloth.verts.set([0, 0.05, 0.03], 24);
  cloth.movement.mask.fill(0);
  cloth.movement.mask[2] = 88;
  const offset = cloth.movement.result;
  const start = {};
  const settle = layerPressure(
    [cloth],
    new Map(),
    new Map([[cloth.verts, start]]),
  );
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  function step(axis) {
    offset.fill(0);
    start.before = offset.slice();
    settle(pose, {
      support(world, p) {
        if (world[p + 1] > 0.045)
          world[p + axis] = Math.max(
            axis === 2 ? 0.042 : 0.062,
            world[p + axis],
          );
      },
    });
    assert.deepEqual(offset.slice(0, 6), new Float32Array(6));
    return offset.slice(6, 9);
  }
  const bend = step(2);
  // A 13% cap on total travel used to leave this point under the ridge.
  // Bending out of plane by 9 mm only lengthens the two sides by 1%.
  assert.ok(bend[2] > 0.009 && bend[2] < 0.012);
  const stretch = step(1);
  assert.ok(
    Math.hypot(0.04, 0.05 + stretch[1]) <= 1.13001 * Math.hypot(0.04, 0.05),
  );
  assert.deepEqual(step(2), bend);
});

test("a sleeve only reserves the extra skin gap where it actually covers a lining", () => {
  const inner = panel(0.023),
    coat = panel(0.033);
  // Short sleeve ending 36 mm before the centre of the long one.
  for (let i = 0; i < inner.verts.length; i += 12) inner.verts[i] -= 0.096;
  const offset = coat.movement.result;
  const start = {};
  const settle = layerPressure(
    [inner, coat],
    new Map(),
    new Map([[coat.verts, start]]),
  );
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  function step() {
    inner.movement.result.fill(0);
    offset.fill(0);
    start.before = offset.slice();
    settle(pose, {
      support(world, p, gap) {
        if (world[p + 2] > 0.03)
          world[p + 2] = Math.max(world[p + 2], 0.026 + gap);
      },
    });
    return offset.slice();
  }
  const result = step();
  const lift = (x) => result[3 * (60 + x) + 2];
  assert.ok(lift(-5) > 0.007);
  assert.ok(lift(5) > 0.002 && lift(5) < 0.004);
  assert.ok(lift(-2) > lift(5) && lift(-2) < lift(-5));
  assert.deepEqual(step(), result);
});

function liningRoom(cloth) {
  const { result, mask } = cloth.movement;
  return {
    links: new Int32Array(mask.length * patchSize).fill(-1),
    reserve: new Float32Array(mask.length),
    result,
  };
}

test("the inner lining shares a skin ridge under the triangle without dislodging its pin", () => {
  const cloth = panel(0.03);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.03, -0.02, 0.03], 0);
  cloth.verts.set([0.03, -0.02, 0.03], 12);
  cloth.verts.set([0, 0.04, 0.03], 24);
  cloth.movement.mask.fill(0, 2);
  const room = liningRoom(cloth);
  const { result } = room;
  const settle = layerPressure([cloth], new Map([[cloth.verts, room]]));
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  function lift(z) {
    result[2] = result[5] = z;
    settle(pose, {
      support(world, p) {
        if (Math.hypot(world[p], world[p + 1]) < 0.003)
          world[p + 2] = Math.max(0.043, world[p + 2]);
      },
    });
    assert.equal(result[2], result[5]);
    assert.deepEqual(result.slice(6, 9), new Float32Array(3));
    return result[2];
  }
  const raised = lift(0.007);
  assert.ok(raised > 0.009 && raised <= 0.0111);
  assert.equal(lift(0), 0);
  assert.equal(lift(0.007), raised);
});

test("a skin displacement on the inner lining cannot become the new unstretched edge length", () => {
  const cloth = panel(0.02);
  cloth.indices = Uint32Array.of(0, 1, 2);
  cloth.verts.set([-0.02, 0, 0.02], 0);
  cloth.verts.set([0.02, 0, 0.02], 12);
  cloth.verts.set([0.02, 0.04, 0.02], 24);
  cloth.movement.mask.fill(0);
  cloth.movement.mask[1] = 88;
  const room = liningRoom(cloth);
  const { result } = room;
  const settle = layerPressure([cloth], new Map([[cloth.verts, room]]));
  const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
  result[3] = 0.012;
  settle(pose, { support() {} });
  assert.ok(result[3] < 0.01 && result[3] > 0.006);
  assert.deepEqual(result.slice(0, 3), new Float32Array(3));
  assert.deepEqual(result.slice(6, 9), new Float32Array(3));
});

test("a closing shell shares travel with its lining until the skin reserve runs out", () => {
  const shirt = panel(0.02);
  const coat = panel(0.1);
  coat.table = Float32Array.of(1, 1);
  const room = liningRoom(shirt);
  const { result } = room;
  const settle = layerPressure([shirt, coat], new Map([[shirt.verts, room]]));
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
  const pose = Float32Array.of(...identity, ...identity);
  function close(gap) {
    room.reserve.fill(gap);
    result.fill(0);
    coat.movement.result.fill(0);
    pose[30] = -0.082;
    settle(pose, { support() {} });
    return -result[182];
  }
  const retreat = close(0.024);
  assert.ok(retreat > 0.008);
  assert.ok(Math.abs(coat.movement.result[182] - retreat) < 0.001);
  assert.ok(close(0.005) < retreat / 2);
  assert.ok(close(0) === 0);
  assert.equal(close(0.024), retreat);
});
