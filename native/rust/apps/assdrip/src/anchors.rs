//! Surface correspondences belong to one revision and stay out of project files.
//! Only the final placement is committed. A preview never alters saved points.
use super::*;
use ad_domain::{
    Face, Revision,
    kernel::align::{SurfaceAnchor as Anchor, place},
};
use ad_geometry::triangle;
use ad_project::edit::Placement;
use egui::{Pos2, Rect};
use glam::{DVec3, Mat4};

fn point(p: Anchor, faces: &[Face], points: &[DVec3]) -> DVec3 {
    let [a, b, c] = triangle(&faces[p.face.0 as usize], points);
    a * p.bary.x + b * p.bary.y + c * p.bary.z
}
struct Solution {
    placement: Placement,
    errors_mm: Vec<f64>,
    points: Vec<DVec3>,
    before: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Garment,
    Body,
    Review,
}
pub struct Session {
    revision: Revision,
    original: Camera,
    view: inspect::View,
    cameras: [Camera; 3],
    pairs: Vec<[Anchor; 2]>,
    pending: Option<Anchor>,
    solution: Option<Solution>,
    message: String,
}
impl Session {
    fn stage(&self) -> Stage {
        if self.solution.is_some() {
            Stage::Review
        } else if self.pending.is_some() {
            Stage::Body
        } else {
            Stage::Garment
        }
    }
    pub fn show_cloth(&self) -> bool {
        self.stage() != Stage::Body
    }
    pub fn show_body(&self) -> bool {
        self.stage() != Stage::Garment
    }
    pub fn preview(&self) -> Option<&[DVec3]> {
        self.solution
            .as_ref()
            .filter(|v| !v.before)
            .map(|v| v.points.as_slice())
    }
    fn change(&mut self, camera: &mut Camera, from: Stage) {
        self.cameras[from as usize] = camera.clone();
        *camera = self.cameras[self.stage() as usize].clone();
        self.message.clear();
    }
    fn solve(&mut self, s: &Scene, camera: &mut Camera) -> std::result::Result<(), &'static str> {
        let edit = s.edit.as_ref().unwrap();
        if self.pending.is_some()
            || self.solution.is_some()
            || edit.history.revision != self.revision
        {
            return Err("Finish the current pair or start a new alignment.");
        }
        let layout = &edit.history.current;
        let cloth = &edit.draft.mesh.faces;
        let skin = &s.profile.as_ref().unwrap().body.faces;
        let next = place(
            (&s.garment_points, cloth),
            (&s.body_points, skin),
            &mut self.pairs,
            layout.placement.record(),
        )?;
        let placement = Placement {
            degrees: next.angles,
            translation_mm: next.mm,
            scale: next.scale,
            factors: next.factors,
        };
        if !layout.valid_at(edit.draft.parts.len(), &placement) {
            return Err("The result exceeds placement limits. Check source units and point pairs.");
        }
        let points = layout
            .try_apply_at(
                &edit.draft.mesh,
                edit.draft.parts.iter().map(|p| p.faces.clone()),
                &placement,
            )
            .ok_or("Could not apply the proposed alignment.")?;
        let errors_mm = self
            .pairs
            .iter()
            .map(|&[g, b]| {
                point(g, cloth, &points).distance(point(b, skin, &s.body_points)) * 1000.
            })
            .collect();
        self.cameras[Stage::Review as usize] = Camera::frame(&points, &s.body_points, None)
            .ok_or("Could not frame the proposed alignment.")?;
        self.solution = Some(Solution {
            placement,
            points,
            errors_mm,
            before: false,
        });
        self.change(camera, Stage::Garment);
        Ok(())
    }
    fn back(&mut self, camera: &mut Camera) {
        let from = self.stage();
        if self.solution.take().is_none()
            && self.pending.take().is_none()
            && let Some([g, _]) = self.pairs.pop()
        {
            self.pending = Some(g);
        }
        self.change(camera, from);
    }
    fn pick(&mut self, s: &Scene, camera: &mut Camera, view: brushes::View, pos: Pos2) {
        let from = self.stage();
        let (faces, points) = match from {
            Stage::Review => return,
            Stage::Garment => (&s.garment().unwrap().faces, &s.garment_points),
            Stage::Body => (&s.profile.as_ref().unwrap().body.faces, &s.body_points),
        };
        let Some((face, bary)) = view.pointer(pos).anchor(points, faces) else {
            self.message = "Missed the surface. Click the mesh to place a point.".into();
            return;
        };
        let anchor = Anchor {
            face,
            bary,
            ..Default::default()
        };
        if let Some(g) = self.pending.take() {
            self.pairs.push([g, anchor]);
        } else {
            self.pending = Some(anchor);
        }
        self.change(camera, from);
    }
}

fn available(s: &Scene) -> bool {
    s.anchors.is_none()
        && s.profile.is_some()
        && s.clip.is_none()
        && s.work.ready()
        && !s.gizmo.active()
        && !s.brushes.active()
        && s.edit
            .as_ref()
            .is_some_and(|g| g.history.current.solved.is_none() && !g.history.preview())
}

fn activate(s: &mut Scene) {
    s.dirty = true;
    s.brushes.reset_frame();
    s.gizmo.mode = gizmo::Mode::Select;
}

fn start(s: &mut Scene, camera: &mut Camera) -> Session {
    let front = |points: &[DVec3]| Camera {
        ortho: true,
        pitch: 0.,
        yaw: 0.,
        ..Camera::frame(points, &[], None).unwrap_or_default()
    };
    let cameras = [
        front(&s.garment_points),
        front(&s.body_points),
        Camera::default(),
    ];
    let original = std::mem::replace(camera, cameras[0].clone());
    Session {
        view: std::mem::take(&mut s.view),
        original,
        cameras,
        revision: s.edit.as_ref().unwrap().history.revision,
        pairs: vec![],
        pending: None,
        solution: None,
        message: String::new(),
    }
}
pub fn button(ui: &mut Ui, s: &mut Scene, camera: &mut Camera) {
    if available(s)
        && ui
            .button("Align by points…")
            .on_hover_text("Match three or more pairs on the entire garment and body")
            .clicked()
    {
        activate(s);
        s.anchors = Some(start(s, camera));
    }
}
fn finish(s: &mut Scene, a: Session, camera: &mut Camera, accept: bool) {
    s.view = a.view;
    s.dirty = true;
    let g = s.edit.as_mut().unwrap();
    if accept
        && g.history.revision == a.revision
        && !g.history.preview()
        && let Some(r) = a.solution
    {
        g.history.begin();
        g.history.current.placement = r.placement;
        g.history.commit();
        s.garment_points = r.points;
        *camera = s.camera();
    } else {
        *camera = a.original;
    }
}
pub fn batch(
    s: &mut Scene,
    camera: &mut Camera,
    pairs: Vec<[Anchor; 2]>,
    preview: bool,
) -> std::result::Result<(), &'static str> {
    if !available(s) {
        return Err("Select a body and an unfitted garment first.");
    }
    let mut a = start(s, camera);
    a.pairs = pairs;
    if !a.pairs.is_empty() {
        if let Err(e) = a.solve(s, camera) {
            // A missing vertex rejects the command before entering alignment.
            if a.pairs.as_flattened().iter().any(|p| p.face.0 == u32::MAX) {
                s.view = a.view;
                *camera = a.original;
            } else {
                activate(s);
                finish(s, a, camera, false);
            }
            return Err(e);
        }
        let r = a.solution.as_ref().unwrap();
        println!(
            "Scale {:.7} · translation {:.3?} mm · rotation {:.3?}° · residuals {:.3?} mm",
            r.placement.scale, r.placement.translation_mm, r.placement.degrees, r.errors_mm
        );
    }
    activate(s);
    if preview {
        s.anchors = Some(a);
    } else {
        finish(s, a, camera, true);
    }
    Ok(())
}
pub fn controls(ui: &mut Ui, s: &mut Scene, camera: &mut Camera) {
    let mut a = s.anchors.take().unwrap();
    let mut cancel = ui.input(|i| i.key_pressed(Key::Escape))
        || s.edit.as_ref().unwrap().history.revision != a.revision;
    let mut accept = false;
    caption(ui, "ALIGN BY POINTS");
    let n = a.pairs.len();
    let mut back = false;
    if let Some(r) = &mut a.solution {
        ui.heading("Review placement");
        ui.label(format!("Scale {:.5}×", r.placement.scale));
        let rms = (r.errors_mm.iter().map(|x| x * x).sum::<f64>() / n as f64).sqrt();
        ui.label(format!("RMS error {rms:.2} mm"));
        if ui.checkbox(&mut r.before, "Before").changed() {
            *camera = if r.before {
                s.camera()
            } else {
                a.cameras[Stage::Review as usize].clone()
            };
            s.dirty = true;
        }
        ui.horizontal(|ui| {
            accept = ui
                .add_enabled(!r.before, egui::Button::new("Accept"))
                .clicked();
            back = ui.button("Edit pairs").clicked();
        });
        ui.weak("Orange cloth points should meet the teal body points. Check both sides before accepting.");
    } else {
        let body = a.pending.is_some();
        let name = if body { "Body" } else { "Garment" };
        ui.heading(format!("{name} point {}", n + 1));
        ui.label(if body {
            "Click the matching location on the body."
        } else {
            "Click a point on the garment. Start with both shoulders and the middle of the hem."
        });
        ui.weak(
            "Each surface keeps its own view. Drag to orbit, scroll to zoom, middle-drag to pan.",
        );
        ui.add_space(6.);
        ui.label(format!("{n} complete pairs  /  3 required"));
        ui.horizontal_wrapped(|ui| {
            back = ui
                .add_enabled(n > 0 || body, egui::Button::new("Undo point"))
                .clicked();
            if ui
                .add_enabled(n >= 3 && !body, egui::Button::new("Preview alignment"))
                .clicked()
            {
                if let Err(e) = a.solve(s, camera) {
                    a.message = e.into();
                }
                s.dirty = true;
            }
        });
    }
    if back {
        a.back(camera);
        s.dirty = true;
    }
    if !a.message.is_empty() {
        ui.colored_label(AMBER, &a.message);
    }
    cancel |= ui.button("Cancel    Esc").clicked();
    section(ui);
    let mut remove = None;
    egui::Grid::new("pair-list")
        .spacing([8., 6.])
        .show(ui, |ui| {
            ui.weak("Pair");
            ui.colored_label(AMBER, "Cloth");
            ui.colored_label(MINT, "Body");
            ui.weak(if a.solution.is_some() { "mm" } else { "" });
            ui.end_row();
            for (i, &[g, b]) in a.pairs.iter().enumerate() {
                ui.monospace(format!("{:02}", i + 1));
                ui.monospace(format!("F{}", g.face.0));
                ui.monospace(format!("F{}", b.face.0));
                if let Some(r) = &a.solution {
                    ui.monospace(format!("{:.2}", r.errors_mm[i]));
                } else if ui.small_button("×").on_hover_text("Remove pair").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        a.pairs.remove(i);
    }
    if cancel || accept {
        finish(s, a, camera, accept && !cancel);
    } else {
        s.anchors = Some(a);
    }
}

pub fn interact(
    s: &mut Scene,
    ui: &Ui,
    response: &egui::Response,
    rect: Rect,
    m: Mat4,
    camera: &mut Camera,
) {
    let mut a = s.anchors.take().unwrap();
    let p = ui.painter_at(rect);
    let marker = |i: usize, point: DVec3, color: Color32| {
        let pos = screen(rect, m, point.as_vec3());
        p.circle_filled(pos, 10., color);
        p.circle_stroke(pos, 10., Stroke::new(1.5, CANVAS));
        p.text(
            pos,
            Align2::CENTER_CENTER,
            (i + 1).to_string(),
            FontId::monospace(12.),
            CANVAS,
        );
    };
    let cloth = &s.garment().unwrap().faces;
    let body = &s.profile.as_ref().unwrap().body.faces;
    let points = a.preview().unwrap_or(&s.garment_points);
    for (i, &[g, b]) in a.pairs.iter().enumerate() {
        let x = point(g, cloth, points);
        let y = point(b, body, &s.body_points);
        if a.solution.is_some() {
            p.line_segment(
                [screen(rect, m, x.as_vec3()), screen(rect, m, y.as_vec3())],
                Stroke::new(1.5, AMBER),
            );
        }
        if a.show_cloth() {
            marker(i, x, AMBER);
        }
        if a.show_body() {
            marker(i, y, MINT);
        }
    }
    let stage = a.stage();
    let label = match stage {
        Stage::Garment => "Pick on garment",
        Stage::Body => "Match on body",
        Stage::Review => "Review entire garment",
    };
    p.text(
        rect.center_bottom() - Vec2::new(0., 18.),
        Align2::CENTER_BOTTOM,
        label,
        FontId::proportional(15.),
        if stage == Stage::Body { MINT } else { AMBER },
    );
    if stage != Stage::Review {
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if response.clicked_by(PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            a.pick(s, camera, brushes::View { rect, m }, pos);
            s.dirty = true;
            ui.ctx().request_repaint();
        }
    }
    s.anchors = Some(a);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_geometry::align::Alignment;
    use glam::DQuat;
    use std::sync::Arc;
    fn scene() -> Result<Scene> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = ad_interchange::load_profile(&root.join("profile.json"))?;
        Scene::import(&root.join("vest.obj"), Some(Arc::new(p)))
    }
    fn select(s: &Scene, a: &mut Session, c: &mut Camera, x: f64, y: f64) {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(720., 640.));
        let (p, v) = c.matrices(rect);
        let m = p * v;
        let pos = screen(rect, m, DVec3::new(x, y, 0.2).as_vec3());
        a.pick(s, c, brushes::View { rect, m }, pos);
        assert!(a.message.is_empty(), "{}", a.message);
    }
    #[test]
    fn unknown_vertices_keep_tools_and_report_the_first_missing_surface() -> Result<()> {
        let mut s = scene()?;
        s.gizmo.mode = gizmo::Mode::Rotate;
        s.dirty = false;
        s.view.axis = Some(1);
        let mut camera = s.camera();
        camera.yaw = 0.712;
        let cloth = Anchor::vertex(s.garment().unwrap().faces[0].vertices[0].0 as usize);
        let skin = Anchor::vertex(s.profile.as_ref().unwrap().body.faces[0].vertices[0].0 as usize);
        let missing = Anchor::vertex(usize::MAX);
        for (pairs, message) in [
            (
                vec![[cloth, missing], [missing, skin]],
                "Unknown body vertex",
            ),
            (vec![[missing, missing]], "Unknown garment vertex"),
        ] {
            assert_eq!(batch(&mut s, &mut camera, pairs, true), Err(message));
            assert_eq!(camera.yaw, 0.712);
            assert_eq!(s.view.axis, Some(1));
            assert!(!s.dirty && s.anchors.is_none() && s.gizmo.mode == gizmo::Mode::Rotate);
        }
        let few = vec![[cloth, skin]];
        assert_eq!(
            batch(&mut s, &mut camera, few, false),
            Err("Pick three or more pairs.")
        );
        assert!(s.dirty && s.anchors.is_none() && s.gizmo.mode == gizmo::Mode::Select);
        assert_eq!(s.view.axis, Some(1));
        assert_eq!(camera.yaw, 0.712);
        Ok(())
    }

    #[test]
    fn alternating_surface_picks_review_cancel_accept_undo_and_stale_result() -> Result<()> {
        for action in ["cancel", "accept", "stale"] {
            let mut s = scene()?;
            s.view.axis = Some(0);
            let mut c = s.camera();
            let saved = c.clone();
            let old = s.snapshot().unwrap();
            let original = s.garment_points.clone();
            let mut a = start(&mut s, &mut c);
            assert!(s.view.axis.is_none());
            for (x, y) in [(-0.109, 1.39), (0.109, 1.39), (0.012, 0.99)] {
                assert!(a.show_cloth() && !a.show_body());
                select(&s, &mut a, &mut c, x, y);
                let pick = a.pending.unwrap();
                assert!(pick.bary.min_element() > 0.);
                let hit = point(pick, &s.garment().unwrap().faces, &original);
                assert!((hit.x - x).abs() < 1e-6 && (hit.y - y).abs() < 1e-6);
                assert!(a.show_body() && !a.show_cloth());
                select(&s, &mut a, &mut c, x * 0.9, y + 0.03);
            }
            a.back(&mut c);
            assert_eq!(a.pairs.len(), 2);
            assert!(a.solve(&s, &mut c).is_err());
            select(&s, &mut a, &mut c, 0.012 * 0.9, 1.02);
            a.solve(&s, &mut c).unwrap();
            let proposed = a.preview().unwrap().to_vec();
            assert_ne!(proposed, original);
            a.solution.as_mut().unwrap().before = true;
            assert!(a.preview().is_none());
            a.back(&mut c);
            assert!(a.pending.is_none());
            assert_eq!(a.pairs.len(), 3);
            a.solve(&s, &mut c).unwrap();
            assert_eq!(s.snapshot().unwrap().layout, old.layout);
            assert_eq!(s.garment_points, original);
            if action == "stale" {
                s.edit.as_mut().unwrap().history.revision.0 += 1;
            }
            finish(&mut s, a, &mut c, action != "cancel");
            assert_eq!(s.view.axis, Some(0));
            if action == "accept" {
                assert_eq!(s.garment_points, proposed);
                let g = s.edit.as_mut().unwrap();
                assert_eq!(g.history.revision.0, 1);
                assert_eq!(g.try_positions().unwrap(), proposed);
                g.history.undo();
                assert_eq!(g.try_positions().unwrap(), original);
                g.history.redo();
                assert_eq!(g.try_positions().unwrap(), proposed);
            } else {
                assert_eq!(s.garment_points, original);
                assert_eq!(s.snapshot().unwrap().layout, old.layout);
                assert_eq!(c.center, saved.center);
                assert_eq!(c.yaw, saved.yaw);
                assert_eq!(c.span, saved.span);
            }
        }
        Ok(())
    }
    #[test]
    fn preexisting_rotation_translation_and_axis_scale_compose_in_world_space() {
        let base = Placement {
            degrees: [34., 27., -110.],
            scale: 0.01,
            translation_mm: [200., -50., 2.],
            factors: [1.1, 0.9, 1.7],
        };
        let change = Alignment {
            rotation: DQuat::from_rotation_y(1.02),
            translation: DVec3::new(0.1, 0.3, -0.05),
            scale: 1.75,
        };
        let faces = [Face {
            vertices: [0, 1, 2].map(ad_domain::VertexId),
            slot: 0,
        }];
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let mut picks = DVec3::AXES.map(|bary| {
            [Anchor {
                bary,
                ..Default::default()
            }; 2]
        });
        let next = place(
            (&points, &faces),
            (&points.map(|p| change.apply(p)), &faces),
            &mut picks,
            base.record(),
        )
        .unwrap();
        let next = Placement {
            degrees: next.angles,
            translation_mm: next.mm,
            scale: next.scale,
            factors: next.factors,
        };
        for p in [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z] {
            let expected = change.apply(base.matrix(DVec3::ZERO).transform_point3(p));
            assert!(
                next.matrix(DVec3::ZERO)
                    .transform_point3(p)
                    .distance(expected)
                    < 1e-12
            );
        }
        assert_eq!(next.factors, base.factors);
    }
}
