use crate::{project::SaveState, viewport::Camera};
use ad_domain::{Mesh, Revision, kernel::paths::OpenTarget};
use ad_import::{Draft, Input};
use ad_interchange::{Clip, Error, Profile, Result, load_job, load_profile};
use ad_project::edit::{History, Layout, Solved};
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
    pub fn try_positions(&self) -> Result<Vec<DVec3>> {
        self.positions_for(&self.history.current)
    }

    pub fn positions_for(&self, layout: &Layout) -> Result<Vec<DVec3>> {
        if let Some(s) = &layout.solved {
            return Ok(s.0.positions.clone());
        }
        self.placed_points(layout)
    }

    pub(super) fn placed_points(&self, layout: &Layout) -> Result<Vec<DVec3>> {
        layout
            .try_place_at(
                &self.draft.mesh,
                self.draft.parts.iter().map(|p| p.faces.clone()),
                &layout.placement,
            )
            .ok_or_else(|| Error::new("AD_FIT", "Could not apply the garment placement."))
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
/// Studio keeps motion on the wardrobe. A piece always shows its rest
/// mesh. Only an unbound draft needs a separately computed placement.
pub(crate) enum RestFrame {
    Unchanged,
    Placed(Vec<DVec3>),
    Fitted,
}

pub(crate) struct Frame {
    index: usize,
    body: Vec<DVec3>,
    garment: Vec<DVec3>,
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
    pub(crate) fn from_snapshot(path: &Path, snapshot: Snapshot) -> Result<Self> {
        let mut draft = ad_import::from_inputs(&snapshot.main, snapshot.inputs)?;
        draft.reverse_faces(&snapshot.layout.reversed_faces)?;
        let bones = snapshot
            .profile
            .as_ref()
            .map_or(0, |p| p.rig.0.len() as u32);
        let bound = ad_domain::kernel::weights::saved_bindings(
            &snapshot.layout.weight_locks,
            &snapshot.layout.frozen,
            bones,
            &draft.mesh,
            snapshot.layout.solved.as_ref().map(|m| m.0.as_ref()),
        )
        .ok_or_else(|| Error::new("AD_SKIN", "Invalid weight locks"))?;
        if !bound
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
        Ok(s)
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::open_as(path, Self::input(path, OpenTarget::Scene)?, None)
    }
    pub fn input(path: &Path, target: OpenTarget) -> Result<Input> {
        Input::document(path, target)
            .ok_or_else(|| Error::new("AD_CORE", "Cannot select a document reader."))
    }
    pub fn open_as(path: &Path, input: Input, profile: Option<Arc<Profile>>) -> Result<Self> {
        match input {
            Input::Snapshot => return Self::from_snapshot(path, Snapshot::read(path)?),
            Input::Profile => return Self::from_profile(load_profile(path)?),
            Input::Job => {}
            Input::Wardrobe | Input::Unreal => {
                return Err(Error::new("AD_CORE", "Cannot select a document reader."));
            }
            Input::Obj | Input::Fbx | Input::Glb | Input::Gltf => {
                return Self::import(path, profile);
            }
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
        Camera::frame(&self.body_points, &self.garment_points, None).unwrap_or_default()
    }
    pub fn seek(&mut self, i: usize) -> Result<()> {
        let frame = self.prepare_frame(i, self.edit.as_ref().map(|g| &g.history.current))?;
        self.show_frame(frame);
        Ok(())
    }

    pub(super) fn set_clip(&mut self, clip: Option<Arc<Clip>>) -> Result<()> {
        self.seek_with(clip, 0, |_| Ok(()))
    }

    /// Check the requested inspection detail against the new positions
    /// before replacing either visible mesh or resetting the brush.
    pub(super) fn seek_with<T>(
        &mut self,
        clip: Option<Arc<Clip>>,
        i: usize,
        inspect: impl FnOnce(&[DVec3]) -> Result<T>,
    ) -> Result<T> {
        let frame = self.sample(
            clip.as_deref(),
            i,
            self.edit.as_ref().map(|g| &g.history.current),
        )?;
        let result = inspect(&frame.garment)?;
        self.clip = clip;
        self.show_frame(frame);
        Ok(result)
    }

    pub fn step_history(&mut self, redo: bool, frame_index: usize) -> Result<bool> {
        let Some(edit) = &self.edit else {
            return Ok(false);
        };
        // Stage both meshes first. A failed seek preserves the preview
        // and both stacks. A replay without a destination still cancels
        // an uncommitted preview, just like a direct undo or redo.
        let frame = edit
            .history
            .destination(redo)
            .map(|target| self.prepare_frame(frame_index, Some(target)))
            .transpose()?;
        self.edit.as_mut().unwrap().history.replay(redo);
        if let Some(frame) = frame {
            self.show_frame(frame);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub(crate) fn prepare_frame(&self, i: usize, layout: Option<&Layout>) -> Result<Frame> {
        self.sample(self.clip.as_deref(), i, layout)
    }

    fn sample(&self, clip: Option<&Clip>, i: usize, layout: Option<&Layout>) -> Result<Frame> {
        let edit = self.edit.as_ref().zip(layout);
        let skin = match edit {
            Some((_, layout)) => layout.solved.as_ref().map(|m| m.0.as_ref()),
            None => self.job_mesh.as_deref(),
        };
        let [body, mut garment] = if let Some(clip) = clip {
            let globals = clip
                .samples
                .frame(i)
                .ok_or_else(|| Error::new("AD_CLIP_SHAPE", i))?;
            let invalid = || Error::new("AD_SKIN", "Cannot animate selected mesh");
            match &self.profile {
                Some(p) => p
                    .body
                    .deform_frame(&p.rig, globals, skin)
                    .ok_or_else(invalid)?,
                None if skin.is_some() => return Err(invalid()),
                None => [vec![], vec![]],
            }
        } else {
            [
                self.profile
                    .as_ref()
                    .map(|p| p.body.positions.clone())
                    .unwrap_or_default(),
                skin.map(|m| m.positions.clone()).unwrap_or_default(),
            ]
        };
        // An unweighted draft remains in its placement even as the body
        // moves. Resolve it last so a bad sample or body still wins.
        if skin.is_none()
            && let Some((g, layout)) = edit
        {
            garment = g.placed_points(layout)?;
        }
        Ok(Frame {
            index: i,
            body,
            garment,
        })
    }

    pub(crate) fn prepare_rest(
        &mut self,
        profile: &Profile,
        change: Option<&(Revision, Option<Solved>)>,
    ) -> Result<RestFrame> {
        let failed = || Error::new("AD_FIT", "Could not prepare the new body preview.");
        let edit = self.edit.as_ref().ok_or_else(failed)?;
        if self.clip.is_some() {
            return Err(failed());
        }
        let current = &edit.history.current;
        let fitted = change.map_or(&current.solved, |(_, next)| next);
        // Reserve capacity without changing a single displayed point.
        // Equal-topology bodies and fitted meshes normally reuse both buffers.
        let reserve = |points: &mut Vec<DVec3>, count: usize| {
            points
                .try_reserve_exact(count.saturating_sub(points.len()))
                .map_err(|_| failed())
        };
        reserve(&mut self.body_points, profile.body.positions.len())?;
        if let Some(mesh) = fitted {
            reserve(&mut self.garment_points, mesh.0.positions.len())?;
            return Ok(RestFrame::Fitted);
        }
        let points = edit.placed_points(current)?;
        // An unchanged draft needs no second resident copy while the other
        // layers are prepared. Compare bits so signed zero survives a reset.
        if points.len() == self.garment_points.len()
            && points
                .iter()
                .zip(&self.garment_points)
                .all(|(a, b)| a.to_array().map(f64::to_bits) == b.to_array().map(f64::to_bits))
        {
            Ok(RestFrame::Unchanged)
        } else {
            Ok(RestFrame::Placed(points))
        }
    }

    pub(crate) fn show_rest(&mut self, profile: Arc<Profile>, frame: RestFrame) {
        let mut body = std::mem::take(&mut self.body_points);
        body.clone_from(&profile.body.positions);
        self.profile = Some(profile);
        let garment = match frame {
            RestFrame::Unchanged => std::mem::take(&mut self.garment_points),
            RestFrame::Placed(points) => points,
            RestFrame::Fitted => {
                let mut points = std::mem::take(&mut self.garment_points);
                points.clone_from(&self.garment().unwrap().positions);
                points
            }
        };
        self.show_frame(Frame {
            index: 0,
            body,
            garment,
        });
    }

    pub(crate) fn show_frame(&mut self, frame: Frame) {
        if self.clip.is_some() || self.brushes.posing() {
            self.brushes.reset_frame();
        }
        self.index = frame.index;
        self.body_points = frame.body;
        self.garment_points = frame.garment;
        self.dirty = true;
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
    fn failed_reference_and_failed_inspection_keep_the_live_frame() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(load_profile(&root.join("profile.json"))?);
        let clip = Arc::new(ad_interchange::load_clip(&root.join("hinge.json"), &p)?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p))?;
        scene.set_clip(Some(clip.clone()))?;
        scene.seek(20)?;
        let body = scene.body_points.clone();
        let garment = scene.garment_points.clone();
        let revision = scene.edit.as_ref().unwrap().history.revision;
        scene.dirty = false;
        let check = |s: &Scene| {
            assert!(Arc::ptr_eq(s.clip.as_ref().unwrap(), &clip));
            assert_eq!(s.index, 20);
            assert_eq!(s.body_points, body);
            assert_eq!(s.garment_points, garment);
            assert_eq!(s.edit.as_ref().unwrap().history.revision, revision);
            assert!(!s.dirty);
        };
        let missing: Result<()> =
            scene.seek_with(None, 0, |_| Err(Error::new("AD_SCAN", "detail")));
        assert_eq!(missing.unwrap_err().code, "AD_SCAN");
        check(&scene);
        let offset = |s: &mut Scene, x| {
            let layout = &mut s.edit.as_mut().unwrap().history.current;
            layout.placement.translation_mm[0] = x;
        };
        offset(&mut scene, f64::NAN);
        assert_eq!(scene.seek(31).unwrap_err().code, "AD_CLIP_SHAPE");
        assert_eq!(scene.set_clip(None).unwrap_err().code, "AD_FIT");
        check(&scene);
        offset(&mut scene, 0.0);
        scene.set_clip(None)?;
        assert!(scene.clip.is_none() && scene.dirty);
        assert_eq!(scene.index, 0);
        assert_eq!(scene.garment_points, garment);
        assert_ne!(scene.body_points, body);
        Ok(())
    }

    #[test]
    fn frame_scrub_round_trip_and_static_protection() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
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
