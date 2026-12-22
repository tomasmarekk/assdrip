import * as T from "three";
import { Coverage, pixels, runs, type Proposal } from "./coverage";
import type { Layer } from "./geometry";

export type PaintMode = "restore" | "hide" | "preview";
export type PaintStats = {
  count: number;
  undo: boolean;
  redo: boolean;
  empty: boolean;
};

export function paintMask(
  canvas: HTMLCanvasElement,
  camera: T.PerspectiveCamera,
  layers: Map<string, Layer>,
  body: Layer,
  surface: Coverage,
  proposal: Proposal,
  draw: () => void,
  stats: (state: PaintStats) => void,
) {
  let bits: Uint8Array = pixels(proposal.spans);
  const undo: Uint8Array[] = [],
    redo: Uint8Array[] = [];
  let tool: PaintMode = "restore",
    radius = 0.024;
  const before = Array.from(layers.values(), (l) => ({
    mesh: l.mesh,
    visible: l.mesh.visible,
  }));
  const geo = body.mesh.geometry,
    pos = geo.getAttribute("position");
  const count = surface.full.length / 3,
    centers = new Float32Array(count * 3),
    normals = new Float32Array(count * 3);
  const a = new T.Vector3(),
    b = new T.Vector3(),
    c = new T.Vector3();
  for (let i = 0; i < count; i++) {
    a.fromBufferAttribute(pos, surface.full[i * 3]);
    b.fromBufferAttribute(pos, surface.full[i * 3 + 1]);
    c.fromBufferAttribute(pos, surface.full[i * 3 + 2]);
    for (let k = 0; k < 3; k++)
      centers[3 * i + k] =
        (a.getComponent(k) + b.getComponent(k) + c.getComponent(k)) / 3;
    b.sub(a)
      .cross(c.sub(a))
      .normalize()
      .toArray(normals, 3 * i);
  }
  const shade = new T.MeshBasicMaterial({
    color: 0x38d6b0,
    side: T.DoubleSide,
    polygonOffset: true,
    polygonOffsetFactor: -2,
    polygonOffsetUnits: -2,
  });
  const overlay = new T.BufferGeometry();
  const copy = new T.BufferAttribute(new Float32Array(pos.count * 3), 3);
  for (let i = 0; i < pos.count; i++)
    copy.setXYZ(i, pos.getX(i), pos.getY(i), pos.getZ(i));
  overlay.setAttribute("position", copy);
  const indices = new T.BufferAttribute(new Uint32Array(count * 3), 1).setUsage(
    T.DynamicDrawUsage,
  );
  overlay.setIndex(indices);
  const tint = new T.Mesh(overlay, shade);
  tint.frustumCulled = false;
  body.mesh.add(tint);
  const ring = document.createElement("div");
  ring.className = "brushCursor";
  ring.hidden = true;
  canvas.parentElement!.appendChild(ring);
  const ray = new T.Raycaster(),
    ndc = new T.Vector2();
  let active: { id: number; start: Uint8Array; hide: boolean } | undefined,
    faces = 0;
  function refresh() {
    faces = 0;
    for (let i = 0; i < count; i++) {
      if (!surface.hidden(bits, i)) continue;
      for (let k = 0; k < 3; k++)
        indices.array[faces * 3 + k] = surface.full[3 * i + k];
      faces++;
    }
    overlay.setDrawRange(0, faces * 3);
    indices.needsUpdate = true;
    if (tool === "preview") surface.display([bits]);
    stats({
      count: faces,
      undo: !!undo.length,
      redo: !!redo.length,
      empty: !bits.includes(1),
    });
    draw();
  }
  function locate(e: PointerEvent) {
    const bounds = canvas.getBoundingClientRect();
    const x = e.clientX - bounds.left,
      y = e.clientY - bounds.top;
    ndc.set((2 * x) / bounds.width - 1, 1 - (2 * y) / bounds.height);
    ray.setFromCamera(ndc, camera);
    const hit = ray.intersectObject(body.mesh, false)[0];
    if (
      !hit?.face ||
      hit.faceIndex == null ||
      !surface.rects[hit.faceIndex * 4 + 2]
    ) {
      ring.hidden = true;
      return;
    }
    const diameter =
      (radius * bounds.height) /
      (hit.distance * Math.tan((camera.fov * Math.PI) / 360));
    ring.hidden = false;
    const hide = active?.hide ?? (tool === "hide") !== e.shiftKey;
    Object.assign(ring.style, {
      width: diameter + "px",
      height: diameter + "px",
      left: x + "px",
      top: y + "px",
      borderColor: hide ? "#39edc0" : "#fff",
    });
    if (!active) return hit;
    const { point: p, face } = hit;
    for (let i = 0; i < count; i++) {
      const j = 3 * i;
      if (i !== hit.faceIndex) {
        const d =
          (p.x - centers[j]) ** 2 +
          (p.y - centers[j + 1]) ** 2 +
          (p.z - centers[j + 2]) ** 2;
        if (
          d > radius ** 2 ||
          face.normal.x * normals[j] +
            face.normal.y * normals[j + 1] +
            face.normal.z * normals[j + 2] <
            0.35
        )
          continue;
      }
      surface.stamp(bits, i, hide);
    }
    refresh();
    return hit;
  }
  function remember(previous: Uint8Array) {
    if (previous.every((x, i) => bits[i] === x)) return;
    if (undo.length >= 16) undo.shift();
    undo.push(previous);
    redo.length = 0;
  }
  function finish(cancel: boolean) {
    if (!active) return;
    const { id, start } = active;
    active = undefined;
    if (cancel) bits = start;
    else remember(start);
    if (canvas.hasPointerCapture(id)) canvas.releasePointerCapture(id);
    ring.hidden = true;
    refresh();
  }
  function mode(t: PaintMode, mm: number) {
    finish(true);
    tool = t;
    radius = mm / 1000;
    ring.hidden = true;
    tint.visible = t !== "preview";
    for (const [id, l] of layers)
      l.mesh.visible = id === "body" || (t === "preview" && id === proposal.id);
    surface.display(t === "preview" ? [bits] : []);
    draw();
  }
  function history(forward: boolean) {
    if (active) return;
    const from = forward ? redo : undo,
      to = forward ? undo : redo;
    const next = from.pop();
    if (!next) return;
    to.push(bits);
    bits = next;
    refresh();
  }
  const abort = new AbortController(),
    bind = { capture: true, signal: abort.signal };
  canvas.addEventListener(
    "pointerdown",
    (e) => {
      if (
        active ||
        tool === "preview" ||
        e.button !== 0 ||
        e.altKey ||
        !locate(e)
      )
        return;
      e.stopImmediatePropagation();
      e.preventDefault();
      canvas.setPointerCapture(e.pointerId);
      active = {
        id: e.pointerId,
        start: bits.slice(),
        hide: (tool === "hide") !== e.shiftKey,
      };
      locate(e);
    },
    bind,
  );
  canvas.addEventListener(
    "pointermove",
    (e) => {
      if (active && active.id !== e.pointerId) return;
      if (active) e.stopImmediatePropagation();
      if (tool !== "preview" && (!e.buttons || active)) locate(e);
      else ring.hidden = true;
    },
    bind,
  );
  canvas.addEventListener(
    "pointerup",
    (e) => {
      if (active?.id !== e.pointerId) return;
      e.stopImmediatePropagation();
      locate(e);
      finish(false);
    },
    bind,
  );
  canvas.addEventListener(
    "pointerleave",
    () => {
      ring.hidden = true;
    },
    bind,
  );
  canvas.addEventListener("pointercancel", () => finish(true), bind);
  canvas.addEventListener("lostpointercapture", () => finish(true), bind);
  // Focus leaving a toolbar button on the first dab is not a window blur.
  window.addEventListener("blur", () => finish(true), { signal: abort.signal });
  window.addEventListener(
    "keydown",
    (e) => {
      if (document.querySelector('[role="dialog"]')) return;
      if (e.key === "Escape" && active) {
        e.preventDefault();
        finish(true);
      }
      if (e.ctrlKey && e.key.toLowerCase() === "z") {
        e.preventDefault();
        history(e.shiftKey);
      }
    },
    bind,
  );
  surface.display([]);
  refresh();
  return {
    mode,
    history,
    clear() {
      if (active) return;
      const old = bits;
      bits = new Uint8Array(bits.length);
      remember(old);
      refresh();
    },
    result() {
      return runs(bits);
    },
    dispose() {
      abort.abort();
      if (active && canvas.hasPointerCapture(active.id))
        canvas.releasePointerCapture(active.id);
      ring.remove();
      tint.removeFromParent();
      overlay.dispose();
      shade.dispose();
      for (const { mesh, visible } of before) mesh.visible = visible;
      draw();
    },
  };
}
