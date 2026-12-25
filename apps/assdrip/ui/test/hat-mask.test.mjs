import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { HatMask, brimPlane, scalp } from "../src/hat-mask.ts";
import { readGroom } from "../src/groom.ts";

const body = new Float32Array(4 * 12);
body.set([0, 1.75, 0], 12);
body.set([-0.08, 1.68, -0.1], 24);
body.set([0.08, 1.68, 0.1], 36);

function hat(partial = false) {
  const coords = [];
  for (let i = 0; i < 128; i++) {
    const a = (2 * Math.PI * i) / 128;
    const x = 0.1 * Math.cos(a),
      z = 0.11 * Math.sin(a);
    if (partial && z < 0) continue;
    coords.push(x, 1.67 - 0.18 * z, z, x * 0.75, 1.8, z * 0.75);
  }
  const geo = new T.BufferGeometry();
  geo.setAttribute("position", new T.Float32BufferAttribute(coords, 3));
  geo.setAttribute(
    "stackOffset",
    new T.Float32BufferAttribute(
      coords.map(() => 0),
      3,
    ),
  );
  return new T.Mesh(geo);
}

test("a hat's inner brim follows its tilt and rejects incomplete coverage", () => {
  const head = scalp(body);
  const plane = brimPlane(head, hat());
  assert.ok(plane);
  for (const z of [-0.08, 0, 0.08]) {
    const height = 1.67 - 0.18 * z;
    assert.ok(plane.dot(new T.Vector4(0, height + 0.01, z, 1)) > 0);
    assert.ok(plane.dot(new T.Vector4(0, height - 0.014, z, 1)) < 0);
  }
  assert.equal(brimPlane(head, hat(true)), undefined);
  const above = hat();
  above.position.y = 0.23;
  assert.equal(brimPlane(head, above), undefined);
});

test("only a head-bound hat or an explicit draft can tuck hair and transform changes invalidate the brim", () => {
  const piece = {
    mesh: hat(),
    verts: Float32Array.of(0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0),
    table: Float32Array.of(1, 1),
    boneNames: ["root", "head"],
  };
  const guard = new HatMask();
  const a = guard.plane(body, piece, false);
  assert.ok(a);
  assert.equal(guard.plane(body, piece, false), a);
  piece.mesh.position.y = 0.02;
  const b = guard.plane(body, piece, false);
  assert.ok(Math.abs(a.w - b.w - 0.02) < 1e-5);
  const stack = piece.mesh.geometry.getAttribute("stackOffset");
  for (let i = 0; i < stack.count; i++) stack.setY(i, -0.01);
  stack.needsUpdate = true;
  const c = guard.plane(body, piece, false);
  assert.ok(Math.abs(c.w - b.w - 0.01) < 1e-5);
  const other = {
    ...piece,
    verts: piece.verts.slice(),
    table: Float32Array.of(0, 1),
  };
  assert.equal(guard.plane(body, other, false), undefined);
  assert.ok(guard.plane(body, other, true));
});

test("ADG1 excludes brows, lashes, moustache and beard from the hat mask", () => {
  const data = new ArrayBuffer(5 + 5 * 42),
    view = new DataView(data);
  view.setUint32(0, 0x41444731);
  for (let tag = 0; tag < 5; tag++) {
    const i = 5 + tag * 42;
    view.setUint8(i, tag);
    view.setUint32(i + 1, 25, true);
    view.setUint8(i + 17, 2);
    view.setFloat32(i + 34, 1, true);
  }
  const original = data.slice(0);
  const groom = readGroom(
    data,
    { matrix: new T.DataTexture(), enabled: { value: false } },
    ["head"],
  );
  assert.deepEqual(
    [...groom.mesh.geometry.getAttribute("scalp").array],
    [1, 1, 1, 1, ...Array(16).fill(0)],
  );
  assert.equal(groom.brim.w, -1);
  groom.brim.set(0, 1, 0, -1.7);
  assert.equal(groom.mesh.material.uniforms.brim.value.w, -1.7);
  groom.dispose();
  assert.deepEqual(data, original);
});
