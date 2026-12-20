import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { surfaceFor, brushTool, footprintOverlay } from "../src/footprint.ts";

function fixture() {
  const geo = new T.BufferGeometry();
  // One quad split at the UV seam, a second parallel triangle only 1mm away.
  const ids = [0, 1, 2, 2, 1, 3, 4, 5, 6];
  geo.setAttribute("point", new T.Float32BufferAttribute(ids, 1));
  geo.setAttribute(
    "position",
    new T.Float32BufferAttribute(
      ids.flatMap((i) => [
        (i % 2) * 0.01,
        ((i % 4) >> 1) * 0.01,
        i >= 4 ? 0.001 : 0,
      ]),
      3,
    ),
  );
  geo.setAttribute(
    "frozen",
    new T.Float32BufferAttribute(
      ids.map((id) => (id === 2 ? 1 : 0)),
      1,
    ),
  );
  geo.setIndex(ids.map((_, i) => i));
  return geo;
}
const reach = { tool: "inflate", through: false, island: false, radius: 20 };
test("surface follows edges, through reaches trim, connected part crosses UV splits and protects frozen points", () => {
  const geometry = fixture();
  const surface = surfaceFor(geometry);
  assert.equal(surface, surfaceFor(geometry));
  function brush(opts) {
    const values = new Map();
    surface.stamp([0, 1, 2], new T.Vector3(), { ...reach, ...opts }, values);
    return values;
  }
  const clipped = brush({ radius: 18 });
  assert.deepEqual([...clipped.keys()], [0, 1]);
  assert.ok(Math.abs(brush({}).get(1) - 0.5) < 1e-6);
  assert.deepEqual(
    [...brush({ island: true, radius: 1 })],
    [
      [0, 1],
      [1, 1],
      [3, 1],
    ],
  );
  assert.deepEqual([...brush({ island: true, tool: "thaw" })], [[2, 1]]);
  assert.deepEqual([...brush({ through: true }).keys()], [0, 1, 3, 4, 5, 6]);
});
test("footprint accumulates strongest falloff once, shows move without editing reference, cleans up", () => {
  const mesh = new T.Mesh(fixture());
  const overlay = footprintOverlay(mesh, () => {});
  assert.equal(
    overlay.stamp([0, 1, 2], new T.Vector3(), { ...reach, radius: 25 }, false),
    3,
  );
  assert.equal(
    overlay.stamp([4, 5, 6], new T.Vector3(0, 0, 0.001), reach, true),
    6,
  );
  overlay.show([0.1, 0, 0]);
  assert.ok(
    Math.abs(mesh.children[0].geometry.getAttribute("position").getX(0) - 0.1) <
      1e-6,
  );
  assert.equal(mesh.geometry.getAttribute("position").getX(0), 0);
  overlay.hide();
  assert.equal(mesh.children[0].visible, false);
  overlay.dispose();
  assert.equal(mesh.children.length, 0);
});
test("holding Shift reverses paired tools and never changes move or target", () => {
  for (const name of ["pin", "freeze", "inflate", "subtract"]) {
    const inverse = brushTool(name, true);
    assert.notEqual(inverse, name);
    assert.equal(brushTool(inverse, true), name);
    assert.equal(brushTool(name, false), name);
  }
  for (const name of ["move", "smooth", "target"])
    assert.equal(brushTool(name, true), name);
});
