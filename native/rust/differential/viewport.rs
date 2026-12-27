//! Off-screen comparison of the two editor renderers on one DX12 device.
//! The caller injects this module and the fixture setters only in a scratch copy.

// Set private editor selections without simulating clicks. Keep the actual
// overlay gates, mesh lookup, material upload and shaders of both renderers.
macro_rules! viewport_fixture {
    (anchors) => {
        pub(super) fn pick_garment(s: &mut Scene) {
            let pick = Anchor {
                bary: DVec3::X,
                ..Default::default()
            };
            s.anchors.as_mut().unwrap().pending = Some(pick);
        }
        pub(super) fn review_original(s: &mut Scene) {
            let session = s.anchors.as_mut().unwrap();
            session.solution.as_mut().unwrap().before = true;
        }
    };
    (viewport) => {
        pub(super) fn split_uploads(renderer: &mut Renderer, triangles: u64) {
            renderer.vertices = VertexBuffers::new(52 * 3 * triangles);
        }
        pub(super) fn uploads(renderer: &Renderer) -> usize {
            renderer.vertices.buffers.len()
        }
        pub(super) fn upload_error(renderer: &Renderer) -> Option<KernelError> {
            renderer.upload_error
        }
    };
    (brushes) => {
        pub(super) fn pick_fixture(
            view: &View,
            scene: &Scene,
            pos: Pos2,
            radius: f64,
        ) -> Option<(Contact, f32, usize)> {
            view.hit(scene, pos, &scene.garment_points, radius)
        }

        impl Stroke {
            fn reference_marks(&self) -> std::collections::BTreeMap<usize, (f64, bool)> {
                self.samples
                    .iter()
                    .map(|s| (s.vertex as usize, (s.falloff, s.reflected != 0)))
                    .collect()
            }
        }

        pub(super) fn mark_stroke(s: &mut Scene) {
            let base = s.garment_points.clone();
            let faces = &s.garment().unwrap().faces;
            let hit = Contact {
                point: base[faces[0].vertices[0].0 as usize],
                ..Default::default()
            };
            let graph = Graph::new(faces, base.len()).unwrap();
            let mut samples = Vec::new();
            let g = s.edit.as_ref().unwrap();
            let frozen = g.history.current.frozen_mask(base.len());
            graph
                .frame(
                    (&base, faces),
                    &[],
                    Area::new([Some(hit), None], 1., [0.; 4], false),
                    Stamp::Mark,
                    &frozen,
                    &mut samples,
                )
                .unwrap();
            assert!(!samples.is_empty());
            s.brushes.stroke = Some(Stroke {
                graph: Ok(graph),
                panel: 0..faces.len(),
                normals: Vec::new(),
                start: Pos2::ZERO,
                hit,
                base,
                revision: g.history.revision,
                frozen,
                samples,
            });
        }

        pub(super) fn select_paint(s: &mut Scene, bone: usize) {
            s.brushes.tool = Tool::Paint;
            s.brushes.bone = bone;
        }

        pub(super) fn orbit_tool(s: &mut Scene, paint: bool, paused: bool) {
            s.brushes.tool = if paint { Tool::Paint } else { Tool::Orbit };
            s.brushes.paused_edit = paused;
        }

        pub(super) fn freeze_all(s: &mut Scene) {
            let g = s.edit.as_mut().unwrap();
            g.history
                .current
                .frozen
                .extend(0..g.draft.mesh.positions.len());
            s.brushes.tool = Tool::Freeze;
        }
    };
    (diagnostics) => {
        pub(super) fn mark_winding(s: &mut Scene) {
            let g = s.edit.as_ref().unwrap();
            let report = Report {
                reverse: (0..g.draft.mesh.faces.len() as u32).map(FaceId).collect(),
                ..Report::default()
            };
            let mut panel = Panel::new(g.history.revision, report);
            panel.preview = true;
            s.work.inspection = Some(panel);
        }
    };
    (mask) => {
        pub(super) fn hide_body(s: &mut Scene, partial: bool) {
            s.mask.preview = true;
            let faces = s.profile.as_ref().unwrap().body.faces.len();
            s.mask.hidden = vec![true; if partial { faces / 2 } else { faces }];
        }
    };
    (transfer_review) => {
        // The reference renderer asks for an attribute per corner.
        impl Review {
            pub fn attribute(&self, i: usize) -> [f32; 3] {
                let row = &self.map.rows[i];
                [-3., f32::from(row.indirect), f32::from(row.warning)]
            }
        }

        pub(super) fn mark_extended(s: &mut Scene) {
            let g = s.edit.as_ref().unwrap();
            let n = g.draft.mesh.positions.len();
            s.work.review = Some(Review {
                revision: g.history.revision,
                map: ReviewMap::assess(
                    n,
                    &[],
                    &(0..n).collect::<Vec<_>>(),
                    &[],
                    &[],
                    &BTreeMap::new(),
                    &Default::default(),
                )
                .unwrap()
                .0,
                visible: true,
                extended: Some((n, 0.1)),
            });
        }
    };
    (scan) => {
        pub(super) fn mark_contacts(s: &mut Scene) {
            // Mark every face in source order on the selected frame.
            // Both renderers receive the same complete viewport index.
            let indices: Vec<_> = (0..s.garment().unwrap().faces.len() as u32)
                .map(FaceId)
                .collect();
            assert!(indices.len() <= 8 * 1024 * 1024);
            let report = s.audit.last.as_mut().unwrap();
            let end = u32::try_from(indices.len()).unwrap();
            for (i, entry) in report.entries.iter_mut().enumerate() {
                entry.end = if i < s.index { 0 } else { end };
            }
            report.hits = indices;
            assert_eq!(report.crossings(s.index), Some(report.hits.as_slice()));
            for i in 0..report.entries.len() {
                if i != s.index {
                    assert_eq!(report.crossings(i), Some(&[][..]));
                }
            }
        }
    };
}
#[path = "orbit.rs"]
mod orbit;
#[path = "playback.rs"]
mod playback;
#[path = "pointer.rs"]
mod pointer;
use super::*;
use eframe::egui_wgpu::{RenderState, RendererOptions, ScreenDescriptor};
const DIM: u32 = 512;

fn reference_camera(c: &Camera) -> reference::Camera {
    reference::Camera {
        yaw: c.yaw,
        pitch: c.pitch,
        zoom: c.zoom,
        pan: c.pan,
        center: c.center,
        span: c.span,
        ortho: c.ortho,
    }
}

fn compare_projection() {
    use glam::{DVec3, Vec3};
    let mut lines = 0;
    for i in 0..4096 {
        let t = i as f32 * 0.053;
        let size = [
            Vec2::new(1024., 720.),
            Vec2::new(311.5, 800.),
            Vec2::splat(500.),
        ][i % 3];
        let rect = egui::Rect::from_min_size(egui::Pos2::new(7.5, 22.25), size);
        let c = Camera {
            yaw: [0., -0., std::f32::consts::PI, t, -t, t * 7., -t * 13.][i % 7],
            pitch: if i % 11 == 0 { 0. } else { t.sin() * 1.57 },
            zoom: [0.1, 0.75, 1., 2.5, 25.][i % 5],
            pan: Vec2::new(t.sin(), t.cos()) * 75.,
            center: Vec3::new(t.cos(), t.sin(), 0.13),
            span: [0.001, 0.5, 2., 1000.][i / 2 % 4],
            ortho: i % 2 == 0,
        };
        let points = [DVec3::Y, -DVec3::Y * f64::from(t.cos().abs()), DVec3::ZERO];
        let (p, v) = reference_camera(&c).matrices(rect);
        let m = p * v;
        let frame = c.project_with(rect, &points, &Default::default()).unwrap();
        let (projection, view, clip) = frame.matrices();
        let bits = |m: glam::Mat4| m.to_cols_array().map(f32::to_bits);
        assert_eq!(bits(p), bits(projection), "projection {i}");
        assert_eq!(bits(v), bits(view), "view {i}");
        assert_eq!(bits(m), bits(clip), "clip {i}");
        let mut grid = frame.lines().iter();
        let floor = points
            .iter()
            .map(|p| p.y as f32)
            .fold(f32::INFINITY, f32::min);
        let unit = c.span / 8.;
        for k in -12..=12 {
            for swap in [true, false] {
                let a = k as f32 * unit;
                let end = |b| {
                    if swap {
                        Vec3::new(a, floor, b)
                    } else {
                        Vec3::new(b, floor, a)
                    }
                };
                let (from, to) = (end(-12. * unit), end(12. * unit));
                if (m * from.extend(1.)).w > 0. && (m * to.extend(1.)).w > 0. {
                    let line = grid.next().unwrap();
                    assert_eq!(line.axis, u32::from(k == 0));
                    for (point, xy) in [(from, line.start), (to, line.end)] {
                        let q = reference::screen(rect, m, point);
                        assert_eq!(
                            [q.x, q.y].map(f32::to_bits),
                            xy.map(f32::to_bits),
                            "grid {i}/{k}"
                        );
                    }
                    lines += 1;
                }
            }
        }
        assert!(grid.next().is_none());
    }
    println!("4096 bitwise projections, views and clip matrices, {lines} identical grid segments");
}

fn compare_framing() {
    use ad_domain::{
        Face, VertexId,
        kernel::{topology::KernelError, viewport::frame},
    };
    use glam::DVec3;
    let check = |mut old: reference::Camera, mut current: Camera| {
        assert_eq!(
            old.center.to_array().map(f32::to_bits),
            current.center.to_array().map(f32::to_bits)
        );
        assert_eq!(old.span.to_bits(), current.span.to_bits());
        let bits = |m: glam::Mat4| m.to_cols_array().map(f32::to_bits);
        for ortho in [false, true] {
            old.ortho = ortho;
            current.ortho = ortho;
            for size in [Vec2::new(1024., 720.), Vec2::new(311.5, 800.)] {
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let (p, v) = old.matrices(rect);
                let m = p * v;
                if !p.is_finite()
                    || !v.is_finite()
                    || !m.is_finite()
                    || m.as_dmat4().determinant() == 0.
                {
                    assert!(
                        current
                            .project_with(rect, &[], &Default::default())
                            .is_none()
                    );
                    continue;
                }
                let (projection, view, clip) = current
                    .project_with(rect, &[], &Default::default())
                    .unwrap()
                    .matrices();
                assert_eq!(bits(p), bits(projection));
                assert_eq!(bits(v), bits(view));
                assert_eq!(bits(m), bits(clip));
            }
        }
    };
    let mut cases = 0;
    for n in [1, 2, 3, 5, 17, 127, 4097, 16_385] {
        for scale in [1e-10, 0.0007, 1., 1e5, 1e20] {
            let points = (0..n)
                .map(|i| {
                    let t = f64::from(i);
                    DVec3::new(t.sin(), t * 1.31, if i % 2 == 0 { -0. } else { 0. }) * scale
                })
                .collect::<Vec<_>>();
            for split in [0, 1, n / 2, n - 1, n] {
                let (a, b) = points.split_at(split as usize);
                check(
                    reference::Camera::frame(a.iter().chain(b)),
                    Camera::frame(a, b, None).unwrap(),
                );
                cases += 1;
            }
            let faces: Vec<_> = (0..n)
                .map(|i| Face {
                    vertices: [i, (3 * i + 1) % n, (7 * i + 2) % n].map(VertexId),
                    slot: 2,
                })
                .collect();
            for range in [0..1, n / 3..n, 0..n] {
                let part = &faces[range.start as usize..range.end as usize];
                check(
                    reference::Camera::frame(
                        part.iter()
                            .flat_map(|f| f.vertices.iter().map(|id| &points[id.0 as usize])),
                    ),
                    Camera::frame(&points, &[], Some(part)).unwrap(),
                );
                cases += 1;
            }
            assert!(matches!(
                frame(&points, &[], Some(&[])),
                Err(KernelError::Rejected)
            ));
            assert!(matches!(
                frame(&points[..points.len() - 1], &[], Some(&faces)),
                Err(KernelError::Rejected)
            ));
        }
    }
    println!("{cases} camera framings and projection guards checked, including isolated parts");
}

pub(super) fn run() {
    playback::compare();
    compare_framing();
    compare_projection();
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 32,
        ..Default::default()
    };
    if let WgpuSetup::CreateNew(config) = &mut options.wgpu_options.wgpu_setup {
        config.instance_descriptor.backends = wgpu::Backends::DX12;
    } else {
        panic!("expected standalone native adapter");
    }
    let config = &options.wgpu_options;
    let instance = pollster::block_on(config.wgpu_setup.new_instance());
    let rs = pollster::block_on(RenderState::create(
        config,
        &instance,
        None,
        RendererOptions {
            depth_stencil_format: Some(wgpu::TextureFormat::Depth32Float),
            ..Default::default()
        },
    ))
    .expect("DX12 init");
    let info = rs.adapter.get_info();
    println!(
        "adapter={} backend={:?} type={:?} target={:?}",
        info.name, info.backend, info.device_type, rs.target_format
    );
    assert_eq!(info.backend, wgpu::Backend::Dx12);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    let scope = rs.device.push_error_scope(wgpu::ErrorFilter::Validation);
    assert_eq!(rs.target_format, wgpu::TextureFormat::Rgba8Unorm);
    let mut check = Checks {
        reference: reference::Renderer::new(&rs),
        current: Renderer::new(&rs),
        rs,
        frames: 0,
        bytes: 0,
    };
    let mut args = std::env::args_os().skip(1);
    let fixtures = PathBuf::from(args.next().unwrap());
    pointer::compare(&fixtures);
    let mut s = Scene::open(&fixtures.join("fixed/manifest.json")).unwrap();
    orbit::compare(&fixtures, &s);
    assert_eq!(s.objects().count(), 2);
    let mut camera = s.camera();
    println!(
        "fixed initial body={} garment={}",
        s.body_points.len(),
        s.garment_points.len()
    );
    let first = check.compare("fixed", &s, &camera, false);
    s.materials_dirty = false;
    s.seek(30).unwrap();
    let moved = check.compare("fixed_frame30", &s, &camera, false);
    assert_changed("animation", &first, &moved);
    scan::preload(&mut s, None, &mut camera).unwrap();
    scan::mark_contacts(&mut s);
    let contacts = check.compare("fixed_contacts", &s, &camera, false);
    assert_changed("contacts", &moved, &contacts);
    s.audit = scan::Audit::default();
    s.view.opacity = 0.35;
    let translucent = check.compare("fixed_translucent", &s, &camera, false);
    assert_changed("transparency", &moved, &translucent);
    crate::viewport::split_uploads(&mut check.current, 2);
    let split = check.compare("fixed_split_buffers", &s, &camera, false);
    assert!(crate::viewport::uploads(&check.current) > 1);
    assert_eq!(different(&translucent, &split), 0);
    check.compare("fixed_split_wireframe", &s, &camera, true);
    crate::viewport::split_uploads(&mut check.current, 2047);
    s.view.opacity = 0.;
    let clear = check.compare("fixed_zero_body", &s, &camera, false);
    s.body_visible = false;
    let cloth = check.compare("fixed_cloth", &s, &camera, false);
    assert_eq!(different(&clear, &cloth), 0);
    s.body_visible = true;
    s.garment_visible = false;
    s.view.opacity = 1.;
    let body = check.compare("fixed_body", &s, &camera, false);
    assert_changed("isolate_body", &cloth, &body);
    let vest = fixtures.join("fixed/data/vest.obj");
    let mut mask_test = Scene::import(&vest, s.profile.clone()).unwrap();
    camera = mask_test.camera();
    let both = check.compare("vest_with_body", &mask_test, &camera, false);
    mask_test.materials_dirty = false;
    // A shorter preview mask must leave the rest of the body visible.
    mask::hide_body(&mut mask_test, true);
    check.compare("vest_mask_prefix", &mask_test, &camera, false);
    mask::hide_body(&mut mask_test, false);
    let hidden = check.compare("vest_masked", &mask_test, &camera, false);
    assert_changed("body mask", &both, &hidden);
    mask_test.body_visible = false;
    let without = check.compare("vest_no_body", &mask_test, &camera, false);
    assert_eq!(different(&hidden, &without), 0);
    // Alignment temporarily replaces both visibility toggles and the body mask.
    let mut alignment = Scene::import(&vest, s.profile.clone()).unwrap();
    alignment.body_visible = false;
    alignment.garment_visible = false;
    mask::hide_body(&mut alignment, false);
    let mut focus = camera.clone();
    crate::anchors::batch(&mut alignment, &mut focus, vec![], true).unwrap();
    let first = check.compare("align_cloth", &alignment, &camera, false);
    assert_eq!(different(&first, &without), 0);
    crate::anchors::pick_garment(&mut alignment);
    let second = check.compare("align_body", &alignment, &camera, false);
    assert_changed("anchor surface", &first, &second);
    alignment.anchors = None;
    let cloth = alignment.garment().unwrap().faces[0].vertices;
    let skin = alignment.profile.as_ref().unwrap().body.faces[0].vertices;
    let pairs = [0, 1, 2].map(|i| (cloth[i].0 as usize, skin[i].0 as usize));
    crate::anchors::batch(
        &mut alignment,
        &mut focus,
        pairs
            .into_iter()
            .map(|(g, b)| [g, b].map(ad_domain::kernel::align::SurfaceAnchor::vertex))
            .collect(),
        true,
    )
    .unwrap();
    let proposal = check.compare("align_proposal", &alignment, &camera, false);
    crate::anchors::review_original(&mut alignment);
    let original = check.compare("align_original", &alignment, &camera, false);
    assert_eq!(different(&original, &both), 0);
    assert_changed("anchor solution", &original, &proposal);

    // Use the fixture's actual fitted influences on the editable garment.
    let fitted = s.garment().unwrap();
    assert!(fitted.skin.bones >= 2);
    let garment = mask_test.edit.as_mut().unwrap();
    assert_eq!(fitted.positions.len(), garment.draft.mesh.positions.len());
    garment.history.current.solved = Some(ad_project::edit::Solved(std::sync::Arc::new(
        fitted.clone(),
    )));
    mask_test.seek(0).unwrap();
    let plain = check.compare("vest_fitted", &mask_test, &camera, false);
    brushes::select_paint(&mut mask_test, 0);
    let bone0 = check.compare("vest_paint_first", &mask_test, &camera, false);
    assert_changed("weight overlay", &plain, &bone0);
    brushes::select_paint(&mut mask_test, 1);
    let bone1 = check.compare("vest_paint_second", &mask_test, &camera, false);
    assert_changed("paint bone", &bone0, &bone1);
    brushes::mark_stroke(&mut mask_test);
    let stamp = check.compare("vest_paint_stroke", &mask_test, &camera, false);
    assert_changed("stroke overlay", &bone1, &stamp);

    let mut cases = vec![("panel", fixtures.join("import/panel.glb")), ("vest", vest)];
    if let Some(path) = args.next() {
        assert!(
            Scene::input(
                Path::new(&path),
                ad_domain::kernel::paths::OpenTarget::Scene
            )
            .unwrap()
            .garment(),
            "Expected a supported garment file"
        );
        cases.push(("additional", PathBuf::from(path)));
    }
    for (file, path) in cases {
        let mut scene = Scene::import(&path, None).unwrap();
        let draft = &scene.edit.as_ref().unwrap().draft;
        println!(
            "{} vertices={} triangles={} slots={} textures={} parts={}",
            file,
            draft.mesh.positions.len(),
            draft.mesh.faces.len(),
            draft.materials.len(),
            draft.textures.len(),
            draft.parts.len()
        );
        let parts = draft.parts.len();
        let part = draft
            .parts
            .iter()
            .enumerate()
            .max_by_key(|(_, p)| p.faces.len())
            .map(|(i, _)| i)
            .unwrap();
        camera = scene.camera();
        let textured = check.compare(file, &scene, &camera, false);
        scene.materials_dirty = false;
        if file == "panel" {
            // Numeric edits can reuse the same texture bindings. Returning
            // to the original colors must restore the original pixels.
            let draft = std::sync::Arc::get_mut(&mut scene.edit.as_mut().unwrap().draft).unwrap();
            let colors: Vec<_> = draft
                .materials
                .iter_mut()
                .map(|m| std::mem::replace(&mut m.color, [0.08, 0.21, 0.04]))
                .collect();
            let recolored = check.compare("panel_palette", &scene, &camera, false);
            assert_changed("material palette", &textured, &recolored);
            let draft = std::sync::Arc::get_mut(&mut scene.edit.as_mut().unwrap().draft).unwrap();
            for (mat, color) in draft.materials.iter_mut().zip(colors) {
                mat.color = color;
            }
            let restored = check.compare("panel_palette_restored", &scene, &camera, false);
            assert_eq!(different(&textured, &restored), 0);
        }
        let wired = check.compare(&format!("{file}_wire"), &scene, &camera, true);
        assert_changed("wire", &textured, &wired);
        scene.view.normals = true;
        let normals = check.compare(&format!("{file}_normals"), &scene, &camera, false);
        assert_changed("normals", &normals, &textured);
        scene.view.normals = false;
        if file == "panel" {
            transfer_review::mark_extended(&mut scene);
            let reviewed = check.compare("panel_review", &scene, &camera, false);
            assert_changed("weight review", &textured, &reviewed);
            let rows = &mut scene.work.review.as_mut().unwrap().map.rows;
            for row in rows.iter_mut().step_by(2) {
                row.indirect = 1;
                row.warning = 0;
            }
            let mixed = check.compare("panel_mixed_review", &scene, &camera, false);
            assert_changed("indirect weights", &reviewed, &mixed);
            // The winding diagnostic takes precedence over weight review.
            diagnostics::mark_winding(&mut scene);
            let winding = check.compare("panel_winding", &scene, &camera, false);
            assert_changed("winding", &mixed, &winding);
            scene.work.inspection = None;
            scene.work.review = None;
            brushes::freeze_all(&mut scene);
            let frozen = check.compare("panel_freeze", &scene, &camera, false);
            assert_changed("freeze", &textured, &frozen);
            scene.brushes.reset_frame();
            assert!(parts > 1, "expected multi-part public fixture");
        }
        if parts > 1 {
            scene.edit.as_mut().unwrap().selected = Some(part);
            scene.view.solo = true;
            let single = check.compare(&format!("{file}_part"), &scene, &camera, false);
            assert_changed("solo", &single, &textured);
            scene.view.solo = false;
        }
        let axis = (0..3)
            .max_by(|&a, &b| extent(&scene, a).total_cmp(&extent(&scene, b)))
            .unwrap();
        scene.view.axis = Some(axis);
        scene.view.offset_mm = camera.center[axis] as f64 * 1000.;
        let clipped = check.compare(&format!("{file}_section"), &scene, &camera, false);
        assert_changed("section", &clipped, &textured);
        if file == "panel" {
            check.material_recovery(&path, &textured);
        }
    }
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "GPU errors {error:?}");
    println!(
        "GPU PASS {} independent old+new frame pairs {} RGBA bytes compared. No validation errors.",
        check.frames, check.bytes
    );
}
fn extent(scene: &Scene, axis: usize) -> f64 {
    let (min, max) = scene
        .garment_points
        .iter()
        .map(|p| p[axis])
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        });
    max - min
}
fn different(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(p, q)| p != q)
        .count()
}
fn assert_changed(label: &str, a: &[u8], b: &[u8]) {
    let n = different(a, b);
    println!("  {label} changed {n} pixels");
    assert!(n > 0, "{label} unexpectedly inert");
}
struct Checks {
    reference: reference::Renderer,
    current: Renderer,
    rs: RenderState,
    frames: usize,
    bytes: usize,
}
impl Checks {
    fn material_recovery(&mut self, path: &Path, baseline: &[u8]) {
        let mut draft = ad_import::read(path).unwrap();
        let texture = draft.textures.len();
        // Deliberately exceed the importer's size bound after loading.
        draft.textures.push(image::RgbaImage::new(8193, 1));
        for mat in &mut draft.materials {
            mat.base = Some(texture);
        }
        let mut scene = Scene::from_draft(path, None, draft).unwrap();
        transfer_review::mark_extended(&mut scene);
        diagnostics::mark_winding(&mut scene);
        self.current.upload(&self.rs, &scene);
        assert!(matches!(
            viewport::upload_error(&self.current),
            Some(ad_domain::kernel::topology::KernelError::Rejected)
        ));
        // The frame loop compares these flags even after a failed upload.
        assert!(self.current.showing_transfer && self.current.showing_winding);
        assert!(!self.current.showing_hits);

        // A subsequent overlay change must rebuild the incomplete materials
        // even after the caller has cleared its dirty flag.
        scene.materials_dirty = false;
        scene.work.inspection = None;
        scene.work.review = None;
        let draft = std::sync::Arc::get_mut(&mut scene.edit.as_mut().unwrap().draft).unwrap();
        draft.textures[texture] = image::RgbaImage::from_fn(2049, 17, |x, y| {
            image::Rgba([x as u8, (y * 13) as u8, 217, 255])
        });
        self.current.upload(&self.rs, &scene);
        assert!(viewport::upload_error(&self.current).is_none());
        assert!(!self.current.showing_transfer && !self.current.showing_winding);
        scene.materials_dirty = true;
        let pixels = self.compare("panel_large_map", &scene, &scene.camera(), false);
        assert_changed("large texture", baseline, &pixels);
    }

    fn compare(&mut self, label: &str, s: &Scene, c: &Camera, wire: bool) -> Vec<u8> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(DIM as f32));
        let old = reference_camera(c).matrices(rect);
        let (p, v, _) = c
            .project_with(rect, &[], &Default::default())
            .unwrap()
            .matrices();
        self.reference.upload(&self.rs, s);
        let before = render(&self.rs, rect, |painter| {
            self.reference
                .draw(&self.rs, painter, rect, old, wire, &s.view)
        });
        self.current.upload(&self.rs, s);
        let after = render(&self.rs, rect, |painter| {
            self.current
                .draw(&self.rs, painter, rect, (p, v), wire, &s.view)
        });
        let n = different(&before, &after);
        let covered = after.chunks_exact(4).filter(|p| p[3] != 0).count();
        println!("{label} visible pixels={covered} RGBA mismatch pixels={n}");
        assert!(
            covered > 8 && covered < (DIM * DIM) as usize,
            "empty render {label}"
        );
        assert_eq!(n, 0, "different GPU output on {label}");
        self.frames += 1;
        self.bytes += after.len();
        after
    }
}
fn render(rs: &RenderState, rect: egui::Rect, draw: impl Fn(&egui::Painter)) -> Vec<u8> {
    let ctx = egui::Context::default();
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(rect),
            time: Some(0.),
            ..Default::default()
        },
        |ui| {
            draw(ui.painter());
        },
    );
    let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
    assert_eq!(
        jobs.iter()
            .filter(|j| matches!(j.primitive, egui::epaint::Primitive::Callback(_)))
            .count(),
        1,
        "missing custom draw callback"
    );
    let device = &rs.device;
    let queue = &rs.queue;
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("isolated readback"),
    });
    let screen = ScreenDescriptor {
        size_in_pixels: [DIM, DIM],
        pixels_per_point: output.pixels_per_point,
    };
    let size = wgpu::Extent3d {
        width: DIM,
        height: DIM,
        depth_or_array_layers: 1,
    };
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("isolated preview"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let color = texture(
        rs.target_format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let depth = texture(
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let dest = color.create_view(&Default::default());
    let z = depth.create_view(&Default::default());
    let mut renderer = rs.renderer.write();
    for (id, delta) in &output.textures_delta.set {
        for change in delta {
            renderer.update_texture(device, queue, *id, change);
        }
    }
    let additional = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
    {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("AssDrip viewport test"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dest,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &z,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("RGBA readback"),
        size: (DIM * DIM * 4) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(DIM * 4),
                rows_per_image: None,
            },
        },
        size,
    );
    let submitted = queue.submit(additional.into_iter().chain([encoder.finish()]));
    for id in &output.textures_delta.free {
        renderer.free_texture(id)
    }
    drop(renderer);
    let (tx, rx) = std::sync::mpsc::channel();
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submitted),
            timeout: Some(Duration::from_secs(30)),
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(15)).unwrap().unwrap();
    let image = slice.get_mapped_range().unwrap().to_vec();
    buffer.unmap();
    image
}
