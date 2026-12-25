import { test } from "node:test";
import assert from "node:assert/strict";
import { fabricSwatch } from "../src/fabric-swatch.ts";
import { cotton } from "../src/movement.ts";

test("the strip starts at rest, responds to all three sliders and resets between trials", () => {
  const base = fabricSwatch(cotton, 100);
  assert.equal(base.offset[0], 0);
  assert(base.peak > 10 && base.peak < 50);
  assert(base.settle > 0 && base.settle < 2);
  assert(fabricSwatch({ ...cotton, stiffness: 100 }, 100).peak < base.peak);
  assert(fabricSwatch({ ...cotton, damping: 100 }, 100).settle < base.settle);
  assert(fabricSwatch({ ...cotton, inertia: 0 }, 100).peak < 0.001);
  assert.notDeepEqual(fabricSwatch(cotton, 0).offset, base.offset);
  assert.deepEqual(fabricSwatch(cotton, 100), base);
});

test("a strip that keeps swinging does not report a settling time", () => {
  const trial = fabricSwatch({ stiffness: 0, damping: 0, inertia: 100 }, 100);
  assert(trial.offset.every(Number.isFinite));
  assert.equal(trial.settle, undefined);
});
