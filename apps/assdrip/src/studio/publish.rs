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
pub(super) fn write_script(path: &Path, script: &str) -> Result<()> {
    let mut file = fs::File::create_new(path)?;
    for part in [unreal::DEPENDENCIES, include_str!("native.py"), script] {
        writeln!(file, "{part}")?;
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path, stop: &AtomicBool) -> Result<bool> {
    use std::io::Read;
    check_entry(a)?;
    check_entry(b)?;
    let mut a = fs::File::open(a)?;
    let mut b = fs::File::open(b)?;
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let mut left = vec![0; 65536];
    let mut right = vec![0; 65536];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let count = a.read(&mut left)?;
        if count == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..count])?;
        if left[..count] != right[..count] {
            return Ok(false);
        }
    }
}

/// Incoming dependencies may already be present in a different project.
/// A package matches only if its entry file and every sidecar agree.
pub(super) fn copy_content(
    source: &Path,
    staged: &Path,
    packages: &[String],
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<()> {
    let content = source.join("Content");
    check_entry(&content)?;
    for (n, item) in packages.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let rel = Path::new(relative_package(item)?);
        let mut path = content.clone();
        for part in rel.parent().unwrap() {
            path.push(part);
            check_entry(&path)?;
        }
        let dest = staged.join(rel);
        fs::create_dir_all(dest.parent().unwrap())?;
        let existing = dest.with_extension("uasset").try_exists()?;
        for ext in ["uasset", "uexp", "ubulk", "uptnl"] {
            let file = content.join(rel).with_extension(ext);
            let dst = dest.with_extension(ext);
            if existing {
                if file.try_exists()? != dst.try_exists()?
                    || (file.try_exists()? && !same_file(&file, &dst, stop)?)
                {
                    return Err(invalid(format!(
                        "Different packages share the same path {item}. Rename one in its source project first."
                    )));
                }
                continue;
            }
            if ext != "uasset" && !file.try_exists()? {
                if dst.try_exists()? {
                    return Err(invalid(format!("Unexpected sidecar for {item}.")));
                }
                continue;
            }
            check_entry(&file)?;
            let mut input = fs::File::open(&file)?;
            let before = input.metadata()?;
            let mut output = fs::File::create_new(dst)?;
            if !before.is_file()
                || std::io::copy(&mut input, &mut output)? != before.len()
                || before.modified()? != input.metadata()?.modified()?
            {
                return Err(invalid("Unreal content changed during export."));
            }
        }
        progress.store(n + 1, Ordering::Relaxed);
    }
    Ok(())
}

fn package_list(report: &Value) -> Result<Vec<String>> {
    report["packages"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("Unreal did not return any packages."))?
        .iter()
        .map(|p| {
            p.as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid("Invalid package name."))
        })
        .collect()
}

pub(super) fn copy_native(
    source: &Path,
    out: &Path,
    report: &Value,
    engine: &str,
    editable: &[&Wardrobe],
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<PathBuf> {
    let packages = package_list(report)?;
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
    copy_content(
        source,
        &stage.path().join("Content"),
        &packages,
        stop,
        progress,
    )?;
    let project = "Wardrobe.uproject";
    let descriptor = json!({"FileVersion":3,"EngineAssociation":engine,
        "Plugins":[{"Name":"MetaHumanCharacter","Enabled":true}]});
    creator::write_json(&stage.path().join(project), &descriptor)?;
    fs::create_dir(stage.path().join("Config"))?;
    fs::write(
        stage.path().join("Config/DefaultEngine.ini"),
        include_bytes!("../../../../packaging/DefaultEngine.ini"),
    )?;
    let mut native = report.clone();
    let original = native.as_object_mut().unwrap().remove("editable_source");
    creator::write_json(&stage.path().join("wardrobe.json"), &native)?;
    for (index, w) in editable.iter().enumerate() {
        let mut dir = stage.path().join("Editable");
        if index > 0 {
            dir.push(format!("Size{:02}", index + 1));
        }
        w.write_snapshot(Some(&dir), stop)?;
    }
    if let Some(w) = editable.first() {
        let profile = w
            .profile
            .as_ref()
            .ok_or_else(|| invalid("Missing source body."))?;
        let original = original.ok_or_else(|| invalid("Missing source character."))?;
        let asset = reconnect::source_asset(profile)
            .ok_or_else(|| invalid("Missing working character."))?;
        let packages = package_list(&original)?;
        let clip = &original["clip"];
        if original["asset"] != asset
            || !packages.contains(&asset)
            || (!clip.is_null() && !packages.iter().any(|key| clip == key))
            || packages.iter().any(|key| {
                report["wardrobe"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|item| item == key))
            })
        {
            return Err(invalid("Unexpected source dependencies for this wardrobe."));
        }
        let dir = stage.path().join("Editable/Source");
        copy_content(source, &dir.join("Content"), &packages, stop, progress)?;
        creator::write_json(&dir.join("Character.uproject"), &descriptor)?;
        creator::write_json(
            &dir.join("character.json"),
            &json!({
                "format":"assdrip.character-source/1","profile":profile.hash,
                "asset":asset,"clip":clip,"target":native["characters"][0]
            }),
        )?;
    }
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

#[derive(Deserialize, Default)]
pub(super) struct Selection {
    #[serde(default)]
    pub visible_only: bool,
    #[serde(default)]
    pub editable: bool,
    #[serde(default)]
    pub opaque: bool,
    pub active: Option<String>,
    pub second: Option<String>,
    #[serde(default)]
    pub wearers: Vec<String>,
    #[serde(default)]
    pub sizes: Vec<PathBuf>,
}

fn sizes(
    w: &Wardrobe,
    files: &[PathBuf],
    combined: bool,
    visible_only: bool,
    stop: &AtomicBool,
) -> Result<Vec<Wardrobe>> {
    if files.len() > 7 || (!files.is_empty() && w.pieces.is_empty()) {
        return Err(invalid(
            "Use one to eight fitted sizes with matching garments.",
        ));
    }
    let mut additional = Vec::new();
    let mut profiles = std::collections::BTreeSet::new();
    if let Some(p) = &w.profile {
        profiles.insert(p.hash.clone());
    }
    for (i, file) in files.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        if file
            .extension()
            .is_none_or(|v| !v.eq_ignore_ascii_case("adwardrobe"))
        {
            return Err(invalid(
                "Choose a saved wardrobe file for each fitted size.",
            ));
        }
        let mut extra = Wardrobe::open(file)?;
        if visible_only {
            extra.retain_visible();
        }
        let index = i + 2;
        if extra
            .profile
            .as_ref()
            .is_none_or(|p| !profiles.insert(p.hash.clone()))
        {
            return Err(invalid(format!(
                "Size {index} needs a different character."
            )));
        }
        if w.pieces.len() != extra.pieces.len() {
            return Err(invalid(format!(
                "Size {index} has a different number of pieces."
            )));
        }
        for (src, dst) in w.pieces.iter().zip(&extra.pieces) {
            if src.name != dst.name || (combined && src.visible != dst.visible) {
                return Err(invalid(format!(
                    "Size {index} · Match the layer order, names and combined outfit selection at {}.",
                    src.name
                )));
            }
            let a = src
                .scene
                .snapshot()
                .ok_or_else(|| invalid("Complete the active edit."))?;
            let b = dst
                .scene
                .snapshot()
                .ok_or_else(|| invalid("Complete the size edit."))?;
            export::compatible(&a, &b)
                .and_then(|_| export::validate_source(&b, &src.edit().draft))
                .map_err(|e| invalid(format!("Size {index} · {} · {}", src.name, e.detail)))?;
        }
        additional.push(extra);
    }
    Ok(additional)
}

// The Creator Outfits slot wears one registered item. Each saved combination
// gets its own item after the independent pieces, even when it isn't worn.
fn combinations(
    w: &Wardrobe,
    active: Option<&str>,
) -> Result<(Vec<outfits::Outfit>, Option<usize>)> {
    let mut groups = w.outfits.clone();
    let choice = match active {
        None => None,
        Some("combined") => {
            let layers = w.visible_layers();
            if layers.len() < 2 {
                return Err(invalid(
                    "Show two or more pieces to build a combined outfit.",
                ));
            }
            let index = groups
                .iter()
                .position(|o| o.layers == layers)
                .unwrap_or_else(|| {
                    groups.push(outfits::Outfit {
                        name: "Outfit".into(),
                        layers,
                    });
                    groups.len() - 1
                });
            Some(w.pieces.len() + index)
        }
        Some(key) => {
            let index = if let Some(name) = key.strip_prefix("outfit:") {
                groups
                    .iter()
                    .position(|o| o.name == name)
                    .map(|i| w.pieces.len() + i)
            } else {
                w.pieces.iter().position(|p| p.id == key)
            };
            Some(index.ok_or_else(|| invalid("Select an existing outfit."))?)
        }
    };
    Ok((groups, choice))
}

fn unique_slug(
    label: &str,
    fallback: &str,
    names: &mut std::collections::BTreeSet<String>,
) -> String {
    let base = slug(label.strip_prefix("WI_").unwrap_or(label), fallback);
    let mut name = base.clone();
    let mut i = 1;
    while !names.insert(name.to_ascii_lowercase()) {
        i += 1;
        name = format!("{base}_{i}");
    }
    name
}

pub(super) fn build(
    w: &Wardrobe,
    out: &Path,
    selection: &Selection,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    task.begin("Checking fitted sizes");
    let active = selection.active.as_deref();
    let second = selection.second.as_deref();
    let wearers = &selection.wearers;
    if out.try_exists()? {
        return Err(invalid("Choose a new folder for the exported project."));
    }
    let p = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a MetaHuman first."))?;
    let (project,engine)=creator::linked(p).ok_or_else(||invalid("Create a character from presets or import a character through Unreal Engine to enable native export."))?;
    let root = project.parent().unwrap();
    let _lease = ad_project::storage::Directory::open(root)?;
    let fabric = w
        .pieces
        .iter()
        .any(|piece| !piece.edit().history.current.movement.is_empty());
    let adapter = bundle::prepare_studio(&engine, &project, fabric)?;
    let response = read_metadata(&root.join("response.json"))?;
    let extras = additional(&response, &p.hash, wearers)?;
    let response = creator::profile_response(&response, &p.hash)?;
    if let Some(name) = second
        && !creator::presets(&engine)?.iter().any(|s| s == name)
    {
        return Err(invalid("Choose an installed second preset."));
    }
    let (groups, choice) = combinations(w, active)?;
    let sizes = sizes(
        w,
        &selection.sizes,
        active == Some("combined"),
        selection.visible_only,
        stop,
    )?;
    let mut jobs = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    let mut slugs = Vec::new();
    let mut converted = Vec::new();
    for piece in &w.pieces {
        let draft = &piece.edit().draft;
        export::check_materials(draft, selection.opaque)
            .map_err(|e| invalid(format!("{} · {}", piece.name, e.detail)))?;
        if draft.warnings.iter().any(|w| w == ad_import::ALPHA_WARNING) {
            converted.push(piece.name.clone());
        }
        if !piece.scene.garment().is_some_and(|g| g.skin.bones > 0) || w.clip.is_none() {
            return Err(invalid(format!(
                "Finish weight transfer and choose a clip for {}.",
                piece.name
            )));
        }
        slugs.push(unique_slug(&piece.name, "Item", &mut names));
    }
    if adapter.is_some() {
        let script = format!("probe_{}.py", new_item_id());
        fs::File::create_new(root.join(&script))?
            .write_all(b"import assdrip_bridge\nassdrip_bridge.probe()\n")?;
        creator::execute(&engine, &project, &script, stop)?;
    }
    task.begin("Preparing Wardrobe Items");
    for (index, (piece, name)) in w.pieces.iter().zip(slugs).enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let additional = sizes
            .iter()
            .map(|size| {
                size.pieces[index]
                    .scene
                    .snapshot()
                    .ok_or_else(|| invalid("Missing fitted size."))
            })
            .collect::<Result<Vec<_>>>()?;
        let manifest = export::stage_wardrobe(
            piece
                .scene
                .snapshot()
                .ok_or_else(|| invalid("Finish the current edit."))?,
            &piece.edit().draft,
            &project,
            &name,
            additional,
            selection.opaque,
        )
        .map_err(|e| invalid(format!("{} · {}", piece.name, e.detail)))?;
        let job = read_metadata(&manifest)?;
        jobs.push(job["job_id"].clone());
        task.count.store(index + 1, Ordering::Relaxed);
    }
    task.begin("Preparing outfits");
    for group in groups {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let name = unique_slug(&group.name, "Outfit", &mut names);
        let (snapshot, draft) = look::assemble(w, &group.layers, stop)
            .map_err(|e| invalid(format!("{} · {}", group.name, e.detail)))?;
        let additional = sizes
            .iter()
            .map(|size| look::assemble(size, &group.layers, stop).map(|pair| pair.0))
            .collect::<Result<Vec<_>>>()?;
        let manifest = export::stage_wardrobe(
            snapshot,
            &draft,
            &project,
            &name,
            additional,
            selection.opaque,
        )?;
        jobs.push(read_metadata(&manifest)?["job_id"].clone());
    }
    let id = new_item_id();
    let file = format!("publish_{id}");
    let request = json!({"id":id,"studio":root.file_name().unwrap().to_string_lossy(),"name":slug(w.name.strip_prefix("MH_").unwrap_or(&w.name),"Character"),
        "jobs":jobs,"active":choice,"second":second,"working":response["working"],"additional":extras,
        "editable":selection.editable,"motion":w.clip.as_ref().map(|c|&c.id.0)});
    creator::write_json(&root.join(format!("{file}.json")), &request)?;
    let script = format!("{file}.py");
    write_script(&root.join(&script), include_str!("publish.py"))?;
    task.begin("Building native assets in Unreal Engine");
    creator::execute(&engine, &project, &script, stop)?;
    if let Some(adapter) = adapter {
        adapter.restore()?;
    }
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
        if job.sources.len() != sizes.len() + 1
            || result["status"] != "staged"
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
    let mut editable = Vec::new();
    if selection.editable {
        editable.push(w);
        editable.extend(&sizes);
    }
    task.begin("Copying project files");
    let target = copy_native(root, out, &report, "5.9", &editable, stop, &task.count)?;
    Ok(
        json!({"project":target,"characters":report["characters"],"wardrobe":items,"sizes":sizes.len()+1,"status":"staged","editable":selection.editable,"converted":converted}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wardrobe_export_reuses_the_worn_outfit_and_reserves_distinct_asset_names() -> Result<()> {
        let vest =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let mut w = Wardrobe::default();
        for _ in 0..3 {
            w.add(Scene::import(&vest, None)?)?;
            w.pieces.last_mut().unwrap().visible = true;
        }
        w.save_outfit("On stage")?;
        assert_eq!(combinations(&w, Some("combined"))?.0.len(), 1);
        w.pieces[0].visible = false;
        let (groups, choice) = combinations(&w, Some("combined"))?;
        assert_eq!(groups.len(), 2);
        assert_eq!(choice, Some(4));
        assert_eq!(groups[1].layers, [1, 2]);
        assert_eq!(combinations(&w, Some("outfit:On stage"))?.1, Some(3));
        assert_eq!(combinations(&w, Some(&w.pieces[1].id))?.1, Some(1));
        assert!(combinations(&w, Some("outfit:missing")).is_err());
        assert_eq!(combinations(&w, None)?.1, None);
        let mut names = std::collections::BTreeSet::new();
        assert_eq!(unique_slug("WI_OnStage", "Item", &mut names), "OnStage");
        assert_eq!(unique_slug("On stage", "Outfit", &mut names), "Onstage_2");
        Ok(())
    }
    #[test]
    fn export_options_keep_character_sharing_separate_from_fitted_sizes() -> Result<()> {
        let action:Action=serde_json::from_value(json!({"type":"publish","folder":"out","active":"combined","second":null,"wearers":["Alice"],"sizes":["Fit/wardrobe.adwardrobe"]})).map_err(invalid)?;
        let Action::Publish { selection, .. } = action else {
            panic!()
        };
        assert_eq!(selection.wearers, ["Alice"]);
        assert_eq!(selection.sizes, [PathBuf::from("Fit/wardrobe.adwardrobe")]);
        assert_eq!(selection.active.as_deref(), Some("combined"));
        assert!(!selection.opaque);
        let w = Wardrobe::default();
        let stop = AtomicBool::new(false);
        assert!(sizes(&w, &selection.sizes, true, false, &stop).is_err());
        assert!(sizes(&w, &[], false, false, &stop)?.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "Uses a local UE batch, its motion library and a fitted item"]
    fn prepare_fitted_sizes() -> Result<()> {
        let get = |key: &str| PathBuf::from(std::env::var_os(key).unwrap());
        let original = get("ASSDRIP_QA_CHARACTER");
        let w = Wardrobe::open(&original)?;
        let targets = peers(&w);
        assert_eq!(targets.len(), 3);
        let stop = AtomicBool::new(false);
        let dir = get("ASSDRIP_QA_OUTPUT");
        fs::create_dir(&dir)?;
        let mut files = vec![];
        for (i, t) in targets.iter().enumerate() {
            let (lib, card) = library::lookup(&t.hash)?;
            let mut size = Wardrobe::open(&original)?;
            size.switch(catalog::reopen(&lib, &card)?, card.name.clone(), &stop)?;
            files.push(size.save(Some(&dir.join(i.to_string())), &stop)?);
            println!("{} · {}", card.name, files.last().unwrap().display());
        }
        assert_eq!(sizes(&w, &files, false, false, &stop)?.len(), 3);
        assert!(sizes(&w, &[original], false, false, &stop).is_err());
        Ok(())
    }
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
        let file = copy_native(&src, &out, &report, "5.9", &[], &stop, &progress)?;
        assert!(!unreal::inspect(&file)?.plugin);
        assert!(!out.join("Editable").exists());
        assert!(out.join("Content/Kit/WI_A.ubulk").exists());
        assert_eq!(fs::read_dir(out.join("Content/Kit"))?.count(), 2);
        assert!(copy_native(&src, &out, &report, "5.9", &[], &stop, &progress).is_err());
        Ok(())
    }
}
