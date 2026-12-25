// Binary producer for the ignored Rust preview_body_contacts regression.
// Stream a frame at a time, keeping private profiles and clips off disk.
import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import {
  bodyContacts,
  fabricMotion,
  skinGuard,
  skinPoint,
} from "../src/movement.ts";
import { layerClearance, layerGuard } from "../src/layer-guard.ts";
import { motionRoom } from "../src/layer-room.ts";

const root = process.argv[2];
const read = (file) => readFileSync(join(root, file));
const clips = JSON.parse(read("clips.json"));
const thickness = existsSync(join(root, "stack.json"))
  ? JSON.parse(read("stack.json"))
  : undefined;
const boneNames = JSON.parse(read("bones.json"));
const width = 16 * boneNames.length;
const stride = Number(process.env.ASSDRIP_QA_STRIDE ?? 1);
assert.ok(Number.isSafeInteger(stride) && stride > 0 && width > 0);
// A dynamic run must integrate every intervening frame. Each mask is
// indexed by the original points, even when render corners are split.
const fabric = existsSync(join(root, "fabric.json"))
  ? JSON.parse(read("fabric.json"))
  : undefined;
if (fabric) {
  assert.equal(stride, 1, "Dynamic motion requires every frame");
  assert.equal(thickness, undefined, "Measure painted panels separately");
  for (const clip of clips) {
    const dt = fabric.seconds[clip];
    assert.ok(Number.isFinite(dt) && dt > 0 && dt <= 0.1);
  }
  if ("gravity" in fabric)
    assert.ok(
      Number.isFinite(fabric.gravity) &&
        fabric.gravity >= 0 &&
        fabric.gravity <= 2,
    );
  if ("response" in fabric) {
    for (const key of ["stiffness", "damping", "inertia"]) {
      const value = fabric.response[key];
      assert.ok(Number.isFinite(value) && value >= 0 && value <= 100);
    }
  }
}

function send(values) {
  const buffer = Buffer.from(
    values.buffer,
    values.byteOffset,
    values.byteLength,
  );
  return new Promise((resolve, reject) =>
    process.stdout.write(buffer, (error) =>
      error ? reject(error) : resolve(),
    ),
  );
}

async function mesh(file) {
  const data = Uint8Array.from(read(file)).buffer;
  const [version, n, size, total, slots] = new Uint32Array(data, 0, 5);
  assert.ok([2, 3].includes(version) && size % 3 === 0);
  const verts = new Float32Array(data, (5 + slots) * 4, n * 12);
  const indices = new Uint32Array(
    data,
    verts.byteOffset + verts.byteLength,
    size,
  );
  const table = new Float32Array(
    data,
    indices.byteOffset + indices.byteLength,
    total * 2,
  );
  const positions = new Float32Array(3 * n);
  await send(Uint32Array.of(n, size / 3));
  for (let i = 0; i < n; i++)
    positions.set(verts.subarray(12 * i, 12 * i + 3), 3 * i);
  await send(positions);
  await send(indices);
  return {
    verts,
    indices,
    table,
    pose(palette, stack) {
      for (let i = 0; i < n; i++)
        skinPoint(verts, table, palette, i, positions, i * 3, 0, stack);
      return send(positions);
    },
  };
}

const ids = readdirSync(root)
  .flatMap((file) => /^item-(\d+)\.bin$/.exec(file)?.slice(1) ?? [])
  .map(Number)
  .sort((a, b) => a - b);
assert.ok(ids.length > 0);
await send(Uint32Array.of(ids.length));
const body = await mesh("body.bin");
const contacts = bodyContacts(body.verts, body.table);
const models = [];
if (thickness) assert.equal(thickness.length, ids.length);
for (const id of ids) {
  await send(Uint32Array.of(id));
  const item = await mesh(`item-${id}.bin`);
  const solver = fabric
    ? fabricMotion(
        item.verts,
        item.table,
        read(`fabric-${id}.bin`),
        item.indices,
        boneNames,
      )
    : undefined;
  const guard = fabric
    ? undefined
    : skinGuard(item.verts, item.table, item.indices, undefined, boneNames);
  const offset =
    solver?.result ?? guard?.result ?? new Float32Array(item.verts.length / 4);
  let stack;
  if (thickness) {
    const points = new Float32Array(
      Uint8Array.from(read(`stack-${id}.bin`)).buffer,
    );
    stack = new Float32Array(offset.length);
    for (let i = 0; i < stack.length; i += 3) {
      const start = 3 * item.verts[i * 4 + 10];
      assert.ok(start + 3 <= points.length);
      stack.set(points.subarray(start, start + 3), i);
    }
  }
  models.push({ item, solver, guard, offset, stack });
}
let rooms;
if (thickness) {
  const layers = models.map(({ item, stack, guard }, id) => ({
    ...item,
    stack,
    movement: guard,
    thickness: thickness[id],
  }));
  rooms = motionRoom(body.verts, layers);
  for (const [i, layer] of layers.entries()) {
    const model = models[i];
    model.room = rooms.get(layer.verts);
    if (model.room) layer.stack = model.room.stack;
    model.protect = layerGuard(
      layer,
      layers.slice(0, i),
      rooms.starts.get(layer.verts),
    );
    model.clearance =
      model.room?.clearance ?? layerClearance(i < layers.length - 1, i > 0);
  }
}
for (const i of clips.keys()) {
  const palette = new Float32Array(
    Uint8Array.from(read(`clip-${i}.bin`)).buffer,
  );
  const count = palette.length / width;
  assert.ok(Number.isInteger(count) && count > 0);
  const frames = Array.from({ length: count }, (_, n) => n).filter(
    (n) => n % stride === 0 || n + 1 === count,
  );
  await send(Uint32Array.of(frames.length));
  for (const n of frames) {
    const pose = palette.subarray(width * n, width * (n + 1));
    await send(Uint32Array.of(n));
    await body.pose(pose);
    contacts.poseBody(pose);
    for (const model of models) {
      const { guard, offset, stack, protect, clearance, room } = model;
      model.solver?.advance(
        pose,
        n === 0 ? 0 : fabric.seconds[clips[i]],
        contacts,
        undefined,
        fabric.gravity ?? 1,
        false,
        fabric.response,
      );
      guard?.advance(
        pose,
        contacts,
        room?.stack ?? stack,
        clearance,
        !!(room || rooms?.starts.has(model.item.verts)),
      );
      protect?.(pose);
      model.display = room?.render(pose, offset) ?? offset;
    }
    rooms?.settle?.(pose, contacts);
    for (const { item, stack, display } of models) {
      await item.pose(pose, stack);
      await send(display);
    }
  }
}
