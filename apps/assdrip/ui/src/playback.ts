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

type Preview = {
  lastShown: number;
  bytes: number;
  revision: number;
  dispose: () => void;
};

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
