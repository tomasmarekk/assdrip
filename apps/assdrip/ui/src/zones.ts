import * as T from "three";
import type { Placement } from "./api";
import type { Joints } from "./attachment";
import { garmentKind, garmentWords } from "./categories.ts";
import { suggestedScale } from "./placement.ts";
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
const tee = /\b(t ?shirt|tee)\b/;

// Proportions alone cannot distinguish a long dress from a full outfit,
// or a short crop top from a jacket. Use them only for unlabelled meshes.
export function setupHint(
  name: string,
  flared = false,
  geometry?: T.BufferGeometry,
  sourceName = "",
  pairPossible?: boolean,
) {
  const named = garmentKind(name);
  const classified = named ?? garmentKind(sourceName);
  const label = garmentWords(named ? name : sourceName);
  let kind = classified ?? (flared ? "Dress" : "Top");
  if (kind === "Top" && tee.test(label) && !/\bsleeveless\b/.test(label))
    kind = "Shirt";
  const paired = kind === "Footwear" || kind === "Gloves";
  const direction = /\b(left|right)\b/.exec(
    garmentWords(name + " " + sourceName),
  );
  let side: Foot =
    paired && pairPossible
      ? "pair"
      : direction?.[1] === "left"
        ? "left"
        : "right";
  let split: SplitAxis | undefined;
  const box = geometry?.boundingBox;
  if (box) {
    const size = box.getSize(new T.Vector3()),
      width = Math.max(size.x, size.z),
      depth = Math.min(size.x, size.z);
    if (!classified && !flared) {
      if (size.y > 1.3 * width) kind = "Full body";
      else if (width > size.y * 1.14 && width > depth * 2.35) kind = "Jacket";
    }
    const pos = geometry.getAttribute("position");
    const pointsOnly = !geometry.index && pos.count % 3 !== 0;
    if (pointsOnly || (paired && pairPossible === undefined)) {
      const center = box.getCenter(new T.Vector3());
      let gap = Infinity,
        depthGap = Infinity;
      for (let i = 0; i < pos.count; i++) {
        gap = Math.min(gap, Math.abs(pos.getX(i) - center.x));
        depthGap = Math.min(depthGap, Math.abs(pos.getZ(i) - center.z));
      }
      if (
        paired &&
        pairPossible === undefined &&
        ((size.x > 0 && gap > size.x * 0.05) ||
          (kind === "Gloves" && size.z > size.x && depthGap > size.z * 0.05))
      )
        side = "pair";
      if (side !== "pair" && pointsOnly) {
        // Point-only setup previews have no triangle topology to inspect.
        if (size.z > 0 && depthGap > size.z * 0.085) split = 2;
        else if (size.x > 0 && gap > size.x * 0.085) split = 0;
      }
    }
    if (side !== "pair" && !pointsOnly) split = splitHint(geometry)?.axis;
  }
  return split === undefined ? { kind, side } : { kind, side, split };
}

export function initialSelection(kind: string, side: Foot, name: string) {
  const areas = selectionFor(kind, side);
  if (kind === "Shirt" || kind === "Jacket" || kind === "Top") {
    const label = garmentWords(name);
    const long = /\blong sleeves?\b/.test(label);
    const short =
      /\bshort sleeves?\b/.test(label) || (kind !== "Top" && tee.test(label));
    const layered = kind === "Jacket" && tee.test(label);
    if (/\bsleeveless\b/.test(label) && !layered) {
      for (const id of [5, -5, 6, -6]) areas.delete(id);
    } else if (long || short) {
      areas.add(5);
      areas.add(-5);
      for (const id of [6, -6]) {
        if (long) areas.add(id);
        else areas.delete(id);
      }
    }
  }
  return areas;
}

export function defaultAnchor(
  kind: string,
  selection: Set<number>,
  bones?: readonly string[],
) {
  if (kind === "Glasses" || kind === "Hat") return "head";
  if (kind === "Backpack")
    return bones?.includes("spine_03") ? "spine_03" : "spine_05";
  if (kind === "Gloves" && selection.has(7) !== selection.has(-7))
    return selection.has(7) ? "hand_l" : "hand_r";
  if (kind === "Footwear" && selection.has(12) !== selection.has(-12))
    return selection.has(12) ? "foot_l" : "foot_r";
  return "";
}

// On a cropped, open-neck top both sleeve caps can sit behind the
// bodice. Use the same landmarks as pattern/arms.rs::neckline_drop
// to place the unmodified mesh without pulling the arms into position.
function droppedNeckline(
  source: T.BufferGeometry,
  center: T.Vector3,
  size: T.Vector3,
  inverse?: T.Matrix4,
) {
  const half = size.x / 2;
  if (size.y >= 0.9 * half || size.z <= 0 || size.z >= 1.1 * half) return;
  const pos = source.getAttribute("position");
  const p = new T.Vector3();
  function sample(i: number) {
    p.fromBufferAttribute(pos, i);
    if (inverse) p.applyMatrix4(inverse);
    p.sub(center).divideScalar(half);
  }
  // UV splits can duplicate a collar corner many times. Give every
  // source point the same vote in the shoulder-height percentile.
  const ids = source.getAttribute("point");
  const capPoints = new Map<number, number>();
  const neck = new T.Box3();
  for (let i = 0; i < pos.count; i++) {
    sample(i);
    const x = Math.abs(p.x);
    if (x > 0.36 && x < 0.47) capPoints.set(ids?.getX(i) ?? i, p.y);
    if (x < 0.16) neck.expandByPoint(p);
  }
  if (capPoints.size < 8 || neck.min.x >= -0.08 || neck.max.x <= 0.08) return;
  const caps = [...capPoints.values()].sort((a, b) => a - b);
  const cap = caps[Math.floor(0.99 * caps.length)];
  const drop = cap - neck.max.y;
  const depth = size.z / half;
  if (drop <= 0.02 || drop >= 0.15 || neck.max.z - neck.min.z <= 0.65 * depth)
    return;
  const shoulders = [new T.Box3(), new T.Box3()];
  for (let i = 0; i < pos.count; i++) {
    sample(i);
    if (Math.abs(Math.abs(p.x) - 0.38) < 0.05 && p.y > cap - 0.34)
      shoulders[Number(p.x > 0)].expandByPoint(p);
  }
  const front = (neck.min.z + neck.max.z) * 0.5;
  for (const shoulder of shoulders) {
    if (shoulder.isEmpty() || shoulder.max.y < cap - 0.1) return;
    const z = (shoulder.min.z + shoulder.max.z) * 0.5;
    if (front - z <= 0.18 * depth) return;
  }
  // A single rigid placement must clear both shoulder caps. Centre
  // their combined depth range, even if one sleeve is slightly wider.
  const back = shoulders[0].union(shoulders[1]).getCenter(p).z;
  return { cap: cap * half, drop: drop * half, back: back * half };
}

export function suggest(
  body: T.BufferGeometry,
  item: T.Box3,
  selection: Set<number>,
  keep: boolean,
  kind = "",
  source?: T.BufferGeometry,
  joints?: Joints,
  inverse?: T.Matrix4,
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
  if (
    wide &&
    low >= 0.452 &&
    high === zones[2][2] &&
    !yaw &&
    ["Top", "Shirt", "Jacket"].includes(kind) &&
    source &&
    joints?.upperarm_l &&
    joints.upperarm_r &&
    [joints.upperarm_l, joints.upperarm_r].every(
      ([, y, z]) =>
        y >= box.min.y + 0.72 * h &&
        y <= box.min.y + 0.86 * h &&
        z >= box.min.z &&
        z <= box.max.z,
    )
  ) {
    const neck = droppedNeckline(source, center, size, inverse);
    if (neck) {
      const shoulder = new T.Vector3(...joints.upperarm_l).lerp(
        new T.Vector3(...joints.upperarm_r),
        0.5,
      );
      offset.y =
        T.MathUtils.clamp(
          shoulder.y + neck.drop * scale,
          box.min.y + 0.8 * h,
          box.min.y + 0.84 * h,
        ) -
        neck.cap * scale;
      offset.z = shoulder.z - neck.back * scale;
    }
  }
  if (kind === "Belt") offset.y = box.min.y + h * 0.59 - size.y * scale * 0.5;
  if (kind === "Gloves") offset.y = box.min.y + h * 0.59 - size.y * scale * 0.5;
  if (kind === "Glasses") {
    offset.y = box.min.y + h * 0.937;
    offset.z = target.max.z - depth * scale * 0.43;
  } else if (kind === "Hat") {
    // Keep the brim above the eyes. Deep helmets can cover the ears.
    const crown = box.max.y - h * 0.043;
    offset.y = Math.min(crown + size.y * scale * 0.3, box.max.y + h * 0.016);
  } else if (kind === "Backpack")
    offset.z = target.min.z - depth * scale * 0.37;
  else if (kind === "Hood") offset.y += 0.018 * h;
  return {
    ...identity,
    degrees: [0, yaw, 0],
    ...suggestedScale(scale),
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
      // No arm selection describes a bodice. Only an explicit upper arm
      // without a forearm asks the recovery pass to shorten the sleeve.
      cuff: both(5) && !both(6) ? 0.677 : 0.58,
    };
  }
  return null;
}
