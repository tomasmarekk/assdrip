import type { PackedField } from "./contact-lookup.ts";
import { cadence } from "./playback.ts";
// Contact corrections for an unpainted solo garment are independent of
// previous frames. Cache the small material grid, never a copy of the
// posed render mesh. A seek or a paused editing session always solves
// the exact pose on the main thread.
type Surface = { verts: Float32Array; table: Float32Array };
export type ContactClip = {
  body: Surface;
  cloth: Surface;
  indices: Uint32Array;
  names: readonly string[];
  keys: Float32Array;
  frames: number;
  fps: number;
};

export class ContactFrames {
  private packed?: PackedField;
  private fields: Float32Array[] = [];
  private worker?: Worker;
  private step = 1;
  private source?: ContactClip;
  reset() {
    this.worker?.terminate();
    this.worker = undefined;
    this.fields = [];
    this.packed = undefined;
    this.source = undefined;
  }
  prepare(source?: ContactClip) {
    if (
      source &&
      this.source?.keys === source.keys &&
      this.source.body.verts === source.body.verts &&
      this.source.cloth.verts === source.cloth.verts &&
      this.source.fps === source.fps &&
      this.source.frames === source.frames
    )
      return;
    this.reset();
    if (!source || typeof Worker === "undefined") return;
    const { cloth, body, keys, indices, frames, fps } = source;
    // Structured clone copies the complete backing stores. The index
    // of a reduced draw may have its own array, separate from the mesh.
    const stores = new Set([
      cloth.verts.buffer,
      cloth.table.buffer,
      body.verts.buffer,
      body.table.buffer,
      keys.buffer,
      indices.buffer,
    ]);
    let bytes = 0;
    for (const store of stores) bytes += store.byteLength;
    if (
      bytes > 128 * 1024 * 1024 ||
      frames < 2 ||
      !(fps > 0) ||
      cloth.verts.length <= 24000 * 12
    )
      return;
    this.step = cadence(fps, frames).steps;
    this.source = source;
    try {
      const worker = new Worker(
        new URL("./contact-worker.ts", import.meta.url),
        { type: "module" },
      );
      this.worker = worker;
      const finish = () => {
        worker.terminate();
        if (this.worker === worker) this.worker = undefined;
      };
      worker.onerror = finish;
      worker.onmessage = (
        e: MessageEvent<{
          i: number;
          data: Float32Array;
          lookup?: Float32Array;
        } | null>,
      ) => {
        if (this.worker !== worker) return;
        if (!e.data) finish();
        else {
          const { i, data, lookup } = e.data;
          if (
            i === 0 &&
            lookup?.length === 4096 * Math.ceil(cloth.verts.length / 3072)
          )
            this.packed = { lookup, data: new Float32Array(data.length) };
          this.fields[i] = data;
        }
      };
      worker.postMessage(source);
    } catch {
      // A host without module workers still supports exact live contacts.
      this.reset();
    }
  }

  // The driver can consume a cached pose directly without initializing
  // a second skinGuard on the UI thread. Never use another revision's map.
  playback(verts: Float32Array, frame: number) {
    if (
      this.source?.cloth.verts !== verts ||
      !this.packed ||
      !this.sample(frame, this.packed.data)
    )
      return;
    return this.packed;
  }

  sample(frame: number, data: Float32Array) {
    const at = frame * this.step;
    const i = Math.floor(at);
    const mid = this.fields[2 * i + 1];
    let a = this.fields[2 * i],
      b = this.fields[2 * Math.ceil(at)];
    let t = at - i;
    if (mid) {
      if (t < 0.5) {
        b = mid;
        t *= 2;
      } else {
        a = mid;
        t = 2 * t - 1;
      }
    }
    if (a?.length !== data.length || b?.length !== data.length) return false;
    if (!t) data.set(a);
    else
      for (let j = 0; j < data.length; j++) data[j] = a[j] * (1 - t) + b[j] * t;
    return true;
  }
}
