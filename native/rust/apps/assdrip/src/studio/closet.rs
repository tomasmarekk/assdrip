//! The local garment library is independent of the currently open wardrobe.
//! Each immutable entry wraps an ordinary single-piece wardrobe. Browsing
//! reads small cards only. Meshes and their dependencies load on demand.
use super::*;
use ad_domain::kernel::paths::Policy;
use ad_domain::kernel::wardrobe_open::{Item, Request, Reuse};
use ad_interchange::{check_entry, sha256};
use ad_project::storage::new_item_id;
use std::{
    fs,
    io::Cursor,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Card {
    key: String,
    name: String,
    category: String,
    created: u64,
    body: Option<String>,
    character: Option<String>,
    fitted: bool,
    fabric: bool,
    manifest: String,
    thumbnail: Option<String>,
}

fn entry(root: &Path, key: &str) -> Result<(PathBuf, Card)> {
    if !Policy::LibraryKey.check(key).map_err(invalid)? {
        return Err(invalid("Invalid library key."));
    }
    read_card(root, key)
}

// The caller checks the key before constructing a path, including during discovery.
fn read_card(root: &Path, key: &str) -> Result<(PathBuf, Card)> {
    check_entry(root)?;
    let dir = root.join(key);
    check_entry(&dir)?;
    let path = dir.join("card.json");
    let bytes = asset_bytes(&path, 8192, "Invalid library card.")?;
    let card: Card =
        serde_json::from_value(ad_interchange::parse_json(&bytes)?).map_err(invalid)?;
    if card.key != key {
        return Err(invalid("Mismatched library entry."));
    }
    Ok((dir, card))
}

fn list(root: &Path) -> Result<Value> {
    let mut cards = Vec::new();
    let mut unavailable = 0;
    if root.try_exists()? {
        check_entry(root)?;
        for dir in fs::read_dir(root)? {
            let key = dir?.file_name().to_string_lossy().into_owned();
            if Policy::LibraryKey.check(&key).map_err(invalid)? {
                match read_card(root, &key) {
                    Ok((_, card)) => cards.push(card),
                    Err(_) => unavailable += 1,
                }
            }
        }
    }
    let order =
        ad_domain::kernel::profiles::garments(cards.iter().map(|c| (c.key.as_str(), c.created)))
            .ok_or_else(|| invalid("Could not check the garment library."))?;
    let cards: Vec<_> = order.into_iter().map(|i| &cards[i]).collect();
    Ok(json!({"cards":cards,"unavailable":unavailable}))
}

fn checked_bytes(path: &Path, expected: &str, max: u64) -> Result<Vec<u8>> {
    let changed = "A library file has changed since it was saved.";
    let bytes = asset_bytes(path, max, changed)?;
    if sha256(&bytes) != expected {
        return Err(invalid(changed));
    }
    Ok(bytes)
}

fn thumbnail(root: &Path, key: &str) -> Result<Vec<u8>> {
    let (dir, card) = entry(root, key)?;
    let expected = card.thumbnail.ok_or_else(|| invalid("No thumbnail."))?;
    checked_bytes(&dir.join("preview.png"), &expected, 256 << 10)
}

#[tauri::command]
pub(super) async fn garment_library() -> std::result::Result<Value, String> {
    crate::studio::tasks::worker(|| {
        catalog::library()
            .and_then(|root| list(&root.with_file_name("Garments")))
            .map_err(|e| e.detail)
    })
    .await
}

#[tauri::command]
pub(super) async fn garment_thumbnail(
    key: String,
) -> std::result::Result<tauri::ipc::Response, String> {
    crate::studio::tasks::worker(move || {
        catalog::library()
            .and_then(|root| thumbnail(&root.with_file_name("Garments"), &key))
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.detail)
    })
    .await
}

#[derive(Deserialize)]
pub(super) struct CopyLayer {
    pub id: String,
    pub revision: u64,
    pub name: String,
    pub category: String,
    pub preview: Option<Vec<u8>>,
}

pub(super) fn save(
    root: &Path,
    w: &Wardrobe,
    request: CopyLayer,
    stop: &AtomicBool,
) -> Result<String> {
    let piece = w.get(&request.id)?;
    let edit = piece.edit();
    if request.revision != edit.history.revision.0 {
        return Err(invalid("The layer changed. Save it again."));
    }
    let [name, category] = validate_names([&request.name, &request.category])?;
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Library save cancelled."));
    }
    fs::create_dir_all(root)?;
    check_entry(root)?;
    let stage = tempfile::Builder::new()
        .prefix("writing-")
        .tempdir_in(root)?;
    let thumbnail = if let Some(data) = request.preview {
        if data.len() > 256 << 10
            || image::ImageReader::with_format(Cursor::new(&data), image::ImageFormat::Png)
                .into_dimensions()
                .map_err(invalid)?
                != (192, 192)
        {
            return Err(invalid("Invalid garment preview size."));
        }
        let pixels =
            image::load_from_memory_with_format(&data, image::ImageFormat::Png).map_err(invalid)?;
        let mut png = Cursor::new(vec![]);
        pixels
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(invalid)?;
        fs::write(stage.path().join("preview.png"), png.get_ref())?;
        Some(sha256(png.get_ref()))
    } else {
        None
    };
    let (_, manifest, flags) = w.write_layer(&stage.path().join("item"), stop, piece)?;
    let key = new_item_id();
    let card = Card {
        key: key.clone(),
        name,
        category,
        created: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(invalid)?
            .as_millis() as u64,
        body: w.profile.as_ref().map(|p| p.hash.clone()),
        character: w.profile.as_ref().map(|p| wardrobe::profile_name(p)),
        fitted: flags.fitted,
        fabric: flags.fabric,
        manifest,
        thumbnail,
    };
    fs::write(
        stage.path().join("card.json"),
        serde_json::to_vec(&card).map_err(invalid)?,
    )?;
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Library save cancelled."));
    }
    fs::rename(stage.path(), root.join(&key))?;
    Ok(key)
}

fn open_saved(root: &Path, key: &str, request: Request<'_>) -> Result<(Wardrobe, String, Reuse)> {
    let (dir, mut card) = entry(root, key)?;
    card.name = validate_name(&card.name)?;
    let path = dir.join("item");
    check_entry(&path)?;
    let file = path.join("wardrobe.adwardrobe");
    let bytes = checked_bytes(&file, &card.manifest, 64 << 10)?;
    let item = Item {
        profile: card.body.as_deref(),
        fitted: card.fitted,
        request,
    };
    let (saved, reuse) = Wardrobe::read_document(&file, bytes, Some((card.manifest, item)))?;
    Ok((saved, card.name, reuse))
}

// Only read the saved wardrobe after the user asks to reuse a fit. The
// active wardrobe is not locked during disk IO and wear rechecks both rigs.
#[tauri::command]
pub(super) async fn garment_refit(
    state: tauri::State<'_, Studio>,
    key: String,
    target: String,
) -> std::result::Result<Value, String> {
    let current = state.current.clone();
    crate::studio::tasks::worker(move || {
        let profile = current
            .lock()
            .map_err(|_| "Please restart the editor.")?
            .wardrobe
            .profile
            .clone()
            .filter(|p| p.hash == target)
            .ok_or("The selected body changed.")?;
        let root = catalog::library()
            .map_err(|e| e.detail)?
            .with_file_name("Garments");
        let (saved, _, _) = open_saved(&root, &key, Request::Inspect).map_err(|e| e.detail)?;
        let base = saved.profile.ok_or("Missing saved fit.")?;
        let (surface, skeleton) = wardrobe::refit_checks(&base, &profile);
        Ok(json!({"surface":surface, "skeleton":skeleton}))
    })
    .await
}

pub(super) fn wear(
    root: &Path,
    w: &mut Wardrobe,
    key: &str,
    source: bool,
    stop: &AtomicBool,
) -> Result<()> {
    let body = w.profile.clone();
    let request = Request::Wear {
        source,
        target: body.as_ref().map(|p| p.hash.as_str()),
    };
    let (mut saved, name, reuse) = open_saved(root, key, request)?;
    if reuse == Reuse::Resize {
        let target = body
            .clone()
            .ok_or_else(|| invalid("Choose a character before trying on a fitted garment."))?;
        saved.refit_to(target, w.clip.clone(), w.name.clone(), stop)?;
    }
    let mut scene = saved
        .pieces
        .pop()
        .ok_or_else(|| invalid("This entry is not a single garment."))?
        .scene;
    scene.profile = body;
    let edit = scene.edit.as_mut().unwrap();
    // Library files are never an editing target, even on a second insertion.
    edit.save = crate::project::SaveState::new(new_item_id());
    edit.linked_clip = w.clip.clone();
    scene.garment_visible = true;
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Try-on cancelled."));
    }
    w.add(scene)?.name = name;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_interchange::read_metadata;
    fn request(piece: &wardrobe::Piece) -> CopyLayer {
        CopyLayer {
            id: piece.id.clone(),
            revision: piece.edit().history.revision.0,
            name: "Test layer".into(),
            category: "Tops".into(),
            preview: None,
        }
    }

    #[test]
    fn browsing_ignores_other_entries_but_counts_every_unreadable_card() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let lower = "a".repeat(32);
        let upper = "B".repeat(32);
        for key in [&lower, &upper] {
            let dir = root.join(key);
            fs::create_dir(&dir)?;
            let info = json!({
                "key":key, "name":"Žofie", "category":"Vest", "created":u64::MAX,
                "fitted":false, "fabric":true, "manifest":"pending"
            });
            fs::write(dir.join("card.json"), info.to_string())?;
        }
        for i in 0..128 {
            fs::create_dir(root.join(format!("writing-{i}")))?;
        }
        fs::create_dir(root.join("ž".repeat(16)))?;
        fs::create_dir(root.join("a".repeat(64)))?;
        let mixed = root.join("c".repeat(32));
        fs::create_dir(&mixed)?;
        fs::copy(root.join(&lower).join("card.json"), mixed.join("card.json"))?;
        fs::write(root.join("d".repeat(32)), b"not a card directory")?;
        let result = list(root)?;
        assert_eq!(result["unavailable"], 2);
        let rows = result["cards"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["key"], upper);
        assert_eq!(rows[1]["key"], lower);
        let path = root.join(&lower).join("card.json");
        let mut bytes = fs::read(&path)?;
        bytes.resize(8192, b' ');
        fs::write(&path, &bytes)?;
        assert_eq!(entry(root, &lower)?.1.key, lower);
        bytes.push(b' ');
        fs::write(&path, &bytes)?;
        assert_eq!(
            entry(root, &lower).err().unwrap().detail,
            "Invalid library card."
        );
        assert_eq!(list(root)?["unavailable"], 3);
        Ok(())
    }

    #[test]
    fn library_limits_apply_before_the_supplied_digest() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("wardrobe.adwardrobe");
        let data = vec![b' '; (64 << 10) + 1];
        fs::write(&path, &data)?;
        let hash = sha256(&data);
        let overflow = checked_bytes(&path, &hash, 64 << 10).unwrap_err();
        assert_eq!(
            overflow.detail,
            "A library file has changed since it was saved."
        );
        assert_eq!(checked_bytes(&path, &hash, data.len() as u64)?, data);
        Ok(())
    }

    #[test]
    fn checked_manifest_and_layers_take_priority_over_a_mismatched_card() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("closet");
        let path = temp.path().join("test.obj");
        fs::write(&path, "v 0 0 0\nv 0.1 0 0\nv 0 0.1 0\nf 1 2 3\n")?;
        let mut w = Wardrobe::default();
        w.add(Scene::import(&path, None)?)?;
        let key = save(&root, &w, request(&w.pieces[0]), &AtomicBool::new(false))?;
        let directory = root.join(&key);
        let card = directory.join("card.json");
        let file = directory.join("item/wardrobe.adwardrobe");
        let mut record = read_metadata(&card)?;
        let mut doc = read_metadata(&file)?;
        let error = || {
            open_saved(&root, &key, Request::Inspect)
                .err()
                .unwrap()
                .detail
        };

        assert_eq!(error(), "Missing saved fit.");
        record["body"] = json!("another body");
        fs::write(&card, serde_json::to_vec(&record).unwrap())?;
        assert_eq!(error(), "This entry is not a single garment.");
        doc["pieces"][0]["hash"] = json!("broken");
        let bytes = serde_json::to_vec(&doc).unwrap();
        fs::write(&file, &bytes)?;
        assert_eq!(error(), "A library file has changed since it was saved.");
        record["manifest"] = json!(sha256(&bytes));
        fs::write(&card, serde_json::to_vec(&record).unwrap())?;
        assert_eq!(error(), "A saved garment changed outside this wardrobe.");
        Ok(())
    }

    #[test]
    fn library_entries_are_independent_copies_and_validate_their_inputs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("closet");
        let path = temp.path().join("test.obj");
        fs::write(&path, "v 0 0 0\nv 0.1 0 0\nv 0 0.1 0\nf 1 2 3\n")?;
        let mut w = Wardrobe::default();
        w.add(Scene::import(&path, None)?)?;
        w.add(Scene::import(&path, None)?)?;
        w.pieces[1].visible = false;
        let response = ad_project::edit::FabricResponse {
            stiffness: 16,
            damping: 22,
            inertia: 96,
        };
        w.pieces[1]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .response = response;
        let edit = w.pieces[1].scene.edit.as_mut().unwrap();
        edit.history.begin();
        edit.history.current.gravity = 77;
        edit.history.current.detail = 91;
        edit.history.current.placement.translation_mm[1] = 12.;
        edit.history.current.layering.thickness_mm = 8;
        edit.history.current.finishes.insert(
            0,
            ad_project::edit::Finish {
                color: [0.1, 0.2, 0.3],
                roughness: 0.6,
                metallic: 0.7,
            },
        );
        edit.history.commit();
        let p = &w.pieces[1];
        fs::remove_file(&path)?;
        let stop = AtomicBool::new(false);
        let mut args = request(p);
        args.revision += 1;
        assert!(save(&root, &w, args, &stop).is_err());
        let mut args = request(p);
        args.preview = Some(vec![0; 30]);
        assert!(save(&root, &w, args, &stop).is_err());
        assert!(save(&root, &w, request(p), &AtomicBool::new(true)).is_err());
        assert_eq!(list(&root)?["cards"], json!([]));
        let mut args = request(p);
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(192, 192)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        args.preview = Some(png.into_inner());
        let key = save(&root, &w, args, &stop)?;
        assert!(!w.pieces[1].visible && w.dirty && w.file.is_none());
        let card = &list(&root)?["cards"][0];
        assert_eq!(card["name"], "Test layer");
        assert_eq!(card["fitted"], false);
        assert!(thumbnail(&root, &key)?.starts_with(b"\x89PNG"));
        let mut other = Wardrobe::default();
        assert!(wear(&root, &mut other, "../test", true, &stop).is_err());
        assert!(wear(&root, &mut other, &key, true, &AtomicBool::new(true)).is_err());
        assert!(other.pieces.is_empty() && !other.dirty);
        wear(&root, &mut other, &key, true, &stop)?;
        assert!(other.pieces[0].visible && other.dirty);
        assert_eq!(other.pieces[0].edit().history.current.response, response);
        let reopened = &other.pieces[0].edit().history;
        let original = &w.pieces[1].edit().history.current;
        assert_eq!(reopened.revision.0, 0);
        assert!(!reopened.can_step(false) && !reopened.can_step(true));
        assert_eq!(reopened.current.finishes, original.finishes);
        assert_eq!(reopened.current.layering, original.layering);
        assert_eq!(reopened.current.gravity, 77);
        assert_eq!(reopened.current.detail, 91);
        assert_eq!(reopened.current.placement, Placement::default());
        assert_ne!(original.placement, reopened.current.placement);
        other.pieces[0].name = "Edited copy".into();
        wear(&root, &mut other, &key, true, &stop)?;
        assert_eq!(other.pieces.len(), 2);
        assert_ne!(other.pieces[0].id, other.pieces[1].id);
        assert_eq!(other.pieces[1].name, "Test layer");
        assert_ne!(
            other.pieces[0].scene.snapshot().unwrap().item_id,
            other.pieces[1].scene.snapshot().unwrap().item_id
        );
        let folder = root.join(&key);
        fs::write(folder.join("preview.png"), b"invalid")?;
        assert!(thumbnail(&root, &key).is_err());
        fs::write(folder.join("item/wardrobe.adwardrobe"), b"invalid")?;
        assert!(wear(&root, &mut other, &key, false, &stop).is_err());
        assert_eq!(other.pieces.len(), 2);
        fs::write(folder.join("card.json"), b"invalid")?;
        assert_eq!(list(&root)?["unavailable"], 1);
        Ok(())
    }

    #[test]
    #[ignore = "Needs several weighted garments saved on a compatible body"]
    fn multi_layer_library() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let w = Wardrobe::open(&path)?;
        let other = std::env::var("ASSDRIP_QA_OTHER").map_err(invalid)?;
        let (library, card) = library::lookup(&other)?;
        let mut target = Wardrobe::from_profile(catalog::reopen(&library, &card)?, card.name);
        let profile = target.profile.clone().unwrap();
        let stop = AtomicBool::new(false);
        let body = ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
        assert!(w.pieces.len() >= 2);
        let mut total = 0;
        for piece in &w.pieces {
            let mesh = piece.scene.garment().unwrap();
            assert!(mesh.skin.bones > 0);
            let key = save(temp.path(), &w, request(piece), &stop)?;
            let instant = std::time::Instant::now();
            wear(temp.path(), &mut target, &key, false, &stop)?;
            let resized = target.pieces.last().unwrap().scene.garment().unwrap();
            let cross = body
                .crossed_faces(resized, &stop)
                .map_err(author::failure)?
                .len();
            println!(
                "{}: {:?}, {cross} crossing faces",
                piece.name,
                instant.elapsed()
            );
            assert_eq!(resized.faces, mesh.faces);
            assert_eq!(resized.skin, mesh.skin);
            total += cross;
        }
        assert_eq!(total, 0);
        assert!(target.outfits.is_empty() && target.clip.is_none());
        assert_eq!(target.visible_layers().len(), w.pieces.len());
        Ok(())
    }

    #[test]
    #[ignore = "Needs a fitted local garment with motion, fabric and another matching Full Body"]
    fn saved_garments_restore_fit_and_resize_on_another_character() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let other = std::env::var("ASSDRIP_QA_OTHER").map_err(invalid)?;
        let w = Wardrobe::open(&path)?;
        let p = &w.pieces[0];
        let source = p.scene.garment().unwrap();
        let mask = &p.edit().history.current.movement;
        assert!(w.clip.is_some() && mask.contains(&255));
        let stop = AtomicBool::new(false);
        let key = save(temp.path(), &w, request(p), &stop)?;
        let mut active = Wardrobe {
            profile: w.profile.clone(),
            ..Wardrobe::default()
        };
        wear(temp.path(), &mut active, &key, false, &stop)?;
        assert!(active.clip.is_none());
        let copy = &active.pieces[0];
        assert_eq!(copy.scene.garment().unwrap().positions, source.positions);
        assert_eq!(copy.scene.garment().unwrap().skin, source.skin);
        assert_eq!(&copy.edit().history.current.movement, mask);
        let (library, card) = library::lookup(&other)?;
        let mut target = Wardrobe::from_profile(catalog::reopen(&library, &card)?, card.name);
        let output = target.profile.as_ref().unwrap();
        assert_ne!(output.hash, w.profile.as_ref().unwrap().hash);
        let instant = std::time::Instant::now();
        wear(temp.path(), &mut target, &key, false, &stop)?;
        let time = instant.elapsed();
        let resized = target.pieces[0].scene.garment().unwrap();
        assert_ne!(resized.positions, source.positions);
        assert_eq!(resized.faces, source.faces);
        let body = &target.profile.as_ref().unwrap().body;
        let s = ad_geometry::Surface::build(body, &stop).map_err(author::failure)?;
        let cross = s
            .crossed_faces(resized, &stop)
            .map_err(author::failure)?
            .len();
        println!("Library try-on took {time:?}, {cross} crossing garment faces");
        assert!(resized.skin.bones > 0);
        assert_eq!(resized.skin, source.skin);
        assert_eq!(cross, 0);
        assert_eq!(&target.pieces[0].edit().history.current.movement, mask);
        wear(temp.path(), &mut target, &key, true, &stop)?;
        let raw = &target.pieces[1].edit().history.current;
        assert!(raw.solved.is_none() && raw.movement.is_empty());
        assert_eq!(target.profile.as_ref().unwrap().hash, other);
        assert_eq!(
            w.pieces[0].scene.garment().unwrap().positions,
            source.positions
        );
        Ok(())
    }
}
