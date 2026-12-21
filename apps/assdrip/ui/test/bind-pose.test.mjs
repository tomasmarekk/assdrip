import test from "node:test";
import assert from "node:assert/strict";
import { Vector3 } from "three";
import {
  armFrames,
  moveArm,
  neutralArms,
  presetArms,
} from "../src/bind-pose.ts";

const rig = {
  joints: [1, -1].map((s) => [
    [s * 0.14, 1.3, 0],
    [s * 0.31, 1.12, -0.01],
    [s * 0.43, 0.97, 0.15],
  ]),
  groups: [0, 1, 2, 3, 4],
};
const original = armFrames(rig, neutralArms()).positions;
function lengths(p) {
  for (const i of [0, 3]) {
    assert.ok(p[i].distanceTo(original[i]) < 1e-10);
    for (const j of [i, i + 1])
      assert.ok(
        Math.abs(
          p[j].distanceTo(p[j + 1]) - original[j].distanceTo(original[j + 1]),
        ) < 1e-10,
      );
  }
}
test("pose presets rotate both arm segments and leave shoulders fixed", () => {
  for (const a of [0, 45]) {
    const { palette, positions: p } = armFrames(rig, presetArms(rig, a));
    lengths(p);
    for (const [i, side] of [1, -1].entries()) {
      const start = i * 3;
      const d = new Vector3(
        side,
        -Math.tan((a * Math.PI) / 180),
        0,
      ).normalize();
      assert.ok(
        p[start + 2].clone().sub(p[start]).normalize().distanceTo(d) < 1e-10,
      );
      assert.ok(
        original[start + 1]
          .clone()
          .applyMatrix4(palette[2 + i * 2])
          .distanceTo(p[start + 1]) < 1e-10,
      );
    }
  }
});
test("elbow carries the forearm, independent wrist stays local, mirror swaps sides", () => {
  const base = neutralArms(),
    both = moveArm(rig, base, 0, new Vector3(0.38, 1.32, 0.08), true);
  const a = armFrames(rig, both).positions;
  lengths(a);
  for (const i of [1, 2])
    assert.ok(
      a[i]
        .clone()
        .multiply(new Vector3(-1, 1, 1))
        .distanceTo(a[i + 3]) < 1e-10,
    );
  assert.ok(a[2].distanceTo(original[2]) > 0.1);
  const one = moveArm(rig, both, 3, new Vector3(-0.6, 1.12, 0.15), false);
  assert.deepEqual(one.slice(0, 3), both.slice(0, 3));
  assert.notDeepEqual(one[3], both[3]);
  lengths(armFrames(rig, one).positions);
  assert.deepEqual(base, neutralArms());
  assert.equal(moveArm(rig, base, 1, original[1], true), base);
});
