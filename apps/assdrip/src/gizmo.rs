//! Placement gestures use the same camera and Layout as numeric entry.
use super::*;
use ad_project::edit::Placement;
use egui::{Pos2, Rect, Response};
use glam::{DMat4, DQuat, DVec3, EulerRot, Mat4};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Mode {
    #[default]
    Select,
    Move,
    Rotate,
    Scale,
}
#[derive(Default)]
pub struct Gizmo {
    pub mode: Mode,
    local: bool,
    drag: Option<Drag>,
}
impl Gizmo {
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    let g = &mut s.gizmo;
    if s.brushes.enabled() {
        g.mode = Mode::Select;
    }
    if !s.work.ready()
        || s.brushes.active()
        || s.matching.enabled
            && s.edit
                .as_ref()
                .is_some_and(|e| e.history.current.solved.is_some())
    {
        return;
    }
    let mut next = g.mode;
    let mut chosen = false;
    egui::Grid::new("transform-mode")
        .num_columns(2)
        .min_col_width(102.)
        .show(ui, |ui| {
            for (key, mode, label) in [
                (Key::Q, Mode::Select, "Q  Pick"),
                (Key::W, Mode::Move, "W  Move"),
                (Key::E, Mode::Rotate, "E  Rotate"),
                (Key::R, Mode::Scale, "R  Scale"),
            ] {
                if ui.selectable_label(next == mode, label).clicked()
                    || !ui.ctx().egui_wants_keyboard_input()
                        && ui.input(|k| k.modifiers.is_none() && k.key_pressed(key))
                {
                    next = mode;
                    chosen = true;
                }
                if matches!(mode, Mode::Move | Mode::Scale) {
                    ui.end_row();
                }
            }
        });
    if !g.active() && chosen {
        g.mode = next;
        s.brushes.reset_frame();
        s.dirty = true;
    }
    if g.mode != Mode::Select {
        if g.mode != Mode::Scale {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut g.local, false, "World");
                ui.selectable_value(&mut g.local, true, "Local");
            });
        }
        ui.weak("Drag a handle. Esc cancels. Alt-drag orbits.");
    }
}

fn rotation(p: Placement) -> DQuat {
    let [x, y, z] = p.degrees.map(f64::to_radians);
    DQuat::from_euler(EulerRot::XYZ, x, y, z)
}
#[derive(Clone, Copy)]
struct Target {
    original: Placement,
    part: Option<usize>,
    parent: DMat4,
    parent_rotation: DQuat,
    center: DVec3,
    // Source point that should remain fixed for whole-garment rotation/scale.
    anchor: DVec3,
}
impl Target {
    fn new(g: &scene::Garment, points: &[DVec3]) -> Self {
        let layout = &g.history.current;
        let world = layout.placement;
        let (original, parent, parent_rotation, center) = if let Some(i) = g.selected {
            let part = layout.parts[i];
            let faces = &g.draft.mesh.faces[g.draft.parts[i].faces.clone()];
            let idx = faces
                .iter()
                .flat_map(|f| f.vertices.iter().map(|v| v.0 as usize));
            let (lo, hi) = idx.map(|j| g.draft.mesh.positions[j]).fold(
                (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
                |(lo, hi), p| (lo.min(p), hi.max(p)),
            );
            let center = (lo + hi) * 0.5 + DVec3::from_array(part.translation_mm) * 0.001;
            let parent = world.matrix(DVec3::ZERO);
            (
                part,
                parent,
                rotation(world),
                parent.transform_point3(center),
            )
        } else {
            let (lo, hi) = points.iter().fold(
                (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
                |(lo, hi), &p| (lo.min(p), hi.max(p)),
            );
            (world, DMat4::IDENTITY, DQuat::IDENTITY, (lo + hi) * 0.5)
        };
        let anchor = world.matrix(DVec3::ZERO).inverse().transform_point3(center);
        Self {
            original,
            part: g.selected,
            parent,
            parent_rotation,
            center,
            anchor,
        }
    }
    fn axes(&self, local: bool) -> [DVec3; 3] {
        let basis = if local {
            self.parent_rotation * rotation(self.original)
        } else {
            DQuat::IDENTITY
        };
        [DVec3::X, DVec3::Y, DVec3::Z].map(|v| basis * v)
    }
    fn transform(&self, mode: Mode, axis: DVec3, value: f64) -> Placement {
        let mut next = self.original;
        match mode {
            Mode::Select => return next,
            Mode::Move => {
                let delta = self.parent.inverse().transform_vector3(axis * value);
                next.translation_mm =
                    (DVec3::from_array(next.translation_mm) + delta * 1000.).to_array();
                return next;
            }
            Mode::Rotate => {
                let q = DQuat::from_axis_angle(self.parent_rotation.inverse() * axis, value)
                    * rotation(next);
                let (x, y, z) = q.normalize().to_euler(EulerRot::XYZ);
                next.degrees = [x, y, z].map(f64::to_degrees);
            }
            Mode::Scale => next.scale = (next.scale * value).clamp(0.00001, 10000.),
        }
        if self.part.is_none() {
            let offset = self.center - next.matrix(DVec3::ZERO).transform_vector3(self.anchor);
            next.translation_mm = (offset * 1000.).to_array();
        }
        next
    }
}
#[derive(Clone, Copy)]
struct Handle {
    axis: DVec3,
    rate: Vec2,
    distance: f32,
}
struct Drag {
    mode: Mode,
    target: Target,
    start: Pos2,
    handle: Handle,
}
impl Drag {
    fn value(&self, pos: Pos2) -> f64 {
        let d = (pos - self.start).dot(self.handle.rate) as f64;
        if self.mode == Mode::Scale {
            d.clamp(-9., 9.).exp()
        } else {
            d
        }
    }
}

fn handle(
    p: &egui::Painter,
    rect: Rect,
    m: Mat4,
    target: Target,
    tool: &Gizmo,
    cursor: Pos2,
) -> Option<Handle> {
    let center = target.center.as_vec3();
    let clip = m * center.extend(1.);
    if clip.w <= 0. || clip.z < 0. || clip.z >= clip.w {
        return None;
    }
    let origin = screen(rect, m, center);
    let inverse = m.inverse();
    let radial =
        inverse.project_point3((clip.truncate() / clip.w) + glam::Vec3::X * (152. / rect.width()));
    let radius = radial.distance(center);
    if !radius.is_finite() || radius <= 0. {
        return None;
    }
    let project = |v: DVec3| screen(rect, m, center + v.as_vec3() * radius);
    let axes = target.axes(tool.local);
    let mut best: Option<Handle> = None;
    let mut test = |axis: DVec3, a: Pos2, b: Pos2, rate: Vec2| {
        let d = b - a;
        let foot = a + d * ((cursor - a).dot(d) / d.length_sq().max(1e-8)).clamp(0., 1.);
        let distance = cursor.distance(foot);
        if distance < 9. && best.is_none_or(|hit| distance < hit.distance) {
            best = Some(Handle {
                axis,
                rate,
                distance,
            });
        }
    };
    for (i, color) in [
        Color32::from_rgb(255, 97, 96),
        MINT,
        Color32::from_rgb(96, 156, 255),
    ]
    .into_iter()
    .enumerate()
    {
        let axis = axes[i];
        if tool.mode == Mode::Rotate {
            let at = |step: usize| {
                let (s, c) = (step as f64 * std::f64::consts::TAU / 80.).sin_cos();
                project(axes[(i + 1) % 3] * c + axes[(i + 2) % 3] * s)
            };
            for k in 0..80 {
                let (a, b) = (at(k), at(k + 1));
                p.line_segment([a, b], Stroke::new(2., color));
                let tangent = b - a;
                if tangent.length_sq() > 1. {
                    test(axis, a, b, tangent.normalized() / 76.);
                }
            }
        } else {
            let end = project(axis);
            let d = end - origin;
            if d.length() < 14. {
                continue;
            }
            let start = origin + d.normalized() * 7.;
            p.line_segment([start, end], Stroke::new(3., Color32::BLACK));
            let rate = if tool.mode == Mode::Scale {
                p.line_segment([start, end], Stroke::new(2., color));
                p.rect_filled(Rect::from_center_size(end, Vec2::splat(11.)), 1., color);
                d.normalized() / 100.
            } else {
                p.arrow(start, end - start, Stroke::new(2.5, color));
                d * (radius / d.length_sq())
            };
            test(axis, start, end, rate);
            p.text(
                end + d.normalized() * 13.,
                Align2::CENTER_CENTER,
                ["X", "Y", "Z"][i],
                FontId::monospace(13.),
                color,
            );
        }
    }
    p.circle_filled(origin, 4., Color32::WHITE);
    if tool.mode == Mode::Scale && cursor.distance(origin) < 10. {
        return Some(Handle {
            axis: DVec3::X,
            rate: Vec2::new(0.01, -0.01),
            distance: 0.,
        });
    }
    best
}

pub fn visible(s: &Scene) -> bool {
    s.gizmo.mode != Mode::Select
        && s.clip.is_none()
        && s.garment_visible
        && s.work.ready()
        && !s.brushes.enabled()
        && s.edit
            .as_ref()
            .is_some_and(|g| !s.matching.enabled || g.history.current.solved.is_none())
}
pub fn interact(s: &mut Scene, ui: &Ui, r: &Response, rect: Rect, c: &Camera) -> bool {
    let available = visible(s);
    let tool = &mut s.gizmo;
    if tool.mode == Mode::Select && !tool.active() {
        return false;
    }
    let Some(g) = &mut s.edit else {
        return false;
    };
    let (pos, start, down, alt, escape) = ui.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.press_origin(),
            i.pointer.primary_down(),
            i.modifiers.alt,
            i.key_pressed(Key::Escape) || (!i.focused && tool.active()),
        )
    });

    if !available || escape || pos.is_none() && tool.active() {
        if tool.drag.take().is_some() {
            g.history.cancel();
            s.garment_points = g.positions();
            s.dirty = true;
            return true;
        }
        if ui.input(|k| k.key_pressed(Key::Escape)) {
            tool.mode = Mode::Select;
        }
        return false;
    }
    let (proj, view) = c.matrices(rect);
    let p = ui.painter_at(rect);
    let target = Target::new(g, &s.garment_points);
    let cursor = start.or(pos).unwrap_or(Pos2::new(-1e6, -1e6));
    let selected = handle(&p, rect, proj * view, target, tool, cursor);
    if !tool.active()
        && !g.history.preview()
        && !alt
        && let Some(h) = selected
    {
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if r.drag_started_by(PointerButton::Primary) {
            g.history.begin();
            tool.drag = Some(Drag {
                mode: tool.mode,
                target,
                start: cursor,
                handle: h,
            });
        }
    }
    let Some(drag) = &tool.drag else {
        return false;
    };
    let pos = pos.unwrap_or(drag.start);
    let amount = drag.value(pos);
    let label = match drag.mode {
        Mode::Move => format!("{:.2} mm", amount * 1000.),
        Mode::Rotate => format!("{:.2}°", amount.to_degrees()),
        _ => format!("{amount:.4}×"),
    };
    p.text(
        pos + Vec2::new(12., -14.),
        Align2::LEFT_BOTTOM,
        label,
        FontId::monospace(15.),
        AMBER,
    );
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let noop = if drag.mode == Mode::Scale {
        amount == 1.
    } else {
        amount == 0.
    };
    if noop {
        g.history.cancel();
        if down {
            g.history.begin();
        } else {
            tool.drag = None;
        }
        s.garment_points = g.positions();
        s.dirty = true;
        return true;
    }
    let next = drag.target.transform(drag.mode, drag.handle.axis, amount);
    let mut layout = g.history.current.clone();
    if let Some(i) = drag.target.part {
        layout.parts[i] = next;
    } else {
        layout.placement = next;
    }
    layout.solved = None;
    if layout.valid(g.draft.parts.len()) {
        g.history.current = layout;
        s.garment_points = g.positions();
        s.dirty = true;
    }
    if !down {
        g.history.commit();
        tool.drag = None;
    }
    ui.ctx().request_repaint();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_project::storage::Directory;
    use egui::{Context, Event, RawInput};
    fn panel() -> Result<Scene> {
        Scene::import(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../internal_docs/examples/import/panel.obj"),
            None,
        )
    }
    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    fn frame(ctx: &Context, s: &mut Scene, c: &Camera, events: Vec<Event>, focused: bool) {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.));
        let input = RawInput {
            screen_rect: Some(rect),
            events,
            focused,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(rect.size(), egui::Sense::click_and_drag());
            interact(s, ui, &response, rect, c);
        });
        output.textures_delta.clear();
    }
    #[test]
    fn drag_is_one_undo_and_loss_of_focus_cancels_the_whole_gesture() -> Result<()> {
        for cancel in [false, true] {
            let ctx = Context::default();
            let mut s = panel()?;
            assert!(s.choose_part(1));
            s.gizmo.mode = Mode::Move;
            let initial = s.garment_points.clone();
            let mut c = s.camera();
            c.ortho = true;
            c.yaw = 0.;
            c.pitch = 0.;
            s.frame_selection(&mut c);
            let start = Pos2::new(340., 300.);
            let end = start + Vec2::new(36., 0.);
            frame(&ctx, &mut s, &c, vec![Event::PointerMoved(start)], true);
            frame(&ctx, &mut s, &c, vec![button(start, true)], true);
            frame(
                &ctx,
                &mut s,
                &c,
                vec![Event::PointerMoved(start + Vec2::X * 12.)],
                true,
            );
            frame(&ctx, &mut s, &c, vec![Event::PointerMoved(end)], true);
            assert!(s.gizmo.active());
            assert_ne!(s.garment_points, initial);
            assert_eq!(s.garment_points[..6], initial[..6]);
            assert!(s.snapshot().is_none());
            frame(&ctx, &mut s, &c, vec![button(end, false)], !cancel);
            assert!(!s.gizmo.active());
            let g = s.edit.as_mut().unwrap();
            if cancel {
                assert_eq!(g.history.revision.0, 0);
                assert_eq!(s.garment_points, initial);
            } else {
                assert_eq!(g.history.revision.0, 1);
                let mm = g.history.current.parts[1].translation_mm;
                assert!((mm[0] - 5.472).abs() < 0.001 && mm[1] == 0. && mm[2] == 0.);
                g.history.undo();
                assert_eq!(g.positions(), initial);
            }
        }
        Ok(())
    }
    #[test]
    fn numeric_and_handle_transforms_survive_save_with_nonuniform_parent() -> Result<()> {
        let mut s = panel()?;
        s.choose_part(1);
        let g = s.edit.as_mut().unwrap();
        let base = &mut g.history.current.placement;
        base.degrees = [0., 0., 90.];
        base.factors = [2., 0.7, 1.];
        let before = g.positions();
        let t = Target::new(g, &before);
        let m = t.transform(Mode::Move, t.axes(true)[0], 0.020);
        assert!((m.translation_mm[0] - 10.).abs() < 1e-8);
        g.history.current.parts[1] = m;
        let t = Target::new(g, &g.positions());
        g.history.current.parts[1] = t.transform(Mode::Rotate, DVec3::Z, 15f64.to_radians());
        let t = Target::new(g, &g.positions());
        g.history.current.parts[1] = t.transform(Mode::Scale, DVec3::X, 1.1);
        assert_eq!(before[..6], g.positions()[..6]);
        let temp = tempfile::tempdir()?;
        let path =
            Directory::create(&temp.path().join("Přezka"))?.save(&s.snapshot().unwrap(), false)?;
        let loaded = Scene::open(&path)?;
        let part = loaded.snapshot().unwrap().layout.parts[1];
        assert!((part.translation_mm[0] - 10.).abs() < 0.01);
        assert!((part.degrees[2] - 15.).abs() < 0.01);
        assert!((part.scale - 1.1).abs() < 1e-5);
        assert_eq!(before[..6], loaded.garment_points[..6]);
        Ok(())
    }
    #[test]
    fn whole_garment_pivot_stays_at_the_placed_center() -> Result<()> {
        let s = panel()?;
        let t = Target::new(s.edit.as_ref().unwrap(), s.points());
        for (mode, delta) in [(Mode::Scale, 1.1), (Mode::Rotate, 0.61)] {
            let updated = t.transform(mode, DVec3::X, delta);
            assert!(
                updated
                    .matrix(DVec3::ZERO)
                    .transform_point3(t.anchor)
                    .distance(t.center)
                    < 1e-9
            );
        }
        Ok(())
    }
}
