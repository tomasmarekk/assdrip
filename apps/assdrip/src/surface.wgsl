struct Camera {
    clip: mat4x4f,
    view: mat4x4f,
    params: vec4f,
}
@group(0) @binding(0) var<uniform> camera: Camera;

struct Vertex {
    @builtin(position) clip_pos: vec4f,
    @location(0) view_pos: vec3f,
    @location(1) tint: vec3f,
    @location(2) bary: vec3f,
}
@vertex fn vertex(@location(0) position: vec3f, @location(1) color: vec3f,
                  @builtin(vertex_index) id: u32) -> Vertex {
    let v = camera.view * vec4f(position, 1.);
    var out: Vertex;
    out.clip_pos = camera.clip * v;
    out.view_pos = v.xyz;
    out.tint = color;
    let c = id % 3u;
    out.bary = select(vec3f(0.), vec3f(1.), vec3u(c) == vec3u(0, 1, 2));
    return out;
}

@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    let n = normalize(cross(dpdy(in.view_pos), dpdx(in.view_pos)));
    let sun = normalize(vec3f(-0.54, 0.79, 0.67));
    let diffuse = max(dot(n,sun),0.);
    let rim = pow(1.-clamp(n.z,0.,1.),3.);
    let highlight = pow(max(dot(n,normalize(sun+vec3f(0.,0.,1.))),0.),28.);
    var rgb = in.tint * (0.53 + 0.53*diffuse) + vec3f(0.13*highlight) + rim*vec3f(0.10,0.12,0.15);
    let edges = smoothstep(vec3f(0.),fwidth(in.bary)*1.15,in.bary);
    if camera.params.x > 0.5 {
        rgb = mix(rgb*0.42,rgb,min(edges.x,min(edges.y,edges.z)));
    }
    if camera.params.y > 0.5 { rgb = pow(rgb,vec3f(2.2)); }
    return vec4f(rgb,1.);
}
