import test from "node:test";
import assert from "node:assert/strict";
import { BufferGeometry, Float32BufferAttribute } from "three";
import { Coverage, pixels, runs, readMask } from "../src/coverage.ts";

function geometry() {
  const mesh = new BufferGeometry();
  mesh.setAttribute(
    "uv",
    new Float32BufferAttribute(
      [
        1.25, 0.25, 1.252, 0.25, 1.25, 0.252, 0.25, 0.25, 0.252, 0.25, 0.25,
        0.252, 1.75, 0.75, 1.753, 0.75, 1.75, 0.753,
      ],
      2,
    ),
  );
  mesh.setIndex([0, 1, 2, 3, 4, 5, 6, 7, 8]);
  return mesh;
}
test("a mask hides only complete triangles on the body tile, never the head", () => {
  const geometry0 = geometry(),
    mask = new Coverage(geometry0),
    map = pixels([]);
  mask.stamp(map, 0, true);
  assert.deepEqual(runs(map), [
    [256, 256, 259],
    [257, 256, 259],
    [258, 256, 259],
  ]);
  assert.equal(mask.hidden(map, 1), false);
  mask.display([map]);
  assert.deepEqual([...geometry0.index.array], [0, 0, 0, 3, 4, 5, 6, 7, 8]);
  map[257 * 1024 + 257] = 0;
  mask.display([map]);
  assert.deepEqual([...geometry0.index.array], [...mask.full]);
});
test("visible layers combine like the exported mask and hiding all restores the full body", () => {
  const g = geometry(),
    mask = new Coverage(g);
  const a = pixels([]),
    b = pixels([]);
  mask.stamp(a, 0, true);
  mask.stamp(b, 2, true);
  mask.display([a, b]);
  assert.deepEqual([...g.index.array], [0, 0, 0, 3, 4, 5, 6, 6, 6]);
  mask.display([a]);
  assert.deepEqual([...g.index.array], [0, 0, 0, 3, 4, 5, 6, 7, 8]);
  mask.stamp(a, 0, false);
  assert.deepEqual(runs(a), []);
  mask.display([]);
  assert.deepEqual([...g.index.array], [...mask.full]);
});
test("native row spans round-trip at tile borders", () => {
  const spans = [
    [0, 0, 1],
    [0, 3, 1024],
    [1, 0, 3],
    [1023, 1023, 1024],
  ];
  const data = new Uint16Array(spans.flat());
  assert.deepEqual(runs(readMask(data.buffer)), spans);
  assert.deepEqual(runs(pixels(spans)), spans);
});
