use crate::create;
pub use ad_domain::kernel::profiles::ClipList;
use ad_interchange::{
    Clip, Error, Kind, Profile, Result, check_entry, checked_file, document, load_clip,
    load_clip_checked, sha256,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub frames: u64,
}

pub fn list(root: &Path, profile: &Profile) -> Result<Vec<Entry>> {
    select(root, profile, ClipList::All)
}

/// Prefer the current clip when switching bodies. With no preference use
/// the first clip in catalogue order. The clip schema forbids empty IDs.
pub fn preferred(root: &Path, profile: &Profile, name: Option<&str>) -> Result<Option<Arc<Clip>>> {
    select(root, profile, ClipList::Preferred(name.unwrap_or_default()))?
        .pop()
        .map(|e| load_clip(&e.path, profile).map(Arc::new))
        .transpose()
}

pub fn select(root: &Path, profile: &Profile, choice: ClipList<'_>) -> Result<Vec<Entry>> {
    let mut list = Vec::new();
    let dir = root.join(&profile.hash).join("clips");
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    check_entry(&dir)?;
    let mut linked = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        if name.len() != 64 || !item.file_type()?.is_dir() {
            continue;
        }
        check_entry(&item.path())?;
        let path = item.path().join("motion.json");
        let meta = document(&path, Kind::Clip)?;
        linked.push(usize::from(meta["profile_sha256"] == profile.hash));
        list.push(Some(Entry {
            path,
            name: meta["clip_id"].as_str().unwrap_or_default().into(),
            frames: meta["frames"].as_u64().unwrap_or(0),
        }));
    }
    // Entries share the same directory and filename. The intermediate
    // component distinguishes duplicate IDs without lossy path conversion.
    let rows = list.iter().flatten().map(|e| {
        let key = e.path.parent().unwrap().file_name().unwrap();
        [key.as_encoded_bytes(), e.name.as_bytes()]
    });
    let failed = || Error::new("AD_CORE", "Cannot read the motion library.");
    ad_domain::kernel::profiles::motions(rows, &linked, choice)
        .ok_or_else(failed)?
        .into_iter()
        .map(|i| list[i].take().ok_or_else(failed))
        .collect()
}

pub fn register(root: &Path, profile: &Profile, path: &Path) -> Result<Clip> {
    let dir = root.join(&profile.hash);
    if !dir.join("card.json").try_exists()? {
        return load_clip(path, profile);
    }
    check_entry(&dir)?;
    store(&dir, profile, path, document(path, Kind::Clip)?)
}

/// Copy from the exact metadata inspected at selection. A subsequent
/// change to the pose file still has to satisfy the original digest.
pub(super) fn store(
    dir: &Path,
    profile: &Profile,
    path: &Path,
    mut meta: serde_json::Value,
) -> Result<Clip> {
    if meta["profile_sha256"] != profile.hash || meta["source"] == "synthetic" {
        return Err(Error::new(
            "AD_PROFILE_MISMATCH",
            "Clip belongs to a different body",
        ));
    }
    let bytes = checked_file(
        path.parent()
            .ok_or_else(|| Error::new("AD_PATH", "Clip directory"))?,
        &meta["poses"],
    )?;
    meta["poses"]["path"] = "motion.adclip".into();
    let data = serde_json::to_vec(&meta).map_err(|e| Error::new("AD_JSON", e))?;
    let clips = dir.join("clips");
    fs::create_dir_all(&clips)?;
    check_entry(&clips)?;
    let target = clips.join(sha256(&data));
    let read = |folder: &Path| {
        load_clip_checked(&folder.join("motion.json"), profile, |json| {
            if json != data.as_slice() {
                return Err(Error::new("AD_CAPTURE", "Stored motion identity changed."));
            }
            Ok(())
        })
    };
    if target.try_exists()? {
        check_entry(&target)?;
        return read(&target);
    }
    let stage = tempfile::Builder::new()
        .prefix("clip-")
        .tempdir_in(&clips)?;
    let out = stage.path();
    create(&out.join("motion.adclip"), &bytes)?;
    create(&out.join("motion.json"), &data)?;
    let clip = read(out)?;
    fs::rename(out, &target)?;
    Ok(clip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspected_clip_is_not_replaced_by_a_second_valid_document() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let mut body = ad_interchange::load_profile(&data.join("profile.json"))?;
        body.meta["origin"] = "ue".into();
        let dir = root.join(&body.hash);
        fs::create_dir(&dir)?;
        let path = root.join("motion.json");
        let mut meta = document(&data.join("hinge.json"), Kind::Clip)?;
        meta["source"] = "ue_sequence".into();
        fs::write(&path, meta.to_string())?;
        let inspected = document(&path, Kind::Clip)?;
        meta["clip_id"] = "Another".into();
        fs::write(&path, meta.to_string())?;
        let payload = root.join("hinge.adclip");
        fs::copy(data.join("hinge.adclip"), &payload)?;
        // Unregistered manual imports still display the current file.
        assert_eq!(register(root, &body, &path)?.id.0, "Another");
        let clip = store(&dir, &body, &path, inspected.clone())?;
        assert_eq!(clip.id.0, "Hinge30");
        let stored = dir
            .join("clips")
            .join(sha256(&clip.original.json))
            .join("motion.json");
        assert_eq!(
            store(&dir, &body, &path, inspected.clone())?.id.0,
            "Hinge30"
        );
        meta["poses"]["path"] = "motion.adclip".into();
        fs::write(&stored, meta.to_string())?;
        assert_eq!(load_clip(&stored, &body)?.id.0, "Another");
        let rejected = store(&dir, &body, &path, inspected.clone()).err().unwrap();
        assert_eq!(rejected.detail, "Stored motion identity changed.");
        // The stored document cannot redirect validation to damaged poses.
        fs::write(stored.with_file_name("motion.adclip"), b"wrong length")?;
        assert_eq!(load_clip(&stored, &body).err().unwrap().code, "AD_LENGTH");
        let rejected = store(&dir, &body, &path, inspected.clone()).err().unwrap();
        assert_eq!(rejected.code, "AD_CAPTURE");
        assert_eq!(rejected.detail, "Stored motion identity changed.");
        fs::write(&stored, &clip.original.json)?;
        assert_eq!(
            store(&dir, &body, &path, inspected.clone())
                .err()
                .unwrap()
                .code,
            "AD_LENGTH"
        );
        fs::write(
            stored.with_file_name("motion.adclip"),
            &clip.original.payload,
        )?;
        fs::write(payload, b"wrong length")?;
        assert_eq!(
            store(&dir, &body, &path, inspected).err().unwrap().code,
            "AD_LENGTH"
        );
        Ok(())
    }

    #[test]
    fn library_switch_fallback_and_duplicate_selection_use_the_same_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let body = ad_interchange::load_profile(&data.join("profile.json"))?;
        assert!(preferred(root, &body, None)?.is_none());
        let clips = root.join(&body.hash).join("clips");
        let mut meta = document(&data.join("hinge.json"), Kind::Clip)?;
        for (dir, name) in [
            ("f", "Walk"),
            ("e", "Custom"),
            ("c", "Walk"),
            ("a", "Walk"),
            ("d", "Run"),
            ("b", "A"),
        ] {
            let folder = clips.join(dir.repeat(64));
            fs::create_dir_all(&folder)?;
            meta["clip_id"] = name.into();
            meta["profile_sha256"] = if dir == "a" {
                "0".repeat(64)
            } else {
                body.hash.clone()
            }
            .into();
            fs::write(
                folder.join("motion.json"),
                serde_json::to_vec(&meta).unwrap(),
            )?;
            fs::copy(data.join("hinge.adclip"), folder.join("hinge.adclip"))?;
        }
        let sorted = list(root, &body)?;
        assert_eq!(
            sorted.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["Custom", "Walk", "Walk", "Run", "A"]
        );
        let walks = select(root, &body, ClipList::Named("Walk"))?;
        assert_eq!(walks.len(), 2);
        assert!(walks[0].path.starts_with(clips.join("c".repeat(64))));
        assert!(walks[1].path.starts_with(clips.join("f".repeat(64))));
        assert!(select(root, &body, ClipList::Named("walk"))?.is_empty());
        let first = select(root, &body, ClipList::FirstNamed("Walk"))?;
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].path, walks[0].path);
        assert!(select(root, &body, ClipList::FirstNamed("walk"))?.is_empty());
        for (name, want) in [
            (None, "Custom"),
            (Some("Run"), "Run"),
            (Some("Missing"), "Custom"),
        ] {
            let clip = preferred(root, &body, name)?.unwrap();
            assert_eq!(clip.id.0, want);
        }
        // Even an unselected clip must pass the original metadata checks.
        fs::write(clips.join("a".repeat(64)).join("motion.json"), b"{")?;
        assert!(preferred(root, &body, Some("Run")).is_err());
        assert!(select(root, &body, ClipList::FirstNamed("Walk")).is_err());
        Ok(())
    }
}
