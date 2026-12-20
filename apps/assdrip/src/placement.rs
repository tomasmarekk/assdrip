use super::*;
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
    gizmo::controls(ui, s);
    let edit = s.edit.as_mut().unwrap();
    let d = &edit.draft;
    let h = &mut edit.history;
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
    let old = h.current.clone();
    let mut next = old.clone();
    let t = match edit.selected {
        Some(i) => &mut next.parts[i],
        None => &mut next.placement,
    };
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
                egui::DragValue::new(&mut next.gap_mm)
                    .speed(0.1)
                    .range(0.0..=100.)
                    .suffix(" mm"),
            )
            .has_focus();
    });
    if s.gizmo.active() {
        return;
    }
    if next != old && next.valid(d.parts.len()) {
        if next.placement != old.placement || next.parts != old.parts {
            next.solved = None;
        }
        h.begin();
        h.current = next;
    }
    if ui.input(|k| k.key_pressed(Key::Escape)) {
        h.cancel();
    } else if !typing && !ui.input(|k| k.pointer.any_down()) {
        h.commit();
    }
    let shortcut = |key| {
        !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.modifiers.ctrl && i.key_pressed(key))
    };
    let (undo, redo) = (shortcut(Key::Z), shortcut(Key::Y));
    ui.horizontal(|ui| {
        if ui.button("Undo").on_hover_text("Ctrl+Z").clicked() || undo {
            h.undo();
        }
        if ui.button("Redo").on_hover_text("Ctrl+Y").clicked() || redo {
            h.redo();
        }
        ui.weak(format!("Rev {}", h.revision.0));
    });
    if old != h.current {
        s.garment_points = edit.positions();
        s.dirty = true;
    }
    section(ui);
}
