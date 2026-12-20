//! Multi-pass weight smoothing using the same update as the manual brush.
use super::*;
use ad_domain::{Mesh, VertexId};
use ad_geometry::brush::Patch;
use ad_interchange::{Clip, Profile};
use ad_motion::paint;
use ad_project::edit::Layout;
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    sync::atomic::AtomicBool,
};

#[derive(Default)]
struct Audit {
    folds: usize,
    crossings: usize,
    unknown: usize,
    depth: f64,
    stretch: f64,
    seeds: Vec<bool>,
}
impl Audit {
    fn improves(&self, prev: &Self) -> bool {
        (self.folds < prev.folds || self.stretch + 1e-6 < prev.stretch)
            && self.folds <= prev.folds
            && self.crossings <= prev.crossings
            && self.depth <= prev.depth + 1e-6
            && self.unknown <= prev.unknown
            && self.stretch <= prev.stretch + 1e-6
    }
}

fn scan(
    mesh: &Mesh,
    profile: &Profile,
    clip: &Clip,
    gap_mm: f64,
    stop: &AtomicBool,
) -> Result<Audit> {
    if clip.profile_hash != profile.hash || clip.samples.frames() == 0 {
        return Err(Error::new("AD_SKIN", "Attach a matching clip."));
    }
    let mut scanner = ad_geometry::contact::Scanner::new(&profile.body, mesh, gap_mm / 1000., stop)
        .map_err(author::failure)?;
    let mut audit = Audit {
        seeds: vec![false; mesh.positions.len()],
        ..Audit::default()
    };
    for i in 0..clip.samples.frames() {
        let pose = clip
            .samples
            .frame(i)
            .ok_or_else(|| Error::new("AD_SKIN", "Incomplete motion"))?;
        let report = scanner
            .sample(&profile.rig, pose, stop)
            .map_err(author::failure)?;
        audit.folds += report.cloth_pairs;
        audit.crossings += report.crossings;
        audit.depth = audit.depth.max(report.depth_mm);
        audit.stretch = audit.stretch.max(report.stretch);
        audit.unknown += report.unknown;
        if report.cloth_pairs > 0 {
            for (hit, &v) in audit.seeds.iter_mut().zip(scanner.folded_vertices()) {
                *hit |= v;
            }
        }
        if report.stretch > ad_geometry::contact::Scanner::STRETCH_ALERT {
            for (hit, &v) in audit.seeds.iter_mut().zip(scanner.stretched_vertices()) {
                *hit |= v;
            }
        }
    }
    Ok(audit)
}

// Use only edges of the active part. Never cross into an adjacent panel or
// propagate through a frozen point. Fade out over the last three rings.
fn near_folds(patch: &Patch, seeds: &[bool], factors: &mut BTreeMap<usize, f64>) {
    let mut distance = vec![usize::MAX; seeds.len()];
    let mut queue = VecDeque::new();
    for &i in factors.keys() {
        if seeds[i] {
            distance[i] = 0;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        if distance[i] >= 6 {
            continue;
        }
        for &j in patch.neighbors(i).unwrap_or_default() {
            if distance[j] == usize::MAX && factors.contains_key(&j) {
                distance[j] = distance[i] + 1;
                queue.push_back(j);
            }
        }
    }
    factors.retain(|&i, strength| {
        if distance[i] > 6 {
            return false;
        }
        *strength *= (7 - distance[i]).min(4) as f64 / 4.;
        true
    });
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
    let locks =
        paint::lock_table(&layout.weight_locks, count, mesh.skin.bones).map_err(author::failure)?;
    let range = faces.unwrap_or(0..mesh.faces.len());
    let selected = mesh
        .faces
        .get(range.clone())
        .filter(|f| !f.is_empty())
        .ok_or_else(|| Error::new("AD_SKIN", "Select a valid garment part."))?;
    let patch = Patch::new(selected, &mesh.positions);
    let mut factors = BTreeMap::new();
    for i in 0..count {
        if !layout.frozen.contains(&i) && patch.neighbors(i).is_some_and(|v| !v.is_empty()) {
            factors.insert(i, 0.65);
        }
    }
    // A vertex shared with an unselected panel cannot be changed independently.
    for face in mesh.faces[..range.start]
        .iter()
        .chain(&mesh.faces[range.end..])
    {
        for v in face.vertices {
            factors.remove(&(v.0 as usize));
        }
    }
    let before = if let Some((profile, clip)) = folds {
        let audit = scan(mesh, profile, clip, layout.gap_mm, stop)?;
        near_folds(&patch, &audit.seeds, &mut factors);
        if factors.is_empty() {
            return Err(Error::new(
                "AD_SKIN",
                "No editable folds or overstretched edges in the selected region.",
            ));
        }
        Some((audit, profile, clip))
    } else {
        None
    };
    let mut current = mesh.skin.clone();
    for _ in 0..passes {
        check()?;
        current =
            paint::smooth(&current, &patch, &locks, &factors, limit).map_err(author::failure)?;
    }
    check()?;
    let mut changed = 0;
    let mut worst = None;
    let mut peak = 0_f32;
    for &i in factors.keys() {
        let v = VertexId(i as u32);
        let old = mesh.skin.at(v).unwrap();
        let new = current.at(v).unwrap();
        if old != new {
            changed += 1;
            for w in old.iter().chain(new) {
                let weight = |row: &[ad_domain::Influence]| {
                    row.iter()
                        .find(|r| r.bone == w.bone)
                        .map_or(0., |r| r.weight)
                };
                let delta = (weight(old) - weight(new)).abs();
                if delta > peak {
                    peak = delta;
                    worst = Some(i);
                }
            }
        }
    }
    if changed == 0 {
        return Err(Error::new(
            "AD_SKIN",
            "No unlocked weights would change on this selection.",
        ));
    }
    let mut message = "Check motion after accepting.".to_string();
    if let Some((prev, profile, clip)) = before {
        let original = std::mem::replace(&mut mesh.skin, current);
        let result = scan(mesh, profile, clip, layout.gap_mm, stop);
        current = std::mem::replace(&mut mesh.skin, original);
        let next = result?;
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
        if !next.improves(&prev) {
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
            peak
        ),
        worst,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use author::{Operation, batch};
    use std::sync::Arc;
    #[test]
    fn fewer_folds_cannot_hide_new_body_contacts_or_excess_stretch() {
        let before = Audit {
            folds: 5,
            stretch: 1.3,
            ..Default::default()
        };
        assert!(
            Audit {
                folds: 4,
                stretch: 1.2,
                ..Default::default()
            }
            .improves(&before)
        );
        assert!(!before.improves(&before));
        assert!(
            Audit {
                folds: 5,
                stretch: 1.2,
                ..Default::default()
            }
            .improves(&before)
        );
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
            assert!(!bad.improves(&before));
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
        let patch = Patch::new(&faces, &[glam::DVec3::ZERO; 20]);
        let mut seeds = [false; 20];
        seeds[0] = true;
        let all: BTreeMap<_, _> = (0..20).map(|i| (i, 1.)).collect();
        let mut region = all.clone();
        near_folds(&patch, &seeds, &mut region);
        assert_eq!((region[&3], region[&6]), (1., 0.25));
        assert!(!region.contains_key(&7) && !region.contains_key(&19));
        let mut blocked = all;
        blocked.remove(&3);
        near_folds(&patch, &seeds, &mut blocked);
        assert!(blocked.contains_key(&2) && !blocked.contains_key(&4));
    }
    #[test]
    fn smoothing_is_one_edit_and_preserves_locks_frozen_points_and_other_panels() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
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
