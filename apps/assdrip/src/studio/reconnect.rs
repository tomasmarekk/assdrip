//! A received wardrobe never provides a plugin, an executable path or an editor
//! identity. Pair only with an independent, newly captured local character.
use super::*;
use ad_interchange::{parse_json, read_metadata};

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
    if w.profile.as_ref().is_none_or(|p| p.meta["origin"] != "ue") {
        return Err(invalid("Choose an editable MetaHuman wardrobe."));
    }
    if !bundle::compatible(engine) {
        return Err(invalid(
            "Select the Unreal Engine installation that matches the bundled editor plugin.",
        ));
    }
    let meta = unreal::inspect(project)?;
    unreal::editor(engine, &meta)?;
    let report = read_metadata(&project.with_file_name("wardrobe.json")).map_err(|_| {
        invalid("Select Wardrobe.uproject from the original export with its wardrobe.json file.")
    })?;
    let source = report["characters"][0]
        .as_str()
        .filter(|s| s.starts_with("/Game/AssDrip/Characters/"))
        .ok_or_else(|| invalid("Missing the exported character."))?;
    task.begin("Finding the exported character in a private copy");
    let index = unreal::scan(project, engine, stop, |n| {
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
    let request = creator::selected_characters(&index, &[source.to_owned()], None)?;
    let (fresh, _) = creator::capture(&request, engine, Some((project, &index)), stop, task)?;
    let (studio, installed) = fresh
        .profile
        .as_deref()
        .and_then(creator::linked)
        .ok_or_else(|| invalid("Could not verify the new authoring project."))?;
    bundle::check_studio(&installed, &studio)?;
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
