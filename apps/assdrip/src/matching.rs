use super::*;
use ad_interchange::Profile;
use ad_motion::pose::{self, Rotations};
use std::io::{Read, Write};

#[derive(Default)]
pub struct Panel {
    pub enabled: bool,
    applied: bool,
    selected: u32,
    mirror: bool,
    message: String,
}
impl Panel {
    pub fn visible(&self) -> bool {
        self.applied
    }
}
fn error(msg: impl std::fmt::Display) -> Error {
    Error::new("AD_POSE", msg)
}
fn pose_error(e: pose::Error) -> Error {
    error(format!("{e:?}"))
}
pub fn validate(profile: &Profile, edits: &Rotations) -> Result<()> {
    pose::globals(&profile.rig, edits).map_err(pose_error)?;
    Ok(())
}
fn write(path: &Path, profile: &Profile, edits: &Rotations) -> Result<()> {
    validate(profile, edits)?;
    let bytes=serde_json::to_vec(&serde_json::json!({"format":"assdrip.pose/1","profile":profile.hash,"local_xyz_degrees":edits})).map_err(error)?;
    let mut f = std::fs::File::create_new(path)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    Ok(())
}
pub fn read(path: &Path, profile: &Profile) -> Result<Rotations> {
    let mut bytes = vec![];
    std::fs::File::open(path)?
        .take(262145)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 262144 {
        return Err(error("Pose is too large"));
    }
    let mut v: serde_json::Value = serde_json::from_slice(&bytes).map_err(error)?;
    if v["format"] != "assdrip.pose/1" || v["profile"] != profile.hash {
        return Err(Error::new(
            "AD_PROFILE_MISMATCH",
            "This pose requires its original Full Body profile.",
        ));
    }
    let edits = serde_json::from_value(v["local_xyz_degrees"].take()).map_err(error)?;
    validate(profile, &edits)?;
    Ok(edits)
}
fn supported(name: &str) -> bool {
    name.rsplit_once('_').is_some_and(|(stem, s)| {
        matches!(s, "l" | "r")
            && matches!(
                stem,
                "clavicle" | "upperarm" | "lowerarm" | "hand" | "thigh" | "calf" | "foot" | "ball"
            )
    })
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    let (Some(g), Some(p)) = (&mut s.edit, &s.profile) else {
        return;
    };
    let panel = &mut s.matching;
    if s.clip.is_some() {
        panel.enabled = false;
        panel.applied = false;
        return;
    }
    if !s.work.ready() {
        return;
    }
    if ui
        .checkbox(&mut panel.enabled, "Match pose")
        .on_hover_text("Rotate the body to match a garment in a different pose")
        .changed()
    {
        s.dirty = true;
        s.brushes = Default::default();
    }
    if !panel.enabled {
        return;
    }
    let h = &mut g.history;
    let mut next = h.current.pose.clone();
    let rig = &p.rig;
    let common = rig
        .0
        .iter()
        .enumerate()
        .filter(|(_, bone)| supported(&bone.name));
    if panel.selected as usize >= rig.0.len() || panel.selected == 0 {
        panel.selected = common.clone().next().map_or(0, |(i, _)| i as u32);
    }
    egui::ComboBox::from_id_salt("matching_joint")
        .selected_text(&rig.0[panel.selected as usize].name)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (i, bone) in common.clone() {
                ui.selectable_value(&mut panel.selected, i as u32, &bone.name);
            }
            ui.separator();
            for (i, bone) in rig
                .0
                .iter()
                .enumerate()
                .filter(|(_, b)| !supported(&b.name))
            {
                ui.selectable_value(&mut panel.selected, i as u32, &bone.name);
            }
        });
    let bone = panel.selected;
    let mut angles = next.get(&bone).copied().unwrap_or([0.; 3]);
    let prev = angles;
    let paired = pose::mirrored(rig, bone, angles).is_ok();
    ui.horizontal(|ui| {
        ui.add_enabled(paired, egui::Checkbox::new(&mut panel.mirror, "Mirror X"));
        if ui.small_button("Reset joint").clicked() {
            angles = [0.; 3];
        }
    });
    for (axis, value) in ["X", "Y", "Z"].into_iter().zip(&mut angles) {
        ui.horizontal(|ui| {
            ui.label(axis);
            ui.spacing_mut().slider_width = 130.;
            ui.add(
                egui::Slider::new(value, -180.0..=180.)
                    .suffix("°")
                    .max_decimals(2),
            );
        });
    }
    if prev != angles {
        let mut set = |i, value| {
            if value == [0.; 3] {
                next.remove(&i);
            } else {
                next.insert(i, value);
            }
        };
        set(bone, angles);
        if panel.mirror
            && paired
            && let Ok((i, mirrored)) = pose::mirrored(rig, bone, angles)
        {
            set(i, if angles == [0.; 3] { [0.; 3] } else { mirrored });
        }
        panel.message.clear();
    }
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("Reset all").clicked() {
            next.clear();
        }
        if ui.small_button("Load pose").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("AssDrip pose", &["adpose"])
                .pick_file()
        {
            match read(&file, p) {
                Ok(edits) => {
                    next = edits;
                    panel.message.clear();
                }
                Err(e) => panel.message = e.to_string(),
            }
        }
        if ui.small_button("Save pose").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("AssDrip pose", &["adpose"])
                .set_file_name("Match.adpose")
                .save_file()
        {
            panel.message = match write(&file, p, &next) {
                Ok(()) => "Pose saved.".into(),
                Err(e) => e.to_string(),
            };
        }
    });
    if next != h.current.pose {
        if let Err(e) = validate(p, &next) {
            panel.message = e.to_string();
        } else {
            // Placement owns the shared release, cancellation and Undo handling.
            h.begin();
            h.current.pose = next;
            s.dirty = true;
        }
    }
    if !panel.message.is_empty() {
        ui.colored_label(AMBER, &panel.message);
    }
    ui.weak(format!(
        "{} local rotations. The original skeleton is unchanged.",
        h.current.pose.len()
    ));
    section(ui);
}

pub fn refresh(s: &mut Scene) -> Result<()> {
    if s.clip.is_some() {
        s.matching.applied = false;
        return Ok(());
    }
    if !s.matching.enabled || s.work.proposed().is_some() {
        if s.matching.applied {
            s.body_points = s
                .profile
                .as_ref()
                .map(|p| p.body.positions.clone())
                .unwrap_or_default();
            if s.work.proposed().is_none()
                && let Some(g) = &s.edit
            {
                s.garment_points = g.positions();
            }
            s.dirty = true;
            s.matching.applied = false;
        }
        return Ok(());
    }
    if s.matching.applied && !s.dirty {
        return Ok(());
    }
    let g = s
        .edit
        .as_ref()
        .ok_or_else(|| error("Import a garment first"))?;
    let p = s
        .profile
        .as_ref()
        .ok_or_else(|| error("Choose a body first"))?;
    let globals = pose::globals(&p.rig, &g.history.current.pose).map_err(pose_error)?;
    let deform = |m: &ad_domain::Mesh| {
        m.deform(&p.rig, &globals)
            .ok_or_else(|| error("Invalid pose or weights"))
    };
    let body = deform(&p.body)?;
    let garment = if let Some(mesh) = s.garment().filter(|m| m.skin.bones > 0) {
        deform(mesh)?
    } else {
        g.positions()
    };
    s.body_points = body;
    s.garment_points = garment;
    s.matching.applied = true;
    s.dirty = true;
    Ok(())
}

pub fn convert(
    profile: &Profile,
    layout: &ad_project::edit::Layout,
    mesh: &mut ad_domain::Mesh,
    distance_mm: f64,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<(String, Option<usize>)> {
    let globals = pose::globals(&profile.rig, &layout.pose).map_err(pose_error)?;
    let body = pose::posed_body(&profile.body, &profile.rig, &globals).map_err(pose_error)?;
    let limit = profile.meta["max_garment_influences"]
        .as_u64()
        .unwrap_or(8)
        .min(8) as usize;
    let options = ad_motion::Options {
        lining: &layout.lining,
        limit,
        distance_m: distance_mm / 1000.,
        pinned: &Default::default(),
    };
    let tx = ad_motion::transfer(&body, mesh, options, stop).map_err(super::author::failure)?;
    let locks =
        ad_motion::paint::lock_table(&layout.weight_locks, mesh.positions.len(), tx.skin.bones)
            .map_err(super::author::failure)?;
    mesh.skin = ad_motion::paint::correct(&tx.skin, &locks, &Default::default(), limit)
        .map_err(super::author::failure)?;
    let rest = pose::to_bind(mesh, &profile.rig, &globals, stop).map_err(|e| match e {
        pose::Error::IllConditioned(ids) => error(format!(
            "{} unstable vertices, first V{}. Reduce rotation or adjust placement.",
            ids.len(),
            ids[0].0
        )),
        other => pose_error(other),
    })?;
    let (contacts, focus) = author::check_shape(mesh, &rest.positions, stop)?;
    mesh.positions = rest.positions;
    Ok((
        format!(
            "{} provisional weights interpolated · max replay error {:.6} mm. {contacts}",
            tx.interpolated.len(),
            rest.max_error_mm
        ),
        focus,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn pose_roundtrip_and_bind_conversion_leave_profile_intact() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut s = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        let initial = s.garment_points.clone();
        let body = p.body.positions.clone();
        let edits = [(1, [0., 0., 3.])].into();
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("Sleeve.adpose");
        write(&file, &p, &edits)?;
        assert!(write(&file, &p, &edits).is_err());
        let saved = read(&file, &p)?;
        assert_eq!(saved, edits);
        let mut different = ad_interchange::load_profile(&root.join("profile.json"))?;
        different.hash = "0".repeat(64);
        assert!(read(&file, &different).is_err());
        s.edit.as_mut().unwrap().history.current.pose = saved;
        s.matching.enabled = true;
        refresh(&mut s)?;
        assert_ne!(s.body_points, body);
        assert_eq!(s.garment_points, initial);
        let posed = s.body_points.clone();
        author::batch(&mut s, author::Operation::Bind { distance_mm: 35. })?;
        s.matching.enabled = false;
        refresh(&mut s)?;
        assert_eq!(s.body_points, body);
        assert_ne!(s.garment_points, initial);
        assert_eq!(body, p.body.positions);
        let dir = ad_project::storage::Directory::create(&tmp.path().join("Match"))?;
        let file = dir.save(&s.snapshot().unwrap(), false)?;
        drop(dir);
        let mut reopened = Scene::open(&file)?;
        reopened.matching.enabled = true;
        refresh(&mut reopened)?;
        assert_eq!(posed, reopened.body_points);
        for (x, y) in initial.iter().zip(reopened.garment_points) {
            assert!(x.distance(y) < 1e-7);
        }
        Ok(())
    }
}
