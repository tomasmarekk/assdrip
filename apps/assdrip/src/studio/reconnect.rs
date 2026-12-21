//! A received wardrobe never provides a plugin, an executable path or an editor
//! identity. Pair only with an independent, newly captured local character.
use super::*;
use ad_interchange::{check_entry, parse_json, read_metadata};

pub(super) fn source_asset(p: &Profile) -> Option<String> {
    let mesh = p.meta["source_mesh"].as_str()?;
    let (parent, leaf) = mesh.rsplit_once("/Source/")?;
    let (name, object) = leaf.split_once('.')?;
    let asset = name.strip_suffix("_FullBody")?;
    (p.meta["origin"] == "ue"
        && parent.starts_with("/Game/AssDripLab/Profiles/")
        && asset.starts_with("MH_")
        && name == object)
        .then(|| format!("{parent}/{asset}"))
}

fn source_project(project: &Path, p: &Profile) -> Result<(PathBuf, String, Option<String>)> {
    let report = read_metadata(&project.with_file_name("wardrobe.json")).map_err(|_| {
        invalid("Select Wardrobe.uproject from the original export with its wardrobe.json file.")
    })?;
    let editable = project.with_file_name("Editable");
    let dir = editable.join("Source");
    for folder in [&editable, &dir, &dir.join("Content")] {
        check_entry(folder)
            .map_err(|_| invalid("Use the full team export including Editable/Source."))?;
    }
    let original = read_metadata(&dir.join("character.json"))?;
    let asset = source_asset(p).ok_or_else(|| invalid("Choose an editable MetaHuman wardrobe."))?;
    if original["format"] != "assdrip.character-source/1"
        || original["profile"] != p.hash
        || original["asset"] != asset
        || original["target"] != report["characters"][0]
        || !original["target"]
            .as_str()
            .is_some_and(|s| s.starts_with("/Game/AssDrip/Characters/"))
    {
        return Err(invalid(
            "Choose the team export that came with this character.",
        ));
    }
    let clip = match &original["clip"] {
        Value::Null => None,
        Value::String(key) if key.starts_with("/Game/") => Some(key.clone()),
        _ => return Err(invalid("Invalid source animation.")),
    };
    Ok((dir.join("Character.uproject"), asset, clip))
}

fn same_body(a: &Profile, b: &Profile) -> bool {
    // All geometry, influences and rig data have to match, even for near-identical bodies.
    let comparable = |p: &Profile| {
        let mut meta = p.meta.clone();
        meta.as_object_mut().unwrap().remove("profile_id");
        meta.as_object_mut().unwrap().remove("source_mesh");
        meta
    };
    a.original.payload == b.original.payload && comparable(a) == comparable(b)
}

fn same_motion(a: &Clip, b: &Clip) -> Result<bool> {
    let comparable = |c: &Clip| -> Result<Value> {
        let mut meta = parse_json(&c.original.json)?;
        meta.as_object_mut()
            .ok_or_else(|| invalid("Invalid motion document."))?
            .remove("profile_sha256");
        Ok(meta)
    };
    Ok(a.original.payload == b.original.payload && comparable(a)? == comparable(b)?)
}

fn attach(w: &mut Wardrobe, local: Wardrobe, stop: &AtomicBool) -> Result<()> {
    let source = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Choose a wardrobe with a body."))?;
    let target = local
        .profile
        .ok_or_else(|| invalid("Missing local character."))?;
    if !same_body(source, &target) {
        return Err(invalid(
            "The captured mesh, skeleton or engine build differs. Choose the original collection. To fit a different body, use Change body.",
        ));
    }
    let replacement = match (&w.clip, local.clip) {
        (Some(a), Some(b))
            if a.profile_hash == source.hash
                && b.profile_hash == target.hash
                && same_motion(a, &b)? =>
        {
            Some(b)
        }
        (Some(_), _) => {
            return Err(invalid(
                "The new capture does not reproduce the saved motion. Your existing fit and clip are unchanged.",
            ));
        }
        (None, c) => c,
    };
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Connection cancelled."));
    }
    // No remapping or re-solving. Save the new provenance as a separate wardrobe.
    for piece in &mut w.pieces {
        piece.scene.profile = Some(target.clone());
    }
    w.profile = Some(target);
    w.attach_clip(replacement);
    w.file = None;
    w.saved_hash = None;
    w.dirty = true;
    Ok(())
}

pub(super) fn from_project(
    w: &mut Wardrobe,
    project: &Path,
    engine: &Path,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<String> {
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Choose an editable MetaHuman wardrobe."))?;
    if !bundle::compatible(engine) {
        return Err(invalid(
            "Select the Unreal Engine installation that matches the bundled editor plugin.",
        ));
    }
    let meta = unreal::inspect(project)?;
    unreal::editor(engine, &meta)?;
    let (base, source, clip) = source_project(project, profile)?;
    task.begin("Finding the source character in a private copy");
    let index = unreal::scan(&base, engine, stop, |n| {
        task.count.store(n, Ordering::Relaxed)
    })?;
    if !index
        .assets
        .iter()
        .any(|a| a.kind == "MetaHumanCharacter" && a.path == source)
    {
        return Err(invalid(
            "The exported character was not found in this collection.",
        ));
    }
    let request = creator::selected_characters(&index, &[source], clip)?;
    let (fresh, _) = creator::capture(&request, engine, Some((&base, &index)), stop, task)?;
    let (studio, installed) = fresh
        .profile
        .as_deref()
        .and_then(creator::linked)
        .ok_or_else(|| invalid("Could not verify the new authoring project."))?;
    bundle::prepare_studio(&installed, &studio, false)?;
    task.begin("Comparing reference geometry, skeleton and motion");
    attach(w, fresh, stop)?;
    Ok("Connected to a local character. Your fits and weights are intact. Save a new copy to keep this connection.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Result<Wardrobe> {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed");
        let mut job = ad_interchange::load_job(&d.join("manifest.json"))?;
        let mut w = Wardrobe::from_profile(job.sources.remove(0).profile, "Vest".into());
        w.attach_clip(Some(Arc::new(job.clips.remove(0))));
        w.add(Scene::import(&d.join("data/vest.obj"), w.profile.clone())?)?;
        Ok(w)
    }

    #[test]
    fn team_export_keeps_the_original_palette_separate_from_built_items() -> Result<()> {
        let mut w = sample()?;
        w.pieces.clear();
        let p = Arc::get_mut(w.profile.as_mut().unwrap()).unwrap();
        p.meta["origin"] = json!("ue");
        p.meta["source_mesh"] =
            json!("/Game/AssDripLab/Profiles/P_Test/Source/MH_Test_FullBody.MH_Test_FullBody");
        let source = source_asset(p).unwrap();
        let clip = "/Game/Moves/Turn";
        let built = "/Game/Kit/WI_New";
        let original = "/Game/Kit/WI_Original";
        let report = json!({
            "characters":["/Game/AssDrip/Characters/Test"],
            "wardrobe":[built],"packages":[built, original],
            "editable_source":{"asset":source,"clip":clip,"packages":[source,clip,original]}
        });
        let root = tempfile::tempdir()?;
        let src = root.path().join("studio");
        let out = root.path().join("out");
        for path in [source.as_str(), clip, built, original] {
            let file = src
                .join("Content")
                .join(&path[6..])
                .with_extension("uasset");
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(file, b"fixture")?;
        }
        let export = |report: &Value| {
            publish::copy_native(
                &src,
                &out,
                report,
                "5.9",
                &[&w],
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
            )
        };
        for wrong in [
            json!([source, clip, built]),
            json!([source]),
            json!([source, clip, "/Game/../bad"]),
        ] {
            let mut bad = report.clone();
            bad["editable_source"]["packages"] = wrong;
            assert!(export(&bad).is_err());
            assert!(!out.exists());
        }
        let project = export(&report)?;
        assert!(out.join("Content/Kit/WI_New.uasset").exists());
        assert!(!out.join("Content/Moves/Turn.uasset").exists());
        assert!(
            read_metadata(&out.join("wardrobe.json"))?
                .get("editable_source")
                .is_none()
        );
        let p = w.profile.as_ref().unwrap();
        let (base, asset, motion) = source_project(&project, p)?;
        assert_eq!(asset, source);
        assert_eq!(motion.as_deref(), Some(clip));
        assert!(!unreal::inspect(&base)?.plugin);
        let data = base.with_file_name("Content");
        assert!(data.join("Kit/WI_Original.uasset").exists());
        assert!(data.join("Moves/Turn.uasset").exists());
        assert!(!data.join("Kit/WI_New.uasset").exists());
        Arc::get_mut(w.profile.as_mut().unwrap()).unwrap().hash = "other".into();
        assert!(source_project(&project, w.profile.as_ref().unwrap()).is_err());
        Ok(())
    }

    #[test]
    fn exact_reconnection_preserves_edits_and_rejects_different_geometry_rig_or_clip() -> Result<()>
    {
        let stop = AtomicBool::new(false);
        let mut w = sample()?;
        let dir = tempfile::tempdir()?;
        let file = w.save(Some(&dir.path().join("original")), &stop)?;
        let original = w.profile.clone().unwrap();
        let id = w.pieces[0].id.clone();
        let draft = w.pieces[0].edit().draft.clone();
        for change in 0..4 {
            let mut next = sample()?;
            next.pieces.clear();
            let p = Arc::get_mut(next.profile.as_mut().unwrap()).unwrap();
            match change {
                0 => p.original.payload[100] ^= 1,
                1 => p.meta["engine_build"] = json!("another"),
                2 => p.meta["bone_table"][0]["name"] = json!("other"),
                _ => {
                    Arc::get_mut(next.clip.as_mut().unwrap())
                        .unwrap()
                        .original
                        .payload[50] ^= 1
                }
            }
            assert!(attach(&mut w, next, &stop).is_err());
            assert!(Arc::ptr_eq(w.profile.as_ref().unwrap(), &original));
            assert_eq!(w.file.as_ref(), Some(&file));
            assert!(!w.dirty);
        }
        assert!(attach(&mut w, sample()?, &AtomicBool::new(true)).is_err());
        let next = sample()?;
        let fresh = next.profile.clone().unwrap();
        attach(&mut w, next, &stop)?;
        assert!(w.dirty && w.file.is_none());
        assert_eq!(w.pieces[0].id, id);
        assert!(Arc::ptr_eq(&w.pieces[0].edit().draft, &draft));
        assert!(Arc::ptr_eq(
            w.pieces[0].scene.profile.as_ref().unwrap(),
            &fresh
        ));
        assert!(Arc::ptr_eq(
            w.pieces[0].edit().linked_clip.as_ref().unwrap(),
            w.clip.as_ref().unwrap()
        ));
        Ok(())
    }
}
