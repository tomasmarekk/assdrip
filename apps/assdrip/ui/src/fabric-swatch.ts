import { fabricMotion, type FabricResponse } from "./movement.ts";

// Pull the top of a 120 × 180 mm swatch normal to its surface,
// then hold it still. Use the viewport solver and measure the actual
// lower edge relative to the anchor, without colliders or other layers.
export function fabricSwatch(response: FabricResponse, gravity: number) {
  const rows = 7,
    columns = 4;
  const verts = new Float32Array(columns * rows * 12);
  const mask = new Uint8Array(columns * rows);
  const indices: number[] = [];
  for (let j = 0; j < rows; j++) {
    for (let side = 0; side < columns; side++) {
      const i = columns * j + side;
      verts.set([0.04 * side, -0.03 * j, 0, 0, 0, 1, 0, 0, 0, 1, i, 0], i * 12);
      mask[i] = Math.round((255 * j) / (rows - 1));
      if (j && side)
        indices.push(
          i - columns - 1,
          i - 1,
          i - columns,
          i - columns,
          i - 1,
          i,
        );
    }
  }
  const motion = fabricMotion(
    verts,
    new Float32Array([0, 1]),
    mask,
    new Uint32Array(indices),
  );
  const pose = new Float32Array([
    1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1,
  ]);
  const fps = 60;
  const stop = 12;
  const offset: number[] = [];
  let last = stop - 1;
  for (let frame = 0; frame <= stop + fps * 2; frame++) {
    pose[14] = 0.025 * (1 - Math.cos(Math.PI * Math.min(1, frame / stop)));
    motion.advance(
      pose,
      frame ? 1 / fps : 0,
      undefined,
      undefined,
      gravity / 100,
      false,
      response,
    );
    const end = motion.result.length;
    let mm = 0;
    for (let side = 0; side < columns; side++)
      mm += motion.result[end - 1 - side * 3] * (1000 / columns);
    offset.push(mm);
    if (frame >= stop && Math.abs(mm) > 1) last = frame;
  }
  return {
    stop,
    offset,
    peak: Math.max(...offset.map(Math.abs)),
    // Require at least 100 ms within the one-millimetre band.
    settle: last + 6 < offset.length ? (last + 1 - stop) / fps : undefined,
  };
}
