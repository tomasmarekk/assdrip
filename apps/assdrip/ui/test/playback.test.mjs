import test from "node:test";
import assert from "node:assert/strict";
import { samplePose, trimPreviews } from "../src/playback.ts";

test("a 30 Hz walk renders eight distinct poses per interval at 240 Hz", () => {
  const palette = new Float32Array(2 * 16);
  const data = Float32Array.from(
    { length: 3 * palette.length },
    (_, i) => i / 2,
  );
  const samples = [];
  for (let i = 0; i <= 16; ++i) {
    samplePose(palette, data, i / 8);
    samples.push(palette[12]);
    assert.equal(palette[28], 14 + i * 2);
    if (i % 8 === 0) {
      const start = (i / 8) * palette.length;
      assert.deepEqual(palette, data.slice(start, start + palette.length));
    }
  }
  assert.equal(new Set(samples).size, 17);
});

test("cycling 100 outfits releases stale and least recently used previews only", () => {
  const layers = new Map(),
    items = new Map(),
    removed = new Set();
  for (let i = 0; i <= 100; ++i) {
    const id = i === 0 ? "body" : String(i);
    layers.set(id, {
      revision: 1,
      bytes: i === 99 ? 1024 : 32,
      lastShown: i,
      dispose() {
        assert.ok(!removed.has(id));
        removed.add(id);
      },
    });
    if (i > 0) items.set(id, { visible: i <= 2, revision: i === 100 ? 2 : 1 });
  }
  trimPreviews(layers, items, 64);
  assert.deepEqual([...layers.keys()], ["body", "1", "2", "97", "98"]);
  assert.equal(removed.size, 96);
  trimPreviews(layers, items, 0);
  assert.deepEqual([...layers.keys()], ["body", "1", "2"]);
});
