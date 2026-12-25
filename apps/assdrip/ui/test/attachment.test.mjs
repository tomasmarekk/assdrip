import assert from "node:assert/strict";
import test from "node:test";
import * as T from "three";
import { placeAttachment, suggestedMount } from "../src/attachment.ts";
import { placementMatrix, validPlacement } from "../src/placement.ts";

test("joint placement preserves the attachment point and size for large import units", () => {
  const body = new T.Box3(
    new T.Vector3(-0.4, 0, -0.2),
    new T.Vector3(0.4, 1.8, 0.2),
  );
  const joints = { spine_03: [0, 1.3, 0] };
  function placed(unit) {
    const box = new T.Box3(
      new T.Vector3(1, 1, 1).multiplyScalar(unit),
      new T.Vector3(3, 4, 2).multiplyScalar(unit),
    );
    const p = placeAttachment(body, box, "spine_03", joints, false);
    assert.ok(validPlacement(p));
    return box.applyMatrix4(placementMatrix(p));
  }
  const a = placed(1),
    b = placed(100000);
  assert.ok(a.min.distanceTo(b.min) < 1e-12);
  assert.ok(a.max.distanceTo(b.max) < 1e-12);
});

test("small accessories select a compatible joint on this rig", () => {
  const bones = ["ring_01_l", "hand_l", "hand_r", "neck_01", "spine_05"];
  assert.equal(suggestedMount("Thin_Left_Ring", bones), "ring_01_l");
  assert.equal(suggestedMount("Ring", bones), "hand_r");
  assert.equal(suggestedMount("Duffel_Bag", bones), "hand_r");
  assert.equal(suggestedMount("Left_wristband", bones), "hand_l");
  assert.equal(suggestedMount("Gold necklace", bones), "neck_01");
  assert.equal(suggestedMount("Ring", ["root"]), undefined);
});

test("the hand joint uses the wrist for jewelry and palm for a glove", () => {
  const body = new T.Box3(
    new T.Vector3(-0.5, 0, -0.2),
    new T.Vector3(0.5, 1.8, 0.2),
  );
  const geometry = new T.TorusGeometry(1, 0.1);
  geometry.computeBoundingBox();
  const joints = {
    hand_l: [0.5, 1, 0],
    lowerarm_l: [0.5, 1.25, 0],
    middle_03_l: [0.5, 0.84, 0],
  };
  function center(name) {
    const placement = placeAttachment(
      body,
      geometry.boundingBox,
      "hand_l",
      joints,
      false,
      geometry,
      undefined,
      undefined,
      name,
    );
    return new T.Vector3().applyMatrix4(placementMatrix(placement));
  }
  assert.ok(center("left_bracelet.glb").y > 1);
  assert.ok(Math.abs(center("Gloves").y - 0.92) < 1e-6);
});

test("a ring stays circular, follows the phalanx and keeps its off-axis origin", () => {
  const body = new T.Box3(
    new T.Vector3(-0.4, 0, -0.2),
    new T.Vector3(0.4, 1.8, 0.2),
  );
  const center = new T.Vector3(1, 7, 3);
  const ring = new T.Box3().setFromCenterAndSize(
    center,
    new T.Vector3(2, 0.4, 2),
  );
  const joints = { ring_01_r: [-0.35, 1, 0], ring_02_r: [-0.36, 0.97, 0.01] };
  const axis = new T.Vector3(-0.01, -0.03, 0.01);
  const target = new T.Vector3(...joints.ring_01_r).addScaledVector(axis, 0.42);
  for (const keep of [true, false]) {
    const p = placeAttachment(body, ring, "ring_01_r", joints, keep);
    const matrix = placementMatrix(p);
    assert.equal(p.factors, undefined);
    assert.equal(p.scale, keep ? 1 : 0.0126);
    assert.ok(center.clone().applyMatrix4(matrix).distanceTo(target) < 1e-10);
    assert.ok(
      new T.Vector3(0, 1, 0)
        .transformDirection(matrix)
        .distanceTo(axis.clone().normalize()) < 1e-10,
    );
  }
});

test("a rotated band follows the measured skin, including a finger offset from the bone", () => {
  const body = new T.Box3(
    new T.Vector3(-0.4, 0, -0.2),
    new T.Vector3(0.4, 1.8, 0.2),
  );
  const source = new T.TorusGeometry(1, 0.15, 12, 64);
  const rotation = new T.Quaternion().setFromEuler(new T.Euler(0.6, 0.8, 0.2));
  source.applyQuaternion(rotation).translate(3, 5, 7);
  source.computeBoundingBox();
  const joints = {
    ring_01_r: [0, 0, 0],
    ring_02_r: [0, 0.04, 0],
    pinky_01_r: [0.02, 0, 0],
    middle_01_r: [-0.02, 0, 0],
  };
  const points = [];
  for (const t of [0.68, 1.14])
    for (let i = 0; i < 32; i++) {
      const a = (i * Math.PI) / 16;
      points.push(
        new T.Vector3(
          0.002 + 0.009 * Math.cos(a),
          t * 0.04,
          0.009 * Math.sin(a),
        ),
      );
    }
  const skin = new T.BufferGeometry().setFromPoints(points);
  const fit = placeAttachment(
    body,
    source.boundingBox,
    "ring_01_r",
    joints,
    false,
    source,
    skin,
  );
  const transform = placementMatrix(fit);
  const center = new T.Vector3(3, 5, 7).applyMatrix4(transform);
  const normal = new T.Vector3(0, 0, 1)
    .applyQuaternion(rotation)
    .transformDirection(transform);
  assert.ok(Math.abs(center.x - 0.002) < 0.0002);
  assert.ok(center.y > 0.025 && center.y < 0.04);
  assert.ok(Math.abs(normal.y) > 0.995);
  assert.ok(fit.scale * 0.85 > 0.009 && fit.scale * 0.85 < 0.011);
  assert.equal(fit.factors, undefined);
  const original = placeAttachment(
    body,
    source.boundingBox,
    "ring_01_r",
    joints,
    true,
    source,
    skin,
  );
  assert.equal(original.scale, 1);
});

test("a rigid bag clears the actual fingers, independent of wrist height", () => {
  const body = new T.Box3(
    new T.Vector3(-0.5, 0, -0.2),
    new T.Vector3(0.5, 1.8, 0.2),
  );
  const source = new T.BoxGeometry(1, 1, 0.3);
  source.computeBoundingBox();
  const joints = { hand_r: [-0.4, 1, 0], middle_03_r: [-0.5, 0.88, 0.05] };
  const skin = new T.BufferGeometry().setFromPoints([
    new T.Vector3(-0.5, 0.86, 0.05),
    new T.Vector3(-0.1, 0, 0),
  ]);
  const fit = placeAttachment(
    body,
    source.boundingBox,
    "hand_r",
    joints,
    false,
    source,
    skin,
  );
  const box = source.boundingBox.clone().applyMatrix4(placementMatrix(fit));
  assert.ok(box.max.y < 0.86 && box.max.y > 0.855);
  assert.ok(Math.abs(box.getCenter(new T.Vector3()).x + 0.5) < 1e-6);
  assert.equal(fit.factors, undefined);
});
