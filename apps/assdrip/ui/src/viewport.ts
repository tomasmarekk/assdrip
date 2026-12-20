import * as T from "three";
import { paintSurface, type Options } from "./brush";
import { handles } from "./handles";
import type { Mode } from "./placement";
import type { Action, Piece, Placement, Report } from "./api";
import { locate, marker, type Issue } from "./findings";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { buffer, type Session } from "./api";
import { type Layer, makeMesh, Pose } from "./geometry";
import { trimPreviews } from "./playback";

export type Time = {
  frame: number;
  playing: boolean;
  reference: boolean;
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
    Layer & { revision: number; lastShown: number }
  >();
  private pose = new Pose(0);
  private profile = "";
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
  private generation = 0;
  private removeMark?: () => void;
  reviewFrame?: number;
  time: Time = { frame: 0, playing: false, reference: true, rate: 0 };
  speed = 1;
  loop = true;
  onTick: (t: Time) => void = () => {};
  constructor(private canvas: HTMLCanvasElement) {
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
  async sync(state: Session) {
    this.clearMark();
    const gen = ++this.generation;
    const identity = state.profile
      ? state.profile.hash + (state.previewKey ?? "")
      : "";
    const changed = this.profile !== identity;
    const initial = !this.layers.size;
    if (changed) {
      this.layers.forEach((l) => l.dispose());
      this.layers.clear();
      this.pose.dispose();
      this.pose = new Pose(state.profile?.bones ?? 0);
      this.profile = identity;
      this.motion = "";
      this.seek(null);
    }
    const items = new Map(state.pieces.map((p) => [p.id, p]));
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
      if (before && before.revision === revision) {
        before.mesh.visible = p?.visible ?? this.visibility;
        if (before.mesh.visible) before.lastShown = gen;
        continue;
      }
      if (p && !p.visible) {
        if (before) before.mesh.visible = false;
        continue;
      }
      const next = await makeMesh(p, this.pose, state.profile?.skin);
      if (gen !== this.generation || this.disposed) {
        next.dispose();
        return;
      }
      before?.dispose();
      next.mesh.visible = p?.visible ?? this.visibility;
      next.mesh.material.forEach((m) => (m.wireframe = this.wire));
      this.layers.set(id, { ...next, revision, lastShown: gen });
      this.scene.add(next.mesh);
    }
    const body = this.layers.get("body")?.mesh.geometry.boundingBox;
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
    if (changed || initial) this.frame();
    this.draw = true;
  }
  frame(id?: string, angle = 0.12) {
    const layer =
      this.layers.get(id ?? "body") ?? this.layers.values().next().value;
    if (!layer) return;
    const bounds = layer.mesh.geometry.boundingBox!;
    const size = bounds.getSize(new T.Vector3()),
      center = bounds.getCenter(new T.Vector3());
    if (!id) {
      this.floor = bounds.min.y;
      this.ground.position.y = this.floor - 0.001;
      this.grid.position.y = this.floor;
    }
    const dist =
      Math.max(size.y, Math.max(size.x, size.z) / this.camera.aspect, 0.01) *
      2.46;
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
  settings(body: boolean, grid: boolean, wire: boolean, light: number) {
    this.visibility = body;
    this.wire = wire;
    const person = this.layers.get("body");
    if (person) person.mesh.visible = body;
    this.grid.visible = grid;
    this.light.intensity = light;
    this.layers.forEach((l) =>
      l.mesh.material.forEach((m) => (m.wireframe = wire)),
    );
    this.draw = true;
  }
  pickGarment(select: (id: string) => void) {
    let start: PointerEvent | undefined;
    const down = (e: PointerEvent) => {
      start =
        this.time.reference && e.button === 0 && !e.altKey ? e : undefined;
    };
    const up = (e: PointerEvent) => {
      if (
        !start ||
        start.pointerId !== e.pointerId ||
        !this.time.reference ||
        Math.hypot(start.clientX - e.clientX, start.clientY - e.clientY) > 4
      )
        return;
      start = undefined;
      const b = this.canvas.getBoundingClientRect();
      const ray = new T.Raycaster();
      ray.setFromCamera(
        new T.Vector2(
          ((e.clientX - b.left) / b.width) * 2 - 1,
          1 - ((e.clientY - b.top) / b.height) * 2,
        ),
        this.camera,
      );
      const surfaces = [...this.layers.values()]
        .map((l) => l.mesh)
        .filter((m) => m.visible);
      const first = ray.intersectObjects(surfaces, false)[0]?.object;
      if (first && first.name !== "body") select(first.name);
    };
    this.canvas.addEventListener("pointerdown", down);
    this.canvas.addEventListener("pointerup", up);
    return () => {
      this.canvas.removeEventListener("pointerdown", down);
      this.canvas.removeEventListener("pointerup", up);
    };
  }
  onReference?: (reference: boolean) => void;
  manipulate(
    item: Piece,
    mode: Mode,
    preview: (p: Placement) => void,
    commit: (p: Placement) => void,
  ) {
    const l = this.layers.get(item.id);
    if (
      !this.time.reference ||
      !l?.mesh.visible ||
      l.revision !== item.revision
    )
      return;
    return handles(
      this.canvas,
      this.scene,
      this.camera,
      l.mesh,
      item.placement,
      mode,
      preview,
      commit,
      () => (this.draw = true),
    );
  }
  private exitBrush?: () => void;
  clearMark() {
    if (!this.removeMark) return;
    this.removeMark();
    this.removeMark = undefined;
    this.reviewFrame = undefined;
    this.draw = true;
  }
  locateIssue(
    item: Piece,
    report: Report,
    index: number,
    issue: Issue,
    reference: boolean,
  ) {
    const layer = this.layers.get(item.id);
    if (
      !layer?.mesh.visible ||
      layer.revision !== item.revision ||
      !this.pose.clip ||
      report.frames.length !== this.pose.clip.frames ||
      !report.frames[index]
    )
      return;
    this.seek(reference ? null : index);
    const info = locate(
      layer,
      report.frames[index],
      issue,
      reference ? null : this.pose.values,
    );
    if (!info) return;
    this.removeMark = marker(this.scene, info);
    if (reference) this.reviewFrame = index;
    const { center } = info;
    const look = new T.Vector3(center.x, 0, center.z);
    if (look.length() < 0.045) look.set(0, 0, 1);
    look.normalize().y = 0.12;
    this.controls.target.copy(center);
    this.camera.position.copy(center).addScaledVector(look, 1.08);
    this.controls.update();
    this.draw = true;
  }
  brush(
    item: Piece,
    opts: Options,
    run: (a: Action) => void,
    close: () => void,
    inspect: (rows: [number, number][]) => void,
  ) {
    if (!this.time.reference) this.seek(null);
    const cleanup = paintSurface(
      this.canvas,
      this.camera,
      this.layers,
      item,
      opts,
      run,
      close,
      () => (this.draw = true),
      inspect,
    );
    this.exitBrush = close;
    return () => {
      this.exitBrush = undefined;
      cleanup();
    };
  }
  private animateFabric(dt: number) {
    for (const { mesh, movement } of this.layers.values()) {
      if (!movement || (!mesh.visible && dt > 0)) continue;
      if (dt <= 0) movement.reset();
      else movement.advance(this.pose.values, dt);
      mesh.geometry.getAttribute("extraOffset").needsUpdate = true;
    }
  }
  seek(n: number | null) {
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
    this.animateFabric(0);
    this.draw = true;
    this.onTick({ ...this.time });
  }
  toggle() {
    if (!this.pose.clip) return;
    this.clearMark();
    this.exitBrush?.();
    if (this.time.playing) {
      this.time.playing = false;
      this.onTick({ ...this.time });
      return;
    }
    if (this.time.frame >= this.pose.clip.frames - 1) this.time.frame = 0;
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
    const clip = this.pose.clip;
    if (this.time.playing && clip) {
      const dt = Math.max(0, now - this.last);
      this.last = now;
      const end = clip.frames - 1;
      const before = this.time.frame;
      this.time.frame += dt * 0.001 * this.speed * clip.fps;
      if (this.time.frame > end) {
        if (this.loop && end > 0) this.time.frame %= end;
        else this.seek(end);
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
      if (now - this.stamp >= 50) {
        this.onTick({ ...this.time });
        this.stamp = now;
      }
    }
    if (this.draw) {
      this.renderer.render(this.scene, this.camera);
      this.draw = false;
    }
  };
  dispose() {
    this.clearMark();
    this.disposed = true;
    cancelAnimationFrame(this.request);
    this.observer.disconnect();
    this.controls.dispose();
    this.layers.forEach((l) => l.dispose());
    this.pose.dispose();
    this.ground.geometry.dispose();
    this.ground.material.dispose();
    this.grid.dispose();
    this.light.shadow.dispose();
    this.renderer.dispose();
  }
}
