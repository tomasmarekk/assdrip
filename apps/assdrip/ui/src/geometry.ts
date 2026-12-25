import * as T from "three";
import { grainSource, grainFragment, jointFolds } from "./fabric-grain";
import { ContactMap, contactVertex } from "./contact-map";
import { readGroom } from "./groom";
import { detailView } from "./detail";
import { invoke } from "@tauri-apps/api/core";
import { LiveFit, contactShader } from "./live-fit";
import { FabricPreview, samplePose } from "./playback";
import { bodyContacts, fabricMap, skinGuard } from "./movement";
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
  covered = { value: false };
  separate = { value: true };
  fabric = new FabricPreview();
  guard = { value: false };
  recoverGrain = { value: true };
  contacts = new ContactMap();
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
    samplePose(this.values, this.keys, frame);
    this.matrix.needsUpdate = true;
  }
  dispose() {
    this.contacts.dispose();
    this.matrix.dispose();
  }
}

const skinShader = `
  attribute vec2 span;
  attribute vec3 stackOffset;
  uniform bool separateLayers;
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

// Match the two UV tiles at the neck. Epic supplies a neutral body map and
// a character-specific face map, with a different white point for each head.
function tint(
  verts: Float32Array,
  maps: T.DataTexture[],
  gamma: T.Vector2,
  height: number,
  bottom: number,
) {
  const sums = [new T.Vector3(), new T.Vector3()],
    n = [0, 0];
  const color = new T.Color();
  for (let offset = 0; offset < verts.length; offset += 12) {
    const y = (verts[offset + 1] - bottom) / height;
    if (y < 0.779 || y > 0.84) continue;
    const u = verts[offset + 6],
      v = verts[offset + 7],
      tile = Math.floor(u);
    if ((tile !== 0 && tile !== 1) || v < 0 || v >= 1) continue;
    const { width, height: h, data } = maps[tile].image;
    const i = 4 * (Math.floor((u - tile) * width) + Math.floor(v * h) * width);
    color.setRGB(
      data![i] / 255,
      data![i + 1] / 255,
      data![i + 2] / 255,
      T.SRGBColorSpace,
    );
    const exponent = gamma.getComponent(tile);
    sums[tile].x += color.r ** exponent;
    sums[tile].y += color.g ** exponent;
    sums[tile].z += color.b ** exponent;
    n[tile]++;
  }
  if (Math.min(...n) < 20 || sums[1].lengthSq() === 0)
    return new T.Vector3(1, 1, 1);
  return sums[0]
    .divideScalar(n[0])
    .divide(sums[1].divideScalar(n[1]).clampScalar(0.001, 1))
    .clampScalar(0.06, 6);
}
function faceMaterials(m: T.MeshStandardMaterial, i: number) {
  // Full Body LOD0 also includes tear film and lash cards. These need their
  // original opacity maps. Omit those overlays from the fitting preview.
  if ([2, 5, 6, 8].includes(i)) m.visible = false;
  if (i === 1) m.color.set("#eee5d9");
  if (i === 7) m.color.set("#975950");
  if (i === 3 || i === 4) {
    m.roughness = 0.26;
    const original = m.onBeforeCompile;
    m.customProgramCacheKey = () => "eyes-v1";
    m.onBeforeCompile = (shader, renderer) => {
      original.call(m, shader, renderer);
      shader.vertexShader =
        "varying vec2 eyeUV;\n" +
        shader.vertexShader.replace("mat4 blend =", "eyeUV=uv; mat4 blend =");
      shader.fragmentShader =
        "varying vec2 eyeUV;\n" +
        shader.fragmentShader.replace(
          "#include <color_fragment>",
          `
        #include <color_fragment>
        float d=distance(eyeUV,vec2(.5));
        vec3 iris=mix(vec3(.11,.062,.025),vec3(.018,.014,.009),smoothstep(.08,.122,d));
        diffuseColor.rgb=mix(vec3(.006,.004,.003),mix(iris,vec3(.54,.51,.49),smoothstep(.12,.13,d)),smoothstep(.039,.046,d));
      `,
        );
    };
  }
}
function skin(
  m: T.Material,
  pose: Pose,
  weights: T.DataTexture,
  body: boolean,
  secondary: { value: boolean } | undefined,
  highlight?: { value: number },
  live?: LiveFit,
) {
  m.customProgramCacheKey = () =>
    (m.userData.grain ? "grain-" : "") +
    (live ? "contact-" : "") +
    (secondary === pose.guard ? "guard-" : "") +
    (body
      ? m.userData.tiles
        ? "profile-skin-v1"
        : "profile-v1"
      : highlight
        ? secondary
          ? "fabric-highlight-v1"
          : "garment-highlight-v1"
        : secondary
          ? "fabric-v1"
          : "garment-v1");
  m.onBeforeCompile = (shader) => {
    if (live) Object.assign(shader.uniforms, live.uniforms);
    shader.uniforms.influences = { value: weights };
    shader.uniforms.poses = { value: pose.matrix };
    shader.uniforms.posing = pose.enabled;
    shader.uniforms.separateLayers = pose.separate;
    if (secondary) shader.uniforms.showFabric = secondary;
    const contacts = secondary === pose.guard;
    if (contacts) Object.assign(shader.uniforms, pose.contacts.uniforms);
    shader.vertexShader =
      (secondary
        ? "attribute vec3 extraOffset;\nuniform bool showFabric;\n"
        : "") +
      (contacts ? contactVertex : "") +
      (live ? contactShader : "") +
      skinShader +
      shader.vertexShader
        .replace("void main() {", "void main() { mat4 blend = skinMatrix();")
        .replace(
          "#include <begin_vertex>",
          "vec3 transformed = (blend*vec4(position" +
            (live ? "+(fitPrevious>0.?fitDelta*fitPrevious:vec3(0.))" : "") +
            "+(separateLayers?stackOffset:vec3(0.)),1.)).xyz;" +
            (contacts
              ? "if (posing && showFabric) transformed += useMotionGrid ? contactOffset() : extraOffset;"
              : secondary
                ? "if (posing && showFabric) transformed += extraOffset;"
                : "") +
            (live
              ? "if (contactActive && !posing) transformed=followBody(transformed);"
              : ""),
        )
        .replace(
          "#include <beginnormal_vertex>",
          "vec3 objectNormal=normalize(mat3(blend)*normal);",
        );
    if (highlight) {
      shader.uniforms.highlight = highlight;
      const grain = m.userData.grain as ReturnType<typeof grainSource>;
      if (grain) {
        const { u, v, r, density, mean, red, blue } = grain;
        shader.uniforms.recoverGrain = pose.recoverGrain;
        shader.uniforms.foldMap = { value: m.userData.foldMap };
        shader.uniforms.foldGrid = { value: m.userData.foldGrid };
        shader.uniforms.weave = {
          value: new T.Vector4(u, v, 2 * r, density / (4 * r)),
        };
        shader.uniforms.weaveColor = {
          value: new T.Color(
            (red * mean) / 255,
            ((4 - red - blue) * mean) / 510,
            (blue * mean) / 255,
          ).convertSRGBToLinear(),
        };
        shader.vertexShader =
          "attribute float frozen;uniform highp sampler3D foldMap;uniform vec4 foldGrid; varying vec4 clothRest; varying vec3 clothAxes;\n" +
          shader.vertexShader.replace(
            "mat4 blend = skinMatrix();",
            "mat4 blend = skinMatrix();clothRest=vec4(position,posing && frozen<.5 && span.y>=.5?textureLod(foldMap,(position-foldGrid.xyz)*foldGrid.w,0.).r:0.);clothAxes=normal;",
          );
        shader.fragmentShader = shader.fragmentShader
          .replace("void main() {", grainFragment + "\nvoid main() {")
          .replace(
            "#include <metalnessmap_fragment>",
            "#include <metalnessmap_fragment>\nif(posing && recoverGrain)diffuseColor.rgb=diffuse*foldColor(sampledDiffuseColor.rgb,metalnessFactor,roughnessFactor);",
          );
      }
      // Three flips two-sided fragment normals using the winding. A
      // skinned fold can reverse just the triangle, or expose the back
      // of a panel. Apply the shadow bias on the visible side too.
      shader.vertexShader = shader.vertexShader.replace(
        "#include <shadowmap_vertex>",
        `if (posing && dot(transformedNormal,vViewPosition)<0.) transformedNormal = -transformedNormal;
         #include <shadowmap_vertex>`,
      );
      shader.fragmentShader =
        "uniform float highlight;\nuniform bool posing;\n" +
        shader.fragmentShader
          .replace(
            "#include <normal_fragment_maps>",
            `#include <normal_fragment_maps>
           if (posing && dot(nonPerturbedNormal,vViewPosition)<0.) normal = -normal;`,
          )
          .replace(
            "#include <opaque_fragment>",
            `float edge = 1.0 - clamp(abs(dot(normal,normalize(vViewPosition))),0.0,1.0);
         outgoingLight += vec3(.12,.48,1.) * highlight * (.075+edge*edge);
         #include <opaque_fragment>`,
          );
    }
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
        float neck = .703 + .037 * smoothstep(.0,.038,center) - .019 * smoothstep(.045,.083,center);
        float side = .087 - .014*smoothstep(.706,.76,torso);
        float top = min(min(torso-hem,neck-torso),side-center);
        float shorts = min(min(torso-.42,.558-torso),.138-center);
        // Keep a compact base layer under tops and a continuous neckline in the fitting pose.
        float straps = min(min(torso-.751,.861-torso),.011-abs(center-.056));
        float tank = min(min(torso-.636,.772+.015*smoothstep(.02,.055,center)-torso),.08-center);
        float dist = max(shorts,showTop ? (covered?top:max(tank,straps)) : -1.);
        float aa = max(fwidth(dist),.0001);
        vec3 fabric=mix(vec3(.033,.039,.049),vec3(.09,.1,.11),1.-smoothstep(.0,.002,dist));
        diffuseColor.rgb=mix(diffuseColor.rgb,fabric,smoothstep(-aa,aa,dist));
      `,
        );
      if (m.userData.tiles) {
        const [face, body, mask] = m.userData.tiles;
        shader.uniforms.faceMap = { value: face };
        shader.uniforms.bodyMap = { value: body };
        shader.uniforms.underlay = { value: mask };
        shader.uniforms.bodyTint = { value: m.userData.tint };
        shader.uniforms.canvasGamma = { value: m.userData.gamma };
        shader.vertexShader =
          "varying vec2 tileUV;\n" +
          shader.vertexShader.replace(
            "rest=position;",
            "rest=position;tileUV=uv;",
          );
        shader.fragmentShader =
          `
          varying vec2 tileUV;
          uniform vec2 canvasGamma;
          uniform sampler2D faceMap;
          uniform sampler2D bodyMap;
          uniform sampler2D underlay;
          uniform vec3 bodyTint;
        ` +
          shader.fragmentShader.replace(
            "#include <color_fragment>",
            `
          #include <color_fragment>
          vec3 tile=pow(texture2D(bodyMap,tileUV).rgb,vec3(canvasGamma.y))*bodyTint;
          vec3 head=pow(texture2D(faceMap,tileUV).rgb,vec3(canvasGamma.x));
          diffuseColor.rgb=mix(head,tile,step(1.,tileUV.x));
          vec3 mask=texture2D(underlay,tileUV).rgb*step(1.,tileUV.x);
          float cloth=max(covered||!showTop?0.:mask.r,mask.g);
          diffuseColor.rgb=mix(diffuseColor.rgb,vec3(.033,.039,.049),cloth);
        `,
          );
      }
      shader.uniforms.showTop = { value: m.userData.showTop ?? true };
      shader.uniforms.covered = pose.covered;
      shader.uniforms.bottom = { value: m.userData.bottom };
      shader.uniforms.height = { value: m.userData.height };
      shader.fragmentShader =
        "uniform bool showTop; uniform bool covered; uniform float bottom; uniform float height;\n" +
        shader.fragmentShader;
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
export async function detailPlan(piece: Piece, value: number) {
  if (value === 100) return;
  return new Uint32Array(
    await invoke<ArrayBuffer>("detail_preview", {
      id: piece.id,
      revision: piece.revision,
      value,
    }),
  );
}
export async function makeMesh(
  piece: Piece | null,
  pose: Pose,
  textured = false,
  previous?: ReadonlyMap<string, T.DataTexture>,
  boneNames?: readonly string[],
  onSkin?: (surface: {
    verts: Float32Array;
    table: Float32Array;
    indices: Uint32Array;
  }) => void,
) {
  const id = piece?.id ?? "body";
  const data = await buffer(id);
  const [version, n, count, total, slots] = new Uint32Array(data, 0, 5);
  if (
    (version !== 2 && version !== 3) ||
    !n ||
    !count ||
    data.byteLength !==
      4 * (5 + slots + n * (version === 3 ? 13 : 12) + count + total * 2)
  )
    throw Error("Invalid geometry transfer.");
  const groups = new Uint32Array(data, 20, slots);
  const verts = new Float32Array(data, 4 * (5 + slots), n * 12);
  const indices = new Uint32Array(
    data,
    verts.byteOffset + verts.byteLength,
    count,
  );
  const skinData = new Float32Array(
    data,
    indices.byteOffset + indices.byteLength,
    total * 2,
  );
  const rows = Math.max(1, Math.ceil(total / 1024));
  const table = new Float32Array(2048 * rows);
  table.set(skinData);
  const weights = floats(table, 1024, rows, T.RGFormat);
  const geometry = new T.BufferGeometry();
  const movement = piece?.movement
    ? fabricMap(verts, new Uint8Array(await buffer("movement:" + id)))
    : null;
  const support = piece?.fit && piece.weighted ? pose.guard : undefined;
  const secondary = movement ? pose.fabric : support;
  // Overlap motion preparation with detail plans and material downloads.
  if (support && !movement) onSkin?.({ verts, table, indices });
  if (secondary)
    geometry.setAttribute(
      "extraOffset",
      new T.BufferAttribute(
        movement?.result ?? new Float32Array(3 * n),
        3,
      ).setUsage(T.DynamicDrawUsage),
    );
  geometry.setAttribute(
    "stackOffset",
    new T.BufferAttribute(new Float32Array(3 * n), 3),
  );
  const attr = new T.InterleavedBuffer(verts, 12);
  geometry.setAttribute(
    "position",
    new T.InterleavedBufferAttribute(attr, 3, 0),
  );
  geometry.setAttribute("normal", new T.InterleavedBufferAttribute(attr, 3, 3));
  geometry.setAttribute("uv", new T.InterleavedBufferAttribute(attr, 2, 6));
  geometry.setAttribute("span", new T.InterleavedBufferAttribute(attr, 2, 8));
  geometry.setAttribute("point", new T.InterleavedBufferAttribute(attr, 1, 10));
  if (version === 3) {
    const groups = new Uint32Array(
      data,
      skinData.byteOffset + skinData.byteLength,
      n,
    );
    geometry.setAttribute("sculptPoint", new T.BufferAttribute(groups, 1));
  }
  geometry.setAttribute(
    "frozen",
    new T.InterleavedBufferAttribute(attr, 1, 11),
  );
  geometry.setIndex(new T.BufferAttribute(indices, 1));
  const detail = detailView(geometry, indices, groups);
  const plan =
    piece && piece.detail && piece.detail < 100
      ? await detailPlan(piece, piece.detail)
      : undefined;
  geometry.computeBoundingBox();
  const bounds = geometry.boundingBox!;
  const textures = new Map<string, T.DataTexture>();
  const load = async (i: number, srgb = false) => {
    const key = i + ":" + srgb;
    if (!textures.has(key))
      textures.set(key, previous?.get(key) ?? (await colorMap(id, i, srgb)));
    return textures.get(key)!;
  };
  const groom =
    !piece && textured
      ? await buffer("groom")
          .then((data) => readGroom(data, pose, boneNames ?? []))
          .catch((error) => {
            console.warn("Hair preview unavailable", error);
            return undefined;
          })
      : undefined;
  const materials: T.MeshStandardMaterial[] = [];
  const highlight = { value: 0 };
  const live = piece ? new LiveFit() : undefined;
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
    if (piece?.weighted && m.map instanceof T.DataTexture) {
      const { width, height, data } = m.map.image;
      const group = indices.subarray(start, start + groups[i]);
      const grain = grainSource(verts, group, {
        width,
        height,
        data: data as Uint8Array,
      });
      const folds = grain && jointFolds(verts, group, table);
      if (folds) {
        const { mask, size, origin, scale } = folds;
        const map = new T.Data3DTexture(mask, size, size, size);
        map.format = T.RedFormat;
        map.magFilter = map.minFilter = T.LinearFilter;
        map.needsUpdate = true;
        m.userData.foldMap = map;
        m.userData.foldGrid = new T.Vector4(
          origin[0],
          origin[1],
          origin[2],
          scale,
        );
        m.userData.grain = grain;
      }
    }
    if (source?.normal != null) m.normalMap = await load(source.normal);
    if (source?.orm != null)
      m.roughnessMap = m.metalnessMap = m.aoMap = await load(source.orm);
    if (!piece) {
      m.userData.height = bounds.max.y - bounds.min.y;
      m.userData.bottom = bounds.min.y;
    }
    if (!piece && i === 0 && textured) {
      try {
        const tiles = await Promise.all([
          load(0, true),
          load(1, true),
          load(2),
        ]);
        m.userData.gamma = groom?.gamma ?? new T.Vector2(1, 1);
        m.userData.tint = tint(
          verts,
          tiles,
          m.userData.gamma,
          m.userData.height,
          m.userData.bottom,
        );
        m.userData.tiles = tiles;
        m.userData.showTop = groom?.top;
      } catch (error) {
        console.warn("Using neutral preview", error);
      }
    }
    skin(
      m,
      pose,
      weights,
      !piece && i === 0,
      secondary,
      piece ? highlight : undefined,
      live,
    );
    if (!piece && slots === 9) faceMaterials(m, i);
    materials.push(m);
    geometry.addGroup(start, groups[i], i);
    start += groups[i];
  }
  if (plan) detail.select(plan);
  const mesh = new T.Mesh(geometry, materials);
  mesh.name = id;
  if (groom?.mesh) mesh.add(groom.mesh);
  mesh.castShadow = true;
  mesh.receiveShadow = true;
  mesh.frustumCulled = false;
  const depth = new T.MeshDepthMaterial({
    depthPacking: T.RGBADepthPacking,
    side: T.DoubleSide,
  });
  skin(depth, pose, weights, false, secondary, undefined, live);
  mesh.customDepthMaterial = depth;
  const pick = new T.MeshBasicMaterial({
    side: T.DoubleSide,
    toneMapped: false,
  });
  skin(pick, pose, weights, false, secondary, undefined, live);
  const contacts = piece ? undefined : bodyContacts(verts, table);
  let bytes =
    (groom?.bytes ?? 0) +
    (contacts?.bytes ?? 0) +
    materials.reduce(
      (sum, m) => sum + (m.userData.foldMap?.image.data.byteLength ?? 0),
      0,
    ) +
    data.byteLength +
    (plan ? plan.byteLength + indices.byteLength : 0) +
    12 * n +
    table.byteLength +
    (movement?.bytes ?? (support ? 12 * n : 0));
  for (const t of textures.values())
    bytes += Math.ceil(((t.image.data?.byteLength ?? 0) * 4) / 3);
  return {
    mesh,
    hair: groom?.mesh,
    brim: groom?.brim,
    detail,
    sourceMaterials: materials,
    pick,
    live,
    highlight,
    table,
    verts,
    boneNames,
    movement,
    guard: null as ReturnType<typeof skinGuard> | null,
    prepareGuard() {
      if (this.movement || !support) return;
      if (this.guard !== null) return this.guard;
      const buffer = geometry.getAttribute("extraOffset").array as Float32Array;
      this.guard = skinGuard(
        verts,
        table,
        detail.originalIndices(),
        buffer,
        boneNames,
      );
      if (this.guard) this.bytes += this.guard.bytes - buffer.byteLength;
      return this.guard;
    },
    prepareFabric() {
      const map = this.movement;
      if (!map || map.current) return map?.current;
      const before = map.bytes;
      const solver = map.prepare(table, detail.originalIndices(), boneNames);
      this.bytes += map.bytes - before;
      return solver;
    },
    // Fabric paint is independent of positions and skin weights. Keep the
    // renderer buffers and hit grid alive. Rebind the shader variant only
    // when the first point is loosened or the last one is pinned.
    repaint(mask?: Uint8Array) {
      const current = this.movement;
      const next = mask ? fabricMap(verts, mask) : null;
      const offset = geometry.getAttribute("extraOffset") as
        T.BufferAttribute | undefined;
      if (next) {
        if (offset) {
          offset.array = next.result;
          offset.needsUpdate = true;
        } else {
          geometry.setAttribute(
            "extraOffset",
            new T.BufferAttribute(next.result, 3).setUsage(T.DynamicDrawUsage),
          );
        }
      } else if (offset) {
        offset.array.fill(0);
        offset.needsUpdate = true;
      }
      if (!!next !== !!current) {
        for (const m of [...materials, depth, pick]) {
          skin(
            m,
            pose,
            weights,
            false,
            next ? pose.fabric : support,
            m === depth || m === pick ? undefined : highlight,
            live,
          );
          m.needsUpdate = true;
        }
      }
      if (this.guard)
        this.bytes -= this.guard.bytes - this.guard.result.byteLength;
      this.guard = null;
      this.movement = next;
      this.bytes +=
        (next?.bytes ?? offset?.array.byteLength ?? 0) -
        (current?.bytes ?? offset?.array.byteLength ?? 0);
    },
    contacts,
    bytes,
    textures,
    dispose(keep?: ReadonlyMap<string, T.DataTexture>) {
      groom?.dispose?.();
      mesh.removeFromParent();
      geometry.dispose();
      weights.dispose();
      depth.dispose();
      pick.dispose();
      for (const [key, t] of textures) if (keep?.get(key) !== t) t.dispose();
      for (const m of materials) {
        m.userData.foldMap?.dispose();
        m.dispose();
      }
    },
  };
}
export type Layer = Awaited<ReturnType<typeof makeMesh>>;
