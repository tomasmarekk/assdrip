use super::*;
use ad_domain::{BoneId, Mesh, Revision, VertexId};
use ad_geometry::brush::{self, Contact, Patch, Shape};
use ad_motion::paint::{Locks, correct, lock_table};
use ad_project::edit::Solved;
use egui::{Pos2, Rect};
use glam::{DVec3, Mat4};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Orbit,
    Move,
    Inflate,
    Deflate,
    Smooth,
    Freeze,
    Thaw,
    Paint,
}
#[derive(Clone, Copy, PartialEq)]
enum Paint {
    Target,
    Add,
    Subtract,
    Smooth,
}
struct Stroke {
    patch: Patch,
    start: Pos2,
    hit: Contact,
    base: Vec<DVec3>,
    revision: Revision,
    samples: BTreeMap<usize, (f64, bool)>,
}
pub struct Brushes {
    tool: Tool,
    paused_edit: bool,
    radius_mm: f64,
    strength: f64,
    amount_mm: f64,
    symmetric: bool,
    bone: usize,
    filter: String,
    weight: f64,
    mode: Paint,
    stroke: Option<Stroke>,
    status: String,
}
impl Default for Brushes {
    fn default() -> Self {
        Self {
            tool: Tool::Orbit,
            mode: Paint::Target,
            paused_edit: false,
            radius_mm: 20.,
            strength: 0.5,
            amount_mm: 2.,
            symmetric: false,
            bone: 0,
            filter: String::new(),
            weight: 0.75,
            stroke: None,
            status: String::new(),
        }
    }
}
impl Brushes {
    pub fn posing(&self) -> bool {
        self.paused_edit
    }
    pub fn reset_frame(&mut self) {
        self.stroke = None;
        self.tool = Tool::Orbit;
        self.paused_edit = false;
    }
    pub fn enabled(&self) -> bool {
        self.tool != Tool::Orbit
    }
    pub fn overlay(
        &self,
        mesh: &Mesh,
        frozen: &std::collections::BTreeSet<usize>,
        index: usize,
    ) -> [f32; 3] {
        let w = if self.tool == Tool::Paint && mesh.skin.bones > 0 {
            weight_at(mesh, index, BoneId(self.bone as u32)) as f32
        } else {
            -1.
        };
        let dab = self
            .stroke
            .as_ref()
            .and_then(|d| d.samples.get(&index))
            .map_or(0., |s| s.0 as f32);
        [w, f32::from(frozen.contains(&index)), dab]
    }
    pub fn active(&self) -> bool {
        self.stroke.is_some()
    }
}
fn error(msg: &str) -> Error {
    Error::new("AD_BRUSH", msg)
}

fn max_influences(s: &Scene) -> usize {
    s.profile
        .as_ref()
        .and_then(|p| p.meta["max_garment_influences"].as_u64())
        .unwrap_or(8)
        .min(8) as usize
}
fn commit(s: &mut Scene, mesh: Mesh) {
    let h = &mut s.edit.as_mut().unwrap().history;
    h.begin();
    s.garment_points = mesh.positions.clone();
    h.current.solved = Some(Solved(Arc::new(mesh)));
    h.commit();
    s.work.status.clear();
    s.dirty = true;
}
fn weight_at(m: &Mesh, i: usize, bone: BoneId) -> f64 {
    m.skin
        .at(VertexId(i as u32))
        .and_then(|w| w.iter().find(|x| x.bone == bone))
        .map_or(0., |w| f64::from(w.weight))
}
fn paint(s: &mut Scene, b: &Brushes, sample: &BTreeMap<usize, (f64, bool)>) -> Result<String> {
    paint_patch(s, b, sample, None)
}
fn paint_patch(
    s: &mut Scene,
    b: &Brushes,
    sample: &BTreeMap<usize, (f64, bool)>,
    patch: Option<&Patch>,
) -> Result<String> {
    let current = s.garment().unwrap();
    let layout = &s.edit.as_ref().unwrap().history.current;
    let locked = lock_table(
        &layout.weight_locks,
        current.positions.len(),
        current.skin.bones,
    )
    .map_err(|_| error("Incompatible locks"))?;
    let active = s.selection().unwrap_or(0..current.faces.len());
    if b.mode == Paint::Smooth {
        let built;
        let patch = if let Some(patch) = patch {
            patch
        } else {
            built = Patch::new(&current.faces[active], &current.positions);
            &built
        };
        let factors = sample
            .iter()
            .filter(|(i, _)| !layout.frozen.contains(*i))
            .map(|(&i, &(falloff, _))| (i, falloff * b.weight))
            .collect();
        let skin =
            ad_motion::paint::smooth(&current.skin, patch, &locked, &factors, max_influences(s))
                .map_err(|_| error("Smoothing would violate a lock or influence limit."))?;
        let changed = factors
            .keys()
            .filter(|&&i| skin.at(VertexId(i as u32)) != current.skin.at(VertexId(i as u32)))
            .count();
        if changed == 0 {
            return Ok("No editable weights changed.".into());
        }
        let mut next = current.clone();
        next.skin = skin;
        ad_interchange::validate_mesh(&next)?;
        commit(s, next);
        return Ok(format!(
            "Smoothed {changed} vertices. Preview the clip again."
        ));
    }
    let bone = BoneId(b.bone as u32);
    let mut changes = Locks::new();
    for (&i, &(falloff, _)) in sample {
        if layout.frozen.contains(&i) || locked.get(&i).is_some_and(|row| row.contains_key(&bone)) {
            continue;
        }
        let old = weight_at(current, i, bone);
        let x = match b.mode {
            Paint::Target => old + (b.weight - old) * falloff,
            Paint::Add => (old + b.weight * falloff).min(1.),
            Paint::Subtract => (old - b.weight * falloff).max(0.),
            Paint::Smooth => unreachable!(),
        };
        if (x - old).abs() > 1e-8 {
            changes.insert(i, [(bone, x)].into());
        }
    }
    if changes.is_empty() {
        return Ok("No editable weights changed.".into());
    }
    let skin = correct(&current.skin, &locked, &changes, max_influences(s)).map_err(|_| {
        error("Cannot normalize this stroke. Add another influence or unlock the vertex.")
    })?;
    if skin == current.skin {
        return Ok("No editable weights changed.".into());
    }
    let mut next = current.clone();
    next.skin = skin;
    ad_interchange::validate_mesh(&next)?;
    commit(s, next);
    Ok(format!(
        "Painted {} vertices. Preview the clip again.",
        changes.len()
    ))
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    if s.edit.is_none() || s.matching.enabled || !s.work.ready() {
        return;
    }
    let paused = s.clip.is_some();
    if paused {
        if s.garment().is_none_or(|m| m.skin.bones == 0) {
            return;
        }
        if ui
            .checkbox(&mut s.brushes.paused_edit, "Edit paused pose")
            .changed()
        {
            s.brushes.tool = Tool::Orbit;
            s.dirty = true;
        }
        if !s.brushes.paused_edit {
            return;
        }
        ui.colored_label(
            AMBER,
            "Changes affect the reference shape and every clip. Weights stay fixed.",
        );
        ui.horizontal(|ui| {
            let shortcut = |key| {
                !ui.ctx().egui_wants_keyboard_input()
                    && ui.input(|k| k.modifiers.ctrl && k.key_pressed(key))
            };
            let (undo, redo) = (shortcut(Key::Z), shortcut(Key::Y));
            if (ui.button("Undo").clicked() || undo)
                && let Err(e) = pose_history(s, false)
            {
                s.brushes.status = e.to_string();
            }
            if (ui.button("Redo").clicked() || redo)
                && let Err(e) = pose_history(s, true)
            {
                s.brushes.status = e.to_string();
            }
        });
    }
    let mut b = std::mem::take(&mut s.brushes);
    let before = (b.tool, b.bone);
    let can_paint = !paused && s.garment().is_some_and(|m| m.skin.bones > 0) && s.profile.is_some();
    if b.tool == Tool::Paint && !can_paint {
        b.tool = Tool::Orbit;
    }
    egui::CollapsingHeader::new(if paused {
        "Sculpt pose"
    } else {
        "Sculpt & paint"
    })
    .default_open(paused || b.enabled())
    .show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (tool, label) in [
                (Tool::Orbit, "Orbit"),
                (Tool::Move, "Move"),
                (Tool::Inflate, "Inflate"),
                (Tool::Deflate, "Deflate"),
                (Tool::Smooth, "Smooth"),
                (Tool::Freeze, "Freeze"),
                (Tool::Thaw, "Thaw"),
                (Tool::Paint, "Weights"),
            ] {
                if tool != Tool::Paint || can_paint {
                    ui.selectable_value(&mut b.tool, tool, label);
                }
            }
        });
        if b.enabled() {
            ui.horizontal(|ui| {
                ui.label("Radius");
                ui.add(
                    egui::DragValue::new(&mut b.radius_mm)
                        .range(1.0..=500.)
                        .suffix(" mm"),
                );
                if b.tool != Tool::Paint && !paused {
                    ui.checkbox(&mut b.symmetric, "Mirror X");
                }
            });
            match b.tool {
                Tool::Inflate | Tool::Deflate => {
                    ui.add(egui::Slider::new(&mut b.amount_mm, 0.1..=15.).text("mm"));
                }
                Tool::Smooth => {
                    ui.add(egui::Slider::new(&mut b.strength, 0.01..=1.).text("Strength"));
                }
                _ => {}
            }
            ui.weak("The active part limits the stroke. Hide the body to reach covered fabric.");
        }
        let g = s.edit.as_ref().unwrap();
        let frozen = g.history.current.frozen.len();
        if frozen > 0 {
            ui.horizontal(|ui| {
                ui.label(format!("{frozen} frozen"));
                if ui.button("Thaw all").clicked() {
                    let h = &mut s.edit.as_mut().unwrap().history;
                    h.begin();
                    h.current.frozen.clear();
                    s.dirty = true;
                    h.commit();
                }
            });
        }
        if b.tool == Tool::Paint
            && let Some(profile) = &s.profile
        {
            let rig = &profile.rig.0;
            b.bone = b.bone.min(rig.len() - 1);
            let name = &rig[b.bone].name;
            egui::ComboBox::from_id_salt("paint_bone")
                .selected_text(name)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.text_edit_singleline(&mut b.filter);
                    let filter = b.filter.to_lowercase();
                    for (i, bone) in rig.iter().enumerate() {
                        if bone.name.to_lowercase().contains(&filter) {
                            ui.selectable_value(&mut b.bone, i, &bone.name);
                        }
                    }
                });
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(73, 98, 173), "0%");
                ui.colored_label(MINT, "50%");
                ui.colored_label(AMBER, "100%");
                ui.colored_label(Color32::LIGHT_BLUE, "Frozen");
            });
            let i = s.vertex;
            let value = weight_at(s.garment().unwrap(), i, BoneId(b.bone as u32));
            ui.label(format!("V{i}   ·   {:.2} %", 100. * value));
            ui.horizontal_wrapped(|ui|{
                ui.selectable_value(&mut b.mode,Paint::Target,"Set");
                ui.selectable_value(&mut b.mode,Paint::Add,"Add");
                ui.selectable_value(&mut b.mode,Paint::Subtract,"Subtract");
                ui.selectable_value(&mut b.mode,Paint::Smooth,"Smooth");
            });
            let label=match b.mode{
                Paint::Target=>"Target",
                Paint::Smooth=>{
                    ui.weak("Blend all unlocked weights with connected neighbors. The selected bone controls the color only.");
                    "Strength"
                },
                _=>"Amount",
            };
            ui.add(
                egui::Slider::new(&mut b.weight, 0.0..=1.)
                    .text(label)
                    .max_decimals(4),
            );
            let h = &mut s.edit.as_mut().unwrap().history;
            let index = h
                .current
                .weight_locks
                .iter()
                .position(|&(v, k, _)| v == i && k == b.bone as u32);
            if ui
                .add_enabled(
                    value > 0. || index.is_some(),
                    egui::Button::new(if index.is_some() {
                        "Unlock influence"
                    } else {
                        "Lock current value"
                    }),
                )
                .clicked()
            {
                h.begin();
                if let Some(idx) = index {
                    h.current.weight_locks.remove(idx);
                } else {
                    h.current
                        .weight_locks
                        .push((i, b.bone as u32, value as f32));
                }
                h.commit();
            }
            if ui
                .add_enabled(
                    (index.is_none() || b.mode==Paint::Smooth) && !h.current.frozen.contains(&i),
                    egui::Button::new("Apply to selected vertex"),
                )
                .clicked()
            {
                b.status =
                    paint(s, &b, &[(i, (1., false))].into()).unwrap_or_else(|e| e.to_string());
            }
        }
        if !b.status.is_empty() {
            ui.colored_label(AMBER, &b.status);
        }
    });
    if b.enabled() && ui.small_button("Return to orbit  ·  Esc").clicked() {
        b.tool = Tool::Orbit;
    }
    s.dirty |= before != (b.tool, b.bone);
    s.brushes = b;
}

pub(super) struct View {
    pub rect: Rect,
    pub m: Mat4,
}
impl View {
    pub fn world(&self, pos: Pos2, z: f32) -> DVec3 {
        let d = pos - self.rect.center();
        self.m.as_dmat4().inverse().project_point3(DVec3::new(
            (2. * d.x / self.rect.width()) as f64,
            (-2. * d.y / self.rect.height()) as f64,
            z as f64,
        ))
    }
    fn hit(&self, s: &Scene, pos: Pos2, points: &[DVec3]) -> Option<Contact> {
        let near = self.world(pos, 0.);
        let dir = self.world(pos, 0.95) - near;
        let range = s.isolated();
        let hit = brush::pick_where(&s.garment()?.faces, points, near, dir, |i, point| {
            range.as_ref().is_none_or(|r| r.contains(&i)) && s.view.contains(point)
        })?;
        if s.body_visible
            && s.view.opacity > 0.
            && let Some(p) = &s.profile
            && brush::pick_where(&p.body.faces, &s.body_points, near, dir, |i, point| {
                !s.mask.hidden(i) && s.view.contains(point)
            })
            .is_some_and(|x| x.depth < hit.depth - 1e-6)
        {
            return None;
        }
        Some(hit)
    }
    fn depth(&self, point: DVec3) -> f32 {
        self.m.project_point3(point.as_vec3()).z
    }
    fn cursor(&self, hit: Contact, pos: Pos2, radius: f64) -> f32 {
        let z = self.depth(hit.point);
        let per_pixel = self.world(pos, z).distance(self.world(pos + Vec2::X, z));
        (radius / per_pixel).clamp(2., 2000.) as f32
    }
}
fn pose_history(s: &mut Scene, redo: bool) -> Result<()> {
    if s.brushes.active() {
        return Err(error("Finish the stroke first."));
    }
    let h = &mut s.edit.as_mut().unwrap().history;
    if !h.can_replay_weighted(redo) {
        return Err(error(
            "Return to Reference for earlier edits or a change of weights.",
        ));
    }
    if redo {
        h.redo();
    } else {
        h.undo();
    }
    s.seek(s.index)?;
    s.brushes.paused_edit = true;
    s.brushes.status = "Recheck motion after editing.".into();
    Ok(())
}
fn finish(s: &mut Scene, b: &Brushes, stroke: Stroke) -> Result<String> {
    if stroke.samples.is_empty() {
        return Ok("No vertices in range. Increase the radius.".into());
    }
    if b.tool == Tool::Paint {
        return paint_patch(s, b, &stroke.samples, Some(&stroke.patch));
    }
    let g = s.edit.as_mut().unwrap();
    if matches!(b.tool, Tool::Freeze | Tool::Thaw) {
        let h = &mut g.history;
        h.begin();
        for &i in stroke.samples.keys() {
            if b.tool == Tool::Freeze {
                h.current.frozen.insert(i);
            } else {
                h.current.frozen.remove(&i);
            }
        }
        h.commit();
        s.work.status.clear();
        return Ok(format!("{} frozen vertices", h.current.frozen.len()));
    }
    if stroke.base == s.garment_points {
        return Ok("No displacement".into());
    }
    let mut mesh = g
        .history
        .current
        .solved
        .as_ref()
        .map_or_else(|| g.draft.mesh.clone(), |m| m.0.as_ref().clone());
    for face in &mesh.faces {
        let area = |points: &[DVec3]| ad_geometry::area_vector(ad_geometry::triangle(face, points));
        let old = area(&stroke.base);
        if old.length_squared() > 1e-28 && old.dot(area(&s.garment_points)) <= 0. {
            return Err(error(
                "Stroke would invert a triangle. Reduce the displacement.",
            ));
        }
    }
    let posed = if let Some(clip) = &s.clip {
        let p = s.profile.as_ref().ok_or_else(|| error("Missing body"))?;
        if !b.paused_edit || clip.profile_hash != p.hash || mesh.faces != g.draft.mesh.faces {
            return Err(error("Changed body, topology or pose. Start a new stroke."));
        }
        let pose = clip
            .samples
            .frame(s.index)
            .ok_or_else(|| error("Missing frame"))?;
        let change = ad_motion::pose::correct_pose(
            &mesh,
            &p.rig,
            pose,
            &stroke.base,
            &s.garment_points,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .map_err(|e| {
            Error::new(
                "AD_POSE",
                format!("Unable to edit this pose ({e:?}). Try another frame."),
            )
        })?;
        for f in &mesh.faces {
            let area =
                |points: &[DVec3]| ad_geometry::area_vector(ad_geometry::triangle(f, points));
            let old = area(&mesh.positions);
            if old.length_squared() > 1e-28 && old.dot(area(&change.positions)) <= 0. {
                return Err(error(
                    "Stroke would invert a triangle in Reference. Reduce the displacement.",
                ));
            }
        }
        mesh.positions = change.positions;
        Some(
            mesh.deform(&p.rig, pose)
                .ok_or_else(|| error("Cannot replay the new shape"))?,
        )
    } else {
        mesh.positions = s.garment_points.clone();
        None
    };
    ad_import::refresh_basis(&g.draft.mesh, &mut mesh)?;
    ad_interchange::validate_mesh(&mesh)?;
    let weighted = mesh.skin.bones > 0;
    commit(s, mesh);
    if let Some(replay) = posed {
        s.garment_points = replay;
        return Ok("Updated the reference shape. Scan motion again.".into());
    }
    Ok(if weighted {
        "Shape changed. Recheck weights and motion."
    } else {
        "Shape updated."
    }
    .into())
}
fn nearest_vertex(s: &Scene, hit: Contact) -> usize {
    s.garment().unwrap().faces[hit.face]
        .vertices
        .map(|v| v.0 as usize)
        .into_iter()
        .min_by(|&a, &b| {
            s.garment_points[a]
                .distance_squared(hit.point)
                .total_cmp(&s.garment_points[b].distance_squared(hit.point))
        })
        .unwrap()
}
fn update(s: &mut Scene, b: &mut Brushes, ui: &Ui, response: &egui::Response, v: &View) {
    let cancel = ui.input(|i| i.key_pressed(Key::Escape) || !i.focused);
    let valid = s.edit.as_ref().is_some_and(|g| {
        !g.history.preview()
            && b.stroke
                .as_ref()
                .is_none_or(|d| d.revision == g.history.revision)
    }) && !s.matching.enabled
        && s.work.ready()
        && (s.clip.is_none() || b.paused_edit)
        && s.garment_visible;
    if cancel || !valid || !b.enabled() {
        if let Some(stroke) = b.stroke.take() {
            if s.clip.is_some() {
                s.garment_points = stroke.base;
            } else if let Some(g) = &s.edit {
                s.garment_points = g.positions();
            }
            s.dirty = true;
        }
        if cancel {
            b.tool = Tool::Orbit;
        }
        if response.clicked()
            && s.garment_visible
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(hit) = v.hit(s, pos, &s.garment_points)
        {
            s.vertex = nearest_vertex(s, hit);
            if ui.input(|k| k.modifiers.shift)
                && let Some(part) = s.edit.as_ref().and_then(|g| {
                    g.draft
                        .parts
                        .iter()
                        .position(|p| p.faces.contains(&hit.face))
                })
            {
                s.choose_part(part);
            }
        }
        return;
    }
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let Some(pos) = pointer else {
        if let Some(stroke) = b.stroke.take() {
            s.garment_points = stroke.base;
            s.dirty = true;
        }
        return;
    };
    let radius = b.radius_mm * 0.001;
    let start = response.drag_started_by(PointerButton::Primary)
        || response.clicked_by(PointerButton::Primary);
    let end =
        response.clicked_by(PointerButton::Primary) || !ui.input(|i| i.pointer.primary_down());
    if !response.hovered() && b.stroke.is_none() && !start {
        return;
    }
    let p = if start {
        ui.input(|i| i.pointer.press_origin()).unwrap_or(pos)
    } else {
        pos
    };
    let painter = ui.painter_at(v.rect);
    let points = b.stroke.as_ref().map_or(&s.garment_points, |d| &d.base);
    let g = s.edit.as_ref().unwrap();
    let faces = &g.draft.mesh.faces;
    let range = g
        .selected
        .map_or(0..faces.len(), |i| g.draft.parts[i].faces.clone());
    let hit = v.hit(s, p, points).filter(|h| range.contains(&h.face));
    if let Some(h) = hit {
        painter.circle_stroke(pos, v.cursor(h, p, radius), egui::Stroke::new(1.6, AMBER));
        if start {
            s.vertex = nearest_vertex(s, h);
            b.stroke = Some(Stroke {
                patch: Patch::new(&faces[range.clone()], points),
                start: p,
                hit: h,
                base: points.clone(),
                revision: g.history.revision,
                samples: BTreeMap::new(),
            });
        }
    } else {
        painter.circle_stroke(pos, 5., egui::Stroke::new(1., MUTED));
    }
    if let Some(d) = &mut b.stroke {
        if let Some(h) = hit
            && (b.tool != Tool::Move || start)
        {
            let mirrored = if b.symmetric && b.tool != Tool::Paint && !b.paused_edit {
                brush::mirror(&faces[range.clone()], &d.base, h, radius.min(0.03)).map(
                    |mut other| {
                        other.face += range.start;
                        other
                    },
                )
            } else {
                None
            };
            for (hit, reverse) in [(Some(h), false), (mirrored, true)] {
                if let Some(h) = hit {
                    for (i, w) in d.patch.footprint(&faces[h.face], h.point, &d.base, radius) {
                        if !s.view.contains(d.base[i]) {
                            continue;
                        }
                        let sample = d.samples.entry(i).or_insert((0., reverse));
                        if w > sample.0 {
                            *sample = (w, reverse);
                        }
                    }
                }
            }
        }
        let shape = match b.tool {
            Tool::Move => {
                let z = v.depth(d.hit.point);
                Some(Shape::Move(v.world(pos, z) - v.world(d.start, z)))
            }
            Tool::Inflate => Some(Shape::Offset(b.amount_mm * 0.001)),
            Tool::Deflate => Some(Shape::Offset(-b.amount_mm * 0.001)),
            Tool::Smooth => Some(Shape::Smooth(b.strength)),
            _ => None,
        };
        if let Some(tool) = shape {
            s.garment_points = d
                .patch
                .sculpt(&d.base, &d.samples, &g.history.current.frozen, tool);
            s.dirty = true;
        }
        s.dirty = true;
    }
    if end && let Some(stroke) = b.stroke.take() {
        b.status = match finish(s, b, stroke) {
            Ok(status) => status,
            Err(e) => match s.seek(s.index) {
                Ok(()) => e.to_string(),
                Err(reset) => reset.to_string(),
            },
        };
    }
}
pub fn interact(s: &mut Scene, ui: &Ui, response: &egui::Response, rect: Rect, m: Mat4) {
    let mut b = std::mem::take(&mut s.brushes);
    let before = (b.tool, b.active());
    update(s, &mut b, ui, response, &View { rect, m });
    s.dirty |= before != (b.tool, b.active());
    s.brushes = b;
}

/// Studio sends the three original point IDs and barycentric coordinates of
/// each visible hit. GPU vertex order changes at UV seams and between slots.
#[derive(serde::Deserialize, Clone)]
pub(crate) struct Dab {
    vertices: [u32; 3],
    bary: [f64; 3],
}
#[derive(serde::Deserialize, Clone)]
pub(crate) struct StudioStroke {
    #[serde(default)]
    through: bool,
    #[serde(default)]
    island: bool,
    revision: u64,
    tool: String,
    radius: f64,
    amount: f64,
    weight: f64,
    bone: usize,
    delta: [f64; 3],
    hits: Vec<Dab>,
}
fn set_movement(s: &mut Scene, values: Vec<u8>) {
    let history = &mut s.edit.as_mut().unwrap().history;
    history.begin();
    history.current.movement = if values.iter().any(|&v| v > 0) {
        values.into()
    } else {
        Default::default()
    };
    history.commit();
}

fn sleeve_joints(rig: &ad_domain::Skeleton) -> Vec<bool> {
    let mut arms = vec![false; rig.0.len()];
    for (i, bone) in rig.0.iter().enumerate() {
        let name = bone.name.to_ascii_lowercase();
        arms[i] = ["upperarm_", "lowerarm_", "hand_", "wrist_"]
            .iter()
            .any(|stem| name.starts_with(stem))
            || bone
                .parent
                .is_some_and(|p| arms.get(p.0 as usize).copied().unwrap_or(false));
    }
    arms
}

pub(crate) fn fabric_preset(s: &mut Scene, automatic: bool) -> Result<()> {
    if s.garment().is_none_or(|m| m.skin.bones == 0) || s.edit.is_none() {
        return Err(error("Transfer weights before adding secondary movement."));
    }
    if !automatic {
        set_movement(s, vec![]);
        return Ok(());
    }
    let points = &s.garment_points;
    let (lo, hi) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p.y), b.max(p.y))
        });
    if hi - lo < 0.001 {
        return Err(error("Paint movement by hand on flat garments."));
    }
    let frozen = &s.edit.as_ref().unwrap().history.current.frozen;
    // Sleeves can end at the same height as a coat hem. Respect an arm
    // attachment even when the cuff is disconnected from the main panel.
    let arms = s
        .profile
        .as_ref()
        .map(|p| sleeve_joints(&p.rig))
        .unwrap_or_default();
    let skin = &s.garment().unwrap().skin;
    let mask = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if frozen.contains(&i)
                || skin
                    .at(VertexId(i as u32))
                    .unwrap_or_default()
                    .iter()
                    .filter(|w| arms.get(w.bone.0 as usize) == Some(&true))
                    .map(|w| w.weight)
                    .sum::<f32>()
                    >= 0.5
            {
                return 0;
            }
            let t = (1. - (p.y - lo) / ((hi - lo) * 0.43)).clamp(0., 1.);
            (255. * t * t * (3. - 2. * t)).round() as u8
        })
        .collect();
    set_movement(s, mask);
    Ok(())
}
// Select the connected run below a picked eyelet. Restrict connectivity to
// this side of the pin line: a strap sewn to a large panel at its top should
// not free that panel. Hem mode intentionally includes disconnected flounces.
fn from_anchor(
    points: &[DVec3],
    patch: &Patch,
    face: [u32; 3],
    height: f64,
    cord: bool,
) -> Result<Vec<(usize, f64)>> {
    let edge = height + 0.001;
    let ids = if cord {
        let mut visited = vec![false; points.len()];
        let mut stack = face.map(|v| v as usize).to_vec();
        let mut ids = Vec::new();
        while let Some(i) = stack.pop() {
            if visited[i] || points[i].y > edge {
                continue;
            }
            visited[i] = true;
            ids.push(i);
            stack.extend_from_slice(patch.neighbors(i).unwrap_or_default());
        }
        let (lo, hi) = ids
            .iter()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &i| {
                (a.min(points[i]), b.max(points[i]))
            });
        let width = (hi.x - lo.x).max(hi.z - lo.z);
        if width > 0.16 || width > (height - lo.y) * 0.85 + 0.012 {
            return Err(error(
                "This selection reaches a wide panel. Choose a lower point on the strap or use Loosen.",
            ));
        }
        ids
    } else {
        (0..points.len()).filter(|&i| points[i].y <= edge).collect()
    };
    let length = ids.iter().map(|&i| height - points[i].y).fold(0., f64::max);
    if length < 0.012 {
        return Err(error("Choose a point at least 12 mm above the free end."));
    }
    let fixed = 0.004_f64.min(length * 0.12);
    Ok(ids
        .into_iter()
        .map(|i| {
            let t = ((height - points[i].y - fixed)
                / ((length - fixed) * if cord { 0.72 } else { 1. }))
            .clamp(0., 1.);
            (i, t * t * (3. - 2. * t))
        })
        .collect())
}

// Lowering an anchor replaces the earlier ramp. Walk uphill within the
// existing loose region only. A pin, freeze or rising weight separates edits.
fn repin_above(
    selection: &mut Vec<(usize, f64)>,
    points: &[DVec3],
    patch: &Patch,
    height: f64,
    movement: &[u8],
    frozen: &std::collections::BTreeSet<usize>,
) {
    let edge = height + 0.001;
    let mut seen = vec![false; points.len()];
    let mut i = 0;
    while i < selection.len() {
        let v = selection[i].0;
        i += 1;
        if movement[v] == 0 || frozen.contains(&v) {
            continue;
        }
        for &u in patch.neighbors(v).unwrap_or_default() {
            if !seen[u]
                && points[u].y > edge
                && movement[u] != 0
                && movement[u] <= movement[v]
                && !frozen.contains(&u)
            {
                seen[u] = true;
                selection.push((u, 0.));
            }
        }
    }
}

// A rigid attachment is an ordinary single-bone skin plus protected points.
// Prepare everything before opening history so the weight, movement and
// protection edits travel together through undo, redo and brush cancellation.
fn make_rigid(
    s: &mut Scene,
    bone: usize,
    part: Option<std::collections::BTreeSet<usize>>,
) -> Result<String> {
    let mesh = s.garment().unwrap();
    let layout = &s.edit.as_ref().unwrap().history.current;
    let count = mesh.positions.len();
    if bone >= mesh.skin.bones as usize {
        return Err(error("Transfer weights and select a bone first."));
    }
    let bone = BoneId(bone as u32);
    let selected = part.as_ref().unwrap_or(&layout.frozen);
    if selected.is_empty() || selected.last().is_some_and(|&i| i >= count) {
        return Err(error("Freeze the points to attach first."));
    }
    if part.is_some() && selected.len() == count {
        return Err(error(
            "This selects the entire garment. Freeze just the points you want to attach.",
        ));
    }
    let locks = lock_table(&layout.weight_locks, count, mesh.skin.bones)
        .map_err(|_| error("Incompatible locks."))?;
    let mut changes = Locks::new();
    let mut movement = layout.movement.to_vec();
    let mut changed = false;
    for &i in selected {
        if locks.get(&i).is_some_and(|row| {
            row.iter()
                .any(|(&joint, &value)| joint != bone || value != 1.)
        }) {
            return Err(error(
                "A weight lock prevents this attachment. Unlock it first.",
            ));
        }
        let fixed = mesh.skin.at(VertexId(i as u32))
            == Some(&[ad_domain::Influence { bone, weight: 1. }][..]);
        if !fixed {
            if part.is_some() && layout.frozen.contains(&i) {
                return Err(error(
                    "This part contains frozen points with other weights. Use Sculpt > Unfreeze first or attach the frozen selection.",
                ));
            }
            changes.insert(i, [(bone, 1.)].into());
        }
        changed |= !layout.frozen.contains(&i);
        if let Some(value) = movement.get_mut(i) {
            changed |= *value != 0;
            *value = 0;
        }
    }
    if !changed && changes.is_empty() {
        return Ok("Already attached to this bone.".into());
    }
    let mut next = mesh.clone();
    if !changes.is_empty() {
        next.skin = correct(&mesh.skin, &locks, &changes, max_influences(s))
            .map_err(|_| error("Cannot assign the selected bone."))?;
    }
    ad_interchange::validate_mesh(&next)?;
    let total = selected.len();
    let h = &mut s.edit.as_mut().unwrap().history;
    h.begin();
    if let Some(part) = part {
        h.current.frozen.extend(part);
    }
    h.current.movement = if movement.iter().any(|&v| v != 0) {
        movement.into()
    } else {
        Default::default()
    };
    h.current.solved = Some(Solved(Arc::new(next)));
    h.commit();
    s.work.status.clear();
    s.dirty = true;
    Ok(format!("Attached and froze {total} points."))
}

pub(crate) fn apply_stroke(s: &mut Scene, request: StudioStroke) -> Result<String> {
    let g = s.edit.as_ref().ok_or_else(|| error("Choose a garment."))?;
    let revision = g.history.revision;
    let delta = DVec3::from_array(request.delta);
    if revision.0 != request.revision || g.history.preview() || s.clip.is_some() {
        return Err(error("The garment changed. Start a new stroke."));
    }
    let frozen_only = request.tool == "rigidFrozen";
    if !(1.0..=250.).contains(&request.radius)
        || !(0.1..=25.).contains(&request.amount)
        || !(0.0..=1.).contains(&request.weight)
        || request.hits.len() > 1024
        || request.hits.is_empty() != frozen_only
        || (frozen_only && request.through)
        || (request.tool == "rigid" && !request.island)
        || (request.island && (request.through || request.hits.len() != 1))
        || !delta.is_finite()
        || delta.length() > 0.5
    {
        return Err(error("Invalid brush size or displacement."));
    }
    if frozen_only {
        return make_rigid(s, request.bone, None);
    }
    let paired = matches!(request.tool.as_str(), "pair" | "fixPair");
    let anchored = paired || matches!(request.tool.as_str(), "cord" | "hem" | "fixCord" | "fixHem");
    if anchored
        && (request.hits.len() != if paired { 2 } else { 1 }
            || s.garment().is_none_or(|m| m.skin.bones == 0))
    {
        return Err(error("Select the anchors on a weighted garment again."));
    }
    let (tool, mode, shape) = match request.tool.as_str() {
        _ if anchored => (Tool::Orbit, Paint::Target, None),
        "loosen" | "pin" => (Tool::Orbit, Paint::Target, None),
        "move" => (Tool::Move, Paint::Target, Some(Shape::Move(delta))),
        "inflate" => (
            Tool::Inflate,
            Paint::Target,
            Some(Shape::Offset(request.amount * 0.001)),
        ),
        "deflate" => (
            Tool::Deflate,
            Paint::Target,
            Some(Shape::Offset(-request.amount * 0.001)),
        ),
        "smooth" => (
            Tool::Smooth,
            Paint::Target,
            Some(Shape::Smooth(request.weight)),
        ),
        "relax" => (Tool::Smooth, Paint::Target, None),
        "freeze" | "rigid" => (Tool::Freeze, Paint::Target, None),
        "thaw" => (Tool::Thaw, Paint::Target, None),
        "target" => (Tool::Paint, Paint::Target, None),
        "add" => (Tool::Paint, Paint::Add, None),
        "subtract" => (Tool::Paint, Paint::Subtract, None),
        "blend" => (Tool::Paint, Paint::Smooth, None),
        _ => return Err(error("Choose a brush.")),
    };
    let mesh = s.garment().unwrap();
    if tool == Tool::Paint && (request.bone >= mesh.skin.bones as usize || mesh.skin.bones == 0) {
        return Err(error("Transfer weights and select a bone first."));
    }
    let faces = &mesh.faces;
    let base = s.garment_points.clone();
    // Pick against the immutable source IDs. Only the sculpt footprint and
    // tangent calculation use the continuous surface, then copy changes back
    // to each original corner. Painting and anchors retain their own topology.
    let sculpt = shape.is_some() || matches!(tool, Tool::Freeze | Tool::Thaw | Tool::Smooth);
    let groups = sculpt.then(|| ad_geometry::brush::sculpt_points(faces, &base));
    let leader = |i: usize| groups.as_ref().map_or(i, |map| map[i]);
    let joined = groups.as_ref().map(|_| {
        faces
            .iter()
            .map(|f| ad_domain::Face {
                vertices: f.vertices.map(|i| VertexId(leader(i.0 as usize) as u32)),
                slot: f.slot,
            })
            .collect::<Vec<_>>()
    });
    let brush_faces = joined.as_deref().unwrap_or(faces);
    let patch = Patch::new(brush_faces, &base);
    let lookup: std::collections::HashMap<_, _> = faces
        .iter()
        .enumerate()
        .map(|(i, f)| (f.vertices.map(|v| v.0), i))
        .collect();
    let mut samples = BTreeMap::new();
    let mut first = None;
    for hit in request.hits {
        let face = *lookup
            .get(&hit.vertices)
            .ok_or_else(|| error("The surface changed. Start a new stroke."))?;
        let w = hit.bary;
        if w.iter().any(|v| !(-1e-6..=1.000001).contains(v))
            || (w.iter().sum::<f64>() - 1.).abs() > 1e-5
        {
            return Err(error("Invalid surface point."));
        }
        let tri = ad_geometry::triangle(&faces[face], &base);
        let point = tri[0] * w[0] + tri[1] * w[1] + tri[2] * w[2];
        first.get_or_insert(Contact {
            face,
            point,
            normal: ad_geometry::area_vector(tri).normalize_or_zero(),
            depth: 0.,
        });
        if anchored {
            let layout = &g.history.current;
            let cord = paired || matches!(request.tool.as_str(), "cord" | "fixCord");
            let mut selected = from_anchor(&base, &patch, hit.vertices, point.y, cord)?;
            if !request.tool.starts_with("fix")
                && request.weight > 0.
                && !layout.movement.is_empty()
            {
                repin_above(
                    &mut selected,
                    &base,
                    &patch,
                    point.y,
                    &layout.movement,
                    &layout.frozen,
                );
            }
            if paired
                && !selected
                    .iter()
                    .any(|(i, strength)| *strength > 0. && !layout.frozen.contains(i))
            {
                return Err(error("One strap is locked. Choose a different pair."));
            }
            // Validate both picks before committing a single undoable map.
            for (i, strength) in selected {
                if samples.insert(i, (strength, false)).is_some() {
                    return Err(error("The selections overlap. Choose separate straps."));
                }
            }
            continue;
        }
        let radius = request.radius * 0.001;
        if request.island {
            let mut queue = vec![leader(hit.vertices[0] as usize)];
            while let Some(i) = queue.pop() {
                if samples.insert(i, (1.0, false)).is_none() {
                    queue.extend_from_slice(patch.neighbors(i).unwrap_or_default());
                }
            }
            continue;
        }
        if request.through {
            // Deliberately opt in. This can affect both sides of a fold or
            // coincident trim, but never changes connectivity or UVs.
            for (i, p) in base.iter().enumerate() {
                if leader(i) != i {
                    continue;
                }
                let d = p.distance_squared(point);
                if d >= radius * radius {
                    continue;
                }
                let t = d.sqrt() / radius;
                let sample = samples.entry(i).or_insert((0.0_f64, false));
                sample.0 = sample.0.max((1. - t).powi(2) * (1. + 2. * t));
            }
            continue;
        }
        for (i, strength) in patch.footprint(&brush_faces[face], point, &base, radius) {
            let sample = samples.entry(i).or_insert((0.0_f64, false));
            sample.0 = sample.0.max(strength);
        }
    }
    if samples.is_empty() {
        return Ok(
            "No points in reach. Increase the brush radius or choose Connected part.".into(),
        );
    }
    if anchored {
        let layout = &g.history.current;
        let mut mask = layout.movement.to_vec();
        mask.resize(base.len(), 0);
        let release = if request.tool.starts_with("fix") {
            0.
        } else {
            request.weight
        };
        let mut changed = 0;
        for (i, (strength, _)) in samples {
            let value = (strength * release * 255.).round() as u8;
            if !layout.frozen.contains(&i) && mask[i] != value {
                mask[i] = value;
                changed += 1;
            }
        }
        if changed == 0 {
            return Ok("No change to the movement map.".into());
        }
        set_movement(s, mask);
        return Ok(format!("Fabric movement updated on {changed} points."));
    }
    if matches!(request.tool.as_str(), "loosen" | "pin") {
        if mesh.skin.bones == 0 {
            return Err(error("Transfer weights before painting movement."));
        }
        let layout = &g.history.current;
        let mut mask = layout.movement.to_vec();
        mask.resize(base.len(), 0);
        let target = if request.tool == "pin" {
            0.
        } else {
            255. * request.weight
        };
        for (&i, &(falloff, _)) in &samples {
            if !layout.frozen.contains(&i) {
                let old = f64::from(mask[i]);
                mask[i] = (old + (target - old) * falloff).round() as u8;
            }
        }
        if mask == layout.movement.as_ref()
            || (layout.movement.is_empty() && mask.iter().all(|&v| v == 0))
        {
            return Ok("No change to the movement map.".into());
        }
        set_movement(s, mask);
        return Ok(String::new());
    }
    let frozen = g
        .history
        .current
        .frozen
        .iter()
        .copied()
        .map(leader)
        .collect();
    if request.tool == "relax" {
        s.garment_points = patch.relax(brush_faces, &base, &samples, &frozen, request.weight);
        if s.garment_points == base {
            return Ok(
                "No interior points moved. Brush farther from the edge or increase Strength."
                    .into(),
            );
        }
    } else if let Some(action) = shape {
        s.garment_points = patch.sculpt(&base, &samples, &frozen, action);
    }
    if let Some(groups) = groups {
        for (i, root) in groups.into_iter().enumerate() {
            if i == root {
                continue;
            }
            if matches!(tool, Tool::Freeze | Tool::Thaw) {
                if let Some(&v) = samples.get(&root) {
                    samples.insert(i, v);
                }
            } else {
                s.garment_points[i] = s.garment_points[root];
            }
        }
    }
    if request.tool == "rigid" {
        return make_rigid(s, request.bone, Some(samples.into_keys().collect()));
    }
    let stroke = Stroke {
        patch,
        start: Pos2::ZERO,
        hit: first.unwrap(),
        base,
        revision,
        samples,
    };
    let brush = Brushes {
        tool,
        mode,
        weight: request.weight,
        bone: request.bone,
        ..Default::default()
    };
    let result = finish(s, &brush, stroke);
    if result.is_err() {
        s.seek(0)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_project::storage::Directory;
    use egui::{Context, Event, RawInput};
    #[test]
    fn hem_excludes_wrist_correctives_but_not_legs_or_pelvis() {
        let rig = ad_domain::Skeleton(
            [
                ("pelvis", None),
                ("upperarm_l", Some(0)),
                ("corrective", Some(1)),
                ("thigh_r", Some(0)),
                ("wrist_outer_r", Some(0)),
            ]
            .into_iter()
            .map(|(name, parent)| ad_domain::Bone {
                name: name.into(),
                parent: parent.map(BoneId),
                bind: glam::DMat4::IDENTITY,
                inverse_bind: glam::DMat4::IDENTITY,
            })
            .collect(),
        );
        assert_eq!(sleeve_joints(&rig), [false, true, true, false, true]);
    }
    #[test]
    fn strap_follows_only_the_run_below_the_pin_and_hem_includes_back_panels() -> Result<()> {
        let points = [
            [0., 0.1, 0.],
            [0.01, 0.1, 0.],
            [0., 0.06, 0.],
            [0.01, 0., 0.],
            [-0.2, 0.1, -0.001],
            [0.2, 0.1, -0.001],
            [0., 0., -0.001],
            [0., 0.11, 0.],
            [0.01, 0.11, 0.],
        ]
        .map(DVec3::from_array);
        let faces =
            [[0, 1, 2], [2, 1, 3], [4, 5, 6], [0, 7, 8], [7, 4, 5]].map(|f| ad_domain::Face {
                vertices: f.map(VertexId),
                slot: 0,
            });
        let patch = Patch::new(&faces, &points);
        let pick = |cord| from_anchor(&points, &patch, [0, 1, 2], 0.1, cord);
        let strap: BTreeMap<_, _> = pick(true)?.into_iter().collect();
        assert_eq!(strap.len(), 4);
        assert_eq!(strap[&0], 0.);
        assert!((0.4..0.6).contains(&strap[&2]));
        assert_eq!(strap[&3], 1.);
        assert!(from_anchor(&points, &patch, [4, 5, 6], 0.1, true).is_err());
        assert!(from_anchor(&points, &patch, [2, 1, 3], 0.009, true).is_err());
        let hem: BTreeMap<_, _> = pick(false)?.into_iter().collect();
        assert_eq!(hem.len(), 7);
        assert_eq!(hem[&6], 1.);
        assert!(hem[&2] < strap[&2]);

        let previous = [50, 55, 190, 255, 25, 30, 240, 0, 60];
        let mut lower = from_anchor(&points, &patch, [1, 2, 3], 0.065, true)?;
        repin_above(
            &mut lower,
            &points,
            &patch,
            0.065,
            &previous,
            &Default::default(),
        );
        let next: BTreeMap<_, _> = lower.into_iter().collect();
        assert_eq!(next.len(), 4);
        assert_eq!((next[&0], next[&1], next[&3]), (0., 0., 1.));
        let mut lower = from_anchor(&points, &patch, [1, 2, 3], 0.065, true)?;
        repin_above(&mut lower, &points, &patch, 0.065, &previous, &[0].into());
        assert!(!lower.iter().any(|&(i, _)| i == 0));
        Ok(())
    }
    fn pointer(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    fn frame(ctx: &Context, s: &mut Scene, events: Vec<Event>, m: Mat4) {
        let size = Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.));
        let input = RawInput {
            screen_rect: Some(size),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(size.size(), egui::Sense::click_and_drag());
            interact(s, ui, &response, rect, m);
        });
        output.textures_delta.clear();
    }
    #[test]
    fn cut_and_isolation_pick_the_visible_layer_without_editing_the_mesh() -> Result<()> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let initial = scene.snapshot().unwrap();
        let points = scene.garment_points.clone();
        for scale in [1., 1.5] {
            scene.view = Default::default();
            let mut camera = scene.camera();
            camera.ortho = true;
            camera.yaw = 0.;
            camera.pitch = 0.;
            let rect = Rect::from_min_size(Pos2::new(214., 62.), Vec2::new(905., 640.) / scale);
            let (p, v) = camera.matrices(rect);
            let view = View { rect, m: p * v };
            let cursor = screen(rect, p * v, glam::Vec3::new(0.102, 1.426, 0.02));
            let pick = |s: &Scene| view.hit(s, cursor, &s.garment_points);
            assert!((pick(&scene).unwrap().point.z - 0.02).abs() < 1e-6);
            scene.view.axis = Some(2);
            scene.view.offset_mm = 10.;
            scene.view.flip = true;
            assert!(pick(&scene).unwrap().point.z.abs() < 1e-6);
            scene.view.solo = true;
            assert!(scene.choose_part(1));
            assert!(pick(&scene).is_none());
            scene.view.flip = false;
            let front = pick(&scene).unwrap();
            assert!(scene.isolated().unwrap().contains(&front.face));
            scene.frame_selection(&mut camera);
            assert!((camera.span - 0.06).abs() < 1e-5);
            scene.view.opacity = 0.35;
            scene.view.light = 65.;
            scene.view.normals = true;
        }
        let current = scene.snapshot().unwrap();
        assert_eq!(current.topology, initial.topology);
        assert_eq!(current.revision, initial.revision);
        assert!(current.layout == initial.layout);
        assert_eq!(current.visible, initial.visible);
        assert_eq!(scene.garment_points, points);
        Ok(())
    }
    #[test]
    fn brush_reach_can_cross_disconnected_panels_only_on_request() -> Result<()> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import/panel.obj");
        for (through, island) in [(false, false), (true, false), (false, true)] {
            let mut s = Scene::import(&path, None)?;
            let mesh = s.garment().unwrap();
            let badge = mesh.faces.last().unwrap().vertices;
            let panel = mesh.faces[2].vertices[2].0 as usize;
            let request = StudioStroke {
                through,
                island,
                revision: s.edit.as_ref().unwrap().history.revision.0,
                tool: "freeze".into(),
                radius: if island { 1. } else { 250. },
                amount: 1.,
                bone: 0,
                weight: 0.5,
                delta: [0.; 3],
                hits: vec![Dab {
                    vertices: badge.map(|v| v.0),
                    bary: [0., 0.5, 0.5],
                }],
            };
            if island {
                let mut invalid = request.clone();
                invalid.through = true;
                assert!(apply_stroke(&mut s, invalid).is_err());
                let mut multiple = request.clone();
                multiple.hits.push(multiple.hits[0].clone());
                assert!(apply_stroke(&mut s, multiple).is_err());
            }
            apply_stroke(&mut s, request)?;
            let frozen = &s.edit.as_ref().unwrap().history.current.frozen;
            if island {
                assert_eq!(frozen.len(), 4, "both triangles of the badge");
            }
            assert!(frozen.contains(&(badge[1].0 as usize)));
            assert_eq!(frozen.contains(&panel), through);
        }
        Ok(())
    }
    #[test]
    fn studio_dabs_use_original_points_discard_stale_edits_and_replay() -> Result<()> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let points = scene.garment_points.clone();
        let vertices = scene
            .garment()
            .unwrap()
            .faces
            .last()
            .unwrap()
            .vertices
            .map(|v| v.0);
        let request = |rev, tool: &str| StudioStroke {
            through: false,
            island: false,
            revision: rev,
            tool: tool.into(),
            radius: 20.,
            amount: 1.,
            weight: 0.5,
            bone: 0,
            delta: [0., 0., 0.0002],
            hits: vec![
                Dab {
                    vertices,
                    bary: [1., 0., 0.],
                },
                Dab {
                    vertices,
                    bary: [1., 0., 0.],
                },
            ],
        };
        let rev = |s: &Scene| s.edit.as_ref().unwrap().history.revision.0;
        let old = rev(&scene);
        for _ in 0..20 {
            let r = rev(&scene);
            apply_stroke(&mut scene, request(r, "move"))?;
            assert_eq!(rev(&scene), r + 1);
        }
        let current = scene.garment_points.clone();
        assert!(
            (current[vertices[0] as usize].z - points[vertices[0] as usize].z - 0.004).abs()
                < 1e-10
        );
        assert!(apply_stroke(&mut scene, request(old, "move")).is_err());
        let mut invalid = request(rev(&scene), "move");
        invalid.hits[1].vertices = [u32::MAX; 3];
        assert!(apply_stroke(&mut scene, invalid).is_err());
        assert_eq!(scene.garment_points, current);
        for _ in 0..10 {
            scene.edit.as_mut().unwrap().history.undo();
        }
        scene.seek(0)?;
        assert_ne!(scene.garment_points, current);
        for _ in 0..10 {
            scene.edit.as_mut().unwrap().history.redo();
        }
        scene.seek(0)?;
        assert_eq!(scene.garment_points, current);
        for tool in ["freeze", "move"] {
            let r = rev(&scene);
            apply_stroke(&mut scene, request(r, tool))?;
        }
        assert_eq!(scene.garment_points, current);
        Ok(())
    }
    #[test]
    fn strap_pair_is_one_atomic_undoable_stroke() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("two.obj");
        std::fs::write(
            &path,
            "v -0.07 1.15 0.20\nv -0.07 0.93 0.20\nv -0.06 1.15 0.20\nv 0.06 1.13 0.20\nv 0.06 0.92 0.20\nv 0.07 1.13 0.20\nf 1 2 3\nf 4 5 6\n",
        )?;
        let mut scene = Scene::import(&path, Some(p))?;
        author::batch(
            &mut scene,
            author::Operation::Transfer {
                distance_mm: 100.,
                pin: vec![],
            },
        )?;
        let current = |s: &Scene| s.edit.as_ref().unwrap().history.revision.0;
        let rev = current(&scene);
        let hits = scene
            .garment()
            .unwrap()
            .faces
            .iter()
            .map(|f| Dab {
                vertices: f.vertices.map(|v| v.0),
                bary: [0.5, 0., 0.5],
            })
            .collect::<Vec<_>>();
        let mut stroke = StudioStroke {
            through: false,
            island: false,
            revision: rev,
            tool: "pair".into(),
            radius: 20.,
            amount: 2.,
            weight: 1.,
            bone: 0,
            delta: [0.; 3],
            hits,
        };
        let mut bad = stroke.clone();
        bad.hits[1] = bad.hits[0].clone();
        assert!(apply_stroke(&mut scene, bad).is_err());
        assert_eq!(current(&scene), rev);
        assert!(
            scene
                .edit
                .as_ref()
                .unwrap()
                .history
                .current
                .movement
                .is_empty()
        );
        apply_stroke(&mut scene, stroke.clone())?;
        assert_eq!(current(&scene), rev + 1);
        let lower = scene
            .garment_points
            .iter()
            .enumerate()
            .filter(|(_, p)| p.y < 1.)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let released = scene
            .edit
            .as_ref()
            .unwrap()
            .history
            .current
            .movement
            .clone();
        assert_eq!(lower.len(), 2);
        assert_eq!(released.iter().filter(|&&w| w != 0).count(), 2);
        assert!(lower.iter().all(|&i| released[i] == 255));
        stroke.tool = "fixPair".into();
        stroke.revision = current(&scene);
        apply_stroke(&mut scene, stroke)?;
        let h = &mut scene.edit.as_mut().unwrap().history;
        assert!(h.current.movement.is_empty());
        h.undo();
        assert_eq!(h.current.movement, released);
        h.undo();
        assert!(h.current.movement.is_empty());
        Ok(())
    }
    #[test]
    fn rigid_part_joins_seams_respects_locks_and_undoes_in_one_step() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("badge.obj");
        std::fs::write(
            &path,
            concat!(
                "v -0.07 1.15 0.20\nv -0.07 0.93 0.20\nv -0.06 1.15 0.20\n",
                "v -0.06 1.15 0.20\nv -0.07 0.93 0.20\nv -0.06 0.93 0.20\n",
                "v 0.06 1.13 0.20\nv 0.06 0.92 0.20\nv 0.07 1.13 0.20\n",
                "f 1 2 3\nf 4 5 6\nf 7 8 9\n"
            ),
        )?;
        let mut scene = Scene::import(&path, Some(p))?;
        author::batch(
            &mut scene,
            author::Operation::Transfer {
                distance_mm: 100.,
                pin: vec![],
            },
        )?;
        let original = scene.garment().unwrap().clone();
        assert_eq!(original.positions.len(), 9);
        let rev = scene.edit.as_ref().unwrap().history.revision.0;
        let mut request = StudioStroke {
            through: false,
            island: true,
            revision: rev,
            tool: "rigid".into(),
            radius: 2.,
            amount: 1.,
            bone: 1,
            weight: 1.,
            delta: [0.; 3],
            hits: vec![Dab {
                vertices: original.faces[0].vertices.map(|v| v.0),
                bary: [1., 0., 0.],
            }],
        };
        let mut invalid = request.clone();
        invalid.island = false;
        assert!(apply_stroke(&mut scene, invalid).is_err());
        let mut invalid = request.clone();
        invalid.bone = usize::MAX;
        assert!(apply_stroke(&mut scene, invalid).is_err());
        let h = &mut scene.edit.as_mut().unwrap().history;
        h.current.movement = vec![190; 9].into();
        h.current.weight_locks = vec![(5, 1, 0.5)];
        assert!(apply_stroke(&mut scene, request.clone()).is_err());
        let h = &mut scene.edit.as_mut().unwrap().history;
        assert_eq!(h.revision.0, rev);
        assert!(h.current.frozen.is_empty());
        assert_eq!(&*h.current.movement, &[190; 9]);
        h.current.weight_locks.clear();
        apply_stroke(&mut scene, request.clone())?;
        let h = &mut scene.edit.as_mut().unwrap().history;
        assert_eq!(h.revision.0, rev + 1);
        assert_eq!(h.current.frozen, (0..6).collect());
        assert_eq!(&*h.current.movement, &[0, 0, 0, 0, 0, 0, 190, 190, 190]);
        let edited = scene.garment().unwrap().clone();
        assert_eq!(edited.positions, original.positions);
        for i in 0..6 {
            assert_eq!(
                edited.skin.at(VertexId(i)).unwrap(),
                &[ad_domain::Influence {
                    bone: BoneId(1),
                    weight: 1.
                }]
            );
        }
        for i in 6..9 {
            assert_eq!(edited.skin.at(VertexId(i)), original.skin.at(VertexId(i)));
        }
        let h = &mut scene.edit.as_mut().unwrap().history;
        h.undo();
        assert_eq!(h.current.solved.as_ref().unwrap().0.as_ref(), &original);
        assert!(h.current.frozen.is_empty());
        assert_eq!(&*h.current.movement, &[190; 9]);
        h.redo();
        assert_eq!(h.current.solved.as_ref().unwrap().0.as_ref(), &edited);
        request.revision = h.revision.0;
        apply_stroke(&mut scene, request.clone())?;
        request.bone = 0;
        assert!(apply_stroke(&mut scene, request.clone()).is_err());
        request.tool = "rigidFrozen".into();
        request.island = false;
        assert!(apply_stroke(&mut scene, request.clone()).is_err());
        request.hits.clear();
        apply_stroke(&mut scene, request)?;
        let h = &scene.edit.as_ref().unwrap().history;
        assert_eq!(h.current.frozen, (0..6).collect());
        assert_eq!(weight_at(scene.garment().unwrap(), 5, BoneId(0)), 1.);
        assert_eq!(
            scene.garment().unwrap().skin.at(VertexId(6)),
            original.skin.at(VertexId(6))
        );
        Ok(())
    }

    #[test]
    fn rigid_single_component_requires_an_explicit_frozen_selection() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("triangle.obj");
        std::fs::write(
            &path,
            "v -0.07 1.15 0.20\nv -0.07 0.93 0.20\nv -0.06 1.15 0.20\nf 1 2 3\n",
        )?;
        let mut scene = Scene::import(&path, Some(p))?;
        author::batch(
            &mut scene,
            author::Operation::Transfer {
                distance_mm: 100.,
                pin: vec![],
            },
        )?;
        let rev = scene.edit.as_ref().unwrap().history.revision.0;
        let mut request = StudioStroke {
            through: false,
            island: true,
            revision: rev,
            tool: "rigid".into(),
            radius: 2.,
            amount: 1.,
            bone: 1,
            weight: 1.,
            delta: [0.; 3],
            hits: vec![Dab {
                vertices: scene.garment().unwrap().faces[0].vertices.map(|v| v.0),
                bary: [1., 0., 0.],
            }],
        };
        assert!(apply_stroke(&mut scene, request.clone()).is_err());
        request.tool = "rigidFrozen".into();
        request.island = false;
        request.hits.clear();
        assert!(apply_stroke(&mut scene, request.clone()).is_err());
        let h = &mut scene.edit.as_mut().unwrap().history;
        assert_eq!(h.revision.0, rev);
        h.current.frozen.insert(0);
        h.current.weight_locks = vec![(0, 1, 1.)];
        h.current.movement = vec![200, 0, 0].into();
        apply_stroke(&mut scene, request)?;
        let h = &scene.edit.as_ref().unwrap().history;
        assert!(h.current.movement.is_empty());
        assert_eq!(h.current.frozen, [0].into());
        assert_eq!(h.current.weight_locks, [(0, 1, 1.)]);
        assert_eq!(weight_at(scene.garment().unwrap(), 0, BoneId(1)), 1.);
        Ok(())
    }

    #[test]
    fn studio_paint_normalizes_and_rejects_an_invalid_bone() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut s = Scene::import(&root.join("vest.obj"), Some(p))?;
        author::batch(
            &mut s,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let m = s.garment().unwrap();
        let i = (0..m.positions.len())
            .find(|&i| (0.25..0.75).contains(&weight_at(m, i, BoneId(0))))
            .unwrap();
        let face = m
            .faces
            .iter()
            .find(|f| f.vertices.contains(&VertexId(i as u32)))
            .unwrap();
        let original = m.clone();
        let dab = Dab {
            vertices: face.vertices.map(|v| v.0),
            bary: face.vertices.map(|v| f64::from(v.0 as usize == i)),
        };
        let mut stroke = StudioStroke {
            through: true,
            island: false,
            revision: s.edit.as_ref().unwrap().history.revision.0,
            tool: "target".into(),
            radius: 10.,
            amount: 1.,
            bone: usize::MAX,
            weight: 0.8,
            delta: [0.; 3],
            hits: vec![dab],
        };
        assert!(apply_stroke(&mut s, stroke.clone()).is_err());
        assert_eq!(s.garment().unwrap().skin, original.skin);
        let mut mask = stroke.clone();
        mask.tool = "loosen".into();
        apply_stroke(&mut s, mask.clone())?;
        let history = &s.edit.as_ref().unwrap().history;
        assert_eq!(history.current.movement[i], 204);
        mask.revision = history.revision.0;
        mask.tool = "pin".into();
        apply_stroke(&mut s, mask)?;
        let history = &s.edit.as_ref().unwrap().history;
        assert_eq!(
            history.current.movement.get(i).copied().unwrap_or_default(),
            0
        );
        assert_eq!(s.garment().unwrap().skin, original.skin);
        stroke.revision = history.revision.0;
        stroke.bone = 0;
        apply_stroke(&mut s, stroke)?;
        ad_interchange::validate_mesh(s.garment().unwrap())?;
        assert!((weight_at(s.garment().unwrap(), i, BoneId(0)) - 0.8).abs() < 1e-6);
        assert_eq!(s.garment_points, original.positions);
        s.edit.as_mut().unwrap().history.undo();
        assert_eq!(s.garment().unwrap().skin, original.skin);
        Ok(())
    }

    #[test]
    fn drag_moves_only_front_badge_and_undo_restores_exact_shape() -> Result<()> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let initial = scene.garment_points.clone();
        let ctx = Context::default();
        let mut camera = scene.camera();
        camera.ortho = true;
        camera.yaw = 0.;
        camera.pitch = 0.;
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.));
        let (p, v) = camera.matrices(rect);
        let m = p * v;
        let a = screen(rect, m, glam::Vec3::new(0.1, 1.426, 0.02));
        let b = a + Vec2::new(8., 0.);
        let c = a + Vec2::new(11., 0.);
        frame(&ctx, &mut scene, vec![Event::PointerMoved(a)], m);
        scene.brushes.tool = Tool::Move;
        frame(&ctx, &mut scene, vec![pointer(a, true)], m);
        frame(&ctx, &mut scene, vec![Event::PointerMoved(b)], m);
        frame(&ctx, &mut scene, vec![Event::PointerMoved(c)], m);
        assert!(scene.brushes.active());
        frame(&ctx, &mut scene, vec![pointer(c, false)], m);
        assert!(!scene.brushes.active());
        let delta = initial
            .iter()
            .zip(&scene.garment_points)
            .filter(|(p, q)| p != q)
            .collect::<Vec<_>>();
        assert_eq!(delta.len(), 1);
        assert!(delta[0].0.z > 0.019 && delta[0].1.x > delta[0].0.x);
        let g = scene.edit.as_mut().unwrap();
        assert_eq!(g.history.revision, Revision(1));
        g.history.undo();
        assert_eq!(g.positions(), initial);
        Ok(())
    }
    #[test]
    fn paused_stroke_replays_three_mm_and_leaves_other_vertices_untouched() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let clip = Arc::new(ad_interchange::load_clip(&root.join("hinge.json"), &p)?);
        let mut s = Scene::import(&root.join("vest.obj"), Some(p))?;
        author::batch(
            &mut s,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let rest = s.garment().unwrap().clone();
        s.edit.as_mut().unwrap().linked_clip = Some(clip.clone());
        s.clip = Some(clip.clone());
        s.seek(30)?;
        assert!(pose_history(&mut s, false).is_err());
        let before = s.garment_points.clone();
        let i = 32;
        let delta = DVec3::new(0.0018, 0.0024, 0.);
        let op = Stroke {
            base: before.clone(),
            revision: s.edit.as_ref().unwrap().history.revision,
            samples: [(i, (1., false))].into(),
            patch: Patch::new(&rest.faces, &before),
            start: Pos2::ZERO,
            hit: Contact {
                face: 0,
                depth: 0.,
                point: before[i],
                normal: DVec3::Z,
            },
        };
        s.garment_points[i] += delta;
        let b = Brushes {
            paused_edit: true,
            tool: Tool::Move,
            ..Default::default()
        };
        finish(&mut s, &b, op)?;
        let changed = s.garment().unwrap().clone();
        assert_eq!(rest.skin, changed.skin);
        assert_eq!(&rest.positions[..i], &changed.positions[..i]);
        assert_eq!(&rest.positions[i + 1..], &changed.positions[i + 1..]);
        assert_ne!(rest.positions[i], changed.positions[i]);
        let target = before[i] + delta;
        assert!(s.garment_points[i].distance(target) < 1e-10);
        pose_history(&mut s, false)?;
        assert_eq!(s.garment_points, before);
        pose_history(&mut s, true)?;
        assert!(s.garment_points[i].distance(target) < 1e-10);
        let dir = tempfile::tempdir()?;
        let file =
            Directory::create(&dir.path().join("paused"))?.save(&s.snapshot().unwrap(), false)?;
        let mut loaded = Scene::open(&file)?;
        assert_eq!(loaded.garment().unwrap(), &changed);
        loaded.clip = Some(clip);
        loaded.seek(30)?;
        assert!(loaded.garment_points[i].distance(target) < 1e-10);
        loaded.brushes.paused_edit = true;
        loaded.seek(0)?;
        assert!(!loaded.brushes.posing());
        Ok(())
    }
    #[test]
    fn add_subtract_and_smooth_use_falloff_and_one_undo_without_moving_points() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut s = Scene::import(&root.join("vest.obj"), Some(p))?;
        author::batch(
            &mut s,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let i = (0..s.garment_points.len())
            .find(|&i| {
                let w = weight_at(s.garment().unwrap(), i, BoneId(0));
                (0.25..0.75).contains(&w)
            })
            .unwrap();
        let original = s.garment().unwrap().clone();
        let w = weight_at(&original, i, BoneId(0));
        let sample = [(i, (0.5, false))].into();
        let mut brush = Brushes {
            weight: 0.25,
            mode: Paint::Add,
            ..Default::default()
        };
        paint(&mut s, &brush, &sample)?;
        assert!((weight_at(s.garment().unwrap(), i, BoneId(0)) - w - 0.125).abs() < 1e-6);
        brush.mode = Paint::Subtract;
        paint(&mut s, &brush, &sample)?;
        assert!((weight_at(s.garment().unwrap(), i, BoneId(0)) - w).abs() < 1e-6);
        brush.mode = Paint::Target;
        brush.weight = 0.9375;
        paint(&mut s, &brush, &[(i, (1., false))].into())?;
        let frozen = (i + 1) % original.positions.len();
        s.edit
            .as_mut()
            .unwrap()
            .history
            .current
            .frozen
            .insert(frozen);
        let before = s.snapshot().unwrap();
        brush.mode = Paint::Smooth;
        brush.weight = 0.5;
        paint(
            &mut s,
            &brush,
            &[(i, (1., false)), (frozen, (1., false))].into(),
        )?;
        let mesh = s.garment().unwrap();
        assert!(weight_at(mesh, i, BoneId(0)) < 0.9375);
        assert_eq!(mesh.positions, original.positions);
        assert_eq!(
            mesh.skin.at(VertexId(frozen as u32)),
            original.skin.at(VertexId(frozen as u32))
        );
        assert_eq!(s.snapshot().unwrap().revision.0, before.revision.0 + 1);
        s.edit.as_mut().unwrap().history.undo();
        assert_eq!(s.snapshot().unwrap().layout, before.layout);
        Ok(())
    }
    #[test]
    fn locks_and_freeze_survive_retransfer_and_reopen() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p))?;
        let transfer = || author::Operation::Transfer {
            distance_mm: 20.,
            pin: vec![],
        };
        author::batch(&mut scene, transfer())?;
        let mesh = scene.garment().unwrap();
        let source = (0..mesh.positions.len())
            .find(|&i| mesh.skin.at(VertexId(i as u32)).unwrap().len() > 1)
            .unwrap();
        let bone = mesh.skin.at(VertexId(source as u32)).unwrap()[0].bone;
        let brush = Brushes {
            bone: bone.0 as usize,
            weight: 0.75,
            ..Default::default()
        };
        paint(&mut scene, &brush, &[(source, (1., false))].into())?;
        assert_eq!(weight_at(scene.garment().unwrap(), source, bone), 0.75);
        let h = &mut scene.edit.as_mut().unwrap().history;
        h.begin();
        h.current.weight_locks.push((source, bone.0, 0.75));
        h.current.frozen.insert(source);
        h.commit();
        author::batch(&mut scene, transfer())?;
        let dir = tempfile::tempdir()?;
        let path = Directory::create(&dir.path().join("locked"))?
            .save(&scene.snapshot().unwrap(), false)?;
        let opened = Scene::open(&path)?;
        assert_eq!(weight_at(opened.garment().unwrap(), source, bone), 0.75);
        let layout = &opened.edit.as_ref().unwrap().history.current;
        assert!(layout.frozen.contains(&source));
        assert_eq!(layout.weight_locks, vec![(source, bone.0, 0.75)]);
        Ok(())
    }
}
