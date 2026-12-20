use crate::create;
use ad_domain::{Capture, CatalogStatus};
use ad_interchange::{
    Error, Kind, Profile, Result, check_entry, checked_file, document, load_profile, read_metadata,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Creator,
    SetOfTwo,
    SetOfFour,
    Custom,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub origin: Origin,
    pub name: String,
    pub height_cm: f64,
    pub engine: String,
    pub project: String,
    pub build: String,
    pub mesh: String,
    pub skeleton: String,
    pub hash: String,
    pub body_hash: String,
}
impl Card {
    fn expected(&self) -> Capture {
        Capture {
            project: self.project.clone(),
            build: self.build.clone(),
            source_mesh: self.mesh.clone(),
            skeleton: self.skeleton.clone(),
            profile_hash: self.hash.clone(),
        }
    }
    pub fn status(&self, current: Option<&Capture>) -> CatalogStatus {
        self.expected().status(current, true)
    }
}

fn invalid(reason: &str) -> Error {
    Error::new("AD_CAPTURE", reason)
}
fn is_hash(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn library() -> Result<PathBuf> {
    // UE pairs the studio with an absolute path. Packaged Windows launchers
    // can redirect LocalAppData into their own per-package storage. Keep
    // established libraries in place and use a stable path for new ones.
    if let Some(home) = std::env::var_os("ASSDRIP_HOME") {
        let path = PathBuf::from(home);
        if !path.is_absolute() {
            return Err(invalid("ASSDRIP_HOME must be an absolute directory."));
        }
        return Ok(path.join("Bodies"));
    }
    let old = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("AssDrip/Bodies"));
    if let Some(existing) = &old
        && existing.is_dir()
    {
        return Ok(existing.clone());
    }
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|p| p.join(".assdrip/Bodies"))
        .or(old)
        .ok_or_else(|| invalid("Local profile storage is unavailable."))
}
pub fn list(root: &Path) -> Result<Vec<Card>> {
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    check_entry(root)?;
    let mut cards = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_hash(&name) || !entry.file_type()?.is_dir() {
            continue;
        }
        check_entry(&entry.path())?;
        let record = read_metadata(&entry.path().join("card.json"))?;
        let card: Card = serde_json::from_value(record).map_err(|e| Error::new("AD_CAPTURE", e))?;
        if card.hash != name {
            return Err(invalid("Card identity changed"));
        }
        cards.push(card);
    }
    cards.sort_by(|a, b| (&a.name, &a.hash).cmp(&(&b.name, &b.hash)));
    Ok(cards)
}
pub fn reopen(root: &Path, card: &Card) -> Result<Profile> {
    if !is_hash(&card.hash) {
        return Err(invalid("Invalid profile hash"));
    }
    let path = root.join(&card.hash);
    check_entry(&path)?;
    let p = load_profile(&path.join("profile.json"))?;
    if p.meta["origin"] == "ue_fbx" {
        let expected = reference_card(&p)?;
        if card.origin != Origin::Custom
            || card.hash != expected.hash
            || card.project != expected.project
            || card.build != expected.build
            || card.mesh != expected.mesh
            || card.skeleton != expected.skeleton
            || card.body_hash != expected.body_hash
            || card.engine != expected.engine
        {
            return Err(invalid("The reference body has changed."));
        }
        return Ok(p);
    }
    let probe = document(&path.join("probe.json"), Kind::Probe)?;
    let observed = capture(&p, &probe)?;
    if card.status(Some(&observed)) != CatalogStatus::Ready
        || p.meta["mesh"]["sha256"] != card.body_hash
    {
        return Err(invalid("Stale body. Capture a new version in UE."));
    }
    Ok(p)
}
fn capture(p: &Profile, probe: &serde_json::Value) -> Result<Capture> {
    if p.meta["origin"] != "ue" {
        return Err(Error::new(
            "AD_SYNTHETIC",
            "Only Unreal captures can enter My Bodies",
        ));
    }
    if p.meta["engine_build"] != probe["engine_build"]
        || p.meta["engine"] != probe["engine"]
        || !matches!(
            probe["capabilities"]["profile"].as_str(),
            Some("available" | "proven")
        )
    {
        return Err(invalid("Profile and Unreal probe must match"));
    }
    let field = |k: &str| p.meta[k].as_str().unwrap_or_default().to_owned();
    Ok(Capture {
        project: probe["project_id"].as_str().unwrap_or_default().into(),
        build: field("engine_build"),
        source_mesh: field("source_mesh"),
        skeleton: field("source_skeleton"),
        profile_hash: p.hash.clone(),
    })
}

/// Test the entire source mesh in the reference pose, including full body weights.
pub fn bind_error(p: &Profile) -> Result<f64> {
    let bind: Vec<_> = p.rig.0.iter().map(|b| b.bind).collect();
    let points = p
        .body
        .deform(&p.rig, &bind)
        .ok_or_else(|| invalid("Invalid skin"))?;
    Ok(points
        .iter()
        .zip(&p.body.positions)
        .map(|(a, b)| a.distance(*b))
        .fold(0., f64::max))
}

// An editor-exported reference has no native index map, pairing or probe.
// Its separate origin cannot pass register_expected or a native job.
fn reference_card(p: &Profile) -> Result<Card> {
    if p.meta["format"] != "assdrip.reference/1" || p.meta["origin"] != "ue_fbx" {
        return Err(invalid("Expected an FBX reference."));
    }
    let field = |key: &str| p.meta[key].as_str().unwrap_or_default().to_owned();
    let mesh = field("source_mesh");
    let (a, b) = p
        .body
        .positions
        .iter()
        .map(|p| p.y)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
            (a.min(y), b.max(y))
        });
    Ok(Card {
        origin: Origin::Custom,
        name: mesh.rsplit('.').next().unwrap_or("Body").to_string(),
        height_cm: (b - a) * 100.,
        engine: field("engine"),
        project: format!("reference-{}", field("profile_id")),
        build: field("engine_build"),
        mesh,
        skeleton: field("source_skeleton"),
        hash: p.hash.clone(),
        body_hash: p.meta["mesh"]["sha256"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    })
}
pub fn register_reference(root: &Path, file: &Path) -> Result<Card> {
    let p = load_profile(file)?;
    let card = reference_card(&p)?;
    if bind_error(&p)? > 1e-6 {
        return Err(invalid("Reference pose mismatch"));
    }
    fs::create_dir_all(root)?;
    check_entry(root)?;
    let target = root.join(&card.hash);
    if target.try_exists()? {
        reopen(root, &card)?;
        return Ok(card);
    }
    let stage = tempfile::Builder::new().prefix("ref-").tempdir_in(root)?;
    create(&stage.path().join("profile.json"), &p.original.json)?;
    create(&stage.path().join("body.admesh"), &p.original.payload)?;
    create(
        &stage.path().join("card.json"),
        &serde_json::to_vec(&card).map_err(|e| Error::new("AD_CAPTURE", e))?,
    )?;
    fs::rename(stage.path(), target)?;
    Ok(card)
}

/// Copy an immutable capture. Only the exact bytes recorded by the local adapter are accepted.
pub fn register(root: &Path, path: &Path, origin: Origin) -> Result<Card> {
    register_expected(root, path, origin, None)
}
pub(super) fn register_expected(
    root: &Path,
    path: &Path,
    origin: Origin,
    selection: Option<(&str, &str)>,
) -> Result<Card> {
    let profile = load_profile(path)?;
    if profile.meta["origin"] != "ue" {
        return Err(Error::new("AD_SYNTHETIC", "Test data is read-only"));
    }
    let dir = path.parent().ok_or_else(|| invalid("No capture folder"))?;
    let parent = dir
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| invalid("Open a profile in Saved/AssDrip/Captures"))?;
    let probe_path = parent.join("probe.json");
    let probe = document(&probe_path, Kind::Probe)?;
    let expected = capture(&profile, &probe)?;
    if selection.is_some_and(|(project, hash)| expected.project != project || profile.hash != hash)
    {
        return Err(invalid(
            "The selected capture has changed. Scan the project again.",
        ));
    }
    let receipt = read_metadata(&dir.join("capture.json"))?;
    if receipt["project_id"] != expected.project
        || receipt["profile"]["sha256"] != expected.profile_hash
        || receipt["profile"]["path"] != "profile.json"
        || receipt["index_map"]["path"] != "indices.bin"
        || profile.meta["mesh"]["path"] != "body.admesh"
        || !dir
            .file_name()
            .is_some_and(|s| profile.meta["profile_id"] == s.to_string_lossy().as_ref())
    {
        return Err(invalid(
            "Capture identity differs from the original profile",
        ));
    }
    let ids = checked_file(dir, &receipt["index_map"])?;
    if ids.len()
        != 4 * (profile.body.slots as usize
            + profile.body.positions.len()
            + 4 * profile.body.faces.len())
    {
        return Err(invalid("Incomplete LOD0 index map"));
    }
    if bind_error(&profile)? > 1e-6 {
        return Err(invalid("Reference pose mismatch"));
    }
    let (a, b) = profile
        .body
        .positions
        .iter()
        .map(|p| p.y)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
            (a.min(y), b.max(y))
        });
    let name = expected
        .source_mesh
        .split('.')
        .next_back()
        .unwrap_or_default()
        .trim_start_matches("MH_")
        .trim_end_matches("_FullBody")
        .to_string();
    let card = Card {
        origin,
        name,
        height_cm: (b - a) * 100.,
        engine: profile.meta["engine"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        project: expected.project,
        build: expected.build,
        mesh: expected.source_mesh,
        skeleton: expected.skeleton,
        hash: expected.profile_hash,
        body_hash: profile.meta["mesh"]["sha256"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    fs::create_dir_all(root)?;
    check_entry(root)?;
    let target = root.join(&card.hash);
    if target.try_exists()? {
        let old: Card = serde_json::from_value(read_metadata(&target.join("card.json"))?)
            .map_err(|e| Error::new("AD_CAPTURE", e))?;
        if old.origin != origin || old.hash != card.hash {
            return Err(invalid(
                "This capture is already registered under another source",
            ));
        }
        reopen(root, &old)?;
        return Ok(old);
    }
    let stage = tempfile::Builder::new().prefix("body-").tempdir_in(root)?;
    let out = stage.path();
    create(
        &out.join("profile.json"),
        &checked_file(dir, &receipt["profile"])?,
    )?;
    create(
        &out.join("body.admesh"),
        &checked_file(dir, &profile.meta["mesh"])?,
    )?;
    create(&out.join("indices.bin"), &ids)?;
    create(
        &out.join("probe.json"),
        &serde_json::to_vec(&probe).map_err(|e| Error::new("AD_CAPTURE", e))?,
    )?;
    create(
        &out.join("card.json"),
        &serde_json::to_vec(&card).map_err(|e| Error::new("AD_CAPTURE", e))?,
    )?;
    if load_profile(&out.join("profile.json"))?.hash != card.hash {
        return Err(invalid("Copy integrity check failed"));
    }
    fs::rename(out, &target)?;
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_profiles_never_enter_the_catalog() {
        let folder = tempfile::tempdir().unwrap();
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../internal_docs/examples/fixed/data/profile.json");
        assert_eq!(
            register(folder.path(), &p, Origin::Creator)
                .unwrap_err()
                .code,
            "AD_SYNTHETIC"
        );
        assert!(list(folder.path()).unwrap().is_empty());
        assert!(bind_error(&load_profile(&p).unwrap()).unwrap() < 1e-10);
    }
}
