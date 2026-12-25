import * as T from "three";
import type { Layer } from "./geometry";
import type { Action, Piece, Triple } from "./api";
import {
  anchorTool,
  brushTool,
  footprintOverlay,
  liveSculpt,
  surfaceFor,
} from "./footprint";
import { oppositeStrap, strapUnderTrim } from "./cord";
import { closestHit } from "./hit-grid";

export type Options = {
  tool: string;
  through: boolean;
  island: boolean;
  radius: number;
  amount: number;
  weight: number;
  bone: number;
};
type Hit = { vertices: number[]; bary: Triple };
type Drag = {
  tool: string;
  pointer: number;
  hits: Hit[];
  origin: T.Vector3;
  lastX: number;
  lastY: number;
  delta: Triple;
};

function weightColor(c: T.Color, w: number, fabric: boolean) {
  return c.setHSL(
    0.65 * (1 - w),
    0.89,
    fabric ? 0.27 + 0.25 * Math.sqrt(w) : 0.12 + 0.4 * Math.sqrt(w),
  );
}
const fabricColors = Array.from({ length: 256 }, (_, i) =>
  weightColor(new T.Color(), i / 255, true),
);

// Use the mesh's unlit ramp as a small bitmap. A multi-stop CSS gradient
// can block the first switch to Fabric while the GPU compiles its shader.
export function paintScale(canvas: HTMLCanvasElement, fabric: boolean) {
  const context = canvas.getContext("2d");
  if (!context) return;
  const row = context.createImageData(256, 1);
  const c = new T.Color();
  for (let i = 0; i < 256; i++) {
    const rgb = weightColor(c, i / 255, fabric).getHex();
    row.data[i * 4] = rgb >> 16;
    row.data[i * 4 + 1] = (rgb >> 8) & 255;
    row.data[i * 4 + 2] = rgb & 255;
    row.data[i * 4 + 3] = 255;
  }
  context.putImageData(row, 0, 0);
}
function heat(
  layer: Layer,
  mat: T.MeshStandardMaterial,
  bone: number | null,
  fabric = false,
) {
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
      c.copy(fabricColors[layer.movement?.mask[points.getX(i)] ?? 0]);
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
      weightColor(c, w, false);
    } else c.set("#999ca8");
    c.toArray(cols, i * 3);
  }
  geometry.setAttribute("color", new T.BufferAttribute(cols, 3));
  mesh.material = before.map(() => mat);
  return () => {
    mesh.material = before;
    geometry.deleteAttribute("color");
  };
}

export function paintSurface(
  canvas: HTMLCanvasElement,
  camera: T.PerspectiveCamera,
  layers: Map<string, Layer>,
  item: Piece,
  opts: Options,
  heatMaterial: T.MeshStandardMaterial,
  run: (a: Action) => void,
  exit: () => void,
  draw: () => void,
  inspect: (rows: [number, number][]) => void,
  referencePin: () => T.Vector3 | undefined,
) {
  const layer = layers.get(item.id);
  if (!layer || !item.visible) return () => {};
  const rigid = opts.tool === "rigid";
  const weights = ["target", "add", "subtract", "blend"].includes(opts.tool);
  const anchored = anchorTool(opts.tool);
  const fabric = anchored || opts.tool === "loosen" || opts.tool === "pin";
  const clear =
    rigid ||
    weights ||
    fabric ||
    item.frozen ||
    opts.tool === "freeze" ||
    opts.tool === "thaw"
      ? heat(layer, heatMaterial, weights ? opts.bone : null, fabric)
      : undefined;
  draw();
  const ring = document.createElement("div");
  ring.className = "brushCursor";
  if (anchored) {
    ring.style.borderColor = "#66f0a8";
    ring.style.boxShadow = "0 0 0 1px #09291c,0 0 10px #26de8266";
  }
  ring.hidden = true;
  canvas.parentElement!.appendChild(ring);
  const ray = new T.Raycaster();
  const ndc = new T.Vector2();
  const geo = layer.mesh.geometry;
  const sculpting = !weights && !fabric && opts.tool !== "inspect";
  const overlay =
    opts.tool === "inspect"
      ? undefined
      : footprintOverlay(layer.mesh, draw, layer.movement?.mask, sculpting);
  const targets = Array.from(layers.values())
    .filter((l) => l.mesh.visible)
    .map((l) => ({ object: l.mesh, geo: l.mesh.geometry }));
  const sculpt =
    overlay && sculpting && !rigid
      ? liveSculpt(layer.mesh, overlay.values, draw)
      : undefined;
  let frame = 0,
    committing = false;
  const hint = document.createElement("div");
  hint.className = "brushHint";
  hint.hidden = true;
  canvas.parentElement!.appendChild(hint);
  function hide() {
    hint.hidden = ring.hidden = true;
    overlay?.hide();
  }
  const read = (i: number) =>
    new T.Vector3().fromBufferAttribute(geo.getAttribute("position"), i);
  let drag: Drag | undefined;
  type Cursor = Pick<PointerEvent, "clientX" | "clientY" | "shiftKey">;
  function sample(ev: Cursor) {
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
      overlay?.show(drag.delta);
      sculpt?.update(drag.tool, opts.amount, opts.weight, drag.delta);
      ring.style.left = x + "px";
      ring.style.top = y + "px";
      return;
    }
    if (drag && (opts.island || anchored)) return;
    let hit = closestHit(ray.ray, targets);
    // The skin can occlude the very triangle marked by the scan. Only
    // allow a local sculpt dab which still covers the active reference pin.
    const pin = sculpting && !opts.island && referencePin();
    const reach = Math.min(opts.radius, 38) / 1000;
    if (pin && hit && hit.object === layers.get("body")?.mesh &&
        ray.ray.distanceSqToPoint(pin) <= reach * reach) {
      const picked = closestHit(ray.ray, [{ object: layer!.mesh, geo }]);
      if (picked && picked.point.distanceToSquared(pin) <= reach * reach
        && hit.point.distanceToSquared(picked.point) <= reach * reach)
        hit = picked;
    }
    if (!hit?.face || hit.object !== layer!.mesh) {
      if (!drag) {
        cancelAnimationFrame(frame);
        hide();
      } else ring.hidden = true;
      return;
    }
    const cord =
      opts.tool === "cord" || opts.tool === "pair"
        ? strapUnderTrim(
            geo,
            surfaceFor(geo),
            geo.getAttribute("point").getX(hit.face.a),
            hit.point,
          )
        : undefined;
    const point = cord?.point ?? hit.point;
    const px = anchored
      ? 18
      : opts.island || opts.tool === "inspect"
        ? 11
        : (box.height * opts.radius * 0.001) /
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
    const { a, b, c } = cord ?? hit.face;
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
    const other =
      opts.tool === "pair"
        ? oppositeStrap(geo, surfaceFor(geo), dab.vertices[0], point)
        : undefined;
    let mate: Hit | undefined;
    if (other) {
      const { a, b, c, point } = other;
      const coords = T.Triangle.getBarycoord(
        point,
        read(a),
        read(b),
        read(c),
        new T.Vector3(),
      );
      if (coords)
        mate = {
          vertices: [a, b, c].map((i) => geo.getAttribute("point").getX(i)),
          bary: coords.toArray(),
        };
    }
    const tool = drag?.tool ?? brushTool(opts.tool, ev.shiftKey);
    if (overlay) {
      // Keep original IDs in the pick sent to Rust. The sculpt preview
      // follows the matched edge groups from this exact revision.
      const count = overlay.stamp(
        sculpting
          ? [a, b, c].map((i) => surfaceFor(geo, true).ids.getX(i))
          : dab.vertices,
        point,
        { ...opts, tool },
        !!drag,
        mate && other
          ? { vertices: mate.vertices, point: other.point }
          : undefined,
      );
      if (drag) sculpt?.update(tool, opts.amount, opts.weight, drag.delta);
      hint.hidden = false;
      hint.textContent =
        (tool === "thaw" ? "Unfreeze" : tool[0].toUpperCase() + tool.slice(1)) +
        " · " +
        (count
          ? count.toLocaleString() + (count === 1 ? " point" : " points")
          : opts.island
            ? "No editable points"
            : "No editable points · Check radius and freeze");
      if (rigid && !count) {
        hint.textContent = "Already frozen · Attach frozen points in Rigid";
        return;
      }
      if (tool === "relax" && !count) {
        hint.textContent = "Relax · Move inside the fabric or increase Radius";
        return;
      }
      if (anchored) {
        const label = mate
          ? "Both straps"
          : cord
            ? "Strap under trim"
            : opts.tool === "cord"
              ? "Strap"
              : "Hemline";
        const pin = tool.startsWith("fix");
        let pinned = 0;
        if (!pin) for (const w of overlay.values.values()) if (!w) pinned++;
        const restored = pinned ? ` · Repin ${pinned.toLocaleString()}` : "";
        hint.textContent = count
          ? `${pin ? "Pin" : "Release"} · ${label} · ${(count - pinned).toLocaleString()} points${restored}`
          : opts.tool === "pair"
            ? "No clear pair · Try Strap for one side"
            : opts.tool === "cord"
              ? "Pick a narrow strap just below its anchor"
              : "Choose a higher point on the garment";
        if (!count) return;
      }
    }
    if (drag) {
      drag.hits.push(dab);
      drag.lastX = x;
      drag.lastY = y;
    }
    return { point, dab, mate, x, y, tool };
  }
  function down(ev: PointerEvent) {
    if (ev.button !== 0 || ev.altKey || drag) return;
    cancelAnimationFrame(frame);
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
      tool: hit.tool,
      pointer: ev.pointerId,
      hits: hit.mate ? [hit.dab, hit.mate] : [hit.dab],
      origin: hit.point,
      lastX: hit.x,
      lastY: hit.y,
      delta: [0, 0, 0],
    };
    sculpt?.update(drag.tool, opts.amount, opts.weight, drag.delta);
    ring.classList.add("active");
  }
  function path(ev: PointerEvent) {
    if (drag && !opts.island && !anchored && drag.tool !== "move") {
      const box = canvas.getBoundingClientRect();
      const x = drag.lastX + box.left,
        y = drag.lastY + box.top;
      const dx = ev.clientX - x,
        dy = ev.clientY - y;
      const count = Math.min(
        8,
        Math.ceil(Math.hypot(dx, dy) / Math.max(3, ring.offsetWidth * 0.28)),
      );
      for (let i = 1; i < count; i++)
        sample({
          clientX: x + (dx * i) / count,
          clientY: y + (dy * i) / count,
          shiftKey: ev.shiftKey,
        });
    }
    sample(ev);
  }
  function move(ev: PointerEvent) {
    if (!drag && ev.buttons !== 0) {
      hide();
      return;
    }
    if (drag && drag.pointer !== ev.pointerId) return;
    if (drag) ev.stopImmediatePropagation();
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => path(ev));
  }
  function cancel() {
    cancelAnimationFrame(frame);
    if (!committing) sculpt?.restore();
    const id = drag?.pointer;
    drag = undefined;
    hide();
    ring.classList.remove("active");
    if (id !== undefined && canvas.hasPointerCapture(id))
      canvas.releasePointerCapture(id);
  }
  function up(ev: PointerEvent) {
    if (!drag || drag.pointer !== ev.pointerId) return;
    ev.stopImmediatePropagation();
    path(ev);
    const { hits, delta, tool } = drag;
    committing = true;
    cancel();
    void Promise.resolve(
      run({
        type: "brush",
        id: item.id,
        stroke: { ...opts, tool, revision: item.revision, hits, delta },
      }),
    ).finally(() => {
      committing = false;
      sculpt?.restore();
    });
  }
  function key(ev: KeyboardEvent) {
    if (ev.key === "Escape" && !document.querySelector(":popover-open, [role=dialog]")) {
      if (drag) cancel();
      else exit();
    }
  }
  function leave() {
    if (!drag) {
      cancelAnimationFrame(frame);
      hide();
    }
  }
  const ac = new AbortController();
  const bind = { capture: true, signal: ac.signal };
  canvas.addEventListener("pointerdown", down, bind);
  canvas.addEventListener("pointermove", move, bind);
  canvas.addEventListener("pointerup", up, bind);
  canvas.addEventListener("pointerleave", leave, bind);
  canvas.addEventListener("wheel", leave, bind);
  canvas.addEventListener("pointercancel", cancel, bind);
  canvas.addEventListener("lostpointercapture", cancel, bind);
  window.addEventListener("blur", cancel, { signal: ac.signal });
  window.addEventListener("keydown", key, bind);
  return () => {
    ac.abort();
    cancel();
    ring.remove();
    hint.remove();
    overlay?.dispose();
    clear?.();
    draw();
  };
}
