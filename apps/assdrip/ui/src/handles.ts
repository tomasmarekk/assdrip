import * as T from "three";
import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
import type { Placement } from "./api";
import {
  type Mode,
  placementMatrix,
  validPlacement,
  readPivot,
} from "./placement";

export function handles(
  canvas: HTMLCanvasElement,
  scene: T.Scene,
  camera: T.PerspectiveCamera,
  mesh: T.Mesh,
  initial: Placement,
  mode: Mode,
  preview: (p: Placement) => void,
  commit: (p: Placement) => void,
  redraw: () => void,
) {
  const inverse = placementMatrix(initial).invert();
  const anchor = mesh.geometry
    .boundingBox!.getCenter(new T.Vector3())
    .applyMatrix4(inverse);
  const pivot = new T.Object3D();
  const control = new TransformControls(camera, canvas);
  // Only a hit on an actual handle should capture the pointer. All other
  // gestures go to OrbitControls or selection, including right-button pan.
  control.disconnect();
  canvas.style.touchAction = "none";
  const helper = control.getHelper();
  scene.add(pivot, helper);
  control.setMode(mode);
  control.setSize(0.82);
  control.attach(pivot);
  control.addEventListener("change", redraw);
  mesh.matrixAutoUpdate = false;
  let value = initial,
    start = initial,
    active: number | undefined,
    changed = false;
  function display(p: Placement) {
    const matrix = placementMatrix(p);
    mesh.matrix.multiplyMatrices(matrix, inverse);
    mesh.matrixWorldNeedsUpdate = true;
    if (active === undefined) {
      matrix.decompose(pivot.position, pivot.quaternion, pivot.scale);
      pivot.position.copy(anchor).applyMatrix4(matrix);
      pivot.updateMatrixWorld();
    }
    redraw();
  }
  function update(p: Placement) {
    if (active !== undefined || !validPlacement(p)) return;
    value = p;
    display(p);
  }
  update(initial);
  function pointer(e: PointerEvent) {
    const b = canvas.getBoundingClientRect();
    return {
      x: (2 * (e.clientX - b.left)) / b.width - 1,
      y: 1 - (2 * (e.clientY - b.top)) / b.height,
      button: e.button,
    } as PointerEvent;
  }
  const scaleStart = new T.Vector3(),
    origin = new T.Vector2(),
    direction = new T.Vector2();
  function down(e: PointerEvent) {
    if (active !== undefined || e.button !== 0 || e.altKey || !e.isPrimary)
      return;
    const hit = pointer(e);
    control.pointerHover(hit);
    if (mode === "scale") {
      const screen = pivot.position.clone().project(camera);
      direction.set(
        ((hit.x - screen.x) * canvas.clientWidth) / 2,
        ((screen.y - hit.y) * canvas.clientHeight) / 2,
      );
      // The Z picker can occlude the central handle when looking along Z.
      // Measure scale in screen pixels so grazing angles cannot explode.
      if (direction.length() < 12) control.axis = "XYZ";
      direction.normalize();
      origin.set(e.clientX, e.clientY);
      scaleStart.copy(pivot.scale);
    }
    if (!control.axis) return;
    e.stopImmediatePropagation();
    canvas.setPointerCapture(e.pointerId);
    start = value;
    changed = false;
    active = e.pointerId;
    control.pointerDown(hit);
  }
  function move(e: PointerEvent) {
    if (active === undefined) {
      if (!e.buttons) control.pointerHover(pointer(e));
      return;
    }
    if (e.pointerId !== active) return;
    e.stopImmediatePropagation();
    control.setTranslationSnap(e.shiftKey ? 0.01 : null);
    control.setRotationSnap(e.shiftKey ? Math.PI / 12 : null);
    if (mode === "scale") {
      const drag = new T.Vector2(e.clientX, e.clientY).sub(origin);
      const pixels =
        control.axis === "XYZ" ? drag.x - drag.y : drag.dot(direction);
      const ratio = Math.exp(T.MathUtils.clamp(pixels / 135, -2, 2));
      const factor = e.shiftKey ? Math.round(ratio * 10) / 10 : ratio;
      pivot.scale.copy(scaleStart);
      for (const axis of ["x", "y", "z"] as const) {
        if (control.axis?.includes(axis.toUpperCase()))
          pivot.scale[axis] *= factor;
      }
    } else control.pointerMove(pointer(e));
    const next = readPivot(
      start,
      pivot,
      anchor,
      mode,
      !!control.axis?.includes("XYZ"),
    );
    if (!validPlacement(next)) return;
    value = next;
    display(value);
    if (!pending)
      pending = requestAnimationFrame(() => {
        pending = 0;
        if (active !== undefined) preview(value);
      });
    changed = true;
  }
  let pending = 0;
  function end(cancel: boolean) {
    if (active === undefined) return;
    cancelAnimationFrame(pending);
    pending = 0;
    const id = active;
    active = undefined;
    control.pointerUp(null);
    if (canvas.hasPointerCapture(id)) canvas.releasePointerCapture(id);
    if (cancel || !changed) {
      update(start);
      preview(start);
    } else {
      update(value);
      preview(value);
      commit(value);
    }
  }
  function up(e: PointerEvent) {
    if (active !== e.pointerId) return;
    e.stopImmediatePropagation();
    end(e.type !== "pointerup");
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Escape" && active !== undefined) {
      e.preventDefault();
      end(true);
    }
  }
  const blur = () => end(true);
  const listeners = new AbortController();
  const opts = { capture: true, signal: listeners.signal };
  canvas.addEventListener("pointerdown", down, opts);
  canvas.addEventListener("pointermove", move, opts);
  canvas.addEventListener("pointerup", up, opts);
  canvas.addEventListener("pointercancel", up, opts);
  canvas.addEventListener("lostpointercapture", up, opts);
  window.addEventListener("keydown", key, opts);
  window.addEventListener("blur", blur, { signal: listeners.signal });
  return {
    update,
    dragging: () => active !== undefined,
    dispose() {
      listeners.abort();
      end(true);
      control.detach();
      control.dispose();
      canvas.style.touchAction = "none";
      scene.remove(pivot, helper);
      mesh.matrixAutoUpdate = true;
      mesh.updateMatrix();
      redraw();
    },
  };
}
