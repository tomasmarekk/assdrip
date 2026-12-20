import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { locate, marker, mostCrossings } from "../src/findings.ts";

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
