import assert from "node:assert/strict";
import test from "node:test";
import { motionRoom } from "../src/layer-room.ts";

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
  const check = (...layers) => assert.equal(motionRoom(body, layers).size, 0);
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
