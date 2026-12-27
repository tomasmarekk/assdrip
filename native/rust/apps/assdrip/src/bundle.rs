//! Validate the co-shipped editor plugin and create a self-contained authoring project.
use super::*;
use ad_domain::kernel::{
    paths::{self, Policy},
    publish as build,
};
use ad_interchange::{check_entry, parse_json, read_metadata, sha256};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;

const PLUGIN: &str = include_str!("../../../../../packaging/plugin-files.txt");
const CONFIG: &str = include_str!("../../../../../packaging/DefaultEngine.ini");
const MODULES: &str = "Binaries/Win64/UnrealEditor.modules";
const DLL: &str = "UnrealEditor-AssDripEditor.dll";
const DESKTOP: [&str; 3] = ["assdrip.exe", "ad_core.dll", "GettingStarted.md"];

fn require(ok: bool, reason: impl ToString) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::new("AD_BUNDLE", reason))
    }
}
pub fn location() -> Result<PathBuf> {
    let mut path = std::env::current_exe()?;
    path.pop();
    Ok(path)
}

struct Package {
    files: BTreeMap<String, Vec<u8>>,
    manifest: Value,
}
impl Package {
    fn verify(base: &Path) -> Result<Self> {
        require(
            base.join("bundle.json").is_file(),
            "Open the complete AssDrip bundle, including the AssDripEditor folder.",
        )?;
        let m = read_metadata(&base.join("bundle.json"))?;
        let complete = m["files"]
            .as_object()
            .is_some_and(|map| map.len() == PLUGIN.lines().count() + DESKTOP.len());
        let checks = [
            m["format"] == "assdrip.bundle/1",
            m["desktop"] == env!("CARGO_PKG_VERSION"),
            m["build_id"].as_str().is_some_and(|s| !s.is_empty()),
            complete,
        ];
        build::manifest(
            m["engine"].as_str().unwrap_or_default(),
            m["changelist"].as_u64().unwrap_or_default(),
            checks,
        )
        .map_err(|detail| Error::new("AD_BUNDLE", detail))?;
        let mut files = BTreeMap::new();
        let wanted = DESKTOP
            .into_iter()
            .map(String::from)
            .chain(PLUGIN.lines().map(|name| format!("AssDripEditor/{name}")));
        for name in wanted {
            let hash = &m["files"][&name];
            let message = format!("Missing or damaged bundle file {name}");
            let mut path = base.to_path_buf();
            for component in name.split('/') {
                path.push(component);
                require(check_entry(&path).is_ok(), &message)?;
            }
            let limit = if name == "assdrip.exe" {
                256 << 20
            } else {
                32 << 20
            };
            let len = hash["bytes"].as_u64().unwrap_or_default();
            require(len > 0 && len <= limit && path.is_file(), &message)?;
            let subpath = name.strip_prefix("AssDripEditor/");
            let expected = hash["sha256"].as_str().unwrap_or_default();
            let bytes = ad_interchange::checked_component(&path, len, expected, subpath.is_some())
                .map_err(|e| match e.code {
                    "AD_LENGTH" | "AD_LIMIT" | "AD_FILE_HASH" => Error::new("AD_BUNDLE", message),
                    _ => e,
                })?;
            if let Some((subpath, data)) = subpath.zip(bytes) {
                files.insert(subpath.to_string(), data);
            }
        }
        let modules = parse_json(&files[MODULES])?;
        let desc = parse_json(&files["AssDripEditor.uplugin"])?;
        require(
            build::module(
                desc["VersionName"].as_str().unwrap_or_default(),
                [
                    modules["BuildId"] == m["build_id"],
                    modules["Modules"]["AssDripEditor"] == DLL,
                    desc["Modules"][0]["Type"] == "Editor",
                    desc["Modules"][0]["Name"] == "AssDripEditor",
                    desc["EngineVersion"] == m["engine"],
                ],
            ),
            "Mismatched UE plugin, engine version or module build ID",
        )?;
        Ok(Self { files, manifest: m })
    }
    fn check_installation(&self, installation: &Path) -> Result<()> {
        let engine = if installation.join("Engine").is_dir() {
            installation.join("Engine")
        } else {
            installation.to_path_buf()
        };
        require(
            engine.join("Binaries/Win64/UnrealEditor.exe").is_file(),
            "Select your UE 5.9 installation directory",
        )?;
        let version = read_metadata(&engine.join("Build/Build.version"))?;
        let modules = read_metadata(&engine.join(MODULES))?;
        let m = &self.manifest;
        let version_name = format!(
            "{}.{}.{}",
            version["MajorVersion"], version["MinorVersion"], version["PatchVersion"]
        );
        require(
            m["engine"] == version_name
                && m["changelist"] == version["Changelist"]
                && m["build_id"] == modules["BuildId"],
            format!(
                "The bundled plugin needs UE {} with changelist {}",
                m["engine"], m["changelist"]
            ),
        )?;
        Ok(())
    }
    fn create(&self, installation: &Path, folder: &Path) -> Result<PathBuf> {
        self.check_installation(installation)?;
        let parent = folder
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        check_entry(parent)?;
        require(
            !folder.try_exists()?,
            "Choose a new project folder. Existing projects are preserved.",
        )?;
        let name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        require(
            name.len() <= 32 && paths::valid(name, Policy::Slug),
            "Use up to 32 ASCII letters, numbers or underscores, starting with a letter",
        )?;
        let id = ad_project::storage::new_item_id();
        let temp = parent.join(format!("{name}-{}.partial", &id[..8]));
        fs::create_dir(&temp)?;
        let write = |rel: &str, bytes: &[u8]| -> Result<()> {
            let path = temp.join(rel);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut file = fs::File::create_new(&path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            Ok(())
        };
        for (subpath, data) in &self.files {
            write(&format!("Plugins/AssDripEditor/{subpath}"), data)?;
        }
        fs::create_dir(temp.join("Content"))?;
        write("Config/DefaultEngine.ini", CONFIG.as_bytes())?;
        let descriptor = studio_descriptor();
        let file = format!("{name}.uproject");
        write(&file, descriptor.to_string().as_bytes())?;
        fs::rename(&temp, folder)?;
        Ok(folder.join(file))
    }
}
fn studio_descriptor() -> Value {
    json!({"FileVersion":3,"EngineAssociation":"5.9","Category":"Games",
           "Plugins":[{"Name":"AssDripEditor","Enabled":true,"TargetAllowList":["Editor"],"SupportedTargetPlatforms":["Win64"]}]})
}
pub(super) fn prepare_studio(
    installation: &Path,
    project: &Path,
    fabric: bool,
) -> Result<Option<Adapter>> {
    let package = Package::verify(&location()?)?;
    package.check_installation(installation)?;
    let dir = project
        .parent()
        .ok_or_else(|| Error::new("AD_BUNDLE", "Missing studio root"))?;
    require(
        read_metadata(project)? == studio_descriptor(),
        "The private studio descriptor was modified.",
    )?;
    let plugins = dir.join("Plugins");
    check_entry(&plugins)?;
    for item in fs::read_dir(&plugins)? {
        require(
            item?.file_name() == "AssDripEditor",
            "Unexpected plugin in the private studio.",
        )?;
    }
    if check_plugin_files(&plugins, &package)? || !fabric {
        return Ok(None);
    }
    require(
        project.file_stem() == dir.file_name()
            && dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.starts_with("Studio_")),
        "Expected an AssDrip private studio.",
    )?;
    Adapter::install(dir, &package).map(Some)
}

// Keep prior studios usable by their original installation. While the caller holds
// the private studio lease, load a matched adapter for this export only. The original
// is never owned by a TempDir (even if restore fails or Windows holds the DLL).
pub(super) struct Adapter {
    root: PathBuf,
    backup: PathBuf,
    stage: tempfile::TempDir,
}

impl Adapter {
    fn install(root: &Path, package: &Package) -> Result<Self> {
        let saved = root.join("Saved");
        check_entry(&saved)?;
        let stage = tempfile::Builder::new()
            .prefix("Adapter_")
            .tempdir_in(&saved)?;
        let pending = stage.path().join("AssDripEditor");
        for (name, data) in &package.files {
            let path = pending.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::File::create_new(path)?.write_all(data)?;
        }
        let backup = saved.join(format!("Previous_{}", ad_project::storage::new_item_id()));
        fs::create_dir(&backup)?;
        let active = root.join("Plugins/AssDripEditor");
        let probe = saved.join("AssDrip/probe.json");
        check_entry(&probe)?;
        fs::rename(&active, backup.join("AssDripEditor"))?;
        let guard = Self {
            root: root.into(),
            backup,
            stage,
        };
        fs::rename(probe, guard.backup.join("probe.json"))?;
        fs::rename(pending, active)?;
        Ok(guard)
    }

    pub(super) fn restore(&self) -> Result<()> {
        let old = self.backup.join("AssDripEditor");
        if old.try_exists()? {
            let active = self.root.join("Plugins/AssDripEditor");
            if active.try_exists()? {
                fs::rename(active, self.stage.path().join("AssDripEditor"))?;
            }
            fs::rename(old, self.root.join("Plugins/AssDripEditor"))?;
        }
        let probe = self.backup.join("probe.json");
        if probe.try_exists()? {
            fs::rename(probe, self.root.join("Saved/AssDrip/probe.json"))?;
        }
        if self.backup.try_exists()? {
            fs::remove_dir(&self.backup)?;
        }
        Ok(())
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!(
                "Failed to restore adapter from {} ({e})",
                self.backup.display()
            );
        }
    }
}

fn check_plugin_files(plugins: &Path, package: &Package) -> Result<bool> {
    // Keep studios created by the original 5.9.0 distribution exportable.
    // Pin complete, ordered previous file sets, including DLL and Python code.
    // Mixing files between distributions is never a supported configuration.
    let mut same = true;
    let mut signatures = Vec::new();
    for (name, expected) in &package.files {
        let mut file = plugins.join("AssDripEditor");
        check_entry(&file)?;
        for part in name.split('/') {
            file.push(part);
            check_entry(&file)?;
        }
        require(
            file.is_file() && file.metadata()?.len() <= 32 << 20,
            "Unexpected plugin file.",
        )?;
        let bytes = ad_interchange::bounded_file(&file, 32 << 20)?;
        same &= bytes == *expected;
        signatures.push(format!("{name}={}", sha256(&bytes)));
    }
    require(
        same || build::previous(
            package.manifest["engine"].as_str().unwrap_or_default(),
            package.manifest["changelist"].as_u64().unwrap_or_default(),
            &sha256(signatures.join("\n").as_bytes()),
        ),
        "Studio plugin changed. Recreate this character.",
    )?;
    Ok(same)
}
pub(super) fn scan_project(
    path: &Path,
    installation: &Path,
    stop: &std::sync::atomic::AtomicBool,
    progress: impl Fn(usize),
) -> Result<ad_project::unreal::Inventory> {
    use ad_project::unreal;
    let package = location().and_then(|base| Package::verify(&base));
    if let Ok(package) = package
        && package.check_installation(installation).is_ok()
    {
        return unreal::scan_with_thumbnails(path, installation, stop, progress, |folder| {
            for (relative, bytes) in &package.files {
                if relative.starts_with("Content/") {
                    continue;
                }
                let dest = folder.join(relative);
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::File::create_new(dest)?.write_all(bytes)?;
            }
            Ok(())
        });
    }
    unreal::scan(path, installation, stop, progress)
}

pub fn compatible(installation: &Path) -> bool {
    location()
        .and_then(|path| Package::verify(&path))
        .and_then(|pkg| pkg.check_installation(installation))
        .is_ok()
}
pub fn summary() -> Result<String> {
    let package = Package::verify(&location()?)?;
    let ue = package.manifest["engine"].as_str().unwrap_or_default();
    Ok(format!(
        "AssDripEditor included   /   UE {ue}   /   CL {}",
        package.manifest["changelist"]
    ))
}
pub fn cli(args: Vec<std::ffi::OsString>) -> Result<()> {
    let package = Package::verify(&location()?)?;
    studio::check_interface()?;
    match args.as_slice() {
        [flag] if flag == "--check-bundle" => println!(
            "AssDrip {} with AssDripEditor for UE {} build {}. All files match.",
            env!("CARGO_PKG_VERSION"),
            package.manifest["engine"],
            package.manifest["build_id"]
        ),
        [flag, engine, folder] if flag == "--new-ue-project" => println!(
            "{}",
            package.create(engine.as_ref(), folder.as_ref())?.display()
        ),
        _ => {
            return Err(Error::new(
                "AD_BUNDLE",
                "Expected --check-bundle or --new-ue-project <UE installation> <new directory>",
            ));
        }
    }
    Ok(())
}
pub fn choose() -> Option<(PathBuf, PathBuf)> {
    let engine = crate::choose_file("engine")?;
    let folder = crate::choose_file("studio")?;
    Some((engine, folder))
}
pub(super) fn create_project(engine: &Path, folder: &Path) -> Result<PathBuf> {
    Package::verify(&location()?)?.create(engine, folder)
}
pub fn setup(engine: &Path, folder: &Path) -> Result<String> {
    let path = create_project(engine, folder)?;
    Ok(format!(
        "Unreal project created\n{}\nOpen the project in UE. Choose Tools > AssDrip > Body Presets when the asset scan completes.",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(path: &Path, data: &[u8]) -> Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, data)?;
        Ok(())
    }
    fn write_bundle(data: &Path) -> Result<()> {
        let mut files = json!({});
        let modules = json!({"BuildId":"123","Modules":{"AssDripEditor":DLL}}).to_string();
        let descriptor=json!({"EngineVersion":"5.9.0","VersionName":"1.3.6","Modules":[{"Name":"AssDripEditor","Type":"Editor"}]}).to_string();
        for name in PLUGIN
            .lines()
            .map(|name| format!("AssDripEditor/{name}"))
            .chain(DESKTOP.map(String::from))
        {
            let contents = if name.ends_with(MODULES) {
                modules.as_bytes()
            } else if name.ends_with(".uplugin") {
                descriptor.as_bytes()
            } else {
                b"fixture".as_slice()
            };
            files[&name] = json!({"bytes":contents.len(),"sha256":sha256(contents)});
            put(&data.join(&name), contents)?;
        }
        let manifest = json!({"format":"assdrip.bundle/1","desktop":env!("CARGO_PKG_VERSION"),"engine":"5.9.0","build_id":"123","changelist":123,"files":files});
        put(&data.join("bundle.json"), manifest.to_string().as_bytes())
    }

    #[test]
    fn missing_or_corrupt_desktop_core_is_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        write_bundle(data)?;
        let package = Package::verify(data)?;
        assert!(!package.files.contains_key("ad_core.dll"));
        let core = data.join("ad_core.dll");
        let original = fs::read(&core)?;
        put(&core, &original[1..])?;
        assert!(
            matches!(Package::verify(data), Err(e) if e.code == "AD_BUNDLE" && e.detail.contains("ad_core.dll"))
        );
        put(&core, &original)?;
        fs::rename(&core, data.join("moved.dll"))?;
        assert!(
            matches!(Package::verify(data), Err(e) if e.code == "AD_BUNDLE" && e.detail.contains("ad_core.dll"))
        );
        // Keep the byte count unchanged to exercise the content hash check.
        put(&core, b"changed")?;
        assert!(
            matches!(Package::verify(data), Err(e) if e.code == "AD_BUNDLE" && e.detail.contains("ad_core.dll"))
        );
        Ok(())
    }

    #[test]
    fn exact_editor_build_and_complete_bundle_required_before_writing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let data = root.join("bundle");
        let engine = root.join("engine-install/Engine");
        let project = root.join("Wardrobe");
        write_bundle(&data)?;
        let version = json!({"MajorVersion":5,"MinorVersion":9,"PatchVersion":0,"Changelist":123});
        put(
            &engine.join("Build/Build.version"),
            version.to_string().as_bytes(),
        )?;
        put(&engine.join("Binaries/Win64/UnrealEditor.exe"), b"fixture")?;
        put(&engine.join(MODULES), br#"{"BuildId":"456"}"#)?;
        let package = Package::verify(&data)?;
        assert!(package.create(&engine, &project).is_err());
        assert!(!project.exists());
        put(&engine.join(MODULES), &package.files[MODULES])?;
        for bad in ["3Bad", "Name-Dash", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefg"] {
            let folder = root.join(bad);
            assert!(package.create(&engine, &folder).is_err());
            assert!(!folder.exists());
        }
        let uproject = package.create(&engine, &project)?;
        assert_eq!(
            read_metadata(&uproject)?["Plugins"][0]["Name"],
            "AssDripEditor"
        );
        assert!(
            project
                .join("Plugins/AssDripEditor/Content/Python/init_unreal.py")
                .is_file()
        );
        assert!(
            fs::read_to_string(project.join("Config/DefaultEngine.ini"))?
                .contains("+D3D12TargetedShaderFormats=PCD3D_SM6")
        );
        assert!(package.create(&engine, &project).is_err());
        let plugins = project.join("Plugins");
        assert!(check_plugin_files(&plugins, &package)?);
        let probe = project.join("Saved/AssDrip/probe.json");
        put(&probe, b"old probe")?;
        let old_plugin = plugins.join("AssDripEditor/only-in-old-installation");
        put(&old_plugin, b"old adapter")?;
        {
            let _guard = Adapter::install(&project, &package)?;
            assert!(!old_plugin.exists());
            assert!(!probe.exists());
            assert!(check_plugin_files(&plugins, &package)?);
            put(&probe, b"new probe")?;
        }
        assert_eq!(fs::read(&old_plugin)?, b"old adapter");
        assert_eq!(fs::read(&probe)?, b"old probe");
        put(
            &plugins.join("AssDripEditor/Content/Python/init_unreal.py"),
            b"changed",
        )?;
        assert!(check_plugin_files(&plugins, &package).is_err());
        let dll = data.join("AssDripEditor/Binaries/Win64").join(DLL);
        fs::rename(&dll, root.join("missing.dll"))?;
        assert!(Package::verify(&data).is_err());
        put(&dll, b"changed")?;
        assert!(Package::verify(&data).is_err());
        Ok(())
    }
}
