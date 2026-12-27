use super::*;
use ad_domain::{
    BoneId, Mesh, Revision, VertexId,
    kernel::{
        brush::{Area, Contact, Graph, Pointer, Sample, Stamp, Tool, fabric, stroke},
        topology::KernelError,
        viewport::Gesture,
        weights::{Brush, BrushResult, Paint, PreparedLocks},
    },
};
use ad_project::edit::Solved;
use egui::{Pos2, Rect};
use glam::{DVec3, Mat4};
use std::sync::Arc;

struct Stroke {
    graph: std::result::Result<Graph, KernelError>,
    panel: std::ops::Range<usize>,
    normals: Vec<DVec3>,
    start: Pos2,
    hit: Contact,
    base: Vec<DVec3>,
    revision: Revision,
    samples: Vec<Sample>,
    frozen: Vec<bool>,
}
impl Stroke {
    fn marks(&self) -> impl Iterator<Item = (usize, f64)> {
        self.samples.iter().map(|s| (s.vertex as usize, s.falloff))
    }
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
    fn paint(&self) -> Brush {
        Brush {
            mode: self.mode,
            bone: self.bone as u32,
            amount: self.weight,
        }
    }
    pub fn posing(&self) -> bool {
        self.paused_edit
    }
    pub fn reset_frame(&mut self) {
        self.stroke = None;
        self.tool = Tool::Orbit;
        self.paused_edit = false;
    }
    pub(super) fn stale(&self, revision: Revision) -> bool {
        self.stroke
            .as_ref()
            .is_some_and(|stroke| stroke.revision != revision)
    }
    pub fn enabled(&self) -> bool {
        self.tool != Tool::Orbit
    }
    pub fn overlay(
        &self,
        frozen: &std::collections::BTreeSet<usize>,
        out: &mut [[f32; 3]],
    ) -> Option<BoneId> {
        ad_domain::kernel::viewport::mark_brush(
            out,
            frozen,
            self.stroke.iter().flat_map(Stroke::marks),
        );
        (self.tool == Tool::Paint).then_some(BoneId(self.bone as u32))
    }
    pub fn active(&self) -> bool {
        self.stroke.is_some()
    }
}
fn error(msg: &str) -> Error {
    Error::new("AD_BRUSH", msg)
}

fn failed_stamp(reason: KernelError) -> Error {
    let detail = match reason {
        KernelError::Capacity => "insufficient memory for this brush",
        KernelError::Rejected => "the brush could not evaluate this surface",
        KernelError::RuntimeFailure => "the brush engine failed",
        KernelError::MalformedOutput => "the brush returned invalid samples",
    };
    Error::new("AD_BRUSH", format!("Stroke discarded because {detail}."))
}

fn max_influences(s: &Scene) -> usize {
    s.profile
        .as_ref()
        .and_then(|p| p.meta["max_garment_influences"].as_u64())
        .unwrap_or(8)
        .min(8) as usize
}
enum Display {
    Reference,
    Preview,
    Replay(Vec<DVec3>),
}

fn commit(s: &mut Scene, mesh: Mesh, display: Display) {
    let h = &mut s.edit.as_mut().unwrap().history;
    h.begin();
    match display {
        Display::Reference => s.garment_points = mesh.positions.clone(),
        Display::Replay(points) => s.garment_points = points,
        Display::Preview => {}
    }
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
fn edited(mesh: &Mesh, positions: Vec<DVec3>, skin: ad_domain::Skin) -> Mesh {
    Mesh {
        positions,
        faces: mesh.faces.clone(),
        corners: mesh.corners.clone(),
        slots: mesh.slots,
        uv_sets: mesh.uv_sets,
        skin,
    }
}

fn reweighted(mesh: &Mesh, skin: ad_domain::Skin) -> Result<Mesh> {
    let next = edited(mesh, mesh.positions.clone(), skin);
    ad_interchange::validate_mesh(&next)?;
    Ok(next)
}
fn paint_patch(
    s: &mut Scene,
    brush: Brush,
    sample: impl Iterator<Item = (usize, f64)>,
    patch: Option<&Graph>,
) -> Result<String> {
    let current = s.garment().unwrap();
    let layout = &s.edit.as_ref().unwrap().history.current;
    let locked = PreparedLocks::new(
        &layout.weight_locks,
        current.positions.len(),
        current.skin.bones,
    )
    .ok_or_else(|| error("Incompatible locks"))?;
    let smoothing = brush.mode == Paint::Smooth;
    let built = if smoothing && patch.is_none() {
        let active = s.selection().unwrap_or(0..current.faces.len());
        let faces = current
            .faces
            .get(active)
            .ok_or_else(|| error("Select a valid garment part."))?;
        Some(Graph::new(faces, current.positions.len()).map_err(failed_stamp)?)
    } else {
        None
    };
    let result = brush
        .apply_sorted(
            &current.skin,
            locked,
            sample,
            &layout.frozen,
            patch.or(built.as_ref()),
            max_influences(s),
        )
        .ok_or_else(|| {
            if smoothing {
                error("Smoothing would violate a lock or influence limit.")
            } else {
                error("Cannot normalize this stroke. Add another influence or unlock the vertex.")
            }
        })?;
    let BrushResult::Edited(skin, changed) = result else {
        return Ok("No editable weights changed.".into());
    };
    let next = reweighted(current, skin)?;
    commit(s, next, Display::Reference);
    let action = if smoothing { "Smoothed" } else { "Painted" };
    Ok(format!(
        "{action} {changed} vertices. Preview the clip again."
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
                    paint_patch(s, b.paint(), std::iter::once((i, 1.)), None).unwrap_or_else(|e| e.to_string());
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
    pub(super) fn pointer(&self, pos: Pos2) -> Pointer {
        Pointer {
            matrix: self.m.to_cols_array(),
            mid: self.rect.center().into(),
            size: self.rect.size().into(),
            cursor: pos.into(),
        }
    }

    fn hit(
        &self,
        s: &Scene,
        pos: Pos2,
        points: &[DVec3],
        radius: f64,
    ) -> Option<(Contact, f32, usize)> {
        let faces = &s.garment()?.faces;
        let body = match &s.profile {
            Some(p) if s.body_visible && s.view.opacity > 0. => (
                s.body_points.as_slice(),
                p.body.faces.as_slice(),
                s.mask.hidden_faces(),
            ),
            _ => (&[][..], &[][..], &[][..]),
        };
        self.pointer(pos).pick(
            (points, faces),
            body,
            s.isolated().unwrap_or(0..faces.len()),
            s.view.plane(),
            radius,
            &s.garment_points,
        )
    }
}
fn pose_history(s: &mut Scene, redo: bool) -> Result<()> {
    if s.brushes.active() {
        return Err(error("Finish the stroke first."));
    }
    let h = &s.edit.as_ref().unwrap().history;
    if !h.can_replay_weighted(redo) {
        return Err(error(
            "Return to Reference for earlier edits or a change of weights.",
        ));
    }
    s.step_history(redo, s.index)?;
    s.brushes.paused_edit = true;
    s.brushes.status = "Recheck motion after editing.".into();
    Ok(())
}
fn finish(s: &mut Scene, b: &Brushes, stroke: Stroke) -> Result<String> {
    use stroke::Release;
    let mesh = s.garment().unwrap();
    let profile = s.profile.as_ref();
    let clip = s.clip.as_ref();
    let pose = clip.and_then(|c| c.samples.frame(s.index));
    let q = stroke::StrokeFinish {
        tool: b.tool as u8,
        hits: stroke.samples.len(),
        animated: clip.is_some().into(),
        paused: b.paused_edit.into(),
        profile: profile.is_some().into(),
        matched: clip
            .zip(profile)
            .is_some_and(|(c, p)| c.profile_hash == p.hash)
            .into(),
        frame: pose.is_some().into(),
        weighted: (mesh.skin.bones > 0).into(),
        reference: 0,
    };
    let draft = &s.edit.as_ref().unwrap().draft.mesh.faces;
    let (release, note) = q
        .review(&stroke.base, &s.garment_points, &mesh.faces, draft)
        .map_err(failed_stamp)?;
    match release {
        Release::Keep => Ok(note),
        Release::Reject => Err(error(&note)),
        Release::Paint => paint_patch(
            s,
            b.paint(),
            stroke.marks(),
            Some(stroke.graph.as_ref().map_err(|e| failed_stamp(*e))?),
        ),
        Release::Freeze | Release::Thaw => Ok(freeze_points(
            s,
            release == Release::Freeze,
            stroke.marks().map(|(i, _)| i),
        )),
        Release::Shape => {
            let next = edited(mesh, s.garment_points.clone(), mesh.skin.clone());
            commit_shape(s, next, Display::Preview, note)
        }
        Release::Pose => {
            let (p, pose) = profile
                .zip(pose)
                .ok_or_else(|| failed_stamp(KernelError::MalformedOutput))?;
            let change = ad_motion::pose::correct_pose(
                mesh,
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
            let (release, note) = stroke::StrokeFinish { reference: 1, ..q }
                .review(&mesh.positions, &change.positions, &mesh.faces, draft)
                .map_err(failed_stamp)?;
            if release != Release::Shape {
                return Err(error(&note));
            }
            let next = edited(mesh, change.positions, mesh.skin.clone());
            let shown = next
                .deform(&p.rig, pose)
                .ok_or_else(|| error("Cannot replay the new shape"))?;
            commit_shape(s, next, Display::Replay(shown), note)
        }
    }
}

fn freeze_points(s: &mut Scene, freeze: bool, points: impl Iterator<Item = usize>) -> String {
    let h = &mut s.edit.as_mut().unwrap().history;
    h.begin();
    for i in points {
        if freeze {
            h.current.frozen.insert(i);
        } else {
            h.current.frozen.remove(&i);
        }
    }
    h.commit();
    s.work.status.clear();
    format!("{} frozen vertices", h.current.frozen.len())
}

// The displayed geometry and history stay unchanged until both the basis
// and the complete replacement mesh have passed validation.
fn commit_shape(s: &mut Scene, mut mesh: Mesh, display: Display, note: String) -> Result<String> {
    ad_import::refresh_basis(&s.edit.as_ref().unwrap().draft.mesh, &mut mesh)?;
    ad_interchange::validate_mesh(&mesh)?;
    commit(s, mesh, display);
    Ok(note)
}

// A drag owns the adjacency and normal frame of the original selection.
// Only signed offsets need normals, even if the tool changes mid-stroke.
fn advance(
    s: &mut Scene,
    b: &mut Brushes,
    hits: [Option<Contact>; 2],
    pointer: Pointer,
    first: bool,
) {
    let Some(mut stroke) = b.stroke.take() else {
        return;
    };
    s.dirty = true;
    let mut stamp = |d: &mut Stroke| {
        let graph = d.graph.as_ref().map_err(|e| failed_stamp(*e))?;
        let g = s.edit.as_ref().ok_or_else(|| error("Choose a garment."))?;
        let faces = &g.draft.mesh.faces;
        if matches!(b.tool, Tool::Inflate | Tool::Deflate) && d.normals.is_empty() {
            let panel = faces
                .get(d.panel.clone())
                .ok_or_else(|| failed_stamp(KernelError::Rejected))?;
            let mut normals = Vec::new();
            ad_domain::kernel::topology::normal_buffer(&d.base, panel, &mut normals)
                .map_err(failed_stamp)?;
            d.normals = normals;
        }
        let range = s.selection().unwrap_or(0..faces.len());
        graph
            .frame(
                (&d.base, &faces[range]),
                &d.normals,
                Area::new(hits, b.radius_mm * 0.001, s.view.plane(), b.symmetric).gesture(
                    b.tool,
                    b.paused_edit,
                    b.amount_mm,
                    b.strength,
                ),
                Stamp::Preview(
                    pointer,
                    d.start.into(),
                    d.hit.point,
                    first,
                    &mut s.garment_points,
                ),
                &d.frozen,
                &mut d.samples,
            )
            .map_err(failed_stamp)
    };
    match stamp(&mut stroke) {
        Ok(_) => b.stroke = Some(stroke),
        Err(e) => {
            s.garment_points = stroke.base;
            b.status = e.to_string();
        }
    }
}

pub(super) fn cancel(s: &mut Scene) {
    if s.brushes.active() {
        let mut b = std::mem::take(&mut s.brushes);
        discard_stroke(s, &mut b);
        s.brushes = b;
    }
}

fn discard_stroke(s: &mut Scene, b: &mut Brushes) {
    if let Some(stroke) = b.stroke.take() {
        if s.clip.is_some()
            || s.edit
                .as_ref()
                .is_some_and(|g| g.history.revision == stroke.revision && !g.history.preview())
        {
            s.garment_points = stroke.base;
        } else if let Some(g) = &s.edit {
            match g.try_positions() {
                Ok(points) => s.garment_points = points,
                Err(error) => b.status = error.to_string(),
            }
        }
        s.dirty = true;
    }
}

fn update(
    s: &mut Scene,
    b: &mut Brushes,
    ui: &Ui,
    response: &egui::Response,
    v: &View,
    action: Gesture,
) {
    if action == Gesture::Idle {
        return;
    }
    if matches!(action, Gesture::Select | Gesture::Cancel) {
        discard_stroke(s, b);
        if action == Gesture::Cancel {
            b.tool = Tool::Orbit;
        }
        if response.clicked()
            && s.garment_visible
            && let Some(pos) = response.interact_pointer_pos()
            && let Some((hit, _, vertex)) = v.hit(s, pos, &s.garment_points, 0.)
        {
            s.vertex = vertex;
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
    let Some(pos) = pointer.filter(|_| action != Gesture::Lost) else {
        if let Some(stroke) = b.stroke.take() {
            s.garment_points = stroke.base;
            s.dirty = true;
        }
        return;
    };
    let radius = b.radius_mm * 0.001;
    let start = matches!(action, Gesture::Begin | Gesture::Tap);
    let end = matches!(action, Gesture::Finish | Gesture::Tap);
    let p = if start {
        ui.input(|i| i.pointer.press_origin()).unwrap_or(pos)
    } else {
        pos
    };
    let painter = ui.painter_at(v.rect);
    let points = b.stroke.as_ref().map_or(&s.garment_points, |d| &d.base);
    let Some(g) = &s.edit else {
        discard_stroke(s, b);
        return;
    };
    let faces = &g.draft.mesh.faces;
    let range = s.selection().unwrap_or(0..faces.len());
    let hit = v
        .hit(s, p, points, radius)
        .filter(|(h, ..)| range.contains(&h.face));
    if let Some((h, pixels, vertex)) = hit {
        painter.circle_stroke(pos, pixels, egui::Stroke::new(1.6, AMBER));
        if start {
            s.vertex = vertex;
            b.stroke = Some(Stroke {
                graph: Graph::new(&faces[range.clone()], points.len()),
                panel: range.clone(),
                normals: Vec::new(),
                start: p,
                hit: h,
                base: points.clone(),
                revision: g.history.revision,
                samples: Vec::new(),
                frozen: if g.history.current.frozen.is_empty() {
                    Vec::new()
                } else {
                    g.history.current.frozen_mask(points.len())
                },
            });
        }
    } else {
        painter.circle_stroke(pos, 5., egui::Stroke::new(1., MUTED));
    }
    let primary = hit.map(|(mut h, ..)| {
        h.face -= range.start;
        h
    });
    advance(s, b, [primary, None], v.pointer(pos), start);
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
pub fn interact(
    s: &mut Scene,
    ui: &Ui,
    response: &egui::Response,
    rect: Rect,
    m: Mat4,
    action: Gesture,
) {
    let mut b = std::mem::take(&mut s.brushes);
    let before = (b.tool, b.active());
    update(s, &mut b, ui, response, &View { rect, m }, action);
    s.dirty |= before != (b.tool, b.active());
    s.brushes = b;
}

/// Studio sends the three original point IDs and barycentric coordinates of
/// each visible hit. GPU vertex order changes at UV seams and between slots.
fn read_hits<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Vec<stroke::Hit>, D::Error> {
    #[derive(serde::Deserialize)]
    struct Dab {
        vertices: [u32; 3],
        bary: [f64; 3],
    }
    struct Hits;
    impl<'de> serde::de::Visitor<'de> for Hits {
        type Value = Vec<stroke::Hit>;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a sequence")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut hits =
                Vec::with_capacity(seq.size_hint().unwrap_or(0).min(stroke::MAX_HITS + 1));
            // Retain one excess hit so Blood reports the normal size error.
            // Parse the tail too, preserving malformed IPC errors and precedence.
            while let Some(Dab { vertices, bary }) = seq.next_element()? {
                if hits.len() <= stroke::MAX_HITS {
                    hits.push(stroke::Hit { vertices, bary });
                }
            }
            Ok(hits)
        }
    }
    input.deserialize_seq(Hits)
}
#[derive(serde::Deserialize, Clone)]
pub(crate) struct StudioStroke {
    #[serde(default)]
    through: bool,
    #[serde(default)]
    island: bool,
    revision: u64,
    pub(crate) tool: String,
    radius: f64,
    amount: f64,
    weight: f64,
    bone: usize,
    delta: [f64; 3],
    #[serde(deserialize_with = "read_hits")]
    hits: Vec<stroke::Hit>,
}
fn set_movement(s: &mut Scene, values: Vec<u8>) {
    let history = &mut s.edit.as_mut().unwrap().history;
    history.begin();
    history.current.movement = values.into();
    history.commit();
}

pub(crate) fn fabric_preset(s: &mut Scene, automatic: bool) -> Result<()> {
    let Some((mesh, edit)) = s
        .garment()
        .filter(|m| m.skin.bones != 0)
        .zip(s.edit.as_ref())
    else {
        return Err(error("Transfer weights before adding secondary movement."));
    };
    let mask = if automatic {
        let bones = s.profile.as_ref().map_or(&[][..], |p| p.rig.0.as_slice());
        fabric::preset(
            &s.garment_points,
            &mesh.skin,
            bones,
            &edit.history.current.frozen,
        )
        .map_err(stroke_error)?
    } else {
        Vec::new()
    };
    set_movement(s, mask);
    Ok(())
}

fn stroke_error(failure: stroke::Failure) -> Error {
    use stroke::Failure::*;
    match failure {
        Detail(text) => error(&text),
        Flat => error("Paint movement by hand on flat garments."),
        Kernel(reason) => failed_stamp(reason),
    }
}

// Use the same height-based fixtures as the Rust reference. The second
// corner absorbs the last rounding bit when the interpolated pin lies on
// the edge between the first and third corners.
#[cfg(test)]
fn from_anchor(
    points: &[DVec3],
    faces: &[ad_domain::Face],
    face: [u32; 3],
    height: f64,
    cord: bool,
    repin: Option<(&[u8], &std::collections::BTreeSet<usize>)>,
) -> Result<Vec<(usize, f64)>> {
    let source = ad_domain::Face {
        vertices: [face[0], face[2], face[1]].map(VertexId),
        slot: 0,
    };
    let [a, b, c] = source.vertices.map(|i| points[i.0 as usize].y);
    let t = (height - a) / (b - a);
    let y = a * (1. - t) + b * t;
    let residual = if c != 0. { (height - y) / c } else { 0. };
    assert_eq!(y + c * residual, height);
    // A permutation of a fixture triangle leaves the brush edges unchanged.
    let mut panel = faces.to_vec();
    let dab = stroke::Hit {
        vertices: source.vertices.map(|id| id.0),
        bary: [1. - t, t, residual],
    };
    panel.push(source);
    let empty = Default::default();
    let (mask, frozen) = repin.unwrap_or((&[], &empty));
    let path = fixture_stroke(
        if cord { "cord" } else { "hem" },
        stroke::Input {
            delta: DVec3::ZERO,
            radius: 25.,
            amount: 1.,
            weight: 1.,
            bone: 0,
            bones: 1,
            hits: 1,
            through: 0,
            island: 0,
            ..Default::default()
        },
    )
    .map_err(stroke_error)?;
    let applied = path
        .apply((points, &panel), &[dab], mask, frozen)
        .map_err(stroke_error)?;
    Ok(applied
        .weights
        .into_iter()
        .enumerate()
        .filter(|&(_, w)| w >= 0.)
        .collect())
}

// A rigid attachment is an ordinary single-bone skin plus protected points.
// Prepare everything before opening history so the weight, movement and
// protection edits travel together through undo, redo and brush cancellation.
fn make_rigid(s: &mut Scene, bone: usize, part: Option<(Vec<usize>, &[f64])>) -> Result<String> {
    use ad_domain::kernel::weights::{RigidError, rigid};
    let mesh = s.garment().unwrap();
    let layout = &s.edit.as_ref().unwrap().history.current;
    if bone >= mesh.skin.bones as usize {
        return Err(error("Transfer weights and select a bone first."));
    }
    let component = part.is_some();
    let Some(edit) = rigid(
        &mesh.skin,
        BoneId(bone as u32),
        max_influences(s),
        &layout.weight_locks,
        &layout.frozen,
        &layout.movement,
        part,
    ).map_err(|reason| error(match reason {
        RigidError::Empty => "Freeze the points to attach first.",
        RigidError::Entire => "This selects the entire garment. Freeze just the points you want to attach.",
        RigidError::InvalidLocks => "Incompatible locks.",
        RigidError::Locked => "A weight lock prevents this attachment. Unlock it first.",
        RigidError::Frozen => "This part contains frozen points with other weights. Use Sculpt > Unfreeze first or attach the frozen selection.",
        RigidError::Invalid => "Cannot assign the selected bone.",
    }))? else {
        return Ok("Already attached to this bone.".into());
    };
    let next = reweighted(mesh, edit.skin)?;
    let total = edit.selected.len();
    let h = &mut s.edit.as_mut().unwrap().history;
    h.begin();
    if component {
        h.current.frozen.extend(edit.selected);
    }
    h.current.movement = edit.movement.into();
    h.current.solved = Some(Solved(Arc::new(next)));
    h.commit();
    s.work.status.clear();
    s.dirty = true;
    Ok(format!("Attached and froze {total} points."))
}

impl StudioStroke {
    pub(crate) fn input(
        &self,
        bones: u32,
        history: &ad_project::edit::History,
        animated: bool,
    ) -> stroke::Input {
        stroke::Input {
            delta: DVec3::from_array(self.delta),
            radius: self.radius,
            amount: self.amount,
            weight: self.weight,
            bone: self.bone,
            bones: bones as usize,
            hits: self.hits.len(),
            through: self.through.into(),
            island: self.island.into(),
            requested: self.revision,
            current: history.revision.0,
            preview: history.preview().into(),
            animated: animated.into(),
        }
    }

    #[cfg(test)]
    fn plan(
        &self,
        bones: u32,
        history: &ad_project::edit::History,
        animated: bool,
    ) -> Result<stroke::Path> {
        fixture_stroke(&self.tool, self.input(bones, history, animated)).map_err(stroke_error)
    }
}

#[cfg(test)]
fn fixture_stroke(
    name: &str,
    input: stroke::Input,
) -> std::result::Result<stroke::Path, stroke::Failure> {
    use ad_domain::kernel::studio::{self, Operator, StudioTransaction};
    let mut layer = StudioTransaction::default();
    layer.count = 1;
    layer.shown = 1;
    let op = Some(Operator::Stroke(input));
    let (plan, _) = studio::transaction("Brush", op, None, layer, name, &[], &mut [])
        .ok_or(KernelError::Rejected)?;
    plan.tool.map_err(stroke::Failure::Detail)?;
    plan.stroke.ok_or(KernelError::MalformedOutput.into())
}

#[cfg(test)]
fn apply_stroke(s: &mut Scene, request: StudioStroke) -> Result<String> {
    let g = s.edit.as_ref().ok_or_else(|| error("Choose a garment."))?;
    let mesh = s.garment().unwrap();
    let path = request.plan(mesh.skin.bones, &g.history, s.clip.is_some())?;
    execute_stroke(s, request, path)
}

pub(crate) fn execute_stroke(
    s: &mut Scene,
    request: StudioStroke,
    path: stroke::Path,
) -> Result<String> {
    use stroke::Edit;
    let g = s.edit.as_ref().ok_or_else(|| error("Choose a garment."))?;
    let mesh = s.garment().unwrap();
    if path.rigid_frozen() {
        return make_rigid(s, request.bone, None);
    }
    let faces = &mesh.faces;
    let base = &s.garment_points;
    let layout = &g.history.current;
    let applied = path
        .apply(
            (base, faces),
            &request.hits,
            &layout.movement,
            &layout.frozen,
        )
        .map_err(stroke_error)?;
    let weights = &applied.weights;
    let touched = weights
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, w)| w >= 0.);
    // Only weight smoothing needs adjacency after sampling. Release the
    // graph before allocating any replacement geometry.
    let graph = applied
        .graph
        .filter(|_| matches!(applied.edit, Edit::Paint(Paint::Smooth)));
    match applied.edit {
        Edit::Paint(mode) => paint_patch(
            s,
            Brush {
                mode,
                amount: request.weight,
                bone: request.bone as u32,
            },
            touched,
            graph.as_ref(),
        ),
        Edit::Empty | Edit::Still | Edit::Border | Edit::Unchanged => Ok(applied.note),
        Edit::Inverted | Edit::Unweighted => Err(error(&applied.note)),
        Edit::Fabric => {
            set_movement(s, applied.movement);
            Ok(applied.note)
        }
        Edit::Rigid => make_rigid(s, request.bone, Some((applied.leaders, weights))),
        Edit::Sculpt => {
            drop((applied.weights, applied.leaders));
            let next = edited(mesh, applied.points, mesh.skin.clone());
            commit_shape(s, next, Display::Reference, applied.note)
        }
        Edit::Freeze | Edit::Thaw => {
            drop(applied.leaders);
            let freeze = matches!(applied.edit, Edit::Freeze);
            Ok(freeze_points(s, freeze, touched.map(|(i, _)| i)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_project::storage::Directory;
    use egui::{Context, Event, RawInput};
    use std::collections::BTreeMap;
    use stroke::Hit as Dab;

    fn paint(s: &mut Scene, b: &Brushes, sample: &BTreeMap<usize, (f64, bool)>) -> Result<String> {
        paint_patch(
            s,
            b.paint(),
            sample.iter().map(|(&i, &(w, _))| (i, w)),
            None,
        )
    }

    #[test]
    fn stroke_reader_keeps_the_limit_error_and_checks_the_entire_payload() {
        let hit = serde_json::json!({"vertices": [2, 0, 1], "bary": [-0.0, 0.25, 0.75]});
        let request = |hits| {
            serde_json::json!({
                "revision": 1, "tool": "move", "radius": 4., "amount": 1., "weight": 0.5,
                "bone": 0, "delta": [0., 0., 0.], "hits": hits,
            })
        };
        let data = request(vec![hit.clone(); 1024]);
        let valid: StudioStroke =
            serde_json::from_slice(&serde_json::to_vec(&data).unwrap()).unwrap();
        let history = ad_project::edit::History::new(
            ad_project::edit::Layout::new(1),
            Revision(valid.revision),
        );
        assert!(valid.plan(0, &history, false).is_ok());
        assert_eq!(valid.hits.len(), 1024);
        assert_eq!(valid.hits[1023].vertices, [2, 0, 1]);
        assert_eq!(valid.hits[1023].bary[0].to_bits(), (-0.0f64).to_bits());
        let mut too_many = vec![hit; 4096];
        let long: StudioStroke = serde_json::from_value(request(too_many.clone())).unwrap();
        assert_eq!(long.hits.len(), 1025);
        assert_eq!(
            long.plan(0, &history, false).err().unwrap().detail,
            "Invalid brush size or displacement."
        );
        let changed = "The garment changed. Start a new stroke.";
        assert_eq!(long.plan(0, &history, true).err().unwrap().detail, changed);
        let mut history = history;
        history.begin();
        assert_eq!(long.plan(0, &history, false).err().unwrap().detail, changed);
        assert!(history.preview());
        history.cancel();
        history.revision = Revision(u64::MAX);
        assert_eq!(long.plan(0, &history, false).err().unwrap().detail, changed);
        assert!(!history.can_step(false));
        too_many[4095]["vertices"] = serde_json::json!([0, 1]);
        assert!(serde_json::from_value::<StudioStroke>(request(too_many)).is_err());
    }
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
        let skin = ad_domain::Skin {
            bones: 5,
            offsets: vec![0, 1, 2, 3, 4, 5, 5],
            influences: (0..5)
                .map(|id| ad_domain::Influence {
                    bone: BoneId(id),
                    weight: 1.,
                })
                .collect(),
        };
        let mut points = [DVec3::ZERO; 6];
        points[5] = DVec3::Y;
        let mask = fabric::preset(&points, &skin, &rig.0, &Default::default()).unwrap();
        assert_eq!(mask, [255, 0, 0, 255, 0, 0]);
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
        let pick = |cord| from_anchor(&points, &faces, [0, 1, 2], 0.1, cord, None);
        let strap: BTreeMap<_, _> = pick(true)?.into_iter().collect();
        assert_eq!(strap.len(), 4);
        assert_eq!(strap[&0], 0.);
        assert!((0.4..0.6).contains(&strap[&2]));
        assert_eq!(strap[&3], 1.);
        assert!(from_anchor(&points, &faces, [4, 5, 6], 0.1, true, None).is_err());
        assert!(from_anchor(&points, &faces, [2, 1, 3], 0.009, true, None).is_err());
        let hem: BTreeMap<_, _> = pick(false)?.into_iter().collect();
        assert_eq!(hem.len(), 7);
        assert_eq!(hem[&6], 1.);
        assert!(hem[&2] < strap[&2]);

        let previous = [50, 55, 190, 255, 25, 30, 240, 0, 60];
        let lower = from_anchor(
            &points,
            &faces,
            [1, 2, 3],
            0.065,
            true,
            Some((&previous, &Default::default())),
        )?;
        let next: BTreeMap<_, _> = lower.into_iter().collect();
        assert_eq!(next.len(), 4);
        assert_eq!((next[&0], next[&1], next[&3]), (0., 0., 1.));
        let lower = from_anchor(
            &points,
            &faces,
            [1, 2, 3],
            0.065,
            true,
            Some((&previous, &[0].into())),
        )?;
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
            let projected = s
                .camera()
                .interactive(s, false, &response, rect, &[])
                .unwrap();
            interact(s, ui, &response, rect, m, projected.gesture());
        });
        output.textures_delta.clear();
    }
    #[test]
    fn cut_and_isolation_pick_the_visible_layer_without_editing_the_mesh() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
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
            let pick = |s: &Scene| view.hit(s, cursor, &s.garment_points, 0.).map(|(h, ..)| h);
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
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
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
    fn rejected_mirror_or_sculpt_restores_the_entire_drag() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let base = scene.garment_points.clone();
        let revision = scene.edit.as_ref().unwrap().history.revision;
        let hit = Contact {
            face: 0,
            point: base[scene.garment().unwrap().faces[0].vertices[0].0 as usize],
            normal: DVec3::Z,
            depth: 0.,
        };
        let view = View {
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.)),
            m: Mat4::IDENTITY,
        };
        for fail_mirror in [true, false] {
            let mut b = Brushes {
                tool: Tool::Inflate,
                symmetric: true,
                stroke: Some(Stroke {
                    graph: Graph::new(&scene.garment().unwrap().faces, base.len()),
                    panel: 0..scene.garment().unwrap().faces.len(),
                    normals: Vec::new(),
                    start: Pos2::ZERO,
                    hit,
                    base: base.clone(),
                    revision,
                    samples: Vec::new(),
                    frozen: Vec::new(),
                }),
                ..Brushes::default()
            };
            let display = scene.garment_points.as_ptr();
            advance(
                &mut scene,
                &mut b,
                [Some(hit), None],
                view.pointer(Pos2::ZERO),
                true,
            );
            assert_eq!(scene.garment_points.as_ptr(), display);
            assert_eq!(b.stroke.as_ref().unwrap().normals.len(), base.len());
            assert_ne!(scene.garment_points, base);
            let mirror = if fail_mirror {
                Some(Contact {
                    point: DVec3::INFINITY,
                    ..hit
                })
            } else {
                // Force the sculpt kernel to reject its normal count after
                // the second footprint has already succeeded.
                b.stroke.as_mut().unwrap().normals.pop();
                None
            };
            advance(
                &mut scene,
                &mut b,
                [Some(hit), mirror],
                view.pointer(Pos2::ZERO),
                false,
            );
            assert!(!b.active());
            assert!(b.status.contains("Stroke discarded"));
            assert_eq!(scene.garment_points, base);
            assert_eq!(scene.edit.as_ref().unwrap().history.revision, revision);
        }
        Ok(())
    }

    #[test]
    fn studio_rejects_a_failed_second_footprint_without_freezing_the_first() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let mesh = scene.garment().unwrap();
        let first = mesh.faces[0].vertices.map(|v| v.0);
        let last = mesh.faces.last().unwrap().vertices.map(|v| v.0);
        let revision = scene.edit.as_ref().unwrap().history.revision;
        // A bad coordinate in the second, disconnected panel produces a
        // rejected footprint. The first face still has a valid full stamp.
        scene.garment_points[last[0] as usize].x = f64::INFINITY;
        let before = scene.garment_points.clone();
        let dab = |vertices| Dab {
            vertices,
            bary: [1., 0., 0.],
        };
        let request = StudioStroke {
            through: false,
            island: false,
            revision: revision.0,
            tool: "freeze".into(),
            radius: 25.,
            amount: 1.,
            weight: 0.5,
            bone: 0,
            delta: [0.; 3],
            hits: vec![dab(first), dab(last)],
        };
        let result = apply_stroke(&mut scene, request).unwrap_err();
        assert_eq!(result.code, "AD_BRUSH");
        assert!(result.detail.contains("Stroke discarded"));
        let history = &scene.edit.as_ref().unwrap().history;
        assert_eq!(history.revision, revision);
        assert!(history.current.frozen.is_empty());
        assert_eq!(scene.garment_points, before);
        Ok(())
    }

    #[test]
    fn studio_dabs_use_original_points_discard_stale_edits_and_replay() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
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
        // The badge is unweighted. Its centre has no vertex in a 1 mm dab.
        let mut pin = request(old, "pin");
        pin.radius = 1.;
        pin.hits[0].bary = [0.5, 0.5, 0.];
        pin.hits.truncate(1);
        assert_eq!(
            apply_stroke(&mut scene, pin.clone())?,
            "No points in reach. Increase the brush radius or choose Connected part."
        );
        pin.hits[0].bary = [1., 0., 0.];
        assert_eq!(
            apply_stroke(&mut scene, pin).unwrap_err().detail,
            "Transfer weights before painting movement."
        );
        let mut flip = request(old, "move");
        flip.radius = 1.;
        let [a, b, _] = vertices.map(|v| points[v as usize]);
        flip.delta = ((b - a) * 1.5).to_array();
        assert_eq!(
            apply_stroke(&mut scene, flip).unwrap_err().detail,
            "Stroke would invert a triangle. Reduce the displacement."
        );
        assert_eq!(rev(&scene), old);
        assert_eq!(scene.garment_points, points);
        assert!(!scene.edit.as_ref().unwrap().history.preview());
        // Validation follows the original hit order even when the lookup
        // sorts a missing triangle ahead of the invalid barycentrics.
        let mut bad = request(old, "move");
        bad.hits[0].bary = [0.7, 0.4, 0.];
        bad.hits[1].vertices = [0; 3];
        let first = apply_stroke(&mut scene, bad.clone()).unwrap_err();
        assert_eq!(first.detail, "Invalid surface point.");
        bad.hits.swap(0, 1);
        let second = apply_stroke(&mut scene, bad).unwrap_err();
        assert_eq!(second.detail, "The surface changed. Start a new stroke.");
        assert_eq!(rev(&scene), old);
        assert_eq!(scene.garment_points, points);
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let revision = stroke.revision;
        s.edit.as_mut().unwrap().history.current.weight_locks = vec![(i, 0, 0.25); 2];
        let bad = apply_stroke(&mut s, stroke.clone()).unwrap_err();
        assert_eq!(
            (bad.code, bad.detail.as_str()),
            ("AD_BRUSH", "Incompatible locks")
        );
        assert_eq!(s.garment().unwrap(), &original);
        let history = &mut s.edit.as_mut().unwrap().history;
        assert_eq!(history.revision.0, revision);
        assert!(!history.preview());
        history.current.weight_locks.clear();
        apply_stroke(&mut s, stroke)?;
        ad_interchange::validate_mesh(s.garment().unwrap())?;
        assert!((weight_at(s.garment().unwrap(), i, BoneId(0)) - 0.8).abs() < 1e-6);
        assert_eq!(s.garment_points, original.positions);
        s.edit.as_mut().unwrap().history.undo();
        assert_eq!(s.garment().unwrap().skin, original.skin);
        Ok(())
    }

    #[test]
    fn release_keeps_the_display_buffer_and_one_independent_undo_snapshot() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let base = scene.garment_points.clone();
        let stroke = Stroke {
            revision: scene.edit.as_ref().unwrap().history.revision,
            samples: vec![Sample {
                vertex: 0,
                falloff: 1.,
                reflected: 0,
                frozen: 0,
            }],
            graph: Graph::new(&scene.garment().unwrap().faces, base.len()),
            panel: 0..scene.garment().unwrap().faces.len(),
            normals: Vec::new(),
            start: Pos2::ZERO,
            hit: Contact {
                face: 0,
                depth: 0.,
                point: base[0],
                normal: DVec3::Z,
            },
            frozen: Vec::new(),
            base: base.clone(),
        };
        let brush = Brushes {
            tool: Tool::Move,
            ..Default::default()
        };
        scene.garment_points[0].z += 0.0001;
        let display = scene.garment_points.as_ptr();
        let expected = scene.garment_points.clone();
        assert_eq!(finish(&mut scene, &brush, stroke)?, "Shape updated.");
        assert_eq!(scene.garment_points.as_ptr(), display);
        assert_eq!(scene.garment_points, expected);
        scene.garment_points[0].z += 0.0001;
        assert_eq!(scene.garment().unwrap().positions, expected);
        let garment = scene.edit.as_mut().unwrap();
        assert_eq!(garment.history.revision, Revision(1));
        garment.history.undo();
        assert_eq!(garment.try_positions().unwrap(), base);
        garment.history.redo();
        assert_eq!(garment.try_positions().unwrap(), expected);
        Ok(())
    }

    #[test]
    fn lost_pointer_escape_and_stale_revision_discard_the_drag_before_release() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let escape = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        for event in [Some(Event::PointerGone), Some(escape), None] {
            let mut s = Scene::import(&path, None)?;
            let initial = s.garment_points.clone();
            let ctx = Context::default();
            let mut camera = s.camera();
            camera.ortho = true;
            camera.yaw = 0.;
            camera.pitch = 0.;
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.));
            let (p, v) = camera.matrices(rect);
            let m = p * v;
            let a = screen(rect, m, glam::Vec3::new(0.1, 1.426, 0.02));
            frame(&ctx, &mut s, vec![Event::PointerMoved(a)], m);
            s.brushes.tool = Tool::Move;
            frame(&ctx, &mut s, vec![pointer(a, true)], m);
            for dx in [8., 11.] {
                frame(
                    &ctx,
                    &mut s,
                    vec![Event::PointerMoved(a + Vec2::new(dx, 0.))],
                    m,
                );
            }
            assert!(s.brushes.active());
            assert_ne!(s.garment_points, initial);
            let expected = Revision(u64::from(event.is_none()));
            let cancelled = matches!(event, Some(Event::Key { .. }));
            s.edit.as_mut().unwrap().history.revision = expected;
            frame(&ctx, &mut s, event.into_iter().collect(), m);
            // egui can retain the final pointer position until the next frame.
            frame(&ctx, &mut s, vec![], m);
            assert!(!s.brushes.active());
            assert_eq!(s.brushes.enabled(), !cancelled);
            assert_eq!(s.garment_points, initial);
            assert_eq!(s.edit.as_ref().unwrap().history.revision, expected);
        }
        Ok(())
    }

    #[test]
    fn drag_moves_only_front_badge_and_undo_restores_exact_shape() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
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
        assert!(scene.brushes.stroke.as_ref().unwrap().normals.is_empty());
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
        assert_eq!(g.try_positions().unwrap(), initial);
        Ok(())
    }
    #[test]
    fn paused_stroke_replays_three_mm_and_leaves_other_vertices_untouched() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
            frozen: Vec::new(),
            samples: vec![Sample {
                vertex: i as u32,
                falloff: 1.,
                reflected: 0,
                frozen: 0,
            }],
            graph: Graph::new(&rest.faces, before.len()),
            panel: 0..rest.faces.len(),
            normals: Vec::new(),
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
        // A stale frame must not consume the undo entry or replace the
        // last rendered pose. The same edit can be retried on a valid frame.
        let revision = s.edit.as_ref().unwrap().history.revision;
        let accepted = s.garment_points.clone();
        s.index = clip.samples.frames();
        assert_eq!(
            pose_history(&mut s, false).unwrap_err().code,
            "AD_CLIP_SHAPE"
        );
        assert_eq!(s.edit.as_ref().unwrap().history.revision, revision);
        assert_eq!(s.garment_points, accepted);
        assert_eq!(s.garment().unwrap(), &changed);
        s.index = 30;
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
