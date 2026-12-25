import assert from "node:assert/strict";
import test from "node:test";
import { stretchedEdgePercent } from "../src/fit-strain.ts";

function strip(faces, damaged = 0, scale = 0.001) {
  const source = new Float32Array(faces * 3 * 12);
  const indices = new Uint32Array(faces * 3);
  const fitted = new Float32Array(faces * 3 * 3);
  for (let i = 0; i < faces; i++) {
    const s = i < faces - damaged ? 1 : 4;
    for (let k = 0; k < 3; k++) {
      const corner = 3 * i + k;
      const point = indices.length - 1 - corner;
      const x = k === 1 ? 100 : 0;
      const y = k === 2 ? 100 : 0;
      indices[corner] = corner;
      source.set([i * 200 + x, y, 0], 12 * corner);
      source[12 * corner + 10] = point;
      // Uniform unit conversion, a 90° turn and translation are harmless.
      fitted.set(
        [4 - y * s * scale, 2 + (i * 200 + x * s) * scale, 3],
        3 * point,
      );
    }
  }
  return [source, indices, fitted];
}

test("auto fit compares edge stretch to the typical scale through point IDs", () => {
  assert.equal(stretchedEdgePercent(...strip(100)), undefined);
  assert.equal(stretchedEdgePercent(...strip(100, 1)), undefined);
  assert.equal(stretchedEdgePercent(...strip(100, 8)), 8);
  assert.equal(stretchedEdgePercent(...strip(100, 8, 2)), 8);
  assert.equal(stretchedEdgePercent(...strip(100, 100)), undefined);
});

test("sparse or mismatched preview data produces no distortion claim", () => {
  assert.equal(stretchedEdgePercent(...strip(12, 4)), undefined);
  const [source, indices, fitted] = strip(100, 8);
  assert.equal(
    stretchedEdgePercent(source, indices, fitted.slice(3)),
    undefined,
  );
  fitted[0] = NaN;
  assert.equal(stretchedEdgePercent(source, indices, fitted), undefined);
});

test("large meshes sample the whole garment in a fixed amount of work", () => {
  const [source, indices, fitted] = strip(20_000, 2_000);
  let reads = 0;
  const counted = new Proxy(indices, {
    get(target, key) {
      if (key !== "length") reads++;
      return target[key];
    },
  });
  assert.equal(stretchedEdgePercent(source, counted, fitted), 10);
  assert.ok(reads <= 6 * 1024);
  assert.equal(stretchedEdgePercent(source, indices, fitted), 10);
});
