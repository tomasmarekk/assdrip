use crate::create;
use ad_interchange::{
    Clip, Error, Kind, Profile, Result, check_entry, checked_file, document, load_clip, sha256,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub frames: u64,
}

pub fn list(root: &Path, profile: &Profile) -> Result<Vec<Entry>> {
    let mut list = Vec::new();
    let dir = root.join(&profile.hash).join("clips");
    if !dir.try_exists()? {
        return Ok(list);
    }
    check_entry(&dir)?;
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        if name.len() != 64 || !item.file_type()?.is_dir() {
            continue;
        }
        check_entry(&item.path())?;
        let path = item.path().join("motion.json");
        let meta = document(&path, Kind::Clip)?;
        if meta["profile_sha256"] != profile.hash {
            continue;
        }
        list.push(Entry {
            path,
            name: meta["clip_id"].as_str().unwrap_or_default().into(),
            frames: meta["frames"].as_u64().unwrap_or(0),
        });
    }
    // Preserve the selected project sequence and original walk as
    // startup choices when users expand the local motion library.
    let priority = |entry: &Entry| match entry.name.as_str() {
        "Custom" => 0,
        "Walk" => 1,
        "Run" => 2,
        "Body_ROM" => 3,
        _ => 4,
    };
    list.sort_by(|a, b| (priority(a), &a.name, &a.path).cmp(&(priority(b), &b.name, &b.path)));
    Ok(list)
}

pub fn register(root: &Path, profile: &Profile, path: &Path) -> Result<Clip> {
    let dir = root.join(&profile.hash);
    if !dir.join("card.json").try_exists()? {
        return load_clip(path, profile);
    }
    check_entry(&dir)?;
    let mut meta = document(path, Kind::Clip)?;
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
    if target.try_exists()? {
        check_entry(&target)?;
        return load_clip(&target.join("motion.json"), profile);
    }
    let stage = tempfile::Builder::new()
        .prefix("clip-")
        .tempdir_in(&clips)?;
    let out = stage.path();
    create(&out.join("motion.adclip"), &bytes)?;
    create(&out.join("motion.json"), &data)?;
    let clip = load_clip(&out.join("motion.json"), profile)?;
    fs::rename(out, &target)?;
    Ok(clip)
}
