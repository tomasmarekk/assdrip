//! Placement gestures use the same camera and Layout as numeric entry.
use super::*;
use ad_project::edit::Placement;
use egui::{Pos2, Rect, Response};
use glam::{DVec3, Mat4};

pub use ad_domain::kernel::gizmo::Mode;
use ad_domain::kernel::gizmo::{self as handles, Action};
#[derive(Default)]
pub struct Gizmo {
    pub mode: Mode,
    local: bool,
    drag: handles::Gesture,
    part: Option<usize>,
    // Retain the accepted frame until the gesture commits. Esc and errors
    // can restore it even if the kernel cannot process another request.
    original: Option<Vec<DVec3>>,
}
impl Gizmo {
    pub fn stage(&mut self, frame: &mut Vec<DVec3>, points: Vec<DVec3>) {
        self.original
            .get_or_insert(std::mem::replace(frame, points));
    }

    pub fn restore(&mut self, frame: &mut Vec<DVec3>) {
        if let Some(original) = self.original.take() {
            *frame = original;
        }
    }

    pub fn finish(&mut self) {
        self.original = None;
    }

    pub fn active(&self) -> bool {
        self.drag.mode != 0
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

fn target<'a>(g: &'a scene::Garment, points: &'a [DVec3]) -> handles::Target<'a> {
    let layout = &g.history.current;
    let mut input = handles::Target {
        world: Some(layout.placement.record()),
        ..Default::default()
    };
    if let Some(i) = g.selected {
        // A stale selection supplies no points. Blood can still cancel a
        // gesture before attempting to compute the missing panel's pivot.
        let mesh = &g.draft.mesh;
        if let Some(part) = layout.parts.get(i)
            && let Some(panel) = g.draft.parts.get(i)
            && let Some(faces) = mesh.faces.get(panel.faces.clone())
        {
            input.panel = Some(part.record());
            input.points = &mesh.positions;
            input.faces = faces;
        }
    } else {
        input.points = points;
    }
    input
}

fn paint(p: &egui::Painter, mode: Mode, paths: &[[f32; 2]], frame: &handles::HandleResult) {
    if frame.draw == 0 {
        return;
    }
    let stride = mode.path_len();
    for (i, color) in [
        Color32::from_rgb(255, 97, 96),
        MINT,
        Color32::from_rgb(96, 156, 255),
    ]
    .into_iter()
    .enumerate()
    {
        if frame.visible & (1 << i) == 0 {
            continue;
        }
        let path = &paths[i * stride..(i + 1) * stride];
        if mode == Mode::Rotate {
            for pair in path.windows(2) {
                p.line_segment([pair[0].into(), pair[1].into()], Stroke::new(2., color));
            }
        } else {
            let start = Pos2::from(path[0]);
            let end = Pos2::from(path[1]);
            p.line_segment([start, end], Stroke::new(3., Color32::BLACK));
            if mode == Mode::Scale {
                p.line_segment([start, end], Stroke::new(2., color));
                p.rect_filled(Rect::from_center_size(end, Vec2::splat(11.)), 1., color);
            } else {
                p.arrow(start, end - start, Stroke::new(2.5, color));
            }
            p.text(
                Pos2::from(path[2]),
                Align2::CENTER_CENTER,
                ["X", "Y", "Z"][i],
                FontId::monospace(13.),
                color,
            );
        }
    }
    p.circle_filled(Pos2::from(frame.origin), 4., Color32::WHITE);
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
pub(super) fn cancel(s: &mut Scene) {
    if !s.gizmo.active() {
        return;
    }
    s.gizmo.drag = handles::Gesture::default();
    if let Some(g) = &mut s.edit {
        g.history.cancel();
        s.gizmo.restore(&mut s.garment_points);
        s.dirty = true;
    }
}

fn unavailable(s: &mut Scene, p: &egui::Painter, rect: Rect) -> bool {
    cancel(s);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Placement handles unavailable",
        FontId::monospace(15.),
        AMBER,
    );
    true
}

pub fn interact(s: &mut Scene, ui: &Ui, r: &Response, rect: Rect, clip: Mat4) -> bool {
    let available = visible(s);
    let tool = &mut s.gizmo;
    if tool.mode == Mode::Select && !tool.active() {
        return false;
    }
    let Some(g) = &mut s.edit else {
        return false;
    };
    let (pos, start, down, alt, escape, focused) = ui.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.press_origin(),
            i.pointer.primary_down(),
            i.modifiers.alt,
            i.key_pressed(Key::Escape),
            i.focused,
        )
    });
    let p = ui.painter_at(rect);
    let mut target = target(g, &s.garment_points);
    let view = handles::HandleView {
        matrix: clip.to_cols_array(),
        blocked: (!available).into(),
        escape: escape.into(),
        unfocused: (!focused).into(),
        mid: rect.center().into(),
        size: rect.size().into(),
        cursor: start.or(pos).unwrap_or(Pos2::new(-1e6, -1e6)).into(),
        mode: tool.mode,
        position: pos.unwrap_or_default().into(),
        local: tool.local.into(),
        hover: r.hovered().into(),
        preview: g.history.preview().into(),
        alt: alt.into(),
        started: r.drag_started_by(PointerButton::Primary).into(),
        down: down.into(),
        present: pos.is_some().into(),
    };
    let mut buffer = [[0f32; 2]; 3 * 81];
    let paths = &mut buffer[..3 * tool.mode.path_len()];
    let Ok((action, frame)) = target.interact(&view, &mut tool.drag, paths) else {
        return unavailable(s, &p, rect);
    };
    paint(&p, tool.mode, paths, &frame);
    match action {
        Action::Idle => return false,
        Action::Select => {
            tool.mode = Mode::Select;
            return false;
        }
        Action::Cancel => {
            cancel(s);
            return true;
        }
        Action::Hover => {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            return false;
        }
        Action::Failed => return unavailable(s, &p, rect),
        _ => {}
    }
    if frame.begin != 0 {
        tool.finish();
        g.history.begin();
        tool.part = g.selected;
    }
    let amount = frame.amount;
    let pos = Pos2::from(frame.position);
    let label = match tool.drag.mode {
        1 => format!("{:.2} mm", amount * 1000.),
        2 => format!("{:.2}°", amount.to_degrees()),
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
    if matches!(action, Action::Restart | Action::Restore) {
        g.history.cancel();
        if action == Action::Restart {
            g.history.begin();
        } else {
            tool.drag.mode = 0;
        }
        tool.restore(&mut s.garment_points);
        s.dirty = true;
        return true;
    }
    let next = Placement {
        translation_mm: frame.next.mm,
        degrees: frame.next.angles,
        scale: frame.next.scale,
        factors: frame.next.factors,
    };
    let Ok(changed) = g.history.place(
        g.draft.parts.len(),
        tool.part,
        next,
        g.history.current.gap_mm,
        ad_project::edit::PlacementMode::Handle,
    ) else {
        return unavailable(s, &p, rect);
    };
    if changed {
        let Ok(points) = g.try_positions() else {
            return unavailable(s, &p, rect);
        };
        tool.stage(&mut s.garment_points, points);
        s.dirty = true;
    }
    if action == Action::Commit {
        g.history.commit();
        tool.finish();
        tool.drag.mode = 0;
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
                .join("../../../../tests/fixtures/import/panel.obj"),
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
            let (_, _, clip) = c.project(rect, &[]).unwrap().matrices();
            interact(s, ui, &response, rect, clip);
        });
        output.textures_delta.clear();
    }
    #[test]
    fn drag_is_one_undo_and_loss_of_focus_cancels_the_whole_gesture() -> Result<()> {
        for (cancel, lost) in [(false, false), (true, false), (true, true)] {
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
            if lost {
                frame(&ctx, &mut s, &c, vec![Event::PointerGone], true);
                frame(&ctx, &mut s, &c, vec![], true);
            } else {
                frame(&ctx, &mut s, &c, vec![button(end, false)], !cancel);
            }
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
                assert_eq!(g.try_positions().unwrap(), initial);
            }
        }
        Ok(())
    }
    #[test]
    fn frame_restoration_does_not_need_another_evaluation() {
        let mut tool = Gizmo::default();
        let mut points = vec![DVec3::NEG_Z; 17];
        let first = points.as_ptr();
        tool.stage(&mut points, vec![DVec3::X; 17]);
        tool.stage(&mut points, vec![DVec3::Y; 17]);
        tool.restore(&mut points);
        assert_eq!(points.as_ptr(), first);
        assert_eq!(points, [DVec3::NEG_Z; 17]);
        tool.stage(&mut points, vec![DVec3::Z; 17]);
        tool.finish();
        tool.restore(&mut points);
        assert_eq!(points, [DVec3::Z; 17]);
    }

    #[test]
    fn identity_or_rejected_drag_discards_the_entire_preview() -> Result<()> {
        for invalid in [None, Some(f32::NAN), Some(1e8)] {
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
            frame(&ctx, &mut s, &c, vec![Event::PointerMoved(end)], true);
            assert!(s.gizmo.active());
            assert_ne!(s.garment_points, initial);
            let release = if let Some(rate) = invalid {
                s.gizmo.drag.rate[0] = rate;
                end
            } else {
                start
            };
            frame(&ctx, &mut s, &c, vec![button(release, false)], true);
            assert!(!s.gizmo.active());
            let history = &s.edit.as_ref().unwrap().history;
            assert!(!history.preview());
            assert_eq!(history.revision.0, 0);
            assert_eq!(s.garment_points, initial);
        }
        Ok(())
    }

    fn basis(g: &scene::Garment, points: &[DVec3]) -> handles::Drag {
        let mut input = target(g, points);
        let view = handles::HandleView {
            mode: Mode::Move,
            ..Default::default()
        };
        input
            .interact(&view, &mut handles::Gesture::default(), &mut [[0.; 2]; 9])
            .unwrap();
        input.frame
    }

    fn transformed(target: handles::Drag, mode: Mode, axis: DVec3, travel: f32) -> Placement {
        let mut press = handles::Gesture {
            target,
            axis,
            rate: [1., 0.],
            mode: mode as u32,
            start: [0., 0.],
        };
        let view = handles::HandleView {
            mode,
            position: [travel, 0.],
            present: 1,
            ..Default::default()
        };
        let mut buffer = [[0.; 2]; 243];
        let (action, frame) = handles::Target {
            frame: target,
            ..Default::default()
        }
        .interact(&view, &mut press, &mut buffer[..mode.path_len() * 3])
        .unwrap();
        assert_eq!(action, Action::Commit);
        Placement {
            translation_mm: frame.next.mm,
            degrees: frame.next.angles,
            scale: frame.next.scale,
            factors: frame.next.factors,
        }
    }

    #[test]
    fn numeric_and_handle_transforms_survive_save_with_nonuniform_parent() -> Result<()> {
        let mut s = panel()?;
        s.choose_part(1);
        let g = s.edit.as_mut().unwrap();
        let base = &mut g.history.current.placement;
        base.degrees = [0., 0., 90.];
        base.factors = [2., 0.7, 1.];
        let before = g.try_positions().unwrap();
        let t = basis(g, &before);
        let m = transformed(t, Mode::Move, t.axes[0], 0.020);
        // The pointer dot product is f32. The original, exact f64 matrix
        // case is also covered directly in gizmo_drag_tests.blood.
        assert!((m.translation_mm[0] - 500. * f64::from(0.020f32)).abs() < 1e-8);
        g.history.current.parts[1] = m;
        let t = basis(g, &g.try_positions().unwrap());
        g.history.current.parts[1] = transformed(t, Mode::Rotate, DVec3::Z, 15f32.to_radians());
        let t = basis(g, &g.try_positions().unwrap());
        g.history.current.parts[1] = transformed(t, Mode::Scale, DVec3::X, 1.1f32.ln());
        assert_eq!(before[..6], g.try_positions().unwrap()[..6]);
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
        let t = basis(s.edit.as_ref().unwrap(), s.points());
        for (mode, delta) in [(Mode::Scale, 1.1f32.ln()), (Mode::Rotate, 0.61)] {
            let updated = transformed(t, mode, DVec3::X, delta);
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
