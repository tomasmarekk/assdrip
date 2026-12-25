import assert from "node:assert/strict";
import test from "node:test";
import { currentStack, fittedStack, stackSpots } from "../src/stack-check.ts";

test("outfit checks follow fitted visible order and reject stale bodies, layers and revisions", () => {
  const layers = [
    { id: "shirt", fit: true, visible: true, revision: 1 },
    { id: "sleeve", fit: false, visible: true, revision: 2 },
    { id: "scarf", fit: true, visible: false, revision: 3 },
    { id: "coat", fit: true, visible: true, revision: 4 },
  ];
  const report = {
    profile: "a",
    pieces: [
      ["shirt", 1],
      ["coat", 4],
    ],
  };
  assert.deepEqual(fittedStack(layers), [layers[0], layers[3]]);
  assert.ok(currentStack(report, "a", layers));
  assert.ok(!currentStack(report, "b", layers));
  assert.ok(!currentStack(report, "a", layers.toReversed()));
  layers[2].visible = true;
  assert.ok(!currentStack(report, "a", layers));
  layers[2].visible = false;
  layers[0].revision++;
  assert.ok(!currentStack(report, "a", layers));
});

test("navigation focuses distinct locations while all sampled spaced faces stay highlighted", () => {
  const tri = (x) => [
    [x, 1, 0.02],
    [x + 0.03, 1, 0.02],
    [x, 1.03, 0.02],
  ];
  const contact = { count: 800, marks: [tri(0), tri(0.01), tri(0.2)] };
  const spots = stackSpots(contact);
  assert.equal(spots.length, 2);
  assert.equal(spots[0].faces.length, 9);
  assert.equal(spots[0].lines[0], spots[0].lines.at(-1));
  assert.ok(Math.abs(spots[1].center.x - 0.21) < 1e-8);
  assert.ok(Math.abs(spots[1].center.z - 0.02) < 1e-8);
  assert.equal(contact.count, 800);
});
