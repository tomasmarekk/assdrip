//! Locate geometric findings in the immutable source and review explicit winding repairs.
use super::*;
use ad_domain::{FaceId, Revision};
use ad_geometry::diagnosis::{Kind, Report, Site};
use ad_project::storage::{Directory, Snapshot, new_item_id};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, mpsc};

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Collapsed => "Collapsed triangles",
        Kind::NonManifold => "Non-manifold edges",
        Kind::Winding => "Winding conflicts",
        Kind::Crossing => "Self-crossing pairs",
        Kind::Overlap => "Coplanar overlaps",
        Kind::FlatUv => "Collapsed UV0 faces",
        Kind::Isolated => "Unused vertices",
        Kind::Branch => "Branched boundaries",
        Kind::Opening => "Boundary loops",
        Kind::Island => "Connected islands",
    }
}
pub struct Panel {
    pub revision: Revision,
    report: Report,
    current: Option<(Kind, usize)>,
    preview: bool,
}
impl Panel {
    pub fn new(revision: Revision, report: Report) -> Self {
        Self {
            revision,
            report,
            current: None,
            preview: false,
        }
    }
    fn site(&self) -> Option<Site> {
        let (kind, i) = self.current?;
        self.report.groups.get(&kind)?.sites.get(i).copied()
    }
    fn controls(&mut self, ui: &mut Ui, draft: &ad_import::Draft) -> bool {
        let mut focus = false;
        ui.label(format!("Mesh review  ·  Rev {}", self.revision.0));
        ui.weak(format!(
            "{} open edges. Garment openings are preserved.",
            self.report.open_edges
        ));
        if self.report.count(Kind::Crossing) + self.report.count(Kind::Overlap) == 0 {
            ui.label("No self-crossing or overlap found");
        }
        for (&kind, group) in &self.report.groups {
            let selected = self.current.is_some_and(|(k, _)| k == kind);
            if ui
                .selectable_label(selected, format!("{}   {}", group.count, label(kind)))
                .clicked()
            {
                self.current = Some((kind, 0));
                focus = true;
            }
        }
        if let Some((kind, idx)) = &mut self.current {
            let group = &self.report.groups[kind];
            let end = group.sites.len();
            ui.horizontal(|ui| {
                if ui.small_button("Prev").clicked() {
                    *idx = (*idx + end - 1) % end;
                    focus = true;
                }
                ui.monospace(format!("{} / {end}", *idx + 1));
                if ui.small_button("Next").clicked() {
                    *idx = (*idx + 1) % end;
                    focus = true;
                }
                if ui.small_button("Focus").clicked() {
                    focus = true;
                }
            });
            if group.count > end {
                ui.weak("First 1024 locations shown.");
            }
            let site = group.sites[*idx];
            if let Some(f) = site.first {
                let both = site
                    .second
                    .map_or(String::new(), |v| format!(" + F{}", v.0));
                let source = &draft.source[f.0 as usize];
                ui.monospace(format!("F{}{both}   V{}", f.0, site.vertex.0));
                ui.weak(format!("Source polygon {}", source.polygon));
            } else {
                ui.label(format!("V{}   ·   {} vertices", site.vertex.0, site.count));
            }
        }
        focus
    }
}
fn valid(s: &Scene) -> Option<&Panel> {
    let panel = s.work.inspection.as_ref()?;
    let history = &s.edit.as_ref()?.history;
    (s.work.ready()
        && !s.matching.enabled
        && s.clip.is_none()
        && !history.preview()
        && !s.brushes.active()
        && history.revision == panel.revision)
        .then_some(panel)
}
pub fn preview(s: &Scene) -> &[FaceId] {
    valid(s)
        .filter(|p| p.preview)
        .map_or(&[], |p| &p.report.reverse)
}
pub fn outline(s: &Scene, p: &egui::Painter, rect: egui::Rect, m: glam::Mat4) {
    if !s.garment_visible {
        return;
    }
    let Some(site) = valid(s).and_then(Panel::site) else {
        return;
    };
    let mesh = s.garment().unwrap();
    for (id, color) in [(site.first, AMBER), (site.second, MINT)] {
        let Some(id) = id else {
            continue;
        };
        if s.isolated().is_some_and(|r| !r.contains(&(id.0 as usize))) {
            continue;
        }
        let tri = ad_geometry::triangle(&mesh.faces[id.0 as usize], &s.garment_points);
        if tri
            .iter()
            .any(|&v| !s.view.contains(v) || (m * v.as_vec3().extend(1.)).w <= 0.)
        {
            continue;
        }
        let xy = tri.map(|v| screen(rect, m, v.as_vec3()));
        p.add(egui::Shape::closed_line(
            xy.to_vec(),
            Stroke::new(2., color),
        ));
    }
}

fn save_repaired(mut s: Snapshot, ids: &[FaceId], target: &Path) -> Result<PathBuf> {
    let mut draft = ad_import::from_inputs(&s.main, s.inputs.clone())?;
    if ids.is_empty() || !s.layout.reversed_faces.is_empty() || draft.topology_hash() != s.topology
    {
        return Err(Error::new(
            "AD_TOPOLOGY",
            "Repair does not match the source.",
        ));
    }
    let report = ad_geometry::diagnosis::inspect(&draft.mesh, &AtomicBool::new(false))
        .map_err(author::failure)?;
    if report.reverse != ids {
        return Err(Error::new(
            "AD_TOPOLOGY",
            "Changed repair. Inspect the source again.",
        ));
    }
    let reverse = ids.iter().map(|f| f.0).collect::<Vec<_>>();
    draft.reverse_faces(&reverse)?;
    if let Some(m) = &mut s.layout.solved {
        let mesh = Arc::make_mut(&mut m.0);
        ad_import::reverse_faces(mesh, &reverse)?;
        ad_import::refresh_basis(&draft.mesh, mesh)?;
        ad_interchange::validate_mesh(mesh)?;
    }
    let topology = ad_geometry::Topology::build(&draft.mesh);
    if topology.inconsistent_edges != 0 || topology.open_edges != report.open_edges {
        return Err(Error::new(
            "AD_TOPOLOGY",
            "Inconsistent result. Repair cancelled.",
        ));
    }
    s.layout.reversed_faces = reverse;
    s.topology = draft.topology_hash();
    s.item_id = new_item_id();
    s.revision.0 = s
        .revision
        .0
        .checked_add(1)
        .ok_or_else(|| Error::new("AD_PROJECT", "Revision limit"))?;
    Directory::create(target)?.save(&s, false)
}

#[derive(Default)]
pub struct CopyJob {
    pending: Option<Receiver<Result<PathBuf>>>,
    saved: Option<PathBuf>,
}
impl CopyJob {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn poll(&mut self, message: &mut String) {
        let Some(rx) = &self.pending else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(Error::new("AD_IO", "Repair writer stopped"))
            }
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.pending = None;
        match result {
            Ok(path) => {
                *message = format!("Winding copy saved to {}", path.display());
                self.saved = Some(path);
            }
            Err(e) => *message = e.to_string(),
        }
    }
    pub fn saved(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        if self.pending.is_some() {
            ui.spinner();
            ui.label("Saving repaired copy…");
        }
        if let Some(path) = &self.saved {
            ui.label("Winding copy saved");
            ui.weak(path.display().to_string());
            if ui.button("Open repaired copy").clicked() {
                return self.saved.take();
            }
            if ui.small_button("Dismiss").clicked() {
                self.saved = None;
            }
        }
        None
    }
    pub fn controls(&mut self, ui: &mut Ui, s: &mut Scene, camera: &mut Camera, marker: &mut bool) {
        if valid(s).is_none() {
            return;
        }
        let mut panel = s.work.inspection.take().unwrap();
        let g = s.edit.as_ref().unwrap();
        if panel.controls(ui, &g.draft)
            && let Some(site) = panel.site()
        {
            s.vertex = site.vertex.0 as usize;
            *marker = true;
            camera.center = s.garment_points[s.vertex].as_vec3();
            camera.span = 0.15;
            camera.pan = Vec2::ZERO;
            camera.ortho = true;
            camera.zoom = 1.;
            s.view.axis = None;
            s.view.solo = false;
            s.dirty = true;
        }
        let count = panel.report.reverse.len();
        if count > 0 && g.history.current.reversed_faces.is_empty() {
            if ui
                .checkbox(
                    &mut panel.preview,
                    format!("Preview reversing {count} faces"),
                )
                .changed()
            {
                s.dirty = true;
            }
            if panel.preview {
                ui.weak("Violet faces will be reversed to match neighboring faces. This does not determine the outside of an open garment. Check the highlighted side first.");
                if ui
                    .add_enabled(!self.busy(), egui::Button::new("Save corrected copy…"))
                    .clicked()
                    && let Some(snapshot) = s.snapshot()
                    && let Some(parent) = rfd::FileDialog::new()
                        .set_title("Choose a parent folder for a separate repaired project")
                        .pick_folder()
                {
                    let dir = parent.join(format!("Repaired-{}", &new_item_id()[..8]));
                    let ids = panel.report.reverse.clone();
                    let (tx, rx) = mpsc::sync_channel(1);
                    self.pending = Some(rx);
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(save_repaired(snapshot, &ids, &dir));
                        ctx.request_repaint();
                    });
                }
            }
        }
        if ui.small_button("Close mesh review").clicked() {
            s.dirty = true;
        } else {
            s.work.inspection = Some(panel);
        }
        section(ui);
    }
}

pub fn cli(path: Option<PathBuf>) -> Result<()> {
    let path =
        path.ok_or_else(|| Error::new("AD_PATH", "Expected an imported garment or project"))?;
    let mut scene = Scene::open(&path)?;
    author::batch(&mut scene, author::Operation::Inspect)?;
    let report = &scene.work.inspection.as_ref().unwrap().report;
    let mesh = scene.garment().unwrap();
    let bounds = |group: &[usize]| {
        let (lo, hi) = group.iter().fold(
            (
                glam::DVec3::splat(f64::INFINITY),
                glam::DVec3::splat(f64::NEG_INFINITY),
            ),
            |(lo, hi), &i| (lo.min(mesh.positions[i]), hi.max(mesh.positions[i])),
        );
        let mm = |v: glam::DVec3| (v * 1000.).to_array();
        format!(
            "center_mm={:.2?} size_mm={:.2?}",
            mm((lo + hi) * 0.5),
            mm(hi - lo)
        )
    };
    println!(
        "{} vertices · {} faces · {} parts · {}",
        mesh.positions.len(),
        mesh.faces.len(),
        scene.edit.as_ref().unwrap().draft.parts.len(),
        bounds(&(0..mesh.positions.len()).collect::<Vec<_>>())
    );
    let graph = ad_geometry::Topology::build(mesh);
    for group in graph.components.iter().take(64) {
        println!("V{} · {} points · {}", group[0], group.len(), bounds(group));
    }
    println!(
        "Open edges {} · suggested reversals {}",
        report.open_edges,
        report.reverse.len()
    );
    for (kind, group) in &report.groups {
        println!(
            "{} {} · first {:?}",
            label(*kind),
            group.count,
            group.sites[0]
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn reversed_vest_face_review_cancel_and_reopen_independent_repair() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("vest.obj");
        for name in ["vest.mtl", "base.png"] {
            fs::copy(root.join(name), temp.path().join(name))?;
        }
        let mutated = fs::read_to_string(root.join("vest.obj"))?
            .replace("f 1/1/1 2/2/2 17/3/3", "f 1/1/1 17/3/3 2/2/2");
        fs::write(&path, &mutated)?;
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&path, Some(p))?;
        author::batch(&mut scene, author::Operation::Fit)?;
        let before = scene.snapshot().unwrap();
        let original = scene.garment().unwrap().clone();
        author::batch(&mut scene, author::Operation::Inspect)?;
        let panel = scene.work.inspection.as_mut().unwrap();
        assert_eq!(panel.report.reverse, [FaceId(0)]);
        assert_eq!(panel.report.count(Kind::Opening), 2);
        assert_eq!(panel.report.count(Kind::Winding), 2);
        assert_eq!(panel.report.count(Kind::Overlap), 0);
        panel.preview = true;
        assert_eq!(preview(&scene), [FaceId(0)]);
        scene.work.inspection = None;
        assert!(preview(&scene).is_empty());
        assert_eq!(scene.garment().unwrap(), &original);
        assert_eq!(scene.snapshot().unwrap().topology, before.topology);
        let dest = temp.path().join("Kopie");
        assert!(save_repaired(scene.snapshot().unwrap(), &[FaceId(2)], &dest).is_err());
        assert!(!dest.exists());
        let target = save_repaired(scene.snapshot().unwrap(), &[FaceId(0)], &dest)?;
        assert!(save_repaired(scene.snapshot().unwrap(), &[FaceId(0)], &dest).is_err());
        let mut loaded = Scene::open(&target)?;
        let after = loaded.snapshot().unwrap();
        assert_ne!(before.item_id, after.item_id);
        assert_ne!(before.topology, after.topology);
        assert_eq!(before.inputs, after.inputs);
        assert_eq!(after.layout.reversed_faces, [0]);
        assert_eq!(before.revision.0 + 1, after.revision.0);
        assert_eq!(original.positions, loaded.garment_points);
        assert_eq!(
            original.corners[1].uv,
            loaded.garment().unwrap().corners[2].uv
        );
        assert_eq!(original.skin, loaded.garment().unwrap().skin);
        author::batch(&mut loaded, author::Operation::Inspect)?;
        let r = &loaded.work.inspection.as_ref().unwrap().report;
        assert_eq!(r.count(Kind::Winding), 0);
        assert_eq!(r.count(Kind::Opening), 2);
        assert_eq!(r.open_edges, 32);
        assert_eq!(fs::read_to_string(&path)?, mutated);
        Ok(())
    }
}
