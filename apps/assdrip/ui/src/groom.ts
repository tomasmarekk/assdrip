import * as T from "three";
import type { Pose } from "./geometry";

// ADG1 is validated on the Rust side before crossing the IPC boundary.
// Use a single draw for all groups, independent of body picking and cloth.
export function readGroom(
  data: ArrayBuffer,
  pose: Pose,
  bones: readonly string[],
) {
  if (data.byteLength < 5) return;
  const view = new DataView(data);
  if (view.getUint32(0) !== 0x41444731) throw Error("Unknown hair preview");
  const head = bones.findIndex((name) => name.toLowerCase() === "head");
  const flags = view.getUint8(4);
  const top = !!(flags & 1);
  // Only transient maps received an extra display transform on the UE canvas.
  const gamma = new T.Vector2(flags & 2 ? 2.2 : 1, flags & 4 ? 2.2 : 1);
  if (head < 0 || data.byteLength === 5) return { top, gamma, bytes: 0 };
  const groups = [];
  let points = 0,
    curves = 0;
  for (let offset = 5; offset < data.byteLength;) {
    const tag = view.getUint8(offset),
      start = offset + 17;
    const end = start + view.getUint32(offset + 1, true);
    const melanin = view.getFloat32(offset + 5, true);
    const red = view.getFloat32(offset + 9, true);
    const gray = view.getFloat32(offset + 13, true);
    const pigment = new T.Color().setRGB(
      0.58 * Math.exp(-4.45 * melanin) * (1 + 0.4 * red),
      0.44 * Math.exp(-4.5 * melanin) * (1 - 0.32 * red),
      0.31 * Math.exp(-4.4 * melanin) * (1 - 0.48 * red),
    );
    groups.push({ start, end, tag, pigment, gray });
    offset = start;
    while (offset < end) {
      const n = view.getUint8(offset);
      points += n;
      curves++;
      offset += 1 + n * 12;
    }
  }
  const vertices = new Float32Array(2 * points * 10);
  const indices = new Uint32Array((points - curves) * 6);
  const scalp = new Uint8Array(2 * points);
  let seed = 6205,
    point = 0,
    index = 0,
    v = 0;
  const random = () =>
    (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;
  for (const { start, end, tag, pigment, gray } of groups) {
    for (let i = start; i < end;) {
      const n = view.getUint8(i++);
      const radius =
        [0.00036, 0.000106, 0.000086, 0.00018, 0.00014][tag] *
        (0.78 + 0.44 * random());
      const base = random() < gray ? new T.Color(0.29, 0.26, 0.23) : pigment;
      const brightness = 0.6 + 0.86 * random();
      for (let j = 0; j < n; j++, i += 12, point++) {
        const a = j === 0 ? i : i - 12,
          b = j === n - 1 ? i : i + 12;
        const u = j / (n - 1);
        const width = radius * (1 - 0.94 * u * u * u);
        const amount = brightness * (0.48 + 0.65 * Math.sqrt(u));
        // ADG1 group 0 is scalp hair. Brows, lashes, moustache and
        // beard keep their original visibility even under a low brim.
        if (tag === 0) scalp[2 * point] = scalp[2 * point + 1] = 1;
        for (let side = -1; side <= 1; side += 2) {
          for (let d = 0; d < 12; d += 4)
            vertices[v++] = view.getFloat32(i + d, true);
          for (let d = 0; d < 12; d += 4)
            vertices[v++] =
              view.getFloat32(b + d, true) - view.getFloat32(a + d, true);
          vertices[v++] = side * width;
          vertices[v++] = base.r * amount;
          vertices[v++] = base.g * amount;
          vertices[v++] = base.b * amount;
        }
        if (j > 0) {
          const k = 2 * point;
          indices[index++] = k - 2;
          indices[index++] = k - 1;
          indices[index++] = k;
          indices[index++] = k;
          indices[index++] = k - 1;
          indices[index++] = k + 1;
        }
      }
    }
  }
  const geometry = new T.BufferGeometry(),
    attr = new T.InterleavedBuffer(vertices, 10);
  geometry.setAttribute(
    "position",
    new T.InterleavedBufferAttribute(attr, 3, 0),
  );
  geometry.setAttribute(
    "direction",
    new T.InterleavedBufferAttribute(attr, 3, 3),
  );
  geometry.setAttribute("width", new T.InterleavedBufferAttribute(attr, 1, 6));
  geometry.setAttribute(
    "pigment",
    new T.InterleavedBufferAttribute(attr, 3, 7),
  );
  geometry.setAttribute("scalp", new T.BufferAttribute(scalp, 1));
  geometry.setIndex(new T.BufferAttribute(indices, 1));
  const brim = new T.Vector4(0, 0, 0, -1);
  const material = new T.ShaderMaterial({
    side: T.DoubleSide,
    uniforms: {
      poses: { value: pose.matrix },
      posing: pose.enabled,
      head: { value: head },
      brim: { value: brim },
    },
    vertexShader: `
      attribute vec3 direction, pigment;
      attribute float width,scalp;
      uniform vec4 brim;
      varying float coveredHair;
      uniform highp sampler2D poses;
      uniform bool posing;
      uniform int head;
      varying vec3 strand;
      void main() {
        coveredHair=scalp>0.?dot(brim,vec4(position,1.)):-1.;
        mat4 bone=mat4(1.);
        if(posing) bone=mat4(texelFetch(poses,ivec2(0,head),0), texelFetch(poses,ivec2(1,head),0),
                             texelFetch(poses,ivec2(2,head),0), texelFetch(poses,ivec2(3,head),0));
        mat4 view=modelViewMatrix*bone;
        vec4 p=view*vec4(position,1.);
        vec3 t=mat3(view)*direction;
        t/=max(length(t),1.e-7);
        vec3 right=cross(t,normalize(-p.xyz));
        p.xyz+=width*right/max(length(right),1.e-5);
        float h=dot(t,normalize(vec3(-.44,.68,1.)));
        float sheen=pow(max(0.,1.-h*h),14.);
        strand=pigment*(.72+.35*sheen)+vec3(.017,.015,.013)*sheen;
        gl_Position=projectionMatrix*p;
      }`,
    fragmentShader: `
      varying vec3 strand;
      varying float coveredHair;
      void main(){
        if(coveredHair>0.)discard;
        gl_FragColor=vec4(strand,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  });
  const mesh = new T.Mesh(geometry, material);
  mesh.name = "Character groom";
  mesh.frustumCulled = false;
  mesh.raycast = () => {};
  return {
    top,
    gamma,
    mesh,
    brim,
    bytes: vertices.byteLength + indices.byteLength + scalp.byteLength,
    dispose() {
      mesh.removeFromParent();
      geometry.dispose();
      material.dispose();
    },
  };
}
