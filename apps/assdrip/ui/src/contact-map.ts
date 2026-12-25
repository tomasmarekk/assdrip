import * as T from "three";
import type { skinGuard } from "./movement.ts";

type Field = NonNullable<NonNullable<ReturnType<typeof skinGuard>>["field"]>;

// Four adjacent RGBA texels per render vertex. Each pair selects four
// grid nodes with their exact normalized weights. The lookup is static
// across frames and levels of detail, including split UV corners.
export function contactLookup(verts: Float32Array, field: Field) {
  const { render, output, free } = field;
  const row = new Int32Array(free.length);
  for (let i = 0; i < render.length; i++) row[render[i] / 3] = i * 8;
  const n = verts.length / 12;
  const packed = new Float32Array(4096 * Math.ceil(n / 256));
  for (let i = 0; i < n; i++) {
    const id = verts[12 * i + 10];
    if (!free[id]) continue;
    const start = row[id],
      dest = 16 * i;
    for (let k = 0; k < 8; k++) {
      packed[dest + k] = output.nodes[start + k] / 3;
      packed[dest + 8 + k] = output.weights[start + k];
    }
  }
  return packed;
}
function texture(data: Float32Array) {
  const t = new T.DataTexture(
    data,
    1024,
    data.length / 4096,
    T.RGBAFormat,
    T.FloatType,
  );
  t.needsUpdate = true;
  return t;
}

export class ContactMap {
  uniforms = {
    contactLookup: { value: null as T.DataTexture | null },
    motionGrid: { value: null as T.DataTexture | null },
    useMotionGrid: { value: false },
  };
  private field?: Field;
  private pixels?: Float32Array;
  get current() {
    return this.field;
  }
  disable() {
    this.uniforms.useMotionGrid.value = false;
  }
  dispose() {
    this.disable();
    this.uniforms.contactLookup.value?.dispose();
    this.uniforms.motionGrid.value?.dispose();
    this.uniforms.motionGrid.value = this.uniforms.contactLookup.value = null;
    this.field = undefined;
    this.pixels = undefined;
  }
  update(verts: Float32Array, field: Field, maxSize: number) {
    const rows = Math.ceil(field.data.length / 3072);
    // Keep a CPU fallback for unusual texture limits and very large scans.
    if (
      !rows ||
      rows > maxSize ||
      Math.ceil(verts.length / 3072) > Math.min(4096, maxSize)
    )
      return false;
    if (this.field !== field) {
      this.dispose();
      this.field = field;
      this.pixels = new Float32Array(4096 * rows);
      this.uniforms.contactLookup.value = texture(contactLookup(verts, field));
      this.uniforms.motionGrid.value = texture(this.pixels);
    }
    const dst = this.pixels!,
      src = field.data;
    for (let i = 0, j = 0; i < src.length; i += 3, j += 4) {
      dst[j] = src[i];
      dst[j + 1] = src[i + 1];
      dst[j + 2] = src[i + 2];
    }
    this.uniforms.motionGrid.value!.needsUpdate = true;
    this.uniforms.useMotionGrid.value = true;
    return true;
  }
}

export const contactVertex = `
  uniform bool useMotionGrid;
  uniform highp sampler2D contactLookup;
  uniform highp sampler2D motionGrid;
  vec3 contactNode(int i) {
    return texelFetch(motionGrid, ivec2(i%1024,i/1024),0).xyz;
  }
  vec3 contactOffset() {
    ivec2 start=ivec2((gl_VertexID%256)*4,gl_VertexID/256);
    vec3 sum=vec3(0.);
    for(int k=0;k<2;k++){
      ivec4 ids=ivec4(texelFetch(contactLookup,start+ivec2(k,0),0));
      vec4 w=texelFetch(contactLookup,start+ivec2(k+2,0),0);
      sum+=w.x*contactNode(ids.x)+w.y*contactNode(ids.y)+w.z*contactNode(ids.z)+w.w*contactNode(ids.w);
    }
    return 1.13*sum;
  }
`;
