import { test } from "node:test";
import assert from "node:assert/strict";
import { continuesBrush, brushRefresh, quickAction, shortcut } from "../src/session.ts";

test("Windows letter shortcuts work without a scan code or during layout changes", () => {
  const match = (key, code, isComposing = false) =>
    shortcut({ key, code, isComposing }, "v");
  assert.ok(match("v", ""));
  assert.ok(match("V", "Unidentified"));
  assert.ok(match("Unidentified", "KeyV"));
  assert.ok(!match("v", "KeyV", true));
  assert.ok(!match("x", "KeyV"));
  assert.ok(!match("Dead", ""));
});

test("only active movement strokes can reuse a surface during painting", () => {
  for (const tool of [
    "pin",
    "loosen",
    "cord",
    "fixCord",
    "pair",
    "fixPair",
    "hem",
    "fixHem",
  ]) {
    const action = { type: "brush", id: "tie", stroke: { tool, revision: 3 } };
    assert.deepEqual(brushRefresh(action, "tie", 3), {
      id: "tie",
      revision: 3,
      fabric: true,
    });
    assert.equal(brushRefresh(action, "tie", 2), undefined);
    assert.equal(brushRefresh(action, "shirt", 3), undefined);
  }
  for (const tool of [
    "inflate",
    "target",
    "freeze",
    "thaw",
    "move",
    "relax",
    "other",
  ]) {
    assert.equal(
      brushRefresh(
        { type: "brush", id: "tie", stroke: { tool, revision: 3 } },
        "tie",
        3,
      ),
      undefined,
    );
  }
  assert.equal(
    brushRefresh({ type: "history", id: "tie" }, "tie", 3),
    undefined,
  );
  assert.equal(
    brushRefresh({ type: "endBrush", id: "tie", discard: true }, "tie", 3),
    undefined,
  );
  assert.deepEqual(brushRefresh({ type: "fabric", id: "tie" }, "tie", 3), {
    id: "tie",
    revision: 3,
    fabric: true,
  });
});

test("Done reuses the accepted brush surface, Discard restores from Rust", () => {
  const end = { type: "endBrush", id: "shirt", discard: false };
  assert.deepEqual(brushRefresh(end, "shirt", 7), {
    id: "shirt",
    revision: 7,
    fabric: false,
  });
  assert.equal(brushRefresh({ ...end, discard: true }, "shirt", 7), undefined);
  assert.equal(brushRefresh(end, "other", 7), undefined);
});

test("changing gravity after painting keeps the brush group and revision alive", () => {
  for (const type of ["brush", "fabric", "gravity", "history", "endBrush"]) {
    assert.equal(continuesBrush("tie", { type, id: "tie", revision: 3 }), true);
    assert.equal(
      continuesBrush("tie", { type, id: "shirt", revision: 3 }),
      false,
    );
  }
  assert.equal(quickAction("gravity"), true);
  for (const type of ["save", "setLayering", "detail", "remove", "open"]) {
    assert.equal(continuesBrush("tie", { type, id: "tie" }), false);
  }
});
