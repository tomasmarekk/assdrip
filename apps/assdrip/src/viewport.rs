type Batches = Vec<(std::ops::Range<u32>, wgpu::BindGroup, bool)>;
type DepthPass = (wgpu::RenderPipeline, wgpu::BindGroup);
use eframe::{
    egui::{self, Pos2, Rect, Vec2},
    egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState},
    wgpu,
};
use glam::{DVec3, Mat4, Quat, Vec3};
use wgpu::util::DeviceExt;

#[derive(Clone)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: Vec2,
    pub center: Vec3,
    pub span: f32,
    pub ortho: bool,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.45,
            pitch: 0.26,
            zoom: 1.,
            pan: Vec2::ZERO,
            center: Vec3::ZERO,
            span: 1.,
            ortho: false,
        }
    }
}
impl Camera {
    pub fn frame<'a>(points: impl Iterator<Item = &'a DVec3>) -> Self {
        let (lo, hi) = points.fold(
            (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        Self {
            center: ((lo + hi) * 0.5).as_vec3(),
            span: (hi - lo).max_element().max(0.001) as f32,
            ..Self::default()
        }
    }
    pub fn matrices(&self, rect: Rect) -> (Mat4, Mat4) {
        let aspect = rect.aspect_ratio();
        let size = self.span * 1.52 / aspect.min(1.);
        let h = size / self.zoom;
        let rotation = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch);
        let target =
            self.center + rotation * Vec3::new(-self.pan.x, self.pan.y, 0.) * (h / rect.height());
        let distance = if self.ortho { size * 2. } else { h * 1.6 };
        let view =
            Mat4::from_rotation_translation(rotation, target + rotation * Vec3::Z * distance)
                .inverse();
        let projection = if self.ortho {
            glam::camera::rh::proj::directx::orthographic(
                -h * aspect / 2.,
                h * aspect / 2.,
                -h / 2.,
                h / 2.,
                0.001 * size,
                50. * size,
            )
        } else {
            glam::camera::rh::proj::directx::perspective(
                2. * (0.5_f32 / 1.6).atan(),
                aspect,
                0.001 * size,
                50. * size,
            )
        };
        (projection, view)
    }
}
pub fn screen(rect: Rect, m: Mat4, p: Vec3) -> Pos2 {
    let q = m.project_point3(p);
    rect.center() + 0.5 * Vec2::new(rect.width() * q.x, -rect.height() * q.y)
}

pub struct Renderer {
    depth: DepthPass,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    camera: wgpu::Buffer,
    vertices: wgpu::Buffer,
    materials: Vec<wgpu::BindGroup>,
    batches: Batches,
    linear: bool,
    pub showing_hits: bool,
    pub showing_transfer: bool,
    pub showing_winding: bool,
}
impl Renderer {
    pub fn new(rs: &RenderState) -> Self {
        let device = &rs.device;
        let shader = device.create_shader_module(wgpu::include_wgsl!("surface.wgsl"));
        let make_pipeline = |depth: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Garment viewport"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 52,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2,3=>Float32x2,4=>Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if depth {"depth"} else {"fragment"}),
                targets: &[Some(wgpu::ColorTargetState {
                    format:rs.target_format,
                    blend:Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask:if depth {wgpu::ColorWrites::empty()} else {wgpu::ColorWrites::ALL}
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
        })
        };
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Camera"),
            size: 176,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let make_group = |pipeline: &wgpu::RenderPipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera.as_entire_binding(),
                }],
            })
        };
        let pipeline = make_pipeline(false);
        let group = make_group(&pipeline);
        let depth = make_pipeline(true);
        let depth_group = make_group(&depth);
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 24,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        Self {
            depth: (depth, depth_group),
            pipeline,
            camera,
            group,
            vertices,
            batches: vec![],
            materials: vec![],
            linear: rs.target_format.is_srgb(),
            showing_hits: false,
            showing_transfer: false,
            showing_winding: false,
        }
    }
    fn material(
        &self,
        rs: &RenderState,
        base: Option<&image::RgbaImage>,
        normal: Option<&image::RgbaImage>,
        orm: Option<&image::RgbaImage>,
    ) -> wgpu::BindGroup {
        let device = &rs.device;
        let view = |source: Option<&image::RgbaImage>, fallback: [u8; 4], srgb: bool| {
            let temp;
            let source = if let Some(img) = source {
                let max = img.width().max(img.height());
                let limit = device.limits().max_texture_dimension_2d.min(2048);
                if max > limit {
                    temp = image::imageops::resize(
                        img,
                        (img.width() * limit / max).max(1),
                        (img.height() * limit / max).max(1),
                        image::imageops::FilterType::Nearest,
                    );
                    &temp
                } else {
                    img
                }
            } else {
                temp = image::RgbaImage::from_pixel(1, 1, image::Rgba(fallback));
                &temp
            };
            let format = if srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            device
                .create_texture_with_data(
                    &rs.queue,
                    &wgpu::TextureDescriptor {
                        label: Some("Material texture"),
                        size: wgpu::Extent3d {
                            width: source.width(),
                            height: source.height(),
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    source.as_raw(),
                )
                .create_view(&Default::default())
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (base, normal, orm) = (
            view(base, [255; 4], true),
            view(normal, [128, 128, 255, 255], false),
            view(orm, [255; 4], false),
        );
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&base),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&normal),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&orm),
                },
            ],
        })
    }
    pub fn upload(&mut self, rs: &RenderState, scene: &crate::Scene) {
        let draft = scene.edit.as_ref().map(|edit| edit.draft.as_ref());
        if scene.materials_dirty || self.materials.is_empty() {
            self.materials = vec![self.material(rs, None, None, None)];
            if let Some(d) = draft {
                for mat in &d.materials {
                    let get = |idx: Option<usize>| idx.and_then(|i| d.textures.get(i));
                    self.materials.push(self.material(
                        rs,
                        get(mat.base),
                        get(mat.normal),
                        get(mat.orm),
                    ));
                }
            }
        }
        let body_slot = self.materials.len();
        let mut buckets = vec![Vec::<[f32; 13]>::new(); body_slot + 1];
        let isolated = scene.isolated();
        let hits = scene.audit.hits(scene);
        let review = crate::transfer_review::active(scene);
        self.showing_transfer = review.is_some();
        self.showing_hits = hits.is_some();
        let winding = crate::diagnostics::preview(scene);
        self.showing_winding = !winding.is_empty();
        for (mesh, points, tint, textured) in scene.objects() {
            let garment = scene.garment().is_some_and(|g| std::ptr::eq(g, mesh));
            let mut ids = hits
                .filter(|_| garment)
                .unwrap_or_default()
                .iter()
                .peekable();
            let overlay = scene
                .edit
                .as_ref()
                .filter(|_| {
                    textured
                        && !scene.matching.enabled
                        && scene.brushes.enabled()
                        && (scene.clip.is_none() || scene.brushes.posing())
                        && scene.work.ready()
                })
                .map(|g| {
                    (0..points.len())
                        .map(|i| scene.brushes.overlay(mesh, &g.history.current.frozen, i))
                        .collect::<Vec<_>>()
                });
            for (fi, f) in mesh.faces.iter().enumerate() {
                if !textured
                    && scene.anchors.is_none()
                    && scene.edit.is_some()
                    && scene.garment_visible
                    && scene.mask.hidden(fi)
                {
                    continue;
                }
                let crossed = ids.next_if(|id| id.0 as usize == fi).is_some();
                if garment && isolated.as_ref().is_some_and(|r| !r.contains(&fi)) {
                    continue;
                }
                let reversed = garment
                    && !winding.is_empty()
                    && winding
                        .binary_search_by_key(&(fi as u32), |id| id.0)
                        .is_ok();
                let slot = f.slot as usize;
                let batch = if !garment {
                    body_slot
                } else if textured {
                    1 + slot
                } else {
                    0
                };
                let (color, r, m) = draft.filter(|_| textured).map_or_else(
                    || (tint.map(|c| c.powf(2.2)), 0.65, 0.),
                    |d| {
                        let mat = &d.materials[slot];
                        (mat.color, mat.roughness, mat.metallic)
                    },
                );
                for (corner, id) in f.vertices.iter().enumerate() {
                    let [x, y, z] = points[id.0 as usize].as_vec3().to_array();
                    let [u, v] = mesh.corners[3 * fi + corner].uv[0].to_array();
                    let [weight, frozen, stroke] =
                        if let Some(r) = review.filter(|_| garment && !crossed && !reversed) {
                            r.attribute(id.0 as usize)
                        } else {
                            overlay
                                .as_ref()
                                .map_or([-1., 0., 0.], |map| map[id.0 as usize])
                        };
                    let stroke = if reversed {
                        -2.
                    } else if crossed {
                        -1.
                    } else {
                        stroke
                    };
                    buckets[batch].push([
                        x, y, z, color[0], color[1], color[2], u, v, r, m, weight, frozen, stroke,
                    ]);
                }
            }
        }
        self.batches.clear();
        let mut data = Vec::with_capacity(buckets.iter().map(Vec::len).sum());
        for (slot, mut bucket) in buckets.into_iter().enumerate() {
            if bucket.is_empty() {
                continue;
            }
            let start = data.len() as u32;
            data.append(&mut bucket);
            let body = slot == body_slot;
            let material = if body { 0 } else { slot };
            self.batches.push((
                start..data.len() as u32,
                self.materials[material].clone(),
                body,
            ));
        }
        if !data.is_empty() {
            let bytes = bytemuck::cast_slice(&data);
            if self.vertices.size() < bytes.len() as u64 {
                self.vertices = rs.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Scene vertices"),
                    size: bytes.len() as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            rs.queue.write_buffer(&self.vertices, 0, bytes);
        }
    }
    pub fn draw(
        &self,
        rs: &RenderState,
        painter: &egui::Painter,
        rect: Rect,
        matrices: (Mat4, Mat4),
        wire: bool,
        view: &crate::inspect::View,
    ) {
        if self.batches.is_empty() {
            return;
        }
        let mut uniforms = [0_f32; 44];
        uniforms[..16].copy_from_slice(&matrices.0.to_cols_array());
        uniforms[16..32].copy_from_slice(&matrices.1.to_cols_array());
        uniforms[32] = u8::from(wire) as f32;
        uniforms[33] = u8::from(self.linear) as f32;
        uniforms[34] = view.opacity;
        uniforms[35] = u8::from(view.normals) as f32;
        uniforms[36..40].copy_from_slice(&view.plane());
        uniforms[40..43].copy_from_slice(&view.light_dir());
        rs.queue
            .write_buffer(&self.camera, 0, bytemuck::cast_slice(&uniforms));
        painter.add(Callback::new_paint_callback(
            rect,
            Draw {
                opacity: view.opacity,
                depth: self.depth.clone(),
                pipeline: self.pipeline.clone(),
                group: self.group.clone(),
                vertices: self.vertices.clone(),
                batches: self.batches.clone(),
            },
        ));
    }
}

struct Draw {
    opacity: f32,
    depth: DepthPass,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    batches: Batches,
}
impl CallbackTrait for Draw {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for (range, group, body) in &self.batches {
            if *body && self.opacity == 0. {
                continue;
            }
            let layer = u32::from(*body);
            // Opaque garment batches first. For translucent bodies, blend only
            // the nearest surface at each pixel to avoid back-side darkening.
            if *body && self.opacity < 1. {
                pass.set_pipeline(&self.depth.0);
                pass.set_bind_group(0, &self.depth.1, &[]);
                pass.draw(range.clone(), 1..2);
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.group, &[]);
            }
            pass.set_bind_group(1, group, &[]);
            pass.draw(range.clone(), layer..layer + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orbit_and_zoom_keep_the_target_centered() {
        let rect = Rect::from_min_size(Pos2::new(220., 62.), Vec2::new(820., 550.));
        for ortho in [false, true] {
            let mut c = Camera {
                ortho,
                center: Vec3::new(0., 1.2, 0.),
                ..Default::default()
            };
            for yaw in [0., 1.5, std::f32::consts::PI] {
                c.yaw = yaw;
                let projected = |cam: &Camera| {
                    let (p, v) = cam.matrices(rect);
                    assert!(screen(rect, p * v, c.center).distance(rect.center()) < 0.001);
                    assert!((0.0..1.0).contains(&(p * v).project_point3(c.center).z));
                    screen(rect, p * v, c.center + Vec3::Y * 0.1).distance(rect.center())
                };
                let base = projected(&c);
                let zoom = Camera { zoom: 2., ..c };
                assert!(projected(&zoom) > base * 1.9);
            }
        }
    }
}
