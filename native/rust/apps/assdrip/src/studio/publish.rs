//! Write a new project from the registry closure of the exported assets only.
use super::*;
use ad_domain::kernel::publish as publication;
use ad_interchange::{check_entry, read_metadata, staged_result};
use ad_project::storage::{Snapshot, new_item_id};
use std::fs;
use std::io::Write;

pub(super) fn slug(input: &str, fallback: &str) -> Result<String> {
    ad_domain::kernel::paths::assets::label(input, fallback)
        .ok_or_else(|| invalid("Invalid asset name."))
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
    packages: &[impl AsRef<str>],
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<()> {
    let content = source.join("Content");
    check_entry(&content)?;
    for (n, item) in packages.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let item = item.as_ref();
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

fn package_list(report: &Value) -> Result<Vec<&str>> {
    report["packages"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("Unreal did not return any packages."))?
        .iter()
        .map(|p| p.as_str().ok_or_else(|| invalid("Invalid package name.")))
        .collect()
}

/// Keep the accepted dependency list borrowed from the same report. A
/// null animation repeats the required asset. Wrong JSON types have no
/// key and cannot match the empty string or any real package.
fn source_packages<'a>(report: &Value, source: &'a Value, asset: &str) -> Result<Vec<&'a str>> {
    use ad_domain::kernel::paths::assets::{Selection::Editable, inventory};
    let names = package_list(source)?;
    let animation = match &source["clip"] {
        Value::Null => Some(asset),
        other => other.as_str(),
    };
    let items = report["wardrobe"].as_array().into_iter().flatten();
    let required = [Some(asset), source["asset"].as_str(), animation];
    let keys = required.into_iter().chain(items.map(Value::as_str));
    inventory(Editable, keys, names.iter().map(|&name| (name, "")))
        .map_err(|_| invalid("Unexpected source dependencies for this wardrobe."))?;
    Ok(names)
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
        include_bytes!("../../../../../../packaging/DefaultEngine.ini"),
    )?;
    // Keep only borrowed fields while serializing the portable report.
    let mut native: std::collections::BTreeMap<&str, _> = report
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    let original = native.remove("editable_source");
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
        let packages = source_packages(report, original, &asset)?;
        let dir = stage.path().join("Editable/Source");
        copy_content(source, &dir.join("Content"), &packages, stop, progress)?;
        creator::write_json(&dir.join("Character.uproject"), &descriptor)?;
        creator::write_json(
            &dir.join("character.json"),
            &json!({
                "format":"assdrip.character-source/1","profile":profile.hash,
                "asset":asset,"clip":original["clip"],"target":report["characters"][0]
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
// Only rows with a textual hash can identify a character. A missing path
// still contributes to ambiguity. Legacy studios recorded one response
// directly, eligible as the active profile but never as another wearer.
fn publication<'a, T>(
    report: &'a Value,
    active: &str,
    w: &Wardrobe,
    selection: Option<&Selection>,
    emit: impl Fn(&Value, String) -> T,
) -> Result<publication::Publication<&'a Value, T>> {
    let wearers = selection.map(|s| s.wearers.as_slice());
    let list = report["profiles"].as_array();
    let entries = list
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(report))
        .iter();
    // Two owner candidates prove ambiguity. Never truncate other wearers:
    // a later match could be the first eligible capture.
    let owner = |row: &&Value| row["hash"] == active;
    let rows: Vec<_> = match wearers {
        Some([]) => entries.filter(owner).take(2).collect(),
        Some([one]) => entries
            .filter(|row| owner(row) || row["hash"] == *one)
            .collect(),
        _ => entries.filter(|row| row["hash"].is_string()).collect(),
    };
    let fields = |row: &'a Value| {
        let field = |key: &str| row[key].as_str().unwrap_or_default();
        let hash = field("hash");
        if list.is_none() || hash == active {
            [hash, "", ""]
        } else {
            [hash, field("asset"), field("working")]
        }
    };
    publication::collection(
        publication::Request {
            active,
            wearers,
            character: &w.name,
            outfit: selection.and_then(|s| s.active.as_deref()),
            sizes: selection.map_or(0, |s| s.sizes.len()),
            second: selection.is_some_and(|s| s.second.is_some()),
        },
        &rows,
        fields,
        emit,
        w.pieces
            .iter()
            .map(|p| (p.id.as_str(), p.name.as_str(), p.visible)),
        w.outfits
            .iter()
            .map(|o| (o.name.as_str(), o.layers.as_slice())),
    )
    .map_err(invalid)
}

fn others(report: &Value, active: &str) -> Vec<Peer> {
    publication(report, active, &Wardrobe::default(), None, |row, _| Peer {
        hash: row["hash"].as_str().unwrap_or_default().into(),
        asset: row["asset"].as_str().unwrap_or_default().into(),
    })
    .map(|plan| plan.extras)
    .unwrap_or_default()
}
pub(super) fn peers(w: &Wardrobe) -> Vec<Peer> {
    let response = || {
        let p = w.profile.as_ref()?;
        let (project, _) = creator::linked(p)?;
        let report = read_metadata(&project.with_file_name("response.json")).ok()?;
        Some(others(&report, &p.hash))
    };
    response().unwrap_or_default()
}
fn wearer(row: &Value, name: String) -> Value {
    json!({"name": name, "working": row["working"]})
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

fn sizes<'a>(
    w: &'a Wardrobe,
    files: &[PathBuf],
    combined: bool,
    visible_only: bool,
    stop: &AtomicBool,
) -> Result<(Vec<Wardrobe>, Vec<export::GarmentSource<'a>>)> {
    let mut additional: Vec<Wardrobe> = Vec::new();
    let sources: Vec<_> = w
        .pieces
        .iter()
        .map(|p| export::GarmentSource::new(&p.edit().draft))
        .collect();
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
            extra.retain_visible()?;
        }
        let profiles = extra
            .profile
            .iter()
            .flat_map(|target| {
                std::iter::once(target)
                    .chain(&w.profile)
                    .chain(additional.iter().filter_map(|s| s.profile.as_ref()))
            })
            .map(|p| p.hash.as_str());
        check_layers(w, &extra, &sources, i + 2, combined, profiles)?;
        additional.push(extra);
    }
    Ok((additional, sources))
}

// Borrow both layouts for the synchronous comparison. A pending edit
// must reject its own row without hiding a failure on an earlier layer.
fn check_layers<'a>(
    w: &Wardrobe,
    extra: &Wardrobe,
    sources: &[export::GarmentSource<'_>],
    index: usize,
    combined: bool,
    profiles: impl Iterator<Item = &'a str>,
) -> Result<()> {
    let pairs = w.pieces.iter().zip(&extra.pieces);
    let rows = pairs.clone().map(|(a, b)| {
        let edit = b.scene.edit.as_ref();
        publication::Source {
            name: a.name == b.name,
            visible: a.visible == b.visible,
            active: !a.edit().history.preview(),
            ready: edit.is_some_and(|g| !g.history.preview()),
            ..edit
                .map(|g| {
                    export::source(
                        b.scene.profile.as_deref(),
                        g.linked_clip.as_deref(),
                        &g.history.current,
                    )
                })
                .unwrap_or_default()
        }
    });
    let decisions =
        publication::layers(profiles, combined, w.pieces.len(), extra.pieces.len(), rows).map_err(
            |status| match status {
                2 => invalid(format!("Size {index} needs a different character.")),
                3 => invalid(format!("Size {index} has a different number of pieces.")),
                _ => invalid("Could not check the fitted layers."),
            },
        )?;
    for (i, ((src, dst), decision)) in pairs.zip(decisions).enumerate() {
        match decision {
            (5, why) => {
                return Err(invalid(format!("Size {index} · {why} {}.", src.name)));
            }
            (6, why) => return Err(invalid(why)),
            _ => {}
        }
        let a = src
            .scene
            .snapshot_view()
            .ok_or_else(|| invalid("Complete the active edit."))?;
        let b = dst
            .scene
            .snapshot_view()
            .ok_or_else(|| invalid("Complete the size edit."))?;
        export::compatible(&a, &b)
            .and_then(|_| sources[i].check(&b, decision))
            .map_err(|e| invalid(format!("Size {index} · {} · {}", src.name, e.detail)))?;
    }
    Ok(())
}

// Pair evidence cannot be detached from the snapshots that check_layers
// compared. New combinations always go through full validation.
pub(crate) struct Submission {
    first: Snapshot,
    members: Vec<Snapshot>,
    paired: bool,
}

impl Submission {
    pub(crate) fn into_parts(self) -> (Snapshot, Vec<Snapshot>, bool) {
        (self.first, self.members, self.paired)
    }
}

pub(super) fn build(
    w: &Wardrobe,
    out: &Path,
    selection: &Selection,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    task.begin("Checking fitted sizes");
    let second = selection.second.as_deref();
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
    let plan = publication(&response, &p.hash, w, Some(selection), wearer)?;
    if let Some(name) = second
        && !creator::presets(&engine)?.iter().any(|s| s == name)
    {
        return Err(invalid("Choose an installed second preset."));
    }
    let items = plan.items.map_err(invalid)?;
    let extra = items.temporary.map(|layers| outfits::Outfit {
        name: "Outfit".into(),
        layers,
    });
    let (sizes, sources) = sizes(
        w,
        &selection.sizes,
        items.combined,
        selection.visible_only,
        stop,
    )?;
    let mut jobs = Vec::new();
    let (slugs, outfit_names) = items.labels.split_at(w.pieces.len());
    let converted = export::check_pieces(
        w.pieces.iter().map(|piece| {
            (
                Some(piece.name.as_str()),
                piece.edit().draft.warnings.as_slice(),
                piece.scene.garment().is_some_and(|g| g.skin.bones > 0),
            )
        }),
        selection.opaque,
        w.clip.is_some(),
    )
    .map_err(|e| invalid(e.detail))?;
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
        let members = sizes
            .iter()
            .map(|size| {
                size.pieces[index]
                    .scene
                    .snapshot()
                    .ok_or_else(|| invalid("Missing fitted size."))
            })
            .collect::<Result<Vec<_>>>()?;
        let first = piece
            .scene
            .snapshot()
            .ok_or_else(|| invalid("Finish the current edit."))?;
        let layer = Submission {
            first,
            members,
            paired: true,
        };
        let receipt = sources[index]
            .stage(layer, &project, name, selection.opaque)
            .map_err(|e| invalid(format!("{} · {}", piece.name, e.detail)))?;
        jobs.push(receipt);
        task.count.store(index + 1, Ordering::Relaxed);
    }
    task.begin("Preparing outfits");
    for (group, name) in w.outfits.iter().chain(&extra).zip(outfit_names) {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let (first, draft) = look::assemble(w, &group.layers, stop)
            .map_err(|e| invalid(format!("{} · {}", group.name, e.detail)))?;
        let members = sizes
            .iter()
            .map(|size| look::fitted_size(size, &group.layers, stop))
            .collect::<Result<Vec<_>>>()?;
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Export cancelled."));
        }
        let group = Submission {
            first,
            members,
            paired: false,
        };
        let receipt =
            export::GarmentSource::new(&draft).stage(group, &project, name, selection.opaque)?;
        jobs.push(receipt);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Export cancelled."));
    }
    let id = new_item_id();
    let file = format!("publish_{id}");
    let ids: Vec<_> = jobs.iter().map(|j| j.id.as_str()).collect();
    let request = json!({"id":id,"studio":root.file_name().unwrap().to_string_lossy(),"name":items.character,
        "jobs":ids,"active":items.choice,"second":second,"working":plan.owner["working"],"additional":plan.extras,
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
    let assets = report["wardrobe"]
        .as_array()
        .ok_or_else(|| invalid("Missing wardrobe results."))?;
    if assets.len() != jobs.len()
        || report["active"] != json!(items.choice)
        || report["characters"]
            .as_array()
            .is_none_or(|v| v.len() != items.characters)
    {
        return Err(invalid("Unreal returned an incomplete collection."));
    }
    for (job, asset) in jobs.iter().zip(assets) {
        if !staged_result(
            &job.manifest,
            &job.hash,
            sizes.len() + 1,
            asset.as_str().unwrap_or_default(),
        )? {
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
        json!({"project":target,"characters":report["characters"],"wardrobe":assets,"sizes":sizes.len()+1,"status":"staged","editable":selection.editable,"converted":converted}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fitted_layer_errors_follow_file_then_row_then_pair_order() -> Result<()> {
        let vest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut active = Wardrobe::default();
        let mut extra = Wardrobe::default();
        for _ in 0..2 {
            active.add(Scene::import(&vest, None)?)?;
            extra.add(Scene::import(&vest, None)?)?;
        }
        let failure = |a: &Wardrobe, b: &Wardrobe, combined, distinct| {
            let sources = a
                .pieces
                .iter()
                .map(|piece| export::GarmentSource::new(&piece.edit().draft))
                .collect::<Vec<_>>();
            check_layers(
                a,
                b,
                &sources,
                2,
                combined,
                ["target", if distinct { "current" } else { "target" }].into_iter(),
            )
            .unwrap_err()
            .detail
        };
        extra.pieces[1].name.clear();
        assert_eq!(
            failure(&active, &extra, true, true),
            "Size 2 · vest · Missing Full Body"
        );
        extra.pieces[0].scene.edit.as_mut().unwrap().history.begin();
        assert_eq!(
            failure(&active, &extra, true, true),
            "Complete the size edit."
        );
        active.pieces[0]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .begin();
        extra.pieces[0].visible = !active.pieces[0].visible;
        assert_eq!(
            failure(&active, &extra, false, true),
            "Complete the active edit."
        );
        assert!(failure(&active, &extra, true, true).starts_with("Size 2 · Match the layer order"));
        extra.pieces.pop();
        assert_eq!(
            failure(&active, &extra, true, true),
            "Size 2 has a different number of pieces."
        );
        assert_eq!(
            failure(&active, &extra, true, false),
            "Size 2 needs a different character."
        );
        Ok(())
    }
    fn collection(
        w: &Wardrobe,
        active: Option<&str>,
        sizes: usize,
    ) -> Result<(Option<usize>, Vec<String>, Option<outfits::Outfit>)> {
        let selection = Selection {
            active: active.map(str::to_owned),
            sizes: vec![PathBuf::new(); sizes],
            ..Default::default()
        };
        let items = publication(&json!({"hash":"A"}), "A", w, Some(&selection), wearer)?
            .items
            .map_err(invalid)?;
        Ok((
            items.choice,
            items.labels,
            items.temporary.map(|layers| outfits::Outfit {
                name: "Outfit".into(),
                layers,
            }),
        ))
    }
    fn additional<'a>(
        report: &'a Value,
        active: &str,
        selected: &[String],
    ) -> Result<(&'a Value, Vec<Value>)> {
        let selection = Selection {
            wearers: selected.to_vec(),
            ..Default::default()
        };
        let plan = publication(
            report,
            active,
            &Wardrobe::default(),
            Some(&selection),
            wearer,
        )?;
        Ok((plan.owner, plan.extras))
    }

    #[test]
    fn wardrobe_export_reuses_the_worn_outfit_and_reserves_distinct_asset_names() -> Result<()> {
        let vest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut w = Wardrobe::default();
        for _ in 0..3 {
            w.add(Scene::import(&vest, None)?)?;
            w.pieces.last_mut().unwrap().visible = true;
        }
        w.save_outfit("On stage")?;
        let (choice, names, extra) = collection(&w, Some("combined"), 0)?;
        assert_eq!(choice, Some(3));
        assert_eq!(names.len(), 4);
        assert!(extra.is_none());
        w.pieces[0].visible = false;
        w.pieces[0].name = "WI_OnStage".into();
        let (choice, names, extra) = collection(&w, Some("combined"), 7)?;
        assert_eq!(names.len(), 5);
        assert_eq!(choice, Some(4));
        assert_eq!(extra.unwrap().layers, [1, 2]);
        assert_eq!(collection(&w, Some("outfit:On stage"), 0)?.0, Some(3));
        assert_eq!(collection(&w, Some(&w.pieces[1].id), 0)?.0, Some(1));
        assert_eq!(
            collection(&w, Some("outfit:missing"), 8)
                .unwrap_err()
                .detail,
            "Select an existing outfit."
        );
        assert_eq!(collection(&w, None, 0)?.0, None);
        assert_eq!(
            collection(&w, None, 8).unwrap_err().detail,
            "Use one to eight fitted sizes with matching garments."
        );
        assert_eq!(names[0], "OnStage");
        assert_eq!(names[w.pieces.len()], "Onstage_2");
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
        assert_eq!(
            collection(&w, None, selection.sizes.len())
                .unwrap_err()
                .detail,
            "Use one to eight fitted sizes with matching garments."
        );
        assert_eq!(
            collection(&w, selection.active.as_deref(), selection.sizes.len())
                .unwrap_err()
                .detail,
            "Show two or more pieces to build a combined outfit."
        );
        assert!(collection(&w, None, 0)?.1.is_empty());
        assert!(sizes(&w, &[], false, false, &stop)?.0.is_empty());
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
        assert_eq!(sizes(&w, &files, false, false, &stop)?.0.len(), 3);
        assert!(sizes(&w, &[original], false, false, &stop).is_err());
        Ok(())
    }
    #[test]
    fn capture_errors_precede_the_preset_and_outfit_errors_follow_it() -> Result<()> {
        let w = Wardrobe {
            name: "MH_MH_A".into(),
            ..Default::default()
        };
        let report = json!({"profiles":[{"hash":"A"},
            {"hash":"B","asset":"/Game/MH_MH_4","working":"/Game/AssDripLab/Profiles/B"}]});
        let mut selection = Selection {
            wearers: vec!["missing".into()],
            second: Some("Other".into()),
            active: Some("combined".into()),
            sizes: vec![PathBuf::new(); 8],
            ..Default::default()
        };
        let plan = |s: &Selection| publication(&report, "A", &w, Some(s), wearer);
        assert_eq!(
            plan(&selection).err().unwrap().detail,
            "Select distinct characters from the same import."
        );
        selection.wearers[0] = "B".into();
        let accepted = plan(&selection)?;
        assert_eq!(accepted.owner["hash"], "A");
        assert_eq!(accepted.extras[0]["name"], "Character4");
        assert_eq!(
            accepted.items.err(),
            Some("Show two or more pieces to build a combined outfit.")
        );
        selection.active = None;
        assert_eq!(
            plan(&selection)?.items.err(),
            Some("Use one to eight fitted sizes with matching garments.")
        );
        selection.sizes.clear();
        let items = plan(&selection)?.items.map_err(invalid)?;
        assert_eq!(items.character, "MH_A");
        assert_eq!(items.characters, 3);
        assert!(items.choice.is_none() && items.labels.is_empty());
        Ok(())
    }

    #[test]
    fn exact_character_survives_legacy_reports_and_errors_follow_request_order() -> Result<()> {
        let a = json!({"hash":"A","working":"MH_A"});
        let b = json!({"hash":"B","working":"MH_B"});
        assert_eq!(additional(&a, "A", &[])?.0["working"], "MH_A");
        assert_eq!(
            additional(&json!({"profiles":[a,b]}), "B", &[])?.0["working"],
            "MH_B"
        );
        assert!(additional(&json!({"profiles":[a,a]}), "A", &[]).is_err());
        assert!(additional(&b, "A", &[]).is_err());

        let valid =
            json!({"hash":"C","asset":"/Game/MH_C","working":"/Game/AssDripLab/Profiles/C"});
        let report = json!({"profiles":[a,valid,{"hash":"A"}]});
        assert!(others(&report, "A").is_empty());
        assert_eq!(
            additional(&report, "A", &["C".into()]).unwrap_err().detail,
            "The captured profile changed."
        );
        for data in [&report, &valid] {
            assert_eq!(
                additional(data, "A", &["missing".into()])
                    .unwrap_err()
                    .detail,
                "Select distinct characters from the same import."
            );
        }
        assert_eq!(
            additional(&valid, "A", &["C".into()]).unwrap_err().detail,
            "Select distinct characters from the same import."
        );
        assert_eq!(additional(&valid, "C", &[])?.0, &valid);
        let empty = json!({"profiles":[{},{"hash":null},{"hash":0},{"hash":""}]});
        assert_eq!(additional(&empty, "", &[])?.0, &empty["profiles"][3]);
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
        assert_eq!(additional(&report, "a", &["b".into()])?.1[0]["name"], "B");
        for bad in [
            vec!["a".into()],
            vec!["b".into(), "b".into()],
            vec!["s".into()],
            vec!["missing".into()],
        ] {
            assert!(additional(&report, "a", &bad).is_err());
        }
        let mut ambiguous = report;
        let duplicate = ambiguous["profiles"][1].clone();
        ambiguous["profiles"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        let err = additional(&ambiguous, "a", &["b".into(), "missing".into()]).unwrap_err();
        assert_eq!(err.detail, "The captured profile changed.");
        Ok(())
    }
    #[test]
    fn exact_captures_keep_names_and_report_the_first_selection_error() -> Result<()> {
        let working = "/Game/AssDripLab/Profiles/";
        let report = json!({"profiles":[
            {"hash":"x","asset":"/Game/MH_A","working":working},
            {"hash":"x","working":false},
            {"hash":"X","asset":"/Game/MH_MH_4","working":format!("{working}4")},
            {"hash":"","asset":"/Game/MH_","working":working},
            {"hash":"gone","asset":"/Game/MH_A","working":false},
            {"hash":"gone","asset":"/Game/MH_A","working":null},
            {"asset":"/Game/MH_B","working":working},
            {"hash":"active"}
        ]});
        let run = |keys: &[&str]| {
            additional(
                &report,
                "active",
                &keys.iter().copied().map(String::from).collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            run(&["X", ""])?.1,
            [
                json!({"name":"Character4","working":format!("{working}4")}),
                json!({"name":"Character","working":working})
            ]
        );
        assert_eq!(
            run(&["x", "gone"]).unwrap_err().detail,
            "The captured profile changed."
        );
        for bad in [&["gone", "x"][..], &["X", "X", "x"]] {
            assert_eq!(
                run(bad).unwrap_err().detail,
                "Select distinct characters from the same import."
            );
        }
        Ok(())
    }

    #[test]
    fn editable_copy_binds_the_exact_source_and_excludes_all_wardrobe_items() -> Result<()> {
        let asset = "/Game/人物";
        let report = json!({"wardrobe":["/Game/Shirt",null,"/Game/Coat"]});
        let mut source = json!({"asset":asset,"packages":[asset,asset,"/Game/Motion"]});
        assert_eq!(
            source_packages(&report, &source, asset)?,
            [asset, asset, "/Game/Motion"]
        );
        for clip in [json!("/Game/Motion"), json!(asset), Value::Null] {
            source["clip"] = clip;
            source_packages(&report, &source, asset)?;
        }
        for clip in [json!(false), json!(""), json!("/game/Motion")] {
            source["clip"] = clip;
            assert!(source_packages(&report, &source, asset).is_err());
        }
        source["clip"] = Value::Null;
        source["asset"] = json!("/Game/Motion");
        assert!(source_packages(&report, &source, asset).is_err());
        source["asset"] = json!(asset);
        for bad in [
            json!([asset, "/Game/Coat"]),
            json!(["/Game/Motion"]),
            json!([]),
        ] {
            source["packages"] = bad;
            assert!(source_packages(&report, &source, asset).is_err());
        }
        source["packages"] = json!(["/Game/Shirt", true]);
        assert_eq!(
            source_packages(&report, &source, asset).unwrap_err().detail,
            "Invalid package name."
        );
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
        let report = json!({"packages":["/Game/Kit/WI_A"],"editable_source":{"private":true},"characters":["MH_A"]});
        let file = copy_native(&src, &out, &report, "5.9", &[], &stop, &progress)?;
        assert!(!unreal::inspect(&file)?.plugin);
        assert!(!out.join("Editable").exists());
        assert_eq!(
            read_metadata(&out.join("wardrobe.json"))?,
            json!({"packages":["/Game/Kit/WI_A"],"characters":["MH_A"]})
        );
        assert_eq!(report["editable_source"]["private"], true);
        assert!(out.join("Content/Kit/WI_A.ubulk").exists());
        assert_eq!(fs::read_dir(out.join("Content/Kit"))?.count(), 2);
        assert!(copy_native(&src, &out, &report, "5.9", &[], &stop, &progress).is_err());
        Ok(())
    }
}
