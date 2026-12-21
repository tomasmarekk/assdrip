import * as T from "three";
import type { Placement } from "./api";

// Vertical limits are fractions of standing height. Measure horizontal and
// depth bounds from this character, excluding unrelated arms and legs.
export const zones = [
  [
    "Head",
    0.879,
    1,
    0,
    0.082,
    "M70 5 Q87 5 86 23 L82 36 Q70 54 58 36 L54 23 Q53 5 70 5",
  ],
  ["Neck", 0.82, 0.879, 0, 0.06, "M61 42 Q70 50 79 42 L81 56 Q70 62 59 56Z"],
  [
    "Chest",
    0.693,
    0.82,
    0,
    0.119,
    "M58 54 Q70 62 82 54 L99 62 L89 100 Q70 107 51 100 L41 62Z",
  ],
  [
    "Waist",
    0.57,
    0.693,
    0,
    0.116,
    "M51 102 Q70 109 89 102 L93 139 Q70 145 47 139Z",
  ],
  [
    "Hips",
    0.452,
    0.57,
    0,
    0.134,
    "M47 141 Q70 147 93 141 L100 166 L70 180 L40 166Z",
  ],
  [
    "Upper arm",
    0.645,
    0.812,
    0.094,
    0.194,
    "M101 62 Q113 63 114 81 L121 111 L104 117 L93 96Z",
  ],
  [
    "Forearm",
    0.513,
    0.645,
    0.14,
    0.245,
    "M104 119 L122 113 L133 155 L121 161Z",
  ],
  [
    "Hand",
    0.424,
    0.513,
    0.19,
    0.38,
    "M121 164 L133 158 L139 176 L133 190 L125 184Z",
  ],
  ["Thigh", 0.323, 0.48, 0, 0.15, "M40 168 L69 182 L65 220 L44 220Z"],
  ["Knee", 0.226, 0.323, 0, 0.142, "M44 222 L65 222 L64 240 L45 240Z"],
  [
    "Calf",
    0.075,
    0.226,
    0,
    0.142,
    "M45 242 L64 242 L59 296 L49 296 Q39 268 45 242",
  ],
  ["Ankle", 0.052, 0.075, 0, 0.135, "M49 298 L59 298 L60 310 L47 310Z"],
  [
    "Foot",
    0,
    0.052,
    0,
    0.16,
    "M47 312 L60 312 L60 324 Q46 330 33 325 L35 319Z",
  ],
] as const;
export const presets: Record<string, number[]> = {
  Dress: [1, 2, 3, 4, 8, 9],
  Top: [2, 3],
  Shirt: [2, 3, 4, 5, 6],
  Tie: [1, 2, 3],
  Jacket: [2, 3, 4, 5, 6],
  Vest: [2, 3, 4],
  Skirt: [4, 8, 9],
  Pants: [4, 8, 9, 10, 11],
  Belt: [4],
  Boots: [10, 11, 12],
  Shoes: [11, 12],
  Gloves: [7],
  Hat: [0],
  "Full body": [1, 2, 3, 4, 5, 6, 8, 9, 10, 11],
};
export const keysFor = (index: number) =>
  index < 5 ? [index] : [index, -index];
export type Foot = "left" | "right" | "pair";
export function selectionFor(preset: string, side: Foot = "pair") {
  const keys = presets[preset].flatMap(keysFor);
  if ((preset === "Boots" || preset === "Shoes") && side !== "pair")
    return new Set(keys.filter((id) => (side === "left" ? id > 0 : id < 0)));
  return new Set(keys);
}
export function switchZone(
  selection: Set<number>,
  id: number,
  mirror: boolean,
) {
  const next = new Set(selection);
  for (const key of mirror ? keysFor(Math.abs(id)) : [id]) {
    if (selection.has(id)) next.delete(key);
    else next.add(key);
  }
  return next;
}
export function limits(selection: Set<number>) {
  let low = 1,
    high = 0;
  for (const id of selection) {
    const z = zones[Math.abs(id)];
    low = Math.min(low, z[1]);
    high = Math.max(high, z[2]);
  }
  return { low, high };
}
export function dressHem(selection: Set<number>, kind: string, keep: boolean) {
  const { low, high } = limits(selection);
  if (
    kind !== "Dress" ||
    keep ||
    high < 0.82 ||
    low > 0.46 ||
    !selection.has(2) ||
    !selection.has(4)
  )
    return null;
  return Math.max(0.02, low);
}
export const identity: Placement = {
  translation_mm: [0, 0, 0],
  degrees: [0, 0, 0],
  scale: 1,
};
export function suggest(
  body: T.BufferGeometry,
  item: T.Box3,
  selection: Set<number>,
  keep: boolean,
): Placement {
  const box = body.boundingBox!,
    h = box.max.y - box.min.y;
  const { low, high } = limits(selection);
  const size = item.getSize(new T.Vector3()),
    center = item.getCenter(new T.Vector3());
  if (!selection.size || h <= 0 || size.y <= 0) return identity;
  const pos = body.getAttribute("position");
  const target = new T.Box3(),
    point = new T.Vector3();
  const active = [...selection];
  for (let i = 0; i < pos.count; i++) {
    point.fromBufferAttribute(pos, i);
    const v = (point.y - box.min.y) / h;
    if (v < low || v > high) continue;
    for (const id of active) {
      const [, a, b, x0, x1] = zones[Math.abs(id)];
      const x =
        (Math.abs(id) < 5 ? Math.abs(point.x) : point.x * Math.sign(id)) / h;
      if (v >= a && v <= b && x >= x0 && x <= x1) {
        target.expandByPoint(point);
        break;
      }
    }
  }
  if (target.isEmpty()) return identity;
  const targetSize = target.getSize(new T.Vector3());
  const scale = keep
    ? 1
    : Math.max(
        ((high - low) * h) / size.y,
        (targetSize.x * 1.024) / Math.max(0.001, size.x),
      );
  const offset = target.getCenter(new T.Vector3());
  offset.y = box.min.y + h * high - (size.y * scale) / 2;
  return {
    ...identity,
    scale,
    translation_mm: offset
      .addScaledVector(center, -scale)
      .multiplyScalar(1000)
      .toArray(),
  };
}

// A label only suggests a starting point. The selected zones and the
// actual geometry drive the solver, even on an unnamed import.
export function initialStyle(name: string, flared = false) {
  const hint = name.toLowerCase().replace(/[_-]/g, " ");
  if (/\b(jeans|pants|trousers|leggings)\b/.test(hint)) return "Pants";
  if (/\b(jacket|blazer|sweater|coat|hoodie|long sleeve)\b/.test(hint))
    return "Jacket";
  if (/\b(skirt|miniskirt)\b/.test(hint)) return "Skirt";
  if (/\b(necktie|tie|cravat)\b/.test(hint)) return "Tie";
  if (/\b(oxfords?|shoes?|sneakers?|trainers?|loafers?)\b/.test(hint))
    return "Shoes";
  if (/\bboots?\b/.test(hint)) return "Boots";
  if (/\b(fedora|cap|hat|trilby|beanie)\b/.test(hint)) return "Hat";
  if (/\b(shirt|blouse)\b/.test(hint) && !/\bt shirt\b/.test(hint))
    return "Shirt";
  if (flared || /\b(dress|gown)\b/.test(hint)) return "Dress";
  return (
    ["Boots", "Shoes", "Gloves", "Hat", "Vest", "Belt"].find((k) =>
      hint.split(" ").includes(k.toLowerCase()),
    ) ?? "Top"
  );
}

export function patternFor(
  selection: Set<number>,
  kind: string,
  keep: boolean,
  matchRise = true,
  turns = 0,
) {
  if (keep || !selection.size) return null;
  const { low, high } = limits(selection);
  const both = (i: number) => selection.has(i) && selection.has(-i);
  if (kind === "Pants" && selection.has(4) && both(8) && low <= 0.33)
    return {
      cut: "legs",
      turns,
      low: Math.max(low, 0.045),
      high,
      cuff: 0.58,
      matchRise: matchRise && high <= 0.62,
    };
  if (kind === "Skirt" && selection.has(4) && low < 0.45)
    return { cut: "skirt", turns, low: Math.max(low, 0.03), high, cuff: 0.58 };
  if (
    ["Top", "Shirt", "Jacket", "Vest"].includes(kind) &&
    selection.has(2) &&
    selection.has(3)
  ) {
    if ([5, 6].some((i) => selection.has(i) !== selection.has(-i))) return null;
    return {
      cut: both(5) ? "sleeves" : "upper",
      turns,
      low: selection.has(4) ? 0.465 : 0.57,
      high: selection.has(1) ? 0.868 : both(5) ? 0.852 : 0.837,
      cuff: both(6) ? 0.58 : 0.677,
    };
  }
  return null;
}
