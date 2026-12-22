//! Reuse an existing native Wardrobe Item unchanged. The editor works only
//! on a temporary data copy and never loads either game's code or plugins.
use super::*;
use ad_interchange::{check_entry, read_metadata};
use ad_project::storage::new_item_id;
use std::collections::BTreeSet;
use std::fs;

#[derive(Deserialize)]
pub(super) struct Selection {
    pub characters: Vec<String>,
    pub items: Vec<String>,
    pub external: bool,
    pub active: Option<usize>,
}

fn require_assets(index: &unreal::Inventory, keys: &[String], kind: &str) -> Result<()> {
    let available: BTreeSet<_> = index
        .assets
        .iter()
        .filter(|a| a.kind == kind)
        .map(|a| &a.path)
        .collect();
    let mut seen = BTreeSet::new();
    if keys.is_empty()
        || keys
            .iter()
            .any(|key| !available.contains(key) || !seen.insert(key))
    {
        return Err(invalid(
            "Select distinct characters and Wardrobe Items from the current project lists.",
        ));
    }
    Ok(())
}

pub(super) fn version(installation: &Path) -> Result<String> {
    let dir = unreal::engine_dir(installation);
    let version = read_metadata(&dir.join("Build/Build.version"))?;
    if version["MajorVersion"] != 5
        || version["MinorVersion"].as_u64().is_none_or(|v| v < 6)
        || !dir
            .join("Plugins/MetaHuman/MetaHumanCharacter/MetaHumanCharacter.uplugin")
            .is_file()
    {
        return Err(invalid(
            "Choose an editor with the MetaHuman Character plugin and Wardrobe Items.",
        ));
    }
    Ok(format!("5.{}", version["MinorVersion"]))
}

fn outside(source: &Path, out: &Path) -> Result<()> {
    let base = source
        .parent()
        .ok_or_else(|| invalid("Invalid source project."))?;
    let parent = out
        .parent()
        .ok_or_else(|| invalid("Choose a new project folder."))?;
    check_entry(parent)?;
    if out.try_exists()? || parent.canonicalize()?.starts_with(base.canonicalize()?) {
        return Err(invalid("Choose a new folder outside both source projects."));
    }
    Ok(())
}

pub(super) fn build(
    ws: &Workspace,
    out: &Path,
    selection: &Selection,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    let project = ws
        .project
        .as_ref()
        .ok_or_else(|| invalid("Choose the project containing your MetaHumans."))?;
    let (engine, index) = ws
        .index
        .as_ref()
        .ok_or_else(|| invalid("Scan the character project first."))?;
    let association = version(engine)?;
    unreal::editor(engine, &unreal::inspect(project)?)?;
    outside(project, out)?;
    require_assets(index, &selection.characters, "MetaHumanCharacter")?;
    let source = if selection.external {
        let (file, other) = ws
            .other
            .as_ref()
            .ok_or_else(|| invalid("Choose a wardrobe project first."))?;
        outside(file, out)?;
        require_assets(other, &selection.items, "MetaHumanWardrobeItem")?;
        Some(file)
    } else {
        require_assets(index, &selection.items, "MetaHumanWardrobeItem")?;
        None
    };
    if selection.active.is_some_and(|i| i >= selection.items.len()) {
        return Err(invalid(
            "Choose an outfit from the selected Wardrobe Items.",
        ));
    }
    let id = new_item_id();
    let temp = tempfile::tempdir()?;
    let root = temp.path().join(format!("Share-{id}"));
    fs::create_dir(&root)?;
    let file = root.join("Share.uproject");
    creator::write_json(
        &file,
        &json!({"FileVersion":3,"EngineAssociation":association,
        "Plugins":[{"Name":"MetaHumanCharacter","Enabled":true},{"Name":"PythonScriptPlugin","Enabled":true}]}),
    )?;
    fs::create_dir(root.join("Config"))?;
    fs::write(
        root.join("Config/DefaultEngine.ini"),
        include_bytes!("../../../../packaging/DefaultEngine.ini"),
    )?;
    let copied = |n| task.count.store(n, Ordering::Relaxed);
    task.begin("Copying character assets to a temporary project");
    let content = root.join("Content");
    unreal::copy_packages(
        &project.parent().unwrap().join("Content"),
        &content,
        stop,
        &copied,
    )?;
    if let Some(other) = source {
        task.begin("Collecting the selected Wardrobe Items and dependencies");
        let (folder, packages) =
            unreal::collect_wardrobe(other, engine, stop, copied, &selection.items)?;
        task.begin("Checking for conflicting package paths");
        publish::copy_content(folder.path(), &content, &packages, stop, &task.count)?;
    }
    creator::write_json(
        &root.join("share.json"),
        &json!({
            "id":id,"characters":selection.characters,"items":selection.items,"active":selection.active
        }),
    )?;
    publish::write_script(&root.join("share.py"), include_str!("share.py"))?;
    task.begin("Adding the existing Wardrobe Items to character copies");
    creator::execute(engine, &file, "share.py", stop)?;
    let report=read_metadata(&root.join("collection.json")).map_err(|_|invalid("The editor could not assign existing outfits. Check MetaHuman Character and Python Editor Script Plugin support."))?;
    if let Some(reason) = report["error"].as_str() {
        return Err(invalid(reason));
    }
    let prefix = format!("/Game/AssDrip/Characters/C_{}/", &id[..16]);
    if report["wardrobe"] != json!(selection.items)
        || report["active"] != json!(selection.active)
        || report["characters"].as_array().is_none_or(|a| {
            a.len() != selection.characters.len()
                || a.iter()
                    .any(|c| !c.as_str().is_some_and(|v| v.starts_with(&prefix)))
        })
    {
        return Err(invalid(
            "Unreal did not return the selected characters and items.",
        ));
    }
    task.begin("Saving an independent Unreal project");
    let target = publish::copy_native(&root, out, &report, &association, &[], stop, &task.count)?;
    Ok(
        json!({"project":target,"characters":report["characters"],"wardrobe":report["wardrobe"],"engine":association,"status":"shared"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_selection_to_distinct_entries_of_the_requested_class() {
        let index = unreal::Inventory {
            engine: "5".into(),
            count: 2,
            assets: ["MetaHumanCharacter", "MetaHumanWardrobeItem"]
                .into_iter()
                .enumerate()
                .map(|(i, kind)| unreal::Asset {
                    thumbnail: None,
                    kind: kind.into(),
                    name: i.to_string(),
                    path: format!("/Game/{i}"),
                })
                .collect(),
        };
        let check = |ids: &[&str]| {
            require_assets(
                &index,
                &ids.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "MetaHumanWardrobeItem",
            )
        };
        assert!(check(&["/Game/1"]).is_ok());
        assert!(check(&[]).is_err());
        assert!(check(&["/Game/0"]).is_err());
        assert!(check(&["/Game/1", "/Game/1"]).is_err());
        assert!(check(&["/Game/Unknown"]).is_err());
    }
    #[test]
    fn prevent_outputs_inside_sources_or_existing_projects() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("Source");
        fs::create_dir(&source)?;
        let file = source.join("Example.uproject");
        assert!(outside(&file, &source).is_err());
        assert!(outside(&file, &source.join("Copy")).is_err());
        outside(&file, &temp.path().join("New"))
    }
    #[test]
    fn package_merge_refuses_mixed_sidecars_or_different_data() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("Content");
        let project = temp.path().join("Other");
        fs::create_dir(&source)?;
        let stop = AtomicBool::new(false);
        let count = AtomicUsize::new(0);
        let copy = || {
            publish::copy_content(
                temp.path(),
                &project,
                &["/Game/Cloth".into()],
                &stop,
                &count,
            )
        };
        fs::write(source.join("Cloth.uasset"), b"asset")?;
        fs::write(source.join("Cloth.ubulk"), b"data")?;
        copy()?;
        copy()?;
        fs::write(source.join("Cloth.ubulk"), b"edit")?;
        assert!(copy().is_err());
        assert_eq!(fs::read(project.join("Cloth.ubulk"))?, b"data");
        fs::write(source.join("Cloth.ubulk"), b"data")?;
        fs::write(source.join("Cloth.uexp"), b"extra")?;
        assert!(copy().is_err());
        assert!(!project.join("Cloth.uexp").exists());
        fs::write(project.join("Cloth.uexp"), b"extra")?;
        copy()?;
        fs::write(source.join("Cloth.uasset"), b"other")?;
        assert!(copy().is_err());
        assert_eq!(fs::read(project.join("Cloth.uasset"))?, b"asset");
        Ok(())
    }
}
