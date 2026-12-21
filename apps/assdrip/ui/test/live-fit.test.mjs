import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { decodeDistances, LiveFit } from "../src/live-fit.ts";

function fixture() {
  const data = new ArrayBuffer(28 + 3 * 4 * 5);
  new Float32Array(data, 0, 4).set([-0.75, -0.25, -0.5, 0.0078125]);
  new Uint32Array(data, 16, 3).set([3, 4, 5]);
  new Uint8Array(data, 28).set([126, 128, 130]);
  return data;
}

test("The preview decodes the Rust x-fastest R8 volume without row padding", () => {
  const { map, grid } = decodeDistances(fixture());
  assert.deepEqual(
    [map.image.width, map.image.height, map.image.depth],
    [3, 4, 5],
  );
  assert.equal(map.unpackAlignment, 1);
  assert.equal(map.format, T.RedFormat);
  assert.equal(map.minFilter, T.LinearFilter);
  assert.deepEqual(grid.toArray(), [-0.75, -0.25, -0.5, 0.0078125]);
  assert.deepEqual([...map.image.data.slice(0, 3)], [126, 128, 130]);
});

test("Out-of-range, truncated and nonfinite fields cannot reach the renderer", () => {
  assert.throws(() => decodeDistances(new ArrayBuffer(0)));
  assert.throws(() => decodeDistances(fixture().slice(0, -1)));
  for (const i of [0, 1, 2, 3]) {
    const f = fixture();
    new Float32Array(f, 0, 4)[i] = Number.NaN;
    assert.throws(() => decodeDistances(f));
  }
  const f = fixture();
  new Uint32Array(f, 16, 3)[0] = 257;
  assert.throws(() => decodeDistances(f));
});

test("Cancelling a draft unbinds that layer only and releases its reference", () => {
  const first = new LiveFit(),
    second = new LiveFit();
  const field = decodeDistances(fixture());
  first.use(field);
  assert.equal(first.uniforms.contactActive.value, true);
  assert.equal(second.uniforms.contactActive.value, false);
  second.use(field);
  first.use();
  assert.equal(first.uniforms.contactActive.value, false);
  assert.equal(first.uniforms.contactMap.value, null);
  assert.equal(second.uniforms.contactMap.value, field.map);
  assert.ok(second.uniforms.contactGrid.value.equals(field.grid));
});
