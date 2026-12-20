use crate::viewport::Camera;
use ad_domain::Mesh;
use ad_interchange::{Clip, Error, Profile, Result, load_job, load_profile};
use glam::DVec3;
use std::path::Path;

pub struct Scene {
    pub profile: Profile,
    pub garment: Option<Mesh>,
    pub garment_name: String,
    pub clip: Option<Clip>,
    pub index: usize,
    pub vertex: usize,
    pub body_points: Vec<DVec3>,
    pub garment_points: Vec<DVec3>,
    pub body_visible: bool,
    pub garment_visible: bool,
    pub dirty: bool,
}
impl Scene {
    pub fn from_profile(profile: Profile) -> Result<Self> {
        Self::new(profile, None, String::new(), None)
    }
    pub fn open(path: &Path) -> Result<Self> {
        if path.file_name().is_some_and(|n| n == "profile.json") {
            return Self::from_profile(load_profile(path)?);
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
            src.profile,
            src.lods.into_iter().next(),
            job.meta["garment_slug"].as_str().unwrap_or_default().into(),
            clip,
        )
    }
    fn new(
        profile: Profile,
        garment: Option<Mesh>,
        garment_name: String,
        clip: Option<Clip>,
    ) -> Result<Self> {
        let vertex = garment
            .as_ref()
            .map_or(0, |m| 32.min(m.positions.len() - 1));
        let clip = clip.filter(|_| garment.as_ref().is_none_or(|m| m.skin.bones > 0));
        let mut scene = Self {
            profile,
            garment,
            garment_name,
            clip,
            vertex,
            index: 0,
            body_points: vec![],
            garment_points: vec![],
            body_visible: true,
            garment_visible: true,
            dirty: true,
        };
        scene.seek(0)?;
        Ok(scene)
    }
    pub fn camera(&self) -> Camera {
        Camera::frame(
            self.profile
                .body
                .positions
                .iter()
                .chain(self.garment.iter().flat_map(|m| &m.positions)),
        )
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
            Some(g) => m
                .deform(&self.profile.rig, g)
                .ok_or_else(|| Error::new("AD_SKIN", "Cannot animate selected mesh")),
            None => Ok(m.positions.clone()),
        };
        let body = positions(&self.profile.body)?;
        let garment = self
            .garment
            .as_ref()
            .map(positions)
            .transpose()?
            .unwrap_or_default();
        self.index = i;
        self.body_points = body;
        self.garment_points = garment;
        self.dirty = true;
        Ok(())
    }
    pub fn objects(&self) -> impl Iterator<Item = (&Mesh, &[DVec3], [f32; 3])> {
        self.body_visible
            .then_some((
                &self.profile.body,
                self.body_points.as_slice(),
                [0.52, 0.64, 0.72],
            ))
            .into_iter()
            .chain(
                self.garment
                    .as_ref()
                    .filter(|_| self.garment_visible)
                    .map(|m| (m, self.garment_points.as_slice(), [0.99, 0.54, 0.24])),
            )
    }
    pub fn points(&self) -> &[DVec3] {
        if self.garment.is_some() {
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
