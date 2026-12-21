import * as T from "three";

export type ArmRig = { joints: number[][][]; groups: number[] };
export type ArmPose = number[][];
export const neutralArms = (): ArmPose =>
  Array.from({ length: 4 }, () => [0, 0, 0, 1]);
const point = (v: number[]) => new T.Vector3().fromArray(v);
const quat = (q: number[]) => new T.Quaternion().fromArray(q);

function limited(q: T.Quaternion) {
  q.normalize();
  if (q.w < 0) q.set(-q.x, -q.y, -q.z, -q.w);
  const a = 2 * Math.acos(Math.min(q.w, 1));
  if (a > 2.09) return new T.Quaternion().slerp(q, 2.09 / a).toArray();
  return q.toArray();
}

export function presetArms(rig: ArmRig, angle: number): ArmPose {
  const rad = T.MathUtils.degToRad(angle);
  return rig.joints.flatMap((arm, side) => {
    const axis = new T.Vector3(
      (side ? -1 : 1) * Math.cos(rad),
      -Math.sin(rad),
      0,
    );
    return [0, 1].map((i) =>
      limited(
        new T.Quaternion().setFromUnitVectors(
          point(arm[i + 1])
            .sub(point(arm[i]))
            .normalize(),
          axis,
        ),
      ),
    );
  });
}

// The lower arm's world rotation starts at the *posed* elbow. Keep these
// matrices in lockstep with the inverse mapping in studio/bind_pose.rs.
export function armFrames(rig: ArmRig, pose: ArmPose) {
  const palette = [new T.Matrix4()];
  const positions: T.Vector3[] = [];
  for (const [side, joints] of rig.joints.entries()) {
    let target = point(joints[0]);
    positions.push(target);
    for (let i = 0; i < 2; i++) {
      const m = new T.Matrix4().makeRotationFromQuaternion(
        quat(pose[side * 2 + i]),
      );
      m.setPosition(target.clone().sub(point(joints[i]).applyMatrix4(m)));
      palette.push(m);
      target = point(joints[i + 1]).applyMatrix4(m);
      positions.push(target);
    }
  }
  return { palette, positions };
}

export function moveArm(
  rig: ArmRig,
  pose: ArmPose,
  index: number,
  target: T.Vector3,
  mirror: boolean,
): ArmPose {
  const { positions: p } = armFrames(rig, pose),
    start = index + Math.floor(index / 2);
  const direction = target.clone().sub(p[start]);
  if (direction.lengthSq() < 1e-6) return pose;
  const delta = new T.Quaternion().setFromUnitVectors(
    p[start + 1].clone().sub(p[start]).normalize(),
    direction.normalize(),
  );
  const next = pose.slice();
  for (let i = index; i <= (index | 1); i++) {
    next[i] = limited(quat(pose[i]).premultiply(delta));
    if (mirror) {
      const [x, y, z, w] = next[i];
      next[i ^ 2] = [x, -y, -z, w];
    }
  }
  return next;
}

export function armEditor(
  canvas: HTMLCanvasElement,
  scene: T.Scene,
  camera: T.Camera,
  rig: ArmRig,
  pose: ArmPose,
  mirror: boolean,
  display: (palette: T.Matrix4[]) => void,
  commit?: (pose: ArmPose) => void,
) {
  const { palette, positions } = armFrames(rig, pose);
  display(palette);
  if (!commit) return;
  const group = new T.Group();
  scene.add(group);
  const overlay = { transparent: true, depthTest: false, depthWrite: false };
  const geometry = new T.SphereGeometry(0.022, 20, 12);
  const handles = [1, 2, 4, 5].map((j, i) => {
    const h = new T.Mesh(
      geometry,
      new T.MeshBasicMaterial({
        ...overlay,
        color: i % 2 ? 0x5ddbe0 : 0xffb03d,
      }),
    );
    h.renderOrder = 304;
    h.position.copy(positions[j]);
    group.add(h);
    return h;
  });
  const lines = [0, 3].map((j) => {
    const line = new T.Line(
      new T.BufferGeometry().setFromPoints(positions.slice(j, j + 3)),
      new T.LineBasicMaterial({ ...overlay, color: 0xffffff, opacity: 0.8 }),
    );
    line.renderOrder = 303;
    line.frustumCulled = false;
    group.add(line);
    return line;
  });
  const hit = new T.Raycaster(),
    plane = new T.Plane(),
    offset = new T.Vector3();
  function ray(e: PointerEvent) {
    const r = canvas.getBoundingClientRect();
    hit.setFromCamera(
      new T.Vector2(
        (2 * (e.clientX - r.left)) / r.width - 1,
        1 - (2 * (e.clientY - r.top)) / r.height,
      ),
      camera,
    );
    return hit.ray;
  }
  let drag = -1,
    pointer = -1,
    live = pose;
  const controller = new AbortController(),
    options = { capture: true, signal: controller.signal };
  canvas.addEventListener(
    "pointerdown",
    (e) => {
      if (e.button !== 0 || e.altKey || drag !== -1) return;
      const r = ray(e),
        pick = hit.intersectObjects(handles, false)[0];
      if (!pick) return;
      const h = pick.object as (typeof handles)[number];
      plane.setFromNormalAndCoplanarPoint(
        camera.getWorldDirection(new T.Vector3()),
        h.position,
      );
      if (!r.intersectPlane(plane, offset)) return;
      offset.sub(h.position);
      drag = handles.indexOf(h);
      pointer = e.pointerId;
      canvas.setPointerCapture(pointer);
      e.stopImmediatePropagation();
      e.preventDefault();
    },
    options,
  );
  const refresh = (next: ArmPose) => {
    const { palette, positions: p } = armFrames(rig, next);
    handles.forEach((h, i) => h.position.copy(p[i + 1 + Math.floor(i / 2)]));
    lines.forEach((line, i) =>
      line.geometry.setFromPoints(p.slice(3 * i, 3 * i + 3)),
    );
    display(palette);
  };
  canvas.addEventListener(
    "pointermove",
    (e) => {
      if (e.pointerId !== pointer) return;
      e.stopImmediatePropagation();
      const target = ray(e).intersectPlane(plane, new T.Vector3());
      if (!target) return;
      live = moveArm(rig, pose, drag, target.sub(offset), mirror);
      refresh(live);
    },
    options,
  );
  const release = (e: PointerEvent) => {
    if (e.pointerId !== pointer) return;
    e.stopImmediatePropagation();
    const id = pointer;
    drag = pointer = -1;
    if (canvas.hasPointerCapture(id)) canvas.releasePointerCapture(id);
    if (e.type === "pointerup") commit(live);
    else {
      live = pose;
      refresh(pose);
    }
  };
  canvas.addEventListener("pointerup", release, options);
  canvas.addEventListener("pointercancel", release, options);
  canvas.addEventListener("lostpointercapture", release, options);
  return () => {
    controller.abort();
    if (pointer >= 0 && canvas.hasPointerCapture(pointer))
      canvas.releasePointerCapture(pointer);
    scene.remove(group);
    for (const line of lines) {
      line.geometry.dispose();
      line.material.dispose();
    }
    for (const h of handles) h.material.dispose();
    geometry.dispose();
  };
}
