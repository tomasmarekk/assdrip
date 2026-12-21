import test from "node:test";
import assert from "node:assert/strict";
import { hex, linear, overrides } from "../src/finish.ts";

test("the hex field converts sRGB to linear factors and back without rounding drift", () => {
  for (let i = 0; i < 256; i++) {
    const code = "#" + i.toString(16).padStart(2, "0").repeat(3);
    assert.equal(hex(linear(code)), code);
  }
  assert.ok(Math.abs(linear("808080")[1] - 0.21586) < 0.00001);
  for (const code of ["#27", "aaaaaa00", "12345z", "##abcd"])
    assert.equal(linear(code), null);
});
test("editing a second slot keeps earlier edits and original resets remove only their slot", () => {
  const base = { color: [1, 1, 1], metallic: 0, roughness: 0.6 };
  const tint = { ...base, color: linear("#980078") };
  const matte = { ...base, roughness: 0.92 };
  const slots = [
    { ...tint, original: base, name: "Silk", base: 3 },
    { ...base, name: "Thread" },
  ];
  assert.deepEqual(overrides(slots, [slots[0], matte]), { 0: tint, 1: matte });
  assert.deepEqual(overrides(slots, [base, matte]), { 1: matte });
  assert.deepEqual(overrides(slots, [base, base]), {});
});
