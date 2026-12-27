// Exercise decodeFrame itself without importing the renderer or starting a UI.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { join } from "node:path";

const [reference, fixtures, binary, abi, capture] = process.argv.slice(2);
const { decodeFrame } = await import(pathToFileURL(reference).href);

const LIMIT = 32 * 1024 * 1024;
const child = spawn(binary, [abi], { stdio: ["pipe", "inherit", "inherit"] });
const finished = once(child, "exit");
let seed = 0x7d1957;
function random() {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
  return seed;
}
function below(limit) {
  return Math.floor((random() * limit) / 2 ** 32);
}
function raw(n, count) {
  const b = Buffer.alloc(12 + n * 12 + count * 4);
  b.writeUInt32LE(2);
  b.writeUInt32LE(n, 4);
  b.writeUInt32LE(count, 8);
  return b;
}
function fromMesh(file) {
  const mesh = readFileSync(join(fixtures, "fixed/data", file + ".admesh"));
  assert.equal(mesh.toString("ascii", 0, 4), "ADM1");
  const n = mesh.readUInt32LE(4), faces = mesh.readUInt32LE(8);
  const bytes = raw(n, 3 * faces);
  for (let i = 0; i < 3 * n; ++i)
    bytes.writeFloatLE(mesh.readDoubleLE(32 + 8 * i), 12 + 4 * i);
  for (let i = 0; i < faces; ++i) {
    const off = 32 + 24 * n + 16 * i;
    mesh.copy(bytes, 12 + 12 * n + 12 * i, off, off + 12);
  }
  return bytes;
}
function word(bytes, offset, value) {
  const b = Buffer.from(bytes);
  b.writeUInt32LE(value, offset);
  return b;
}
function envelope(data, alignment) {
  const text = '{"fields":[["Height",170,100,250,179]]}';
  const json = Buffer.from(text + " ".repeat((alignment - text.length - 4) & 7));
  const frame = Buffer.alloc(4 + json.length + data.length);
  frame.writeUInt32LE(json.length);
  json.copy(frame, 4);
  data.copy(frame, 4 + json.length);
  return frame;
}
function* cases() {
  const t = raw(3, 3);
  t.writeFloatLE(1, 24);
  t.writeFloatLE(1, 40);
  t.writeUInt32LE(1, 52);
  t.writeUInt32LE(2, 56);
  for (let a = 0; a < 8; ++a) yield ["triangle", t, true];
  yield ["single vertex", raw(1, 3), true];
  yield ["two vertices", raw(2, 6), true];
  for (const file of ["body", "vest"]) {
    const b = fromMesh(file);
    yield [file, b, true];
    yield [file + " last vertex", word(b, 8 + b.readUInt32LE(4) * 12, 0xff800000), false];
    yield [file + " last index", word(b, b.length - 4, b.readUInt32LE(4)), false];
  }
  yield ["zero vertices", raw(0, 3), false];
  yield ["zero indices", raw(3, 0), false];
  for (const k of [1, 2, 4, 5, 7]) yield ["non-triangle", raw(3, k), false];
  for (const k of [0, 1, 2, 3, 4, 0x40000003, 0x80000003, 0xffffffff]) {
    yield ["version", word(t, 0, k), k === 2];
    yield ["vertices", word(t, 4, k), k === 3];
    yield ["indices", word(t, 8, k), k === 3];
  }
  for (let n = 0; n < t.length; ++n) yield ["short", t.subarray(0, n), false];
  for (let n = 1; n <= 16; ++n) yield ["trailing", Buffer.concat([t, Buffer.alloc(n)]), false];
  for (let i = 12; i < 48; i += 4) {
    for (const k of [0, 0x80000000, 1, 0x80000001, 0x007fffff, 0x00800000, 0x7f7fffff, 0xff7fffff])
      yield ["finite", word(t, i, k), true];
    for (const k of [0x7f800000, 0xff800000, 0x7f800001, 0xff800001, 0x7fc00000, 0xffffffff])
      yield ["nonfinite", word(t, i, k), false];
  }
  for (let i = 48; i < t.length; i += 4)
    for (const k of [0, 1, 2, 3, 4, 0x80000000, 0xffffffff])
      yield ["index", word(t, i, k), k < 3];
  for (let i = 0; i < t.length * 8; ++i) {
    const b = Buffer.from(t);
    b[i >> 3] ^= 1 << (i & 7);
    yield ["bit flip", b];
  }
  const sizes = new Set();
  for (let i = 0; i < 4096; ++i) {
    const n = 1 + below(128), count = 3 + 3 * below(128);
    sizes.add([n, count].join(","));
    const b = raw(n, count);
    for (let j = 0; j < 3 * n; ++j) b.writeFloatLE((random() - 0x80000000) / 2 ** 29, 12 + 4 * j);
    for (let j = 0; j < count; ++j) b.writeUInt32LE(below(n), 12 + 12 * n + 4 * j);
    yield ["generated", b, true];
    for (let k = 0; k < 3; ++k)
      yield ["word flip", word(b, below(b.length / 4) * 4, random())];
  }
  assert.ok(sizes.size >= 3000, "poor coverage of mesh sizes");
  // Exact legal raw lengths are multiples of 12. The UI decoder has no
  // standalone size policy. The native reader caps the complete response.
  const chunks = Math.floor(LIMIT / 12);
  yield ["below raw cap", raw(chunks - 2, 3), true];
  yield ["exact cap, invalid length", Buffer.alloc(LIMIT), false];
  yield ["over raw cap", raw(chunks - 1, 3), true];
}
let total = 0, accepted = 0, oversized = 0;
const alignments = new Set();
async function send(name, frame, expected) {
  const start = 4 + frame.readUInt32LE(0);
  alignments.add(start & 7);
  let valid = false;
  try {
    decodeFrame(frame.buffer.slice(frame.byteOffset, frame.byteOffset + frame.length));
    valid = true;
  } catch (e) {
    if (!(e instanceof RangeError) && !/^Invalid preview (mesh|response)\.$/.test(e.message)) throw e;
  }
  if (expected !== undefined) assert.equal(valid, expected, name);
  if (valid && frame.length - start > LIMIT) ++oversized;
  const verdict = valid && frame.length - start <= LIMIT;
  accepted += Number(verdict);
  const label = Buffer.from(++total + " " + name);
  const packet = Buffer.alloc(6 + label.length);
  packet.writeUInt32LE(frame.length);
  packet[4] = label.length;
  packet[5] = Number(verdict);
  label.copy(packet, 6);
  child.stdin.write(packet);
  if (!child.stdin.write(frame)) await once(child.stdin, "drain");
}
try {
  for (const [name, data, expected] of cases()) {
    await send(name, envelope(data, total & 7), expected);
  }
  if (capture) {
    const frame = readFileSync(capture);
    assert.ok(frame.length <= LIMIT);
    await send("isolated UE frame", frame, true);
    const data = frame.subarray(4 + frame.readUInt32LE());
    const end = 12 + 12 * data.readUInt32LE(4);
    for (const offset of [12, end - 4])
      await send("UE coordinate mutation", envelope(word(data, offset, 0x7fc00000), total & 7), false);
    for (const offset of [end, data.length - 4])
      await send("UE index mutation", envelope(word(data, offset, data.readUInt32LE(4)), total & 7), false);
    await send("UE truncation", envelope(data.subarray(0, -1), total & 7), false);
  }
  assert.equal(alignments.size, 8);
  assert.equal(oversized, 1);
  child.stdin.end(Buffer.alloc(6));
  const [code] = await finished;
  assert.equal(code, 0);
  console.log("PASS", { total, accepted, rejected: total - accepted, expectedCapDifferences: oversized, alignments: alignments.size, captureCases: capture ? 6 : 0 });
} finally {
  if (child.exitCode === null) child.kill();
}
