import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { strapUnderTrim as underlying } from "../src/cord.ts";
import { surfaceFor } from "../src/footprint.ts";

const strapUnderTrim = (g, first, p) => underlying(g, surfaceFor(g), first, p);
function straps(duplicated = false, frozen = -1) {
  const g = new T.BufferGeometry();
  const vertices = [
    [-0.008, 0.2, 0.004],
    [0.008, 0.2, 0.004],
    [0, 0.16, 0.004],
    [-0.009, 0.21, 0],
    [0.009, 0.21, 0],
    [0, 0.15, 0],
    [-0.008, 0.02, 0],
    [0.008, 0, 0],
    [-0.2, 0.23, -0.001],
    [0.2, 0.21, -0.001],
    [0, 0, -0.001],
  ];
  const index = [0, 1, 2, 3, 4, 5, 4, 6, 5, 5, 6, 7, 8, 9, 10];
  if (duplicated) {
    vertices.push(...vertices.slice(3, 8).map(([x, y]) => [x, y, -0.0005]));
    index.push(11, 12, 13, 12, 14, 13, 13, 14, 15);
  }
  g.setAttribute("position", new T.Float32BufferAttribute(vertices.flat(), 3));
  g.setAttribute(
    "point",
    new T.Float32BufferAttribute(
      vertices.map((_, i) => i),
      1,
    ),
  );
  g.setAttribute(
    "frozen",
    new T.Float32BufferAttribute(
      vertices.map((_, i) => (i === frozen ? 1 : 0)),
      1,
    ),
  );
  g.setIndex(index);
  return g;
}

test("a short loop over a long strap passes a real hit through to the hanging piece", () => {
  const g = straps();
  const p = new T.Vector3(0, 0.19, 0.004);
  const hit = strapUnderTrim(g, 0, p);
  assert.ok(hit);
  assert.deepEqual([hit.a, hit.b, hit.c], [3, 4, 5]);
  assert.ok(hit.point.distanceTo(new T.Vector3(0, 0.19, 0)) < 1e-6);
  for (const tool of ["cord", "fixCord"]) {
    const values = new Map();
    surfaceFor(g).stamp(
      [hit.a, hit.b, hit.c],
      hit.point,
      { tool, radius: 5, island: false, through: false },
      values,
    );
    assert.equal(values.get(7), 1);
    assert.ok(values.get(5) > 0 && values.get(5) < 1);
    assert.ok([...values.keys()].every((i) => i >= 5 && i <= 7));
  }
});
test("direct straps, big panels, distant trim, ambiguous cords and frozen targets keep the original pick", () => {
  const g = straps();
  const p = new T.Vector3(0, 0.19, 0.004);
  for (const first of [3, 8])
    assert.equal(strapUnderTrim(g, first, p), undefined);
  assert.equal(strapUnderTrim(g, 0, new T.Vector3(0.05, 0.19, 0)), undefined);
  assert.equal(strapUnderTrim(straps(true), 0, p), undefined);
  assert.equal(strapUnderTrim(straps(false, 0), 0, p), undefined);
  assert.equal(strapUnderTrim(straps(false, 4), 0, p), undefined);
});
