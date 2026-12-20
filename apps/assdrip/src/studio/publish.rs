//! Write a new project from the registry closure of the exported assets only.
use super::*;
use ad_interchange::{check_entry, load_job, load_result, read_metadata};
use ad_project::storage::new_item_id;
use std::fs;
use std::io::Write;

pub(super) fn slug(input: &str, fallback: &str) -> String {
    let name: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect();
    if name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        name
    } else {
        format!("{fallback}{name}")
    }
}
fn relative_package(path: &str) -> Result<&str> {
    let rel = path
        .strip_prefix("/Game/")
        .ok_or_else(|| invalid("Unexpected package outside Content."))?;
    if rel.split('/').any(|part| {
        part.is_empty()
            || !part
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    }) {
        return Err(invalid(format!("Cannot migrate package {path}.")));
    }
    Ok(rel)
}
fn copy_native(
    source: &Path,
    out: &Path,
    report: &Value,
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<PathBuf> {
    let packages = report["packages"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("Unreal did not return any packages."))?;
    let parent = out
        .parent()
        .ok_or_else(|| invalid("Choose a destination for the Unreal project."))?;
    check_entry(parent)?;
    if out.try_exists()? || parent.canonicalize()?.starts_with(source.canonicalize()?) {
        return Err(invalid(
            "Choose a new directory outside the authoring workspace.",
        ));
    }
    let stage = tempfile::Builder::new()
        .prefix("Preparing-")
        .tempdir_in(parent)?;
    let content = source.join("Content");
    check_entry(&content)?;
    let staged = stage.path().join("Content");
    for (n, item) in packages.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let rel = Path::new(relative_package(item.as_str().unwrap_or_default())?);
        let mut path = content.clone();
        for part in rel.parent().unwrap() {
            path.push(part);
            check_entry(&path)?;
        }
        let dest = staged.join(rel);
        fs::create_dir_all(dest.parent().unwrap())?;
        for ext in ["uasset", "uexp", "ubulk", "uptnl"] {
            let file = content.join(rel).with_extension(ext);
            if ext != "uasset" && !file.try_exists()? {
                continue;
            }
            check_entry(&file)?;
            let mut input = fs::File::open(&file)?;
            let before = input.metadata()?;
            let mut output = fs::File::create_new(dest.with_extension(ext))?;
            if !before.is_file()
                || std::io::copy(&mut input, &mut output)? != before.len()
                || before.modified()? != input.metadata()?.modified()?
            {
                return Err(invalid("Unreal content changed during export."));
            }
        }
        progress.store(n + 1, Ordering::Relaxed);
    }
    let project = "Wardrobe.uproject";
    creator::write_json(
        &stage.path().join(project),
        &json!({"FileVersion":3,"EngineAssociation":"5.9",
        "Plugins":[{"Name":"MetaHumanCharacter","Enabled":true}]}),
    )?;
    fs::create_dir(stage.path().join("Config"))?;
    fs::write(
        stage.path().join("Config/DefaultEngine.ini"),
        include_bytes!("../../../../packaging/DefaultEngine.ini"),
    )?;
    creator::write_json(&stage.path().join("wardrobe.json"), report)?;
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Export cancelled."));
    }
    fs::rename(stage.path(), out)?;
    Ok(out.join(project))
}
#[derive(serde::Serialize)]
pub(super) struct Peer {
    pub hash: String,
    asset: String,
}
fn others(report: &Value, active: &str) -> Vec<Peer> {
    report["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let hash = entry["hash"].as_str()?;
            let asset = entry["asset"].as_str()?;
            let working = entry["working"].as_str()?;
            if hash == active
                || !asset.starts_with("/Game/")
                || !working.starts_with("/Game/AssDripLab/Profiles/")
            {
                return None;
            }
            Some(Peer {
                hash: hash.to_owned(),
                asset: asset.to_owned(),
            })
        })
        .collect()
}
pub(super) fn peers(w: &Wardrobe) -> Vec<Peer> {
    let Some(p) = &w.profile else {
        return Vec::new();
    };
    let Some((project, _)) = creator::linked(p) else {
        return Vec::new();
    };
    let Ok(report) = read_metadata(&project.with_file_name("response.json")) else {
        return Vec::new();
    };
    if creator::profile_response(&report, &p.hash).is_err() {
        return Vec::new();
    }
    others(&report, &p.hash)
}
fn additional(report: &Value, active: &str, selected: &[String]) -> Result<Vec<Value>> {
    let available = others(report, active);
    let mut keys = std::collections::BTreeSet::new();
    selected
        .iter()
        .map(|hash| {
            let peer = available
                .iter()
                .find(|peer| &peer.hash == hash)
                .filter(|_| keys.insert(hash))
                .ok_or_else(|| invalid("Select distinct characters from the same import."))?;
            let profile = creator::profile_response(report, hash)?;
            let name = peer
                .asset
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .trim_start_matches("MH_");
            Ok(json!({"name":slug(name,"Character"),"working":profile["working"]}))
        })
        .collect()
}

pub(super) fn build(
    w: &Wardrobe,
    out: &Path,
    active: Option<&str>,
    second: Option<&str>,
    wearers: &[String],
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Value> {
    if out.try_exists()? {
        return Err(invalid("Choose a new folder for the exported project."));
    }
    let p = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a MetaHuman first."))?;
    let (project,engine)=creator::linked(p).ok_or_else(||invalid("Create a character from presets or import a character through Unreal Engine to enable native export."))?;
    bundle::check_studio(&engine, &project)?;
    let root = project.parent().unwrap();
    let _lease = ad_project::storage::Directory::open(root)?;
    let response = read_metadata(&root.join("response.json"))?;
    let extras = additional(&response, &p.hash, wearers)?;
    let response = creator::profile_response(&response, &p.hash)?;
    if let Some(name) = second
        && !creator::presets(&engine)?.iter().any(|s| s == name)
    {
        return Err(invalid("Choose an installed second preset."));
    }
    let combined = if active == Some("combined") {
        Some(look::assemble(w, stop)?)
    } else {
        None
    };
    let choice = if combined.is_some() {
        Some(w.pieces.len())
    } else {
        active
            .map(|selected| {
                w.pieces
                    .iter()
                    .position(|item| item.id == selected)
                    .ok_or_else(|| invalid("Select an existing outfit."))
            })
            .transpose()?
    };
    let mut jobs = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    let mut slugs = Vec::new();
    for piece in &w.pieces {
        if !piece.scene.garment().is_some_and(|g| g.skin.bones > 0) || w.clip.is_none() {
            return Err(invalid(format!(
                "Finish weight transfer and choose a clip for {}.",
                piece.name
            )));
        }
        let base = slug(
            piece.name.strip_prefix("WI_").unwrap_or(&piece.name),
            "Item",
        );
        let mut name = base.clone();
        let mut i = 1;
        while !names.insert(name.to_ascii_lowercase()) {
            i += 1;
            name = format!("{base}_{i}");
        }
        slugs.push(name);
    }
    for (piece, name) in w.pieces.iter().zip(slugs) {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let manifest = export::stage_test(
            piece
                .scene
                .snapshot()
                .ok_or_else(|| invalid("Finish the current edit."))?,
            &piece.edit().draft,
            &project,
            &name,
            &[],
        )
        .map_err(|e| invalid(format!("{} · {}", piece.name, e.detail)))?;
        let job = read_metadata(&manifest)?;
        jobs.push(job["job_id"].clone());
    }
    if let Some((snapshot, draft)) = combined {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let mut name = "Outfit".to_owned();
        let mut i = 1;
        while names.contains(&name.to_ascii_lowercase()) {
            i += 1;
            name = format!("Outfit_{i}");
        }
        let manifest = export::stage_test(snapshot, &draft, &project, &name, &[])?;
        jobs.push(read_metadata(&manifest)?["job_id"].clone());
    }
    let id = new_item_id();
    let file = format!("publish_{id}");
    let request = json!({"id":id,"studio":root.file_name().unwrap().to_string_lossy(),"name":slug(w.name.strip_prefix("MH_").unwrap_or(&w.name),"Character"),
        "jobs":jobs,"active":choice,"second":second,"working":response["working"],"additional":extras});
    creator::write_json(&root.join(format!("{file}.json")), &request)?;
    let script = format!("{file}.py");
    fs::File::create_new(root.join(&script))?.write_all(include_bytes!("publish.py"))?;
    creator::execute(&engine, &project, &script, stop)?;
    let report = read_metadata(&root.join(format!("{file}.result.json"))).map_err(|_| {
        invalid(format!(
            "The editor did not return a build report. See {}",
            root.join("Saved/Logs").display()
        ))
    })?;
    if let Some(reason) = report["error"].as_str() {
        return Err(invalid(reason));
    }
    let items = report["wardrobe"]
        .as_array()
        .ok_or_else(|| invalid("Missing wardrobe results."))?;
    if items.len() != jobs.len()
        || report["active"] != json!(choice)
        || report["characters"]
            .as_array()
            .is_none_or(|v| v.len() != 1 + wearers.len() + usize::from(second.is_some()))
    {
        return Err(invalid("Unreal returned an incomplete collection."));
    }
    for (id, asset) in jobs.iter().zip(items) {
        let dir = root
            .join("Saved/AssDrip/jobs")
            .join(id.as_str().unwrap_or_default());
        let job = load_job(&dir.join("manifest.json"))?;
        let result = load_result(&dir.join("result.json"), &job)?;
        if result["status"] != "staged"
            || !result["assets"].as_array().is_some_and(|list| {
                list.iter().any(|a| {
                    a["kind"] == "WI"
                        && a["object_path"]
                            .as_str()
                            .and_then(|s| s.split_once('.'))
                            .is_some_and(|(path, _)| asset == path)
                })
            })
        {
            return Err(invalid(
                "Wardrobe Item and native build report do not match.",
            ));
        }
    }
    let target = copy_native(root, out, &report, stop, progress)?;
    Ok(
        json!({"project":target,"characters":report["characters"],"wardrobe":items,"status":"staged"}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn share_only_with_successfully_imported_distinct_characters() -> Result<()> {
        let report = json!({"profiles":[
            {"hash":"a","asset":"/Game/A","working":"/Game/AssDripLab/Profiles/A"},
            {"hash":"b","asset":"/Game/Hero/MH_B","working":"/Game/AssDripLab/Profiles/B"},
            {"asset":"/Game/Broken","error":"Not captured"},
            {"hash":"s","asset":"/Game/Reference","working":null}
        ]});
        assert_eq!(others(&report, "a").len(), 1);
        assert_eq!(additional(&report, "a", &["b".into()])?[0]["name"], "B");
        for bad in [
            vec!["a".into()],
            vec!["b".into(), "b".into()],
            vec!["s".into()],
            vec!["missing".into()],
        ] {
            assert!(additional(&report, "a", &bad).is_err());
        }
        Ok(())
    }
    #[test]
    fn only_native_dependency_packages_leave_the_workspace() -> Result<()> {
        let d = tempfile::tempdir()?;
        let src = d.path().join("studio");
        let out = d.path().join("out");
        fs::create_dir_all(src.join("Content/Kit"))?;
        for file in ["WI_A.uasset", "WI_A.ubulk", "WI_A.py", "other.uasset"] {
            fs::write(src.join("Content/Kit").join(file), b"fixture")?;
        }
        let stop = AtomicBool::new(false);
        let progress = AtomicUsize::new(0);
        for bad in [
            "/Game/../foo",
            "/Game/Kit/..",
            "/Game//file",
            "/Game/C:/path",
            "/Engine/WI_A",
            "/Game/Kit/Bad\\name",
        ] {
            assert!(relative_package(bad).is_err());
        }
        let report = json!({"packages":["/Game/Kit/WI_A"]});
        let file = copy_native(&src, &out, &report, &stop, &progress)?;
        assert!(!unreal::inspect(&file)?.plugin);
        assert!(out.join("Content/Kit/WI_A.ubulk").exists());
        assert_eq!(fs::read_dir(out.join("Content/Kit"))?.count(), 2);
        assert!(copy_native(&src, &out, &report, &stop, &progress).is_err());
        Ok(())
    }
}
