import test from "node:test";
import assert from "node:assert/strict";
import { grainSource, jointFolds } from "../src/fabric-grain.ts";

function panel() {
  const verts = new Float32Array(24 * 24 * 12);
  const indices = [];
  for (let y = 0; y < 24; y++)
    for (let x = 0; x < 24; x++) {
      const i = y * 24 + x;
      verts.set(
        [x / 100, y / 100, 0, 0, 0, 1, 0.1 + x / 30, 0.1 + y / 30, 0, 1, i, 0],
        12 * i,
      );
      if (x && y) indices.push(i, i - 1, i - 24, i - 1, i - 25, i - 24);
    }
  return { verts, indices: Uint32Array.from(indices) };
}
function texture(pattern) {
  const data = new Uint8Array(256 * 256 * 4);
  for (let y = 0; y < 256; y++)
    for (let x = 0; x < 256; x++) {
      const c = pattern(x, y);
      data.set([c, c, c, 255], 4 * (x + y * 256));
    }
  return { width: 256, height: 256, data };
}
test("A repeatable weave comes from the current material, preserving its UV scale", () => {
  const { verts, indices } = panel();
  const map = texture(
    (x, y) => 100 + ((x >> 1) % 2) * 15 + ((y >> 1) % 2) * 10,
  );
  const original = map.data.slice(),
    positions = verts.slice();
  const sample = grainSource(verts, indices, map);
  assert(sample);
  assert.ok(Math.abs(sample.density - 256 / 0.3) < 0.1);
  assert.ok(sample.u >= sample.r && sample.u + sample.r < 256);
  assert.deepEqual(map.data, original);
  assert.deepEqual(verts, positions);
  assert.deepEqual(grainSource(verts, indices, map), sample);
  // A separate black slot on the same atlas must not borrow this donor.
  for (let k = 0; k < verts.length; k += 12) verts[k + 6] *= 0.3;
  for (let y = 0; y < 256; y++) map.data.fill(0, y * 1024, y * 1024 + 4 * 104);
  assert.equal(grainSource(verts, indices, map), undefined);
});
test("Flat dark panels, sharp graphics, alpha cutouts and collapsed UVs are not swatches", () => {
  const { verts, indices } = panel();
  for (const pattern of [() => 0, () => 32, (x) => (x > 128 ? 240 : 30)]) {
    assert.equal(grainSource(verts, indices, texture(pattern)), undefined);
  }
  const map = texture(
    (x, y) => 100 + ((x >> 1) % 2) * 15 + ((y >> 1) % 2) * 10,
  );
  for (let k = 3; k < map.data.length; k += 4) map.data[k] = 50;
  assert.equal(grainSource(verts, indices, map), undefined);
  for (let k = 0; k < verts.length; k += 12) verts[k + 6] = 0.6;
  assert.equal(
    grainSource(
      verts,
      indices,
      texture((x, y) => 100 + ((x >> 1) % 2) * 15 + ((y >> 1) % 2) * 10),
    ),
    undefined,
  );
});
test("A trim, narrow stripe, multicolour print or punctured swatch cannot cover a plain panel", () => {
  const { verts, indices } = panel();
  const weave = (x, y) => 100 + ((x >> 1) % 2) * 15 + ((y >> 1) % 2) * 10;
  for (const pattern of [
    (x, y) => (x < 80 && y < 80 ? weave(x, y) : 60),
    (x) => 100 + ((x >> 1) % 2) * 20,
  ])
    assert.equal(grainSource(verts, indices, texture(pattern)), undefined);
  const yarn = texture(weave);
  const sample = grainSource(verts, indices, yarn);
  assert.ok(sample);
  yarn.data.set([250, 0, 0, 0], 4 * (sample.u + 256 * (sample.v + 1)));
  assert.equal(grainSource(verts, indices, yarn), undefined);
  const print = texture(weave);
  for (let i = 0; i < print.data.length; i += 4) {
    const shift = i & 8 ? 35 : -35;
    print.data[i] += shift;
    print.data[i + 2] -= shift;
  }
  assert.equal(grainSource(verts, indices, print), undefined);
});
test("Only opposing unclamped surfaces that can separate under different bones qualify", () => {
  const { verts, indices } = panel();
  const weights = Float32Array.of(3, 1, 6, 1);
  assert.equal(jointFolds(verts, indices, weights), undefined);
  const a = indices[0] * 12,
    b = indices[3] * 12;
  verts[b] = verts[a];
  verts[b + 1] = verts[a + 1];
  verts[b + 2] = 0.004;
  verts[b + 5] = -1;
  assert.equal(jointFolds(verts, indices, weights), undefined);
  verts[b + 8] = 1;
  const region = jointFolds(verts, indices, weights);
  assert.ok(region?.mask.includes(255));
  assert.ok(
    region.mask.filter((x) => x > 0).length < region.mask.length * 0.01,
  );
  verts[b + 11] = 1;
  assert.equal(jointFolds(verts, indices, weights), undefined);
  verts[b + 11] = 0;
  verts[b + 2] = -0.004;
  assert.equal(jointFolds(verts, indices, weights), undefined);
});
