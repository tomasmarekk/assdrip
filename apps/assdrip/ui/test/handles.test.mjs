import { test } from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { spacingInput } from "../src/placement.ts";
import { handles } from "../src/handles.ts";

function fixture(t, mode = "translate") {
  const scene = new T.Scene();
  const camera = new T.PerspectiveCamera(45, 1, 0.01, 50);
  camera.position.set(0, 0, 3);
  camera.updateMatrixWorld();
  const geometry = new T.BoxGeometry();
  geometry.computeBoundingBox();
  const mesh = new T.Mesh(geometry);
  scene.add(mesh);
  const win = new EventTarget();
  let captured;
  const canvas = Object.assign(new EventTarget(), {
    clientWidth: 600,
    clientHeight: 600,
    style: {
      removeProperty(property) {
        delete this[property];
      },
    },
    getBoundingClientRect: () => ({ width: 600, height: 600, top: 0, left: 0 }),
    setPointerCapture(id) {
      captured = id;
    },
    hasPointerCapture(id) {
      return captured === id;
    },
    releasePointerCapture() {
      captured = undefined;
    },
  });
  const initial = { translation_mm: [0, 0, 0], degrees: [0, 0, 0], scale: 1 };
  const calls = [];
  globalThis.window = win;
  globalThis.requestAnimationFrame = () => 1;
  globalThis.cancelAnimationFrame = () => {};
  const tool = handles(
    canvas,
    scene,
    camera,
    mesh,
    initial,
    mode,
    () => {},
    (p) => calls.push(p),
    () => {},
    (e) => e.clientX >= 400,
  );
  scene.updateMatrixWorld(true);
  t.after(() => {
    tool.dispose();
    delete globalThis.window;
    delete globalThis.requestAnimationFrame;
    delete globalThis.cancelAnimationFrame;
  });
  function fire(type, updates = {}) {
    const event = Object.assign(new Event(type, { cancelable: true }), {
      clientX: 420,
      clientY: 440,
      pointerId: 1,
      isPrimary: true,
      pointerType: "mouse",
      button: type === "pointermove" ? -1 : 0,
      ...updates,
    });
    (type === "keydown" ? win : canvas).dispatchEvent(event);
    return event;
  }
  return { tool, canvas, mesh, fire, calls };
}

test("grabbing visible cloth moves in the view plane and commits only on release", (t) => {
  const { tool, canvas, mesh, fire, calls } = fixture(t);
  fire("pointerdown");
  assert.ok(tool.dragging());
  assert.equal(canvas.hasPointerCapture(1), true);
  fire("pointermove", { clientX: 440, clientY: 430 });
  assert.equal(calls.length, 0);
  assert.ok(mesh.matrix.elements[12] > 0);
  const [x, y, z] = mesh.matrix.elements.slice(12, 15).map((n) => n * 1000);
  assert.ok(Math.abs(x - 2 * y) < 1e-8 && y > 0 && Math.abs(z) < 1e-8);
  fire("pointerup");
  assert.equal(calls.length, 1);
  const visible = [x, y, z].map((n) => Number(n.toFixed(5)) || 0);
  assert.deepEqual(calls[0].translation_mm, visible);
  for (let i = 0; i < 3; i++)
    assert.ok(
      Math.abs(mesh.matrix.elements[12 + i] * 1000 - visible[i]) < 1e-8,
    );
  assert.equal(canvas.hasPointerCapture(1), false);
  assert.equal(tool.dragging(), false);
});

test("orbit, other layers, pan and touch stay available; Escape reverts only the active drag", (t) => {
  const { tool, canvas, mesh, fire, calls } = fixture(t);
  for (const extra of [
    { altKey: true },
    { clientX: 100 },
    { pointerType: "touch" },
    { button: 2 },
  ]) {
    fire("pointerdown", extra);
    assert.equal(tool.dragging(), false);
  }
  fire("pointerdown");
  fire("pointermove", { clientX: 440, clientY: 430 });
  assert.equal(fire("keydown", { key: "Escape" }).defaultPrevented, true);
  fire("pointerup");
  assert.equal(calls.length, 0);
  assert.ok(mesh.matrix.equals(new T.Matrix4()));
  assert.equal(canvas.hasPointerCapture(1), false);
});

test("spacing reads a released drag without snapping the garment back", (t) => {
  const { mesh, fire, calls } = fixture(t);
  const position = mesh.geometry.getAttribute("position");
  mesh.geometry.setAttribute(
    "point",
    new T.Uint32BufferAttribute(
      Array.from({ length: position.count }, (_, i) => i),
      1,
    ),
  );
  fire("pointerdown");
  fire("pointermove", { clientX: 440, clientY: 430 });
  fire("pointerup");
  const matrix = mesh.matrix.clone();
  const { points } = spacingInput(mesh);
  assert.ok(mesh.matrix.equals(matrix));
  for (let i = 0; i < position.count; i++) {
    const expected = new T.Vector3()
      .fromBufferAttribute(position, i)
      .addScaledVector(new T.Vector3(...calls[0].translation_mm), 0.001);
    assert.ok(
      expected.distanceTo(new T.Vector3().fromArray(points, 3 * i)) < 1e-7,
    );
  }
});

test("rotated, non-uniform placements map world offsets back to split corners", () => {
  const geo = new T.BufferGeometry();
  geo.setAttribute("point", new T.Uint32BufferAttribute([1, 0, 1], 1));
  geo.setAttribute(
    "position",
    new T.Float32BufferAttribute([1, 2, 3, 0, 0, 0, 1, 2, 3], 3),
  );
  const mesh = new T.Mesh(geo);
  mesh.position.set(1, 2, 3);
  mesh.rotation.y = Math.PI / 2;
  mesh.scale.set(2, 1, 3);
  const { points, inverse } = spacingInput(mesh);
  assert.deepEqual([...points], [1, 2, 3, 10, 4, 1]);
  mesh.matrixAutoUpdate = false;
  mesh.position.set(0, 0, 0);
  assert.deepEqual(spacingInput(mesh).points, points);
  const offset = new T.Vector3(0.03, 0.01, -0.02);
  const placed = offset
    .clone()
    .applyMatrix3(inverse)
    .add(new T.Vector3(1, 2, 3))
    .applyMatrix4(mesh.matrix);
  assert.ok(placed.distanceTo(new T.Vector3(10, 4, 1).add(offset)) < 1e-10);
});

for (const mode of ["rotate", "scale"]) {
  test("the garment surface is not an implicit " + mode + " handle", (t) => {
    const { tool, fire } = fixture(t, mode);
    fire("pointerdown");
    assert.equal(tool.dragging(), false);
  });
}
