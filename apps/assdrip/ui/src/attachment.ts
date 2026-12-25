import * as T from "three";
import type { Placement, Triple } from "./api";
import { suggestedScale } from "./placement.ts";

export type Joints = Record<string, Triple>;

const mounts = {
  head: "Head",
  neck_01: "Neck",
  spine_05: "Chest",
  spine_03: "Mid back",
  pelvis: "Hips",
  hand_l: "Left hand",
  hand_r: "Right hand",
  ring_01_l: "Left ring finger",
  ring_01_r: "Right ring finger",
  foot_l: "Left foot",
  foot_r: "Right foot",
};

export function attachmentJoints(bones: string[]) {
  return Object.entries(mounts).filter(([id]) => bones.includes(id));
}

export function suggestedMount(name: string, bones: string[]) {
  const text = name.toLowerCase().replace(/[_-]/g, " ");
  const side = /\bleft\b/.test(text) ? "l" : "r";
  const preferred = /\bring\b/.test(text)
    ? ["ring_01_" + side, "hand_" + side]
    : /\b(bag|handbag|purse|bracelet|bangle|wristband|watch)\b/.test(text)
      ? ["hand_" + side]
      : /\b(earrings?|mask)\b/.test(text)
        ? ["head"]
        : ["neck_01"];
  return [...preferred, "spine_05", ...Object.keys(mounts)].find((id) =>
    bones.includes(id),
  );
}

const unit = (id: number) => new T.Vector3().setComponent(id, 1);

// Bound the search cost even for a million-point import. Walk the triangles
// (rather than the render vertex table) so UV seams don't bias the sample.
function samples(
  source: T.BufferGeometry,
  center: T.Vector3,
  extent: number,
  inverse?: T.Matrix4,
) {
  const points = source.getAttribute("position");
  const n = source.index?.count ?? points.count;
  const result = [];
  for (let i = 0; i < n; i += Math.max(1, n / 2048)) {
    const id = Math.floor(i);
    const p = new T.Vector3().fromBufferAttribute(
      points,
      source.index?.getX(id) ?? id,
    );
    if (inverse) p.applyMatrix4(inverse);
    result.push(p.sub(center).divideScalar(extent));
  }
  return result;
}

// Find the largest straight opening near the middle of the object. Maximize
// the minimum distance to a candidate axis, allowing an off-centre setting
// and arbitrary export rotations. Work in units of the longest dimension.
function opening(points: T.Vector3[]) {
  let axis = unit(2),
    offset = new T.Vector3(),
    radius2 = 0;
  function consider(direction: T.Vector3, origin: T.Vector3) {
    direction.normalize();
    const c = origin.clone().addScaledVector(direction, -origin.dot(direction));
    if (c.lengthSq() > 0.04) return;
    let d2 = Infinity;
    for (const p of points) {
      const x = p.x - c.x,
        y = p.y - c.y,
        z = p.z - c.z;
      const along = x * direction.x + y * direction.y + z * direction.z;
      d2 = Math.min(d2, x * x + y * y + z * z - along * along);
      if (d2 <= radius2) return;
    }
    axis = direction;
    offset = c;
    radius2 = d2;
  }
  for (let i = 0; i < 3; i++) consider(unit(i), new T.Vector3());
  for (let i = 0; i < 64; i++) {
    const angle = i * Math.PI * (3 - Math.sqrt(5)),
      z = i / 64,
      r = Math.sqrt(1 - z * z);
    consider(
      new T.Vector3(Math.cos(angle) * r, Math.sin(angle) * r, z),
      new T.Vector3(),
    );
  }
  for (let step = 0.125; step > 0.0005; step *= 0.65) {
    for (const sign of [-1, 1])
      for (let i = 0; i < 3; i++) {
        consider(axis.clone().addScaledVector(unit(i), sign * step), offset);
        consider(
          axis.clone(),
          offset.clone().addScaledVector(unit(i), sign * step),
        );
      }
  }
  // The decoration is normally on the widest, densest side of the band.
  const top = new T.Vector3();
  for (const p of points) {
    const radial = p.clone().sub(offset).addScaledVector(axis, -p.dot(axis));
    top.addScaledVector(radial, radial.lengthSq());
  }
  return { axis, offset, radius: Math.sqrt(radius2), top: top.normalize() };
}

function align(
  turn: T.Quaternion,
  normal: T.Vector3,
  axis: T.Vector3,
  front: T.Vector3,
  out: T.Vector3,
) {
  turn.setFromUnitVectors(normal, axis);
  const from = front.clone().applyQuaternion(turn);
  const cross = new T.Vector3().crossVectors(from, out);
  const angle = Math.atan2(cross.dot(axis), from.dot(out));
  turn.premultiply(new T.Quaternion().setFromAxisAngle(axis, angle));
}

// Finger bones may be eccentric in the skin. Use two sections at the
// distal end of the phalanx to estimate both the centreline and diameter.
function finger(
  skin: T.BufferGeometry,
  base: T.Vector3,
  axis: T.Vector3,
  length: number,
  across: T.Vector3,
  outward: T.Vector3,
) {
  const points = skin.getAttribute("position");
  function section(t: number) {
    const origin = base.clone().addScaledVector(axis, length * t);
    const p = new T.Vector3(),
      ring: T.Vector2[] = [];
    for (let i = 0; i < points.count; i++) {
      p.fromBufferAttribute(points, i).sub(origin);
      if (Math.abs(p.dot(axis)) > length * 0.05) continue;
      const x = p.dot(across),
        y = p.dot(outward);
      if ((x - 0.04 * length) ** 2 + y * y < (length * 0.3) ** 2)
        ring.push(new T.Vector2(x, y));
    }
    if (ring.length < 8) return;
    const mid = new T.Box2().setFromPoints(ring).getCenter(new T.Vector2());
    const radius = ring.reduce((r, p) => Math.max(r, p.distanceTo(mid)), 0);
    return {
      radius,
      center: origin
        .addScaledVector(across, mid.x)
        .addScaledVector(outward, mid.y),
    };
  }
  const a = section(0.68),
    b = section(1.14);
  if (a && b && Math.min(a.radius, b.radius) > length * 0.13) {
    return {
      axis: b.center.clone().sub(a.center).normalize(),
      center: a.center.lerp(b.center, 0.55),
      radius: Math.max(a.radius, b.radius) + length * 0.018,
    };
  }
}

// Use a single rigid transform throughout. The result remains editable.
export function placeAttachment(
  body: T.Box3,
  item: T.Box3,
  joint: string,
  positions: Joints,
  keep: boolean,
  source?: T.BufferGeometry,
  skin?: T.BufferGeometry,
  inverse?: T.Matrix4,
  name = "",
): Placement {
  const h = body.max.y - body.min.y;
  const size = item.getSize(new T.Vector3());
  const center = item.getCenter(new T.Vector3());
  const extent = Math.max(size.x, size.y, size.z);
  const target = new T.Vector3(...positions[joint]);
  const turn = new T.Quaternion();
  const points =
    source && extent > 0 ? samples(source, center, extent, inverse) : [];
  const side = joint.endsWith("_l") ? 1 : -1;
  let span = h * 0.1;
  if (joint.startsWith("ring_01_")) {
    span = h * 0.014;
    const tip = positions[joint.replace("_01_", "_02_")];
    if (tip) {
      const axis = new T.Vector3(...tip).sub(target);
      if (axis.lengthSq() > 1e-10) {
        const hole = points.length ? opening(points) : undefined;
        const worn = hole && hole.radius > 0.18;
        const length = axis.length();
        let radius = h * 0.006;
        const base = target.clone();
        target.addScaledVector(axis, worn ? 0.84 : 0.42);
        axis.normalize();
        const outward = new T.Vector3(side, 0, 0);
        const middle = positions[joint.replace("ring_", "middle_")];
        const pinky = positions[joint.replace("ring_", "pinky_")];
        if (middle && pinky) {
          const across = new T.Vector3(...pinky).sub(new T.Vector3(...middle));
          across.addScaledVector(axis, -across.dot(axis)).normalize();
          outward.crossVectors(across, axis).normalize().multiplyScalar(-side);
          const fit =
            worn && skin && finger(skin, base, axis, length, across, outward);
          if (fit) {
            target.copy(fit.center);
            axis.copy(fit.axis);
            radius = fit.radius;
          }
        } else outward.addScaledVector(axis, -axis.dot(outward)).normalize();
        if (hole && worn) {
          center.addScaledVector(hole.offset, extent);
          span = radius / hole.radius;
          align(turn, hole.axis, axis, hole.top, outward);
        } else if (hole) {
          // A flat ornament or set without a wearable opening sits on top.
          span = h * 0.023;
          align(turn, unit(2), outward, unit(1), axis.clone().negate());
          target.addScaledVector(
            outward,
            h * 0.0058 + (size.z * span) / (2 * extent),
          );
        } else {
          const thin = Math.min(size.x, size.y, size.z);
          const normal = unit(size.toArray().indexOf(thin));
          turn.setFromUnitVectors(normal, axis);
        }
      }
    }
  } else if (
    joint.startsWith("hand_") &&
    /\b(watch|bracelet|bangle|wristband)\b/i.test(name.replace(/[_-]/g, " "))
  ) {
    const elbow = positions[joint.replace("hand_", "lowerarm_")];
    const hole = points.length ? opening(points) : undefined;
    span = h * 0.044;
    if (elbow) {
      const axis = new T.Vector3(...elbow).sub(target).normalize();
      target.addScaledVector(axis, h * 0.018);
      if (hole && hole.radius > 0.18) {
        center.addScaledVector(hole.offset, extent);
        span = (h * 0.022) / hole.radius;
        align(turn, hole.axis, axis, hole.top, new T.Vector3(side, 0, 0));
      }
    }
  } else if (
    joint.startsWith("hand_") &&
    /\bgloves?\b/i.test(name.replace(/[_-]/g, " "))
  ) {
    const tip = positions[joint.replace("hand_", "middle_03_")];
    if (tip) target.lerp(new T.Vector3(...tip), 0.5);
    span = h * 0.124;
  } else if (joint.startsWith("hand_")) {
    span = h * 0.22;
    // Let the handle hang beneath the fingers. A hand joint itself is
    // usually at the wrist, a full hand length above the contact point.
    const support = new T.Vector3(
      ...(positions[joint.replace("hand_", "middle_03_")] ?? positions[joint]),
    );
    const bodyPoints = skin?.getAttribute("position");
    const p = new T.Vector3();
    const low = support.clone();
    if (bodyPoints)
      for (let i = 0; i < bodyPoints.count; i++) {
        p.fromBufferAttribute(bodyPoints, i);
        if (p.y < low.y && p.distanceToSquared(support) < (h * 0.05) ** 2)
          low.copy(p);
      }
    target.copy(low);
    target.y -= h * 0.001;
    if (size.y < Math.min(size.x, size.z) * 0.65) {
      const up = points.reduce((s, p) => s + p.z, 0) > 0 ? -1 : 1;
      turn.setFromAxisAngle(unit(0), (-up * Math.PI) / 2);
      center.z = up > 0 ? item.max.z : item.min.z;
    } else center.y = item.max.y;
  } else if (joint === "neck_01") {
    span = h * 0.117;
    const hole = points.length ? opening(points) : undefined;
    if (
      hole &&
      hole.radius > 0.18 &&
      Math.min(size.x, size.y, size.z) > extent * 0.1
    ) {
      center.addScaledVector(hole.offset, extent);
      span = (h * 0.048) / hole.radius;
      target.y += h * 0.013;
      target.z += h * 0.008;
      align(turn, hole.axis, unit(1), hole.top, unit(2));
    } else if (points.length) {
      target.y -= h * 0.038;
      target.z += h * 0.071;
    }
  } else if (joint === "spine_05" || joint === "spine_03") {
    target.z += (joint === "spine_05" ? 1 : -1) * h * 0.09;
  }
  const scale = keep || extent <= 0 || h <= 0 ? 1 : span / extent;
  const rotation = new T.Euler().setFromQuaternion(turn, "XYZ");
  return {
    translation_mm: target
      .addScaledVector(center.applyQuaternion(turn), -scale)
      .multiplyScalar(1000)
      .toArray(),
    degrees: [rotation.x, rotation.y, rotation.z].map(
      T.MathUtils.radToDeg,
    ) as Triple,
    ...suggestedScale(scale),
  };
}
