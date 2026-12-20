//! Transient display state. Section cuts and part isolation also apply to picking.
use super::*;
use glam::{DVec3, Vec3};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub opacity: f32,
    pub light: f32,
    pub normals: bool,
    pub axis: Option<usize>,
    pub offset_mm: f64,
    pub flip: bool,
    pub solo: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            opacity: 1.,
            light: 0.,
            normals: false,
            axis: None,
            offset_mm: 0.,
            flip: false,
            solo: false,
        }
    }
}

impl View {
    pub fn plane(&self) -> [f32; 4] {
        let mut plane = [0.; 4];
        if let Some(axis) = self.axis {
            let d = if self.flip { -1. } else { 1. };
            plane[axis] = d;
            plane[3] = -d * (self.offset_mm * 0.001) as f32;
        }
        plane
    }
    pub fn contains(&self, point: DVec3) -> bool {
        self.axis.is_none_or(|i| {
            let diff = point[i] as f32 - (self.offset_mm * 0.001) as f32;
            if self.flip { diff <= 0. } else { diff >= 0. }
        })
    }
    pub fn light_dir(&self) -> [f32; 3] {
        (glam::Quat::from_rotation_y(self.light.to_radians()) * Vec3::new(-0.54, 0.79, 0.67))
            .to_array()
    }
}
impl Scene {
    pub fn selection(&self) -> Option<Range<usize>> {
        let g = self.edit.as_ref()?;
        Some(g.draft.parts.get(g.selected?)?.faces.clone())
    }
    pub fn isolated(&self) -> Option<Range<usize>> {
        if self.view.solo {
            self.selection()
        } else {
            None
        }
    }
    pub fn visible_vertex(&self, index: usize) -> bool {
        self.view.contains(self.points()[index])
            && self.isolated().is_none_or(|range| {
                self.garment().unwrap().faces[range]
                    .iter()
                    .any(|f| f.vertices.iter().any(|v| v.0 as usize == index))
            })
    }
    pub fn frame_selection(&self, camera: &mut Camera) {
        let measured = match self.selection() {
            Some(range) => {
                Camera::frame(self.garment().unwrap().faces[range].iter().flat_map(|f| {
                    f.vertices
                        .iter()
                        .map(|id| &self.garment_points[id.0 as usize])
                }))
            }
            None => Camera::frame(self.points().iter()),
        };
        camera.center = measured.center;
        camera.span = measured.span;
        camera.zoom = 1.;
        camera.pan = Vec2::ZERO;
    }
    pub fn choose_part(&mut self, i: usize) -> bool {
        let Some(g) = &mut self.edit else {
            return false;
        };
        if i >= g.draft.parts.len() {
            return false;
        }
        g.selected = Some(i);
        self.dirty = true;
        true
    }
}

pub fn controls(ui: &mut Ui, s: &mut Scene, camera: &mut Camera) {
    let old = s.view;
    if let Some(edit) = &mut s.edit
        && edit.draft.parts.len() > 1
    {
        let selected = edit.selected;
        egui::ComboBox::from_id_salt("inspect-part")
            .width(ui.available_width())
            .selected_text(
                edit.selected
                    .map_or("Entire garment", |i| &edit.draft.parts[i].name),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut edit.selected, None, "Entire garment");
                for (i, p) in edit.draft.parts.iter().enumerate() {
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
        let can_isolate = edit.selected.is_some();
        ui.horizontal(|ui| {
            ui.add_enabled(
                can_isolate,
                egui::Checkbox::new(&mut s.view.solo, "Isolate"),
            )
            .on_hover_text(
                "Shift-click visible fabric to select a part. Isolation affects only the view.",
            );
            if ui.button("Frame   F").clicked() {
                s.frame_selection(camera);
            }
        });
    }
    if s.profile.is_some() {
        ui.horizontal(|ui| {
            ui.label("Body opacity");
            ui.add(
                egui::DragValue::new(&mut s.view.opacity)
                    .range(0.0..=1.0)
                    .speed(0.01)
                    .fixed_decimals(2),
            );
        });
    }
    ui.horizontal(|ui| {
        ui.label("Light");
        ui.add(
            egui::DragValue::new(&mut s.view.light)
                .range(-180.0..=180.0)
                .speed(1.)
                .suffix("°"),
        );
    });
    ui.checkbox(&mut s.view.normals, "Surface normals");
    ui.label("Section plane");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut s.view.axis, None, "Off");
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            if ui
                .selectable_value(&mut s.view.axis, Some(i), *axis)
                .changed()
            {
                s.view.offset_mm = camera.center[i] as f64 * 1000.;
            }
        }
    });
    if let Some(i) = s.view.axis {
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut s.view.offset_mm)
                    .suffix(" mm")
                    .speed(1.)
                    .max_decimals(3)
                    .range(-1e7..=1e7),
            );
            ui.checkbox(&mut s.view.flip, "Flip");
        });
        if ui.small_button("At marked vertex").clicked() {
            s.view.offset_mm = s.points()[s.vertex][i] * 1000.;
        }
    }
    if s.view != View::default() && ui.button("Reset inspection").clicked() {
        s.view = View::default();
    }
    s.dirty |= old.solo != s.view.solo;
}

pub fn axes(p: &egui::Painter, rect: egui::Rect, view: glam::Mat4) {
    let origin = rect.right_top() + Vec2::new(-58., 75.);
    for (axis, name, color) in [
        (Vec3::X, "X", Color32::from_rgb(240, 110, 110)),
        (Vec3::Y, "Y", MINT),
        (Vec3::Z, "Z", Color32::from_rgb(105, 162, 243)),
    ] {
        let dir = view.transform_vector3(axis);
        let offset = Vec2::new(dir.x, -dir.y);
        if offset.length() < 0.12 {
            continue;
        }
        p.line_segment([origin, origin + offset * 24.], Stroke::new(1.7, color));
        p.text(
            origin + offset * 24. + offset.normalized() * 9.,
            Align2::CENTER_CENTER,
            name,
            FontId::monospace(11.),
            color,
        );
    }
    p.circle_filled(origin, 2., Color32::LIGHT_GRAY);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_section_tracks_shader_and_limits() {
        for axis in 0..3 {
            for flip in [false, true] {
                let v = View {
                    axis: Some(axis),
                    offset_mm: 140.5,
                    flip,
                    ..Default::default()
                };
                let plane = glam::Vec4::from_array(v.plane());
                for t in [-0.8, 0.1405, 0.19] {
                    let mut point = DVec3::ZERO;
                    point[axis] = t;
                    assert_eq!(
                        v.contains(point),
                        plane.dot(point.as_vec3().extend(1.)) >= 0.
                    );
                }
            }
        }
        assert!(View::default().contains(-DVec3::Y));
    }
}
