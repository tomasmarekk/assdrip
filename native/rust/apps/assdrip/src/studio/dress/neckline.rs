//! Separate a free collar from a pair of narrow, over-the-shoulder
//! straps. Never identify parts by their names, materials or vertex IDs.
use super::*;

use ad_domain::kernel::neckline::{Action, Panels, Phase, Placement, Solver};
mod trim;
pub(crate) use trim::move_hardware;

pub(super) struct Guides(Panels);

impl Guides {
    pub(super) fn find(mesh: &Mesh) -> Result<Option<Self>> {
        Self::detect(mesh, false)
    }

    fn detect(mesh: &Mesh, editing: bool) -> Result<Option<Self>> {
        Panels::classify(&mesh.positions, &mesh.faces, editing)
            .map(|found| found.map(Self))
            .map_err(dress_error)
    }

    pub(super) fn apply(
        &self,
        env: &Envelope,
        mesh: &Mesh,
        points: &mut [DVec3],
        profile: &Profile,
        offset: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
        let solver = Solver {
            skin: skin.query_index(),
            stop,
        };
        let mut next = points.to_vec();
        let mut safe = Vec::new();
        let mut state = Placement::new(&env.lattice.body, &mesh.positions, points, offset);
        let mut crossing = false;
        loop {
            match solver
                .fit(&self.0, &mut state, crossing, &mut next)
                .map_err(dress_error)?
            {
                Action::Probe => (),
                Action::Trim => {
                    // Only a collision-free placement needs a fallback copy.
                    safe.clone_from(&next);
                    self.trim(&mesh.positions, &mut next, env, &skin, stop)?;
                }
                Action::Accept => {
                    points.copy_from_slice(&next);
                    return Ok(());
                }
                Action::Untrimmed if safe.len() == points.len() => {
                    points.copy_from_slice(&safe);
                    return Ok(());
                }
                Action::Untrimmed => return Err(dress_error(Fault::Kernel)),
                Action::Retain => return Ok(()),
                Action::Blocked => {
                    return Err(invalid(
                        "That spacing cuts into the body. Try a smaller adjustment.",
                    ));
                }
            }
            crossing = !skin
                .crossed_faces_at(mesh, &next, stop)
                .map_err(author::failure)?
                .is_empty();
        }
    }
}

#[cfg(test)]
pub(crate) fn available(source: &Mesh) -> bool {
    use ad_domain::kernel::footwear::{Partition, partition};
    let mut layer = ad_domain::kernel::footwear::DraftLayer::default();
    partition(
        source,
        Partition::Available,
        std::iter::empty(),
        std::slice::from_mut(&mut layer),
    )
    .unwrap();
    let detected = layer.neckline == 1;
    assert_eq!(
        detected,
        matches!(Guides::detect(source, true), Ok(Some(_)))
    );
    detected
}

// Replace whole islands from the immutable import. Repeating an offset must
// not keep pulling the hardware or change the edited bodice and skirt.
pub(crate) fn refit(
    profile: &Profile,
    source: &Mesh,
    mesh: &mut Mesh,
    layout: &ad_project::edit::Layout,
    spacing_mm: f64,
    stop: &AtomicBool,
) -> Result<String> {
    if !(-8.0..=12.0).contains(&spacing_mm)
        || mesh.skin.bones == 0
        || mesh.positions.len() != source.positions.len()
    {
        return Err(invalid(
            "Fit a dress first and choose an offset from −8 to +12 mm.",
        ));
    }
    let guides = Guides::find(source)?
        .ok_or_else(|| invalid("No separate collar and shoulder straps found."))?;
    let env = Envelope::new(profile, stop)?;
    let gap = layout.gap_mm / 1000.;
    let mut fitted = base_fit(&env, profile, source, true, gap, 0.226, stop)?;
    guides.apply(&env, source, &mut fitted, profile, spacing_mm * 0.001, stop)?;
    // The edit borrows a snapshot of all protections. Blood retains them
    // while refining the selection and checking attachment-only changes.
    let mut changed = vec![0u8; mesh.positions.len()];
    let mut mark = |i: usize, bit| -> Result<()> {
        *changed
            .get_mut(i)
            .ok_or_else(|| dress_error(Fault::Kernel))? |= bit;
        Ok(())
    };
    for &i in &layout.frozen {
        mark(i, 2)?;
    }
    for &(i, _, _) in &layout.weight_locks {
        mark(i, 8)?;
    }
    for &(i, j) in &layout.lining {
        mark(i, 16)?;
        mark(j, 16)?;
    }
    for (flag, &value) in changed.iter_mut().zip(layout.movement.iter()) {
        *flag |= u8::from(value != 0) << 2;
    }
    let rebind = |positions: &[DVec3], edit: &mut [u8]| -> Result<(Skin, usize)> {
        let samples = guides.samples(&source.positions, positions, stop)?;
        let mut skin = sample_weights(profile, &env, &samples, stop)?;
        let count = guides
            .0
            .refit(&source.positions, mesh, Phase::Bind(&mut skin), edit)
            .map_err(dress_error)?
            .ok_or_else(|| dress_error(Fault::Kernel))?;
        Ok((skin, count))
    };
    if guides
        .0
        .refit(
            &source.positions,
            mesh,
            Phase::Select(&mut fitted),
            &mut changed,
        )
        .map_err(dress_error)?
        .is_none()
    {
        let (skin, count) = rebind(&mesh.positions, &mut changed)?;
        mesh.skin = skin;
        return Ok(format!(
            "Updated collar and pendant weights on {count} points. Shape and fabric map unchanged."
        ));
    }
    let locked = changed
        .iter()
        .map(|&edit| edit & 1 == 0)
        .collect::<Vec<_>>();
    if !contour::guard_trim(mesh, &mut fitted, Some(&locked), stop)? {
        return Err(invalid(
            "This spacing would introduce a fold. Try another offset.",
        ));
    }
    drop(locked);
    let count = guides
        .0
        .refit(
            &source.positions,
            mesh,
            Phase::Guarded(&mut fitted),
            &mut changed,
        )
        .map_err(dress_error)?
        .ok_or_else(|| dress_error(Fault::Kernel))?;
    let mut scan = Scanner::new(&profile.body, mesh, gap, stop).map_err(author::failure)?;
    let before = scan
        .measure_borrowed(&mesh.positions, stop)
        .map_err(author::failure)?;
    let after = scan
        .measure_borrowed(&fitted, stop)
        .map_err(author::failure)?;
    use ad_geometry::contact::{Adjustment, Decision};
    let moved = crossing_mask(&changed);
    let edit = Adjustment::Neckline(&mesh.faces, scan.crossing_faces(), &moved);
    if after.assess(&before, edit).map_err(author::failure)? == Decision::Reject {
        return Err(invalid(
            "This spacing intersects the body. The previous fit is unchanged.",
        ));
    }
    let (skin, weighted) = rebind(&fitted, &mut changed)?;
    mesh.positions = fitted;
    mesh.skin = skin;
    Ok(format!(
        "Neckline refitted · {count} points moved, {weighted} weights updated. Check the straps in motion.\nBody crossings {} to {} · self-intersections {} to {}.",
        before.crossings, after.crossings, before.cloth_pairs, after.cloth_pairs
    ))
}

// The crossing audit treats every nonzero byte as a move. Protection
// flags must survive for the attachment pass, but cannot enter the audit.
fn crossing_mask(edits: &[u8]) -> Vec<u8> {
    edits.iter().map(|flags| flags & 1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::Face;

    #[test]
    fn protected_but_stationary_points_do_not_block_remote_crossings() {
        let flags = [2, 1, 4, 8, 16, 0, 3, 5, 9, 17, 30, 31];
        assert_eq!(crossing_mask(&flags), [0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 0, 1]);
    }

    #[test]
    fn only_a_detached_collar_and_paired_straps_get_independent_guides() {
        let mut mesh = Mesh {
            positions: [
                [-0.45, 0., 0.35],
                [0.45, 0., -0.35],
                [0., 0.83, 0.12],
                [-0.06, 1., -0.06],
                [0.06, 1., 0.06],
                [0., 0.87, 0.08],
                [0.12, 0.79, 0.10],
                [0.10, 0.93, 0.],
                [0.12, 0.80, -0.10],
                [-0.12, 0.79, 0.10],
                [-0.10, 0.93, 0.],
                [-0.12, 0.80, -0.10],
            ]
            .map(DVec3::from_array)
            .to_vec(),
            faces: (0..4)
                .map(|k| Face {
                    vertices: [3 * k, 3 * k + 1, 3 * k + 2].map(VertexId),
                    slot: 0,
                })
                .collect(),
            corners: vec![],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        for p in &mut mesh.positions {
            *p = *p * 0.78 + DVec3::new(0.27, 0.34, -0.1);
        }
        assert!(available(&mesh));
        let g = Guides::find(&mesh).unwrap().unwrap();
        assert_eq!(g.0.plan.ends[0], 3);
        assert_eq!(g.0.upper.len(), 9);
        assert!(g.0.upper.iter().all(|i| *i >= 3));
        mesh.faces.pop();
        assert!(Guides::find(&mesh).unwrap().is_none());
        assert!(!available(&mesh));
        mesh.faces.push(Face {
            vertices: [9, 10, 11].map(VertexId),
            slot: 0,
        });
        mesh.faces.push(Face {
            vertices: [2, 3, 4].map(VertexId),
            slot: 0,
        });
        assert!(!available(&mesh));
        mesh.faces[0].vertices[0] = VertexId(mesh.positions.len() as u32);
        assert!(Guides::find(&mesh).is_err());
    }
}
