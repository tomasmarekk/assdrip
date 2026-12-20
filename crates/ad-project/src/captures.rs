//! Read the packaged editor's capture directory without asking users to find
//! individual JSON files. Discovery is read-only. Registration checks payloads.
use crate::{
    catalog::{self, Origin},
    motion,
};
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
        if name.len() == 32
            && name
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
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
fn identify(source: &Value, meta: &Value) -> Result<(Origin, String)> {
    if source["origin"] == "SkeletalMesh" {
        let path = source["mesh"].as_str().unwrap_or_default();
        let skeleton = source["skeleton"].as_str().unwrap_or_default();
        if !path.starts_with("/Game/")
            || !skeleton.starts_with("/Game/")
            || path.contains("..")
            || skeleton.contains("..")
            || meta["origin"] != "ue"
            || meta["source_mesh"] != path
            || meta["source_skeleton"] != skeleton
        {
            return Err(error("Body mesh and capture do not match."));
        }
        let name = path
            .rsplit_once('.')
            .map(|(_, n)| n)
            .filter(|n| !n.is_empty() && !n.contains('/'))
            .ok_or_else(|| error("Missing asset name."))?;
        return Ok((Origin::Custom, name.to_owned()));
    }
    let path = source["character"].as_str().unwrap_or_default();
    let origin = match source["origin"].as_str() {
        Some("Creator") if path.starts_with("/MetaHumanCharacter/Optional/Presets/") => {
            Origin::Creator
        }
        Some("Custom") if path.starts_with("/Game/") => Origin::Custom,
        _ => {
            return Err(error(
                "Unrecognized body source. Use the individual profile import.",
            ));
        }
    };
    let work = source["working"].as_str().unwrap_or_default();
    let (parent, leaf) = work
        .rsplit_once('/')
        .ok_or_else(|| error("Working character missing"))?;
    let (asset, object) = leaf
        .split_once('.')
        .ok_or_else(|| error("Working character name"))?;
    let expected = format!("{parent}/Source/{asset}_FullBody.{asset}_FullBody");
    if !parent.starts_with("/Game/AssDripLab/Profiles/")
        || !asset.starts_with("MH_")
        || asset != object
        || meta["source_mesh"] != expected
        || meta["source_skeleton"] != source["skeleton"]
        || meta["origin"] != "ue"
    {
        return Err(error("Working body and capture do not match."));
    }
    Ok((origin, asset.trim_start_matches("MH_").to_owned()))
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
    if meta["engine_build"] != probe["engine_build"]
        || meta["engine"] != probe["engine"]
        || meta["profile_id"]
            != dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref()
    {
        return Err(error("Capture belongs to another engine build or folder."));
    }
    let (origin, name) = identify(&source, &meta)?;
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
    list.profiles
        .sort_by(|a, b| (&a.name, &a.profile_hash).cmp(&(&b.name, &b.profile_hash)));
    Ok(list)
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
            Some((&self.id, &entry.profile_hash)),
        )?;
        if !include_clips || entry.motions.is_empty() {
            return Ok(0);
        }
        let profile = catalog::reopen(library, &card)?;
        for (path, meta) in &entry.motions {
            cancelled(stop)?;
            if document(path, Kind::Clip)? != *meta {
                return Err(error("Clip changed since discovery."));
            }
            motion::register(library, &profile, path)?;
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
        let mut profile = json!({"source_mesh":"/Game/AssDripLab/Profiles/P_Test/Source/MH_Test_FullBody.MH_Test_FullBody","source_skeleton":"rig","origin":"ue"});
        assert_eq!(
            identify(&source, &profile).unwrap(),
            (Origin::Creator, "Test".to_owned())
        );
        source["origin"] = "Custom".into();
        assert!(identify(&source, &profile).is_err());
        source["character"] = "/Game/Characters/MH_Test.MH_Test".into();
        assert_eq!(identify(&source, &profile).unwrap().0, Origin::Custom);
        profile["origin"] = "synthetic".into();
        assert!(identify(&source, &profile).is_err());
        profile["origin"] = "ue".into();
        source["skeleton"] = "another".into();
        assert!(identify(&source, &profile).is_err());
        source["skeleton"] = "rig".into();
        source["working"] = "/Game/AssDripLab/Profiles/P_2/MH_Test.MH_Test".into();
        assert!(identify(&source, &profile).is_err());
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
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/probe.json");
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
