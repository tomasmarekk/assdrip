import test from "node:test";
import assert from "node:assert/strict";
import { ContactFrames } from "../src/contact-frames.ts";
import { ContactMap } from "../src/contact-map.ts";
import { skinGuard, bodyContacts } from "../src/movement.ts";
import { cadence } from "../src/playback.ts";

const palette = Float32Array.of(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1);
function source() {
  const n = 160 * 160;
  const verts = new Float32Array((n + 1) * 12);
  for (let i = 0; i < n; i++)
    verts.set(
      [
        (i % 160) * 0.001,
        Math.floor(i / 160) * 0.001,
        -0.003,
        0,
        0,
        1,
        0,
        0,
        0,
        2,
        2 * (n - i),
        i === 12880 ? 1 : 0,
      ],
      i * 12,
    );
  verts.set(verts.subarray(12 * 12881, 12 * 12882), 12 * n);
  const keys = Float32Array.from([
    ...palette,
    ...palette,
    ...palette,
    ...palette,
  ]);
  keys[62] = 0.008;
  return {
    body: {
      verts: Float32Array.of(0.08, 0.08, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0),
      table: Float32Array.of(0, 1),
    },
    cloth: { verts, table: Float32Array.of(0, 0.5, 1, 0.5) },
    indices: Uint32Array.of(12880, n, 12882),
    names: [],
    keys,
    frames: 2,
    fps: 30,
  };
}

test("contact baking falls back on missing brackets and discards late frames after a change", () => {
  const prior = globalThis.Worker;
  const tasks = [];
  globalThis.Worker = class {
    postMessage(data) {
      tasks.push(this);
      this.request = data;
    }
    terminate() {
      this.stopped = true;
    }
  };
  try {
    const cache = new ContactFrames();
    const clip = source();
    assert.deepEqual(cadence(12, 5), { steps: 3, count: 13 });
    cache.prepare(clip);
    cache.prepare({ ...clip });
    assert.equal(tasks.length, 1);
    const out = Float32Array.of(7, 8, 9);
    const verts = clip.cloth.verts;
    const lookup = new Float32Array(4096 * Math.ceil(verts.length / 3072));
    tasks[0].onmessage({
      data: { i: 0, data: Float32Array.of(1, 2, 3), lookup },
    });
    assert.equal(cache.playback(verts, 0)?.lookup, lookup);
    assert.equal(cache.playback(verts, 0.5), undefined);
    assert.equal(cache.playback(verts.slice(), 0), undefined);
    assert.equal(cache.sample(0.5, out), false);
    assert.deepEqual([...out], [7, 8, 9]);
    tasks[0].onmessage({ data: { i: 2, data: Float32Array.of(0, 4, 0) } });
    assert.equal(cache.sample(0.25, out), true);
    assert.deepEqual([...out], [0.75, 2.5, 2.25]);
    assert.deepEqual(cache.playback(verts, 0.25).data, out);
    assert.deepEqual([...cache.playback(verts, 0).data], [1, 2, 3]);
    tasks[0].onmessage({ data: { i: 1, data: Float32Array.of(0, 0, 1) } });
    assert.equal(cache.sample(0.5, out), true);
    assert.deepEqual([...out], [0, 0, 1]);
    assert.equal(cache.sample(0.75, out), true);
    assert.deepEqual([...out], [0, 2, 0.5]);
    cache.prepare({ ...clip, keys: clip.keys.slice() });
    assert.equal(tasks[0].stopped, true);
    assert.equal(cache.playback(verts, 0), undefined);
    tasks[0].onmessage({ data: { i: 0, data: Float32Array.of(1, 2, 3) } });
    assert.equal(cache.sample(0, out), false);
    tasks[1].onmessage({ data: { i: 0, data: Float32Array.of(2, 2, 2) } });
    tasks[1].onmessage({ data: null });
    assert.equal(cache.playback(verts, 0), undefined);
    assert.equal(tasks[1].stopped, true);
    assert.equal(cache.sample(0, out), true);
    assert.deepEqual([...out], [2, 2, 2]);
    cache.reset();
    assert.equal(cache.sample(0, out), false);
  } finally {
    if (prior) globalThis.Worker = prior;
    else delete globalThis.Worker;
  }
});

test("worker grid replay and shader texture addresses reproduce the complete per-corner solve", async () => {
  const clip = source(),
    { body, cloth, indices, keys } = clip;
  const emitted = [];
  const host = globalThis.self;
  globalThis.self = {
    postMessage(data) {
      emitted.push(data);
    },
  };
  try {
    await import("../src/contact-worker.ts");
    self.onmessage({ data: clip });
  } finally {
    if (host) globalThis.self = host;
    else delete globalThis.self;
  }
  assert.equal(emitted.length, 4);
  assert.deepEqual(
    emitted.slice(0, 3).map((v) => v.i),
    [0, 2, 1],
  );
  assert.equal(emitted[3], null);
  const bp = bodyContacts(body.verts, body.table);
  const guard = skinGuard(cloth.verts, cloth.table, indices);
  const map = new ContactMap();
  assert.equal(map.update(cloth.verts, guard.field, 1), false);
  assert.equal(map.update(cloth.verts, emitted[0], 1), false);
  assert.ok(map.update(cloth.verts, emitted[0], 4096));
  const firstTexture = map.uniforms.contactLookup.value;
  assert.equal(firstTexture.image.data, emitted[0].lookup);
  const exact = new ContactMap();
  assert.ok(exact.update(cloth.verts, guard.field, 4096));
  assert.deepEqual(
    firstTexture.image.data,
    exact.uniforms.contactLookup.value.image.data,
  );
  exact.dispose();
  for (let i = 0; i < 2; i++) {
    const pose = keys.subarray(32 * i, 32 * (i + 1));
    bp.poseBody(pose);
    guard.advance(pose, bp);
    const full = guard.result.slice();
    assert.ok(full.at(-1) > 0);
    guard.result.fill(99);
    guard.field.data.set(emitted[i].data);
    guard.field.replay();
    assert.deepEqual(guard.result, full);
    assert.ok(map.update(cloth.verts, guard.field, 4096));
    assert.ok(map.uniforms.useMotionGrid.value);
    assert.equal(map.uniforms.contactLookup.value, firstTexture);
    const lookup = map.uniforms.contactLookup.value.image.data;
    const data = map.uniforms.motionGrid.value.image.data;
    for (let p = 0; p < full.length; p++) {
      const start = Math.floor(p / 3) * 16;
      let value = 0;
      for (let k = 0; k < 8; k++)
        value += lookup[start + k + 8] * data[4 * lookup[start + k] + (p % 3)];
      assert.ok(Math.abs(value * 1.13 - full[p]) < 1e-8);
    }
    map.disable();
    assert.equal(map.uniforms.useMotionGrid.value, false);
  }
  map.dispose();
  assert.equal(map.uniforms.motionGrid.value, null);
  assert.equal(map.uniforms.contactLookup.value, null);
});
