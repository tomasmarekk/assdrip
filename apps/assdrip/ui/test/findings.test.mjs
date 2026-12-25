import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import {
  clippingFrames,
  locate,
  marker,
  metrics,
  mostCrossings,
  referenceStatus,
  necklineView,
} from "../src/findings.ts";

test("weight transfer does not clear a partial fit or a missing contact check", () => {
  const body = referenceStatus({ crossings: 186, moreOverlaps: false });
  assert.equal(body.tone, "warning");
  assert.match(body.label, /186 body crossings/);
  assert.equal(referenceStatus({ crossings: 1 }).label, "1 body crossing");
  assert.equal(
    referenceStatus({ crossings: 0, moreOverlaps: null }).label,
    "Partial check",
  );
  assert.equal(
    referenceStatus({ crossings: 0, moreOverlaps: true }).label,
    "More overlaps",
  );
  assert.equal(
    referenceStatus({ crossings: 0, moreOverlaps: false }).next,
    "Scan motion next",
  );
  for (const other of [
    null,
    undefined,
    {},
    { crossings: -1 },
    { crossings: "0" },
  ])
    assert.equal(referenceStatus(other).tone, "neutral");
});

function fixture() {
  const g = new T.BufferGeometry();
  // The same topological point appears twice on the UV seam.
  g.setAttribute("point", new T.Float32BufferAttribute([8, 5, 3, 8], 1));
  g.setAttribute(
    "position",
    new T.Float32BufferAttribute([0, 0, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0], 3),
  );
  g.setAttribute(
    "span",
    new T.Float32BufferAttribute([0, 2, 2, 1, 2, 1, 0, 2], 2),
  );
  const table = new Float32Array([0, 0.25, 1, 0.75, 0, 1]);
  const sample = {
    focus: [5, 8, 3],
    marks: [[3, 5, 8]],
    edge: [5, 8],
    fold: [
      [3, 5, 8],
      [5, 3, 8],
    ],
  };
  const pose = new Float32Array(32);
  new T.Matrix4().makeTranslation(4, 0, 0).toArray(pose, 0);
  new T.Matrix4().makeTranslation(0, 4, 0).toArray(pose, 16);
  return { sample, layer: { mesh: new T.Mesh(g), table }, pose };
}

test("reference location and posed finding refer to the same original face across UV seams", () => {
  const { sample, layer, pose } = fixture();
  const ref = locate(layer, sample, "contact", null);
  const current = locate(layer, sample, "contact", pose);
  assert.deepEqual(ref.center.toArray(), [1, 1, 0]);
  assert.deepEqual(current.center.toArray(), [4, 2, 0]);
  assert.deepEqual(current.faces[2].toArray(), [1, 3, 0]);
  assert.equal(current.lines.length, 4);
  assert.equal(locate(layer, sample, "stretch", pose).lines.length, 2);
  assert.equal(locate(layer, sample, "fold", pose).faces.length, 6);
  assert.equal(
    locate(layer, { ...sample, focus: [2, 8, 3] }, "contact", pose),
    undefined,
  );
  assert.equal(
    locate(layer, { ...sample, focus: null, marks: [] }, "contact", pose),
    undefined,
  );
});
test("peak count can differ from peak depth and marks are disposable", () => {
  const { sample, layer } = fixture();
  const report = {
    worst: 1,
    frames: [
      { crossings: 4 },
      { crossings: 3 },
      { crossings: 15 },
      { crossings: 15 },
    ],
  };
  assert.equal(mostCrossings(report), 2);
  const scene = new T.Scene();
  const dispose = marker(scene, locate(layer, sample, "contact", null));
  assert.equal(scene.children.length, 1);
  let freed = 0;
  for (const node of scene.children[0].children)
    node.geometry.addEventListener("dispose", () => freed++);
  dispose();
  assert.equal(scene.children.length, 0);
  assert.equal(freed, 3);
});

test("review skips clear frames, keeps fully embedded points and wraps both ways", () => {
  const clean = { crossings: 0, depth: 0, self: 5, unknown: 2 };
  const report = {
    frames: [
      clean,
      { ...clean, depth: 0.002 },
      clean,
      clean,
      { ...clean, crossings: 4 },
      clean,
      { ...clean, depth: 0.1, crossings: 1 },
    ],
  };
  assert.deepEqual(clippingFrames(report, 1), {
    affected: 3,
    previous: 6,
    next: 4,
  });
  assert.deepEqual(clippingFrames(report, 3), {
    affected: 3,
    previous: 1,
    next: 4,
  });
  assert.deepEqual(clippingFrames(report, 6), {
    affected: 3,
    previous: 4,
    next: 1,
  });
  assert.deepEqual(clippingFrames({ frames: [clean] }, 0), {
    affected: 0,
    previous: -1,
    next: -1,
  });
  assert.deepEqual(
    clippingFrames({ frames: [clean, report.frames[1], clean] }, 1),
    { affected: 1, previous: 1, next: 1 },
  );
});

test("chart units and viewport markers follow the selected measure", () => {
  assert.equal(metrics.depth.format(3.8), "3.8 mm");
  assert.equal(metrics.depth.format(0.084), "0.08 mm");
  assert.equal(metrics.stretch.format(1), "0%");
  assert.equal(metrics.stretch.format(1.12), "12%");
  assert.deepEqual(
    Object.values(metrics).map((m) => [m.issue, m.format(3)]),
    [
      ["contact", "3 mm"],
      ["contact", "3"],
      ["stretch", "200%"],
      ["fold", "3"],
    ],
  );
});

test("neckline inspection keeps both straps on screen in narrow and wide views", () => {
  const { layer, pose } = fixture();
  const geo = layer.mesh.geometry;
  geo.setAttribute(
    "position",
    new T.Float32BufferAttribute(
      [0, -1, 0, -0.15, 1.31, 0.07, 0.15, 1.5, -0.07, 0, -1, 0],
      3,
    ),
  );
  geo.computeBoundingBox();
  layer.mesh.position.set(0.7, 0.1, 0);
  layer.mesh.updateMatrixWorld(true);
  for (const aspect of [0.55, 2]) {
    for (const side of [true, false]) {
      const cam = new T.PerspectiveCamera(28, aspect, 0.005, 500);
      const still = necklineView(layer, null, 1.7, cam, side);
      const shot = necklineView(layer, pose, 1.7, cam, side);
      assert.ok(still.center.distanceTo(new T.Vector3(0.7, 1.505, 0)) < 1e-5);
      assert.ok(
        shot.center.distanceTo(
          still.center.clone().add(new T.Vector3(4, 0, 0)),
        ) < 1e-5,
      );
      cam.position.copy(shot.eye);
      cam.lookAt(shot.center);
      cam.updateMatrixWorld(true);
      assert.equal(cam.position.x > shot.center.x + 0.01, side);
      for (const i of [1, 2]) {
        const p = new T.Vector3()
          .fromBufferAttribute(geo.getAttribute("position"), i)
          .applyMatrix4(new T.Matrix4().fromArray(pose))
          .applyMatrix4(layer.mesh.matrixWorld)
          .project(cam);
        assert.ok(
          Math.max(Math.abs(p.x), Math.abs(p.y)) < 0.8 && Math.abs(p.z) < 1,
        );
      }
    }
  }
});
