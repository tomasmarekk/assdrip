//! Skin visibility is stored on the garment in the native Full Body UV tile.
//! Always propose on unmasked geometry. Acceptance is a separate history edit.
use super::*;

pub(super) fn review(
    w: &Wardrobe,
    id: &str,
    automatic: bool,
    fitted: bool,
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    let p = w.get(id)?;
    if !p.visible {
        return Err(invalid("Show this layer first."));
    }
    let edit = p.edit();
    let layout = &edit.history.current;
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Choose a body."))?;
    crate::mask::check_tile(profile)?;
    let mut frames = 0;
    let fitted_mesh = || {
        layout
            .solved
            .as_ref()
            .filter(|s| s.0.skin.bones > 0)
            .map(|s| &s.0)
            .ok_or_else(|| invalid("Fit and weight this garment first."))
    };
    let spans = if fitted {
        task.begin("Checking fitted panels and openings");
        let covered = ad_geometry::coverage::fitted_faces(
            &profile.body,
            fitted_mesh()?,
            &layout.movement,
            stop,
        )
        .map_err(author::failure)?;
        crate::mask::proposed(profile, &covered)?
    } else if automatic {
        let clip = w.clip.as_ref().ok_or_else(|| {
            invalid("Choose a motion to check coverage across the clip, or paint manually.")
        })?;
        let mesh = fitted_mesh()?;
        // This proposal describes surface coverage only. Imported alpha
        // does not establish opacity. Studio requires a material review
        // before accepting a proposal for a layer with that warning.
        let body = &profile.body;
        let mut covered = vec![true; body.faces.len()];
        frames = clip.samples.frames();
        if frames == 0 {
            return Err(invalid("The current clip has no poses."));
        }
        task.begin(format!("Checking coverage across {frames} frames"));
        let poses = (0..frames).map(|i| {
            ad_geometry::check(stop)?;
            let pose = clip
                .samples
                .frame(i)
                .ok_or(ad_geometry::Failure::InvalidInput)?;
            let deform = |m: &ad_domain::Mesh| {
                m.deform(&profile.rig, pose)
                    .ok_or(ad_geometry::Failure::InvalidInput)
            };
            Ok((deform(body)?, deform(mesh)?))
        });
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
        crate::mask::proposed(profile, &covered)?
    } else {
        layout.body_mask.clone()
    };
    ad_geometry::check(stop).map_err(author::failure)?;
    Ok(
        json!({"id":id,"revision":edit.history.revision.0,"spans":spans,"frames":frames,"fitted":fitted}),
    )
}

pub(super) fn apply(w: &mut Wardrobe, id: &str, revision: u64, spans: Vec<[u16; 3]>) -> Result<()> {
    let p = w.get(id)?;
    let edit = p.edit();
    if !p.visible || edit.history.revision.0 != revision || edit.history.preview() {
        return Err(invalid("Layer changed. Reopen body visibility."));
    }
    let mut next = edit.history.current.clone();
    next.body_mask = spans;
    if !next.valid(edit.draft.parts.len()) {
        return Err(invalid("Invalid body mask."));
    }
    if !next.body_mask.is_empty() {
        crate::mask::encode(
            w.profile
                .as_ref()
                .ok_or_else(|| invalid("Choose a body."))?,
            &next.body_mask,
        )?;
    }
    if edit.history.current.body_mask != next.body_mask {
        let history = &mut w.get_mut(id)?.scene.edit.as_mut().unwrap().history;
        history.begin();
        history.current = next;
        history.commit();
        w.dirty = true;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let id = piece.id.clone();
        let revision = piece.edit().history.revision.0;
        let before = piece.edit().history.current.clone();
        let draft = review(&w, &id, true, true, &stop, &task)?;
        assert_eq!(draft["frames"], 0);
        assert_eq!(draft["fitted"], true);
        assert_eq!(w.pieces[index].edit().history.current, before);
        let spans: Vec<[u16; 3]> = serde_json::from_value(draft["spans"].clone()).unwrap();
        assert!(!spans.is_empty());
        apply(&mut w, &id, revision, spans.clone())?;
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
            let review = review(&w, &id, true, false, &stop, &task)?;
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
            assert!(apply(&mut w, &id, rev + 1, spans.clone()).is_err());
            assert!(apply(&mut w, &id, rev, vec![[1024, 1, 3]]).is_err());
            apply(&mut w, &id, rev, spans.clone())?;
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
