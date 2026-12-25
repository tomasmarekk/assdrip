import * as T from "three";

// The texture is a transient view of a single bind pose. It is never stored
// in the project or read back into a fit, brush stroke, or exported mesh.
export function decodeDistances(buffer: ArrayBuffer) {
  if (buffer.byteLength < 28) throw Error("Incomplete body distance preview.");
  const [x, y, z, step] = new Float32Array(buffer, 0, 4);
  const size = new Uint32Array(buffer, 16, 3);
  const [w, h, d] = size;
  if (
    !size.every((n) => n > 0 && n <= 256) ||
    ![x, y, z, step].every(Number.isFinite) ||
    step <= 0 ||
    buffer.byteLength !== 28 + w * h * d
  )
    throw Error("Invalid body distance preview.");
  const map = new T.Data3DTexture(new Uint8Array(buffer, 28), w, h, d);
  map.format = T.RedFormat;
  map.minFilter = map.magFilter = T.LinearFilter;
  map.unpackAlignment = 1;
  map.needsUpdate = true;
  return { map, grid: new T.Vector4(x, y, z, step) };
}

export type Field = ReturnType<typeof decodeDistances>;

export class LiveFit {
  readonly uniforms = {
    contactMap: { value: null as T.Data3DTexture | null },
    contactGrid: { value: new T.Vector4() },
    contactBind: { value: new T.Matrix4() },
    contactActive: { value: false },
    fitPrevious: { value: 0 },
    fitClearance: { value: 0 },
  };
  private settle?: number;
  private lift?: { from: number; to: number; start: number };

  // Only the two uniforms change per frame. The geometry is already the
  // exact new solve, so cancelling never has to undo an intermediate mesh.
  solved(now: number, animate: boolean) {
    this.settle = animate ? now : undefined;
    this.uniforms.fitPrevious.value = animate ? 1 : 0;
    this.clearance(0, now, animate);
  }
  clearance(mm: number, now: number, animate: boolean) {
    const from = this.uniforms.fitClearance.value;
    const to = animate ? T.MathUtils.clamp(mm, -13, 13) / 1000 : 0;
    this.lift = animate && from !== to ? { from, to, start: now } : undefined;
    if (!this.lift) this.uniforms.fitClearance.value = to;
  }
  tick(now: number) {
    if (this.settle === undefined && !this.lift) return false;
    if (this.settle !== undefined) {
      const t = T.MathUtils.smoothstep(now - this.settle, 0, 210);
      this.uniforms.fitPrevious.value = 1 - t;
      if (t === 1) this.settle = undefined;
    }
    if (this.lift) {
      const { from, to, start } = this.lift;
      const t = T.MathUtils.smoothstep(now - start, 0, to === 0 ? 210 : 130);
      this.uniforms.fitClearance.value = t === 1 ? to : from + (to - from) * t;
      if (t === 1) this.lift = undefined;
    }
    return true;
  }
  use(field?: Field) {
    this.uniforms.contactMap.value = field?.map ?? null;
    if (field) this.uniforms.contactGrid.value.copy(field.grid);
    this.uniforms.contactActive.value = !!field;
  }
}

// Preserve the last solved distance (including trim) under small edits. Free
// fabric and large repositioning gestures pass through to the rigid handles.
// Sampling in world space keeps clearance independent of non-uniform scales.
export const contactShader = `
uniform highp sampler3D contactMap;
uniform vec4 contactGrid;
uniform mat4 contactBind;
uniform bool contactActive;
attribute vec3 fitDelta;
uniform float fitPrevious;
uniform float fitClearance;
float gapAt(vec3 uvw) {
  return (textureLod(contactMap,uvw,0.).r*255. - 128.)*.0005;
}
vec3 gradientAt(vec3 uvw,vec3 stepUV) {
  vec3 dx=vec3(stepUV.x,0.,0.);
  vec3 dy=vec3(0.,stepUV.y,0.);
  vec3 dz=vec3(0.,0.,stepUV.z);
  return vec3(gapAt(uvw+dx)-gapAt(uvw-dx),
              gapAt(uvw+dy)-gapAt(uvw-dy),
              gapAt(uvw+dz)-gapAt(uvw-dz))/(2.*contactGrid.w);
}
vec3 followBody(vec3 local) {
  vec3 now = (modelMatrix*vec4(local,1.)).xyz;
  vec3 last = (contactBind*vec4(local,1.)).xyz;
  float travel=length(now-last);
  if((travel<.00001 && fitClearance==0.) || travel>.075) return local;
  vec3 texel=1./vec3(textureSize(contactMap,0));
  vec3 a=((last-contactGrid.xyz)/contactGrid.w+.5)*texel;
  vec3 b=((now-contactGrid.xyz)/contactGrid.w+.5)*texel;
  float gap=gapAt(a);
  float nearBody=1.-smoothstep(.021,.05,abs(gap));
  if(nearBody<=0.) return local;
  float current=gapAt(b);
  vec3 grad=gradientAt(b,texel);
  vec3 base=gradientAt(a,texel);
  // A point moving inside an elbow can cross the medial axis. Blend back
  // towards its original side instead of flipping onto a different limb.
  float sameSide=smoothstep(.15,.72,dot(base,grad));
  vec3 direction=mix(base,grad,sameSide);
  float len=length(direction);
  float confidence=smoothstep(.28,.76,len);
  vec3 n=direction/max(len,.0001);
  float change=mix(dot(last-now,n),gap-current,sameSide);
  float strength=nearBody*confidence*(1.-smoothstep(.039,.075,travel));
  float lift=clamp(change,-travel*.85,travel)*strength;
  // Span clearance also matters between sparse vertices. Ease into a small
  // extra margin while moving, leaving the last solved pose untouched.
  lift+=.0020*smoothstep(0.,.012,travel)*strength;
  // A clearance edit gives immediate feedback while the native fit is in
  // flight. All copies of the same seam point sample the same direction.
  lift+=(fitClearance<0.?max(fitClearance,min(0.,.002-current)):fitClearance)*strength;
  vec3 delta=n*lift;
  // At narrow gaps (arm against chest, inner knees) a single outward
  // correction can run into a second surface. Ease back towards the last
  // solved point wherever that happens, without touching loose fabric.
  vec3 endUV=b+delta*texel/contactGrid.w;
  float left=min(gapAt(endUV),gapAt(mix(a,endUV,.55)));
  float limit=min(gap+min(fitClearance,0.),.004);
  float blocked=smoothstep(.0001,.004,limit-left);
  // Limit sliding on tight turns where the ends of a long triangle
  // would otherwise travel onto opposite sides of a fold.
  float bend=1.-smoothstep(.62,.98,dot(grad,base));
  float hold=nearBody*(1.-smoothstep(.045,.075,travel));
  delta=mix(delta,last-now,max(blocked,bend*.90)*hold);
  return local+inverse(mat3(modelMatrix))*delta;
}
`;
