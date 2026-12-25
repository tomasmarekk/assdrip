import type * as T from "three";

// Draw a subset of the original corners. Preserve the full index array for
// picking, brush topology and switching back to 100% without a new import.
export function detailView(
  geometry: T.BufferGeometry,
  source: Uint32Array,
  groups: Uint32Array,
) {
  const index = geometry.index!;
  let selected: Uint32Array | undefined;
  let saved: Uint32Array | undefined;
  let drawn: Uint32Array | undefined;
  let generation = 0,
    full = false;
  function show(plan?: Uint32Array) {
    const counts = plan?.subarray(0, groups.length) ?? groups;
    const offsets = plan?.subarray(groups.length);
    const count = counts.reduce((a, b) => a + b, 0);
    if (
      counts.length !== groups.length ||
      count !== (offsets ?? source).length ||
      count > source.length ||
      counts.some((n) => n % 3 !== 0) ||
      offsets?.some((k) => k >= source.length)
    )
      throw Error("The triangle preview doesn't match this garment.");
    if (offsets) {
      saved ??= source.slice();
      for (let j = 0; j < count; j++) source[j] = saved[offsets[j]];
    } else if (saved) source.set(saved);
    geometry.clearGroups();
    let start = 0;
    for (let i = 0; i < groups.length; i++) {
      geometry.addGroup(start, counts[i], i);
      start += counts[i];
    }
    geometry.setDrawRange(0, count);
    // A fresh view also invalidates cached vertex selections when two
    // different plans have the same number of corners.
    drawn = count < source.length ? source.subarray(0, count) : undefined;
    index.needsUpdate = true;
    return count / 3;
  }
  return {
    select(plan?: Uint32Array) {
      generation++;
      const n = show(plan);
      selected = plan;
      return n;
    },
    cancel() {
      generation++;
      return show(full ? undefined : selected);
    },
    edit(editing: boolean) {
      full = editing;
      generation++;
      show(full ? undefined : selected);
    },
    async preview(load: () => Promise<Uint32Array | undefined>) {
      const token = ++generation;
      const p = await load();
      if (token !== generation || full) return;
      return show(p);
    },
    // Simulation connects the full mesh, even under a reduced preview.
    drawIndices() {
      return drawn;
    },
    originalIndices() {
      return saved ?? source;
    },
    materialFaces() {
      return Array.from(groups, (n) => n / 3);
    },
    count() {
      return selected
        ? (selected.length - groups.length) / 3
        : source.length / 3;
    },
  };
}
