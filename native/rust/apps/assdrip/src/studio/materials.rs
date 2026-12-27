//! Local material factors. Slots always refer to the unmodified imported draft.
use super::*;
use ad_project::edit::{Finish, Finishes};
use policy::settings::{Access, MaterialEdit};
use std::io::Write;
use wardrobe::Piece;

// Internally tagged commands buffer JSON keys as strings. Convert only
// canonical nonnegative decimal keys before validating against the draft.
pub(super) fn slots<'de, D: serde::Deserializer<'de>>(
    source: D,
) -> std::result::Result<Finishes, D::Error> {
    let map = std::collections::BTreeMap::<String, Finish>::deserialize(source)?;
    map.into_iter()
        .map(|(key, value)| {
            let slot = key.parse::<usize>().map_err(serde::de::Error::custom)?;
            if key != slot.to_string() {
                return Err(serde::de::Error::custom("Invalid material slot"));
            }
            Ok((slot, value))
        })
        .collect()
}

pub(super) fn original(m: &ad_import::Material) -> Finish {
    Finish {
        color: m.color,
        roughness: m.roughness,
        metallic: m.metallic,
    }
}

fn validate(
    piece: &Piece,
    settings: &Finishes,
    revision: Option<u64>,
) -> Result<Option<Vec<MaterialEdit>>> {
    let edit = piece.edit();
    let materials = &edit.draft.materials;
    let access = revision.map(|rev| edit.history.access(piece.visible, rev));
    // Bound scratch before admission. One excess entry is enough to reject
    // the whole command, after checking the original revision and visibility.
    let mut edits: Vec<_> = settings
        .iter()
        .take(4097)
        .map(|(&slot, v)| MaterialEdit {
            slot: slot as u64,
            value: v.factors(),
            base: materials
                .get(slot)
                .map_or([0.; 5], |m| original(m).factors()),
            unchanged: (edit.history.current.finishes.get(&slot) == Some(v)).into(),
            keep: u8::MAX,
        })
        .collect();
    let changed = Access::materials(access, materials.len(), &mut edits).map_err(invalid)?;
    Ok(changed.then_some(edits))
}

pub(super) fn apply(piece: &mut Piece, revision: u64, mut finishes: Finishes) -> Result<()> {
    if let Some(edits) = validate(piece, &finishes, Some(revision))? {
        let mut flags = edits.iter().map(|row| row.keep);
        finishes.retain(|_, _| flags.next() == Some(1));
        drop(edits);
        piece
            .history_mut()
            .replace_map(|v| &mut v.finishes, finishes)
            .map_err(invalid)?;
    }
    Ok(())
}

pub(super) fn save(piece: &Piece, dir: &Path) -> Result<Value> {
    let settings = &piece.edit().history.current.finishes;
    validate(piece, settings, None)?;
    let bytes = serde_json::to_vec(settings).map_err(invalid)?;
    std::fs::File::create_new(dir.join("finishes.json"))?.write_all(&bytes)?;
    Ok(json!(ad_interchange::sha256(&bytes)))
}

pub(super) fn load(piece: &mut Piece, dir: &Path, hash: &Value) -> Result<()> {
    let file = dir.join("finishes.json");
    ad_interchange::check_entry(&file)?;
    if !hash.is_string() || !file.is_file() {
        return Err(invalid("Invalid material settings file."));
    }
    let bytes = asset_bytes(&file, 1 << 20, "Invalid material settings file.")?;
    if *hash != ad_interchange::sha256(&bytes) {
        return Err(invalid("Saved material settings have changed."));
    }
    let settings: Finishes = serde_json::from_slice(&bytes).map_err(invalid)?;
    validate(piece, &settings, None)?;
    piece.history_mut().current.finishes = settings;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    #[ignore = "Uses a local fitted wardrobe with fabric motion and an accepted body mask"]
    fn material_command_to_library_and_exchange() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let mut ws = Workspace {
            wardrobe: Wardrobe::open(&path)?,
            ..Default::default()
        };
        let temp = tempfile::tempdir()?;
        let root = std::env::var_os("ASSDRIP_QA_MATERIALS")
            .map(PathBuf::from)
            .unwrap_or_else(|| temp.path().join("test"));
        std::fs::create_dir(&root)?;
        let stop = AtomicBool::new(false);
        let piece = &ws.wardrobe.pieces[0];
        let before = piece.edit().history.current.clone();
        let id = piece.id.clone();
        let revision = piece.edit().history.revision.0;
        assert!(!before.movement.is_empty() && !before.body_mask.is_empty());
        let sky = Finish {
            color: [0.12743768, 0.5332764, 0.9559733],
            roughness: 0.38,
            metallic: 0.21,
        };
        let edits = Finishes::from([(0, sky)]);
        let request = json!({"type":"setMaterials","id":id,"revision":revision,"finishes":edits});
        let state = ws.apply(
            serde_json::from_value(request).map_err(invalid)?,
            &stop,
            &TaskProgress::default(),
        )?;
        assert_eq!(
            state["pieces"][0]["materials"][0]["color"],
            json!(sky.color)
        );
        assert!(state["pieces"][0]["materials"][0]["original"].is_object());
        let w = &mut ws.wardrobe;
        let saved = w.save(Some(&root.join("project")), &stop)?;
        let mut restored = Wardrobe::open(&saved)?;
        let w = &mut restored;
        let p = &w.pieces[0];
        let key = closet::save(
            &root.join("library"),
            w,
            closet::CopyLayer {
                id: p.id.clone(),
                revision: p.edit().history.revision.0,
                name: "Tinted dress".into(),
                category: "Dress".into(),
                preview: None,
            },
            &stop,
        )?;
        let report = fbx::write(w, &root.join("fbx"), &stop, &AtomicUsize::new(0))?;
        assert_eq!(
            report["meshes"][0]["materials"][0]["color"],
            json!(sky.color)
        );
        for source in [false, true] {
            closet::wear(&root.join("library"), w, &key, source, &stop)?;
            let layout = &w.pieces.last().unwrap().edit().history.current;
            assert_eq!(layout.finishes, edits);
            assert_eq!(layout.solved.is_none(), source);
            if !source {
                assert_eq!(layout.body_mask, before.body_mask);
                assert_eq!(layout.movement, before.movement);
            }
        }
        Ok(())
    }
    // Exercise command admission and the real dirty/revision transition.
    fn apply(w: &mut Wardrobe, id: &str, revision: u64, finishes: Finishes) -> Result<()> {
        let mut ws = Workspace {
            wardrobe: std::mem::take(w),
            ..Default::default()
        };
        let result = ws.apply(
            Action::SetMaterials {
                id: id.into(),
                revision,
                finishes,
            },
            &AtomicBool::new(false),
            &TaskProgress::default(),
        );
        *w = ws.wardrobe;
        result.map(drop)
    }

    #[test]
    fn overrides_are_reversible_and_separate_from_import() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("test.obj");
        fs::write(&path, "v 0 0 0\nv 0.1 0 0\nv 0 0.1 0\nf 1 2 3\n")?;
        let mut w = Wardrobe::default();
        w.add(Scene::import(&path, None)?)?;
        let piece = &w.pieces[0];
        let id = piece.id.clone();
        let base = original(&piece.edit().draft.materials[0]);
        let rev = piece.edit().history.revision.0;
        let ruby = Finish {
            color: [0.7, 0.02, 0.11],
            roughness: 0.23,
            metallic: 0.75,
        };
        let edits = Finishes::from([(0, ruby)]);
        let request = json!({"type":"setMaterials","id":id,"revision":rev,"finishes":edits});
        let Action::SetMaterials { finishes, .. } =
            serde_json::from_value(request).map_err(invalid)?
        else {
            unreachable!()
        };
        assert_eq!(finishes, edits);
        assert!(apply(&mut w, &id, rev + 1, edits.clone()).is_err());
        let oversized = || (0..4097).map(|i| (i, ruby)).collect();
        assert_eq!(
            apply(&mut w, &id, rev + 1, oversized()).unwrap_err().detail,
            "This layer changed. Reopen Materials."
        );
        assert_eq!(
            apply(&mut w, &id, rev, oversized()).unwrap_err().detail,
            "Check the material slots and values."
        );
        assert_eq!(w.pieces[0].edit().history.revision.0, rev);
        assert!(
            apply(
                &mut w,
                &id,
                rev,
                Finishes::from([(
                    0,
                    Finish {
                        metallic: 1.2,
                        ..ruby
                    }
                )])
            )
            .is_err()
        );
        assert!(apply(&mut w, &id, rev, Finishes::from([(1, ruby)])).is_err());
        apply(&mut w, &id, rev, edits.clone())?;
        w.dirty = false;
        apply(&mut w, &id, rev + 1, edits.clone())?;
        assert!(!w.dirty);
        assert_eq!(w.pieces[0].edit().history.revision.0, rev + 1);
        apply(&mut w, &id, rev + 1, Finishes::new())?;
        assert!(w.dirty);
        let history = &mut w.pieces[0].scene.edit.as_mut().unwrap().history;
        assert_eq!(history.revision.0, rev + 2);
        assert!(history.current.finishes.is_empty());
        history.undo();
        assert_eq!(history.current.finishes, edits);
        history.undo();
        assert!(history.current.finishes.is_empty());
        history.redo();
        assert_eq!(history.current.finishes, edits);
        let stop = AtomicBool::new(false);
        let saved = w.save(Some(&temp.path().join("ruby")), &stop)?;
        let doc = ad_interchange::read_metadata(&saved)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/5");
        let mut copy = Wardrobe::open(&saved)?;
        let piece = &copy.pieces[0];
        let edit = piece.edit();
        assert_eq!(original(&edit.draft.materials[0]), base);
        assert_eq!(
            original(&export::styled(&edit.draft, &edit.history.current)[0]),
            ruby
        );
        let (id, revision) = (piece.id.clone(), edit.history.revision.0);
        apply(&mut copy, &id, revision, Finishes::from([(0, base)]))?;
        assert!(copy.pieces[0].edit().history.current.finishes.is_empty());
        let reset = copy.save(Some(&temp.path().join("reset")), &stop)?;
        assert_ne!(
            ad_interchange::read_metadata(&reset)?["format"],
            "assdrip.wardrobe/5"
        );
        fs::write(
            saved
                .parent()
                .unwrap()
                .join(doc["revision"].as_str().unwrap())
                .join("0/finishes.json"),
            "{}",
        )?;
        assert!(Wardrobe::open(&saved).is_err());
        Ok(())
    }
}
