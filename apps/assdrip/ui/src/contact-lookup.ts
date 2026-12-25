import type { skinGuard } from "./movement.ts";

export type Field = NonNullable<
  NonNullable<ReturnType<typeof skinGuard>>["field"]
>;

// Four adjacent RGBA texels per render vertex. Each pair selects four
// grid nodes with their exact normalized weights. The lookup is static
// across frames and levels of detail, including split UV corners.
export function contactLookup(verts: Float32Array, field: Field) {
  const { render, output, free } = field;
  const row = new Int32Array(free.length);
  for (let i = 0; i < render.length; i++) row[render[i] / 3] = i * 8;
  const n = verts.length / 12;
  const packed = new Float32Array(4096 * Math.ceil(n / 256));
  for (let i = 0; i < n; i++) {
    const id = verts[12 * i + 10];
    if (!free[id]) continue;
    const start = row[id],
      dest = 16 * i;
    for (let k = 0; k < 8; k++) {
      packed[dest + k] = output.nodes[start + k] / 3;
      packed[dest + 8 + k] = output.weights[start + k];
    }
  }
  return packed;
}
export type PackedField = { data: Float32Array; lookup: Float32Array };
