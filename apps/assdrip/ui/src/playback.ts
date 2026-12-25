export const fieldBudget = 64 * 1024 * 1024;
export function cadence(fps: number, frames: number) {
  // Subdivide slow clips rather than bridging long gaps between poses.
  const steps = Math.max(1, Math.ceil(30 / fps));
  return { steps, count: 1 + (frames - 1) * steps };
}

// One palette shared by the body, shadows and every visible garment.
// Linear interpolation of the matrices gives the same positions as
// interpolating the skinned vertices, without re-uploading the geometry.
export function samplePose(
  palette: Float32Array,
  keys: Float32Array,
  frame: number,
) {
  const i = Math.floor(frame);
  const t = frame - i;
  const n = palette.length;
  const a = i * n;
  if (t === 0) {
    palette.set(keys.subarray(a, a + n));
    return;
  }
  for (let j = 0; j < n; j++)
    palette[j] = keys[a + j] * (1 - t) + keys[a + n + j] * t;
}

// A motion scan measures bone motion only. Its temporary view must not
// change the user's choice for the next frame, or reset the fabric solver.
// All three render passes keep a reference to this same uniform.
export class FabricPreview {
  // A saved map describes where cloth may move. Loading it is never
  // permission to simulate, even on a previously used character.
  private enabled = false;
  value = false;
  reset() {
    this.enabled = false;
    this.value = false;
  }
  showPose(diagnostic = false) {
    this.value = this.enabled && !diagnostic;
    return this.value;
  }
  toggle() {
    this.enabled = !this.value;
    return this.showPose();
  }
}

// Mesh review shows one item. Placement shows all worn pieces plus the
// body. On exit, use the latest wardrobe, including copies added mid-fit.
export function previewLayers(
  layers: ReadonlyMap<string, { mesh: { visible: boolean } }>,
  current: () => {
    items: ReadonlyMap<string, { visible: boolean }>;
    body: boolean;
  },
  redraw: () => void,
  only?: string,
) {
  function show(preview: boolean) {
    const { items, body } = current();
    for (const [id, { mesh }] of layers) {
      mesh.visible =
        preview && only !== undefined
          ? id === only
          : id === "body"
            ? preview || body
            : !!items.get(id)?.visible;
    }
    redraw();
  }
  show(true);
  return () => show(false);
}

type Preview = {
  lastShown: number;
  bytes: number;
  revision: number;
  dispose: () => void;
};

// Only the fitted surface, frozen points, order and layer settings
// affect spacing. Keep sending the real revision to the native solver.
// A missed refresh must never borrow a different surface's offsets.
export function spacingKey(
  order: readonly (readonly [string, number])[],
  layers: ReadonlyMap<string, { revision: number; spacingRevision: number }>,
  draft?: number,
) {
  return JSON.stringify([
    order.map(([id, revision]) => {
      const layer = layers.get(id);
      return [
        id,
        layer?.revision === revision ? layer.spacingRevision : revision,
      ];
    }),
    draft,
  ]);
}

// Spacing is independent of the current animation frame. Keep the latest
// combinations in memory so switching back does not require another solve.
export class SpacingCache {
  private entries = new Map<string, ArrayBuffer>();
  private bytes = 0;
  private budget: number;
  private running?: Promise<void>;
  // A slider can submit a new value while the prior layer pair is still
  // being solved. Only launch the most recent request after it finishes.
  async compute(current: () => boolean, solve: () => Promise<ArrayBuffer>) {
    if (this.running) await this.running;
    if (!current()) return;
    const task = solve();
    const pending = task.then(
      () => {},
      () => {},
    );
    this.running = pending;
    try {
      return await task;
    } finally {
      if (this.running === pending) this.running = undefined;
    }
  }
  constructor(budget = 16 * 1024 * 1024) {
    this.budget = budget;
  }
  get(key: string) {
    const data = this.entries.get(key);
    if (data) {
      this.entries.delete(key);
      this.entries.set(key, data);
    }
    return data;
  }
  store(key: string, data: ArrayBuffer) {
    const old = this.entries.get(key);
    if (old) {
      this.bytes -= old.byteLength;
      this.entries.delete(key);
    }
    if (!data.byteLength || data.byteLength > this.budget) return;
    this.entries.set(key, data);
    this.bytes += data.byteLength;
    for (const [k, buf] of this.entries) {
      if (this.bytes <= this.budget) break;
      this.entries.delete(k);
      this.bytes -= buf.byteLength;
    }
  }
}

// Keep recent outfits ready for quick comparisons. This budget only applies
// to inactive GPU buffers and textures, never the wardrobe or visible pieces.
export function trimPreviews<T extends Preview>(
  layers: Map<string, T>,
  items: Map<string, { visible: boolean; revision: number }>,
  budget = 128 * 1024 * 1024,
) {
  const hidden = [...layers].filter(
    ([id]) => id !== "body" && !items.get(id)?.visible,
  );
  hidden.sort((a, b) => b[1].lastShown - a[1].lastShown);
  for (const [id, layer] of hidden) {
    if (layer.revision !== items.get(id)?.revision || layer.bytes > budget) {
      layer.dispose();
      layers.delete(id);
    } else budget -= layer.bytes;
  }
}
