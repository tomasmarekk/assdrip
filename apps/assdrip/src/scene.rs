use crate::{project::SaveState, viewport::Camera};
use ad_domain::{Mesh, Revision};
use ad_import::Draft;
use ad_interchange::{Clip, Error, Profile, Result, load_job, load_profile};
use ad_project::edit::{History, Layout};
use ad_project::storage::{Snapshot, new_item_id};
use glam::DVec3;
use std::{path::Path, sync::Arc};

pub struct Garment {
    pub draft: Arc<Draft>,
    pub save: SaveState,
    pub topology: String,
    pub linked_clip: Option<Arc<Clip>>,
    pub history: History,
    pub selected: Option<usize>,
    pub filename: String,
}
impl Garment {
    pub fn positions(&self) -> Vec<DVec3> {
        self.history.current.apply(
            &self.draft.mesh,
            &self
                .draft
                .parts
                .iter()
                .map(|p| p.faces.clone())
                .collect::<Vec<_>>(),
        )
    }
}
pub struct Scene {
    pub anchors: Option<crate::anchors::Session>,
    pub gizmo: crate::gizmo::Gizmo,
    pub view: crate::inspect::View,
    pub mask: crate::mask::Panel,
    pub matching: crate::matching::Panel,
    pub audit: crate::scan::Audit,
    pub brushes: crate::brushes::Brushes,
    pub work: crate::author::Workbench,
    pub profile: Option<Arc<Profile>>,
    pub edit: Option<Garment>,
    pub job_mesh: Option<Arc<Mesh>>,
    pub garment_name: String,
    pub clip: Option<Arc<Clip>>,
    pub index: usize,
    pub vertex: usize,
    pub body_points: Vec<DVec3>,
    pub garment_points: Vec<DVec3>,
    pub body_visible: bool,
    pub garment_visible: bool,
    pub dirty: bool,
    pub materials_dirty: bool,
}
impl Scene {
    pub fn from_profile(profile: Profile) -> Result<Self> {
        Self::new(Some(Arc::new(profile)), None, None, String::new(), None)
    }
    pub fn synthetic(&self) -> bool {
        self.profile
            .as_ref()
            .is_some_and(|p| p.meta["origin"] == "synthetic")
    }
    pub fn garment(&self) -> Option<&Mesh> {
        self.edit
            .as_ref()
            .map(|e| {
                e.history
                    .current
                    .solved
                    .as_ref()
                    .map_or(&e.draft.mesh, |m| m.0.as_ref())
            })
            .or(self.job_mesh.as_deref())
    }
    pub fn open(path: &Path) -> Result<Self> {
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("assdrip"))
        {
            let snapshot = Snapshot::read(path)?;
            let mut draft = ad_import::from_inputs(&snapshot.main, snapshot.inputs)?;
            draft.reverse_faces(&snapshot.layout.reversed_faces)?;
            let size = draft.mesh.positions.len();
            let bones = snapshot
                .profile
                .as_ref()
                .map_or(0, |p| p.rig.0.len() as u32);
            ad_motion::paint::lock_table(&snapshot.layout.weight_locks, size, bones)
                .map_err(|_| Error::new("AD_SKIN", "Invalid weight locks"))?;
            if snapshot.layout.frozen.iter().any(|&v| v >= size)
                || snapshot.layout.solved.as_ref().is_some_and(|m| {
                    m.0.faces != draft.mesh.faces
                        || m.0.positions.len() != draft.mesh.positions.len()
                })
                || draft.topology_hash() != snapshot.topology
                || !snapshot.layout.valid(draft.parts.len())
            {
                return Err(Error::new(
                    "AD_TOPOLOGY",
                    "Stored settings do not match the source mesh",
                ));
            }
            if !snapshot.layout.pose.is_empty() {
                let p = snapshot
                    .profile
                    .as_ref()
                    .ok_or_else(|| Error::new("AD_PROFILE_MISMATCH", "Pose needs a profile"))?;
                crate::matching::validate(p, &snapshot.layout.pose)?;
            }
            let edit = Garment {
                save: SaveState::reopen(snapshot.item_id, path, snapshot.revision.0)?,
                topology: snapshot.topology,
                linked_clip: snapshot.clip,
                filename: snapshot.main.clone(),
                selected: None,
                draft: Arc::new(draft),
                history: History::new(snapshot.layout, snapshot.revision),
            };
            let mut s = Self::new(snapshot.profile, None, Some(edit), snapshot.main, None)?;
            s.garment_visible = snapshot.visible;
            return Ok(s);
        }
        if path.file_name().is_some_and(|n| n == "profile.json") {
            return Self::from_profile(load_profile(path)?);
        }
        if Self::is_garment(path) {
            return Self::import(path, None);
        }
        let job = load_job(path)?;
        let src = job
            .sources
            .into_iter()
            .next()
            .ok_or_else(|| Error::new("AD_SCHEMA", "No source"))?;
        let clip = job
            .clips
            .into_iter()
            .find(|c| c.profile_hash == src.profile.hash);
        Self::new(
            Some(Arc::new(src.profile)),
            src.lods.into_iter().next(),
            None,
            job.meta["garment_slug"].as_str().unwrap_or_default().into(),
            clip.map(Arc::new),
        )
    }
    pub fn is_garment(path: &Path) -> bool {
        path.extension()
            .and_then(|n| n.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "obj" | "glb" | "gltf" | "fbx"
                )
            })
    }
    pub fn import(path: &Path, profile: Option<Arc<Profile>>) -> Result<Self> {
        Self::from_draft(path, profile, ad_import::read(path)?)
    }
    pub fn from_draft(path: &Path, profile: Option<Arc<Profile>>, draft: Draft) -> Result<Self> {
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let history = History::new(Layout::new(draft.parts.len()), Revision(0));
        let edit = Garment {
            save: SaveState::new(new_item_id()),
            topology: draft.topology_hash(),
            linked_clip: None,
            draft: Arc::new(draft),
            history,
            filename: filename.clone(),
            selected: None,
        };
        Self::new(profile, None, Some(edit), filename, None)
    }
    fn new(
        profile: Option<Arc<Profile>>,
        job_mesh: Option<Mesh>,
        edit: Option<Garment>,
        garment_name: String,
        clip: Option<Arc<Clip>>,
    ) -> Result<Self> {
        let vertex = job_mesh
            .as_ref()
            .map_or(0, |m| 32.min(m.positions.len() - 1));
        let clip = clip.filter(|_| job_mesh.as_ref().is_none_or(|m| m.skin.bones > 0));
        let mut scene = Self {
            anchors: None,
            gizmo: Default::default(),
            view: Default::default(),
            audit: Default::default(),
            matching: Default::default(),
            mask: Default::default(),
            work: Default::default(),
            brushes: Default::default(),
            profile,
            job_mesh: job_mesh.map(Arc::new),
            edit,
            garment_name,
            clip,
            vertex,
            index: 0,
            body_points: vec![],
            garment_points: vec![],
            body_visible: true,
            garment_visible: true,
            dirty: true,
            materials_dirty: true,
        };
        scene.seek(0)?;
        Ok(scene)
    }
    pub fn camera(&self) -> Camera {
        Camera::frame(self.body_points.iter().chain(&self.garment_points))
    }
    pub fn seek(&mut self, i: usize) -> Result<()> {
        let globals = self
            .clip
            .as_ref()
            .map(|clip| {
                clip.samples
                    .frame(i)
                    .ok_or_else(|| Error::new("AD_CLIP_SHAPE", i))
            })
            .transpose()?;
        let positions = |m: &Mesh| match globals {
            Some(g) => self
                .profile
                .as_ref()
                .and_then(|p| m.deform(&p.rig, g))
                .ok_or_else(|| Error::new("AD_SKIN", "Cannot animate selected mesh")),
            None => Ok(m.positions.clone()),
        };
        let body = self
            .profile
            .as_ref()
            .map(|p| positions(&p.body))
            .transpose()?
            .unwrap_or_default();
        let garment = if let Some(edit) = &self.edit {
            if let Some(m) = &edit.history.current.solved {
                positions(&m.0)?
            } else {
                edit.positions()
            }
        } else {
            self.job_mesh
                .as_deref()
                .map(positions)
                .transpose()?
                .unwrap_or_default()
        };
        if self.clip.is_some() || self.brushes.posing() {
            self.brushes.reset_frame();
        }
        self.index = i;
        self.body_points = body;
        self.garment_points = garment;
        self.dirty = true;
        Ok(())
    }
    pub fn objects(&self) -> impl Iterator<Item = (&Mesh, &[DVec3], [f32; 3], bool)> {
        self.profile
            .as_ref()
            .filter(|_| {
                self.anchors
                    .as_ref()
                    .map_or(self.body_visible, |a| a.show_body())
            })
            .map(|p| {
                (
                    &p.body,
                    self.body_points.as_slice(),
                    [0.52, 0.64, 0.72],
                    false,
                )
            })
            .into_iter()
            .chain(
                self.garment()
                    .filter(|_| {
                        self.anchors
                            .as_ref()
                            .map_or(self.garment_visible, |a| a.show_cloth())
                    })
                    .map(|m| {
                        (
                            m,
                            self.anchors
                                .as_ref()
                                .and_then(|a| a.preview())
                                .unwrap_or(self.garment_points.as_slice()),
                            [0.99, 0.54, 0.24],
                            self.edit.is_some(),
                        )
                    }),
            )
    }
    pub fn points(&self) -> &[DVec3] {
        if self.garment().is_some() {
            &self.garment_points
        } else {
            &self.body_points
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_scrub_round_trip_and_static_protection() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples");
        let mut scene = Scene::open(&root.join("fixed/manifest.json")).unwrap();
        let original = scene.garment_points.clone();
        scene.seek(30).unwrap();
        assert_ne!(original, scene.garment_points);
        let last = scene.garment_points.clone();
        assert!(scene.seek(31).is_err());
        assert_eq!(last, scene.garment_points);
        scene.seek(0).unwrap();
        assert_eq!(original, scene.garment_points);
        assert!(
            Scene::open(&root.join("parametric/manifest.json"))
                .unwrap()
                .clip
                .is_none()
        );
    }
}
