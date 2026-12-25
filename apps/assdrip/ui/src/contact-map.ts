import * as T from "three";
import {
  contactLookup,
  type Field,
  type PackedField,
} from "./contact-lookup.ts";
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
  private surface?: Float32Array;
  private pixels?: Float32Array;
  get current() {
    return this.surface;
  }
  disable() {
    this.uniforms.useMotionGrid.value = false;
  }
  dispose() {
    this.disable();
    this.uniforms.contactLookup.value?.dispose();
    this.uniforms.motionGrid.value?.dispose();
    this.uniforms.motionGrid.value = this.uniforms.contactLookup.value = null;
    this.surface = undefined;
    this.pixels = undefined;
  }
  update(verts: Float32Array, field: Field | PackedField, maxSize: number) {
    const rows = Math.ceil(field.data.length / 3072);
    // Keep a CPU fallback for unusual texture limits and very large scans.
    if (
      !rows ||
      rows > maxSize ||
      Math.ceil(verts.length / 3072) > Math.min(4096, maxSize)
    )
      return false;
    // All grids for a revision share the same source topology, including
    // the exact solver used when pausing. Keep the static texture resident.
    if (this.surface !== verts) {
      this.dispose();
      this.surface = verts;
      this.pixels = new Float32Array(4096 * rows);
      this.uniforms.contactLookup.value = texture(
        "lookup" in field ? field.lookup : contactLookup(verts, field),
      );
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
