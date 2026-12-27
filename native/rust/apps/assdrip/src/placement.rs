use super::*;
use ad_domain::kernel::history::{self, PlacementEvent};
use glam::DVec3;
pub fn dimensions(points: &[DVec3]) -> String {
    let (lo, hi) = points.iter().fold(
        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
        |(lo, hi), &p| (lo.min(p), hi.max(p)),
    );
    let [x, y, z] = ((hi - lo) * 1000.).to_array();
    format!("{x:.1} × {y:.1} × {z:.1} mm")
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    if !s.work.ready() {
        ui.weak("Finish the current fit or review its preview before changing placement.");
        return;
    }
    gizmo::controls(ui, s);
    let edit = s.edit.as_mut().unwrap();
    let d = &edit.draft;
    ui.weak(dimensions(&s.garment_points));
    ui.collapsing(
        format!(
            "{} parts   /   {} materials",
            d.parts.len(),
            d.materials.len()
        ),
        |ui| {
            for m in &d.materials {
                ui.label(format!(
                    "{}   ·   {} maps",
                    m.name,
                    [m.base, m.normal, m.orm].into_iter().flatten().count()
                ));
            }
            for warning in &d.warnings {
                ui.colored_label(AMBER, warning);
            }
        },
    );
    section(ui);
    caption(ui, "PLACEMENT");
    let selected = edit.selected;
    egui::ComboBox::from_id_salt("target")
        .width(ui.available_width())
        .selected_text(edit.selected.map_or("Entire garment", |i| &d.parts[i].name))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut edit.selected, None, "Entire garment");
            for (i, p) in d.parts.iter().enumerate() {
                ui.selectable_value(
                    &mut edit.selected,
                    Some(i),
                    format!("{}   {}", i + 1, p.name),
                );
            }
        });
    s.dirty |= selected != edit.selected;
    if edit.selected.is_none() {
        s.view.solo = false;
    }
    // Numeric controls edit a single transform and gap. Do not copy
    // vertex locks, materials or the undo state on an idle UI frame.
    let old = edit.selected.map_or(edit.history.current.placement, |i| {
        edit.history.current.parts[i]
    });
    let mut next = old;
    let mut gap = edit.history.current.gap_mm;
    let t = &mut next;
    let mut typing = false;
    egui::Grid::new("place")
        .num_columns(3)
        .spacing([6., 5.])
        .show(ui, |ui| {
            ui.weak("Axis");
            ui.weak("Move (mm)");
            ui.weak("Rotate (°)");
            ui.end_row();
            for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                ui.strong(*axis);
                for v in [&mut t.translation_mm[i], &mut t.degrees[i]] {
                    typing |= ui
                        .add_sized(
                            [77., 24.],
                            egui::DragValue::new(v)
                                .speed(0.5)
                                .max_decimals(3)
                                .range(-1e6..=1e6),
                        )
                        .has_focus();
                }
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        ui.label("Scale");
        typing |= ui
            .add(
                egui::DragValue::new(&mut t.scale)
                    .speed(0.002)
                    .range(0.00001..=10000.)
                    .max_decimals(6),
            )
            .has_focus();
        if ui.button("Reset").clicked() {
            *t = Default::default();
        }
    });
    egui::CollapsingHeader::new("Scale by axis")
        .default_open(t.factors != [1.; 3])
        .show(ui, |ui| {
            ui.weak("Local multipliers before rotation. Y controls height.");
            ui.horizontal_wrapped(|ui| {
                for (axis, value) in ["X", "Y", "Z"].into_iter().zip(&mut t.factors) {
                    typing |= ui
                        .add(
                            egui::DragValue::new(value)
                                .prefix(format!("{axis} "))
                                .speed(0.001)
                                .range(0.01..=100.)
                                .max_decimals(6),
                        )
                        .has_focus();
                }
            });
            if ui.small_button("Restore proportions").clicked() {
                t.factors = [1.; 3];
            }
        });
    ui.horizontal(|ui| {
        ui.label("Target gap");
        typing |= ui
            .add(
                egui::DragValue::new(&mut gap)
                    .speed(0.1)
                    .range(0.0..=100.)
                    .suffix(" mm"),
            )
            .has_focus();
    });
    let event = ui.input(|k| {
        history::numeric(
            typing,
            k.pointer.any_down(),
            k.key_pressed(Key::Escape),
            s.gizmo.active(),
        )
    });
    if event == PlacementEvent::Skip {
        return;
    }
    if !edit.history.preview() {
        s.gizmo.finish();
    }
    if old != next || gap != edit.history.current.gap_mm {
        let result = edit
            .history
            .place(
                d.parts.len(),
                edit.selected,
                next,
                gap,
                ad_project::edit::PlacementMode::Numeric,
            )
            .map_err(|why| ad_interchange::Error::new("AD_FIT", why))
            .and_then(|changed| changed.then(|| edit.try_positions()).transpose());
        match result {
            Ok(Some(points)) => s.gizmo.stage(&mut s.garment_points, points),
            Ok(None) => {}
            Err(error) => {
                edit.history.cancel();
                s.gizmo.restore(&mut s.garment_points);
                ui.colored_label(AMBER, error.to_string());
            }
        }
        s.dirty = true;
    }
    if event == PlacementEvent::Restore {
        edit.history.cancel();
        s.gizmo.restore(&mut s.garment_points);
        s.dirty = true;
    } else if event == PlacementEvent::Commit {
        edit.history.commit();
        s.gizmo.finish();
    }
    let shortcut = |key| {
        !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.modifiers.ctrl && i.key_pressed(key))
    };
    let (undo, redo) = (shortcut(Key::Z), shortcut(Key::Y));
    ui.horizontal(|ui| {
        for (is_redo, label, keys, hotkey) in [
            (false, "Undo", "Ctrl+Z", undo),
            (true, "Redo", "Ctrl+Y", redo),
        ] {
            if ui.button(label).on_hover_text(keys).clicked() || hotkey {
                edit.history.cancel();
                s.gizmo.restore(&mut s.garment_points);
                s.dirty = true;
                if let Some(target) = edit.history.destination(is_redo) {
                    match edit.positions_for(target) {
                        Ok(points) => {
                            edit.history.replay(is_redo);
                            s.garment_points = points;
                        }
                        Err(error) => {
                            ui.colored_label(AMBER, error.to_string());
                        }
                    }
                }
            }
        }
        ui.weak(format!("Rev {}", edit.history.revision.0));
    });
    section(ui);
}
