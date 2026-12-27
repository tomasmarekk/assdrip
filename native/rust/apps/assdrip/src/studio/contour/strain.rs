//! Bound registration outliers against the garment's own pattern. Source
//! coordinates may be in any units, so a uniform rescale is strain-free.
use super::*;
use ad_domain::kernel::GeometryError;
use ad_domain::kernel::pressure::{Load, Pressure, Scan};
use ad_domain::kernel::strain::{self, Links, Protection};
mod contact;

fn sweep_error(e: GeometryError) -> ad_interchange::Error {
    match e {
        GeometryError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        GeometryError::Invalid => strain_error(),
    }
}

fn strain_error() -> ad_interchange::Error {
    crate::studio::invalid("Cannot evaluate pattern strain.")
}

fn links<'a>(
    mesh: &Mesh,
    points: &[DVec3],
    slack: f64,
    seam: &'a [usize],
    stop: &AtomicBool,
) -> Result<Links<'a>> {
    let links = strain::build(&mesh.positions, points, seam, &mesh.faces, slack, || {
        !stop.load(std::sync::atomic::Ordering::Relaxed)
    });
    ad_geometry::check(stop).map_err(author::failure)?;
    links.ok_or_else(strain_error)
}

// Contact can pull a stitching detail many times its own length even if
// the surface moved less than a millimetre. Relax the final drape as well
// as the initial registration. Freeze only the neighbourhood of any new
// crossing, keeping useful changes on independent parts of the garment.
fn finish(
    skin: &Surface,
    mesh: &Mesh,
    points: &mut [DVec3],
    seam: &[usize],
    stop: &AtomicBool,
) -> Result<()> {
    let links = links(mesh, points, 0.00001, seam, stop)?;
    if !links.excessive {
        return Ok(());
    }
    let mut trial = points.to_vec();
    Pressure {
        body: skin.query_index(),
        corners: &[],
        mesh,
        start: points,
        load: Load::Relax(&links),
        stop,
    }
    .solve(
        &mut trial,
        &mut [],
        Vec::new(),
        |_| Err(strain_error()),
        sweep_error,
    )?;
    let mut scan = skin.track_crossings(mesh);
    links.finish(
        &mesh.faces,
        points,
        &mut trial,
        |p| scan(p, stop).map_err(author::failure),
        |p| keep_area(mesh, p, seam, stop),
        strain_error,
    )
}

pub(in crate::studio) fn limit(mesh: &Mesh, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
    let seam = seam_parents(&mesh.positions, stop)?;
    let links = links(mesh, points, 0.00035, &seam, stop)?;
    strain::sweep(
        &seam,
        points,
        &links.edges,
        16,
        Some(Protection::Area(mesh)),
        stop,
    )
    .map_err(sweep_error)
}

fn keep_area(mesh: &Mesh, points: &mut [DVec3], seam: &[usize], stop: &AtomicBool) -> Result<()> {
    strain::sweep(seam, points, &[], 0, Some(Protection::Area(mesh)), stop).map_err(sweep_error)
}

// A triangle can cut through a knee with all three corners outside. Constrain
// the actual intersecting planes, including small contacts missed by samples.
// Preserve the best complete mesh across passes. Deeply blocked openings
// remain reportable instead of being forced apart.
pub(in crate::studio) fn resolve(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    resolve_stage(body, mesh, points, Stage::Final, stop)
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::studio) enum Stage {
    BeforeRefinement,
    Final,
}

pub(in crate::studio) fn resolve_stage(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut [DVec3],
    stage: Stage,
    stop: &AtomicBool,
) -> Result<()> {
    let seam = seam_parents(&mesh.positions, stop)?;
    keep_area(mesh, points, &seam, stop)?;
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    let mut scan = skin.track_crossings(mesh);
    let crossed = scan(points, stop).map_err(author::failure)?;
    if crossed.is_empty() {
        drop(scan);
        return finish(&skin, mesh, points, &seam, stop);
    }
    let links = links(mesh, points, 0.00035, &seam, stop)?;
    let best = {
        let start = points.to_vec();
        let mut trial = start.clone();
        Pressure {
            body: skin.query_index(),
            corners: &body.corners,
            mesh,
            start: &start,
            load: Load::Direct(&links),
            stop,
        }
        .solve(
            &mut trial,
            points,
            crossed,
            |query| match query {
                Scan::Trial(p) => scan(p, stop).map_err(author::failure),
                Scan::Repair(_) => Err(strain_error()),
            },
            sweep_error,
        )?
    };
    drop(scan);
    drop(links);
    finish(&skin, mesh, points, &seam, stop)?;
    drop(seam);
    if best > 0 {
        contact::relieve(body, &skin, mesh, points, stage, stop)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::panel;
    use super::*;
    #[test]
    fn patch_pressure_carries_seam_copies_and_stops_at_the_clear_surface() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[
                [-0.008, -0.008, -0.001],
                [0.008, -0.008, 0.001],
                [0., 0.008, 0.001],
                [0., 0.008, 0.001],
                [0.016, 0.008, 0.001],
            ],
            &[[0, 1, 2], [1, 4, 3]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        assert_eq!(skin.crossed_faces(&cloth, &stop).unwrap().len(), 1);
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert!(p.iter().all(|q| q.z > 0.));
        assert_eq!(p[2], p[3]);
        assert!(skin.crossed_faces_at(&cloth, &p, &stop).unwrap().is_empty());
        let clear = p.clone();
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert_eq!(p, clear);
        Ok(())
    }

    #[test]
    fn a_thin_bevel_does_not_veto_the_clearance_of_the_entire_panel() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        // The middle of the long trim sits just below its end points.
        // Moving it with the pressure at the crossing would flip it.
        let cloth = panel(
            &[
                [-0.008, -0.008, -0.001],
                [0.008, -0.008, 0.001],
                [0., 0.008, 0.001],
                [-0.049, 0., 0.0061],
                [0.049, 0., 0.0061],
                [0., 0., 0.006],
                [0., 0., 0.006],
            ],
            &[[0, 1, 2], [3, 4, 5]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::BeforeRefinement, &stop)?;
        assert_eq!(p, cloth.positions);
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert!(skin.crossed_faces_at(&cloth, &p, &stop).unwrap().is_empty());
        assert!(p[5].z < (p[3].z + p[4].z) * 0.5);
        assert_eq!(p[5], p[6]);
        Ok(())
    }

    #[test]
    fn patch_pressure_respects_cancellation_and_does_not_inflate_a_closed_cuff() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[
                [-0.05, -0.01, -0.001],
                [0.05, -0.01, 0.001],
                [0., 0.02, 0.001],
            ],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        assert_eq!(skin.crossed_faces(&cloth, &stop).unwrap().len(), 1);
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert_eq!(p, cloth.positions);
        assert!(
            contact::relieve(
                &body,
                &skin,
                &cloth,
                &mut p,
                Stage::Final,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(p, cloth.positions);
        Ok(())
    }

    #[test]
    fn registration_preserves_uniform_scale_but_limits_a_torn_seam() -> Result<()> {
        let m = panel(
            &[
                [0., 0., 0.],
                [1., 0., 0.],
                [1., 1., 0.],
                [0., 1., 0.],
                [1., 1., 0.],
                [2., 1., 0.],
                [2., 0., 0.],
            ],
            &[[0, 1, 2], [0, 2, 3], [1, 6, 5], [1, 5, 4]],
        );
        let mut p: Vec<_> = m.positions.iter().map(|q| *q * 0.02 + DVec3::Y).collect();
        let original = p.clone();
        let stop = AtomicBool::new(false);
        limit(&m, &mut p, &stop)?;
        assert_eq!(p, original);
        p[2].z = 0.22;
        p[4].z = 0.22;
        limit(&m, &mut p, &stop)?;
        assert_eq!(p[4], p[2]);
        assert!(p[2].distance(p[1]) < 0.035);
        assert!(limit(&m, &mut p, &AtomicBool::new(true)).is_err());
        Ok(())
    }
    #[test]
    fn final_contact_relaxes_stretched_trim_even_on_an_already_clear_panel() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[
                [0., 0., 0.003],
                [0.01, 0., 0.003],
                [0.01, 0.01, 0.003],
                [0., 0.01, 0.003],
                [0.0105, 0., 0.003],
                [0.0105, 0.01, 0.003],
            ],
            &[[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]],
        );
        let stop = AtomicBool::new(false);
        let mut p = cloth.positions.clone();
        p[4].z += 0.006;
        p[5].z += 0.006;
        resolve(&body, &cloth, &mut p, &stop)?;
        assert!(p[4].distance(p[1]) < 0.001);
        assert!(p[5].distance(p[2]) < 0.001);
        assert!(p.iter().all(|v| v.z >= 0.001));
        assert_eq!(p[0], cloth.positions[0]);
        Ok(())
    }

    #[test]
    fn collapsed_bevel_recovers_source_side_and_exact_seam() -> Result<()> {
        let cloth = panel(
            &[
                [0., 0., 0.],
                [1., 0., 0.],
                [0.2, 0.01, 0.],
                [0.2, 0.01, 0.],
                [0.2, 1., 0.],
            ],
            &[[0, 1, 2], [0, 3, 4]],
        );
        let mut p = cloth.positions.clone();
        p[2].y = 0.;
        p[3].y = 0.;
        keep_area(
            &cloth,
            &mut p,
            &seam_parents(&cloth.positions, &AtomicBool::new(false))?,
            &AtomicBool::new(false),
        )?;
        assert_eq!(p[2], p[3]);
        assert!(p[2].y > 0. && p[2].y <= 1e-6);
        assert_eq!(p[0], cloth.positions[0]);
        assert_eq!(p[1], cloth.positions[1]);
        Ok(())
    }
    #[test]
    fn resolves_an_interior_cut_on_a_small_obstacle_with_clear_endpoints() -> Result<()> {
        let body = panel(
            &[[-0.001, -0.001, 0.], [0.001, -0.001, 0.], [0., 0.001, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[[-0.1, -0.1, -0.003], [0.1, -0.1, 0.003], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::unsigned(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        assert_eq!(skin.crossed_faces(&cloth, &stop).unwrap().len(), 1);
        resolve(&body, &cloth, &mut p, &stop)?;
        assert!(skin.crossed_faces_at(&cloth, &p, &stop).unwrap().is_empty());
        assert!(p.iter().all(|q| q.z > 0.));
        assert_eq!(cloth.positions[0].z, -0.003);
        Ok(())
    }
}
