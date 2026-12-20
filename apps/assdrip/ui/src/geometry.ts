import * as T from "three";
import { buffer, type Piece, type Clip } from "./api";

function floats(
  data: Float32Array,
  width: number,
  height: number,
  format: T.PixelFormat,
) {
  const texture = new T.DataTexture(data, width, height, format, T.FloatType);
  texture.needsUpdate = true;
  return texture;
}

// Each profile owns one texture. The body and every visible layer share the same pose.
export class Pose {
  matrix: T.DataTexture;
  values: Float32Array;
  keys: Float32Array | null = null;
  enabled = { value: false };
  clip: Clip | null = null;
  constructor(bones: number) {
    this.values = new Float32Array(16 * Math.max(1, bones));
    this.matrix = floats(this.values, 4, Math.max(1, bones), T.RGBAFormat);
  }
  load(clip: Clip | null, keys: Float32Array | null) {
    if (clip && keys?.length !== clip.frames * this.values.length)
      throw Error("The clip has a different skeleton.");
    this.clip = clip;
    this.keys = keys;
    this.sample(null);
  }
  sample(frame: number | null) {
    this.enabled.value = frame !== null && this.keys !== null;
    if (frame === null || !this.keys || !this.clip) return;
    const i = Math.floor(frame),
      t = frame - i,
      n = this.values.length;
    const a = i * n,
      b = Math.min(this.clip.frames - 1, i + 1) * n;
    // Interpolate LBS results directly. At discrete frame indices use the exact sample.
    if (t === 0) this.values.set(this.keys.subarray(a, a + n));
    else
      for (let j = 0; j < n; j++)
        this.values[j] = this.keys[a + j] * (1 - t) + this.keys[b + j] * t;
    this.matrix.needsUpdate = true;
  }
  dispose() {
    this.matrix.dispose();
  }
}

const skinShader = `
  attribute vec2 span;
  uniform highp sampler2D influences;
  uniform highp sampler2D poses;
  uniform bool posing;
  mat4 skinMatrix(){
    if(!posing || span.y<0.5) return mat4(1.);
    mat4 m=mat4(0.);
    int end=int(span.x+span.y);
    for(int k=int(span.x);k<end;k++){
      vec2 pair=texelFetch(influences,ivec2(k%1024,k/1024),0).rg;
      int bone=int(pair.x);
      m+=pair.y*mat4(texelFetch(poses,ivec2(0,bone),0),texelFetch(poses,ivec2(1,bone),0),
                      texelFetch(poses,ivec2(2,bone),0),texelFetch(poses,ivec2(3,bone),0));
    }
    return m;
  }
`;

function skin(
  m: T.Material,
  pose: Pose,
  weights: T.DataTexture,
  body: boolean,
) {
  m.customProgramCacheKey = () => (body ? "profile-v1" : "garment-v1");
  m.onBeforeCompile = (shader) => {
    shader.uniforms.influences = { value: weights };
    shader.uniforms.poses = { value: pose.matrix };
    shader.uniforms.posing = pose.enabled;
    shader.vertexShader =
      skinShader +
      shader.vertexShader
        .replace("void main() {", "void main() { mat4 blend = skinMatrix();")
        .replace(
          "#include <begin_vertex>",
          "vec3 transformed = (blend*vec4(position,1.)).xyz;",
        )
        .replace(
          "#include <beginnormal_vertex>",
          "vec3 objectNormal=normalize(mat3(blend)*normal);",
        );
    if (body && m instanceof T.MeshStandardMaterial) {
      // A consistent matte studio base layer in bind space for undecorated Full Body captures.
      shader.vertexShader =
        "varying vec3 rest;\n" +
        shader.vertexShader.replace(
          "mat4 blend =",
          "rest=position; mat4 blend =",
        );
      shader.fragmentShader =
        "varying vec3 rest;\n" +
        shader.fragmentShader.replace(
          "#include <color_fragment>",
          `
        #include <color_fragment>
        float torso = (rest.y - bottom)/height;
        float center = abs(rest.x)/height;
        float hem = .655 + .005 * cos(center*36.);
        float neck = .747 - .026 * smoothstep(.015,.083,center);
        float side = .087 - .014*smoothstep(.706,.76,torso);
        float top = min(min(torso-hem,neck-torso),side-center);
        float shorts = min(min(torso-.42,.558-torso),.138-center);
        float dist = max(shorts,top);
        float aa = max(fwidth(dist),.0001);
        vec3 fabric=mix(vec3(.033,.039,.049),vec3(.09,.1,.11),1.-smoothstep(.0,.002,dist));
        diffuseColor.rgb=mix(diffuseColor.rgb,fabric,smoothstep(-aa,aa,dist));
      `,
        );
      shader.uniforms.bottom = { value: m.userData.bottom };
      shader.uniforms.height = { value: m.userData.height };
      shader.fragmentShader =
        "uniform float bottom; uniform float height;\n" + shader.fragmentShader;
    }
  };
}
async function colorMap(id: string, index: number, srgb: boolean) {
  const data = await buffer(id, index);
  const [width, height] = new Uint32Array(data, 0, 2);
  const t = new T.DataTexture(new Uint8Array(data, 8), width, height);
  t.wrapS = t.wrapT = T.RepeatWrapping;
  t.generateMipmaps = true;
  t.minFilter = T.LinearMipmapLinearFilter;
  t.magFilter = T.LinearFilter;
  if (srgb) t.colorSpace = T.SRGBColorSpace;
  t.anisotropy = 4;
  t.needsUpdate = true;
  return t;
}
export async function makeMesh(piece: Piece | null, pose: Pose) {
  const id = piece?.id ?? "body";
  const data = await buffer(id);
  const [version, n, count, total, slots] = new Uint32Array(data, 0, 5);
  if (
    version !== 1 ||
    !n ||
    !count ||
    data.byteLength !== 4 * (5 + slots + n * 11 + count + total * 2)
  )
    throw Error("Invalid geometry transfer.");
  const groups = new Uint32Array(data, 20, slots);
  const verts = new Float32Array(data, 4 * (5 + slots), n * 11);
  const indices = new Uint32Array(
    data,
    verts.byteOffset + verts.byteLength,
    count,
  );
  const skinData = new Float32Array(
    data,
    indices.byteOffset + indices.byteLength,
  );
  const rows = Math.max(1, Math.ceil(total / 1024));
  const table = new Float32Array(2048 * rows);
  table.set(skinData);
  const weights = floats(table, 1024, rows, T.RGFormat);
  const geometry = new T.BufferGeometry();
  const attr = new T.InterleavedBuffer(verts, 11);
  geometry.setAttribute(
    "position",
    new T.InterleavedBufferAttribute(attr, 3, 0),
  );
  geometry.setAttribute("normal", new T.InterleavedBufferAttribute(attr, 3, 3));
  geometry.setAttribute("uv", new T.InterleavedBufferAttribute(attr, 2, 6));
  geometry.setAttribute("span", new T.InterleavedBufferAttribute(attr, 2, 8));
  geometry.setAttribute("point", new T.InterleavedBufferAttribute(attr, 1, 10));
  geometry.setIndex(new T.BufferAttribute(indices, 1));
  geometry.computeBoundingBox();
  const bounds = geometry.boundingBox!;
  const textures = new Map<string, T.DataTexture>();
  const load = async (i: number, srgb = false) => {
    const key = i + ":" + srgb;
    if (!textures.has(key)) textures.set(key, await colorMap(id, i, srgb));
    return textures.get(key)!;
  };
  const materials: T.MeshStandardMaterial[] = [];
  let start = 0;
  for (let i = 0; i < groups.length; i++) {
    const source = piece?.materials[i];
    const m = new T.MeshStandardMaterial({
      color: source ? new T.Color(...source.color) : new T.Color("#c8997f"),
      metalness: source?.metallic ?? 0,
      roughness: source?.roughness ?? 0.6,
      side: T.DoubleSide,
    });
    if (source?.base != null) m.map = await load(source.base, true);
    if (source?.normal != null) m.normalMap = await load(source.normal);
    if (source?.orm != null)
      m.roughnessMap = m.metalnessMap = m.aoMap = await load(source.orm);
    if (!piece) {
      m.userData.height = bounds.max.y - bounds.min.y;
      m.userData.bottom = bounds.min.y;
    }
    skin(m, pose, weights, !piece);
    materials.push(m);
    geometry.addGroup(start, groups[i], i);
    start += groups[i];
  }
  const mesh = new T.Mesh(geometry, materials);
  mesh.name = id;
  mesh.castShadow = true;
  mesh.receiveShadow = true;
  mesh.frustumCulled = false;
  const depth = new T.MeshDepthMaterial({
    depthPacking: T.RGBADepthPacking,
    side: T.DoubleSide,
  });
  skin(depth, pose, weights, false);
  mesh.customDepthMaterial = depth;
  return {
    mesh,
    dispose() {
      mesh.removeFromParent();
      geometry.dispose();
      weights.dispose();
      depth.dispose();
      for (const t of textures.values()) t.dispose();
      for (const m of materials) m.dispose();
    },
  };
}
export type Layer = Awaited<ReturnType<typeof makeMesh>>;
