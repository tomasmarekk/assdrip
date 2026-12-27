//! Multi-pass weight smoothing using the same update as the manual brush.
use super::*;
use ad_domain::{
    Mesh,
    kernel::weights::{Audit, PreparedLocks, Selection},
};
use ad_interchange::{Clip, Profile};
use ad_project::edit::Layout;
use std::{ops::Range, sync::atomic::AtomicBool};

fn scan(
    mesh: &Mesh,
    profile: &Profile,
    clip: &Clip,
    gap_mm: f64,
    stop: &AtomicBool,
    before: Option<&Audit>,
) -> Result<(Audit, Vec<u8>, bool)> {
    if clip.profile_hash != profile.hash || clip.samples.frames() == 0 {
        return Err(Error::new("AD_SKIN", "Attach a matching clip."));
    }
    let mut scanner = ad_geometry::contact::Scanner::new(&profile.body, mesh, gap_mm / 1000., stop)
        .map_err(author::failure)?;
    let mut audit = Audit::default();
    let mut seeds = if before.is_none() {
        vec![0; mesh.positions.len()]
    } else {
        Vec::new()
    };
    let mut accepted = false;
    for i in 0..clip.samples.frames() {
        let pose = clip
            .samples
            .frame(i)
            .ok_or_else(|| Error::new("AD_SKIN", "Incomplete motion"))?;
        let report = scanner
            .sample(&profile.rig, pose, stop)
            .map_err(author::failure)?;
        let frame = Audit {
            folds: report.cloth_pairs,
            crossings: report.crossings,
            depth: report.depth_mm,
            stretch: report.stretch,
            unknown: report.unknown,
        };
        let marks = before.is_none().then(|| {
            (
                seeds.as_mut_slice(),
                scanner.folded_vertices(),
                scanner.stretched_vertices(),
            )
        });
        let last = before.filter(|_| i + 1 == clip.samples.frames());
        accepted = audit
            .observe(
                frame,
                ad_geometry::contact::Scanner::STRETCH_ALERT,
                marks,
                last,
            )
            .ok_or_else(|| author::failure(ad_geometry::Failure::InvalidInput))?;
    }
    Ok((audit, seeds, accepted))
}

pub fn propose(
    mesh: &mut Mesh,
    layout: &Layout,
    faces: Option<Range<usize>>,
    passes: u8,
    limit: usize,
    folds: Option<(&Profile, &Clip)>,
    stop: &AtomicBool,
) -> Result<(String, Option<usize>)> {
    let check = || ad_geometry::check(stop).map_err(author::failure);
    check()?;
    if mesh.skin.bones == 0 || !(1..=16).contains(&passes) {
        return Err(Error::new(
            "AD_SKIN",
            "Transfer weights first and select 1 to 16 passes.",
        ));
    }
    let count = mesh.positions.len();
    let invalid = || author::failure(ad_geometry::Failure::InvalidInput);
    let locks =
        PreparedLocks::new(&layout.weight_locks, count, mesh.skin.bones).ok_or_else(invalid)?;
    let range = faces.unwrap_or(0..mesh.faces.len());
    if range.is_empty() || range.end > mesh.faces.len() {
        return Err(Error::new("AD_SKIN", "Select a valid garment part."));
    }
    let (before, seeds) = if let Some((profile, clip)) = folds {
        let (audit, seeds, _) = scan(mesh, profile, clip, layout.gap_mm, stop, None)?;
        (Some((audit, profile, clip)), seeds)
    } else {
        (None, Vec::new())
    };
    let selection = Selection::new(
        count,
        &mesh.faces,
        range,
        &layout.frozen,
        locks,
        &seeds,
        0.65,
    )
    .ok_or_else(invalid)?;
    if before.is_some() && selection.factors().len() == 0 {
        return Err(Error::new(
            "AD_SKIN",
            "No editable folds or overstretched edges in the selected region.",
        ));
    }
    let (mut current, report) = selection
        .run(&mesh.skin, limit, passes, stop)
        .map_err(|why| match why {
            ad_domain::kernel::GeometryError::Cancelled => {
                author::failure(ad_geometry::Failure::Cancelled)
            }
            ad_domain::kernel::GeometryError::Invalid => invalid(),
        })?;
    let changed = report.changed;
    if changed == 0 {
        return Err(Error::new(
            "AD_SKIN",
            "No unlocked weights would change on this selection.",
        ));
    }
    let mut message = "Check motion after accepting.".to_string();
    if let Some((prev, profile, clip)) = before {
        let original = std::mem::replace(&mut mesh.skin, current);
        let result = scan(mesh, profile, clip, layout.gap_mm, stop, Some(&prev));
        current = std::mem::replace(&mut mesh.skin, original);
        let (next, _, accepted) = result?;
        message = format!(
            "{} · {} LBS frames\nSelf-pairs {} to {}\nBody crossings {} to {}\nPeak depth {:.3} to {:.3} mm\nStretch {:.2}× to {:.2}×\nUnknown {} to {}",
            clip.id.0,
            clip.samples.frames(),
            prev.folds,
            next.folds,
            prev.crossings,
            next.crossings,
            prev.depth,
            next.depth,
            prev.stretch,
            next.stretch,
            prev.unknown,
            next.unknown
        );
        if !accepted {
            return Err(Error::new(
                "AD_SKIN",
                format!("Pass rejected. Try fewer passes or paint weights locally.\n{message}"),
            ));
        }
    }
    check()?;
    mesh.skin = current;
    Ok((
        format!(
            "Smoothed {changed} points in {passes} passes. Largest weight change {:.4}. {message}",
            report.peak
        ),
        report.worst(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::VertexId;
    use author::{Operation, batch};
    use std::{collections::BTreeMap, sync::Arc};
    #[test]
    fn fewer_folds_cannot_hide_new_body_contacts_or_excess_stretch() {
        let before = Audit {
            folds: 5,
            stretch: 1.3,
            ..Default::default()
        };
        let compare = |frame| Audit::default().observe(frame, 1.5, None, Some(&before));
        for folds in [4, 5] {
            assert_eq!(
                compare(Audit {
                    folds,
                    stretch: 1.2,
                    ..Default::default()
                }),
                Some(true)
            );
        }
        assert_eq!(compare(before), Some(false));
        for bad in [
            Audit {
                folds: 6,
                stretch: 1.2,
                ..Default::default()
            },
            Audit {
                crossings: 1,
                ..Default::default()
            },
            Audit {
                depth: 0.01,
                ..Default::default()
            },
            Audit {
                unknown: 1,
                ..Default::default()
            },
            Audit {
                stretch: 1.31,
                ..Default::default()
            },
        ] {
            assert_eq!(compare(bad), Some(false));
        }
    }

    #[test]
    fn fold_influence_fades_and_stops_at_frozen_or_disconnected_vertices() {
        let faces = (0..8)
            .map(|k| ad_domain::Face {
                vertices: [VertexId(k), VertexId(k + 1), VertexId(k + 10)],
                slot: 0,
            })
            .collect::<Vec<_>>();
        let mut seeds = [0; 20];
        seeds[0] = 1;
        let region = |frozen| {
            Selection::new(
                20,
                &faces,
                0..faces.len(),
                &frozen,
                PreparedLocks::default(),
                &seeds,
                1.,
            )
            .unwrap()
            .factors()
            .collect::<BTreeMap<_, _>>()
        };
        let all = region(Default::default());
        assert_eq!((all[&3], all[&6]), (1., 0.25));
        assert!(!all.contains_key(&7) && !all.contains_key(&19));
        let blocked = region([3].into());
        assert!(blocked.contains_key(&2) && !blocked.contains_key(&4));
    }
    #[test]
    fn smoothing_is_one_edit_and_preserves_locks_frozen_points_and_other_panels() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let clip = ad_interchange::load_clip(&root.join("hinge.json"), &p)?;
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        batch(
            &mut scene,
            Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let original = scene.garment().unwrap().clone();
        let layout = &mut scene.edit.as_mut().unwrap().history.current;
        layout.frozen.insert(0);
        let locked = original.skin.at(VertexId(1)).unwrap()[0];
        layout.weight_locks.push((1, locked.bone.0, locked.weight));
        let mut partial = original.clone();
        let stop = AtomicBool::new(false);
        propose(&mut partial, layout, Some(0..32), 4, 8, None, &stop)?;
        for v in original.faces[32..].iter().flat_map(|f| f.vertices) {
            assert_eq!(partial.skin.at(v), original.skin.at(v));
        }
        let mut aborted = original.clone();
        assert!(
            propose(
                &mut aborted,
                layout,
                None,
                2,
                8,
                None,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(aborted, original);
        assert!(propose(&mut aborted, layout, None, 17, 8, None, &stop).is_err());
        // Locks precede the selected part. Both failures leave the original intact.
        layout.weight_locks.push((1, locked.bone.0, locked.weight));
        let bad = propose(&mut aborted, layout, Some(0..0), 2, 8, None, &stop).unwrap_err();
        assert_eq!((bad.code, bad.detail.as_str()), ("AD_FIT", "InvalidInput"));
        layout.weight_locks.pop();
        let bad = propose(&mut aborted, layout, Some(0..0), 2, 8, None, &stop).unwrap_err();
        assert_eq!(
            (bad.code, bad.detail.as_str()),
            ("AD_SKIN", "Select a valid garment part.")
        );
        assert_eq!(aborted, original);
        let mut mismatched = clip;
        mismatched.profile_hash = "another profile".to_string();
        assert!(
            propose(
                &mut aborted,
                layout,
                None,
                2,
                8,
                Some((&p, &mismatched)),
                &stop
            )
            .is_err()
        );
        assert_eq!(aborted, original);
        batch(
            &mut scene,
            Operation::Smooth {
                passes: 4,
                part: None,
                folds: None,
            },
        )?;
        let smoothed = scene.garment().unwrap();
        assert_eq!(smoothed.positions, original.positions);
        assert_ne!(smoothed.skin, original.skin);
        assert_eq!(smoothed.skin.at(VertexId(0)), original.skin.at(VertexId(0)));
        assert!(smoothed.skin.at(VertexId(1)).unwrap().contains(&locked));
        ad_interchange::validate_mesh(smoothed)?;
        scene.edit.as_mut().unwrap().history.undo();
        assert_eq!(scene.garment().unwrap(), &original);
        Ok(())
    }
}
