//! Inspect projects without launching them, loading their plugins or editing their contents.
//! Asset classes come from a compatible Unreal registry in a data-only copy.
use ad_interchange::{Error, Result, check_entry, read_metadata};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn error(message: impl ToString) -> Error {
    Error::new("AD_UNREAL", message)
}
#[derive(Serialize, Debug)]
pub struct Project {
    pub name: String,
    pub association: String,
    pub plugin: bool,
    pub enabled: Option<bool>,
    pub paired: bool,
    pub wardrobe: Option<bool>,
}
fn minor(association: &str) -> Option<u64> {
    let mut parts = association.split('.');
    if parts.next() != Some("5") {
        return None;
    }
    parts.next()?.parse().ok()
}
pub fn inspect(project: &Path) -> Result<Project> {
    check_entry(project)?;
    if !project
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("uproject"))
    {
        return Err(error("Choose an Unreal .uproject file."));
    }
    let value = read_metadata(project)?;
    if value["FileVersion"].as_u64().is_none() {
        return Err(error("Invalid Unreal project descriptor."));
    }
    let root = project
        .parent()
        .ok_or_else(|| error("Missing project folder."))?;
    let association = value["EngineAssociation"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let enabled = value["Plugins"]
        .as_array()
        .and_then(|list| list.iter().find(|p| p["Name"] == "AssDripEditor"))
        .and_then(|p| p["Enabled"].as_bool());
    Ok(Project {
        name: project
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        wardrobe: minor(&association).map(|v| v >= 6),
        association,
        enabled,
        plugin: root
            .join("Plugins/AssDripEditor/AssDripEditor.uplugin")
            .is_file(),
        paired: root.join("Saved/AssDrip/pairing.json").is_file()
            && root.join("Saved/AssDrip/probe.json").is_file(),
    })
}
pub fn capture_help(project: &Path) -> String {
    match inspect(project) {
        Ok(p) if p.enabled==Some(false)=>"AssDripEditor is disabled in this project. Use a separate authoring project to capture bodies.".into(),
        Ok(p) if p.plugin=>"Open the authoring project in Unreal Editor. After loading, use Tools > AssDrip > Body Presets to capture a body.".into(),
        _=>"This project has no AssDrip captures. Use Open Unreal project to browse its assets or New Unreal project to create an authoring copy with AssDripEditor.".into(),
    }
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Asset {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    pub kind: String,
    pub name: String,
    pub path: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Inventory {
    pub engine: String,
    pub count: usize,
    pub assets: Vec<Asset>,
}

impl Inventory {
    pub fn contains_selection(
        &self,
        keys: &[String],
        kind: &str,
        packages: Option<&[String]>,
    ) -> bool {
        let registry = self
            .assets
            .iter()
            .filter(|a| a.kind == kind)
            .map(|a| a.path.as_str());
        ad_domain::kernel::paths::assets::selection(keys, registry, packages)
    }
}

pub fn engine_dir(root: &Path) -> PathBuf {
    if root.join("Engine").is_dir() {
        root.join("Engine")
    } else {
        root.to_owned()
    }
}
pub fn editor(root: &Path, project: &Project) -> Result<PathBuf> {
    let engine = engine_dir(root);
    let version = read_metadata(&engine.join("Build/Build.version"))?;
    if version["MajorVersion"] != 5 || version["MinorVersion"].as_u64().is_none() {
        return Err(error("Select an Unreal Engine 5 installation."));
    }
    if let Some(n) = minor(&project.association)
        && version["MinorVersion"].as_u64().unwrap() < n
    {
        return Err(error(format!(
            "This project requires UE 5.{n} or newer to inspect a copy of the content."
        )));
    }
    let path = engine.join("Binaries/Win64/UnrealEditor-Cmd.exe");
    check_entry(&path).map_err(|_| {
        error("UnrealEditor-Cmd.exe was not found. Choose the engine installation.")
    })?;
    Ok(path)
}
fn active(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        Err(error("Inventory cancelled."))
    } else {
        Ok(())
    }
}
/// Never bring project code, Python startup scripts, links, plugins, or config across.
pub fn copy_packages(
    from: &Path,
    to: &Path,
    stop: &AtomicBool,
    progress: &impl Fn(usize),
) -> Result<usize> {
    check_entry(from)?;
    let source = from.canonicalize()?;
    if to.exists()
        || to
            .parent()
            .ok_or_else(|| error("No destination parent"))?
            .canonicalize()?
            .starts_with(&source)
    {
        return Err(error(
            "Choose a fresh workspace outside the source Content folder.",
        ));
    }
    fs::create_dir(to)?;
    let mut folders = vec![PathBuf::new()];
    let mut copied = 0;
    let mut block = vec![0; 1 << 20];
    while let Some(rel) = folders.pop() {
        active(stop)?;
        let folder = from.join(&rel);
        check_entry(&folder)?;
        for entry in fs::read_dir(folder)? {
            active(stop)?;
            let entry = entry?;
            let next = rel.join(entry.file_name());
            let path = entry.path();
            check_entry(&path)?;
            if entry.file_type()?.is_dir() {
                folders.push(next);
                continue;
            }
            if !entry.file_type()?.is_file()
                || !path.extension().is_some_and(|ext| {
                    ["uasset", "uexp", "ubulk", "uptnl"]
                        .iter()
                        .any(|e| ext.eq_ignore_ascii_case(e))
                })
            {
                continue;
            }
            let dst = to.join(next);
            fs::create_dir_all(dst.parent().unwrap())?;
            let mut input = fs::File::open(&path)?;
            let before = input.metadata()?;
            let mut output = fs::File::create_new(dst)?;
            loop {
                active(stop)?;
                let n = input.read(&mut block)?;
                if n == 0 {
                    break;
                }
                output.write_all(&block[..n])?;
            }
            if before.len() != output.metadata()?.len()
                || before.modified()? != fs::metadata(&path)?.modified()?
            {
                return Err(error(
                    "Content changed during import. Save your changes and scan again.",
                ));
            }
            copied += 1;
            progress(copied);
        }
    }
    Ok(copied)
}
pub fn scan(
    path: &Path,
    installation: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
) -> Result<Inventory> {
    Ok(run_index(path, installation, stop, progress, Request::Scan)?.0)
}

/// Only the desktop's verified editor adapter may be installed here. Never load project plugins.
pub fn scan_with_thumbnails(
    path: &Path,
    installation: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
    install: impl Fn(&Path) -> Result<()>,
) -> Result<Inventory> {
    Ok(run_index(
        path,
        installation,
        stop,
        progress,
        Request::Thumbnails(&install),
    )?
    .0)
}

#[derive(Deserialize, Serialize)]
pub struct Garment {
    pub path: String,
    pub source: Option<String>,
    pub index: Option<usize>,
    pub triangles: Option<usize>,
    #[serde(default)]
    pub neutral_slots: Vec<usize>,
    #[serde(default)]
    pub simplified_slots: Vec<usize>,
    pub error: Option<String>,
}
pub struct Extraction {
    pub items: Vec<Garment>,
    folder: tempfile::TempDir,
}
impl Extraction {
    pub fn file(&self, id: usize) -> PathBuf {
        self.folder.path().join(id.to_string()).join("garment.obj")
    }
}
pub fn extract(
    path: &Path,
    installation: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
    keys: &[String],
) -> Result<Extraction> {
    if keys.is_empty()
        || keys
            .iter()
            .any(|k| !k.starts_with("/Game/") || k.contains(".."))
    {
        return Err(error("Choose garments from the project inventory."));
    }
    let (_, folder) = run_index(path, installation, stop, progress, Request::Garments(keys))?;
    let result = folder.path().join("garments.json");
    let items: Vec<Garment> = serde_json::from_value(read_metadata(&result)?).map_err(error)?;
    if items.len() != keys.len()
        || items
            .iter()
            .zip(keys)
            .any(|(item, key)| item.path != *key || item.index.is_some_and(|id| id >= keys.len()))
    {
        return Err(error(
            "The garment selection changed. Scan the project again.",
        ));
    }
    Ok(Extraction { items, folder })
}
/// Return the registry closure of existing wardrobe items in a private copy.
/// Keep that exact copy alive until the caller has collected all sidecars.
pub fn collect_wardrobe(
    path: &Path,
    installation: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
    items: &[String],
) -> Result<(tempfile::TempDir, Vec<String>)> {
    let (inventory, folder) =
        run_index(path, installation, stop, progress, Request::Collect(items))?;
    let paths: Vec<String> =
        serde_json::from_value(read_metadata(&folder.path().join("packages.json"))?)
            .map_err(error)?;
    if !inventory.contains_selection(items, "MetaHumanWardrobeItem", Some(&paths)) {
        return Err(error(
            "A Wardrobe Item changed. Scan the source project again.",
        ));
    }
    Ok((folder, paths))
}

pub const DEPENDENCIES: &str = include_str!("dependencies.py");

enum Request<'a> {
    Collect(&'a [String]),
    Scan,
    Thumbnails(&'a dyn Fn(&Path) -> Result<()>),
    Garments(&'a [String]),
    Reference(&'a str, Option<&'a str>),
}

pub struct Reference {
    pub engine: String,
    pub mesh: String,
    pub skeleton: String,
    pub folder: tempfile::TempDir,
}

pub fn reference(
    path: &Path,
    installation: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
    body: &str,
    motion: Option<&str>,
) -> Result<Reference> {
    let (inventory, folder) = run_index(
        path,
        installation,
        stop,
        progress,
        Request::Reference(body, motion),
    )?;
    let report = read_metadata(&folder.path().join("reference.json"))?;
    if let Some(reason) = report["error"].as_str() {
        return Err(error(reason));
    }
    let mesh = report["mesh"].as_str().unwrap_or_default();
    if mesh.split('.').next() != Some(body) || report["motion"].as_str() != motion {
        return Err(error(
            "The selected reference changed. Scan the project again.",
        ));
    }
    Ok(Reference {
        engine: inventory.engine,
        mesh: mesh.into(),
        skeleton: report["skeleton"].as_str().unwrap_or_default().into(),
        folder,
    })
}
fn run_index(
    path: &Path,
    installation: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
    request: Request<'_>,
) -> Result<(Inventory, tempfile::TempDir)> {
    let meta = inspect(path)?;
    let editor = editor(installation, &meta)?;
    let temp = tempfile::Builder::new().prefix("AssDripIndex-").tempdir()?;
    let root = temp.path();
    let content = path.parent().unwrap().join("Content");
    let count = copy_packages(&content, &root.join("Content"), stop, &progress)?;
    active(stop)?;
    let project = root.join("AssDripIndex.uproject");
    let mut plugins = vec![json!({"Name":"PythonScriptPlugin","Enabled":true})];
    if engine_dir(installation)
        .join("Plugins/MetaHuman/MetaHumanCharacter/MetaHumanCharacter.uplugin")
        .is_file()
    {
        plugins.push(json!({"Name":"MetaHumanCharacter","Enabled":true}));
    }
    if let Request::Thumbnails(install) = request {
        install(&root.join("Plugins/AssDripEditor"))?;
        plugins.push(json!({"Name":"AssDripEditor","Enabled":true}));
    }
    if let Request::Collect(items) = request {
        crate::create(
            &root.join("collect.json"),
            &serde_json::to_vec(items).map_err(error)?,
        )?;
    }
    if let Request::Garments(keys) = request {
        if ["Runtime", "Experimental"].iter().any(|dir| {
            engine_dir(installation)
                .join("Plugins")
                .join(dir)
                .join("GeometryScripting/GeometryScripting.uplugin")
                .is_file()
        }) {
            plugins.push(json!({"Name":"GeometryScripting","Enabled":true}));
        }
        crate::create(
            &root.join("selection.json"),
            &serde_json::to_vec(keys).map_err(error)?,
        )?;
    }
    if let Request::Reference(body, motion) = request {
        crate::create(
            &root.join("reference.request"),
            json!({"body":body,"motion":motion}).to_string().as_bytes(),
        )?;
    }
    let descriptor = json!({"FileVersion":3,"Plugins":plugins});
    crate::create(&project, descriptor.to_string().as_bytes())?;
    let script = root.join("inventory.py");
    crate::create(
        &script,
        concat!(
            include_str!("dependencies.py"),
            "\n",
            include_str!("index_content.py"),
            "\n",
            include_str!("reference.py"),
            "\n",
            include_str!("extract_content.py")
        )
        .as_bytes(),
    )?;
    crate::create(&root.join("index.request"), b"1")?;
    let mut command = Command::new(editor);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .current_dir(root)
        .arg(project)
        .arg("-run=pythonscript")
        .arg(format!("-script={}", script.display()))
        .args([
            "-unattended",
            "-nop4",
            "-nosplash",
            "-nosound",
            "-NullRHI",
            "-NoAssetRegistryCache",
            "-NoPythonStartupScripts",
            "-NoCrashDialog",
        ])
        .env_remove("PYTHONPATH")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let now = Instant::now();
    loop {
        if let Some(code) = child.try_wait()? {
            if !code.success() || !root.join("index.json").is_file() {
                let log = root.join("Saved/Logs/AssDripIndex.log");
                let msg = fs::read_to_string(log).unwrap_or_default();
                let reason = msg
                    .lines()
                    .rev()
                    .find(|line| line.contains("LogPython: Error:") || line.contains("Fatal error"))
                    .unwrap_or("Check the engine and PythonScriptPlugin installation.");
                return Err(error(format!(
                    "Unreal could not read the asset registry ({code}). {reason}"
                )));
            }
            break;
        }
        if stop.load(Ordering::Relaxed) || now.elapsed() > Duration::from_secs(600) {
            child.kill()?;
            child.wait()?;
            active(stop)?;
            return Err(error("Unreal took too long to scan the temporary project."));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let file = fs::File::open(root.join("index.json"))?;
    let inv: Inventory =
        serde_json::from_reader(std::io::BufReader::new(file.take(128 << 20))).map_err(error)?;
    if (count > 0 && inv.count == 0)
        || inv
            .assets
            .iter()
            .any(|a| !a.path.starts_with("/Game/") || a.path.contains(".."))
    {
        return Err(error("Unreal did not return a readable content index."));
    }
    Ok((inv, temp))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allow_forward_read_of_copies_but_never_downgrade_assets() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path().join("Data.uproject");
        let editor_path = d.path().join("Binaries/Win64/UnrealEditor-Cmd.exe");
        fs::create_dir_all(editor_path.parent().unwrap())?;
        fs::create_dir_all(d.path().join("Build"))?;
        fs::write(&editor_path, b"test marker")?;
        fs::write(
            d.path().join("Build/Build.version"),
            r#"{"MajorVersion":5,"MinorVersion":9}"#,
        )?;
        for n in 0..=10 {
            fs::write(
                &p,
                json!({"FileVersion":3,"EngineAssociation":format!("5.{n}")}).to_string(),
            )?;
            assert_eq!(editor(d.path(), &inspect(&p)?).is_ok(), n <= 9);
        }
        Ok(())
    }
    #[test]
    fn no_plugin_never_points_to_a_missing_menu() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path().join("Game.uproject");
        for version in [0, 5, 6, 9, 10] {
            fs::write(
                &p,
                json!({"FileVersion":3,"EngineAssociation":format!("5.{version}")}).to_string(),
            )?;
            assert_eq!(inspect(&p)?.wardrobe, Some(version >= 6));
            assert!(!capture_help(&p).contains("Tools"));
            assert!(!d.path().join("Saved").exists());
        }
        let plugin = d.path().join("Plugins/AssDripEditor");
        fs::create_dir_all(&plugin)?;
        fs::write(plugin.join("AssDripEditor.uplugin"), "{}")?;
        assert!(capture_help(&p).contains("Tools > AssDrip > Body Presets"));
        fs::write(
            &p,
            r#"{"FileVersion":3,"Plugins":[{"Name":"AssDripEditor","Enabled":false}]}"#,
        )?;
        assert!(!capture_help(&p).contains("Tools"));
        Ok(())
    }
    #[test]
    fn index_copies_packages_only_and_never_changes_originals() -> Result<()> {
        let d = tempfile::tempdir()?;
        let src = d.path().join("Content");
        fs::create_dir_all(src.join("Characters"))?;
        for file in [
            "Characters/Shirt.uasset",
            "Characters/Shirt.uexp",
            "init_unreal.py",
            "helper.exe",
            "Level.umap",
        ] {
            fs::write(src.join(file), b"original")?;
        }
        let to = d.path().join("Copy");
        let stop = AtomicBool::new(false);
        assert!(copy_packages(&src, &src.join("Recursive"), &stop, &|_| {}).is_err());
        assert_eq!(copy_packages(&src, &to, &stop, &|_| {})?, 2);
        assert!(!to.join("init_unreal.py").exists() && !to.join("helper.exe").exists());
        fs::write(to.join("Characters/Shirt.uasset"), b"changed")?;
        assert_eq!(fs::read(src.join("Characters/Shirt.uasset"))?, b"original");
        assert!(copy_packages(&src, &to, &stop, &|_| {}).is_err());
        assert!(
            copy_packages(
                &src,
                &d.path().join("Cancelled"),
                &AtomicBool::new(true),
                &|_| {}
            )
            .is_err()
        );
        Ok(())
    }
}
