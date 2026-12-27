use crate::{Error, Result, binary::declared_mesh, document::*, require};
use ad_domain::kernel::job::{self, Fault, ProfileCheck};
use ad_domain::kernel::paths::{ProjectFiles, ProjectRecord, ReadFile};
use ad_domain::kernel::publish;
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
fn diagnostic(reason: Fault<'_>) -> Error {
    match reason {
        Fault::Kernel => Error::new("AD_CORE", "Job validation failed"),
        Fault::Asset(path) => Error::new("AD_ASSET_PATH", path),
        Fault::Reference => Error::new(
            "AD_PROFILE_MISMATCH",
            "Reference-only body in an Unreal build job",
        ),
        Fault::Identity => Error::new("AD_PROFILE_MISMATCH", "Source identity"),
    }
}
fn folder(p: &Path) -> Result<&Path> {
    p.parent().ok_or_else(|| Error::new("AD_PATH", "No parent"))
}
impl Bundle {
    fn profile(&mut self, file: CheckedFile, job: Option<(&Value, &[Source])>) -> Result<Profile> {
        let CheckedFile {
            path,
            bytes: json,
            hash,
        } = file;
        let base = folder(&path)?;
        let meta = parse_json(&json)?;
        if meta["format"] == "assdrip.reference/1" {
            Kind::Reference.validate(&meta)?;
        } else {
            Kind::Profile.validate(&meta)?;
        }
        let table = array(&meta["bone_table"])?;
        let source = job.map(|(target, previous)| {
            fn identity(v: &Value) -> [&str; 3] {
                ["origin", "engine", "engine_build"].map(|k| v[k].as_str().unwrap_or_default())
            }
            let format = meta["format"].as_str().unwrap_or_default();
            let [origin, engine, build] = identity(&meta);
            let [expected, version, revision] = identity(target);
            let labels = [
                format,
                origin,
                engine,
                build,
                expected,
                version,
                revision,
                hash.as_str(),
            ];
            let prior = previous.iter().map(|s| {
                let profile = &s.profile;
                [
                    profile.hash.as_str(),
                    profile.meta["source_mesh"].as_str().unwrap_or_default(),
                ]
            });
            (labels, prior)
        });
        // Report a bad row in file order. A bad bind matrix can occur earlier.
        let check = job::profile(
            string(&meta["source_mesh"])?,
            string(&meta["source_skeleton"])?,
            table.iter().map(|b| {
                (
                    b["name"].as_str().unwrap_or_default(),
                    b["parent"].as_i64().unwrap_or(i64::MIN),
                )
            }),
            source,
        )
        .map_err(diagnostic)?;
        let to_d = matrix(&meta["to_d"])?;
        let mut bones = Vec::with_capacity(table.len());
        for (i, b) in table.iter().enumerate() {
            let name = string(&b["name"])?;
            let p = b["parent"]
                .as_i64()
                .ok_or_else(|| Error::new("AD_HIERARCHY", i))?;
            require(check != ProfileCheck::Bone(i), "AD_HIERARCHY", name)?;
            let bind = matrix(&b["bind_component"])?;
            bones.push(Bone {
                name: name.into(),
                parent: (p >= 0).then_some(BoneId(p as u32)),
                bind,
                inverse_bind: bind.inverse(),
            });
        }
        let payload = self.resolve(base, &meta["mesh"])?.bytes;
        let body = declared_mesh(
            &payload,
            &[
                bones.len() as u64,
                meta["mask_uv"].as_u64().unwrap_or(u64::MAX),
            ],
            &[],
        )?;
        if let ProfileCheck::Source(reason) = check {
            return Err(diagnostic(reason));
        }
        Ok(Profile {
            original: Encoded { json, payload },
            meta,
            hash,
            rig: Skeleton(bones),
            body,
            to_d,
        })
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
        let payload = self.resolve(base, &meta["poses"])?.bytes;
        // A floating JSON number does not declare an integer ADC1 field.
        let number = |field: &str| meta[field].as_u64().unwrap_or(0);
        let samples = crate::clip::decode(
            &payload,
            &[
                number("frames"),
                number("bones"),
                number("rate_num"),
                number("rate_den"),
                profile.rig.0.len() as u64,
            ],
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
            let file = self.resolve(base, r)?;
            clips.push(self.clip(folder(&file.path)?, file.bytes, profiles)?);
        }
        Ok(clips)
    }
}
fn standalone(path: &Path, bytes: Vec<u8>) -> CheckedFile {
    CheckedFile {
        path: path.into(),
        hash: sha256(&bytes),
        bytes,
    }
}

pub fn load_profile(path: &Path) -> Result<Profile> {
    let mut bundle = Bundle::default();
    let bytes = bundle.json(path)?;
    bundle.profile(standalone(path, bytes), None)
}
pub fn load_clip(path: &Path, profile: &Profile) -> Result<Clip> {
    load_clip_checked(path, profile, |_| Ok(()))
}

/// Verify the exact bounded document before following its pose reference.
pub fn load_clip_checked(
    path: &Path,
    profile: &Profile,
    verify: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<Clip> {
    let mut bundle = Bundle::default();
    let json = bundle.json(path)?;
    verify(&json)?;
    bundle.clip(folder(path)?, json, &[profile])
}
pub fn load_job(path: &Path) -> Result<Job> {
    load_job_checked(path, None)
}

/// Bind staging and its eventual result to the same manifest. A replacement
/// must not get to select any dependencies, even when it is a valid job.
pub fn load_job_checked(path: &Path, expected: Option<&str>) -> Result<Job> {
    let mut bundle = Bundle::default();
    let (meta, hash) = bundle.root(path, Kind::Job)?;
    require(
        expected.is_none_or(|v| v == hash),
        "AD_JOB_CONFLICT",
        "The staged manifest changed.",
    )?;
    let base = folder(path)?;
    let mut sources = vec![];
    let materials = array(&meta["materials"])?;
    for src in array(&meta["sources"])? {
        let file = bundle.resolve(base, &src["profile"])?;
        let profile = bundle.profile(file, Some((&meta, &sources)))?;
        let limits = [
            u64::from(meta["mode"] == "fixed"),
            u64::from(profile.body.skin.bones),
            profile.meta["max_garment_influences"]
                .as_u64()
                .unwrap_or(u64::MAX),
            materials.len() as u64,
        ];
        let mut lods = Vec::new();
        for lod in array(&src["lods"])? {
            lods.push(declared_mesh(
                &bundle.resolve(base, lod)?.bytes,
                &[],
                &limits,
            )?);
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
                bundle.verify(base, texture)?;
            }
        }
    }
    if let Some(mask) = meta.get("mask") {
        bundle.verify(base, mask)?;
    }
    if let Some(fabric) = meta.get("fabric") {
        let movement = bundle.resolve(base, fabric)?.bytes;
        let first = sources
            .first()
            .and_then(|s| s.lods.first())
            .ok_or_else(|| Error::new("AD_FABRIC", "Missing garment topology"))?;
        require(
            sources.iter().all(|s| {
                s.lods
                    .first()
                    .is_some_and(|mesh| job::fabric(&movement, Some((&first.faces, mesh))))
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
        self.check_output(probe, false)
    }

    /// Check a pending manifest before the editor can prove its first build.
    /// This does not authorize native output. Use preflight for that.
    pub fn check_staging(&self, probe: &Value) -> Result<()> {
        self.check_output(probe, true)
    }

    fn check_output(&self, probe: &Value, pending: bool) -> Result<()> {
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
        let caps = &probe["capabilities"];
        let fields = [
            &self.meta["mode"],
            &caps["fixed_wi"],
            &caps["parametric_wi"],
        ];
        publish::preflight(
            probe["adapter_version"].as_str().unwrap_or_default(),
            fields.map(|v| v.as_str().unwrap_or_default()),
            self.sources.iter().map(|s| s.profile.hash.as_str()),
            self.clips.iter().map(|c| c.profile_hash.as_str()),
            self.meta.get("fabric").is_some(),
            pending,
            ["project_id", "engine", "engine_build", "adapter_major"]
                .map(|k| self.meta[k] == probe[k]),
        )
        .ok_or_else(|| diagnostic(Fault::Kernel))?
        .result
        .map_err(|(code, detail)| Error::new(code, detail))
    }
}

pub fn load_project(path: &Path) -> Result<Value> {
    Ok(project_contents(path)?.0)
}
pub fn project_contents(path: &Path) -> Result<(Value, Vec<Profile>, Vec<Clip>)> {
    project_contents_checked(path, |_| Ok(()))
}
/// Inspect the same bounded input that will be parsed, before following any references.
pub fn project_contents_checked(
    path: &Path,
    verify: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<(Value, Vec<Profile>, Vec<Clip>)> {
    let (project, profiles, clips) = open_project(path, verify)?;
    Ok((project.meta, profiles, clips))
}

/// All references point into this immutable, schema-checked manifest.
/// The reader retains only path decisions, never previously verified bytes.
pub struct ProjectDocument<'a> {
    base: &'a Path,
    meta: Value,
    plan: std::result::Result<ProjectFiles, &'static str>,
    record: ProjectRecord,
}

fn item_files(item: &Value) -> impl Iterator<Item = &Value> {
    std::iter::once(&item["input"]).chain(item["edits"].as_array().into_iter().flatten())
}

impl ProjectDocument<'_> {
    pub fn edit(&self) -> Result<(&Value, ProjectRecord, Value)> {
        let edit = parse_json(&self.read(self.record.row as usize)?)?;
        Ok((&self.meta, self.record, edit))
    }

    pub fn inputs(&self) -> Result<&[Value]> {
        array(&self.meta["inputs"])
    }

    pub fn read(&self, row: usize) -> Result<Vec<u8>> {
        let invalid = || Error::new("AD_CORE", "Project reference mismatch");
        let plan = self
            .plan
            .as_ref()
            .map_err(|e| Error::new("AD_PROJECT", e))?;
        let file = self
            .inputs()?
            .iter()
            .chain(item_files(&self.meta["items"][0]))
            .nth(row)
            .ok_or_else(invalid)?;
        let data = Bundle::default().visit(self.base, file, ReadFile::Reopen(plan, row))?;
        Ok(data.ok_or_else(invalid)?.bytes)
    }
}

pub fn open_project(
    path: &Path,
    verify: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<(ProjectDocument<'_>, Vec<Profile>, Vec<Clip>)> {
    let mut bundle = Bundle::default();
    let meta = {
        let bytes = bundle.json(path)?;
        verify(&bytes)?;
        Kind::Project.parse(&bytes)?
    };
    let base = folder(path)?;
    let mut profiles = vec![];
    if let Some(r) = meta.get("profile") {
        let file = bundle.resolve(base, r)?;
        profiles.push(bundle.profile(file, None)?);
    }
    let inputs = array(&meta["inputs"])?;
    let items = array(&meta["items"])?;
    fn filename(file: &Value) -> &str {
        file["path"].as_str().unwrap_or_default()
    }
    let item = &meta["items"][0];
    let mut record = ProjectRecord {
        profiles: profiles.len(),
        clips: meta["tests"].as_array().map_or(0, Vec::len),
        unlocked: (item["locked"] == false).into(),
        ..Default::default()
    };
    let header =
        [&meta["project_id"], &item["slug"], &item["kind"]].map(|v| v.as_str().unwrap_or_default());
    let mut plan = ProjectFiles::plan(
        &mut record,
        header,
        items
            .iter()
            .map(|item| item["id"].as_str().unwrap_or_default()),
        inputs.iter().map(filename),
        items.iter().flat_map(item_files).map(filename),
    )
    .ok_or_else(|| Error::new("AD_CORE", "Project file plan failed"))?;
    for r in inputs {
        if let Some(file) = bundle.visit(base, r, ReadFile::Project(&mut plan))? {
            profiles.push(bundle.profile(file, None)?);
        }
    }
    for (i, item) in items.iter().enumerate() {
        require(i != plan.duplicate, "AD_ITEM", "Duplicate ID")?;
        matrix(&item["world_from_normalized"])?;
        for r in item_files(item) {
            bundle.visit(base, r, ReadFile::Project(&mut plan))?;
        }
    }
    let plan = plan.for_editor();
    let clips = bundle.tests(base, &meta["tests"], &profiles.iter().collect::<Vec<_>>())?;
    if plan.is_ok() {
        require(
            record.profiles == profiles.len() && record.clips == clips.len(),
            "AD_CORE",
            "Project capture count mismatch",
        )?;
    }
    Ok((
        ProjectDocument {
            base,
            meta,
            plan,
            record,
        },
        profiles,
        clips,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_graph_plan_preserves_file_order_and_nested_profile_scope() -> Result<()> {
        use serde_json::json;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let data = b"{}";
        let file = |path: &str| json!({"path":path,"bytes":data.len(),"sha256":sha256(data)});
        let id = "1".repeat(32);
        let source = file("profile.json");
        let item = json!({
            "id":id, "slug":"Panel", "input":source, "kind":"other",
            "world_from_normalized":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],
            "gap_mm":3, "visible":true, "locked":false,
            "edits":[file("edit.json")]
        });
        let mut meta = json!({
            "format":"assdrip.project/1","project_id":id,"name":"Živůtek",
            "revision":1,"inputs":[],"items":[item,item],"tests":[]
        });
        let read = |meta: &Value| {
            let path = root.join("project.assdrip");
            std::fs::write(&path, serde_json::to_vec(meta).unwrap()).unwrap();
            load_project(&path)
        };
        std::fs::write(root.join("profile.json"), b"xx")?;
        std::fs::write(root.join("edit.json"), b"xx")?;
        let e = read(&meta).unwrap_err();
        assert_eq!(
            (e.code, e.detail.as_str()),
            ("AD_FILE_HASH", "profile.json")
        );
        std::fs::write(root.join("profile.json"), data)?;
        let e = read(&meta).unwrap_err();
        assert_eq!((e.code, e.detail.as_str()), ("AD_FILE_HASH", "edit.json"));
        std::fs::write(root.join("edit.json"), data)?;
        meta["items"][1]["world_from_normalized"][0] = json!(0);
        assert_eq!(read(&meta).unwrap_err().code, "AD_ITEM");
        meta["items"][1]["id"] = json!("2".repeat(32));
        assert_eq!(read(&meta).unwrap_err().code, "AD_MATRIX");
        meta["items"][1]["world_from_normalized"][0] = json!(1);
        assert_eq!(read(&meta)?, meta);
        meta["inputs"] = json!([source]);
        assert_eq!(read(&meta).unwrap_err().code, "AD_SCHEMA");
        meta["inputs"] = json!([file("dir/nul.bin")]);
        assert_eq!(read(&meta).unwrap_err().code, "AD_IO");
        std::fs::create_dir(root.join("dir"))?;
        assert_eq!(read(&meta).unwrap_err().code, "AD_PATH");
        Ok(())
    }

    #[test]
    fn file_plan_never_substitutes_for_verifying_the_bytes_actually_read() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let file = serde_json::json!({"path":"x.bin","bytes":3,"sha256":sha256(b"old")});
        let mut plan = ProjectFiles::plan(
            &mut Default::default(),
            [""; 3],
            std::iter::empty(),
            std::iter::once("x.bin"),
            std::iter::empty(),
        )
        .unwrap();
        std::fs::write(root.join("x.bin"), b"old")?;
        Bundle::default().visit(root, &file, ReadFile::Project(&mut plan))?;
        std::fs::write(root.join("x.bin"), b"new")?;
        assert_eq!(checked_file(root, &file).unwrap_err().code, "AD_FILE_HASH");
        Ok(())
    }

    #[test]
    fn every_reopened_role_verifies_the_current_bytes_against_the_original_manifest() -> Result<()>
    {
        use serde_json::json;
        use std::fs;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let path = root.join("project.assdrip");
        let file = |name: &str| json!({"path":name,"bytes":2,"sha256":sha256(b"{}")});
        let names = ["dep.bin", "mesh.admesh", "item.obj", "edit.json"];
        for name in names {
            fs::write(root.join(name), b"{}")?;
        }
        let mut meta = json!({
            "format":"assdrip.project/1","project_id":"0".repeat(32),"name":"Živůtek",
            "revision":1,"inputs":[file(names[0]), file(names[1])],"tests":[],
            "items":[{"id":"a".repeat(32), "slug":"Garment", "input":file(names[2]), "kind":"other",
            "world_from_normalized":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],
            "gap_mm":3, "visible":true, "locked":false,
            "edits":[file(names[3])]}]
        });
        fs::write(&path, meta.to_string())?;
        let (document, _, _) = open_project(&path, |_| Ok(()))?;
        let (_, record, edit) = document.edit()?;
        assert_eq!((record.row, edit), (3, json!({})));
        assert_eq!(document.read(4).unwrap_err().code, "AD_CORE");
        // Even a new root document cannot rebind the admitted entries.
        meta["inputs"][0]["sha256"] = sha256(b"[]").into();
        fs::write(&path, meta.to_string())?;
        for (row, name) in names.into_iter().enumerate() {
            let at = root.join(name);
            fs::write(&at, b"[]")?;
            let error = document.read(row).unwrap_err();
            assert_eq!((error.code, error.detail.as_str()), ("AD_FILE_HASH", name));
            fs::write(&at, b"[] ")?;
            assert_eq!(document.read(row).unwrap_err().code, "AD_LENGTH");
            fs::write(&at, b"{}")?;
            assert_eq!(document.read(row)?, b"{}");
        }
        Ok(())
    }

    #[test]
    fn retained_profile_identity_is_bound_to_original_bytes_not_the_path() -> Result<()> {
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        std::fs::copy(data.join("body.admesh"), root.join("body.admesh"))?;
        let path = root.join("profile.json");
        let mut bytes = std::fs::read(data.join("profile.json"))?;
        bytes.push(b' ');
        let digest = sha256(&bytes);
        let reference =
            serde_json::json!({"path":"profile.json","bytes":bytes.len(),"sha256":digest});
        std::fs::write(&path, &bytes)?;
        let mut bundle = Bundle::default();
        let file = bundle.resolve(root, &reference)?;
        let mut replacement = bytes.clone();
        *replacement.last_mut().unwrap() = b'\n';
        std::fs::write(&path, &replacement)?;
        let retained = bundle.profile(file, None)?;
        assert_eq!(retained.original.json, bytes);
        assert_eq!(retained.hash, digest);
        let fresh = load_profile(&path)?;
        assert_eq!(retained.meta, fresh.meta);
        assert_ne!(retained.hash, fresh.hash);
        assert_eq!(fresh.hash, sha256(&replacement));
        assert_eq!(
            bundle
                .resolve(root, &reference)
                .and_then(|file| bundle.profile(file, None))
                .err()
                .unwrap()
                .code,
            "AD_FILE_HASH"
        );
        Ok(())
    }

    #[test]
    fn hierarchy_reports_unicode_duplicates_without_hiding_earlier_matrix_errors() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let bytes = std::fs::read(dir.join("profile.json")).unwrap();
        let mut meta = parse_json(&bytes).unwrap();
        let read = |meta: &Value| {
            Bundle::default().profile(
                standalone(&dir.join("profile.json"), serde_json::to_vec(meta).unwrap()),
                None,
            )
        };
        meta["bone_table"][0]["name"] = "PĚST".into();
        meta["bone_table"][1]["name"] = "pěst".into();
        let duplicate = read(&meta).err().unwrap();
        assert_eq!(
            (duplicate.code, duplicate.detail.as_str()),
            ("AD_HIERARCHY", "pěst")
        );
        meta["bone_table"][0]["bind_component"][15] = 0.into();
        assert_eq!(read(&meta).err().unwrap().code, "AD_MATRIX");
        meta["bone_table"][0]["parent"] = 0.into();
        let root = read(&meta).err().unwrap();
        assert_eq!((root.code, root.detail.as_str()), ("AD_HIERARCHY", "PĚST"));
        meta["to_d"][15] = 0.into();
        assert_eq!(read(&meta).err().unwrap().code, "AD_MATRIX");
        for (field, path) in [
            ("source_skeleton", "/Game/Rig.Other"),
            ("source_mesh", "/Game/Body.body"),
        ] {
            meta[field] = path.into();
            let e = read(&meta).err().unwrap();
            assert_eq!((e.code, e.detail.as_str()), ("AD_ASSET_PATH", path));
        }
    }

    #[test]
    fn body_dimensions_precede_mask_integer_but_follow_binary_validation() -> Result<()> {
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let temp = tempfile::tempdir()?;
        let mut meta = parse_json(&std::fs::read(data.join("profile.json"))?)?;
        let mut bytes = std::fs::read(data.join("body.admesh"))?;
        let file = temp.path().join("body.admesh");
        std::fs::write(&file, &bytes)?;
        let error = |v: &Value| {
            Bundle::default()
                .profile(
                    standalone(
                        &temp.path().join("profile.json"),
                        serde_json::to_vec(v).unwrap(),
                    ),
                    None,
                )
                .err()
                .unwrap()
        };
        meta["mask_uv"] = 0.0.into();
        assert_eq!(error(&meta).detail, "Expected unsigned integer");
        meta["bone_table"].as_array_mut().unwrap().pop();
        assert_eq!(error(&meta).detail, "Body dimensions");
        bytes[28] = 1;
        std::fs::write(&file, &bytes)?;
        assert_eq!(error(&meta).code, "AD_FILE_HASH");
        meta["mesh"]["sha256"] = sha256(&bytes).into();
        assert_eq!(error(&meta).code, "AD_RESERVED");
        Ok(())
    }

    #[test]
    fn clip_header_requires_the_exact_rate_even_for_equivalent_fractions() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = load_profile(&dir.join("profile.json")).unwrap();
        let mut meta = parse_json(&std::fs::read(dir.join("hinge.json")).unwrap()).unwrap();
        meta["rate_num"] = 60.into();
        meta["rate_den"] = 2.into();
        let result = Bundle::default().clip(&dir, serde_json::to_vec(&meta).unwrap(), &[&profile]);
        assert_eq!(result.err().unwrap().code, "AD_CLIP_SHAPE");
    }

    #[test]
    fn clip_payload_diagnostic_precedes_a_conflicting_declaration() -> Result<()> {
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = load_profile(&data.join("profile.json"))?;
        let temp = tempfile::tempdir()?;
        let mut meta = parse_json(&std::fs::read(data.join("hinge.json"))?)?;
        let mut bytes = std::fs::read(data.join("hinge.adclip"))?;
        let end = bytes.len() - 4;
        bytes[end..].copy_from_slice(&f32::INFINITY.to_le_bytes());
        std::fs::write(temp.path().join("hinge.adclip"), &bytes)?;
        meta["poses"]["sha256"] = sha256(&bytes).into();
        meta["frames"] = 1.into();
        let error = |v: &Value| {
            Bundle::default()
                .clip(temp.path(), serde_json::to_vec(v).unwrap(), &[&profile])
                .err()
                .unwrap()
        };
        assert_eq!(error(&meta).code, "AD_NONFINITE");
        meta["poses"]["sha256"] = "0".repeat(64).into();
        assert_eq!(error(&meta).code, "AD_FILE_HASH");
        meta["source"] = "ue_sequence".into();
        assert_eq!(error(&meta).detail, "Clip origin");
        meta["profile_sha256"] = "1".repeat(64).into();
        assert_eq!(error(&meta).detail, "Clip belongs to another profile");
        Ok(())
    }
}
