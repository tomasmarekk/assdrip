import test from "node:test";
import assert from "node:assert/strict";
import { accessoryReview, openingViews } from "../src/opening-review.ts";

test("the accessory overlay uses fitted point IDs and rejects stale indices", () => {
  const points = Float32Array.of(0, 0, 0, 1, 0, 0, 0, 1, 0);
  const review = accessoryReview([[2, 0, 1]], points, true);
  assert.deepEqual(review, {
    count: 1,
    regions: ["Wrist openings"],
    triangles: [
      [0, 1, 0],
      [0, 0, 0],
      [1, 0, 0],
    ],
  });
  assert.deepEqual(accessoryReview([[0, 1, 2]], points, false).regions, [
    "Shoe lining",
  ]);
  for (const bad of [[], [[0, 1]], [[0, 1, 3]], [[0, 1, -1]], [[0, 1, 1.5]]])
    assert.equal(accessoryReview(bad, points, false), undefined);
  points[8] = NaN;
  assert.equal(accessoryReview([[2, 0, 1]], points, false), undefined);
  assert.equal(review.triangles[0][2], 0);
});

test("inspection groups both sides of UV seams, even when a bridge is last", () => {
  const views = openingViews([
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [4, 0, 0],
    [4, 1, 0],
    [4, 1, 1],
    [2, 1, 0],
    [3, 0, 0],
    [3, 1, 0],
    [1, 0, 0],
    [2, 1, 0],
    [1, 1, 0],
    [1, 1, 0],
    [1, 0, 0],
    [0, 0, 0],
  ]);
  assert.equal(views.length, 2);
  assert.deepEqual(views[0].center.toArray(), [1.5, 0.5, 0]);
  assert.equal(views[0].span, Math.sqrt(10));
  assert.equal(views[0].normal.z, 1);
  assert.deepEqual(views[1].center.toArray(), [4, 0.5, 0.5]);
  assert.equal(views[1].normal.x, 1);
  assert.deepEqual(openingViews([]), []);
});
