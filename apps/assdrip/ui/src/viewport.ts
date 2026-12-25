import * as T from "three";
import { armEditor, type ArmPose, type ArmRig } from "./bind-pose";
import { invoke } from "@tauri-apps/api/core";
import { paintSurface, type Options } from "./brush";
import { previewMesh, updateFit } from "./fit-mesh";
import { decodeDistances, type LiveFit, type Field } from "./live-fit";
import { stretchedEdgePercent } from "./fit-strain";
import { handles } from "./handles";
import { placementMatrix, spacingInput, type Mode } from "./placement";
import { identity, suggest, setupHint } from "./zones";
import { splitHint, type SplitAxis } from "./split";
import { placeAttachment, type Joints } from "./attachment";
import type { Action, Finish, Piece, Placement, Report } from "./api";
import { locate, marker, necklineView, type Issue } from "./findings";
import { currentStack, type StackReport } from "./stack-check";
import { Coverage, readMask, type Proposal } from "./coverage";
import { paintMask, type PaintStats } from "./visibility";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { buffer, type Session } from "./api";
import { type Layer, detailPlan, makeMesh, Pose } from "./geometry";
import { fabricBarrier, type FabricLayer } from "./movement";
import { layerClearance, layerGuard } from "./layer-guard";
import { HatMask } from "./hat-mask";
import { ContactFrames } from "./contact-frames";
import { motionRoom } from "./layer-room";
import {
  previewLayers,
  spacingKey,
  SpacingCache,
  trimPreviews,
} from "./playback";

const noCorners = new Uint32Array();

export type Time = {
  frame: number;
  playing: boolean;
  reference: boolean;
  fabric: boolean;
  rate: number;
};
export class Viewport {
  private renderer: T.WebGLRenderer;
  private scene = new T.Scene();
  private camera = new T.PerspectiveCamera(28, 1, 0.005, 500);
  private controls: OrbitControls;
  private grid = new T.GridHelper(12, 120, 0x90929a, 0x74767e);
  private ground = new T.Mesh(
    new T.PlaneGeometry(200, 200),
    new T.ShadowMaterial({ opacity: 0.34 }),
  );
  private light = new T.DirectionalLight(0xfff3e7, 2.2);
  private layers = new Map<
    string,
    Layer & { revision: number; spacingRevision: number; lastShown: number }
  >();
  private pose = new Pose(0);
  private profile = "";
  private bodyHash = "";
  private coverage?: Coverage;
  private coverageKey = "";
  private masks: Uint8Array[] = [];
  private maskIds: string[] = [];
  private maskCounts = new WeakMap<Uint8Array, number>();
  maskCount(id: string) {
    const bits = this.masks[this.maskIds.indexOf(id)];
    if (!bits || !this.coverage) return 0;
    const cached = this.maskCounts.get(bits);
    if (cached !== undefined) return cached;
    let count = 0;
    for (let i = 0; i < this.coverage.full.length / 3; i++)
      if (this.coverage.hidden(bits, i)) count++;
    this.maskCounts.set(bits, count);
    return count;
  }
  reviewMask(proposal: Proposal, stats: (s: PaintStats) => void) {
    const body = this.layers.get("body");
    if (!body) throw Error("Select a body first.");
    this.seek(null);
    const surface = (this.coverage ??= new Coverage(body.mesh.geometry));
    const covered = this.pose.covered.value;
    const edit = paintMask(
      this.canvas,
      this.camera,
      this.layers,
      body,
      surface,
      proposal,
      () => {
        this.draw = true;
      },
      stats,
    );
    return {
      ...edit,
      mode: (mode: Parameters<typeof edit.mode>[0], radius: number) => {
        this.pose.covered.value = mode === "preview" && covered;
        edit.mode(mode, radius);
      },
      dispose: () => {
        this.pose.covered.value = covered;
        edit.dispose();
        if (this.coverage === surface) surface.display(this.masks);
        this.draw = true;
      },
    };
  }
  private distances?: Field;
  private preparing?: Promise<boolean>;
  private clearDistances() {
    this.distances?.map.dispose();
    this.distances = undefined;
    this.preparing = undefined;
  }
  prepareContact() {
    if (this.distances) return Promise.resolve(true);
    if (this.preparing) return this.preparing;
    const hash = this.bodyHash;
    if (!hash) return Promise.resolve(false);
    const task = invoke<ArrayBuffer>("body_distances", { hash })
      .then((data) => {
        if (this.disposed || this.preparing !== task) return false;
        const field = decodeDistances(data);
        this.distances = field;
        return true;
      })
      .catch(() => {
        if (this.preparing === task) this.preparing = undefined;
        return false;
      });
    this.preparing = task;
    return task;
  }
  liveContact(id: string) {
    const live = this.layers.get(id)?.live;
    if (!live || !this.distances) return;
    live.use(this.distances);
    this.draw = true;
    return () => {
      live.use();
      this.draw = true;
    };
  }
  private motion = "";
  private floor = 0;
  private request = 0;
  private observer: ResizeObserver;
  private last = 0;
  private statsStart = 0;
  private ticks = 0;
  private stamp = 0;
  private draw = true;
  private disposed = false;
  private visibility = true;
  private wire = false;
  private hair = true;
  private tuckHair = true;
  private hatMask = new HatMask();
  private fittingHat?: string;
  previewHat(id: string) {
    this.fittingHat = id;
    this.draw = true;
    return () => {
      if (this.fittingHat === id) this.fittingHat = undefined;
      this.draw = true;
    };
  }
  private coverHair() {
    const body = this.layers.get("body");
    if (!body?.brim) return;
    const value = body.brim;
    value.set(0, 0, 0, -1);
    if (!this.hair || !this.tuckHair) return;
    for (const piece of this.synced) {
      const layer = this.layers.get(piece.id);
      if (!layer?.mesh.visible) continue;
      const draft = this.fittingHat === piece.id;
      if (!draft && (!piece.weighted || !piece.fit)) continue;
      const plane = this.hatMask.plane(body.verts, layer, draft);
      if (plane && (!value.y || plane.w > value.w)) value.copy(plane);
    }
  }
  private generation = 0;
  private thumbnails = new WeakMap<
    T.BufferGeometry,
    Promise<string | undefined>
  >();
  thumbnail(id: string, part?: { axis: SplitAxis; positive: boolean }) {
    if (part) return this.captureThumbnail(id, part).catch(() => undefined);
    const layer = this.layers.get(id);
    if (!layer) return;
    const geo = layer.mesh.geometry;
    const cached = this.thumbnails.get(geo);
    if (cached) return cached;
    const pending = this.captureThumbnail(id).catch(() => {
      this.thumbnails.delete(geo);
      return undefined;
    });
    this.thumbnails.set(geo, pending);
    return pending;
  }
  private async captureThumbnail(
    id: string,
    part?: { axis: SplitAxis; positive: boolean },
  ) {
    const layer = this.layers.get(id);
    if (!layer) return;
    const geo = layer.mesh.geometry;
    const size = 192,
      canvas = document.createElement("canvas");
    canvas.width = canvas.height = size;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    let box = geo.boundingBox!;
    let clip: T.Plane | undefined;
    if (part) {
      const { axis, positive } = part;
      const split = splitHint(geo);
      if (split?.axis !== axis) return;
      const mid = split.plane;
      const vertices = geo.getAttribute("position");
      const point = new T.Vector3();
      box = new T.Box3();
      for (let i = 0; i < vertices.count; i++) {
        point.fromBufferAttribute(vertices, i);
        const onPositiveSide = point.getComponent(axis) > mid;
        if (onPositiveSide === positive) box.expandByPoint(point);
      }
      if (box.isEmpty()) return;
      const sign = positive ? 1 : -1;
      clip = new T.Plane(new T.Vector3().setComponent(axis, sign), -mid * sign);
    }
    const center = box.getCenter(new T.Vector3()),
      extent = box.getSize(new T.Vector3());
    const radius = Math.max(extent.x, extent.y, extent.z, 0.01) * 0.56;
    const camera = new T.OrthographicCamera(
      -radius,
      radius,
      radius,
      -radius,
      0.001,
      8 * radius,
    );
    camera.position
      .copy(center)
      .add(new T.Vector3(0.38 * radius, 0.35 * radius, 3 * radius));
    camera.lookAt(center);
    const scene = new T.Scene(),
      light = new T.DirectionalLight(0xfff9f3, 2);
    light.position.set(-1, 1, 2);
    // A brush may have temporarily swapped in the vertex heat map.
    const materials = layer.sourceMaterials.map(
      (m) =>
        new T.MeshStandardMaterial({
          map: m.map,
          color: m.color,
          side: T.DoubleSide,
        }),
    );
    const target = new T.WebGLRenderTarget(size, size);
    target.texture.colorSpace = T.SRGBColorSpace;
    scene.add(
      new T.Mesh(geo, materials),
      new T.HemisphereLight(0xffffff, 0xdfdfff, 1.8),
      light,
    );
    const old = this.renderer.getRenderTarget();
    const planes = this.renderer.clippingPlanes;
    try {
      const pixels = new Uint8Array(size * size * 4),
        img = ctx.createImageData(size, size);
      // Issue the copy now, then release the canvas immediately. A later
      // frame can render while the GPU finishes copying this small texture.
      let copy;
      try {
        if (clip) this.renderer.clippingPlanes = [clip];
        this.renderer.setRenderTarget(target);
        this.renderer.render(scene, camera);
        copy = this.renderer.readRenderTargetPixelsAsync(
          target,
          0,
          0,
          size,
          size,
          pixels,
        );
      } finally {
        this.renderer.clippingPlanes = planes;
        this.renderer.setRenderTarget(old);
      }
      await copy;
      if (this.disposed) return;
      for (let i = 0; i < size; i++)
        img.data.set(
          pixels.subarray(i * size * 4, (i + 1) * size * 4),
          (size - 1 - i) * size * 4,
        );
      ctx.putImageData(img, 0, 0);
      return canvas.toDataURL();
    } finally {
      target.dispose();
      materials.forEach((m) => m.dispose());
    }
  }
  private stackKey = "";
  private spacing = new SpacingCache();
  private stackRequest = 0;
  private separate = true;
  onLayerProblem?: (problem: string) => void;
  onSpacing?: (pending: boolean) => void;
  private updateSeparation() {
    // Painting and motion scans use the original mesh. Outfit checks
    // address the spaced reference mesh, including the layers underneath.
    this.pose.separate.value =
      this.separate && !this.exitBrush && (!this.removeMark || this.stackMark);
  }
  layering(enabled: boolean) {
    this.barriers.clear();
    this.separate = enabled;
    this.updateSeparation();
    if (!this.time.reference && !this.time.playing && !this.removeMark)
      this.animateFabric(0);
    this.draw = true;
  }
  private synced: Piece[] = [];
  private items = new Map<string, Piece>();
  private setupSequence = 0;
  private setupLayer?: {
    id: string;
    key: number;
    accessory?: unknown;
    rigid: boolean;
    inverse: T.Matrix3;
    points: Float32Array;
  };
  // Keep the draft out of the committed stack and out of its cache.
  setupSpacing(id: string, accessory?: unknown, rigid = false) {
    const mesh = this.layers.get(id)?.mesh;
    if (!mesh || !this.synced.some((p) => p.visible && p.id !== id && p.fit))
      return;
    const { points, inverse } = spacingInput(mesh);
    this.setupLayer = {
      id,
      key: ++this.setupSequence,
      inverse,
      points,
      accessory,
      rigid,
    };
    this.stack(this.synced);
  }
  endSetup() {
    if (!this.setupLayer) return;
    this.setupLayer = undefined;
    this.stack(this.synced);
  }
  private stack(pieces: Piece[], opening?: ArrayBuffer) {
    const draft = this.setupLayer;
    const order = pieces
      .filter((p) => p.visible && (p.fit || p.id === draft?.id))
      .map((p) => [p.id, p.revision] as const);
    const key = spacingKey(order, this.layers, draft?.key);
    if (this.stackKey === key) return;
    this.stackKey = key;
    this.barriers.clear();
    this.room = undefined;
    const request = ++this.stackRequest;
    // Offsets belong to the geometry, not its index in the layer list.
    // Keep that surface on screen until the fresh solve arrives. Removed,
    // unfitted and solo pieces must not inherit an old stack.
    const active = new Set(order.map(([id]) => id));
    for (const [id, l] of this.layers) {
      if (id === "body" || (active.size >= 2 && active.has(id))) continue;
      const a = l.mesh.geometry.getAttribute("stackOffset");
      a.array.fill(0);
      a.needsUpdate = true;
    }
    if (!this.profile || order.length < 2) {
      this.onSpacing?.(false);
      return;
    }
    const cached = opening ?? this.spacing.get(key);
    this.onSpacing?.(!cached);
    const current = () => !this.disposed && request === this.stackRequest;
    const response = cached
      ? Promise.resolve(cached)
      : this.spacing.compute(current, () => {
          if (!draft)
            return invoke<ArrayBuffer>("layer_preview", { pieces: order });
          const info = new TextEncoder().encode(
            JSON.stringify({
              id: draft.id,
              pieces: order,
              accessory: draft.accessory,
              rigid: draft.rigid,
            }),
          );
          const bytes = new Uint8Array(
            4 + info.length + draft.points.byteLength,
          );
          new DataView(bytes.buffer).setUint32(0, info.length, true);
          bytes.set(info, 4);
          bytes.set(new Uint8Array(draft.points.buffer), 4 + info.length);
          return invoke<ArrayBuffer>("setup_spacing", bytes);
        });
    void response
      .then((buf) => {
        if (!current() || !buf) return;
        const sizes = new Uint32Array(buf),
          values = new Float32Array(buf);
        let offset = 0;
        for (const [id] of order) {
          const n = sizes[offset++],
            geo = this.layers.get(id)?.mesh.geometry;
          if (!geo || !n || offset + 3 * n > sizes.length)
            throw Error("Layer preview does not match the outfit.");
          const dest = geo.getAttribute("stackOffset"),
            ids = geo.getAttribute("point");
          const local = draft?.id === id ? draft.inverse : undefined,
            q = new T.Vector3();
          for (let i = 0; i < ids.count; i++) {
            const j = offset + 3 * ids.getX(i);
            q.fromArray(values, j);
            if (local) q.applyMatrix3(local);
            dest.setXYZ(i, q.x, q.y, q.z);
          }
          dest.needsUpdate = true;
          offset += 3 * n;
        }
        this.barriers.clear();
        this.room = undefined;
        if ((!cached || opening) && !draft) this.spacing.store(key, buf);
        if (!this.time.reference && !this.time.playing && !this.removeMark)
          this.animateFabric(0);
        this.draw = true;
      })
      .catch((e) => {
        if (current()) {
          this.stackKey = "";
          this.onLayerProblem?.(String(e));
        }
      })
      .finally(() => {
        if (current()) this.onSpacing?.(false);
      });
  }
  private removeMark?: () => void;
  private stackMark = false;
  private markerPoint?: T.Vector3;
  reviewFrame?: number;
  time: Time = {
    frame: 0,
    playing: false,
    reference: true,
    fabric: false,
    rate: 0,
  };
  speed = 1;
  loop = true;
  playback(speed: number, loop: boolean) {
    this.speed = speed;
    this.loop = loop;
    this.onTick({ ...this.time });
  }
  private clocks = new Set<(t: Time) => void>();
  watchTime(tick: (t: Time) => void) {
    this.clocks.add(tick);
    tick({ ...this.time });
    return () => {
      this.clocks.delete(tick);
    };
  }
  private onTick(t: Time) {
    for (const tick of this.clocks) tick(t);
  }
  constructor(
    private canvas: HTMLCanvasElement,
    private pin: HTMLDivElement,
  ) {
    this.renderer = new T.WebGLRenderer({
      canvas,
      alpha: true,
      antialias: true,
      powerPreference: "high-performance",
    });
    const renderer = this.renderer;
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.75));
    renderer.setClearColor(0, 0);
    renderer.toneMapping = T.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.1;
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = T.PCFShadowMap;
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.enableDamping = true;
    this.controls.zoomToCursor = true;
    this.controls.dampingFactor = 0.15;
    this.controls.maxPolarAngle = Math.PI * 0.94;
    this.controls.addEventListener("change", () => {
      this.draw = true;
    });
    this.ground.rotation.x = -Math.PI * 0.5;
    this.ground.receiveShadow = true;
    this.grid.visible = false;
    this.grid.material.transparent = true;
    this.grid.material.opacity = 0.16;
    this.grid.material.depthWrite = false;
    const sky = new T.HemisphereLight(0xfff7f0, 0xdac6be, 1.16);
    const fill = new T.DirectionalLight(0xdce9ff, 1.05);
    fill.position.set(1, 1, 1);
    const rim = new T.DirectionalLight(0xdceaff, 3.15);
    rim.position.set(1, 1, -1.7);
    this.light.position.set(-2.2, 4, 2.5);
    this.light.castShadow = true;
    this.light.shadow.mapSize.set(2048, 2048);
    Object.assign(this.light.shadow.camera, {
      left: -1.6,
      right: 1.6,
      top: 2.1,
      bottom: -1.15,
      near: 0.1,
      far: 12,
    });
    this.light.shadow.camera.updateProjectionMatrix();
    this.light.shadow.normalBias = 0.0025;
    this.light.shadow.bias = -0.00015;
    this.scene.add(this.ground, this.grid, this.light, sky, fill, rim);
    this.camera.position.set(0.45, 1.03, 4);
    this.controls.target.set(0, 0.9, 0);
    // Start compilation alongside the first scene load. Reuse this program
    // for weight, freeze and movement paint across strokes and garments.
    const heat = new T.Mesh(new T.BufferGeometry(), this.brushMaterial);
    void renderer.compileAsync(heat, this.camera, this.scene);
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(canvas);
    this.resize();
    this.request = requestAnimationFrame(this.tick);
  }
  private resize() {
    const w = this.canvas.clientWidth,
      h = this.canvas.clientHeight;
    if (!w || !h) return;
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.draw = true;
  }
  private style(layer: Layer, slots: Finish[]) {
    layer.sourceMaterials.forEach((m, i) => {
      const s = slots[i];
      if (!s) return;
      m.color.setRGB(...s.color);
      m.metalness = s.metallic;
      m.roughness = s.roughness;
    });
    this.draw = true;
  }
  previewMaterials(item: Piece, slots: Finish[]) {
    const layer = this.layers.get(item.id);
    if (!layer || layer.revision !== item.revision) return;
    this.style(layer, slots);
    return () => {
      if (
        this.layers.get(item.id) === layer &&
        layer.revision === item.revision
      )
        this.style(layer, item.materials);
    };
  }
  async sync(
    state: Session,
    propertyEdit?: {
      id: string;
      revision: number;
      fabric?: boolean;
      layering?: boolean;
    },
    reopen = false,
  ) {
    this.clearMark();
    const gen = ++this.generation;
    // React can unmount the fitting panel while makeMesh is still loading
    // the replacement. Publish the accepted layer order before any await.
    const items = new Map(state.pieces.map((p) => [p.id, p]));
    this.items = items;
    const identity = state.profile
      ? state.profile.hash + (state.previewKey ?? "")
      : "";
    // Two saved revisions can have the same identifiers and counters.
    const changed = reopen || this.profile !== identity;
    const initial = !this.layers.size;
    if (changed) {
      this.clearDistances();
      this.bodyHash = state.profile?.hash ?? "";
      this.coverage = undefined;
      this.coverageKey = "";
      this.masks = [];
      this.layers.forEach((l) => l.dispose());
      this.layers.clear();
      const grain = this.pose.recoverGrain.value;
      this.pose.dispose();
      this.pose = new Pose(state.profile?.bones ?? 0);
      this.pose.recoverGrain.value = grain;
      this.profile = identity;
      this.stackKey = "";
      this.stackRequest++;
      this.spacing = new SpacingCache();
      this.onSpacing?.(false);
      this.layering(this.separate);
      this.motion = "";
      this.seek(null);
    }
    // On open, solve in parallel with decoding textures. Reveal the
    // complete outfit together, including the spacing on its first frame.
    const order =
      changed && state.profile
        ? state.pieces
            .filter((p) => p.visible && p.fit)
            .map((p) => [p.id, p.revision] as const)
        : [];
    const opening =
      order.length > 1
        ? this.spacing
            .compute(
              () => gen === this.generation && !this.disposed,
              () => invoke<ArrayBuffer>("layer_preview", { pieces: order }),
            )
            .catch(() => undefined) // Normal stack path retries and reports errors.
        : undefined;
    trimPreviews(this.layers, items);
    const motion = state.clip ? JSON.stringify(state.clip) : "";
    if (changed || this.motion !== motion) {
      const samples = state.clip
        ? new Float32Array(await buffer("animation"))
        : null;
      if (gen !== this.generation) return;
      this.pose.load(state.clip, samples);
      this.motion = motion;
      this.seek(null);
    }
    for (const p of [...(state.profile ? [null] : []), ...state.pieces]) {
      const id = p?.id ?? "body",
        revision = p?.revision ?? Number(!!state.profile?.skin);
      const before = this.layers.get(id);
      // Material and spacing settings keep the mesh and source textures.
      if (
        p &&
        before &&
        propertyEdit?.id === id &&
        before.revision === propertyEdit.revision &&
        revision === before.revision + 1
      ) {
        if (propertyEdit.fabric) {
          const mask = p.movement
            ? new Uint8Array(await buffer("movement:" + id))
            : undefined;
          if (gen !== this.generation || this.disposed) return;
          before.repaint(mask);
        } else this.style(before, p.materials);
        if (propertyEdit.layering) before.spacingRevision = revision;
        before.revision = revision;
      }
      if (before && before.revision === revision) {
        before.mesh.visible = p?.visible ?? this.visibility;
        if (before.mesh.visible) before.lastShown = gen;
        continue;
      }
      if (p && !p.visible) {
        if (before) before.mesh.visible = false;
        continue;
      }
      // Imported images are immutable for this piece. A different profile
      // or a new import has its own layer, even when filenames are identical.
      const next = await makeMesh(
        p,
        this.pose,
        state.profile?.skin,
        before?.textures,
        state.profile?.boneNames,
        !before && p?.visible && state.pieces.length === 1
          ? (surface) => {
              if (gen === this.generation && !this.disposed)
                this.prepareContacts({
                  ...surface,
                  boneNames: state.profile?.boneNames,
                });
            }
          : undefined,
      );
      if (gen !== this.generation || this.disposed) {
        next.dispose(before?.textures);
        return;
      }
      // A new revision after a brush stroke rebuilds the vertex buffer.
      // Carry spacing only when the rendered point mapping is identical.
      if (before && p?.fit) {
        const old = before.mesh.geometry,
          fresh = next.mesh.geometry;
        const ids = old.getAttribute("point").array,
          incoming = fresh.getAttribute("point").array;
        if (
          ids.length === incoming.length &&
          ids.every((id, i) => id === incoming[i])
        )
          fresh
            .getAttribute("stackOffset")
            .array.set(old.getAttribute("stackOffset").array);
      }
      before?.dispose(next.textures);
      if (next.hair) next.hair.visible = this.hair;
      next.mesh.visible = opening ? false : (p?.visible ?? this.visibility);
      next.mesh.material.forEach((m) => (m.wireframe = this.wire));
      this.layers.set(id, {
        ...next,
        revision,
        spacingRevision: revision,
        lastShown: gen,
      });
      this.scene.add(next.mesh);
    }
    const geometry = this.layers.get("body")?.mesh.geometry;
    const masked = state.pieces.filter((p) => p.visible && p.masked);
    const key = masked.map((p) => p.id + "@" + p.revision).join("/");
    if (geometry && this.coverageKey !== key) {
      const layers = await Promise.all(
        masked.map(async (p) => readMask(await buffer("mask:" + p.id))),
      );
      if (gen !== this.generation || this.disposed) return;
      this.maskIds = masked.map((p) => p.id);
      this.masks = layers;
      this.coverageKey = key;
      (this.coverage ??= new Coverage(geometry)).display(layers);
    }
    const body = geometry?.boundingBox;
    if (body) {
      const h = body.max.y - body.min.y;
      const chest = body.min.y + h * 0.705;
      this.pose.covered.value = state.pieces.some((p) => {
        const bounds = this.layers.get(p.id)?.mesh.geometry.boundingBox;
        return (
          !!bounds &&
          p.visible &&
          bounds.min.y < chest &&
          bounds.max.y > chest &&
          bounds.min.x < -0.04 * h &&
          bounds.max.x > 0.04 * h
        );
      });
    }
    this.barriers.clear();
    this.room = undefined;
    this.synced = state.pieces;
    if (
      this.setupLayer &&
      (changed ||
        !items.has(this.setupLayer.id) ||
        (items.get(this.setupLayer.id)?.fit &&
          this.layers.get(this.setupLayer.id)?.mesh.geometry !==
            this.fitGeometry))
    )
      this.setupLayer = undefined;
    const ready = opening && (await opening);
    if (gen !== this.generation || this.disposed) return;
    if (opening) {
      for (const [id, layer] of this.layers)
        layer.mesh.visible =
          id === "body" ? this.visibility : !!items.get(id)?.visible;
    }
    // Brush editing shows unspaced sources. Resolve the accepted group
    // once on exit instead of queuing an invisible solve on every stroke.
    if (!state.brushing) this.stack(state.pieces, ready);
    this.prepareContacts();
    if (
      !this.time.reference &&
      !this.time.playing &&
      !this.removeMark &&
      !this.pose.fabric.value &&
      this.bodySupport
    )
      this.animateFabric(0);
    if (changed || initial) this.frame();
    this.draw = true;
  }
  inspectNeckline(id: string, side: boolean) {
    const layer = this.layers.get(id),
      body = this.layers.get("body")?.mesh.geometry.boundingBox;
    if (!layer?.mesh.visible || !body) return;
    layer.mesh.updateWorldMatrix(true, false);
    const shot = necklineView(
      layer,
      this.time.reference ? null : this.pose.values,
      body.max.y - body.min.y,
      this.camera,
      side,
    );
    if (!shot) return;
    this.controls.target.copy(shot.center);
    this.camera.position.copy(shot.eye);
    this.controls.update();
    this.draw = true;
  }
  frameHead() {
    const bounds = this.layers.get("body")?.mesh.geometry.boundingBox;
    if (!bounds) return;
    const h = bounds.max.y - bounds.min.y;
    const center = bounds.getCenter(new T.Vector3());
    center.y = bounds.max.y - h * 0.107;
    this.controls.target.copy(center);
    this.camera.position.copy(center).add(new T.Vector3(0, 0, h * 0.52));
    this.controls.update();
    this.draw = true;
  }
  frame(id?: string, angle = 0, selection?: T.Box3) {
    const layer =
      this.layers.get(id ?? "body") ?? this.layers.values().next().value;
    if (!layer) return;
    layer.mesh.updateWorldMatrix(true, false);
    const bounds = (selection ?? layer.mesh.geometry.boundingBox!)
      .clone()
      .applyMatrix4(layer.mesh.matrixWorld);
    const size = bounds.getSize(new T.Vector3()),
      center = bounds.getCenter(new T.Vector3());
    if (!id) {
      // Frame the body slightly above center so shoes stay clear of the
      // context gradient. Selection framing still targets the mesh center.
      center.y -= size.y * 0.016;
      this.floor = bounds.min.y;
      this.ground.position.y = this.floor - 0.001;
      this.grid.position.y = this.floor;
    }
    const dist =
      Math.max(size.y, Math.max(size.x, size.z) / this.camera.aspect, 0.01) *
      (id ? 2.65 : 2.62);
    this.controls.target.copy(center);
    this.camera.position
      .copy(center)
      .add(
        new T.Vector3(
          Math.sin(angle) * dist,
          0.085 * dist,
          Math.cos(angle) * dist,
        ),
      );
    this.controls.update();
    this.draw = true;
  }
  hasGrain() {
    return [...this.layers.values()].some(
      ({ mesh, sourceMaterials }) =>
        mesh.visible && sourceMaterials.some((m) => !!m.userData.grain),
    );
  }
  settings(
    body: boolean,
    grid: boolean,
    wire: boolean,
    light: number,
    hair = true,
    tuckHair = true,
    recoverGrain = true,
  ) {
    this.pose.recoverGrain.value = recoverGrain;
    this.tuckHair = tuckHair;
    this.hair = hair;
    this.visibility = body;
    this.wire = wire;
    const person = this.layers.get("body");
    if (person) person.mesh.visible = body;
    if (person?.hair) person.hair.visible = hair;
    this.grid.visible = grid;
    this.light.intensity = light;
    this.layers.forEach((l) =>
      l.mesh.material.forEach((m) => (m.wireframe = wire)),
    );
    this.draw = true;
  }
  inspectOpening(center: T.Vector3, span: number, normal: T.Vector3) {
    const target = this.controls.target.clone();
    const eye = this.camera.position.clone();
    const bounds = this.layers.get("body")?.mesh.geometry.boundingBox;
    const origin = bounds?.getCenter(new T.Vector3()) ?? target;
    const look = normal.clone();
    if (look.dot(center.clone().sub(origin)) < 0) look.negate();
    // Include the surrounding rim even for tiny, horizontal wrist plugs.
    look.z += 0.3;
    const distance = Math.max(
      0.18,
      (span * 3) / Math.min(1, this.camera.aspect),
    );
    this.controls.target.copy(center);
    this.camera.position
      .copy(center)
      .addScaledVector(look.normalize(), distance);
    this.controls.update();
    this.draw = true;
    return () => {
      this.controls.target.copy(target);
      this.camera.position.copy(eye);
      this.controls.update();
      this.draw = true;
    };
  }
  // The native preview reports the exact world-space triangles of the
  // proposed copy. Keep them legible even when the body covers the cap.
  showOpenings(triangles: number[][]) {
    const geometry = new T.BufferGeometry();
    geometry.setAttribute(
      "position",
      new T.Float32BufferAttribute(triangles.flat(), 3),
    );
    const material = new T.MeshBasicMaterial({
      color: 0xffae42,
      transparent: true,
      opacity: 0.8,
      depthTest: false,
      depthWrite: false,
      side: T.DoubleSide,
    });
    const overlay = new T.Mesh(geometry, material);
    overlay.renderOrder = 1000;
    this.scene.add(overlay);
    this.draw = true;
    return () => {
      this.scene.remove(overlay);
      geometry.dispose();
      material.dispose();
      this.draw = true;
    };
  }
  // Resolve a click in the same pose as the rendered meshes. A CPU ray on
  // the source triangles would miss displaced cloth and select covered layers.
  private pickTarget = new T.WebGLRenderTarget(1, 1);
  private preparedPick = new WeakSet<T.Material>();
  private warmPick = false;
  private atPixel(e?: PointerEvent) {
    const rect = this.canvas.getBoundingClientRect();
    const { width, height } = this.canvas;
    const x = e
      ? Math.floor(((e.clientX - rect.left) * width) / rect.width)
      : Math.floor(width / 2);
    const y = e
      ? Math.floor(((e.clientY - rect.top) * height) / rect.height)
      : Math.floor(height / 2);
    if (x < 0 || y < 0 || x >= width || y >= height) return;
    const camera = this.camera.clone();
    camera.setViewOffset(width, height, x, y, 1, 1);
    const scene = new T.Scene();
    scene.background = new T.Color(0);
    const ids: string[] = [];
    for (const [id, layer] of this.layers) {
      const { mesh, pick } = layer;
      if (!mesh.visible) continue;
      const code = ids.push(id);
      this.preparedPick.add(pick);
      pick.color.setHex(code, T.LinearSRGBColorSpace);
      // The body can omit eyelash cards and other transparent face slots.
      const materials = mesh.material.map((m) => (m.visible ? pick : m));
      const proxy = new T.Mesh(mesh.geometry, materials);
      proxy.frustumCulled = false;
      proxy.matrixAutoUpdate = false;
      mesh.updateWorldMatrix(true, false);
      proxy.matrix.copy(mesh.matrixWorld);
      scene.add(proxy);
    }
    const before = this.renderer.getRenderTarget();
    const target = this.pickTarget;
    try {
      this.renderer.setRenderTarget(target);
      this.renderer.render(scene, camera);
      // A warmup draw queues shader compilation without a GPU readback.
      if (!e) return;
      const pixel = new Uint8Array(4);
      this.renderer.readRenderTargetPixels(target, 0, 0, 1, 1, pixel);
      const code = (pixel[0] << 16) | (pixel[1] << 8) | pixel[2];
      return ids[code - 1];
    } finally {
      this.renderer.setRenderTarget(before);
    }
  }

  private flash?: { id: string; start: number };
  highlight(id: string) {
    if (this.flash) {
      const prev = this.layers.get(this.flash.id);
      if (prev) prev.highlight.value = 0;
    }
    this.flash = { id, start: performance.now() };
    this.draw = true;
  }

  pickGarment(select: (id: string) => void) {
    let start: PointerEvent | undefined;
    const down = (e: PointerEvent) => {
      start = e.button === 0 && !e.altKey ? e : undefined;
    };
    const up = (e: PointerEvent) => {
      if (!start || start.pointerId !== e.pointerId) return;
      const distance = Math.hypot(
        start.clientX - e.clientX,
        start.clientY - e.clientY,
      );
      start = undefined;
      if (distance > 4) return;
      const id = this.atPixel(e);
      if (id && id !== "body") {
        this.highlight(id);
        select(id);
      }
    };
    this.canvas.addEventListener("pointerdown", down);
    this.canvas.addEventListener("pointerup", up);
    return () => {
      this.canvas.removeEventListener("pointerdown", down);
      this.canvas.removeEventListener("pointerup", up);
    };
  }
  onReference?: (reference: boolean) => void;
  showPlacement(id: string, initial: Placement, p: Placement) {
    const mesh = this.layers.get(id)?.mesh;
    if (!mesh) return;
    const auto = mesh.matrixAutoUpdate,
      old = mesh.matrix.clone();
    mesh.matrixAutoUpdate = false;
    mesh.matrix.multiplyMatrices(
      placementMatrix(p),
      placementMatrix(initial).invert(),
    );
    mesh.matrixWorldNeedsUpdate = true;
    this.draw = true;
    return () => {
      mesh.matrixAutoUpdate = auto;
      mesh.matrix.copy(old);
      mesh.matrixWorldNeedsUpdate = true;
      this.draw = true;
    };
  }
  setupHint(item: Piece) {
    return setupHint(
      item.name,
      item.dress,
      this.layers.get(item.id)?.mesh.geometry,
      item.sourceName,
      item.pairPossible,
    );
  }
  separation(id: string) {
    const geometry = this.layers.get(id)?.mesh.geometry;
    return geometry && splitHint(geometry);
  }
  materialFaces(id: string) {
    return this.layers.get(id)?.detail.materialFaces() ?? [];
  }
  previewParts(item: Piece, slots: ReadonlySet<number>) {
    const layer = this.layers.get(item.id);
    if (!layer || layer.revision !== item.revision) return;
    const materials = layer.mesh.material;
    const visible = materials.map((m) => m.visible);
    // The copy keeps whole source slots, even in a reduced viewport.
    layer.detail.edit(true);
    materials.forEach((m, slot) => (m.visible = slots.has(slot)));
    this.draw = true;
    return () => {
      materials.forEach((m, slot) => (m.visible = visible[slot]));
      layer.detail.edit(false);
      this.draw = true;
    };
  }
  frameParts(id: string, slots: ReadonlySet<number>) {
    const layer = this.layers.get(id);
    if (!layer) return;
    const geometry = layer.mesh.geometry;
    const points = geometry.getAttribute("position");
    const indices = layer.detail.originalIndices();
    const bounds = new T.Box3();
    const vertex = new T.Vector3();
    let start = 0;
    layer.detail.materialFaces().forEach((count, slot) => {
      const end = start + 3 * count;
      if (slots.has(slot))
        for (let i = start; i < end; i++)
          bounds.expandByPoint(vertex.fromBufferAttribute(points, indices[i]));
      start = end;
    });
    if (!bounds.isEmpty()) this.frame(id, 0, bounds);
  }
  placementFor(
    id: string,
    selection: Set<number>,
    keep: boolean,
    kind: string,
    initial: Placement,
    joint?: string,
    positions?: Joints,
  ) {
    const mesh = this.layers.get(id)?.mesh,
      body = this.layers.get("body")?.mesh.geometry;
    if (!mesh || !body) return identity;
    let bounds = mesh.geometry.boundingBox!;
    let inverse: T.Matrix4 | undefined;
    if (
      initial.scale !== 1 ||
      initial.translation_mm.some(Boolean) ||
      initial.degrees.some(Boolean) ||
      initial.factors?.some((f) => f !== 1)
    ) {
      // A reopened placement is already in world space. Recover the exact
      // source bounds, including after a rotation or a nonuniform scale.
      inverse = placementMatrix(initial).invert();
      const q = new T.Vector3();
      const positions = mesh.geometry.getAttribute("position");
      bounds = new T.Box3();
      for (let i = 0; i < positions.count; i++)
        bounds.expandByPoint(
          q.fromBufferAttribute(positions, i).applyMatrix4(inverse),
        );
    }
    // A mounting joint is inside the body. Seat the default headwear or
    // backpack on the measured surface, while keeping custom joints exact.
    const onSurface =
      (joint === "head" && (kind === "Hat" || kind === "Glasses")) ||
      (kind === "Backpack" &&
        joint === (positions?.spine_03 ? "spine_03" : "spine_05"));
    if (joint && positions?.[joint] && !onSurface)
      return placeAttachment(
        body.boundingBox!,
        bounds,
        joint,
        positions,
        keep,
        mesh.geometry,
        body,
        inverse,
        kind === "Gloves"
          ? kind
          : (this.items.get(id)?.sourceName ?? this.items.get(id)?.name),
      );
    return suggest(
      body,
      bounds,
      selection,
      keep,
      kind,
      initial.degrees.some(Boolean) ? undefined : mesh.geometry,
      positions,
      inverse,
    );
  }
  isolate(id?: string) {
    return previewLayers(
      this.layers,
      () => ({ items: this.items, body: this.visibility }),
      () => (this.draw = true),
      id,
    );
  }
  fittingPose(
    rig: ArmRig,
    pose: ArmPose,
    mirror: boolean,
    commit?: (q: ArmPose) => void,
  ) {
    const view = this.pose;
    if (view.values.length !== rig.groups.length * 16) return;
    const dispose = armEditor(
      this.canvas,
      this.scene,
      this.camera,
      rig,
      pose,
      mirror,
      (palette) => {
        rig.groups.forEach((g, i) => palette[g].toArray(view.values, i * 16));
        view.enabled.value = true;
        view.matrix.needsUpdate = true;
        this.draw = true;
      },
      commit,
    );
    return () => {
      dispose?.();
      view.sample(null);
      this.draw = true;
    };
  }
  fittingView(id: string, isolated: boolean) {
    this.seek(null);
    const restore = this.isolate(isolated ? id : undefined);
    if (isolated) this.frame(id, 0);
    return () => {
      restore();
      if (isolated) this.frame();
    };
  }
  // Update only the disposable fitting geometry. The handles already apply
  // the placement as a mesh transform, so convert the fitted world positions
  // back to the handle's local frame without moving its pivot.
  refitted(id: string, positions: Float32Array, p: Placement) {
    const geo = this.layers.get(id)?.mesh.geometry;
    if (
      !geo ||
      geo !== this.fitGeometry ||
      (p === identity && positions === this.boundPoints)
    )
      return;
    const bind = placementMatrix(p);
    this.boundPoints = p === identity ? positions : undefined;
    const live = this.fitLive;
    live?.uniforms.contactBind.value.copy(bind);
    const changed = updateFit(
      geo,
      positions,
      p === identity ? undefined : bind.invert(),
      live?.uniforms.fitPrevious.value ?? 0,
    );
    live?.solved(performance.now(), changed && this.animateFit());
    this.draw = true;
  }
  private fitLive?: LiveFit;
  private animateFit() {
    return !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  }
  previewClearance(mm: number) {
    this.fitLive?.clearance(mm, performance.now(), this.animateFit());
    this.draw = true;
  }
  private fitGeometry?: T.BufferGeometry;
  private boundPoints?: Float32Array;
  fitStretch(item: Piece, positions: Float32Array, hands?: Joints) {
    const layer = this.layers.get(item.id);
    if (
      !layer ||
      layer.revision !== item.revision ||
      item.fit ||
      item.placement.factors?.some((f) => f !== 1)
    )
      return;
    return stretchedEdgePercent(
      layer.verts,
      layer.detail.originalIndices(),
      positions,
      hands,
    );
  }
  pattern(id: string, positions: Float32Array) {
    const layer = this.layers.get(id);
    if (!layer) return;
    // Keep the source buffer intact so Back and Cancel are lossless.
    const original = layer.mesh.geometry;
    const geo = previewMesh(original);
    const changed = updateFit(geo, positions, undefined, 0, original);
    this.fitLive = layer.live;
    this.fitLive?.solved(performance.now(), changed && this.animateFit());
    const covered = this.pose.covered.value;
    const body = this.layers.get("body")?.mesh.geometry.boundingBox;
    const box = geo.boundingBox;
    if (body && box) {
      const h = body.max.y - body.min.y;
      const chest = body.min.y + h * 0.705;
      this.pose.covered.value =
        covered ||
        (box.min.y < chest &&
          box.max.y > chest &&
          box.min.x < -0.04 * h &&
          box.max.x > 0.04 * h);
    }
    layer.mesh.geometry = geo;
    this.fitGeometry = geo;
    this.boundPoints = positions;
    layer.live?.uniforms.contactBind.value.identity();
    this.draw = true;
    return () => {
      if (this.fitGeometry === geo) {
        this.fitLive?.solved(performance.now(), false);
        this.fitLive = undefined;
        this.fitGeometry = undefined;
        this.boundPoints = undefined;
      }
      if (this.layers.get(id) === layer) this.pose.covered.value = covered;
      layer.mesh.geometry = original;
      geo.dispose();
      this.draw = true;
    };
  }
  manipulate(
    item: Piece,
    mode: Mode,
    preview: (p: Placement) => void,
    commit: (p: Placement) => void,
    initial = item.placement,
  ) {
    const l = this.layers.get(item.id);
    if (
      !this.time.reference ||
      !l?.mesh.visible ||
      l.revision !== item.revision
    )
      return;
    this.warmPick =
      mode === "translate" &&
      [...this.layers.values()].some(
        ({ mesh, pick }) => mesh.visible && !this.preparedPick.has(pick),
      );
    return handles(
      this.canvas,
      this.scene,
      this.camera,
      l.mesh,
      initial,
      mode,
      preview,
      commit,
      () => (this.draw = true),
      (e) => this.atPixel(e) === item.id,
    );
  }
  detailCount(id: string) {
    return this.layers.get(id)?.detail.count();
  }
  cancelDetail(item: Piece) {
    const l = this.layers.get(item.id);
    if (l?.revision === item.revision) {
      l.detail.cancel();
      this.draw = true;
    }
  }
  async previewDetail(item: Piece, value: number) {
    const l = this.layers.get(item.id);
    if (!l || l.revision !== item.revision)
      throw Error("Select the garment again.");
    const n = await l.detail.preview(() => detailPlan(item, value));
    if (!this.disposed && l === this.layers.get(item.id)) {
      this.draw = true;
      return n;
    }
  }
  private readonly brushMaterial = new T.MeshStandardMaterial({
    vertexColors: true,
    side: T.DoubleSide,
    roughness: 0.7,
  });
  private exitBrush?: () => void;
  clearMark() {
    if (!this.removeMark) return;
    this.removeMark();
    this.removeMark = undefined;
    this.stackMark = false;
    this.updateSeparation();
    this.reviewFrame = undefined;
    this.markerPoint = undefined;
    this.pin.hidden = true;
    this.draw = true;
  }
  clearStackMark() {
    if (this.stackMark) this.clearMark();
  }
  locateStack(report: StackReport, info: Parameters<typeof marker>[1]) {
    if (
      !this.separate ||
      this.exitBrush ||
      this.setupLayer ||
      !currentStack(report, this.bodyHash, this.synced) ||
      this.stackKey !== spacingKey(report.pieces, this.layers) ||
      report.pieces.some(([id, revision]) => {
        const layer = this.layers.get(id);
        return !layer?.mesh.visible || layer.revision !== revision;
      })
    )
      return false;
    this.seek(null);
    const target = this.controls.target.clone();
    const eye = this.camera.position.clone();
    const remove = marker(this.scene, info, true);
    this.stackMark = true;
    this.removeMark = () => {
      remove();
      this.controls.target.copy(target);
      this.camera.position.copy(eye);
      this.controls.update();
    };
    this.updateSeparation();
    this.markerPoint = info.center;
    this.pin.querySelector("span > span")!.textContent = "Outfit crossing";
    const look = new T.Vector3(info.center.x, 0, info.center.z);
    if (look.length() < 0.045) look.set(0, 0, 1);
    look.normalize().y = 0.12;
    this.controls.target.copy(info.center);
    this.camera.position.copy(info.center).addScaledVector(look, 0.65);
    this.controls.update();
    this.draw = true;
    return true;
  }
  locateIssue(
    item: Piece,
    report: Report,
    index: number,
    issue: Issue,
    reference: boolean,
    label: string,
  ) {
    const layer = this.layers.get(item.id);
    if (
      !layer?.mesh.visible ||
      layer.revision !== item.revision ||
      !this.pose.clip ||
      report.frames.length !== this.pose.clip.frames ||
      !report.frames[index]
    )
      return false;
    // Motion findings are measured on the original skinned mesh.
    this.seek(reference ? null : index, false);
    const info = locate(
      layer,
      report.frames[index],
      issue,
      reference ? null : this.pose.values,
    );
    if (!info) return false;
    this.removeMark = marker(this.scene, info, true);
    this.updateSeparation();
    this.markerPoint = info.center.clone();
    this.pin.querySelector("span > span")!.textContent = label;
    if (!reference) return true;
    this.reviewFrame = index;
    const { center } = info;
    const look = new T.Vector3(center.x, 0, center.z);
    if (look.length() < 0.045) look.set(0, 0, 1);
    look.normalize().y = 0.12;
    this.controls.target.copy(center);
    this.camera.position.copy(center).addScaledVector(look, 1.08);
    this.controls.update();
    this.draw = true;
    return true;
  }
  previewBrush() {
    this.stack(this.synced);
    this.draw = true;
  }
  brush(
    item: Piece,
    opts: Options,
    run: (a: Action) => void,
    close: () => void,
    preview: () => void,
    inspect: (rows: [number, number][]) => void,
    focus: boolean,
  ) {
    if (!this.time.reference) this.seek(null);
    // Paint on the underlying surface without the unspaced shirt blocking
    // the jacket. Restrict picking to exactly the layers shown while editing.
    const hidden = this.synced.filter(
      (p) =>
        focus &&
        p.id !== item.id &&
        p.visible &&
        this.layers.get(p.id)?.mesh.visible,
    );
    for (const p of hidden) this.layers.get(p.id)!.mesh.visible = false;
    const detail = this.layers.get(item.id)?.detail;
    detail?.edit(true);
    const cleanup = paintSurface(
      this.canvas,
      this.camera,
      this.layers,
      item,
      opts,
      this.brushMaterial,
      run,
      close,
      () => (this.draw = true),
      inspect,
      () => (this.reviewFrame !== undefined ? this.markerPoint : undefined),
    );
    const restore = () => {
      if (!this.exitBrush) return;
      this.exitBrush = undefined;
      for (const p of hidden) {
        const mesh = this.layers.get(p.id)?.mesh;
        if (mesh)
          mesh.visible = this.synced.some((v) => v.id === p.id && v.visible);
      }
      this.updateSeparation();
      cleanup();
      detail?.edit(false);
      this.draw = true;
    };
    this.exitBrush = () => {
      restore();
      this.previewBrush();
      preview();
    };
    this.updateSeparation();
    return restore;
  }
  private fabricCurrent = false;
  resetFabric() {
    this.barriers.clear();
    this.pose.fabric.reset();
    this.fabricCurrent = false;
    if (this.time.fabric) {
      this.time.fabric = false;
      this.draw = true;
      this.onTick({ ...this.time });
    }
  }
  // Reuse a paused simulation for exact comparisons. If the pose changed
  // while disabled, start at this frame without replaying old momentum.
  toggleFabric() {
    if (!this.pose.clip) return;
    this.barriers.clear();
    if (!this.time.reference) this.clearMark();
    this.time.fabric = this.pose.fabric.toggle();
    // Unpainted shells may have received motion from a painted lining.
    // Recompute their contacts even when reusing the paused simulation.
    if (!this.time.reference) this.animateFabric(0, true, this.fabricCurrent);
    this.draw = true;
    this.onTick({ ...this.time });
  }
  private barriers = new Map<string, ((pose: Float32Array) => void)[]>();
  private room?: ReturnType<typeof motionRoom>;
  private frames = new ContactFrames();
  private prepareContacts(loading?: {
    verts: Float32Array;
    table: Float32Array;
    indices: Uint32Array;
    boneNames?: readonly string[];
  }) {
    const body = this.layers.get("body");
    const solo = this.synced.length === 1 ? this.synced[0] : undefined;
    const cloth =
      loading ??
      (solo?.visible && solo.weighted && solo.fit
        ? this.layers.get(solo.id)
        : undefined);
    const { clip, keys } = this.pose;
    if (
      !this.bodySupport ||
      !body ||
      !cloth ||
      ("movement" in cloth && cloth.movement) ||
      !clip ||
      !keys
    ) {
      this.frames.reset();
      this.pose.contacts.dispose();
      return;
    }
    if (cloth.verts !== this.pose.contacts.current)
      this.pose.contacts.dispose();
    this.frames.prepare({
      body: { verts: body.verts, table: body.table },
      cloth: { verts: cloth.verts, table: cloth.table },
      indices:
        "indices" in cloth ? cloth.indices : cloth.detail.originalIndices(),
      names: cloth.boneNames ?? [],
      keys,
      frames: clip.frames,
      fps: clip.fps,
    });
  }
  bodySupport = true;
  setBodySupport(active: boolean) {
    this.bodySupport = active;
    this.prepareContacts();
    this.barriers.clear();
    if (!this.time.reference && !this.removeMark) this.animateFabric(0);
    this.draw = true;
    this.onTick({ ...this.time });
  }
  private animateFabric(dt: number, preview = true, reusePaused = false) {
    const body = this.layers.get("body")?.contacts;
    const guardActive = preview && !!body && this.bodySupport;
    this.pose.guard.value = guardActive;
    this.pose.contacts.disable();
    const simulate = this.pose.fabric.value;
    if (!simulate && !guardActive) {
      if (!reusePaused) this.fabricCurrent = false;
      return;
    }
    if (!this.fabricCurrent) dt = 0;
    if (!reusePaused) this.fabricCurrent = preview && simulate;
    if (
      guardActive &&
      this.pose.separate.value &&
      !this.room &&
      this.synced.length > 1
    ) {
      const worn = this.synced.filter(
        (p) => p.visible && p.fit && this.layers.get(p.id)?.mesh.visible,
      );
      this.room = motionRoom(
        this.layers.get("body")!.verts,
        worn.map((piece) => {
          const layer = this.layers.get(piece.id)!;
          return {
            verts: layer.verts,
            indices: layer.detail.originalIndices(),
            table: layer.table,
            stack: layer.mesh.geometry.getAttribute("stackOffset").array,
            movement: layer.prepareGuard(),
            settings: piece.layering,
            thickness: piece.layering?.thicknessMm ?? 3,
          };
        }),
      );
    }
    let prepared = false;
    const below: FabricLayer[] = [];
    for (const piece of this.synced) {
      const layer = this.layers.get(piece.id);
      if (!layer) continue;
      const { mesh } = layer;
      const movement = !simulate
        ? undefined
        : preview && mesh.visible && !reusePaused
          ? layer.prepareFabric()
          : layer.movement?.current;
      if (
        guardActive &&
        mesh.visible &&
        this.time.playing &&
        this.synced.length === 1 &&
        !layer.movement &&
        layer.guard === null
      ) {
        const ready = this.frames.playback(layer.verts, this.time.frame);
        if (
          ready &&
          this.pose.contacts.update(
            layer.verts,
            ready,
            this.renderer.capabilities.maxTextureSize,
          )
        )
          continue;
      }
      const guard =
        guardActive && mesh.visible ? layer.prepareGuard() : undefined;
      const contacts =
        preview &&
        this.pose.separate.value &&
        piece.fit &&
        mesh.visible &&
        piece.visible &&
        piece.layering?.enabled !== false;
      const obstacle: FabricLayer = {
        verts: layer.verts,
        indices: layer.detail.originalIndices(),
        table: layer.table,
        bones: layer.boneNames,
        stack: mesh.geometry.getAttribute("stackOffset").array,
        movement: movement ?? guard,
        thickness: piece.layering?.thicknessMm ?? 3,
      };
      if (guard && body) {
        const room = contacts ? this.room?.get(layer.verts) : undefined;
        if (room) obstacle.stack = room.stack;
        const solo = this.time.playing && this.synced.length === 1 && !room;
        const field = solo ? guard.field : undefined;
        if (!field || !this.frames.sample(this.time.frame, field.data)) {
          if (!prepared) body.poseBody(this.pose.values);
          prepared = true;
          // Keep the larger motion reserve on the outside of an outfit.
          // Lifting the lining by the same amount can pierce a close jacket.
          const inner =
            contacts &&
            piece.layering?.pushOut !== false &&
            this.synced
              .slice(this.synced.indexOf(piece) + 1)
              .some(
                (upper) =>
                  upper.visible &&
                  upper.fit &&
                  upper.weighted &&
                  upper.layering?.enabled !== false &&
                  upper.layering?.outward !== 0 &&
                  this.layers.get(upper.id)?.mesh.visible,
              );
          guard.advance(
            this.pose.values,
            body,
            this.pose.separate.value ? obstacle.stack : undefined,
            room?.clearance ??
              layerClearance(inner, contacts && below.length > 0),
            contacts && !!(room || this.room?.starts.has(layer.verts)),
            field ? noCorners : undefined,
          );
        }
        if (field) {
          // Until both bracketing samples are ready, the live solve
          // writes the very same grid. No full vertex upload is needed.
          if (
            this.pose.contacts.update(
              layer.verts,
              field,
              this.renderer.capabilities.maxTextureSize,
            )
          )
            continue;
          field.replay(layer.detail.drawIndices());
        }
        if (contacts && piece.layering?.outward !== 0 && below.length) {
          let barriers = this.barriers.get(piece.id);
          if (!barriers) {
            const protect = layerGuard(
              obstacle,
              below,
              this.room?.starts.get(layer.verts),
            );
            barriers = protect ? [protect] : [];
            this.barriers.set(piece.id, barriers);
          }
          for (const protect of barriers) protect(this.pose.values);
        }
        const offset = mesh.geometry.getAttribute(
          "extraOffset",
        ) as T.BufferAttribute;
        offset.array =
          room?.render(this.pose.values, guard.result) ?? guard.result;
        offset.needsUpdate = true;
      }
      if (reusePaused || !movement || (!mesh.visible && dt > 0)) {
        if (contacts && piece.layering?.pushOut !== false) below.push(obstacle);
        continue;
      }
      let barriers: ((pose: Float32Array) => void)[] | undefined;
      if (contacts && piece.layering?.outward !== 0) {
        barriers = this.barriers.get(piece.id);
        if (!barriers) {
          barriers = [];
          for (const base of below) {
            const protect = fabricBarrier(obstacle, base);
            if (protect) barriers.push(protect);
          }
          // A moving inner panel (tie or shirt) can meet an outer
          // shell, even when the shell itself has no fabric map.
          for (const next of this.synced.slice(
            this.synced.indexOf(piece) + 1,
          )) {
            const upper = this.layers.get(next.id);
            if (
              !upper?.mesh.visible ||
              !next.visible ||
              !next.fit ||
              next.layering?.enabled === false
            )
              continue;
            const protect = fabricBarrier(
              obstacle,
              {
                verts: upper.verts,
                indices: upper.detail.originalIndices(),
                table: upper.table,
                stack: upper.mesh.geometry.getAttribute("stackOffset").array,
                thickness: next.layering?.thicknessMm ?? 3,
              },
              true,
            );
            if (protect) barriers.push(protect);
          }
          this.barriers.set(piece.id, barriers);
        }
      }
      if (!preview || !mesh.visible) movement.reset();
      else {
        if (!prepared) body?.poseBody(this.pose.values);
        prepared = true;
        movement.advance(
          this.pose.values,
          dt,
          body,
          this.pose.separate.value
            ? mesh.geometry.getAttribute("stackOffset").array
            : undefined,
          (piece.gravity ?? 100) / 100,
          !!barriers?.length,
          piece.response,
        );
      }
      if (barriers?.length) {
        for (const protect of barriers) protect(this.pose.values);
        movement.settleContacts();
      }
      if (contacts && piece.layering?.pushOut !== false) below.push(obstacle);
      mesh.geometry.getAttribute("extraOffset").needsUpdate = true;
    }
    if (guardActive && this.pose.separate.value)
      this.room?.settle?.(this.pose.values, body);
  }
  seek(n: number | null, preview = true) {
    this.clearMark();
    if (n !== null) this.exitBrush?.();
    this.time.playing = false;
    this.time.frame = Math.max(
      0,
      Math.min(n ?? 0, (this.pose.clip?.frames ?? 1) - 1),
    );
    this.time.reference = n === null;
    this.onReference?.(this.time.reference);
    this.pose.sample(n === null ? null : this.time.frame);
    // A diagnostic marker must refer to the unmodified bone pose. Resume
    // the selected display on the next normal seek or playback.
    this.time.fabric = this.pose.fabric.showPose(!preview && n !== null);
    this.animateFabric(0, preview && n !== null);
    this.draw = true;
    this.onTick({ ...this.time });
  }
  toggle() {
    if (!this.pose.clip) return;
    this.clearMark();
    this.exitBrush?.();
    if (this.time.playing) {
      this.time.playing = false;
      // A paused pose can be inspected, painted or switched back to
      // full detail without advancing the clock again.
      if (this.synced.length === 1) {
        const layer = this.layers.get(this.synced[0].id);
        if (layer?.guard || this.pose.contacts.uniforms.useMotionGrid.value) {
          this.animateFabric(0);
          this.draw = true;
        }
      }
      this.onTick({ ...this.time });
      return;
    }
    if (this.time.frame >= this.pose.clip.frames - 1) this.seek(0);
    this.time.fabric = this.pose.fabric.showPose();
    this.time.playing = true;
    this.time.rate = 0;
    this.time.reference = false;
    this.onReference?.(false);
    this.last = this.statsStart = performance.now();
    this.ticks = 0;
    this.onTick({ ...this.time });
  }
  private tick = (now: number) => {
    if (this.disposed) return;
    this.request = requestAnimationFrame(this.tick);
    this.controls.update();
    if (this.fitLive?.tick(now)) this.draw = true;
    if (this.flash) {
      const layer = this.layers.get(this.flash.id);
      const left = Math.max(0, 1 - (now - this.flash.start) / 650);
      if (layer) layer.highlight.value = left;
      this.draw = true;
      if (!layer || !left) this.flash = undefined;
    }
    const clip = this.pose.clip;
    if (this.time.playing && clip) {
      const dt = Math.max(0, now - this.last);
      this.last = now;
      const end = clip.frames - 1;
      const before = this.time.frame;
      this.time.frame += dt * 0.001 * this.speed * clip.fps;
      if (this.time.frame > end) {
        if (this.loop && end > 0) this.time.frame %= end;
        else {
          this.time.frame = end;
          this.time.playing = false;
        }
      }
      this.pose.sample(this.time.frame);
      this.animateFabric((this.time.frame - before) / clip.fps);
      this.draw = true;
      this.ticks++;
      if (now - this.statsStart >= 1000) {
        this.time.rate = Math.round(
          (this.ticks * 1000) / (now - this.statsStart),
        );
        this.ticks = 0;
        this.statsStart = now;
      }
      if (!this.time.playing || now - this.stamp >= 50) {
        this.onTick({ ...this.time });
        this.stamp = now;
      }
    }
    if (this.draw) {
      this.coverHair();
      this.renderer.render(this.scene, this.camera);
      if (this.markerPoint) {
        const p = this.markerPoint.clone().project(this.camera);
        this.pin.hidden =
          Math.max(Math.abs(p.x), Math.abs(p.y), Math.abs(p.z)) > 1;
        if (!this.pin.hidden) {
          this.pin.style.left = (p.x + 1) * 50 + "%";
          this.pin.style.top = (1 - p.y) * 50 + "%";
          this.pin.classList.toggle(
            "flip",
            ((1 - p.x) * this.canvas.clientWidth) / 2 < 220,
          );
        }
      }
      this.draw = false;
    } else if (this.warmPick) {
      this.warmPick = false;
      this.atPixel();
    }
  };
  dispose() {
    this.clearMark();
    this.disposed = true;
    this.frames.reset();
    cancelAnimationFrame(this.request);
    this.observer.disconnect();
    this.controls.dispose();
    this.clearDistances();
    this.layers.forEach((l) => l.dispose());
    this.pose.dispose();
    this.ground.geometry.dispose();
    this.ground.material.dispose();
    this.grid.dispose();
    this.light.shadow.dispose();
    this.pickTarget.dispose();
    this.brushMaterial.dispose();
    this.renderer.dispose();
  }
}
