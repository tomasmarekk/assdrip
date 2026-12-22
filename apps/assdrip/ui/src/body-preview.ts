import * as T from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";

export type Field = [
  name: string,
  initial: number,
  min: number,
  max: number,
  current: number,
];

export function decodeFrame(bytes: ArrayBuffer) {
  const view = new DataView(bytes);
  const size = view.getUint32(0, true);
  const offset = size + 4;
  const { fields } = JSON.parse(
    new TextDecoder().decode(new Uint8Array(bytes, 4, size)),
  ) as { fields: Field[] };
  const version = view.getUint32(offset, true);
  const n = view.getUint32(offset + 4, true),
    count = view.getUint32(offset + 8, true);
  if (
    version !== 2 ||
    !n ||
    !count ||
    count % 3 !== 0 ||
    bytes.byteLength !== offset + 12 + 12 * n + count * 4 ||
    !fields.length ||
    fields.some(
      (f) =>
        f.length !== 5 ||
        typeof f[0] !== "string" ||
        !f.slice(1).every(Number.isFinite),
    )
  )
    throw Error("Invalid preview response.");
  const aligned = bytes.slice(offset + 12);
  const points = new Float32Array(aligned, 0, 3 * n);
  const indices = new Uint32Array(aligned, 12 * n, count);
  if (indices.some((i) => i >= n) || points.some((p) => !Number.isFinite(p)))
    throw Error("Invalid preview mesh.");
  return { fields, points, indices };
}

export function previewScene(canvas: HTMLCanvasElement) {
  const renderer = new T.WebGLRenderer({
    canvas,
    alpha: true,
    antialias: true,
  });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.5));
  const scene = new T.Scene();
  const camera = new T.PerspectiveCamera(29, 1, 0.02, 20);
  camera.position.set(0, 0.91, 4.35);
  const orbit = new OrbitControls(camera, canvas);
  orbit.target.set(0, 0.91, 0);
  orbit.zoomToCursor = true;
  orbit.minDistance = 0.6;
  orbit.maxDistance = 8;
  orbit.update();
  orbit.saveState();
  const geometry = new T.BufferGeometry();
  const mat = new T.MeshStandardMaterial({
    color: 0xbab6b0,
    roughness: 0.82,
    side: T.DoubleSide,
  });
  const body = new T.Mesh(geometry, mat);
  const sun = new T.DirectionalLight(0xfff1dc, 2.4);
  sun.position.set(-2, 3, 2);
  const rim = new T.DirectionalLight(0xd2ddff, 3.8);
  rim.position.set(1, 1, -1.7);
  const grid = new T.GridHelper(3, 30, 0x64666a, 0x55575c);
  grid.material.opacity = 0.32;
  grid.material.transparent = true;
  scene.add(
    new T.HemisphereLight(0xe4eaff, 0x98969b, 1.5),
    sun,
    rim,
    grid,
    body,
  );
  const draw = () => renderer.render(scene, camera);
  const size = new ResizeObserver(() => {
    const w = canvas.clientWidth,
      h = canvas.clientHeight;
    if (!w || !h) return;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    draw();
  });
  size.observe(canvas);
  orbit.addEventListener("change", draw);
  let original: ReturnType<typeof decodeFrame> | undefined;
  return {
    update({ points, indices }: ReturnType<typeof decodeFrame>) {
      geometry.dispose();
      geometry.deleteAttribute("normal");
      geometry.setAttribute("position", new T.BufferAttribute(points, 3));
      geometry.setIndex(new T.BufferAttribute(indices, 1));
      geometry.computeVertexNormals();
      geometry.computeBoundingSphere();
      draw();
    },
    accept(frame: ReturnType<typeof decodeFrame>) {
      original = frame;
      this.update(frame);
    },
    restore() {
      if (original) this.update(original);
    },
    estimate(targets: Record<string, number>) {
      if (!original) return;
      // Only a transient display deformation while the engine solves all
      // dependent measures. Always start from the last real engine result.
      const byName = new Map(original.fields.map((f) => [f[0], f[4]]));
      const ratio = (key: string) => {
        const old = byName.get(key);
        return old && targets[key] ? targets[key] / old - 1 : 0;
      };
      const height = (byName.get("Height") ?? 170) / 100;
      const chest = ratio("Chest"),
        waist = ratio("Waist"),
        hip = ratio("Hip"),
        shoulder = ratio("Across Shoulder"),
        leg = ratio("Inseam"),
        scale = ratio("Height");
      if (!chest && !waist && !hip && !shoulder && !leg && !scale) return;
      const points = original.points.slice();
      for (let i = 0; i < points.length; i += 3) {
        const y = points[i + 1] / height;
        const band = (centre: number, spread: number) =>
          Math.max(0, 1 - ((y - centre) / spread) ** 2) ** 2;
        const torso =
          1 - T.MathUtils.smoothstep(Math.abs(points[i]) / height, 0.1, 0.15);
        const width =
          1 +
          torso *
            (chest * band(0.74, 0.13) +
              waist * band(0.615, 0.1) +
              hip * band(0.515, 0.13));
        points[i] *= width + shoulder * band(0.815, 0.12);
        points[i + 1] *= 1 + scale + leg * band(0.43, 0.48);
        points[i + 2] *= width;
      }
      this.update({ ...original, points });
    },
    settings(showGrid: boolean, wire: boolean, light: number) {
      grid.visible = showGrid;
      mat.wireframe = wire;
      sun.intensity = light;
      draw();
    },
    frame() {
      if (!geometry.getAttribute("position")) return;
      const bounds = new T.Box3().setFromObject(body);
      const size = bounds.getSize(new T.Vector3());
      const direction = camera.position.clone().sub(orbit.target).normalize();
      const distance =
        (0.56 * Math.max(size.y, size.x / camera.aspect)) /
        Math.tan(T.MathUtils.degToRad(camera.fov / 2));
      bounds.getCenter(orbit.target);
      camera.position.copy(orbit.target).addScaledVector(direction, distance);
      orbit.update();
      draw();
    },
    reset() {
      orbit.reset();
      draw();
    },
    dispose() {
      orbit.dispose();
      size.disconnect();
      mat.dispose();
      geometry.dispose();
      grid.dispose();
      renderer.dispose();
    },
  };
}
