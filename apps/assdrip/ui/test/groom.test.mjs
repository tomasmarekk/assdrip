import test from "node:test";
import assert from "node:assert/strict";
import { readGroom } from "../src/groom.ts";

test("independent strands use the actual head palette slot and never stitch roots together", () => {
  const view = new DataView(new ArrayBuffer(72));
  view.setUint32(0, 0x41444731);
  view.setUint32(6, 50, true);
  view.setFloat32(10, 0.8, true);
  for (const [offset, x] of [
    [22, -0.08],
    [47, 0.08],
  ]) {
    view.setUint8(offset, 2);
    view.setFloat32(offset + 1, x, true);
    view.setFloat32(offset + 13, x, true);
    view.setFloat32(offset + 17, 0.05, true);
  }
  const pose = { matrix: {}, enabled: { value: false } };
  const result = readGroom(view.buffer, pose, ["root", "neck_01", "head"]);
  assert.equal(result.top, false);
  const { geometry, material } = result.mesh;
  assert.equal(material.uniforms.poses.value, pose.matrix);
  assert.equal(material.uniforms.posing, pose.enabled);
  assert.equal(material.uniforms.head.value, 2);
  assert.equal(geometry.attributes.position.count, 8);
  assert.ok(geometry.attributes.position.getX(0) < 0);
  assert.ok(geometry.attributes.position.getX(4) > 0);
  assert.deepEqual(
    [...geometry.index.array],
    [0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7],
  );
  result.dispose();
  assert.equal(readGroom(view.buffer, pose, ["neck"]).mesh, undefined);
});

test("legacy and bald characters do not acquire a hair layer", () => {
  assert.equal(readGroom(new ArrayBuffer(0), {}, []), undefined);
  const empty = Uint8Array.of(65, 68, 71, 49, 1);
  const bald = readGroom(empty.buffer, {}, ["head"]);
  assert.equal(bald.bytes, 0);
  assert.equal(bald.top, true);
  assert.deepEqual(bald.gamma.toArray(), [1, 1]);
});

test("canvas flags are independent of hair and the underwear selection", () => {
  for (const [flags, face, body] of [
    [2, 2.2, 1],
    [4, 1, 2.2],
    [6, 2.2, 2.2],
    [7, 2.2, 2.2],
  ]) {
    const data = Uint8Array.of(65, 68, 71, 49, flags);
    const profile = readGroom(data.buffer, {}, []);
    assert.deepEqual(profile.gamma.toArray(), [face, body]);
    assert.equal(profile.top, !!(flags & 1));
  }
});
