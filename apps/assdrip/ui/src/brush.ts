import * as T from "three";
import type { Layer } from "./geometry";
import type { Action, Piece, Triple } from "./api";

export type Options = {
  tool: string;
  through: boolean;
  radius: number;
  amount: number;
  weight: number;
  bone: number;
};
type Hit = { vertices: number[]; bary: Triple };
type Drag = {
  pointer: number;
  hits: Hit[];
  origin: T.Vector3;
  lastX: number;
  lastY: number;
  delta: Triple;
};

function heat(layer: Layer, bone: number | null, fabric = false) {
  const mesh = layer.mesh;
  const geometry = mesh.geometry;
  const before = mesh.material;
  const points = geometry.getAttribute("point"),
    spans = geometry.getAttribute("span");
  const frozen = geometry.getAttribute("frozen");
  const c = new T.Color(),
    cols = new Float32Array(points.count * 3);
  const table = layer.table;
  for (let i = 0; i < points.count; i++) {
    if (frozen.getX(i) > 0) c.set("#77ddff");
    else if (fabric) {
      const w = (layer.movement?.mask[points.getX(i)] ?? 0) / 255;
      c.setHSL(0.65 * (1 - w), 0.89, 0.27 + 0.25 * Math.sqrt(w));
    } else if (bone !== null) {
      let w = 0;
      const start = spans.getX(i),
        end = start + spans.getY(i);
      for (let j = start; j < end; j++) {
        if (table[j * 2] === bone) {
          w = table[j * 2 + 1];
          break;
        }
      }
      c.setHSL(0.65 * (1 - w), 0.89, 0.12 + 0.4 * Math.sqrt(w));
    } else c.set("#999ca8");
    c.toArray(cols, i * 3);
  }
  geometry.setAttribute("color", new T.BufferAttribute(cols, 3));
  const mat = new T.MeshStandardMaterial({
    vertexColors: true,
    side: T.DoubleSide,
    roughness: 0.7,
  });
  mesh.material = before.map(() => mat);
  return () => {
    mesh.material = before;
    geometry.deleteAttribute("color");
    mat.dispose();
  };
}

export function paintSurface(
  canvas: HTMLCanvasElement,
  camera: T.PerspectiveCamera,
  layers: Map<string, Layer>,
  item: Piece,
  opts: Options,
  run: (a: Action) => void,
  exit: () => void,
  draw: () => void,
  inspect: (rows: [number, number][]) => void,
) {
  const layer = layers.get(item.id);
  if (!layer || !item.visible) return () => {};
  const weights = ["target", "add", "subtract", "blend"].includes(opts.tool);
  const fabric = ["loosen", "pin"].includes(opts.tool);
  const clear =
    weights ||
    fabric ||
    item.frozen ||
    opts.tool === "freeze" ||
    opts.tool === "thaw"
      ? heat(layer, weights ? opts.bone : null, fabric)
      : undefined;
  draw();
  const ring = document.createElement("div");
  ring.className = "brushCursor";
  ring.hidden = true;
  canvas.parentElement!.appendChild(ring);
  const ray = new T.Raycaster();
  const ndc = new T.Vector2();
  const meshes = [...layers.values()]
    .filter((l) => l.mesh.visible)
    .map((l) => l.mesh);
  const geo = layer.mesh.geometry;
  const read = (i: number) =>
    new T.Vector3().fromBufferAttribute(geo.getAttribute("position"), i);
  let drag: Drag | undefined;
  function sample(ev: PointerEvent) {
    const box = canvas.getBoundingClientRect();
    const x = ev.clientX - box.left,
      y = ev.clientY - box.top;
    ndc.set((2 * x) / box.width - 1, 1 - (2 * y) / box.height);
    ray.setFromCamera(ndc, camera);
    if (drag && opts.tool === "move") {
      const plane = new T.Plane().setFromNormalAndCoplanarPoint(
        camera.getWorldDirection(new T.Vector3()),
        drag.origin,
      );
      const p = ray.ray.intersectPlane(plane, new T.Vector3());
      if (p) drag.delta = p.sub(drag.origin).toArray();
      ring.style.left = x + "px";
      ring.style.top = y + "px";
      return;
    }
    const hit = ray
      .intersectObjects(meshes, false)
      .find(
        (h) =>
          h.face &&
          (h.object as Layer["mesh"]).material[h.face.materialIndex]?.visible,
      );
    if (!hit?.face || hit.object !== layer!.mesh) {
      ring.hidden = true;
      return;
    }
    const point = hit.point;
    const px =
      (box.height * opts.radius * 0.001) /
      (Math.tan(T.MathUtils.degToRad(camera.fov * 0.5)) *
        -point.clone().applyMatrix4(camera.matrixWorldInverse).z);
    ring.hidden = false;
    Object.assign(ring.style, {
      width: px + "px",
      height: px + "px",
      left: x + "px",
      top: y + "px",
    });
    if (
      drag &&
      (drag.hits.length >= 1024 ||
        Math.hypot(drag.lastX - x, drag.lastY - y) < Math.max(1, px * 0.11))
    )
      return;
    const { a, b, c } = hit.face;
    const bary = T.Triangle.getBarycoord(
      point,
      read(a),
      read(b),
      read(c),
      new T.Vector3(),
    );
    if (!bary) return;
    const dab: Hit = {
      vertices: [a, b, c].map((i) => geo.getAttribute("point").getX(i)),
      bary: bary.toArray(),
    };
    if (drag) {
      drag.hits.push(dab);
      drag.lastX = x;
      drag.lastY = y;
    }
    return { point, dab, x, y };
  }
  function down(ev: PointerEvent) {
    if (ev.button !== 0 || ev.altKey || drag) return;
    const hit = sample(ev);
    if (!hit) return;
    if (opts.tool === "inspect") {
      ev.stopImmediatePropagation();
      const spans = geo.getAttribute("span"),
        points = geo.getAttribute("point");
      const weights = new Map<number, number>();
      const vertices = new Map(
        hit.dab.vertices.map((id, i) => [id, hit.dab.bary[i]]),
      );
      for (let i = 0; i < points.count && vertices.size; i++) {
        const id = points.getX(i),
          coeff = vertices.get(id);
        if (coeff === undefined) continue;
        vertices.delete(id);
        for (let j = spans.getX(i); j < spans.getX(i) + spans.getY(i); j++) {
          const bone = layer!.table[2 * j];
          weights.set(
            bone,
            (weights.get(bone) ?? 0) + coeff * layer!.table[2 * j + 1],
          );
        }
      }
      inspect(
        [...weights].filter(([, v]) => v > 0.00001).sort((a, b) => b[1] - a[1]),
      );
      return;
    }
    ev.stopImmediatePropagation();
    ev.preventDefault();
    canvas.setPointerCapture(ev.pointerId);
    drag = {
      pointer: ev.pointerId,
      hits: [hit.dab],
      origin: hit.point,
      lastX: hit.x,
      lastY: hit.y,
      delta: [0, 0, 0],
    };
    ring.classList.add("active");
  }
  function move(ev: PointerEvent) {
    if (!drag && ev.buttons !== 0) {
      ring.hidden = true;
      return;
    }
    if (drag && drag.pointer !== ev.pointerId) return;
    if (drag) ev.stopImmediatePropagation();
    sample(ev);
  }
  function cancel() {
    const id = drag?.pointer;
    drag = undefined;
    ring.hidden = true;
    ring.classList.remove("active");
    if (id !== undefined && canvas.hasPointerCapture(id))
      canvas.releasePointerCapture(id);
  }
  function up(ev: PointerEvent) {
    if (!drag || drag.pointer !== ev.pointerId) return;
    ev.stopImmediatePropagation();
    sample(ev);
    const { hits, delta } = drag;
    cancel();
    run({
      type: "brush",
      id: item.id,
      stroke: { ...opts, revision: item.revision, hits, delta },
    });
  }
  function key(ev: KeyboardEvent) {
    if (ev.key === "Escape") {
      if (drag) cancel();
      else exit();
    }
  }
  function leave() {
    if (!drag) ring.hidden = true;
  }
  const ac = new AbortController();
  const bind = { capture: true, signal: ac.signal };
  canvas.addEventListener("pointerdown", down, bind);
  canvas.addEventListener("pointermove", move, bind);
  canvas.addEventListener("pointerup", up, bind);
  canvas.addEventListener("pointerleave", leave, bind);
  canvas.addEventListener("pointercancel", cancel, bind);
  canvas.addEventListener("lostpointercapture", cancel, bind);
  window.addEventListener("blur", cancel, bind);
  window.addEventListener("keydown", key, bind);
  return () => {
    ac.abort();
    cancel();
    ring.remove();
    clear?.();
    draw();
  };
}
