import test from "node:test";
import assert from "node:assert/strict";
import {
  FabricPreview,
  previewLayers,
  samplePose,
  trimPreviews,
  SpacingCache,
  spacingKey,
} from "../src/playback.ts";

test("ending setup during or after a copy never resurrects the hidden source", () => {
  for (const loaded of [false, true]) {
    const layer = () => ({ mesh: { visible: true } });
    const layers = new Map([
      ["body", layer()],
      ["source", layer()],
      ["shirt", layer()],
    ]);
    let items = new Map([
      ["source", { visible: true }],
      ["shirt", { visible: true }],
    ]);
    const visible = () =>
      [...layers].filter(([, l]) => l.mesh.visible).map(([id]) => id);
    const current = () => ({ items, body: false });
    let draws = 0;
    const end = previewLayers(layers, current, () => draws++);
    assert.deepEqual(visible(), ["body", "source", "shirt"]);
    items = new Map([
      ["source", { visible: false }],
      ["shirt", { visible: true }],
      ["copy", { visible: true }],
    ]);
    if (loaded) layers.set("copy", layer());
    end();
    if (!loaded) layers.set("copy", layer());
    assert.deepEqual(visible(), ["shirt", "copy"]);
    const exit = previewLayers(layers, current, () => draws++, "copy");
    assert.deepEqual(visible(), ["copy"]);
    items.delete("copy");
    items.get("source").visible = true;
    exit();
    assert.deepEqual(visible(), ["source", "shirt"]);
    assert.equal(draws, 4);
  }
});

test("fabric changes share spacing only for the same surface, order and draft", () => {
  const layers = new Map([
    ["shirt", { revision: 1, spacingRevision: 1 }],
    ["jacket", { revision: 2, spacingRevision: 2 }],
  ]);
  const key = (n, draft) =>
    spacingKey([["shirt", 1], ["jacket", n]], layers, draft);
  const original = key(2);
  assert.notEqual(key(3), original);
  layers.get("jacket").revision = 3;
  assert.equal(key(3), original);
  assert.notEqual(key(3, 5), original);
  assert.notEqual(key(3, 5), key(3, 6));
  assert.notEqual(spacingKey([["jacket", 3], ["shirt", 1]], layers), original);
  assert.notEqual(spacingKey([["jacket", 3]], layers), original);
  layers.get("jacket").spacingRevision = 3;
  assert.notEqual(key(3), original);
});

test("fabric is opt-in even when another wardrobe reuses the same pose", () => {
  const fabric = new FabricPreview();
  assert.equal(fabric.value, false);
  assert.equal(fabric.showPose(), false);
  assert.equal(fabric.showPose(true), false);
  assert.equal(fabric.toggle(), true);
  fabric.reset();
  assert.equal(fabric.value, false);
  assert.equal(fabric.showPose(), false);
  assert.equal(fabric.toggle(), true);
  fabric.showPose(true);
  fabric.reset();
  assert.equal(fabric.showPose(), false);
});

test("bone diagnostics respect fabric comparisons on the next pose", () => {
  const fabric = new FabricPreview();
  assert.equal(fabric.toggle(), true);
  assert.equal(fabric.value, true);
  assert.equal(fabric.showPose(true), false);
  assert.equal(fabric.showPose(), true);
  assert.equal(fabric.toggle(), false);
  assert.equal(fabric.showPose(true), false);
  assert.equal(fabric.showPose(), false);
  // Switching directly from a diagnostic always reveals the fabric.
  assert.equal(fabric.toggle(), true);
  assert.equal(fabric.showPose(true), false);
  assert.equal(fabric.toggle(), true);
  assert.equal(fabric.value, true);
  assert.equal(fabric.showPose(), true);
});

test("spacing retains recent layer orders within a byte budget", () => {
  const cache = new SpacingCache(12);
  const a = new ArrayBuffer(6),
    b = new ArrayBuffer(6);
  cache.store("jacket:1/jeans:1", a);
  cache.store("jeans:1/jacket:1", b);
  assert.equal(cache.get("jacket:1/jeans:1"), a);
  cache.store("jacket:2/jeans:1", new ArrayBuffer(5));
  assert.equal(cache.get("jeans:1/jacket:1"), undefined);
  cache.store("jacket:2/jeans:1", b);
  cache.store("huge", new ArrayBuffer(32));
  assert.equal(cache.get("huge"), undefined);
  assert.equal(cache.get("jacket:1/jeans:1"), a);
  assert.equal(cache.get("jacket:2/jeans:1"), b);
});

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

test("spacing queues only the last slider request and recovers after failure", async () => {
  const cache = new SpacingCache();
  let selected = 0;
  let release;
  const calls = [];
  const submit = (n) => cache.compute(
    () => n === selected,
    async () => {
      calls.push(n);
      if (n === 0) await new Promise((resolve) => { release = resolve; });
      if (n === 3) throw new Error("cancelled");
      return new ArrayBuffer(n);
    },
  );
  const first = submit(0);
  const old = submit(++selected);
  const last = submit(++selected);
  assert.deepEqual(calls, [0]);
  release();
  await first;
  assert.equal(await old, undefined);
  assert.equal((await last).byteLength, 2);
  assert.deepEqual(calls, [0, 2]);
  await assert.rejects(submit(++selected), /cancelled/);
  assert.equal((await submit(++selected)).byteLength, 4);
});
