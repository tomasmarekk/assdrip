//! Authoring coordinates are right-handed metres. Matrices act on column vectors.
use glam::{DMat4, DVec3, Vec2, Vec3};

#[macro_use]
mod bindings;

#[allow(unsafe_code)]
pub mod kernel;

macro_rules! id {
    ($($name:ident: $inner:ty),+) => {$(
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub $inner);
    )+};
}
id!(VertexId:u32, CornerId:u32, FaceId:u32, BoneId:u32, ItemId:u128, Revision:u64);
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClipId(pub String);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metres(pub f64);
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Millimetres(pub f64);
impl From<Millimetres> for Metres {
    fn from(value: Millimetres) -> Self {
        Self(value.0 / 1000.)
    }
}
impl From<Metres> for Millimetres {
    fn from(value: Metres) -> Self {
        Self(value.0 * 1000.)
    }
}

#[repr(C)]
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub vertices: [VertexId; 3],
    pub slot: u32,
}

#[repr(C)]
#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    pub normal: Vec3,
    pub tangent: Vec3,
    pub sign: f32,
    pub uv: [Vec2; 4],
}
impl Corner {
    pub fn bitangent(&self) -> Vec3 {
        self.normal.cross(self.tangent) * self.sign
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Influence {
    pub bone: BoneId,
    pub weight: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub bones: u32,
    pub offsets: Vec<u32>,
    pub influences: Vec<Influence>,
}
impl Skin {
    pub fn at(&self, id: VertexId) -> Option<&[Influence]> {
        let i = id.0 as usize;
        self.influences
            .get(*self.offsets.get(i)? as usize..*self.offsets.get(i + 1)? as usize)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub positions: Vec<DVec3>,
    pub faces: Vec<Face>,
    pub corners: Vec<Corner>,
    pub uv_sets: u32,
    pub slots: u32,
    pub skin: Skin,
}

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<BoneId>,
    pub bind: DMat4,
    pub inverse_bind: DMat4,
}
#[derive(Clone, Debug)]
pub struct Skeleton(pub Vec<Bone>);

impl Skeleton {
    /// One palette can skin the body, the garment and any local corrections
    /// sampled at the same instant.
    pub fn palette(&self, globals: &[DMat4]) -> Option<Vec<DMat4>> {
        kernel::deform(None, None, globals, Some(self)).map(|(palette, _)| palette)
    }

    /// Full Bodies may have different bind transforms but must agree on every labelled joint.
    pub fn same_hierarchy(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self
                .0
                .iter()
                .zip(&other.0)
                .all(|(a, b)| a.name == b.name && a.parent == b.parent)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Samples {
    pub bones: u32,
    pub rate_num: u32,
    pub rate_den: u32,
    pub globals: Vec<DMat4>,
}
impl Samples {
    pub fn frames(&self) -> usize {
        self.globals
            .len()
            .checked_div(self.bones as usize)
            .unwrap_or(0)
    }
    pub fn frame(&self, index: usize) -> Option<&[DMat4]> {
        if index >= self.frames() {
            return None;
        }
        let n = self.bones as usize;
        self.globals.get(index * n..(index + 1) * n)
    }
    pub fn seconds(&self, index: usize) -> f64 {
        index as f64 * self.rate_den as f64 / self.rate_num as f64
    }

    /// Keep exact samples intact. Reject interpolation of shear and reflections.
    pub fn pose(&self, seconds: f64, rig: &Skeleton) -> Option<Vec<DMat4>> {
        kernel::pose::interpolate(self, rig, seconds)
    }
}

impl Mesh {
    /// Linear blend skinning, with indices into the original profile bone table.
    pub fn deform(&self, rig: &Skeleton, globals: &[DMat4]) -> Option<Vec<DVec3>> {
        let [body, _] = self.deform_frame(rig, globals, None)?;
        Some(body)
    }

    /// The two outputs always describe the same pose. Without a fitted
    /// garment the second buffer remains empty.
    pub fn deform_frame(
        &self,
        rig: &Skeleton,
        globals: &[DMat4],
        garment: Option<&Mesh>,
    ) -> Option<[Vec<DVec3>; 2]> {
        self.sample_frame(rig, globals, garment)
            .map(|(_, points)| points)
    }

    /// Keep the exact palette used for the two surfaces for subsequent
    /// corrections in bind space. The caller chooses which mesh runs first.
    pub fn sample_frame(
        &self,
        rig: &Skeleton,
        globals: &[DMat4],
        other: Option<&Mesh>,
    ) -> Option<(Vec<DMat4>, [Vec<DVec3>; 2])> {
        kernel::deform(Some(self), other, globals, Some(rig))
    }

    pub fn deform_with_palette(&self, palette: &[DMat4]) -> Option<Vec<DVec3>> {
        let (_, [body, _]) = kernel::deform(Some(self), None, palette, None)?;
        Some(body)
    }
}

blood_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CatalogStatus(u32) {
        NotConnected => 0, PreviewOnly => 1, Ready => 2, Stale => 3, Incompatible => 4,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub project: String,
    pub build: String,
    pub source_mesh: String,
    pub skeleton: String,
    pub profile_hash: String,
}
impl Capture {
    fn fields(&self) -> [&str; 5] {
        [
            &self.project,
            &self.build,
            &self.source_mesh,
            &self.skeleton,
            &self.profile_hash,
        ]
    }
    pub fn status(&self, actual: Option<&Self>, full_body: bool) -> CatalogStatus {
        kernel::captures::status(self.fields(), actual, full_body)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_requires_current_full_body_capture() {
        let a = Capture {
            project: "project".into(),
            build: "build".into(),
            source_mesh: "body".into(),
            skeleton: "rig".into(),
            profile_hash: "hash".into(),
        };
        let mut b = a.clone();
        assert_eq!(a.status(None, true), CatalogStatus::PreviewOnly);
        assert_eq!(a.status(Some(&b), false), CatalogStatus::PreviewOnly);
        assert_eq!(a.status(Some(&b), true), CatalogStatus::Ready);
        b.profile_hash.push('2');
        assert_eq!(a.status(Some(&b), true), CatalogStatus::Stale);
        b.project.push('2');
        assert_eq!(a.status(Some(&b), true), CatalogStatus::Incompatible);
    }
}
