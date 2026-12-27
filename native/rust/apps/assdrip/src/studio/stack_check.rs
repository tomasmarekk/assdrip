//! Strict triangle crossings on the same reference meshes as the combined
//! export. A face is counted once per obstacle. Masks never trim the body.
use super::*;
use ad_domain::kernel::fit::selection;
use ad_geometry::Surface;

pub(super) fn check(
    w: &Wardrobe,
    profile: &str,
    pieces: &[(String, u64)],
    stop: &AtomicBool,
    task: &TaskProgress,
) -> Result<Value> {
    let body = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Choose a body."))?;
    let visible = w.live_layers(pieces, None, true).map_err(invalid)?;
    if profile != body.hash {
        return Err(invalid(ad_domain::kernel::layout::STALE_OUTFIT));
    }
    task.begin("Preparing visible layers with spacing");
    let meshes = layering::outfit(w, &visible, stop)?;
    let mut plan = selection::Review::stack(meshes.len());
    let mut buffer = Vec::new();
    let failed = || author::failure(ad_geometry::Failure::InvalidInput);
    let mut contacts = Vec::new();
    task.begin("Checking body and layer crossings");
    while plan.first < meshes.len() {
        let first = plan.first;
        let inner = first.checked_sub(1);
        let obstacle = inner.map_or(&body.body, |i| meshes[i].as_ref());
        let surface = Surface::unsigned(obstacle, stop).map_err(author::failure)?;
        while plan.first == first {
            let outer = plan.outer;
            let mesh = meshes.get(outer).ok_or_else(failed)?;
            let hits = surface.crossed_faces(mesh, stop).map_err(author::failure)?;
            plan.inspect(&mesh.positions, &mesh.faces, &hits, None, &mut buffer, stop)
                .map_err(|e| author::failure(e.into()))?;
            if !hits.is_empty() {
                let marks = &buffer[..plan.written];
                contacts.push(json!({
                    "outer": outer, "inner": inner, "count": hits.len(), "marks": marks,
                }));
            }
            task.count.fetch_add(1, Ordering::Relaxed);
        }
    }
    ad_geometry::check(stop).map_err(author::failure)?;
    Ok(json!({
        "profile": profile, "pieces": pieces, "checks":plan.checks, "contacts": contacts,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_project::edit::Layering;

    fn setup() -> Result<Wardrobe> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = ad_interchange::load_profile(&dir.join("profile.json"))?;
        let mut w = Wardrobe::from_profile(profile, "Layers".into());
        for shift in [0., 1., 0.036, -0.035] {
            let scene = Scene::import(&dir.join("vest.obj"), w.profile.clone())?;
            w.add(scene)?;
            let p = w.pieces.last().unwrap();
            let (id, rev) = (p.id.clone(), p.edit().history.revision.0);
            accessory::rigid(
                &mut w,
                &id,
                rev,
                "hinge",
                Placement {
                    translation_mm: [shift * 1000., 0., 0.],
                    ..Default::default()
                },
                &AtomicBool::new(false),
            )?;
        }
        w.pieces[3].visible = false;
        w.add(Scene::import(&dir.join("vest.obj"), w.profile.clone())?)?;
        w.dirty = false;
        Ok(w)
    }

    fn order(w: &Wardrobe) -> Vec<(String, u64)> {
        w.pieces[..3]
            .iter()
            .map(|p| (p.id.clone(), p.edit().history.revision.0))
            .collect()
    }

    #[test]
    fn outfit_check_and_setup_preview_have_distinct_revision_bound_selections() -> Result<()> {
        let mut w = setup()?;
        let expected = order(&w);
        let id = w.pieces[4].id.clone();
        let mut setup = expected.clone();
        setup.push((id.clone(), w.pieces[4].edit().history.revision.0));
        assert_eq!(
            w.live_layers(&setup, Some(&id), false),
            Ok(vec![0, 1, 2, 4])
        );
        assert_eq!(w.live_layers(&expected, None, true), Ok(vec![0, 1, 2]));
        setup[3].1 += 1;
        assert_eq!(
            w.live_layers(&setup, Some(&id), false),
            Err("The wardrobe changed before preview.")
        );
        for p in &mut w.pieces {
            p.visible = false;
        }
        assert_eq!(w.live_layers(&[], None, false), Ok(vec![]));
        assert_eq!(
            w.live_layers(&expected, None, true),
            Err("Show a fitted layer to check the outfit.")
        );
        Ok(())
    }

    #[test]
    fn checks_full_body_and_non_adjacent_layers_without_editing_them() -> Result<()> {
        let mut w = setup()?;
        let profile = w.profile.as_ref().unwrap();
        let hash = profile.hash.clone();
        let body = &profile.body;
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let request = order(&w);
        let outer = w.pieces[2].scene.garment().unwrap().clone();
        let count = |other| {
            Surface::unsigned(other, &stop)
                .unwrap()
                .crossed_faces(&outer, &stop)
                .unwrap()
                .len()
        };
        let body_hits = count(body);
        let inner_hits = count(w.pieces[0].scene.garment().unwrap());
        assert!(body_hits > 0 && inner_hits > 0);
        let mask = vec![[0, 0, 0]];
        w.pieces[2]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .body_mask
            .clone_from(&mask);
        let report = check(&w, &hash, &request, &stop, &task)?;
        assert_eq!(report["checks"], 6);
        assert_eq!(task.count.load(Ordering::Relaxed), 6);
        let contacts = report["contacts"].as_array().unwrap();
        assert_eq!(contacts.len(), 2);
        assert_eq!(contacts[0]["outer"], 2);
        assert_eq!(contacts[0]["inner"], Value::Null);
        assert_eq!(contacts[0]["count"], body_hits);
        assert_eq!(contacts[1]["outer"], 2);
        assert_eq!(contacts[1]["inner"], 0);
        assert_eq!(contacts[1]["count"], inner_hits);
        assert!(!contacts[1]["marks"].as_array().unwrap().is_empty());
        assert_eq!(w.pieces[2].edit().history.current.body_mask, mask);
        assert_eq!(w.pieces[2].scene.garment(), Some(&outer));
        assert!(!w.dirty);
        assert_eq!(request, order(&w));
        Ok(())
    }

    #[test]
    fn spacing_precedes_check_and_stale_or_cancelled_checks_never_report_success() -> Result<()> {
        let mut w = setup()?;
        let hash = w.profile.as_ref().unwrap().hash.clone();
        let previous = order(&w);
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let (id, rev) = previous[2].clone();
        layering::apply(&mut w, &id, rev, Layering::default())?;
        assert!(check(&w, &hash, &previous, &stop, &task).is_err());
        let request = order(&w);
        let spaced = layering::outfit(&w, &[0, 1, 2], &stop)?;
        assert_ne!(
            spaced[2].positions,
            w.pieces[2].scene.garment().unwrap().positions
        );
        let surface = Surface::unsigned(&spaced[0], &stop).unwrap();
        let hits = surface.crossed_faces(&spaced[2], &stop).unwrap();
        let result = check(&w, &hash, &request, &stop, &task)?;
        let row = result["contacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["inner"] == 0 && r["outer"] == 2);
        assert_eq!(
            row.map_or(0, |r| r["count"].as_u64().unwrap() as usize),
            hits.len()
        );
        if let Some(row) = row {
            let face = &spaced[2].faces[hits[0].0 as usize];
            assert_eq!(
                row["marks"][0],
                json!(
                    face.vertices
                        .map(|v| spaced[2].positions[v.0 as usize].to_array())
                )
            );
        }
        assert!(check(&w, "different", &request, &stop, &task).is_err());
        assert!(check(&w, &hash, &request, &AtomicBool::new(true), &task).is_err());
        w.pieces.swap(0, 1);
        assert!(check(&w, &hash, &request, &stop, &task).is_err());
        w.pieces.swap(0, 1);
        w.pieces[0].visible = false;
        assert!(check(&w, &hash, &request, &stop, &task).is_err());
        Ok(())
    }
}
