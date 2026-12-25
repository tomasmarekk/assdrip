//! Launch only a fresh project created by this installation. The chosen game is a data source.
use super::*;
use ad_interchange::{check_entry, read_metadata};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PRESETS: &str = "Plugins/MetaHuman/MetaHumanCharacter/Content/Optional/Presets";

pub(super) fn find_engine(version: &str) -> Option<PathBuf> {
    if !version.starts_with("5.") || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let app = format!("UE_{version}");
    let mut roots = Vec::new();
    if let Some(data) = std::env::var_os("PROGRAMDATA")
        && let Ok(info) = read_metadata(
            &PathBuf::from(data).join("Epic/UnrealEngineLauncher/LauncherInstalled.dat"),
        )
        && let Some(entries) = info["InstallationList"].as_array()
    {
        for entry in entries {
            if entry["AppName"] == app
                && let Some(dir) = entry["InstallLocation"].as_str()
            {
                roots.push(PathBuf::from(dir));
            }
        }
    }
    for key in ["ProgramFiles", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(key) {
            roots.push(PathBuf::from(home).join("Epic Games").join(&app));
        }
    }
    roots
        .into_iter()
        .find(|r| r.join("Engine/Binaries/Win64/UnrealEditor.exe").is_file())
}
pub(super) fn presets(installation: &Path) -> Result<Vec<String>> {
    let base = unreal::engine_dir(installation).join(PRESETS);
    check_entry(&base).map_err(|_| {
        invalid("Install MetaHuman Creator Core Data in the Epic Games Launcher for your editor.")
    })?;
    let mut names = vec![];
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "uasset")
            && entry.file_type()?.is_file()
            && let Some(name) = path.file_stem().and_then(|s| s.to_str())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}
#[derive(Deserialize)]
pub(super) struct Character {
    pub preset: Option<String>,
    pub asset: Option<String>,
    pub clip: Option<String>,
    #[serde(default)]
    pub measurements: BTreeMap<String, f64>,
    pub name: String,
}
impl Character {
    pub(super) fn validate(
        &self,
        installation: &Path,
        index: Option<&unreal::Inventory>,
    ) -> Result<()> {
        let authorized = |path: &str, kind: &str| {
            index.is_some_and(|i| i.assets.iter().any(|a| a.kind == kind && a.path == path))
        };
        match (&self.preset, &self.asset) {
            (Some(preset), None)
                if presets(installation)?.contains(preset) && self.clip.is_none() => {}
            (None, Some(asset))
                if (authorized(asset, "MetaHumanCharacter")
                    || (authorized(asset, "SkeletalMesh") && self.measurements.is_empty()))
                    && self
                        .clip
                        .as_ref()
                        .is_none_or(|clip| authorized(clip, "AnimSequence")) => {}
            _ => {
                return Err(invalid(
                    "Select an installed preset or refresh the Unreal project.",
                ));
            }
        }
        for (key, value) in &self.measurements {
            let range = match key.as_str() {
                "Height" => 100.0..=250.0,
                "Masculine/Feminine" | "Fat" | "Muscularity" => -5.0..=5.0,
                "Waist"
                | "Chest"
                | "Hip"
                | "Across Shoulder"
                | "Bicep"
                | "Bust Span"
                | "Calf"
                | "Elbow"
                | "Forearm"
                | "Front Interscye Length"
                | "Hand Circumference"
                | "High Hip"
                | "Inseam"
                | "Knee"
                | "Lower Arm Length"
                | "Neck"
                | "Neck Base"
                | "Neck Length"
                | "Neck to Waist"
                | "Rise"
                | "Shoulder Height"
                | "Shoulder to Apex"
                | "Thigh"
                | "Underbust"
                | "Upper Arm Length"
                | "Wrist" => 1.0..=250.0,
                _ => return Err(invalid("Unknown body measurement.")),
            };
            if !range.contains(value) {
                return Err(invalid(format!("Check the target for {key}.")));
            }
        }
        validate_name(&self.name)?;
        Ok(())
    }
}
pub(super) fn write_json(path: &Path, value: &Value) -> Result<()> {
    let mut f = fs::File::create_new(path)?;
    f.write_all(&serde_json::to_vec(value).map_err(invalid)?)?;
    f.sync_all()?;
    Ok(())
}
pub(super) fn preview_file(installation: &Path, preset: &str) -> Result<PathBuf> {
    let root = unreal::engine_dir(installation);
    let source = root.join(PRESETS).join(format!("{preset}.uasset"));
    let identity = format!(
        "{}:{}",
        ad_interchange::sha256(&fs::read(root.join("Build/Build.version"))?),
        ad_interchange::sha256(&fs::read(source)?)
    );
    Ok(studio_root()?
        .with_file_name("BodyPreviews")
        .join("v2")
        .join(format!(
            "{}.bin",
            ad_interchange::sha256(identity.as_bytes())
        )))
}
pub(super) fn launch(
    installation: &Path,
    project: &Path,
    script: &str,
) -> Result<std::process::Child> {
    let root = project
        .parent()
        .ok_or_else(|| invalid("Invalid authoring project."))?;
    let editor = unreal::engine_dir(installation).join("Binaries/Win64/UnrealEditor.exe");
    check_entry(&editor)?;
    let mut command = Command::new(editor);
    command.arg(project);
    // Offscreen Creator has no streaming camera. Without this the full-size
    // render target is just an upscaled low mip. Limit this to character capture.
    if script.starts_with("capture_") {
        command.arg("-NoTextureStreaming");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let child = command
        .current_dir(root)
        .args([
            "-unattended",
            "-RenderOffscreen",
            "-NoP4",
            "-NoSound",
            "-nosplash",
            "-NoCrashDialog",
            "-NoPythonStartupScripts",
        ])
        .arg(format!(
            "-ExecutePythonScript={}",
            root.join(script).display()
        ))
        .env_remove("PYTHONPATH")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(child)
}
pub(super) fn execute(
    installation: &Path,
    project: &Path,
    script: &str,
    stop: &AtomicBool,
) -> Result<()> {
    execute_with_progress(installation, project, script, stop, || {})
}

fn execute_with_progress(
    installation: &Path,
    project: &Path,
    script: &str,
    stop: &AtomicBool,
    mut progress: impl FnMut(),
) -> Result<()> {
    let root = project
        .parent()
        .ok_or_else(|| invalid("Invalid authoring project."))?;
    let mut child = launch(installation, project, script)?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(invalid(format!(
                    "Unreal exited with {status}. See {}",
                    root.join("Saved/Logs").display()
                )));
            }
            return Ok(());
        }
        let cancel = stop.load(Ordering::Relaxed);
        if cancel || start.elapsed() > Duration::from_secs(1800) {
            child.kill()?;
            child.wait()?;
            return Err(invalid(if cancel {
                "Unreal processing cancelled."
            } else {
                "Unreal took too long to respond."
            }));
        }
        progress();
        std::thread::sleep(Duration::from_millis(150));
    }
}
pub(super) fn studio_root() -> Result<PathBuf> {
    Ok(catalog::library()?.with_file_name("Studios"))
}
pub(super) fn create_workspace(
    installation: &Path,
    source: Option<&Path>,
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<PathBuf> {
    let id = ad_project::storage::new_item_id();
    let name = format!("Studio_{}", &id[..12]);
    let studios = studio_root()?;
    fs::create_dir_all(&studios)?;
    check_entry(&studios)?;
    let root = studios.join(name);
    if let Some(path) = source {
        unreal::editor(installation, &unreal::inspect(path)?)?;
        if studios
            .canonicalize()?
            .starts_with(path.parent().unwrap().canonicalize()?)
        {
            return Err(invalid(
                "Import into a separate project outside the source.",
            ));
        }
    }
    let project = bundle::create_project(installation, &root)?;
    if let Some(path) = source {
        let dest = root.join("Imported");
        unreal::copy_packages(&path.parent().unwrap().join("Content"), &dest, stop, &|n| {
            progress.store(n, Ordering::Relaxed)
        })?;
        // The freshly created Content directory is guaranteed empty.
        fs::remove_dir(root.join("Content"))?;
        fs::rename(dest, root.join("Content"))?;
        progress.store(0, Ordering::Relaxed);
    }
    Ok(project)
}

pub(super) fn selected_characters(
    index: &unreal::Inventory,
    paths: &[String],
    clip: Option<String>,
) -> Result<Vec<Character>> {
    let mut keys = std::collections::BTreeSet::new();
    if paths.is_empty() || paths.iter().any(|key| !keys.insert(key)) {
        return Err(invalid("Select one or more distinct characters."));
    }
    paths
        .iter()
        .map(|path| {
            let entry = index
                .assets
                .iter()
                .find(|a| {
                    matches!(a.kind.as_str(), "MetaHumanCharacter" | "SkeletalMesh")
                        && a.path == *path
                })
                .ok_or_else(|| invalid("Refresh the character list."))?;
            Ok(Character {
                asset: Some(path.clone()),
                preset: None,
                clip: clip.clone(),
                name: entry.name.clone(),
                measurements: Default::default(),
            })
        })
        .collect()
}

// Older studios stored one result directly. A shared workspace must always
// resolve the exact profile before selecting a working MetaHuman for export.
pub(super) fn profile_response<'a>(response: &'a Value, hash: &str) -> Result<&'a Value> {
    let entries = response["profiles"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(response));
    let mut found = entries.iter().filter(|v| v["hash"] == hash);
    match (found.next(), found.next()) {
        (Some(entry), None) => Ok(entry),
        _ => Err(invalid("The captured profile changed.")),
    }
}

pub(super) fn capture(
    requests: &[Character],
    installation: &Path,
    source: Option<(&Path, &unreal::Inventory)>,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<(Wardrobe, String)> {
    let progress = &task.count;
    let mut characters = Vec::new();
    for request in requests {
        request.validate(installation, source.map(|(_, i)| i))?;
        let label: String = request
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(32)
            .collect();
        let label = if label.is_empty() { "Custom" } else { &label };
        characters.push(json!({"asset":request.asset,"preset":request.preset,"measurements":request.measurements,"label":label,"clip":request.clip}));
    }
    if characters.is_empty() {
        return Err(invalid("Choose characters to import."));
    }
    if let (Some((project, index)), [request]) = (source, requests)
        && index
            .assets
            .iter()
            .any(|a| a.kind == "SkeletalMesh" && request.asset.as_ref() == Some(&a.path))
        && !bundle::compatible(installation)
    {
        return reference::import(installation, project, request, stop, progress);
    }
    task.begin("Preparing a private Unreal project");
    let project = create_workspace(installation, source.map(|(path, _)| path), stop, progress)?;
    let root = project.parent().unwrap();
    write_json(
        &root.join("request.json"),
        &json!({"workspace":root.file_name().unwrap().to_string_lossy(),"characters":characters}),
    )?;
    // Creator keeps transient face data alive even after releasing a character
    // and collecting garbage. Reuse the private project and skeleton, but let
    // each process exit before reserving GPU and host memory for the next body.
    let mut entries = Vec::with_capacity(requests.len());
    for (i, request) in requests.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Import cancelled."));
        }
        task.begin(format!(
            "Preparing character {} of {} · {}",
            i + 1,
            requests.len(),
            request.name
        ));
        let script = format!("capture_{i}.py");
        fs::File::create_new(root.join(&script))?.write_all(include_bytes!("capture.py"))?;
        execute(installation, &project, &script, stop)?;
        let entry = read_metadata(&root.join(format!("capture_{i}.json"))).map_err(|_| {
            invalid(format!(
                "Unreal could not prepare {}. See {}",
                request.name,
                root.join("Saved/Logs").display()
            ))
        })?;
        if entry["asset"] != json!(request.asset) {
            return Err(invalid("The character selection changed."));
        }
        entries.push(entry);
    }
    write_json(&root.join("response.json"), &json!({"profiles":entries}))?;
    task.begin("Checking bodies and motion");
    let list = captures::discover(&project, stop)?;
    let library = catalog::library()?;
    let mut active = None;
    let mut notes = Vec::new();
    let mut count = 0;
    for (i, (response, request)) in entries.iter().zip(requests).enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid(
                "Import cancelled. Registered profiles remain in My characters.",
            ));
        }
        task.begin(format!(
            "Adding character {} of {} to your library",
            i + 1,
            requests.len()
        ));
        if let Some(reason) = response["error"].as_str() {
            notes.push(format!("{} · {reason}", request.name));
            continue;
        }
        let (i, found) = list
            .profiles
            .iter()
            .enumerate()
            .find(|(_, p)| response["hash"] == p.profile_hash)
            .ok_or_else(|| {
                invalid(format!(
                    "Unreal capture did not validate. {}",
                    list.issues.join(" ")
                ))
            })?;
        list.copy(i, &library, true, stop)?;
        let card = catalog::list(&library)?
            .into_iter()
            .find(|c| c.hash == found.profile_hash)
            .ok_or_else(|| invalid("Body registration failed."))?;
        if response["working"].is_string() {
            let thumbnail = source
                .and_then(|(_, index)| {
                    index
                        .assets
                        .iter()
                        .find(|a| Some(&a.path) == request.asset.as_ref())
                })
                .and_then(|a| a.thumbnail.as_deref());
            write_json(
                &library.join(&card.hash).join("studio.json"),
                &json!({"studio":root.file_name().unwrap().to_string_lossy(),"installation":installation,"body":card.body_hash,"label":request.name,"thumbnail":thumbnail}),
            )?;
        }
        if active.is_none() {
            let profile = catalog::reopen(&library, &card)?;
            let clip = motion::list(&library, &profile)?
                .first()
                .map(|c| load_clip(&c.path, &profile).map(Arc::new))
                .transpose()?;
            let mut w = Wardrobe::from_profile(profile, validate_name(&request.name)?);
            w.attach_clip(clip);
            w.dirty = true;
            notes.push(format!("{} · {:.1} cm", w.name, card.height_cm));
            active = Some(w);
        }
        count += 1;
        if let Some(warnings) = response["warnings"].as_array() {
            for warning in warnings.iter().filter_map(Value::as_str) {
                notes.push(format!("{} · {warning}", request.name));
            }
        }
    }
    let w = active.ok_or_else(|| invalid(notes.join("\n")))?;
    if requests.len() > 1 {
        notes.insert(0,format!("Imported {count} of {} characters. Use Change body to try this wardrobe on the others.",requests.len()));
    }
    Ok((w, notes.join("\n")))
}

pub(super) fn linked(profile: &Profile) -> Option<(PathBuf, PathBuf)> {
    if profile.meta["origin"] != "ue" {
        return None;
    }
    let library = library::for_profile(profile).ok()?;
    let meta = read_metadata(&library.join(&profile.hash).join("studio.json")).ok()?;
    let name = meta["studio"].as_str()?;
    if !name
        .strip_prefix("Studio_")
        .is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        || meta["body"] != profile.meta["mesh"]["sha256"]
    {
        return None;
    }
    let root = library.with_file_name("Studios").join(name);
    check_entry(&root).ok()?;
    let project = root.join(format!("{name}.uproject"));
    check_entry(&project).ok()?;
    Some((project, PathBuf::from(meta["installation"].as_str()?)))
}
pub(super) fn skin_dir(profile: &Profile) -> Option<PathBuf> {
    let base = linked(profile)?.0.parent()?.join("Saved/Preview");
    let nested = base.join(&profile.hash);
    let root = if nested.is_dir() { nested } else { base };
    check_entry(&root).ok()?;
    if !preview::available(&root) {
        return None;
    }
    Some(root)
}

/// Keep the previous wardrobe unchanged until the requested batch has been read.
pub(super) fn garments(
    w: &mut Wardrobe,
    project: &Path,
    index: &(PathBuf, unreal::Inventory),
    paths: &[String],
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<String> {
    use std::collections::BTreeSet;
    let known: BTreeSet<_> = index
        .1
        .assets
        .iter()
        .filter(|a| {
            matches!(
                a.kind.as_str(),
                "StaticMesh"
                    | "SkeletalMesh"
                    | "ChaosClothAsset"
                    | "ChaosOutfitAsset"
                    | "MetaHumanWardrobeItem"
            )
        })
        .map(|a| &a.path)
        .collect();
    if paths.is_empty() || paths.iter().any(|key| !known.contains(key)) {
        return Err(invalid(
            "Select garments from the current project inventory.",
        ));
    }
    let raw = unreal::extract(
        project,
        &index.0,
        stop,
        |n| progress.store(n, Ordering::Relaxed),
        paths,
    )?;
    let mut ids = BTreeSet::new();
    let mut imported = Vec::new();
    let mut notes = Vec::new();
    let mut simplified = 0;
    for entry in &raw.items {
        let name = entry.path.rsplit('/').next().unwrap_or("Garment");
        if let Some(reason) = &entry.error {
            notes.push(format!("{name} · {reason}"));
            continue;
        }
        let id = entry
            .index
            .ok_or_else(|| invalid("Missing garment mesh."))?;
        if !ids.insert(id) {
            continue;
        }
        let mut scene = match reference::garment(&raw.file(id), w.profile.clone(), stop) {
            Ok(s) => s,
            Err(e) => {
                let issue = match e.code {
                    "AD_TANGENT" => {
                        format!("Invalid normal or tangent at mesh corner {}.", e.detail)
                    }
                    "AD_UV" => format!("Invalid texture coordinates at mesh corner {}.", e.detail),
                    "AD_INDEX" => format!("Invalid vertex or material index at face {}.", e.detail),
                    _ => e.to_string(),
                };
                notes.push(format!("{name} · {issue}"));
                continue;
            }
        };
        if entry
            .triangles
            .is_some_and(|count| scene.garment().unwrap().faces.len() != count)
        {
            return Err(invalid("The imported topology differs from Unreal LOD0."));
        }
        if !entry.neutral_slots.is_empty() {
            notes.push(format!(
                "{name} · {} material slots use neutral preview colors.",
                entry.neutral_slots.len()
            ));
        }
        simplified += entry.simplified_slots.len();
        scene.edit.as_mut().unwrap().linked_clip = w.clip.clone();
        let mut piece = wardrobe::Piece::new(scene)?;
        piece.name = name.to_owned();
        piece.visible = imported.is_empty();
        imported.push(piece);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Import cancelled."));
    }
    if imported.is_empty() {
        return Err(invalid(notes.join("\n")));
    }
    let count = imported.len();
    let weighted = imported
        .iter()
        .filter(|p| p.scene.garment().is_some_and(|m| m.skin.bones > 0))
        .count();
    w.pieces.extend(imported);
    w.dirty = true;
    let mut message = format!("Added {count} garment(s) from Unreal LOD0.");
    if weighted > 0 {
        message.push_str(&format!(" Kept original weights on {weighted}."));
    }
    if count > weighted {
        message.push_str(&format!(
            " Fit and transfer weights to animate the remaining {}.",
            count - weighted
        ));
    }
    if simplified > 0 {
        message.push_str(&format!(
            " {simplified} material slots use base colors without vertex shading."
        ));
    }
    if !notes.is_empty() {
        message.push('\n');
        message.push_str(&notes.join("\n"));
    }
    Ok(message)
}

/// Reuse only the generated authoring copy that owns this exact capture.
/// The bridge revalidates the native mesh, bone table and bind transforms.
pub(super) fn motions(
    profile: &Profile,
    stock: bool,
    paths: &[String],
    browse: bool,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    let (project, engine) =
        linked(profile).ok_or_else(|| invalid("Reconnect this body to an Unreal studio first."))?;
    let root = project.parent().unwrap();
    let _lease = ad_project::storage::Directory::open(root)?;
    let capture = profile.meta["profile_id"]
        .as_str()
        .ok_or_else(|| invalid("No capture."))?;
    let valid = |id: &str| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit());
    let prefix = if stock {
        "/MetaHumanCharacter/Optional/Animation/"
    } else {
        "/Game/"
    };
    if !valid(capture)
        || (browse && !paths.is_empty())
        || paths
            .iter()
            .any(|p| !p.starts_with(prefix) || p.contains(".."))
    {
        return Err(invalid("Invalid motion selection."));
    }
    let library = library::for_profile(profile)?;
    let existing: Vec<_> = motion::list(&library, profile)?
        .into_iter()
        .map(|e| e.name)
        .collect();
    let stem = format!("motions_{}", ad_project::storage::new_item_id());
    let script = format!("{stem}.py");
    let report = root.join(format!("{stem}.json"));
    if report.try_exists()? {
        return Err(invalid("Motion request conflict."));
    }
    write_json(
        &root.join(format!("{stem}.request")),
        &json!({"stock":stock,"paths":paths,"browse":browse,"capture":capture,"existing":existing,"hash":profile.hash}),
    )?;
    fs::File::create_new(root.join(&script))?.write_all(include_bytes!("motions.py"))?;
    let progress = root.join(format!("{stem}.progress"));
    execute_with_progress(&engine, &project, &script, stop, || {
        if !paths.is_empty()
            && let Ok(status) = read_metadata(&progress)
            && let Some(index) = status["index"].as_u64()
            && let Some(label) = status["label"].as_str()
            && index < paths.len() as u64
        {
            task.begin(label);
            task.count.store(index as usize + 1, Ordering::Relaxed);
        }
    })?;
    let result = read_metadata(&report).map_err(|_| {
        invalid(format!(
            "Motion import failed. See {}",
            root.join("Saved/Logs").display()
        ))
    })?;
    let ids = result["imported"]
        .as_array()
        .ok_or_else(|| invalid("Missing motion list."))?;
    for id in ids {
        ad_geometry::check(stop).map_err(author::failure)?;
        let id = id
            .as_str()
            .filter(|s| valid(s))
            .ok_or_else(|| invalid("Invalid motion directory."))?;
        let path = root
            .join("Saved/AssDrip/Captures")
            .join(capture)
            .join("clips")
            .join(id)
            .join("motion.json");
        motion::register(&library, profile, &path)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Needs an isolated studio, local body and UE 5.9 template animations"]
    fn import_stock_motion() -> Result<()> {
        let env = |name| std::env::var(name).map_err(invalid);
        let home = PathBuf::from(env("ASSDRIP_QA_ISOLATED_HOME")?).canonicalize()?;
        let library = catalog::library()?;
        assert_eq!(library.canonicalize()?, home.join("Bodies"));
        let hash = env("ASSDRIP_QA_HASH")?;
        let card = catalog::list(&library)?
            .into_iter()
            .find(|c| c.hash == hash)
            .ok_or_else(|| invalid("Choose the isolated body copy."))?;
        let profile = catalog::reopen(&library, &card)?;
        let (project, _) = linked(&profile).ok_or_else(|| invalid("Missing studio."))?;
        assert!(project.canonicalize()?.starts_with(home.join("Studios")));
        let result = motions(
            &profile,
            true,
            &[],
            false,
            &AtomicBool::new(false),
            &TaskProgress::default(),
        )?;
        println!("{result}");
        assert_eq!(result["failed"], json!([]));
        let clips = motion::list(&library, &profile)?;
        for expected in ["Walk", "Body_ROM", "Face_ROM_Body", "Expression_AngerA"] {
            let entry = clips
                .iter()
                .find(|c| c.name == expected)
                .ok_or_else(|| invalid(format!("Missing {expected}")))?;
            assert!(
                crate::studio::load_clip(&entry.path, &profile)?
                    .samples
                    .frames()
                    > 0
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "Needs a fresh capture and compatible /Game AnimSequence in an isolated studio"]
    fn import_project_motion() -> Result<()> {
        let get = |key| std::env::var(key).map_err(invalid);
        let home = PathBuf::from(get("ASSDRIP_HOME")?);
        let profile_path = PathBuf::from(get("ASSDRIP_QA_PROFILE")?);
        let engine = PathBuf::from(get("ASSDRIP_QA_ENGINE")?);
        let sequence = get("ASSDRIP_QA_SEQUENCE")?;
        let root = profile_path.ancestors().nth(5).unwrap();
        assert_eq!(root.parent(), Some(home.join("Studios").as_path()));
        let library = catalog::library()?;
        let card = catalog::register(&library, &profile_path, catalog::Origin::Custom)?;
        let link = library.join(&card.hash).join("studio.json");
        if !link.try_exists()? {
            write_json(
                &link,
                &json!({
                    "studio":root.file_name().unwrap().to_string_lossy(),
                    "installation":engine,"body":card.body_hash,"label":card.name
                }),
            )?;
        }
        let profile = catalog::reopen(&library, &card)?;
        let stop = AtomicBool::new(false);
        let list = motions(&profile, false, &[], true, &stop, &TaskProgress::default())?;
        assert!(
            list["available"]
                .as_array()
                .unwrap()
                .contains(&json!(sequence))
        );
        assert!(list["imported"].as_array().unwrap().is_empty());
        let result = motions(
            &profile,
            false,
            &[sequence],
            false,
            &stop,
            &TaskProgress::default(),
        )?;
        assert_eq!(result["failed"], json!([]));
        assert_eq!(result["imported"].as_array().unwrap().len(), 1);
        let reopened = catalog::reopen(&library, &card)?;
        let entries = motion::list(&library, &reopened)?;
        let entry = entries
            .iter()
            .find(|e| e.name.starts_with("Game_"))
            .unwrap();
        let clip = ad_interchange::load_clip(&entry.path, &reopened)?;
        assert!(clip.samples.frames() > 0);
        println!(
            "{} reloaded with {} frames",
            entry.name,
            clip.samples.frames()
        );
        Ok(())
    }

    #[test]
    #[ignore = "Uses a local UE inventory containing standalone Wardrobe Items and an imported character"]
    fn editor_imports_all_wardrobe_items() -> Result<()> {
        let get = |key: &str| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .ok_or_else(|| invalid(key))
        };
        let project = get("ASSDRIP_QA_PROJECT")?;
        let engine = get("ASSDRIP_QA_ENGINE")?;
        let mut wardrobe = Wardrobe::open(&get("ASSDRIP_QA_CHARACTER")?)?;
        let original = wardrobe.pieces.len();
        let stop = AtomicBool::new(false);
        let index = unreal::scan(&project, &engine, &stop, |_| {})?;
        let items = index
            .assets
            .iter()
            .filter(|a| a.kind == "MetaHumanWardrobeItem")
            .map(|a| a.path.clone())
            .collect::<Vec<_>>();
        assert!(!items.is_empty());
        let result = garments(
            &mut wardrobe,
            &project,
            &(engine, index),
            &items,
            &stop,
            &AtomicUsize::new(0),
        )?;
        println!("{result}");
        let added = &wardrobe.pieces[original..];
        assert_eq!(added.len(), items.len());
        for (piece, path) in added.iter().zip(&items) {
            assert_eq!(Some(piece.name.as_str()), path.rsplit('/').next());
            let mesh = piece.scene.garment().unwrap();
            ad_interchange::validate_mesh(mesh)?;
            assert!(!mesh.faces.is_empty());
            let draft = &piece.edit().draft;
            println!(
                "{} base maps, first tint {:?}",
                draft.materials.iter().filter(|m| m.base.is_some()).count(),
                draft.materials[0].color
            );
            println!(
                "{} vertices, {} faces, {} slots, {} influences",
                mesh.positions.len(),
                mesh.faces.len(),
                mesh.slots,
                mesh.skin.influences.len()
            );
        }
        Ok(())
    }
    #[test]
    fn only_character_and_animation_from_active_index_are_eligible() -> Result<()> {
        let assets = [
            ("MetaHumanCharacter", "/Game/A"),
            ("AnimSequence", "/Game/Walk"),
            ("SkeletalMesh", "/Game/Mesh"),
        ]
        .map(|(kind, path)| unreal::Asset {
            thumbnail: None,
            kind: kind.into(),
            path: path.into(),
            name: path.into(),
        });
        let index = unreal::Inventory {
            assets: assets.into(),
            engine: "5.9".into(),
            count: 3,
        };
        let mut req = Character {
            preset: None,
            asset: Some("/Game/A".into()),
            name: "Sample".into(),
            clip: Some("/Game/Walk".into()),
            measurements: BTreeMap::new(),
        };
        let engine = Path::new(".");
        req.validate(engine, Some(&index))?;
        assert!(req.validate(engine, None).is_err());
        req.clip = Some("/Game/Mesh".into());
        assert!(req.validate(engine, Some(&index)).is_err());
        req.clip = None;
        req.measurements.insert("Height".into(), f64::NAN);
        assert!(req.validate(engine, Some(&index)).is_err());
        req.measurements.clear();
        req.asset = Some("/Game/Mesh".into());
        req.validate(engine, Some(&index))?;
        req.measurements.insert("Height".into(), 170.);
        assert!(req.validate(engine, Some(&index)).is_err());
        req.measurements.clear();
        req.asset = Some("/Game/Other".into());
        assert!(req.validate(engine, Some(&index)).is_err());
        Ok(())
    }

    #[test]
    fn selections_keep_order_and_export_uses_exact_character() -> Result<()> {
        let index = unreal::Inventory {
            engine: "5.9".into(),
            count: 2,
            assets: ["A", "B"]
                .map(|n| unreal::Asset {
                    thumbnail: None,
                    kind: "MetaHumanCharacter".into(),
                    path: format!("/Game/{n}"),
                    name: n.into(),
                })
                .into(),
        };
        let paths = ["/Game/B".to_owned(), "/Game/A".to_owned()];
        assert_eq!(selected_characters(&index, &paths, None)?[0].name, "B");
        assert!(selected_characters(&index, &[paths[0].clone(), paths[0].clone()], None).is_err());
        assert!(selected_characters(&index, &["/Game/C".into()], None).is_err());
        let a = json!({"hash":"A","working":"MH_A"});
        let b = json!({"hash":"B","working":"MH_B"});
        assert_eq!(profile_response(&a, "A")?["working"], "MH_A");
        assert_eq!(
            profile_response(&json!({"profiles":[a,b]}), "B")?["working"],
            "MH_B"
        );
        assert!(profile_response(&json!({"profiles":[a,a]}), "A").is_err());
        assert!(profile_response(&b, "A").is_err());
        Ok(())
    }

    #[test]
    #[ignore = "Needs local UE 5.9 and isolated Arc and Studio fixtures"]
    fn arc_selection_includes_one_mesh_and_roundtrips_with_walk() -> Result<()> {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .ok_or_else(|| invalid(name.to_string()))
        };
        let path = var("ASSDRIP_QA_ARC_PROJECT")?;
        let engine = var("ASSDRIP_QA_ENGINE")?;
        let wardrobe = var("ASSDRIP_QA_CHARACTER")?;
        let out = var("ASSDRIP_QA_OUTPUT")?;
        assert!(!out.exists());
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let progress = TaskProgress::default();
        let mut dispatch = |a| ws.apply(a, &stop, &progress);
        let before = dispatch(Action::Open { path: wardrobe })?;
        assert_eq!(before["profile"]["skin"], true);
        assert_eq!(before["clip"]["frames"], 121);
        let info = dispatch(Action::Inspect { path })?;
        assert_eq!(info["result"]["project"]["plugin"], false);
        let index = dispatch(Action::Index {
            installation: engine,
        })?;
        let paths = index["result"]["assets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| {
                matches!(
                    a["kind"].as_str(),
                    Some(
                        "ChaosClothAsset"
                            | "ChaosOutfitAsset"
                            | "MetaHumanWardrobeItem"
                            | "StaticMesh"
                    )
                )
            })
            .map(|a| a["path"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 4);
        let result = dispatch(Action::Garments { paths })?;
        assert_eq!(result["pieces"].as_array().unwrap().len(), 1);
        let piece = &result["pieces"][0];
        assert_eq!(piece["faces"], 9856);
        assert_eq!(piece["materials"].as_array().unwrap().len(), 2);
        let id = piece["id"].as_str().unwrap().to_owned();
        dispatch(Action::Rename {
            id: id.clone(),
            name: "Arc".into(),
        })?;
        let transfer = dispatch(Action::Solve {
            id,
            mode: "transfer".into(),
            distance: 85.,
            passes: 4,
        })?;
        assert_eq!(transfer["pieces"][0]["weighted"], true);
        let result = dispatch(Action::Save { folder: Some(out) })?;
        let reloaded = dispatch(Action::Open {
            path: PathBuf::from(result["saved"].as_str().unwrap()),
        })?;
        assert_eq!(reloaded["pieces"][0]["weighted"], true);
        assert_eq!(reloaded["clip"], before["clip"]);
        assert_eq!(reloaded["profile"], before["profile"]);
        println!("{}", reloaded["pieces"]);
        Ok(())
    }
}
