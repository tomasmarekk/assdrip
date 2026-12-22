import type { Action, Session } from "./api";
import type { BufferGeometry } from "three";

export const size = 1024;
export type Span = [number, number, number];
export type Proposal = {
  id: string;
  revision: number;
  spans: Span[];
  frames: number;
  fitted?: boolean;
};

export function pixels(spans: Span[]) {
  const bits = new Uint8Array(size * size);
  for (const [y, x, end] of spans) bits.fill(1, y * size + x, y * size + end);
  return bits;
}
export function readMask(data: ArrayBuffer) {
  const spans = new Uint16Array(data);
  const bits = new Uint8Array(size * size);
  for (let i = 0; i < spans.length; i += 3) {
    const row = spans[i] * size;
    bits.fill(1, row + spans[i + 1], row + spans[i + 2]);
  }
  return bits;
}
export function runs(bits: Uint8Array) {
  const out: Span[] = [];
  for (let row = 0; row < bits.length; row += size) {
    for (let i = row; i < row + size;) {
      if (!bits[i]) {
        i++;
        continue;
      }
      const start = i;
      while (i < row + size && bits[i]) i++;
      out.push([row / size, start - row, i - row]);
    }
  }
  return out;
}

// UV tile and inclusive pixel bounds match mask::TileFace in the native editor.
// Keep the original index order (including slot ranges) for picking and shadows.
export class Coverage {
  readonly full: Uint32Array;
  readonly rects: Uint16Array;
  readonly geometry: BufferGeometry;
  constructor(geometry: BufferGeometry) {
    this.geometry = geometry;
    this.full = new Uint32Array(geometry.index!.array);
    this.rects = new Uint16Array((this.full.length / 3) * 4);
    const uv = geometry.getAttribute("uv");
    const px = (v: number) =>
      Math.floor((Math.fround(v + Math.fround(0.0001)) % 1) * size);
    for (let i = 0; i < this.full.length; i += 3) {
      let minX = size,
        minY = size,
        maxX = 0,
        maxY = 0;
      for (let j = i; j < i + 3; j++) {
        const u = uv.getX(this.full[j]),
          v = uv.getY(this.full[j]);
        if (!(u >= 1 && u < 2 && v >= 0 && v < 1)) {
          minX = size;
          break;
        }
        const x = px(u),
          y = px(v);
        minX = Math.min(minX, x);
        minY = Math.min(minY, y);
        maxX = Math.max(maxX, x);
        maxY = Math.max(maxY, y);
      }
      if (minX < size)
        this.rects.set([minX, minY, maxX + 1, maxY + 1], (i / 3) * 4);
    }
  }
  stamp(bits: Uint8Array, face: number, hide: boolean) {
    const j = face * 4,
      r = this.rects;
    for (let y = r[j + 1]; y < r[j + 3]; y++)
      bits.fill(hide ? 1 : 0, y * size + r[j], y * size + r[j + 2]);
  }
  hidden(bits: Uint8Array, face: number) {
    const j = face * 4,
      r = this.rects;
    if (!r[j + 2]) return false;
    for (let y = r[j + 1]; y < r[j + 3]; y++) {
      for (let k = y * size + r[j]; k < y * size + r[j + 2]; k++)
        if (!bits[k]) return false;
    }
    return true;
  }
  // Match the union of visible layers' pixel runs in the outfit exporter.
  display(masks: Uint8Array[]) {
    const idx = this.geometry.index!;
    idx.array.set(this.full);
    if (masks.length) {
      const combined = masks.length === 1 ? masks[0] : masks[0].slice();
      for (let j = 1; j < masks.length; j++) {
        const next = masks[j];
        for (let i = 0; i < combined.length; i++) combined[i] |= next[i];
      }
      for (let i = 0; i < this.full.length; i += 3) {
        if (this.hidden(combined, i / 3))
          idx.array[i + 1] = idx.array[i + 2] = idx.array[i];
      }
    }
    idx.needsUpdate = true;
  }
}

// Keep the accepted mask visible until a replacement is explicitly applied.
// This reminder tracks changes observed in this open wardrobe only.
export function masksToReview(
  previous: ReadonlySet<string>,
  before: Session | undefined,
  current: Session,
  action: Action,
) {
  const changed = new Set<string>();
  if (
    !before ||
    ["open", "new", "start", "importProject"].includes(action.type)
  )
    return changed;
  const geometryChanged = [
    "solve",
    "place",
    "tailor",
    "neckline",
    "history",
    "detail",
    "switch",
    "transferMissing",
  ].includes(action.type);
  for (const piece of current.pieces) {
    if (
      !piece.masked ||
      (action.type === "applyMask" && piece.id === action.id)
    )
      continue;
    const old = before.pieces.find((p) => p.id === piece.id);
    // A stroke belongs to the local brush history until Done. Closing
    // implicitly also commits that group, while Discard restores the fit.
    const committed =
      before.brushing === piece.id &&
      !current.brushing &&
      old?.canUndo &&
      !(action.type === "endBrush" && action.discard);
    if (
      previous.has(piece.id) ||
      (old?.masked &&
        (committed ||
          before.profile?.hash !== current.profile?.hash ||
          (!current.brushing &&
            geometryChanged &&
            old.revision !== piece.revision)))
    )
      changed.add(piece.id);
  }
  return changed;
}
