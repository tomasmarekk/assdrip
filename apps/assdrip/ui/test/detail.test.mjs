import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { detailView } from "../src/detail.ts";

test("detail maps material corners and restores full topology during a brush session", async () => {
  const geo = new T.BufferGeometry();
  const indices = Uint32Array.of(3, 2, 1, 7, 6, 5, 9, 10, 11);
  const original = indices.slice();
  geo.setIndex(new T.BufferAttribute(indices, 1));
  const preview = detailView(geo, indices, Uint32Array.of(6, 3));
  assert.equal(preview.select(Uint32Array.of(3, 3, 2, 3, 5, 6, 7, 8)), 2);
  assert.deepEqual([...indices.slice(0, 6)], [1, 7, 5, 9, 10, 11]);
  assert.equal(geo.groups[1].start, 3);
  preview.edit(true);
  assert.deepEqual(indices, original);
  preview.edit(false);
  assert.equal(geo.drawRange.count, 6);
  assert.equal(await preview.preview(async () => undefined), 3);
  preview.cancel();
  assert.equal(geo.drawRange.count, 6);
  const stale = preview.preview(async () => Uint32Array.of(3, 0, 0, 1, 2));
  preview.cancel();
  assert.equal(await stale, undefined);
  assert.equal(geo.drawRange.count, 6);
  assert.throws(() => preview.select(Uint32Array.of(0, 3, 9, 8, 7)));
  assert.equal(preview.select(undefined), 3);
  assert.deepEqual(original, indices);
});
