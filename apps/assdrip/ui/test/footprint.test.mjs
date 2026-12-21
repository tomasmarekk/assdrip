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
test("sparse point IDs retain first-seen order and distinct corner and edge counts", () => {
  const geometry = fixture();
  const ids = geometry.getAttribute("point");
  const source = [909, 80, 410, 7, 33, 18, 75];
  for (let i = 0; i < ids.count; i++) ids.setX(i, source[ids.getX(i)]);
  const s = surfaceFor(geometry);
  assert.deepEqual([...s.points], source);
  assert.deepEqual([...s.splits(80)], [1, 4]);
  assert.deepEqual(s.neighbors(80), [410, 909, 7]);
  assert.deepEqual(s.neighbors(410), [909, 80, 7]);
  assert.deepEqual(s.normal(80).toArray(), [0, 0, 1]);
  assert.equal(s.relaxLimit(80), 0);
  assert.ok(s.frozen.has(410));
  const values = new Map();
  s.stamp(
    source.slice(0, 3),
    new T.Vector3(),
    { ...reach, island: true },
    values,
  );
  assert.deepEqual([...values.keys()], [909, 80, 7]);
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

import { liveSculpt } from "../src/footprint.ts";
import { closestHit } from "../src/hit-grid.ts";

test("live strokes preview on both UV copies, keep the reference fixed and cancel cleanly", () => {
  const original = fixture(),
    mesh = new T.Mesh(original);
  const surface = surfaceFor(original),
    values = new Map();
  surface.stamp([0, 1, 2], new T.Vector3(), reach, values);
  const live = liveSculpt(mesh, values, () => {});
  live.update("move", 0, 0, [0.1, 0, 0]);
  const p = mesh.geometry.getAttribute("position");
  assert.ok(Math.abs(p.getX(1) - 0.06) < 1e-6);
  assert.equal(p.getX(1), p.getX(4));
  assert.equal(p.getX(2), 0);
  assert.equal(original.getAttribute("position").getX(0), 0);
  live.update("inflate", 2, 0.5, [0, 0, 0]);
  assert.ok(Math.abs(p.getZ(0) - 0.002) < 1e-6);
  assert.equal(p.getX(0), 0);
  live.update("smooth", 0, 0.5, [0, 0, 0]);
  assert.ok(Math.abs(p.getX(0) - 0.0025) < 1e-6);
  live.restore();
  assert.equal(mesh.geometry, original);
});
test("stroke picking respects occlusion, hidden slots, and the original face during deformation", () => {
  const geo = fixture(),
    object = new T.Mesh(geo, [
      new T.MeshBasicMaterial(),
      new T.MeshBasicMaterial(),
    ]);
  geo.addGroup(0, 6, 0);
  geo.addGroup(6, 3, 1);
  const ray = new T.Ray(
    new T.Vector3(0.001, 0.001, 1),
    new T.Vector3(0, 0, -1),
  );
  const hit = () => closestHit(ray, [{ object, geo }]);
  assert.equal(hit().face.a, 6);
  object.material[1].visible = false;
  assert.equal(hit().face.a, 0);
  object.visible = false;
  assert.equal(hit(), undefined);
});

test("strap preview stops at the eyelet, excludes nearby cloth and matches the pin ramp", () => {
  const geometry = new T.BufferGeometry();
  const positions = [
    0, 0.1, 0, 0.01, 0.1, 0, 0, 0.06, 0, 0.01, 0, 0, -0.2, 0.1, -0.001, 0.2,
    0.1, -0.001, 0, 0, -0.001, 0, 0.11, 0, 0.01, 0.11, 0,
  ];
  geometry.setAttribute("position", new T.Float32BufferAttribute(positions, 3));
  geometry.setAttribute(
    "point",
    new T.Float32BufferAttribute([0, 1, 2, 3, 4, 5, 6, 7, 8], 1),
  );
  geometry.setAttribute(
    "frozen",
    new T.Float32BufferAttribute([0, 0, 0, 0, 0, 0, 0, 0, 0], 1),
  );
  geometry.setIndex([0, 1, 2, 2, 1, 3, 4, 5, 6, 0, 7, 8, 7, 4, 5]);
  const pick = (tool, face = [0, 1, 2]) => {
    const values = new Map();
    surfaceFor(geometry).stamp(
      face,
      new T.Vector3(0, 0.1, 0),
      { ...reach, tool },
      values,
    );
    return values;
  };
  const strap = pick("cord");
  assert.deepEqual([...strap.keys()].sort(), [2, 3]);
  assert.ok(strap.get(2) > 0.4 && strap.get(2) < 0.6);
  assert.equal(strap.get(3), 1);
  assert.equal(pick("cord", [4, 5, 6]).size, 0);
  assert.equal(pick("hem").get(6), 1);
  assert.ok(pick("hem").get(2) < strap.get(2));
  assert.equal(brushTool("cord", true), "fixCord");
  assert.equal(brushTool("hem", true), "fixHem");
  assert.deepEqual(pick("fixCord"), strap);
  const lower = new Map();
  surfaceFor(geometry).stamp(
    [1, 2, 3],
    new T.Vector3(0, 0.065, 0),
    { ...reach, tool: "cord" },
    lower,
    Uint8Array.from([50, 55, 190, 255, 25, 30, 240, 0, 60]),
  );
  assert.equal(lower.get(0), 0);
  assert.equal(lower.get(1), 0);
  assert.equal(lower.get(3), 1);
  assert.equal(lower.size, 4);
});

test("anchor hover previews a smooth region and restores the original heat map", () => {
  const geometry = fixture();
  const color = new T.BufferAttribute(new Float32Array(9 * 3).fill(0.25), 3);
  geometry.setAttribute("color", color);
  const stored = color.array.slice();
  const mesh = new T.Mesh(geometry);
  const overlay = footprintOverlay(mesh, () => {});
  const point = new T.Vector3(0, 0.034, 0);
  assert.ok(
    overlay.stamp([0, 1, 2], point, { ...reach, tool: "hem" }, false) > 0,
  );
  assert.notDeepEqual(color.array, stored);
  assert.equal(mesh.children[0].visible, false);
  assert.equal(color.getX(2), 0.25);
  assert.equal(color.getX(1), color.getX(4));
  overlay.hide();
  assert.deepEqual(color.array, stored);
  overlay.stamp([0, 1, 2], point, { ...reach, tool: "fixHem" }, false);
  overlay.dispose();
  assert.deepEqual(color.array, stored);
});

test("Relax preserves fold height, protects open edges and previews both UV corners as one point", () => {
  const geo = new T.BufferGeometry();
  const ids = [0, 1, 2, 3, 4, 0];
  const points = [
    [0.24, 0, 0.45],
    [-1, -1, 0],
    [1, -1, 0],
    [1, 1, 0],
    [-1, 1, 0],
  ];
  geo.setAttribute("point", new T.Float32BufferAttribute(ids, 1));
  geo.setAttribute(
    "position",
    new T.Float32BufferAttribute(
      ids.flatMap((i) => points[i]),
      3,
    ),
  );
  geo.setAttribute(
    "frozen",
    new T.Float32BufferAttribute(
      ids.map(() => 0),
      1,
    ),
  );
  geo.setIndex([0, 1, 2, 0, 2, 3, 5, 3, 4, 5, 4, 1]);
  const surface = surfaceFor(geo);
  const values = new Map();
  surface.stamp(
    [0, 1, 2],
    new T.Vector3(),
    { ...reach, tool: "relax", island: true },
    values,
  );
  assert.deepEqual([...values], [[0, 1]]);
  const mesh = new T.Mesh(geo),
    live = liveSculpt(mesh, values, () => {});
  live.update("relax", 1, 1, [0, 0, 0]);
  const pos = mesh.geometry.getAttribute("position");
  const x = pos.getX(0);
  assert.ok(x > 0.05 && x < 0.08);
  assert.equal(pos.getX(5), x);
  assert.equal(pos.getZ(0), geo.getAttribute("position").getZ(0));
  live.update("relax", 1, 0.5, [0, 0, 0]);
  assert.ok(Math.abs(pos.getX(0) - (0.24 + x) * 0.5) < 1e-6);
  live.restore();
  assert.equal(mesh.geometry, geo);
  assert.equal(geo.getAttribute("position").getX(0), Math.fround(0.24));
});

test("sculpt groups span imported splits without changing source picks or paint islands", () => {
  const g = fixture();
  // Treat the UV copies as split points in the source file too.
  const ids = g.getAttribute("point");
  g.setAttribute("sculptPoint", ids.clone());
  g.setAttribute(
    "point",
    new T.Float32BufferAttribute([0, 1, 2, 7, 8, 3, 4, 5, 6], 1),
  );
  g.getAttribute("frozen").setX(2, 0);
  const raw = surfaceFor(g),
    sculpt = surfaceFor(g, true);
  assert.equal(raw.frozen.has(2), false);
  assert.equal(sculpt.frozen.has(2), true);
  assert.equal(raw.ids.getX(3), 7);
  assert.equal(sculpt.ids.getX(3), 2);
  const pick = (s) => {
    const values = new Map();
    s.stamp([0, 1, 2], new T.Vector3(), { ...reach, island: true }, values);
    return [...values.keys()].sort();
  };
  assert.deepEqual(pick(raw), [0, 1, 2]);
  assert.deepEqual(pick(sculpt), [0, 1, 3]);
  const mesh = new T.Mesh(g);
  const live = liveSculpt(mesh, new Map([[1, 1]]), () => {});
  live.update("inflate", 2, 0.5, [0, 0, 0]);
  const p = mesh.geometry.getAttribute("position");
  assert.ok(p.getZ(1) > 0);
  assert.equal(p.getZ(1), p.getZ(4));
  assert.equal(p.getZ(6), g.getAttribute("position").getZ(6));
  live.restore();
});
