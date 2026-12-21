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

import { oppositeStrap } from "../src/cord.ts";
import { anchorTool, brushTool } from "../src/footprint.ts";

function pairGeometry(offsets, locked = -1) {
  const g = new T.BufferGeometry();
  const vertices = [];
  const tris = [];
  for (const [x, y, z] of offsets) {
    const i = vertices.length;
    vertices.push(
      [x - 0.006, y, z],
      [x + 0.006, y, z],
      [x, y - 0.08, z],
      [x - 0.006, y - 0.22, z],
      [x + 0.006, y - 0.22, z],
    );
    tris.push(i, i + 1, i + 2, i + 1, i + 3, i + 2, i + 2, i + 3, i + 4);
  }
  g.setAttribute("position", new T.Float32BufferAttribute(vertices.flat(), 3));
  for (const attr of ["point", "frozen"])
    g.setAttribute(
      attr,
      new T.Float32BufferAttribute(
        vertices.map((_, i) => (attr === "point" ? i : Number(i === locked))),
        1,
      ),
    );
  g.setIndex(tris);
  return g;
}

test("a pair follows unequal buckle heights and pins or releases both tails", () => {
  const g = pairGeometry([
    [-0.1, 1.15, 0.1],
    [0.11, 1.17, 0.094],
    [0.1, 1.18, -0.1],
  ]);
  const surface = surfaceFor(g);
  const p = new T.Vector3(-0.1, 1.13, 0.1);
  const other = oppositeStrap(g, surface, 0, p);
  assert.ok(other);
  assert.ok(other.a >= 5 && other.a < 10);
  assert.ok(Math.abs(other.point.y - 1.15) < 0.003);
  for (const shift of [false, true]) {
    const tool = brushTool("pair", shift);
    assert.equal(tool, shift ? "fixPair" : "pair");
    assert.ok(anchorTool(tool));
    const values = new Map();
    surface.stamp([0, 1, 2], p, { tool }, values);
    surface.stamp([other.a, other.b, other.c], other.point, { tool }, values);
    assert.equal(values.get(4), 1);
    assert.equal(values.get(9), 1);
    assert.ok(values.get(2) > 0 && values.get(2) < 1);
    assert.ok(values.get(7) > 0 && values.get(7) < 1);
    for (const i of [0, 1, 5, 6, 12, 13, 14]) assert.ok(!values.has(i));
  }
});

test("no paired stroke on a missing, ambiguous, same-side or frozen match", () => {
  const left = [-0.1, 1.15, 0.1],
    right = [0.1, 1.15, 0.1];
  for (const g of [
    pairGeometry([left]),
    pairGeometry([left, right, [0.1, 1.15, 0.102]]),
    pairGeometry([left, [-0.11, 1.15, 0.1]]),
    pairGeometry([left, right], 5),
    pairGeometry([left, right], 0),
  ]) {
    assert.equal(
      oppositeStrap(g, surfaceFor(g), 0, new T.Vector3(-0.1, 1.13, 0.1)),
      undefined,
    );
  }
});
