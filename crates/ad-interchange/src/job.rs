use crate::{Error, Result, document::*, read_clip, read_mesh, require};
use ad_domain::{Bone, BoneId, ClipId, Mesh, Samples, Skeleton};
use glam::{DMat4, DVec4};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

/// Retain the validated original bytes for portable projects. Reformatting
/// the JSON would change the identity referenced by every motion sample.
pub struct Encoded {
    pub json: Vec<u8>,
    pub payload: Vec<u8>,
}
pub struct Profile {
    pub original: Encoded,
    pub meta: Value,
    pub hash: String,
    pub rig: Skeleton,
    pub body: Mesh,
    pub to_d: DMat4,
}
pub struct Source {
    pub profile: Profile,
    pub lods: Vec<Mesh>,
}
pub struct Clip {
    pub original: Encoded,
    pub id: ClipId,
    pub profile_hash: String,
    pub samples: Samples,
}
pub struct Job {
    pub meta: Value,
    pub hash: String,
    pub sources: Vec<Source>,
    pub clips: Vec<Clip>,
}

fn matrix(v: &Value) -> Result<DMat4> {
    let entries = array(v)?;
    let mut values = [0.; 16];
    require(entries.len() == 16, "AD_MATRIX", "Expected 4x4")?;
    for (a, b) in values.iter_mut().zip(entries) {
        *a = b
            .as_f64()
            .ok_or_else(|| Error::new("AD_MATRIX", "Number"))?;
    }
    let m = DMat4::from_cols_array(&values).transpose();
    require(
        m.row(3) == DVec4::W
            && m.determinant() != 0.
            && (m * m.inverse()).abs_diff_eq(DMat4::IDENTITY, 1e-8),
        "AD_MATRIX",
        "Expected invertible affine transform",
    )?;
    Ok(m)
}
fn object_path(v: &Value) -> Result<()> {
    let path = string(v)?;
    require(
        path.rsplit('/')
            .next()
            .and_then(|part| part.split_once('.'))
            .is_some_and(|(a, b)| a == b),
        "AD_ASSET_PATH",
        path,
    )
}
fn folder(p: &Path) -> Result<&Path> {
    p.parent().ok_or_else(|| Error::new("AD_PATH", "No parent"))
}
impl Bundle {
    fn profile(&mut self, base: &Path, json: Vec<u8>) -> Result<Profile> {
        let meta = parse_json(&json)?;
        if meta["format"] == "assdrip.reference/1" {
            Kind::Reference.validate(&meta)?;
        } else {
            Kind::Profile.validate(&meta)?;
        }
        let hash = sha256(&json);
        object_path(&meta["source_mesh"])?;
        object_path(&meta["source_skeleton"])?;
        let to_d = matrix(&meta["to_d"])?;
        let mut names = HashSet::new();
        let mut bones = Vec::new();
        for (i, b) in array(&meta["bone_table"])?.iter().enumerate() {
            let name = string(&b["name"])?;
            let p = b["parent"]
                .as_i64()
                .ok_or_else(|| Error::new("AD_HIERARCHY", i))?;
            require(
                names.insert(name.to_lowercase())
                    && ((i == 0 && p == -1) || (0..i as i64).contains(&p)),
                "AD_HIERARCHY",
                name,
            )?;
            let bind = matrix(&b["bind_component"])?;
            bones.push(Bone {
                name: name.into(),
                parent: (p >= 0).then_some(BoneId(p as u32)),
                bind,
                inverse_bind: bind.inverse(),
            });
        }
        let payload = self.resolve(base, &meta["mesh"])?.1;
        let body = read_mesh(&payload)?;
        require(
            body.skin.bones as usize == bones.len()
                && number(&meta["mask_uv"])? < u64::from(body.uv_sets),
            "AD_PROFILE_MISMATCH",
            "Body dimensions",
        )?;
        Ok(Profile {
            original: Encoded { json, payload },
            meta,
            hash,
            rig: Skeleton(bones),
            body,
            to_d,
        })
    }
    fn profile_ref(&mut self, base: &Path, r: &Value) -> Result<Profile> {
        let (p, b) = self.resolve(base, r)?;
        self.profile(folder(&p)?, b)
    }
    fn clip(&mut self, base: &Path, json: Vec<u8>, profiles: &[&Profile]) -> Result<Clip> {
        let meta = Kind::Clip.parse(&json)?;
        let hash = string(&meta["profile_sha256"])?;
        let profile = profiles
            .iter()
            .find(|p| p.hash == hash)
            .ok_or_else(|| Error::new("AD_PROFILE_MISMATCH", "Clip belongs to another profile"))?;
        require(
            (meta["source"] == "synthetic") == (profile.meta["origin"] == "synthetic"),
            "AD_PROFILE_MISMATCH",
            "Clip origin",
        )?;
        let payload = self.resolve(base, &meta["poses"])?.1;
        let samples = read_clip(&payload)?;
        require(
            samples.bones as usize == profile.rig.0.len()
                && meta["bones"] == samples.bones
                && meta["frames"] == samples.frames()
                && meta["rate_num"] == samples.rate_num
                && meta["rate_den"] == samples.rate_den,
            "AD_CLIP_SHAPE",
            "ADC1 differs from clip or profile",
        )?;
        Ok(Clip {
            original: Encoded { json, payload },
            id: ClipId(string(&meta["clip_id"])?.into()),
            profile_hash: hash.into(),
            samples,
        })
    }
    fn tests(&mut self, base: &Path, list: &Value, profiles: &[&Profile]) -> Result<Vec<Clip>> {
        let mut clips = Vec::new();
        for r in array(list)? {
            let (path, bytes) = self.resolve(base, r)?;
            clips.push(self.clip(folder(&path)?, bytes, profiles)?);
        }
        Ok(clips)
    }
}
pub fn load_profile(path: &Path) -> Result<Profile> {
    let mut bundle = Bundle::default();
    let json = bundle.json(path)?;
    bundle.profile(folder(path)?, json)
}
pub fn load_clip(path: &Path, profile: &Profile) -> Result<Clip> {
    let mut bundle = Bundle::default();
    let json = bundle.json(path)?;
    bundle.clip(folder(path)?, json, &[profile])
}
pub fn load_job(path: &Path) -> Result<Job> {
    let mut bundle = Bundle::default();
    let (meta, hash) = bundle.root(path, Kind::Job)?;
    let base = folder(path)?;
    let mut sources = vec![];
    let mut ids = HashSet::new();
    let mut meshes = HashSet::new();
    let materials = array(&meta["materials"])?;
    for src in array(&meta["sources"])? {
        let profile = bundle.profile_ref(base, &src["profile"])?;
        require(
            profile.meta["format"] == "assdrip.profile/1",
            "AD_PROFILE_MISMATCH",
            "Reference-only body in an Unreal build job",
        )?;
        require(
            ["origin", "engine", "engine_build"]
                .iter()
                .all(|&k| profile.meta[k] == meta[k])
                && ids.insert(profile.hash.clone())
                && meshes.insert(string(&profile.meta["source_mesh"])?.to_lowercase()),
            "AD_PROFILE_MISMATCH",
            "Source identity",
        )?;
        let mut lods = Vec::new();
        for lod in array(&src["lods"])? {
            let m = read_mesh(&bundle.resolve(base, lod)?.1)?;
            let fixed = meta["mode"] == "fixed";
            require(
                fixed == (m.skin.bones != 0),
                "AD_MODE_SKIN",
                "Unexpected garment skin",
            )?;
            if fixed {
                let limit = number(&profile.meta["max_garment_influences"])?;
                require(
                    m.skin.bones == profile.body.skin.bones
                        && m.skin
                            .offsets
                            .windows(2)
                            .all(|p| u64::from(p[1] - p[0]) <= limit),
                    "AD_SKIN",
                    "Garment profile limits",
                )?;
            }
            require(
                m.slots as usize == materials.len(),
                "AD_SLOT",
                "Garment slot count",
            )?;
            lods.push(m);
        }
        sources.push(Source { profile, lods });
    }
    let mut slots = HashSet::new();
    for mat in materials {
        require(
            slots.insert(string(&mat["slot"])?.to_lowercase()),
            "AD_SLOT",
            "Duplicate slot",
        )?;
        for key in ["base_color", "normal_y_plus", "orm"] {
            if let Some(texture) = mat.get(key) {
                bundle.resolve(base, texture)?;
            }
        }
    }
    if let Some(mask) = meta.get("mask") {
        bundle.resolve(base, mask)?;
    }
    if let Some(fabric) = meta.get("fabric") {
        let (_, movement) = bundle.resolve(base, fabric)?;
        let first = &sources[0].lods[0];
        require(
            movement.contains(&0)
                && movement.iter().any(|&v| v != 0)
                && sources.iter().all(|s| {
                    let mesh = &s.lods[0];
                    mesh.positions.len() == movement.len() && mesh.faces == first.faces
                }),
            "AD_FABRIC",
            "A fabric map needs pinned and moving points on matching source topologies",
        )?;
    }
    let profiles: Vec<_> = sources.iter().map(|s| &s.profile).collect();
    let clips = bundle.tests(base, &meta["tests"], &profiles)?;
    Ok(Job {
        meta,
        hash,
        sources,
        clips,
    })
}

impl Job {
    pub fn preflight(&self, probe: &Value) -> Result<()> {
        require(
            self.meta["origin"] == "ue"
                && self
                    .sources
                    .iter()
                    .all(|s| s.profile.meta["origin"] == "ue"),
            "AD_SYNTHETIC",
            "Native output disabled for test data",
        )?;
        Kind::Probe.validate(probe)?;
        require(
            ["project_id", "engine", "engine_build", "adapter_major"]
                .iter()
                .all(|&k| self.meta[k] == probe[k]),
            "AD_JOB_CONFLICT",
            "Probe",
        )?;
        require(
            self.sources
                .iter()
                .all(|s| self.clips.iter().any(|c| c.profile_hash == s.profile.hash)),
            "AD_CLIP_MISSING",
            "Each size needs a clip",
        )?;
        require(
            self.meta.get("fabric").is_none()
                || matches!(
                    probe["adapter_version"].as_str(),
                    Some("1.3.0" | "1.3.1" | "1.3.2" | "1.3.3" | "1.3.4" | "1.3.5" | "1.3.6")
                ),
            "AD_FABRIC",
            "Movement maps require the AssDripEditor 1.3 plugin",
        )?;
        let capability = if self.meta["mode"] == "fixed" {
            "fixed_wi"
        } else {
            "parametric_wi"
        };
        require(
            probe["capabilities"][capability] == "proven",
            "AD_CAPABILITY",
            capability,
        )
    }
}

pub fn load_project(path: &Path) -> Result<Value> {
    Ok(project_contents(path)?.0)
}
pub fn project_contents(path: &Path) -> Result<(Value, Vec<Profile>, Vec<Clip>)> {
    let mut bundle = Bundle::default();
    let (meta, _) = bundle.root(path, Kind::Project)?;
    let base = folder(path)?;
    let mut profiles = vec![];
    if let Some(r) = meta.get("profile") {
        profiles.push(bundle.profile_ref(base, r)?)
    }
    for r in array(&meta["inputs"])? {
        let (path, bytes) = bundle.resolve(base, r)?;
        if path.file_name().is_some_and(|s| s == "profile.json") {
            profiles.push(bundle.profile(folder(&path)?, bytes)?);
        }
    }
    let mut ids = HashSet::new();
    for item in array(&meta["items"])? {
        require(ids.insert(string(&item["id"])?), "AD_ITEM", "Duplicate ID")?;
        matrix(&item["world_from_normalized"])?;
        bundle.resolve(base, &item["input"])?;
        for r in array(&item["edits"])? {
            bundle.resolve(base, r)?;
        }
    }
    let clips = bundle.tests(base, &meta["tests"], &profiles.iter().collect::<Vec<_>>())?;
    Ok((meta, profiles, clips))
}
