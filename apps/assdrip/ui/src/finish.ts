import type { Finish, Textures, Triple } from "./api";

export function hex(color: Triple) {
  return (
    "#" +
    color
      .map((value) => {
        const v = Math.max(0, Math.min(1, value));
        const s =
          v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
        return Math.round(255 * s)
          .toString(16)
          .padStart(2, "0");
      })
      .join("")
  );
}
export function linear(text: string): Triple | null {
  if (!/^#?[\dA-Fa-f]{6}$/.test(text)) return null;
  const code = text.replace("#", "");
  return [0, 2, 4].map((i) => {
    const s = parseInt(code.slice(i, i + 2), 16) / 255;
    return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  }) as Triple;
}
export function same(a: Finish, b: Finish) {
  return (
    a.metallic === b.metallic &&
    a.roughness === b.roughness &&
    a.color.every((x, i) => x === b.color[i])
  );
}
export function factors({ color, roughness, metallic }: Finish): Finish {
  return { color, roughness, metallic };
}
// Persist all edited slots in one history step, never a texture or a name.
export function overrides(slots: Textures[], edits: Finish[]) {
  const values: Record<number, Finish> = {};
  slots.forEach((m, i) => {
    if (!same(m.original ?? m, edits[i])) values[i] = factors(edits[i]);
  });
  return values;
}
