import { test } from "node:test";
import assert from "node:assert/strict";
import { continuesBrush, quickAction } from "../src/session.ts";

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
