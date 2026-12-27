//! Reduce isolated, deep contacts left at the edge of a collar or hem.
//! Translating just the buried vertex would split its seam and may turn a
//! small triangle inside out. Carry its neighbourhood on a smooth field.
use super::*;
use ad_domain::kernel::{GeometryError, relief};

#[cfg(test)]
fn valid(
    skin: &Surface,
    mesh: &Mesh,
    initial: &[DVec3],
    trial: &[DVec3],
    stop: &AtomicBool,
) -> Result<bool> {
    relief::Check::Hem.accepts(
        &skin.query_index(),
        &mesh.faces,
        initial,
        trial,
        || ad_geometry::check(stop).map_err(author::failure),
        contour_error,
    )
}

pub(in crate::studio) fn ease(
    skin: &Surface,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut scan = skin.track_crossings(mesh);
    relief::ease(
        &skin.query_index(),
        &mesh.faces,
        points,
        stop,
        |p| scan(p, stop).map_err(author::failure),
        |fault| match fault {
            GeometryError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
            GeometryError::Invalid => contour_error(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::panel;
    use super::*;
    #[test]
    fn an_embedded_vertex_can_clear_the_surface_without_opening_a_uv_seam() -> Result<()> {
        let body = panel(
            &[[-0.2, -0.2, 0.], [0.2, -0.2, 0.], [0., 0.2, 0.]],
            &[[0, 1, 2]],
        );
        let mesh = panel(
            &[
                [-0.02, -0.02, 0.005],
                [0., 0., -0.007],
                [-0.02, 0.02, 0.005],
                [0., 0., -0.007],
                [0.02, 0., 0.005],
            ],
            &[[0, 1, 2], [2, 3, 4]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 2);
        ease(&skin, &mesh, &mut points, &stop)?;
        assert_eq!(points[1], points[3]);
        assert!(points.iter().all(|p| p.z > 0.));
        assert!(
            skin.crossed_faces_at(&mesh, &points, &stop)
                .unwrap()
                .is_empty()
        );
        let clear = points.clone();
        ease(&skin, &mesh, &mut points, &stop)?;
        assert_eq!(points, clear);
        assert!(ease(&skin, &mesh, &mut points, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn fold_relief_moves_an_edge_clear_without_tearing_the_hem_or_shifting_remote_trim()
    -> Result<()> {
        // A shallow ridge between two clear corners. The original vertex
        // pressure stage sees no buried points at all.
        let body = panel(
            &[
                [-0.16, -0.16, -0.045],
                [0., -0.16, 0.004],
                [0.16, -0.16, -0.045],
                [-0.16, 0.16, -0.045],
                [0., 0.16, 0.004],
                [0.16, 0.16, -0.045],
            ],
            &[[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
        );
        let mesh = panel(
            &[
                [-0.03, -0.01, 0.],
                [0.03, -0.01, 0.],
                [-0.03, 0.01, 0.],
                [0.03, -0.01, 0.],
                [0.03, 0.01, 0.],
                [-0.03, 0.01, 0.],
                [0.12, 0., 0.],
                [0.12, 0.01, 0.],
                [0.11, 0., 0.],
            ],
            &[[0, 1, 2], [3, 4, 5], [6, 7, 8]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert!(
            points
                .iter()
                .all(|&p| skin.nearest(p).gap(p).is_some_and(|g| g > 0.))
        );
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 2);
        ease(&skin, &mesh, &mut points, &stop)?;
        assert!(
            skin.crossed_faces_at(&mesh, &points, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(points[1], points[3]);
        assert_eq!(points[2], points[5]);
        assert_eq!(&points[6..], &mesh.positions[6..]);
        assert!(valid(&skin, &mesh, &mesh.positions, &points, &stop)?);
        // A broad closure across the same opening must not pull the
        // surrounding panels along with it.
        let cap = panel(
            &[[-0.1, -0.01, 0.], [0.1, -0.01, 0.], [0.1, 0.01, 0.]],
            &[[0, 1, 2]],
        );
        assert_eq!(skin.crossed_faces(&cap, &stop).unwrap().len(), 1);
        let mut points = cap.positions.clone();
        ease(&skin, &cap, &mut points, &stop)?;
        assert_eq!(points, cap.positions);
        Ok(())
    }
    #[test]
    fn a_clearance_attempt_may_not_invert_or_elongate_a_face() -> Result<()> {
        let mesh = panel(
            &[[0., 0., 0.], [0.01, 0., 0.], [0., 0.01, 0.]],
            &[[0, 1, 2]],
        );
        let skin = Surface::build(&mesh, &AtomicBool::new(false)).unwrap();
        for scale in [-0.5, 1.6] {
            let mut trial = mesh.positions.clone();
            trial[1] *= scale;
            assert!(!valid(
                &skin,
                &mesh,
                &mesh.positions,
                &trial,
                &AtomicBool::new(false)
            )?);
        }
        Ok(())
    }
}
