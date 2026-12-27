//! Last contacts at narrow openings. A triangle can cut across a toe
//! while all of its corners clear the skin. Project the pressure of the
//! interior sample onto the three corners, then onto their shared lattice.
//! A bevel is protected in its short direction as well as along its edges.
use super::{AtomicBool, DVec3, Mesh, Result, Surface, author, sample_batches, stencil};
pub(in crate::studio) use ad_domain::kernel::panel::Support;
use ad_domain::kernel::pattern::Fault;
use ad_domain::{
    kernel::fit::selection,
    kernel::panel::{Limits, PanelPlan, Projection, Review, Stencil},
};

fn panel_error() -> ad_interchange::Error {
    crate::studio::invalid("Cannot evaluate panel contacts.")
}

fn panel_failure(fault: Fault) -> ad_interchange::Error {
    match fault {
        Fault::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        Fault::Kernel => panel_error(),
    }
}

pub(in crate::studio) fn scales(
    mesh: &Mesh,
    points: &[DVec3],
    sides: Option<&[bool]>,
    digits: bool,
    stop: &AtomicBool,
) -> Result<Option<[f64; 2]>> {
    PanelPlan::new(Support::Hand, 0)
        .material(mesh, points, sides, digits, stop)
        .map(|m| m.map(|m| m.scales))
        .map_err(panel_failure)
}

struct Grid {
    weights: Vec<Stencil>,
    links: Vec<[usize; 2]>,
    field: Vec<DVec3>,
    limits: Limits,
}
impl Grid {
    fn build(points: &[DVec3], pitch: f64, stop: &AtomicBool) -> Result<Option<Self>> {
        let mut nodes = ad_domain::kernel::contour::Nodes::new(points.len());
        let mut weights = Vec::with_capacity(points.len());
        for batch in points.chunks(1024) {
            weights.extend(stencil(batch, pitch, &mut nodes, stop)?);
            if nodes.len() > 160_000 {
                return Ok(None);
            }
        }
        let links = nodes.links(stop).map_err(super::field_error)?;
        Ok(Some(Self {
            weights,
            links,
            field: vec![DVec3::ZERO; nodes.len()],
            limits: Limits::default(),
        }))
    }
}

pub(in crate::studio) fn ease(
    mesh: &Mesh,
    skin: &Surface,
    points: &mut [DVec3],
    sides: Option<&[bool]>,
    support: Support,
    stop: &AtomicBool,
) -> Result<()> {
    ad_geometry::check(stop).map_err(author::failure)?;
    // Bound the extra work on scans. This targets residual contacts after
    // registration and does not replace the full collision report.
    if points.len() > 350_000 || mesh.faces.len() > 500_000 {
        return Ok(());
    }
    let mut scan = skin.track_crossings(mesh);
    let initial = scan(points, stop).map_err(author::failure)?;
    if initial.is_empty() || initial.len() > 4096 {
        return Ok(());
    }
    let Some(mut plan) = PanelPlan::new(support, initial.len())
        .material(mesh, points, sides, false, stop)
        .map_err(panel_failure)?
    else {
        return Ok(());
    };
    let Some(mut grid) = Grid::build(points, plan.pitch, stop)? else {
        return Ok(());
    };
    let mut pending;
    let mut hits = initial.as_slice();
    let index = skin.query_index();
    let samples = plan.samples(&index, points, stop).map_err(panel_failure)?;
    let mut trial = points.to_vec();
    let mut accepted = None;
    let mut remaining = usize::MAX;
    while !plan.done() {
        let data = Projection {
            skin: &index,
            source: &mesh.positions,
            base: points,
            faces: &mesh.faces,
            sides: sides.unwrap_or_default(),
            weights: &grid.weights,
            links: &grid.links,
            anchors: &samples,
            cuts: hits,
        };
        let result = grid.limits.project(
            data,
            &mut plan,
            &mut grid.field,
            &mut trial,
            stop,
            &mut remaining,
        );
        // A cancellation during an unsuccessful strain refresh has
        // precedence over rejection or a storage failure on that page.
        if plan.protecting() {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if !result.map_err(panel_failure)? {
            return Ok(());
        }
        pending = scan(&trial, stop).map_err(author::failure)?;
        hits = &pending;
        // Blood owns the review. Only signed distance queries fan out to
        // host workers, writing directly into one private, reusable buffer.
        let mut gaps = Vec::new();
        loop {
            let query = match plan
                .review(points, &trial, &mesh.faces, (&initial, hits), &gaps, stop)
                .map_err(panel_failure)?
            {
                Review::Decline => break,
                Review::Accept => {
                    accepted.get_or_insert_with(Vec::new).clone_from(&trial);
                    break;
                }
                Review::Original => &*points,
                Review::Candidate => trial.as_slice(),
            };
            sample_depth(&index, query, &mut gaps, stop)?;
        }
    }
    if let Some(accepted) = accepted {
        ad_geometry::check(stop).map_err(author::failure)?;
        points.copy_from_slice(&accepted);
    }
    Ok(())
}

fn sample_depth(
    index: &ad_domain::kernel::nearest::Index<'_>,
    query: &[DVec3],
    gaps: &mut Vec<f64>,
    stop: &AtomicBool,
) -> Result<()> {
    gaps.try_reserve_exact(query.len().saturating_sub(gaps.len()))
        .map_err(|_| panel_error())?;
    gaps.resize(query.len(), 0.);
    sample_batches(gaps, stop, |first, out| {
        selection::review(index, &query[first..first + out.len()], out)
            .then_some(())
            .ok_or_else(panel_error)
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::panel;
    use super::*;
    use ad_domain::kernel::panel::Weight;
    fn stable(
        mesh: &Mesh,
        base: &[DVec3],
        trial: &[DVec3],
        cuts: (&[ad_domain::FaceId], &[ad_domain::FaceId]),
        support: Support,
        stop: &AtomicBool,
    ) -> Result<bool> {
        PanelPlan::new(support, 1)
            .review(base, trial, &mesh.faces, cuts, &[], stop)
            .map(|r| r == Review::Original)
            .map_err(panel_failure)
    }
    #[test]
    fn toe_box_clears_a_ridge_between_clear_corners_without_opening_uv_seams() -> Result<()> {
        let body = panel(
            &[
                [-0.12, -0.15, -0.032],
                [0., -0.15, 0.002],
                [0.12, -0.15, -0.032],
                [-0.12, 0.15, -0.032],
                [0., 0.15, 0.002],
                [0.12, 0.15, -0.032],
            ],
            &[[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
        );
        let mesh = panel(
            &[
                [-0.02, -0.012, 0.],
                [0.02, -0.012, 0.],
                [-0.02, 0.012, 0.],
                [0.02, -0.012, 0.],
                [0.02, 0.012, 0.],
                [-0.02, 0.012, 0.],
                [0.09, 0., 0.01],
                [0.1, 0., 0.01],
                [0.09, 0.01, 0.01],
            ],
            &[[0, 1, 2], [3, 4, 5], [6, 7, 8]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 2);
        assert!(
            points
                .iter()
                .all(|&p| skin.nearest(p).gap(p).is_some_and(|g| g > 0.))
        );
        ease(&mesh, &skin, &mut points, None, Support::Foot, &stop)?;
        assert!(
            skin.crossed_faces_at(&mesh, &points, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(points[1], points[3]);
        assert_eq!(points[2], points[5]);
        assert_eq!(points[6..], mesh.positions[6..]);
        let clear = points.clone();
        ease(&mesh, &skin, &mut points, None, Support::Foot, &stop)?;
        assert_eq!(points, clear);
        Ok(())
    }

    #[test]
    fn knuckle_relief_moves_a_buried_point_and_can_be_cancelled() -> Result<()> {
        let body = panel(
            &[[-0.2, -0.2, 0.], [0.2, -0.2, 0.], [0., 0.2, 0.]],
            &[[0, 1, 2]],
        );
        let mesh = panel(
            &[
                [-0.006, 0., 0.001],
                [0.006, 0., 0.001],
                [0., 0.005, -0.0008],
            ],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert!(
            ease(
                &mesh,
                &skin,
                &mut points,
                None,
                Support::Hand,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(points, mesh.positions);
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 1);
        ease(&mesh, &skin, &mut points, None, Support::Hand, &stop)?;
        assert!(points.iter().all(|p| p.z > 0.));
        assert!(stable(
            &mesh,
            &mesh.positions,
            &points,
            (&[], &[]),
            Support::Hand,
            &stop
        )?);
        Ok(())
    }

    #[test]
    fn gradient_projection_protects_the_height_of_a_thin_bevel() -> Result<()> {
        let mesh = panel(
            &[[-0.010, 0., 0.], [0.010, 0., 0.], [0., 0.00002, 0.]],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let mut grid = Grid::build(&mesh.positions, 0.006, &stop)?.unwrap();
        let weight = grid.weights[2];
        for Weight(id, w) in weight {
            grid.field[id] += -DVec3::Y * 0.0002 * w;
        }
        let points = |grid: &Grid| {
            mesh.positions
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    p + grid.weights[i]
                        .iter()
                        .map(|&Weight(id, w)| grid.field[id] * w)
                        .sum::<DVec3>()
                })
                .collect::<Vec<_>>()
        };
        let safe = |grid: &Grid| {
            stable(
                &mesh,
                &mesh.positions,
                &points(grid),
                (&[], &[]),
                Support::Hand,
                &stop,
            )
        };
        assert!(!safe(&grid)?);
        let mut plan = PanelPlan::new(Support::Hand, 1);
        plan.scales = [1.; 2];
        let mut scratch = vec![DVec3::NAN; mesh.positions.len()];
        // Stop on either side of the first strain refresh. The unlinked
        // lattice is unchanged until the first protected projection.
        let skin = ad_domain::kernel::nearest::Index::default();
        for (budget, repaired) in [(15, false), (2, true)] {
            let data = Projection {
                skin: &skin,
                source: &mesh.positions,
                base: &mesh.positions,
                faces: &mesh.faces,
                sides: &[],
                weights: &grid.weights,
                links: &[],
                anchors: &[],
                cuts: &[],
            };
            let mut remaining = budget;
            assert_eq!(
                grid.limits.project(
                    data,
                    &mut plan,
                    &mut grid.field,
                    &mut scratch,
                    &stop,
                    &mut remaining
                ),
                Err(Fault::Cancelled)
            );
            assert_eq!(remaining, 0);
            assert_eq!(safe(&grid)?, repaired);
        }
        // Downward translation is strain free but cannot sink an outsole.
        let sunk = mesh
            .positions
            .iter()
            .map(|&p| p - DVec3::Y * 0.002)
            .collect::<Vec<_>>();
        assert!(!stable(
            &mesh,
            &mesh.positions,
            &sunk,
            (&[], &[]),
            Support::Foot,
            &stop
        )?);
        Ok(())
    }
}
