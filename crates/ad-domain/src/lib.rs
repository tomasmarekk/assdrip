//! Authoring coordinates are right-handed metres. Matrices act on column vectors.
use glam::{DMat4, DVec3, Vec2, Vec3};

macro_rules! id {
    ($($name:ident: $inner:ty),+) => {$(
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

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub vertices: [VertexId; 3],
    pub slot: u32,
}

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
        if !seconds.is_finite() || seconds < 0. || self.bones as usize != rig.0.len() {
            return None;
        }
        let t = seconds * self.rate_num as f64 / self.rate_den as f64;
        if t.fract() < 1e-10 {
            return Some(self.frame(t as usize)?.to_vec());
        }
        let a = self.frame(t as usize)?;
        let b = self.frame(t as usize + 1)?;
        let mut pose = Vec::with_capacity(rig.0.len());
        for (i, bone) in rig.0.iter().enumerate() {
            let parent = |frame: &[DMat4]| match bone.parent {
                Some(p) if (p.0 as usize) < i => frame.get(p.0 as usize).copied(),
                Some(_) => None,
                None => Some(DMat4::IDENTITY),
            };
            let local = |g: &[DMat4]| {
                let m = parent(g)?.inverse() * g[i];
                if !m.is_finite() || m.determinant() <= 1e-12 {
                    return None;
                }
                let (s, q, p) = m.to_scale_rotation_translation();
                if !DMat4::from_scale_rotation_translation(s, q, p).abs_diff_eq(m, 1e-5) {
                    return None;
                }
                Some((s, q.normalize(), p))
            };
            let (s, q, p) = local(a)?;
            let (s1, q1, p1) = local(b)?;
            let f = t.fract();
            pose.push(
                parent(&pose)?
                    * DMat4::from_scale_rotation_translation(
                        s.lerp(s1, f),
                        q.slerp(q1, f),
                        p.lerp(p1, f),
                    ),
            );
        }
        Some(pose)
    }
}

impl Mesh {
    /// Linear blend skinning, with indices into the original profile bone table.
    pub fn deform(&self, rig: &Skeleton, globals: &[DMat4]) -> Option<Vec<DVec3>> {
        if self.skin.bones == 0
            || self.skin.bones as usize != rig.0.len()
            || globals.len() != rig.0.len()
        {
            return None;
        }
        let transforms: Vec<_> = globals
            .iter()
            .zip(&rig.0)
            .map(|(g, b)| *g * b.inverse_bind)
            .collect();
        self.positions
            .iter()
            .enumerate()
            .map(|(i, &point)| {
                let weights = self.skin.at(VertexId(i as u32))?;
                if weights.is_empty() {
                    return None;
                }
                let mut out = DVec3::ZERO;
                for x in weights {
                    out += transforms.get(x.bone.0 as usize)?.transform_point3(point)
                        * f64::from(x.weight);
                }
                out.is_finite().then_some(out)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogStatus {
    NotConnected,
    PreviewOnly,
    Ready,
    Stale,
    Incompatible,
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
    pub fn status(&self, actual: Option<&Self>, full_body: bool) -> CatalogStatus {
        let Some(other) = actual else {
            return CatalogStatus::PreviewOnly;
        };
        if self.project != other.project {
            CatalogStatus::Incompatible
        } else if other != self {
            CatalogStatus::Stale
        } else if full_body {
            CatalogStatus::Ready
        } else {
            CatalogStatus::PreviewOnly
        }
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
