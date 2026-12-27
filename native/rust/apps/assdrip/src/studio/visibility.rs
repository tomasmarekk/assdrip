//! Skin visibility is stored on the garment in the native Full Body UV tile.
//! Always propose on unmasked geometry. Acceptance is a separate history edit.
use super::*;

pub(super) fn review(
    w: &Wardrobe,
    index: usize,
    automatic: bool,
    fitted: bool,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    use crate::mask;
    use ad_domain::kernel::mask as tile;
    let p = &w.pieces[index];
    let edit = p.edit();
    let layout = &edit.history.current;
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Choose a body."))?;
    let mut tile = mask::source(profile);
    let mesh = layout.solved.as_ref().map(|s| &s.0);
    let samples = w.clip.as_ref().map(|c| &c.samples);
    tile.input.frames = samples.map_or(0, |clip| clip.frames());
    tile.input.clip = samples.is_some().into();
    tile.input.weighted = mesh.is_some_and(|m| m.skin.bones != 0).into();
    tile.input.fitted = fitted.into();
    tile.input.automatic = automatic.into();
    let review = tile.review().map_err(mask::error)?;
    if !review.stage.is_empty() {
        task.begin(review.stage);
    }
    let scan = review.scan.map_err(invalid)?;
    let frames = scan.unwrap_or_default();
    let spans = if scan.is_none() {
        layout.body_mask.clone()
    } else {
        let mesh = mesh.ok_or_else(|| invalid("Missing fitted surface."))?;
        let body = &profile.body;
        // Both meshes are bound to this rig. Use the exact same palette
        // for the original body and garment for each requested pose.
        let poses = (0..frames).map(|i| {
            use ad_geometry::Failure::InvalidInput;
            ad_geometry::check(stop)?;
            let pose = samples.and_then(|clip| clip.frame(i)).ok_or(InvalidInput)?;
            let [points, cloth] = body
                .deform_frame(&profile.rig, pose, Some(mesh))
                .ok_or(InvalidInput)?;
            Ok((points, cloth))
        });
        // Imported alpha does not establish opacity. Studio still requires
        // material review before accepting a layer with that warning.
        let mut covered = vec![true; body.faces.len()];
        ad_geometry::coverage::covered_faces(
            body,
            mesh,
            &layout.movement,
            &mut covered,
            poses,
            stop,
            |n| task.count.store(n, Ordering::Relaxed),
        )
        .map_err(author::failure)?;
        tile::propose(tile.corners, &covered).map_err(mask::error)?
    };
    ad_geometry::check(stop).map_err(author::failure)?;
    Ok(
        json!({"id":p.id,"revision":edit.history.revision.0,"spans":spans,"frames":frames,"fitted":fitted}),
    )
}

pub(super) fn apply(
    w: &mut Wardrobe,
    index: usize,
    revision: u64,
    spans: Vec<[u16; 3]>,
) -> Result<()> {
    let p = &mut w.pieces[index];
    let edit = p.edit();
    let capture = w.profile.as_deref().map(crate::mask::source);
    if edit
        .history
        .plan_mask(edit.draft.parts.len(), p.visible, revision, &spans, capture)
        .map_err(|(code, detail)| Error::new(code, detail))?
    {
        p.history_mut()
            .replace_map(|v| &mut v.body_mask, spans)
            .map_err(invalid)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_edits_use_the_selected_layer_and_only_publish_valid_changes() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
        let mut ws = Workspace::default();
        for _ in 0..2 {
            ws.wardrobe
                .add(Scene::import(&root.join("import/panel.obj"), None)?)?;
        }
        let id = ws.wardrobe.pieces[1].id.clone();
        let rev = ws.wardrobe.pieces[1].edit().history.revision.0;
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let inspect = |automatic, fitted| Action::ReviewMask {
            id: id.clone(),
            automatic,
            fitted,
        };
        let edit = |revision, spans| Action::ApplyMask {
            id: id.clone(),
            revision,
            spans,
        };
        let run = |ws: &mut Workspace, command| ws.apply(command, &stop, &task);
        ws.wardrobe.pieces[1].visible = false;
        assert_eq!(
            run(&mut ws, inspect(true, true)).unwrap_err().detail,
            "Show this layer first."
        );
        ws.wardrobe.pieces[1].visible = true;
        assert_eq!(
            run(&mut ws, inspect(true, false)).unwrap_err().detail,
            "Choose a body."
        );
        let mut profile = ad_interchange::load_profile(&root.join("fixed/data/profile.json"))?;
        // Synthetic UVs for the local mask editor only.
        profile.meta["origin"] = "ue".into();
        profile.meta["source_mesh"] = "/Game/Test_FullBody.Test".into();
        profile.body.uv_sets = 1;
        for (i, face) in profile.body.corners.chunks_exact_mut(3).enumerate() {
            for c in face {
                c.uv[0] = glam::Vec2::new(
                    match i {
                        0 => 1.2,
                        1 => 0.2,
                        _ => 1.8,
                    },
                    0.2,
                );
            }
        }
        ws.wardrobe.profile = Some(Arc::new(profile));
        ws.wardrobe.pieces.swap(0, 1);
        ws.wardrobe.dirty = false;
        assert_eq!(
            run(&mut ws, inspect(true, false)).unwrap_err().detail,
            "Choose a motion to check coverage across the clip, or paint manually."
        );
        assert_eq!(
            run(&mut ws, inspect(true, true)).unwrap_err().detail,
            "Fit and weight this garment first."
        );
        assert_eq!(
            *task.stage.lock().unwrap(),
            "Checking fitted panels and openings"
        );
        assert!(run(&mut ws, edit(rev, vec![[1024, 0, 1]])).is_err());
        assert!(!ws.wardrobe.dirty);
        let spans = vec![[204, 200, 215]];
        run(&mut ws, edit(rev, spans.clone()))?;
        assert!(ws.wardrobe.dirty);
        assert!(
            ws.wardrobe.pieces[1]
                .edit()
                .history
                .current
                .body_mask
                .is_empty()
        );
        ws.wardrobe.dirty = false;
        let report = run(&mut ws, inspect(false, false))?;
        assert_eq!(report["result"]["spans"], json!(spans));
        assert_eq!(report["result"]["revision"], rev + 1);
        assert!(run(&mut ws, edit(rev, vec![])).is_err());
        // A no-op still belongs to the active body. A stale revision must
        // take precedence, and neither rejection may touch undo or dirty.
        let body = ws.wardrobe.profile.take();
        let stale = run(&mut ws, edit(rev, spans.clone())).unwrap_err();
        assert_eq!(stale.detail, "Layer changed. Reopen body visibility.");
        let missing = run(&mut ws, edit(rev + 1, spans.clone())).unwrap_err();
        assert_eq!(
            (missing.code, missing.detail.as_str()),
            ("AD_STUDIO", "Choose a body.")
        );
        ws.wardrobe.profile = body;
        let missed = run(&mut ws, edit(rev + 1, vec![[0, 0, 1]])).unwrap_err();
        assert_eq!(missed.code, "AD_MASK");
        assert_eq!(
            missed.detail,
            "Mask must hide part of the body and leave part visible."
        );
        run(&mut ws, edit(rev + 1, spans))?;
        assert!(!ws.wardrobe.dirty);
        run(&mut ws, Action::History { id, redo: false })?;
        assert!(
            ws.wardrobe.pieces[0]
                .edit()
                .history
                .current
                .body_mask
                .is_empty()
        );
        Ok(())
    }

    #[test]
    #[ignore = "Needs one close-fitting piece on a Full Body profile"]
    fn fitted_mask_round_trip() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let mut w = Wardrobe::open(&path)?;
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let indices = w.visible_layers();
        assert_eq!(indices.len(), 1);
        let index = indices[0];
        let piece = &w.pieces[index];
        let revision = piece.edit().history.revision.0;
        let before = piece.edit().history.current.clone();
        let draft = review(&w, index, true, true, &stop, &task)?;
        assert_eq!(draft["frames"], 0);
        assert_eq!(draft["fitted"], true);
        assert_eq!(w.pieces[index].edit().history.current, before);
        let spans: Vec<[u16; 3]> = serde_json::from_value(draft["spans"].clone()).unwrap();
        assert!(!spans.is_empty());
        apply(&mut w, index, revision, spans.clone())?;
        let temp = tempfile::tempdir()?;
        let dest = std::env::var_os("ASSDRIP_QA_VISIBILITY")
            .map(PathBuf::from)
            .unwrap_or_else(|| temp.path().join("mask"));
        let saved = w.save(Some(&dest), &stop)?;
        let again = Wardrobe::open(&saved)?;
        let after = &again.pieces[index].edit().history.current;
        assert_eq!(after.body_mask, spans);
        assert_eq!(
            again.pieces[index].scene.garment().unwrap().skin,
            w.pieces[index].scene.garment().unwrap().skin
        );
        Ok(())
    }

    #[test]
    #[ignore = "Needs a fitted local wardrobe with a captured motion"]
    fn propose_confirm_undo_and_reopen_coverage() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let mut w = Wardrobe::open(&path)?;
        let task = TaskProgress::default();
        let stop = AtomicBool::new(false);
        let frames = w.clip.as_ref().unwrap().samples.frames();
        assert!(frames > 1);
        for i in 0..w.pieces.len() {
            w.pieces[i].visible = true;
            let p = &w.pieces[i];
            let rev = p.edit().history.revision.0;
            let id = p.id.clone();
            let original = p.edit().history.current.clone();
            let started = std::time::Instant::now();
            let review = review(&w, i, true, false, &stop, &task)?;
            let spans: Vec<[u16; 3]> = serde_json::from_value(review["spans"].clone()).unwrap();
            if let Some(dir) = std::env::var_os("ASSDRIP_QA_VISIBILITY") {
                use std::io::Write;
                let path = PathBuf::from(dir);
                std::fs::create_dir_all(&path)?;
                let write = |name: &str, data: &[u8]| {
                    std::fs::File::create_new(path.join(name))?.write_all(data)
                };
                write(&format!("mask-{i}.json"), review.to_string().as_bytes())?;
                if i == 0 {
                    write("body.bin", &payload(&w, "body", None)?)?;
                }
            }
            let black: usize = spans.iter().map(|&[_, a, b]| (b - a) as usize).sum();
            println!(
                "{}: {frames} frames, {black} pixels, {:?}.",
                p.name,
                started.elapsed()
            );
            assert!(black > 0 && black < 1024 * 1024);
            assert_eq!(task.count.load(Ordering::Relaxed), frames);
            assert_eq!(review["frames"], frames);
            assert_eq!(p.edit().history.current, original);
            assert!(apply(&mut w, i, rev + 1, spans.clone()).is_err());
            assert!(apply(&mut w, i, rev, vec![[1024, 1, 3]]).is_err());
            apply(&mut w, i, rev, spans.clone())?;
            assert_eq!(
                payload(&w, &format!("mask:{id}"), None)?,
                bytemuck::cast_slice::<_, u8>(&spans)
            );
            let h = &mut w.pieces[i].scene.edit.as_mut().unwrap().history;
            assert!(h.can_undo_mask());
            h.undo();
            assert_eq!(h.current, original);
            h.redo();
            assert_eq!(h.current.body_mask, spans);
        }
        let tmp = tempfile::tempdir()?;
        let dir = std::env::var_os("ASSDRIP_QA_VISIBILITY")
            .map(PathBuf::from)
            .unwrap_or_else(|| tmp.path().to_owned());
        let file = w.save(Some(&dir.join("mask")), &stop)?;
        let restored = Wardrobe::open(&file)?;
        for (a, b) in w.pieces.iter().zip(restored.pieces.iter()) {
            assert_eq!(
                a.edit().history.current.body_mask,
                b.edit().history.current.body_mask
            );
        }
        Ok(())
    }
}
