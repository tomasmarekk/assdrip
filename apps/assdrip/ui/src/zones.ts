import * as T from "three";
import type { Placement } from "./api";
import { garmentKind } from "./categories.ts";
import { splitHint, type SplitAxis } from "./split.ts";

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
  Top: [2, 3],
  Shirt: [2, 3, 4, 5, 6],
  Vest: [2, 3, 4],
  Jacket: [2, 3, 4, 5, 6],
  Dress: [1, 2, 3, 4, 8, 9],
  "Full body": [1, 2, 3, 4, 5, 6, 8, 9, 10, 11],
  Pants: [4, 8, 9, 10, 11],
  Skirt: [4, 8, 9],
  Footwear: [11, 12],
  Hat: [0],
  Hood: [0, 1, 2],
  Glasses: [0],
  Tie: [1, 2, 3],
  Belt: [4],
  Gloves: [7],
  Backpack: [2, 3],
  Accessories: [2],
};
export const keysFor = (index: number) =>
  index < 5 ? [index] : [index, -index];
export type Foot = "left" | "right" | "pair";
export function selectionFor(preset: string, side: Foot = "pair") {
  const keys = presets[preset].flatMap(keysFor);
  if ((preset === "Footwear" || preset === "Gloves") && side !== "pair")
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
// Shape hints are just a starting selection. A torso and trousers in one
// file must never be split and bent by the two-leg or bodice solver.
export function setupHint(
  name: string,
  flared = false,
  geometry?: T.BufferGeometry,
  sourceName = "",
  pairPossible?: boolean,
) {
  let kind = garmentKind(name) ?? initialStyle(sourceName, flared);
  const label = (name + " " + sourceName).replace(/[_-]/g, " ");
  const paired = kind === "Footwear" || kind === "Gloves";
  let side: Foot =
    paired && pairPossible
      ? "pair"
      : /\bleft\b/i.test(label)
        ? "left"
        : "right";
  let split: SplitAxis | undefined;
  const box = geometry?.boundingBox;
  if (box) {
    const size = box.getSize(new T.Vector3()),
      width = Math.max(size.x, size.z);
    const pos = geometry.getAttribute("position");
    let gap = Infinity,
      depthGap = Infinity,
      lower = 0;
    for (let i = 0; i < pos.count; i++) {
      const x = Math.abs(pos.getX(i) - (box.min.x + box.max.x) * 0.5);
      gap = Math.min(gap, x);
      depthGap = Math.min(
        depthGap,
        Math.abs(pos.getZ(i) - (box.min.z + box.max.z) * 0.5),
      );
      if (pos.getY(i) < box.min.y + size.y * 0.25) lower = Math.max(lower, x);
    }
    if (
      paired &&
      pairPossible === undefined &&
      ((size.x > 0 && gap > size.x * 0.05) ||
        (kind === "Gloves" && size.z > size.x && depthGap > size.z * 0.05))
    )
      side = "pair";
    if (side !== "pair" && pos.count > 0) {
      if (!geometry.index && pos.count % 3 !== 0) {
        // Point-only setup previews have no triangle topology to inspect.
        if (size.z > 0 && depthGap > size.z * 0.085) split = 2;
        else if (size.x > 0 && gap > size.x * 0.085) split = 0;
      } else split = splitHint(geometry)?.axis;
    }
    if (
      (kind === "Top" && size.y > 1.3 * width) ||
      (kind === "Dress" &&
        size.y > width &&
        (lower < width * 0.18 || size.y > 1.95 * width)) ||
      (kind === "Pants" &&
        /\b(tank|top|shirt)\b/i.test(name.replace(/[_-]/g, " ")))
    )
      kind = "Full body";
    if (kind === "Top" && width > size.y * 1.14 && width > size.z * 2.35)
      kind = "Jacket";
    if (
      (kind === "Top" || kind === "Jacket") &&
      /\bt ?shirt\b/i.test(label) &&
      !/\b(jacket|sleeveless)\b/i.test(label)
    )
      kind = "Shirt";
  }
  return split === undefined ? { kind, side } : { kind, side, split };
}

export function initialSelection(kind: string, side: Foot, name: string) {
  const areas = selectionFor(kind, side);
  if (
    kind === "Shirt" &&
    /\b(t ?shirt|short sleeves?)\b/i.test(name.replace(/[_-]/g, " "))
  ) {
    areas.delete(6);
    areas.delete(-6);
  }
  return areas;
}

export function defaultAnchor(kind: string, selection: Set<number>) {
  if (kind === "Glasses" || kind === "Hat") return "head";
  if (kind === "Backpack") return "spine_05";
  if (kind === "Gloves" && selection.has(7) !== selection.has(-7))
    return selection.has(7) ? "hand_l" : "hand_r";
  if (kind === "Footwear" && selection.has(12) !== selection.has(-12))
    return selection.has(12) ? "foot_l" : "foot_r";
  return "";
}

export function suggest(
  body: T.BufferGeometry,
  item: T.Box3,
  selection: Set<number>,
  keep: boolean,
  kind = "",
  source?: T.BufferGeometry,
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
  // Fit the extent, not the file units. The longest dimension constrains
  // a narrow accessory even if another dimension is almost flat.
  const torso = selection.has(2) && selection.has(3);
  let yaw =
    ((torso && kind !== "Backpack") || kind === "Belt") &&
    size.z > 1.35 * size.x
      ? -90
      : 0;
  if (kind === "Glasses" && source) {
    // The lenses carry most of the vertices. Face their dense end forward.
    const pos = source.getAttribute("position");
    let x = 0,
      z = 0;
    for (let i = 0; i < pos.count; i++) {
      x += pos.getX(i) - center.x;
      z += pos.getZ(i) - center.z;
    }
    yaw = Math.abs(x) > Math.abs(z) ? (x < 0 ? 90 : -90) : z < 0 ? 180 : 0;
  }
  const turned = Math.abs(yaw) === 90;
  center.applyAxisAngle(new T.Vector3(0, 1, 0), (yaw * Math.PI) / 180);
  const width = turned ? size.z : size.x;
  const depth = turned ? size.x : size.z;
  const extent = Math.max(width, size.y, depth);
  const offset = target.getCenter(new T.Vector3());
  const height = (high - low) * h;
  const wide = torso && selection.has(5) && selection.has(-5);
  let scale = Math.max(targetSize.x * 1.024, height, targetSize.z) / extent;
  if (wide) {
    // Tall outfits should reach the ground. For shorter tops the shoulders
    // are a more useful anchor than a hem or a hanging strap.
    scale =
      low < 0.33
        ? height / size.y
        : Math.min(height / size.y, (h * 0.61) / extent);
    offset.z =
      box.getCenter(new T.Vector3()).z - (box.max.z - box.min.z) * 0.17;
  }
  if (kind === "Gloves") scale = (h * 0.124) / extent;
  if (kind === "Belt") scale = (h * 0.232) / extent;
  if (kind === "Hood") scale = (h * 0.276) / extent;
  if (kind === "Glasses") scale = (h * 0.091) / extent;
  if (kind === "Backpack") scale = (h * 0.292) / extent;
  if (keep) scale = 1;
  offset.y = box.min.y + h * high - (size.y * scale) / 2;
  if (wide && low >= 0.33)
    offset.y = box.min.y + h * 0.875 - (size.y * scale) / 2;
  if (kind === "Belt") offset.y = box.min.y + h * 0.59 - size.y * scale * 0.5;
  if (kind === "Gloves") offset.y = box.min.y + h * 0.59 - size.y * scale * 0.5;
  if (kind === "Glasses") {
    offset.y = box.min.y + h * 0.937;
    offset.z = target.max.z - depth * scale * 0.43;
  } else if (kind === "Backpack")
    offset.z = target.min.z - depth * scale * 0.37;
  else if (kind === "Hood") offset.y += 0.018 * h;
  return {
    ...identity,
    degrees: [0, yaw, 0],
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
  return garmentKind(name) ?? (flared ? "Dress" : "Top");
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
  if (
    kind === "Full body" &&
    selection.has(2) &&
    selection.has(4) &&
    both(5) &&
    both(8) &&
    low < 0.4
  )
    return {
      cut: "outfit",
      turns,
      low,
      high: Math.min(high, 0.9),
      cuff: both(6) ? 0.58 : 0.677,
    };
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
