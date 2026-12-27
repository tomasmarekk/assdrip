import test from "node:test";
import assert from "node:assert/strict";
import { send } from "../src/api.ts";

test("library outages do not suppress a completed operation or replay a write", async (t) => {
  const actions = [];
  const warnings = [];
  const report = (warning, current) => {
    warnings.push(warning);
    assert.deepEqual(current.clips, warning ? [] : ["Walk"]);
  };
  const problem = "Could not list motions. Invalid file.";
  globalThis.window = {
    __TAURI_INTERNALS__: {
      async invoke(method, { action }) {
        assert.equal(method, "dispatch");
        actions.push(action.type);
        if (action.type === "open") throw new Error("Missing file");
        if (action.type === "history") return { message: "Ready.", clips: ["Walk"] };
        const message = action.type === "save" ? "Wardrobe saved in Example" : "";
        return {
          actionMessage: message,
          libraryWarning: problem,
          message: [message, problem].filter(Boolean).join("\n"),
          result: action.type,
          dirty: false,
          clips: [],
        };
      },
    },
  };
  t.after(() => { delete globalThis.window; });
  const commands = ["save", "publish", "brush", "reviewMask", "checkOutfit", "stage"];
  for (const type of commands) {
    const reply = await send({ type }, report);
    assert.equal(reply.result, type);
    assert.equal(reply.message, type === "save" ? "Wardrobe saved in Example" : "");
    assert.equal(reply.dirty, false);
  }
  await assert.rejects(send({ type: "open" }, report), /Missing file/);
  assert.deepEqual(warnings, commands.map(() => problem));
  assert.equal((await send({ type: "history" }, report)).message, "Ready.");
  assert.equal(warnings.at(-1), "");
  assert.deepEqual(actions, [...commands, "open", "history"]);
});
