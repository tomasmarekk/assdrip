type Batches = Vec<(std::ops::Range<u32>, wgpu::BindGroup, bool)>;
type DepthPass = (wgpu::RenderPipeline, wgpu::BindGroup);
use ad_domain::kernel::{texture, topology::KernelError, viewport};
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
    pub fn frame(
        points: &[DVec3],
        extra: &[DVec3],
        selection: Option<&[ad_domain::Face]>,
    ) -> Option<Self> {
        if points.is_empty() && extra.is_empty() && selection.is_none() {
            return None;
        }
        let [x, y, z, span] = viewport::frame(points, extra, selection)
            .inspect_err(|error| {
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr(),
                    "Could not frame the 3D preview ({error:?})."
                );
            })
            .ok()?;
        Some(Self {
            center: Vec3::new(x, y, z),
            span,
            ..Self::default()
        })
    }
    pub fn interactive(
        &mut self,
        s: &crate::Scene,
        playing: bool,
        response: &egui::Response,
        rect: Rect,
        floor: &[DVec3],
    ) -> Option<viewport::ViewFrame> {
        use ad_domain::kernel::viewport::OrbitInput;
        use egui::{Key, PointerButton};
        let mut event = viewport::FrameInput {
            tools: tools(s, playing),
            editable: s.edit.as_ref().is_some_and(|g| !g.history.preview()).into(),
            stroke: s.brushes.active().into(),
            stale: s
                .edit
                .as_ref()
                .is_some_and(|g| s.brushes.stale(g.history.revision))
                .into(),
            started: response.drag_started_by(PointerButton::Primary).into(),
            click: response.clicked_by(PointerButton::Primary).into(),
            hover: response.hovered().into(),
            ..Default::default()
        };
        // Response methods can lock the context. Sample them outside the input closure.
        let keyboard = !response.ctx.egui_wants_keyboard_input();
        let (keys, modifiers, scroll) = response.ctx.input(|k| {
            event.cancel = (k.key_pressed(Key::Escape) || !k.focused).into();
            event.held = k.pointer.primary_down().into();
            event.pointer = k.pointer.interact_pos().is_some().into();
            let keys = [
                Key::Home,
                Key::F,
                Key::Num1,
                Key::Num3,
                Key::Num7,
                Key::Num5,
            ];
            (
                keys.map(|key| k.key_pressed(key)),
                k.modifiers,
                k.smooth_scroll_delta.y,
            )
        });
        let [home, focus, front, side, top, toggle] = keys;
        if keyboard && !s.gizmo.active() {
            if home {
                *self = s.camera();
            }
            if focus {
                s.frame_selection(self);
            }
        }
        let over = response.hovered() || response.dragged();
        if front || side || top || toggle || response.dragged() || over && scroll != 0. {
            let delta = response.drag_delta();
            let drag = if response.dragged_by(PointerButton::Secondary) {
                -delta.y
            } else {
                0.
            };
            let next = OrbitInput {
                angles: [self.yaw, self.pitch],
                pan: self.pan.into(),
                zoom: self.zoom,
                factor: (scroll * 0.003 + drag * 0.01).exp(),
                delta: delta.into(),
                ortho: self.ortho.into(),
                keyboard: keyboard.into(),
                flip: modifiers.ctrl.into(),
                front: front.into(),
                side: side.into(),
                top: top.into(),
                toggle: toggle.into(),
                gizmo: s.gizmo.active().into(),
                tools: event.tools,
                alt: modifiers.alt.into(),
                primary: response.dragged_by(PointerButton::Primary).into(),
                middle: response.dragged_by(PointerButton::Middle).into(),
                over: over.into(),
            }
            .apply()
            .ok()?;
            [self.yaw, self.pitch] = next.angles;
            self.pan = next.pan.into();
            self.zoom = next.zoom;
            self.ortho = next.ortho != 0;
        }
        self.project_with(rect, floor, &event)
    }

    #[cfg(test)]
    pub fn project(&self, rect: Rect, floor: &[DVec3]) -> Option<viewport::ViewFrame> {
        self.project_with(rect, floor, &viewport::FrameInput::default())
    }
    pub fn project_with(
        &self,
        rect: Rect,
        floor: &[DVec3],
        event: &viewport::FrameInput,
    ) -> Option<viewport::ViewFrame> {
        if !rect.is_finite() || !self.yaw.is_finite() || !self.pitch.is_finite() {
            return None;
        }
        let rotation = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch);
        viewport::OrbitView {
            rotation: rotation.to_array(),
            center: self.center.to_array(),
            pan: self.pan.into(),
            span: self.span,
            zoom: self.zoom,
            mid: rect.center().into(),
            size: rect.size().into(),
            ortho: self.ortho.into(),
        }
        .project_with(floor, event)
        .ok()
    }

    #[cfg(test)]
    pub fn matrices(&self, rect: Rect) -> (Mat4, Mat4) {
        let (p, v, _) = self.project(rect, &[]).unwrap().matrices();
        (p, v)
    }
}
pub fn screen(rect: Rect, m: Mat4, p: Vec3) -> Pos2 {
    let q = m.project_point3(p);
    rect.center() + 0.5 * Vec2::new(rect.width() * q.x, -rect.height() * q.y)
}

fn tools(s: &crate::Scene, playing: bool) -> viewport::OrbitTools {
    viewport::OrbitTools {
        matching: s.matching.enabled.into(),
        brush: s.brushes.enabled().into(),
        clip: s.clip.is_some().into(),
        posing: s.brushes.posing().into(),
        playing: playing.into(),
        ready: s.work.ready().into(),
        visible: s.garment_visible.into(),
        placing: crate::gizmo::visible(s).into(),
        applied: s.matching.visible().into(),
    }
}

// The shader derives barycentric corners from vertex_index % 3. Restrict
// each upload to whole triangles, including where two materials meet.
#[derive(Clone)]
struct VertexBuffers {
    per_buffer: u32,
    buffers: Vec<wgpu::Buffer>,
}

impl VertexBuffers {
    fn new(max_bytes: u64) -> Self {
        let face_bytes = std::mem::size_of::<[[f32; 13]; 3]>() as u64;
        let faces = max_bytes.min(64 << 20) / face_bytes;
        Self {
            per_buffer: (faces * 3) as u32,
            buffers: Vec::new(),
        }
    }

    fn upload(&mut self, rs: &RenderState, data: &[[f32; 13]]) -> Result<(), KernelError> {
        if self.per_buffer == 0 {
            return Err(KernelError::Capacity);
        }
        let chunks = data.chunks(self.per_buffer as usize);
        self.buffers.truncate(chunks.len());
        for (index, chunk) in chunks.enumerate() {
            let bytes = bytemuck::cast_slice(chunk);
            let size = bytes.len() as u64;
            if self.buffers.get(index).is_none_or(|b| b.size() < size) {
                let buffer = rs.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Scene vertices"),
                    size,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if index == self.buffers.len() {
                    self.buffers.push(buffer);
                } else {
                    self.buffers[index] = buffer;
                }
            }
            rs.queue.write_buffer(&self.buffers[index], 0, bytes);
        }
        Ok(())
    }

    fn slices(
        &self,
        range: std::ops::Range<u32>,
    ) -> impl Iterator<Item = (usize, std::ops::Range<u32>)> + '_ {
        let mut start = range.start;
        std::iter::from_fn(move || {
            if start >= range.end || self.per_buffer == 0 {
                return None;
            }
            let index = start / self.per_buffer;
            let first = start % self.per_buffer;
            let count = (range.end - start).min(self.per_buffer - first);
            start += count;
            Some((index as usize, first..first + count))
        })
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'static>, range: std::ops::Range<u32>, layer: u32) {
        for (i, vertices) in self.slices(range) {
            pass.set_vertex_buffer(0, self.buffers[i].slice(..));
            pass.draw(vertices, layer..layer + 1);
        }
    }
}

pub struct Renderer {
    depth: DepthPass,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    camera: wgpu::Buffer,
    vertices: VertexBuffers,
    materials: Vec<wgpu::BindGroup>,
    palette: Vec<viewport::Material>,
    batches: Batches,
    upload_error: Option<KernelError>,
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
        let vertices = VertexBuffers::new(device.limits().max_buffer_size);
        Self {
            depth: (depth, depth_group),
            pipeline,
            camera,
            group,
            vertices,
            batches: vec![],
            upload_error: None,
            materials: vec![],
            palette: vec![],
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
    ) -> Result<wgpu::BindGroup, KernelError> {
        let device = &rs.device;
        let view = |source: Option<&image::RgbaImage>, fallback: [u8; 4], srgb: bool| {
            let scaled;
            let (width, height, bytes) = if let Some(img) = source {
                let limit = device.limits().max_texture_dimension_2d.min(2048);
                if img.width().max(img.height()) > limit {
                    scaled = texture::prepare(
                        img.as_raw(),
                        img.dimensions(),
                        limit,
                        texture::Format::Rgba,
                    )?;
                    (scaled.width, scaled.height, scaled.bytes.as_slice())
                } else {
                    (img.width(), img.height(), img.as_raw().as_slice())
                }
            } else {
                (1, 1, fallback.as_slice())
            };
            let format = if srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            Ok::<_, KernelError>(
                device
                    .create_texture_with_data(
                        &rs.queue,
                        &wgpu::TextureDescriptor {
                            label: Some("Material texture"),
                            size: wgpu::Extent3d {
                                width,
                                height,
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
                        bytes,
                    )
                    .create_view(&Default::default()),
            )
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (base, normal, orm) = (
            view(base, [255; 4], true)?,
            view(normal, [128, 128, 255, 255], false)?,
            view(orm, [255; 4], false)?,
        );
        Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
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
        }))
    }
    fn prepare_materials(
        &mut self,
        rs: &RenderState,
        scene: &crate::Scene,
    ) -> Result<(), KernelError> {
        let draft = scene.edit.as_ref().map(|edit| edit.draft.as_ref());
        let reload = scene.materials_dirty
            || self.materials.len() != draft.map_or(1, |d| d.materials.len() + 1);
        // Keep texture retries independent of numeric material edits. Each
        // upload refreshes the compact palette without reallocating it.
        self.palette.clear();
        if reload {
            self.materials.clear();
            self.materials.push(self.material(rs, None, None, None)?);
        }
        if let Some(d) = draft {
            for mat in &d.materials {
                if reload {
                    let get = |idx: Option<usize>| idx.and_then(|i| d.textures.get(i));
                    self.materials.push(self.material(
                        rs,
                        get(mat.base),
                        get(mat.normal),
                        get(mat.orm),
                    )?);
                }
                self.palette.push(viewport::Material {
                    color: mat.color,
                    roughness: mat.roughness,
                    metallic: mat.metallic,
                });
            }
        }
        Ok(())
    }
    pub fn upload(&mut self, rs: &RenderState, scene: &crate::Scene) {
        // Never draw an older scene under the current selection or brush.
        self.upload_error = self.try_upload(rs, scene).err();
    }
    fn try_upload(&mut self, rs: &RenderState, scene: &crate::Scene) -> Result<(), KernelError> {
        // The editor invalidates a frame when an overlay changes. Remember
        // this request even if a material fails before geometry is prepared.
        let hits = scene.audit.hits(scene);
        let review = crate::transfer_review::active(scene);
        self.showing_transfer = review.is_some();
        self.showing_hits = hits.is_some();
        let winding = crate::diagnostics::preview(scene);
        self.showing_winding = !winding.is_empty();
        self.prepare_materials(rs, scene)?;
        let body_slot = self.materials.len();
        let anchors = scene.anchors.as_ref();
        let isolated = scene.isolated();
        let range = isolated.clone().unwrap_or_default();
        let edited = u8::from(scene.edit.is_some());
        let surfaces = viewport::Surfaces {
            body: scene.profile.as_ref().map(|p| &p.body),
            garment: scene.garment(),
            base: &scene.body_points,
            points: anchors
                .and_then(|a| a.preview())
                .unwrap_or(&scene.garment_points),
            hits: hits.unwrap_or_default(),
            winding,
            review: &[],
            style: viewport::ViewStyle {
                first: range.start,
                end: range.end,
                isolated: isolated.is_some().into(),
                body_tint: [0.52f32, 0.64, 0.72].map(|c| c.powf(2.2)),
                cloth_tint: [0.99f32, 0.54, 0.24].map(|c| c.powf(2.2)),
                body_anchor: anchors.map_or(0, |a| 1 + u8::from(a.show_body())),
                cloth_anchor: anchors.map_or(0, |a| 1 + u8::from(a.show_cloth())),
                visible: scene.body_visible.into(),
                masked: edited,
                edited,
            },
        };
        let upload = viewport::prepare(
            surfaces,
            &self.palette,
            &tools(scene, false),
            scene.mask.hidden_faces(),
            review.map(|r| r.map.rows.as_slice()),
            |out| {
                scene
                    .brushes
                    .overlay(&scene.edit.as_ref()?.history.current.frozen, out)
            },
        )?;
        self.batches.clear();
        for (slot, range) in upload.ranges.into_iter().enumerate() {
            if range.is_empty() {
                continue;
            }
            let body = slot == body_slot;
            let material = if body { 0 } else { slot };
            self.batches
                .push((range, self.materials[material].clone(), body));
        }
        self.vertices.upload(rs, &upload.vertices)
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
        if let Some(error) = self.upload_error {
            let message = match error {
                KernelError::Capacity => "Not enough memory for the 3D preview.",
                KernelError::Rejected => "Check the mesh and materials for the 3D preview.",
                KernelError::MalformedOutput | KernelError::RuntimeFailure => {
                    "The 3D preview could not prepare the mesh."
                }
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                message,
                egui::FontId::proportional(14.),
                egui::Color32::WHITE,
            );
            return;
        }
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
    vertices: VertexBuffers,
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
                // Complete the depth prepass across every buffer before
                // blending any part of the translucent body.
                self.vertices.draw(pass, range.clone(), 1);
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.group, &[]);
            }
            pass.set_bind_group(1, group, &[]);
            self.vertices.draw(pass, range.clone(), layer);
        }
    }
}

#[cfg(test)]
mod texture_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_buffer_boundaries_preserve_wireframe_corners() {
        let small = VertexBuffers::new(52 * 7);
        assert_eq!(small.per_buffer, 6);
        assert_eq!(
            small.slices(3..15).collect::<Vec<_>>(),
            [(0, 3..6), (1, 0..6), (2, 0..3)]
        );
        assert_eq!(small.slices(6..6).count(), 0);
        let huge = VertexBuffers::new(256 << 20);
        let mut total = 0;
        for (_, range) in huge.slices(0..15_000_000) {
            assert!(range.len() * 52 <= 256 << 20);
            assert_eq!(range.len() % 3, 0);
            total += range.len();
        }
        assert_eq!(total, 15_000_000);
    }

    #[test]
    fn reject_unusable_camera_before_rendering_or_picking() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(512.));
        assert!(Camera::frame(&[], &[], None).is_none());
        assert!(Camera::frame(&[DVec3::NAN], &[], None).is_none());
        let points = [DVec3::ZERO, DVec3::Y];
        let broken = ad_domain::Face {
            vertices: [0, 1, 2].map(ad_domain::VertexId),
            slot: 0,
        };
        assert!(Camera::frame(&points, &[], Some(&[])).is_none());
        assert!(Camera::frame(&points, &[], Some(&[broken])).is_none());
        let mut c = Camera::frame(&[DVec3::ZERO, DVec3::X * 1e38], &[], None).unwrap();
        assert!(c.span.is_finite());
        for ortho in [false, true] {
            c.ortho = ortho;
            assert!(c.project(rect, &[]).is_none());
        }
        let mut c = Camera::default();
        assert!(c.project(Rect::NOTHING, &[]).is_none());
        c.pan.x = f32::INFINITY;
        assert!(c.project(rect, &[]).is_none());
        c.pan = Vec2::ZERO;
        c.zoom = 0.;
        assert!(c.project(rect, &[]).is_none());
        c.zoom = 1.;
        c.center = Vec3::splat(f32::MAX);
        assert!(c.project(rect, &[]).is_none());
    }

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
