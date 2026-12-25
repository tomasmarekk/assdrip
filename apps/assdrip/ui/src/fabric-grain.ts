// Find a repeating patch of the garment's own fabric, on this draw group's
// actual UVs. Smooth colours, isolated lines, logos and transparent or
// multicoloured prints are poor donors. Work is bounded by the sample count.
type Raster = {
  width: number;
  height: number;
  data: Uint8Array | Uint8ClampedArray;
};

// Locate neighbouring panels that face each other in the reference garment
// but are pulled by different joints. An isolated stripe or dark flat panel
// must not be retextured just because the material also contains a weave.
export function jointFolds(
  verts: Float32Array,
  indices: Uint32Array,
  table: Float32Array,
) {
  const low = [Infinity, Infinity, Infinity],
    high = [-Infinity, -Infinity, -Infinity];
  const step = 3 * Math.max(1, Math.ceil(indices.length / 3 / 12288));
  for (let k = 0; k < indices.length; k += step) {
    const i = 12 * indices[k];
    for (let d = 0; d < 3; d++) {
      low[d] = Math.min(low[d], verts[i + d]);
      high[d] = Math.max(high[d], verts[i + d]);
    }
  }
  const pitch = Math.max(...high.map((x, d) => x - low[d])) / 32;
  if (!(pitch > 0)) return;
  const size = 40;
  const origin = low.map((x) => x - 3.5 * pitch);
  const grid = new Map<number, number[]>();
  const mask = new Uint8Array(size ** 3);
  let found = false;
  // Sparse probes from the full source, independent of the current draw LOD.
  for (let k = 0; k < indices.length; k += step) {
    const i = 12 * indices[k];
    if (verts[i + 11] || !verts[i + 9]) continue;
    let joint = -1,
      best = 0;
    for (let b = 2 * verts[i + 8], end = b + 2 * verts[i + 9]; b < end; b += 2)
      if (table[b + 1] > best) {
        joint = table[b];
        best = table[b + 1];
      }
    if (joint < 0) continue;
    const x = Math.floor((verts[i] - origin[0]) / pitch),
      y = Math.floor((verts[i + 1] - origin[1]) / pitch),
      z = Math.floor((verts[i + 2] - origin[2]) / pitch);
    const cell = x + size * (y + size * z);
    let paired = false;
    for (let dz = -1; dz <= 1 && !paired; dz++)
      for (let dy = -1; dy <= 1 && !paired; dy++)
        for (let dx = -1; dx <= 1 && !paired; dx++) {
          const entries = grid.get(cell + dx + size * (dy + size * dz));
          if (!entries) continue;
          for (let j = 0; j < entries.length; j += 2) {
            const n = entries[j];
            if (entries[j + 1] === joint) continue;
            const dot =
              verts[i + 3] * verts[n + 3] +
              verts[i + 4] * verts[n + 4] +
              verts[i + 5] * verts[n + 5];
            if (dot > -0.75) continue;
            const a = verts[n] - verts[i],
              b = verts[n + 1] - verts[i + 1],
              c = verts[n + 2] - verts[i + 2];
            const dist = Math.sqrt(a * a + b * b + c * c);
            if (
              dist < 0.08 * pitch ||
              dist > 1.8 * pitch ||
              a * verts[i + 3] + b * verts[i + 4] + c * verts[i + 5] <
                0.48 * dist ||
              a * verts[n + 3] + b * verts[n + 4] + c * verts[n + 5] >
                -0.48 * dist
            )
              continue;
            paired = found = true;
            break;
          }
        }
    if (paired) {
      for (let dz = -3; dz <= 3; dz++)
        for (let dy = -3; dy <= 3; dy++)
          for (let dx = -3; dx <= 3; dx++) {
            const p = cell + dx + size * (dy + size * dz);
            mask[p] = Math.max(
              mask[p],
              Math.min(255, 68 * (5 - dx * dx - dy * dy - dz * dz)),
            );
          }
    }
    let entries = grid.get(cell);
    if (!entries) grid.set(cell, (entries = []));
    if (entries.length < 48) entries.push(i, joint);
  }
  return found ? { mask, size, origin, scale: 1 / (size * pitch) } : undefined;
}

type Swatch = {
  u: number;
  v: number;
  mean: number;
  contrast: number;
  red: number;
  blue: number;
  density: number;
};
function patch(image: Raster, x: number, y: number, r: number) {
  const { data, width } = image;
  let red = 0,
    green = 0,
    blue = 0,
    hi = 0,
    lo = 255,
    min = Infinity,
    max = 0,
    horizontal = 0,
    vertical = 0,
    contrast = 0;
  // Every quadrant must have fine detail. Measure adjacent differences
  // separately from the overall brightness change across the patch.
  for (let q = 0; q < 4; q++) {
    const left = x - (q & 1) * r,
      top = y - (q >> 1) * r;
    let d = 0;
    for (let j = 0; j < 6; j++)
      for (let i = 0; i < 6; i++) {
        const k =
          4 *
          ((top + Math.floor((j * r) / 6)) * width +
            left +
            Math.floor((i * r) / 6));
        if (data[k + 3] < 252) return;
        red += data[k];
        green += data[k + 1];
        blue += data[k + 2];
        const lum = (data[k] + 2 * data[k + 1] + data[k + 2]) * 0.25;
        hi = Math.max(hi, lum);
        lo = Math.min(lo, lum);
        const dx = Math.abs(data[k + 1] - data[k + 9]),
          dy = Math.abs(data[k + 1] - data[k + 8 * width + 1]);
        horizontal += dx;
        vertical += dy;
        d += dx + dy;
      }
    min = Math.min(min, d);
    max = Math.max(max, d);
    contrast += d;
  }
  const mean = (red + 2 * green + blue) / 576;
  if (
    mean < 12 ||
    max === 0 ||
    Math.min(horizontal, vertical) < 0.15 * Math.max(horizontal, vertical) ||
    min < 0.46 * max ||
    hi - lo > 1.3 * mean ||
    hi > mean * 2.15 ||
    lo < mean * 0.32
  )
    return;
  return {
    mean,
    red: red / (144 * mean),
    blue: blue / (144 * mean),
    contrast: contrast / (288 * mean),
  };
}

export function grainSource(
  verts: Float32Array,
  indices: Uint32Array,
  image: Raster,
) {
  const { width: w, height: h, data } = image;
  if (Math.min(w, h) < 256 || data.length !== w * h * 4 || indices.length < 600)
    return;
  const r = Math.max(16, Math.min(56, Math.round(Math.min(w, h) / 64)));
  const samples: Swatch[] = [];
  let probes = 0;
  const stride = Math.max(1, Math.ceil(indices.length / 3 / 1536)) * 3;
  for (let j = 0; j < indices.length; j += stride) {
    const a = 12 * indices[j],
      b = 12 * indices[j + 1],
      c = 12 * indices[j + 2];
    const u = Math.floor(verts[a + 6] * w),
      v = Math.floor(verts[a + 7] * h);
    if (u < r || u >= w - r || v < r || v >= h - r) continue;
    const x = verts[b] - verts[a],
      y = verts[b + 1] - verts[a + 1],
      z = verts[b + 2] - verts[a + 2];
    const X = verts[c] - verts[a],
      Y = verts[c + 1] - verts[a + 1],
      Z = verts[c + 2] - verts[a + 2];
    const area = Math.hypot(y * Z - z * Y, z * X - x * Z, x * Y - y * X);
    const ua = verts[a + 6],
      va = verts[a + 7];
    const texels =
      w *
      h *
      Math.abs(
        (verts[b + 6] - ua) * (verts[c + 7] - va) -
          (verts[c + 6] - ua) * (verts[b + 7] - va),
      );
    if (!(area > 1e-10 && texels > 0)) continue;
    probes++;
    const s = patch(image, u, v, r);
    if (s && s.contrast > 0.045 && s.contrast < 0.23)
      samples.push({ ...s, u, v, density: Math.sqrt(texels / area) });
  }
  if (samples.length < 16) return;
  samples.sort((a, b) => a.mean - b.mean);
  const ref = samples[samples.length >> 1];
  const similar = samples.filter(
    (s) =>
      Math.abs(s.red - ref.red) + Math.abs(s.blue - ref.blue) < 0.12 &&
      Math.abs(1 - s.mean / ref.mean) < 0.16,
  );
  if (similar.length < Math.max(24, 0.65 * samples.length, 0.1 * probes))
    return;
  similar.sort((a, b) => a.density - b.density);
  const density = similar[similar.length >> 1].density;
  similar.sort((a, b) => a.contrast - b.contrast);
  const s = similar[Math.floor(similar.length * 0.75)];
  // Check every texel the mirrored patch can touch, including its
  // bilinear border. Sparse candidate probes can miss a hole or a print.
  let offTone = 0;
  for (let y = s.v - r - 1; y <= s.v + r; y++)
    for (let x = s.u - r - 1; x <= s.u + r; x++) {
      if (x < 0 || y < 0) return;
      const i = 4 * (y * w + x);
      if (data[i + 3] < 252) return;
      const l = (data[i] + 2 * data[i + 1] + data[i + 2]) * 0.25;
      if (
        Math.abs(data[i] - l * s.red) + Math.abs(data[i + 2] - l * s.blue) >
        0.32 * Math.max(l, 12)
      )
        offTone++;
    }
  if (offTone > 0.1 * (2 * r + 2) ** 2) return;
  return { ...s, density, r, count: similar.length };
}

// Sample in the fitted material space, never from a previous screen frame.
// Mirror the patch to avoid reading past its perimeter into another UV island.
export const grainFragment = `
uniform bool recoverGrain;
uniform vec4 weave;
uniform vec3 weaveColor;
varying vec4 clothRest;
varying vec3 clothAxes;
vec3 yarn(vec2 p,vec2 dx,vec2 dy) {
 vec2 uv=weave.xy+(abs(fract(p)*2.-1.)-.5)*weave.z;
 vec2 scale=1./vec2(textureSize(map,0));
 return textureGrad(map,uv*scale,2.*weave.z*dx*scale,2.*weave.z*dy*scale).rgb;
}
vec3 foldColor(vec3 source,float metal,float roughness){
 vec3 p=clothRest.xyz*weave.w;
 vec3 dx=dFdx(p),dy=dFdy(p);
 float cloth=(1.-smoothstep(.15,.55,metal))*smoothstep(.12,.32,roughness);
 if(cloth<=0. || clothRest.w<=0. || dot(clothAxes,clothAxes)<.01) return source;
 vec4 local=textureLod(map,vMapUv,2.5);
 if(local.a<.99) return source;
 vec3 mean=local.rgb;
 float level=dot(mean,vec3(.25,.5,.25))/max(.0001,dot(weaveColor,vec3(.25,.5,.25)));
 float shadow=smoothstep(.04,.18,level)*(1.-smoothstep(.72,1.02,level));
 if(shadow<=0.)return source;
 vec3 tint=abs(mean-weaveColor*level);
 float matchTint=1.-smoothstep(.12,.45,max(max(tint.r,tint.g),tint.b)/max(.001,max(max(mean.r,mean.g),mean.b)));
 // Preserve real printed detail and sharp edges. Compare four fixed
 // material-space taps at the same scale regardless of camera distance.
 vec2 texel=2./vec2(textureSize(map,0));
 vec3 g=abs(textureLod(map,vMapUv+texel,0.).rgb-textureLod(map,vMapUv-texel,0.).rgb)
       +abs(textureLod(map,vMapUv+vec2(texel.x,-texel.y),0.).rgb-textureLod(map,vMapUv+vec2(-texel.x,texel.y),0.).rgb);
 float variation=dot(g,vec3(.25,.5,.25))/max(.001,dot(mean,vec3(.25,.5,.25)));
 float plain=1.-smoothstep(.085,.35,variation);
 // Keep deliberately black inks. Do not recover a colour from a
 // neighbouring texel across a sharp black boundary.
 float ink=smoothstep(.02,.10,dot(source,vec3(.25,.5,.25))/max(.0001,dot(weaveColor,vec3(.25,.5,.25))));
 vec3 n=clothAxes*clothAxes;
 n=n*n;
 vec3 sampleColor=(n.x*yarn(p.zy,dx.zy,dy.zy)+n.y*yarn(p.xz,dx.xz,dy.xz)+n.z*yarn(p.xy,dx.xy,dy.xy))/max(.001,n.x+n.y+n.z);
 return mix(source,sampleColor,cloth*shadow*clothRest.w*matchTint*plain*ink);
}
`;
