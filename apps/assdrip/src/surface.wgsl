struct Camera {
    clip: mat4x4f,
    view: mat4x4f,
    params: vec4f,
    section: vec4f,
    light: vec4f,
}
@group(0) @binding(0) var<uniform> camera: Camera;

@group(1) @binding(0) var tex_sampler: sampler;
@group(1) @binding(1) var base: texture_2d<f32>;
@group(1) @binding(2) var normal: texture_2d<f32>;
@group(1) @binding(3) var orm: texture_2d<f32>;

struct Vertex {
    @location(6) cut: f32,
    @location(7) @interpolate(flat) body: u32,
    @location(5) overlay: vec3f,
    @location(3) uv: vec2f,
    @location(4) factors: vec2f,
    @builtin(position) clip_pos: vec4f,
    @location(0) view_pos: vec3f,
    @location(1) tint: vec3f,
    @location(2) bary: vec3f,
}
@vertex fn vertex(@location(0) position: vec3f, @location(1) color: vec3f,
                  @location(2) uv: vec2f, @location(3) factors: vec2f,
                  @location(4) overlay: vec3f, @builtin(vertex_index) id: u32,
                  @builtin(instance_index) body: u32) -> Vertex {
    let v = camera.view * vec4f(position, 1.);
    var out: Vertex;
    out.clip_pos = camera.clip * v;
    out.view_pos = v.xyz;
    out.cut = dot(camera.section, vec4f(position, 1.));
    out.body = body;
    out.tint = color;
    out.overlay = overlay;
    out.uv = uv;
    out.factors = factors;
    let c = id % 3u;
    out.bary = select(vec3f(0.), vec3f(1.), vec3u(c) == vec3u(0, 1, 2));
    return out;
}

@fragment fn depth(in: Vertex) -> @location(0) vec4f {
    if in.cut < 0. { discard; }
    return vec4f(0.);
}

@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    let dx=dpdx(in.view_pos);
    let dy=dpdy(in.view_pos);
    let du=dpdx(in.uv);
    let dv=dpdy(in.uv);
    let face=normalize(cross(dy,dx));
    let handed=sign(du.x*dv.y-du.y*dv.x);
    let t=(dx*dv.y-dy*du.y)*handed;
    let b=(dy*du.x-dx*dv.x)*handed;
    let tn=textureSample(normal,tex_sampler,in.uv).xyz*2.-1.;
    let n=normalize(face*max(tn.z,0.001) + tn.x*t/max(length(t),1e-14) + tn.y*b/max(length(b),1e-14));
    let albedo=textureSample(base,tex_sampler,in.uv).rgb*in.tint;
    let masks=textureSample(orm,tex_sampler,in.uv).rgb;
    let rough=clamp(in.factors.x*masks.g,0.08,1.);
    let metal=clamp(in.factors.y*masks.b,0.,1.);
    let l=normalize(camera.light.xyz);
    let v=normalize(-in.view_pos);
    let h=normalize(l+v);
    let nl=clamp(dot(n,l),0.,1.);
    let nv=clamp(dot(n,v),0.001,1.);
    let nh=clamp(dot(n,h),0.,1.);
    let vh=clamp(dot(v,h),0.,1.);
    let a2=rough*rough*rough*rough;
    let denom=nh*nh*(a2-1.)+1.;
    let dist=a2/max(3.141593*denom*denom,0.000001);
    let k=(rough+1.)*(rough+1.)/8.;
    let vis=0.25/((nv*(1.-k)+k)*(nl*(1.-k)+k));
    let f0=mix(vec3f(0.04),albedo,metal);
    let f=f0+(vec3f(1.)-f0)*pow(1.-vh,5.);
    let diffuse=(vec3f(1.)-f)*albedo*(1.-metal)/3.141593;
    let ambient=(albedo*(0.29-0.18*metal)+f0*0.13)*masks.r;
    let rim=pow(1.-nv,3.);
    var rgb=ambient+2.9*nl*(diffuse+dist*vis*f)+rim*vec3f(0.045,0.055,0.07);
    if camera.params.w > 0.5 {
        rgb = n * 0.5 + 0.5;
    }
    if in.overlay.x >= 0. {
        let w = clamp(in.overlay.x, 0., 1.);
        let mid = vec3f(0.06, 0.84, 0.49);
        let cold = mix(vec3f(0.053, 0.104, 0.41), mid, min(2. * w, 1.));
        rgb = mix(cold, vec3f(1., 0.35, 0.04), max(2. * w - 1., 0.)) * (0.62 + 0.38 * abs(face.z));
    }
    rgb = mix(rgb, vec3f(1., 0.61, 0.09), 0.72 * sqrt(max(in.overlay.z, 0.)));
    rgb = mix(rgb, vec3f(0.34, 0.74, 1.), smoothstep(0.18, 0.92, in.overlay.y) * 0.93);
    if in.overlay.x < -2. {
        let source = mix(vec3f(0.13,0.25,0.78),vec3f(0.05,0.82,0.59),in.overlay.y);
        rgb = mix(source,vec3f(1.,0.31,0.046),in.overlay.z) * (0.62 + 0.38 * abs(face.z));
    } else if in.overlay.z < -1.5 {
        rgb = vec3f(0.58,0.12,1.) * (0.65 + 0.35 * abs(face.z));
    } else if in.overlay.z < -0.5 {
        rgb = vec3f(1.,0.035,0.072) * (0.76 + 0.24 * abs(face.z));
    }
    let edges = smoothstep(vec3f(0.),fwidth(in.bary)*1.15,in.bary);
    if camera.params.x > 0.5 {
        rgb = mix(rgb*0.42,rgb,min(edges.x,min(edges.y,edges.z)));
    }
    if camera.params.y < 0.5 { rgb = pow(max(rgb,vec3f(0.)),vec3f(1./2.2)); }
    if in.cut < 0. { discard; }
    return vec4f(rgb,select(1.,camera.params.z,in.body==1u));
}
