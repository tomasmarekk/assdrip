//! Read the packaged editor's capture directory without asking users to find
//! individual JSON files. Discovery is read-only. Registration checks payloads.
use crate::{
    catalog::{self, Origin},
    motion,
};
use ad_domain::kernel::paths::Policy;
use ad_interchange::{Error, Kind, Result, check_entry, checked_file, document, read_metadata};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub origin: Origin,
    pub profile_hash: String,
    pub clips: Vec<String>,
    path: PathBuf,
    motions: Vec<(PathBuf, Value)>,
}

pub struct List {
    pub profiles: Vec<Item>,
    pub issues: Vec<String>,
    project: PathBuf,
    id: String,
}
fn error(msg: impl ToString) -> Error {
    Error::new("AD_CAPTURE", msg)
}
fn cancelled(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        Err(error("Discovery cancelled"))
    } else {
        Ok(())
    }
}
fn directories(root: &Path, stop: &AtomicBool) -> Result<Vec<PathBuf>> {
    check_entry(root)?;
    let mut list = vec![];
    for entry in fs::read_dir(root)? {
        cancelled(stop)?;
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if Policy::CaptureDir.check(&name).map_err(error)? {
            check_entry(&entry.path())?;
            if entry.file_type()?.is_dir() {
                list.push(entry.path());
            }
        }
    }
    list.sort();
    Ok(list)
}

fn paired(project: &Path) -> Result<(PathBuf, Value)> {
    check_entry(project)?;
    if !project
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("uproject"))
        || read_metadata(project)?["FileVersion"].as_u64().is_none()
    {
        return Err(error("Choose the authoring .uproject file."));
    }
    let project = project.canonicalize()?;
    let saved = project
        .parent()
        .ok_or_else(|| error("Project directory missing"))?
        .join("Saved");
    let base = saved.join("AssDrip");
    for folder in [&saved, &base] {
        check_entry(folder).map_err(|_| error(crate::unreal::capture_help(&project)))?;
    }
    let pair = read_metadata(&base.join("pairing.json"))?;
    let probe = document(&base.join("probe.json"), Kind::Probe)?;
    let root = base.to_string_lossy();
    let normalized = root.strip_prefix(r"\\?\").unwrap_or(&root);
    if pair["project_id"] != probe["project_id"] || pair["root"] != normalized.to_lowercase() {
        return Err(error(
            "This project moved or its pairing changed. Choose the original editor project.",
        ));
    }
    Ok((base, probe))
}
fn identify(source: &Value, meta: &Value, probe: &Value, folder: &str) -> Result<(Origin, String)> {
    use ad_domain::kernel::captures::{Evidence, inspect};
    let source_field = |key: &str| catalog::text(&source[key]);
    let fields = ["origin", "source_mesh"]
        .map(|key| catalog::text(&meta[key]))
        .into_iter()
        .chain(["origin", "character", "mesh", "skeleton"].map(source_field));
    let facts = [
        meta["engine_build"] == probe["engine_build"],
        meta["engine"] == probe["engine"],
        meta["profile_id"] == folder,
        meta["source_skeleton"] == source["skeleton"],
    ]
    .map(usize::from);
    let proof = Evidence::Discover(source_field("working"));
    let checked = inspect(proof, source_field("mesh"), fields, &facts)
        .map_err(|(code, detail)| Error::new(code, detail))?;
    let origin = if checked.custom {
        Origin::Custom
    } else {
        Origin::Creator
    };
    Ok((origin, checked.title.to_owned()))
}
fn item(dir: &Path, probe: &Value, stop: &AtomicBool) -> Result<Item> {
    check_entry(dir)?;
    let source = read_metadata(&dir.join("source.json"))?;
    let receipt = read_metadata(&dir.join("capture.json"))?;
    if receipt["project_id"] != probe["project_id"] || receipt["profile"]["path"] != "profile.json"
    {
        return Err(error("Project identity changed."));
    }
    let meta = Kind::Profile.parse(&checked_file(dir, &receipt["profile"])?)?;
    let hash = receipt["profile"]["sha256"]
        .as_str()
        .ok_or_else(|| error("Profile hash missing"))?;
    let folder_id = dir.file_name().unwrap_or_default().to_string_lossy();
    let (origin, name) = identify(&source, &meta, probe, &folder_id)?;
    let mut motions = vec![];
    let mut clips = vec![];
    let folder = dir.join("clips");
    if folder.try_exists()? {
        for clip in directories(&folder, stop)? {
            let path = clip.join("motion.json");
            if !path.try_exists()? {
                continue;
            }
            let motion = document(&path, Kind::Clip)?;
            if motion["profile_sha256"] != hash || motion["source"] != "ue_sequence" {
                return Err(error(format!(
                    "A motion does not match {name}. Recapture it or add the body separately."
                )));
            }
            clips.push(motion["clip_id"].as_str().unwrap_or_default().to_string());
            motions.push((path, motion));
        }
    }
    Ok(Item {
        name,
        origin,
        profile_hash: hash.to_owned(),
        clips,
        path: dir.join("profile.json"),
        motions,
    })
}
pub fn discover(project: &Path, stop: &AtomicBool) -> Result<List> {
    let (base, probe) = paired(project)?;
    let mut list = List {
        project: project.into(),
        id: probe["project_id"].as_str().unwrap_or_default().to_owned(),
        profiles: vec![],
        issues: vec![],
    };
    let root = base.join("Captures");
    if root.try_exists()? {
        for dir in directories(&root, stop)? {
            // The editor also creates temporary native samples to check stale assets.
            if !dir.join("capture.json").try_exists()? {
                continue;
            }
            if !dir.join("source.json").try_exists()? {
                list.issues.push(
                    "A capture has no source record. Import its profile.json separately.".into(),
                );
                continue;
            }
            match item(&dir, &probe, stop) {
                Ok(entry) => list.profiles.push(entry),
                Err(e) => list.issues.push(format!(
                    "{} · {e}",
                    dir.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
    }
    cancelled(stop)?;
    ad_domain::kernel::profiles::indexed(
        &mut list.profiles,
        |p| ([&p.profile_hash, &p.name], p.origin as usize, ""),
        &mut [],
    )
    .ok_or_else(|| error("Could not check the capture list."))?;
    Ok(list)
}
fn checked_motion(dir: &Path, path: &Path, expected: &Value) -> Result<Value> {
    let current = document(path, Kind::Clip)?;
    if current != *expected {
        return Err(error("Clip changed since discovery."));
    }
    check_entry(dir)?;
    if !dir.join("card.json").try_exists()? {
        return Err(error(
            "Body card missing from the library. Register the body again.",
        ));
    }
    Ok(current)
}

impl List {
    pub fn copy(
        &self,
        index: usize,
        library: &Path,
        include_clips: bool,
        stop: &AtomicBool,
    ) -> Result<usize> {
        cancelled(stop)?;
        let entry = self
            .profiles
            .get(index)
            .ok_or_else(|| error("No such capture"))?;
        let (base, probe) = paired(&self.project)?;
        let captures = base.join("Captures");
        check_entry(&captures)?;
        if probe["project_id"] != self.id
            || !entry.path.starts_with(&captures)
            || item(entry.path.parent().unwrap(), &probe, stop)? != *entry
        {
            return Err(error("Capture changed after discovery. Refresh the list."));
        }
        let card = catalog::register_expected(
            library,
            &entry.path,
            entry.origin,
            Some([&self.id, &entry.profile_hash]),
        )?;
        if !include_clips || entry.motions.is_empty() {
            return Ok(0);
        }
        let profile = catalog::reopen(library, &card)?;
        let dir = library.join(&card.hash);
        for (path, meta) in &entry.motions {
            cancelled(stop)?;
            let current = checked_motion(&dir, path, meta)?;
            motion::store(&dir, &profile, path, current)?;
        }
        Ok(entry.motions.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn verify_classification_and_working_paths() {
        let mut source = json!({"character":"/MetaHumanCharacter/Optional/Presets/Test.Test","origin":"Creator","working":"/Game/AssDripLab/Profiles/P_Test/MH_Test.MH_Test","skeleton":"rig"});
        let mut profile = json!({"source_mesh":"/Game/AssDripLab/Profiles/P_Test/Source/MH_Test_FullBody.MH_Test_FullBody","source_skeleton":"rig","origin":"ue","profile_id":"P_Test"});
        assert_eq!(
            identify(&source, &profile, &Value::Null, "P_Test").unwrap(),
            (Origin::Creator, "Test".to_owned())
        );
        source["origin"] = "Custom".into();
        assert!(identify(&source, &profile, &Value::Null, "P_Test").is_err());
        source["character"] = "/Game/Characters/MH_Test.MH_Test".into();
        assert_eq!(
            identify(&source, &profile, &Value::Null, "P_Test")
                .unwrap()
                .0,
            Origin::Custom
        );
        profile["origin"] = "synthetic".into();
        assert!(identify(&source, &profile, &Value::Null, "P_Test").is_err());
        profile["origin"] = "ue".into();
        source["skeleton"] = "another".into();
        assert!(identify(&source, &profile, &Value::Null, "P_Test").is_err());
        source["skeleton"] = "rig".into();
        source["working"] = "/Game/AssDripLab/Profiles/P_2/MH_Test.MH_Test".into();
        assert!(identify(&source, &profile, &Value::Null, "P_Test").is_err());
    }
    #[test]
    fn direct_mesh_names_and_capture_error_order() {
        let path = "/Game/Folder.1/Body.Žofie";
        let mut source = json!({"origin":"SkeletalMesh","mesh":path,"skeleton":"/Game/Rig.Rig"});
        let mut meta = json!({
            "profile_id":"id", "engine":"5.9", "engine_build":"a", "origin":"ue",
            "source_mesh":path, "source_skeleton":source["skeleton"]
        });
        let probe = json!({"engine":"5.9","engine_build":"a"});
        assert_eq!(
            identify(&source, &meta, &probe, "id").unwrap(),
            (Origin::Custom, "Žofie".into())
        );
        source["mesh"] = "/Game/Body.".into();
        let err = |source: &Value, meta: &Value, folder: &str| {
            let error = identify(source, meta, &probe, folder).unwrap_err();
            assert_eq!(error.code, "AD_CAPTURE");
            error.detail
        };
        assert_eq!(
            err(&source, &meta, "other"),
            "Capture belongs to another engine build or folder."
        );
        assert_eq!(
            err(&source, &meta, "id"),
            "Body mesh and capture do not match."
        );
        meta["source_mesh"] = source["mesh"].clone();
        assert_eq!(err(&source, &meta, "id"), "Missing asset name.");
        source["skeleton"] = "/Game/../Rig.Rig".into();
        meta["source_skeleton"] = source["skeleton"].clone();
        assert_eq!(
            err(&source, &meta, "id"),
            "Body mesh and capture do not match."
        );
    }

    #[test]
    fn discovered_motion_is_copied_only_for_its_checked_capture() -> Result<()> {
        use ad_interchange::{load_profile, sha256};
        let temp = tempfile::tempdir()?;
        let library = temp.path().join("library");
        let project = temp.path().join("App.uproject");
        let base = temp.path().join("Saved/AssDrip");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
        let data = fixtures.join("fixed/data");
        let mut profile = load_profile(&data.join("profile.json"))?;
        profile.meta["origin"] = "ue".into();
        let dir = base
            .join("Captures")
            .join(profile.meta["profile_id"].as_str().unwrap());
        let clips = dir.join("clips").join("b".repeat(32));
        fs::create_dir_all(&clips)?;
        fs::write(&project, br#"{"FileVersion":3}"#)?;
        let mut probe = read_metadata(&fixtures.join("probe.json"))?;
        probe["capabilities"]["profile"] = "available".into();
        fs::write(base.join("probe.json"), probe.to_string())?;
        let path = base.canonicalize()?.to_string_lossy().to_lowercase();
        let pair =
            json!({"root":path.trim_start_matches(r"\\?\"),"project_id":probe["project_id"]});
        fs::write(base.join("pairing.json"), pair.to_string())?;
        let bytes = profile.meta.to_string();
        let hash = sha256(bytes.as_bytes());
        let body = &profile.body;
        let ids =
            vec![0u8; 4 * (body.slots as usize + body.positions.len() + 4 * body.faces.len())];
        let source = json!({"origin":"SkeletalMesh","mesh":profile.meta["source_mesh"],"skeleton":profile.meta["source_skeleton"]});
        let receipt = json!({
            "project_id":probe["project_id"],
            "profile":{"path":"profile.json","bytes":bytes.len(),"sha256":hash},
            "index_map":{"path":"indices.bin","bytes":ids.len(),"sha256":sha256(&ids)}
        });
        fs::write(dir.join("source.json"), source.to_string())?;
        fs::write(dir.join("capture.json"), receipt.to_string())?;
        fs::write(dir.join("profile.json"), bytes)?;
        fs::write(dir.join("body.admesh"), &profile.original.payload)?;
        fs::write(dir.join("indices.bin"), ids)?;
        let mut meta = document(&data.join("hinge.json"), Kind::Clip)?;
        meta["source"] = "ue_sequence".into();
        meta["profile_sha256"] = hash.clone().into();
        let motion = clips.join("motion.json");
        fs::write(&motion, meta.to_string())?;
        fs::copy(data.join("hinge.adclip"), clips.join("hinge.adclip"))?;
        let stop = AtomicBool::new(false);
        let list = discover(&project, &stop)?;
        assert!(list.issues.is_empty(), "{:?}", list.issues);
        assert_eq!(list.profiles[0].clips, ["Hinge30"]);
        assert!(
            list.copy(0, &library, true, &AtomicBool::new(true))
                .is_err()
        );
        let mut replacement = meta.clone();
        replacement["clip_id"] = "Other".into();
        fs::write(&motion, replacement.to_string())?;
        assert_eq!(
            list.copy(0, &library, true, &stop).unwrap_err().detail,
            "Capture changed after discovery. Refresh the list."
        );
        assert!(!library.exists());
        // A changed source takes precedence if the destination card also disappeared.
        assert_eq!(
            checked_motion(temp.path(), &motion, &meta)
                .unwrap_err()
                .detail,
            "Clip changed since discovery."
        );
        fs::write(&motion, meta.to_string())?;
        let missing = checked_motion(temp.path(), &motion, &meta).unwrap_err();
        assert_eq!(missing.code, "AD_CAPTURE");
        assert_eq!(
            missing.detail,
            "Body card missing from the library. Register the body again."
        );
        assert_eq!(list.copy(0, &library, false, &stop)?, 0);
        let stored = library.join(&hash).join("clips");
        assert!(!stored.exists());
        assert_eq!(list.copy(0, &library, true, &stop)?, 1);
        assert_eq!(list.copy(0, &library, true, &stop)?, 1);
        assert_eq!(fs::read_dir(stored)?.count(), 1);
        Ok(())
    }

    #[test]
    fn ignore_internal_samples_and_report_unpaired_moved_and_incomplete_inputs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Projekt s mezerami");
        let project = root.join("App.uproject");
        let base = root.join("Saved/AssDrip");
        let folder = base.join("Captures").join("a".repeat(32));
        fs::create_dir_all(&folder)?;
        fs::write(&project, br#"{"FileVersion":3}"#)?;
        let stop = AtomicBool::new(false);
        assert!(discover(&project, &stop).is_err());
        let probe =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/probe.json");
        fs::copy(&probe, base.join("probe.json"))?;
        let mut path = base.canonicalize()?.to_string_lossy().to_lowercase();
        if path.starts_with(r"\\?\") {
            path.drain(..4);
        }
        let pair = base.join("pairing.json");
        let id = read_metadata(&probe)?["project_id"].clone();
        fs::write(&pair, json!({"root":path,"project_id":id}).to_string())?;
        let empty = discover(&project, &stop)?;
        assert!(empty.profiles.is_empty() && empty.issues.is_empty());
        fs::write(folder.join("capture.json"), b"{}")?;
        assert_eq!(discover(&project, &stop)?.issues.len(), 1);
        fs::write(folder.join("source.json"), b"{}")?;
        let invalid = discover(&project, &stop)?;
        assert_eq!(invalid.issues.len(), 1);
        assert!(invalid.profiles.is_empty());
        assert!(discover(&project, &AtomicBool::new(true)).is_err());
        fs::write(&pair, json!({"root":"moved","project_id":id}).to_string())?;
        assert!(discover(&project, &stop).is_err());
        Ok(())
    }
}
