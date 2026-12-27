//! Compare complete desktop pointer queries against the original
//! projection, ray, section, visibility and barycentric code. No window.
use super::reference_camera;
use crate::{Scene, brushes, mask, viewport::Camera};
use ad_domain::{Face, VertexId};
use eframe::egui::{Pos2, Rect, Vec2};
use glam::{DVec3, Mat4};
use std::{path::Path, sync::Arc};

// Extracted from the trusted Rust reference only in the scratch runner.
include!("reference_pointer.rs");

#[derive(Default)]
struct Counts {
    queries: usize,
    brushes: usize,
    anchors: [usize; 2],
    clamps: [bool; 2],
}

impl Counts {
    fn check(
        &mut self,
        s: &Scene,
        c: &Camera,
        rect: Rect,
        pos: Pos2,
        radius: f64,
    ) -> Option<usize> {
        let case = self.queries;
        self.queries += 1;
        let (p, v) = reference_camera(c).matrices(rect);
        let old = View { rect, m: p * v };
        let (_, _, m) = c
            .project_with(rect, &[], &Default::default())
            .unwrap()
            .matrices();
        let new = brushes::View { rect, m };
        let bits = |v: DVec3| v.to_array().map(f64::to_bits);
        let expected = old.hit(s, pos, &s.garment_points).map(|h| {
            (
                h.face,
                bits(h.point),
                bits(h.normal),
                h.depth.to_bits(),
                old.cursor(h, pos, radius).to_bits(),
                nearest_vertex(s, h),
            )
        });
        let actual = brushes::pick_fixture(&new, s, pos, radius).map(|(h, r, vertex)| {
            (
                h.face,
                bits(h.point),
                bits(h.normal),
                h.depth.to_bits(),
                r.to_bits(),
                vertex,
            )
        });
        assert_eq!(expected, actual, "brush {case}");
        if let Some((_, _, _, _, pixels, _)) = expected {
            self.brushes += 1;
            self.clamps[0] |= pixels == 2f32.to_bits();
            self.clamps[1] |= pixels == 2000f32.to_bits();
        }

        // The anchor tool selects either surface independently of masks,
        // part isolation and the occluding body used by the brush.
        let ray = old.world(pos, 0.);
        for (i, (faces, points)) in [
            (&s.garment().unwrap().faces, &s.garment_points),
            (&s.profile.as_ref().unwrap().body.faces, &s.body_points),
        ]
        .into_iter()
        .enumerate()
        {
            let expected = brush::pick(faces, points, ray, old.world(pos, 0.95) - ray).map(|h| {
                (
                    h.face,
                    bits(project(triangle(&faces[h.face], points), h.point)),
                )
            });
            let actual = new
                .pointer(pos)
                .anchor(points, faces)
                .map(|(id, bary)| (id.0 as usize, bits(bary)));
            assert_eq!(expected, actual, "anchor {case}/{i}");
            self.anchors[i] += usize::from(expected.is_some());
        }
        expected.map(|h| h.0)
    }
}

// Layers progress from back to front. The final duplicate tests the strict
// depth tie after more than 64 progressively nearer intersections.
fn layers(faces: &mut Vec<Face>, points: &mut Vec<DVec3>) {
    faces.clear();
    points.clear();
    for i in 0..97 {
        let z = (f64::from(i) - 96.) * 0.001;
        let j = 3 * i;
        let ids = if i % 2 == 0 {
            [j, j + 1, j + 2]
        } else {
            [j, j + 2, j + 1]
        };
        faces.push(Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        points.extend([
            DVec3::new(-1., -1., z),
            DVec3::new(1., -1., z),
            DVec3::new(0., 1., z),
        ]);
    }
    faces.push(faces[96].clone());
}

pub(super) fn compare(fixtures: &Path) {
    let dir = fixtures.join("fixed/data");
    let profile = ad_interchange::load_profile(&dir.join("profile.json")).unwrap();
    let mut scene = Scene::import(&dir.join("vest.obj"), Some(Arc::new(profile))).unwrap();
    let mut counts = Counts::default();
    let rect = Rect::from_min_size(Pos2::new(7.5, 23.25), Vec2::new(621.5, 503.));
    let mut camera = scene.camera();
    for ortho in [false, true] {
        camera.ortho = ortho;
        for i in 0..289 {
            let pos = rect.center() + Vec2::new((i % 17) as f32 - 8., (i / 17) as f32 - 8.) * 19.;
            counts.check(&scene, &camera, rect, pos, 0.02);
        }
    }
    assert!(counts.brushes > 0 && counts.anchors.iter().all(|n| *n > 0));

    let garment = scene.edit.as_mut().unwrap();
    let draft = Arc::get_mut(&mut garment.draft).unwrap();
    layers(&mut draft.mesh.faces, &mut scene.garment_points);
    draft.parts[0].faces = 11..82;
    garment.selected = Some(0);
    let body = &mut Arc::get_mut(scene.profile.as_mut().unwrap()).unwrap().body;
    layers(&mut body.faces, &mut scene.body_points);
    let base = scene.body_points.clone();
    for ortho in [false, true] {
        let mut c = Camera {
            ortho,
            yaw: 0.,
            pitch: 0.,
            span: 2.,
            ..Camera::default()
        };
        let center = rect.center();
        scene.view = Default::default();
        scene.mask = Default::default();
        scene.body_visible = true;
        for dz in [0.999e-6, 1e-6, 1.001e-6] {
            for (p, q) in scene.body_points.iter_mut().zip(&base) {
                p.z = q.z + dz;
            }
            let hit = counts.check(&scene, &c, rect, center, 0.02);
            // At exactly one micrometre, compare the original floating-point
            // calculation rather than imposing a mathematical tie.
            if dz < 1e-6 {
                assert_eq!(hit, Some(96));
            }
            if dz > 1e-6 {
                assert_eq!(hit, None);
            }
        }
        // The section passes through the foremost cloth triangle. It
        // removes the body blocker without removing that boundary hit.
        scene.view.axis = Some(2);
        scene.view.flip = true;
        assert_eq!(counts.check(&scene, &c, rect, center, 0.02), Some(96));
        scene.view = Default::default();
        mask::hide_body(&mut scene, true);
        assert_eq!(counts.check(&scene, &c, rect, center, 0.001), None);
        mask::hide_body(&mut scene, false);
        assert_eq!(counts.check(&scene, &c, rect, center, 0.001), Some(96));
        let close = Camera {
            span: 0.1,
            zoom: 25.,
            ..c.clone()
        };
        assert_eq!(counts.check(&scene, &close, rect, center, 0.25), Some(96));
        assert_eq!(counts.clamps, [true; 2]);
        scene.view.solo = true;
        assert_eq!(counts.check(&scene, &c, rect, center, 0.25), Some(81));
        for i in 0..1024 {
            let t = i as f32 * 0.042;
            c.yaw = t.sin() * 0.8;
            c.pitch = t.cos() * 0.42;
            c.zoom = [0.1, 1., 2., 25.][i % 4];
            c.pan = Vec2::new(t.cos(), t.sin()) * 15.;
            scene.view.axis = [None, Some(0), Some(1), Some(2)][i / 4 % 4];
            scene.view.flip = i % 3 == 0;
            scene.view.solo = i % 5 < 2;
            scene.view.offset_mm = [-15., 0., 0.001, 1.][i / 7 % 4];
            scene.view.opacity = if i % 7 == 0 { 0. } else { 0.4 };
            scene.body_visible = i % 11 != 0;
            match i / 5 % 3 {
                0 => scene.mask = Default::default(),
                n => mask::hide_body(&mut scene, n == 1),
            }
            let pos = center + Vec2::new((t * 3.).cos(), (t * 7.).sin()) * 83.;
            counts.check(&scene, &c, rect, pos, [0.001, 0.02, 0.25][i % 3]);
        }
    }
    println!(
        "{} pointer queries, {} brush hits, {:?} garment/body anchors matched bitwise",
        counts.queries, counts.brushes, counts.anchors
    );
}
