import test from "node:test";
import assert from "node:assert/strict";
import { fabricMap } from "../src/movement.ts";
import { panelPairs } from "../src/lining.ts";

const pose = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);

function hem(weights = [255, 255, 255, 255], facing = -1) {
  const mesh = Float32Array.of(
    0,
    0,
    0,
    0.03,
    0,
    0,
    0,
    0.03,
    0,
    0.009,
    0.009,
    -0.003,
  );
  const corners = Float32Array.from(
    [...weights.keys()].flatMap((id) => [
      ...mesh.subarray(3 * id, 3 * id + 3),
      0,
      0,
      id === 3 ? facing : 1,
      0,
      0,
      0,
      1,
      id,
      0,
    ]),
  );
  const mask = Uint8Array.from(weights);
  const pairs = panelPairs(
    corners,
    Int32Array.of(0, 1, 2, 3),
    Int32Array.from(
      [0, 1, 2, 3].filter((id) => mask[id]),
      (id) => 3 * id,
    ),
    Uint32Array.of(0, 1, 2),
    mask,
  );
  const extra = new Float32Array(mesh.length);
  const correct = () =>
    pairs.correct(extra, mesh, new Float32Array(mesh.length));
  return { mesh, corners, mask, pairs, extra, correct };
}

test("loose outer panels support a crossing lining in the posed frame only", () => {
  const { mesh, extra, correct } = hem();
  correct();
  assert.ok(extra.every((v) => v === 0));
  // Rotate 90 degrees about Y. Move the lining through the triangle
  // along its new normal. All three corners must rise together.
  for (let i = 0; i < mesh.length; i += 3) {
    [mesh[i], mesh[i + 2]] = [mesh[i + 2], -mesh[i]];
  }
  mesh[9] = 0.0006;
  correct();
  assert.ok(extra[0] > 0.0006 && extra[0] <= 0.002);
  assert.equal(extra[0], extra[3]);
  assert.equal(extra[0], extra[6]);
  assert.equal(extra[9], 0);
  assert.equal(extra[2], 0);
  // A sliding fold beyond the same face is no longer a contact.
  extra.fill(0);
  mesh[10] = 0.06;
  correct();
  assert.ok(extra.every((v) => v === 0));
});

test("lining support respects pins, orientation and painted travel limits", () => {
  assert.equal(hem([255, 0, 255, 255]).pairs, undefined);
  assert.equal(hem([255, 255, 255, 0]).pairs, undefined);
  assert.equal(hem(undefined, 1).pairs, undefined);
  const { mesh, extra, correct } = hem([1, 1, 1, 255]);
  mesh[11] = 0.003;
  correct();
  assert.ok(extra[2] > 0 && extra[2] <= 0.105 / 255 + 1e-8);
});

test("editing a painted map defers the solver and keeps one render buffer per revision", () => {
  const { corners, mask } = hem();
  assert.throws(
    () => fabricMap(corners, mask.subarray(0, 2)),
    /does not match/,
  );
  const map = fabricMap(corners, mask);
  const bytes = map.bytes;
  assert.equal(map.current, undefined);
  assert.equal(map.result.length, corners.length / 4);
  const table = Float32Array.of(0, 1);
  const indices = Uint32Array.of(0, 1, 2);
  const solver = map.prepare(table, indices);
  assert.ok(map.bytes > bytes);
  assert.equal(map.result, solver.result);
  assert.equal(map.prepare(table, indices), solver);
  solver.advance(pose, 1 / 30);
  solver.advance(pose, 1 / 30);
  assert.ok(map.result.some((v) => v !== 0));
  const fresh = fabricMap(corners, mask.slice());
  assert.equal(fresh.current, undefined);
  assert.ok(fresh.result.every((v) => v === 0));
});

test("deferring dense transfer to the last contact preserves the complete result and pins", () => {
  const verts = [],
    triangles = [],
    mask = [];
  for (let y = 0; y < 92; y++)
    for (let x = 0; x < 100; x++) {
      const i = mask.length;
      verts.push(x * 0.003, y * 0.003, 0, 0, 0, 1, 0, 0, 0, 1, i, 0);
      mask.push(y < 90 ? 235 : 0);
      if (x && y) triangles.push(i - 101, i - 100, i, i - 101, i, i - 1);
    }
  function solve(partial) {
    const map = fabricMap(Float32Array.from(verts), Uint8Array.from(mask));
    const solver = map.prepare(
      Float32Array.of(0, 1),
      Uint32Array.from(triangles),
    );
    assert.ok(solver.contacts);
    for (let i = 0; i < 6; i++) {
      solver.advance(pose, 1 / 30, undefined, undefined, 1, partial);
      for (let j = 0; j < mask.length; j++)
        if (solver.contacts[j] && j % 100 < 25) map.result[3 * j + 2] = 0.04;
      solver.settleContacts();
    }
    return map.result;
  }
  const full = solve(false),
    fast = solve(true);
  assert.ok(fast[2] > 0.01);
  assert.ok(fast.subarray(-600).every((x) => x === 0));
  for (let i = 0; i < full.length; i++)
    assert.ok(Math.abs(full[i] - fast[i]) < 1e-6);
});
