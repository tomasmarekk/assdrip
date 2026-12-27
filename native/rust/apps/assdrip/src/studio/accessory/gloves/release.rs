//! Once the winning registration is fixed, a new contact field can reach
//! the web between fingers. Keep the first lift intact wherever a short
//! edge or a folded fingertip limits the remaining freedom.
use super::*;

use ad_domain::kernel::gloves::field;

fn limit(
    seated: &[DVec3],
    current: &[DVec3],
    faces: &[ad_domain::Face],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    if trial.len() != seated.len() || trial.len() != current.len() {
        return Err(invalid("Invalid glove release vertex count."));
    }
    // Blood applies the absolute displacement limit before it checks
    // cancellation at the first face, including on an already stopped trial.
    let seam = contour::seam_parents(seated, &AtomicBool::new(false))?;
    field::release(seated, current, faces, &seam, trial, stop).map_err(digit_error)
}

pub(super) fn finish(
    body: &Mesh,
    mesh: &Mesh,
    seated: &[DVec3],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let before = scan(points, stop).map_err(author::failure)?;
    if before.is_empty() {
        return Ok(());
    }
    let Some(Pressure { mut trial, samples }) = (Projection::Finish {
        mesh,
        seated,
        crossings: &before,
    })
    .solve(surface.query_index(), points, false, stop)
    .map_err(probe_failure)?
    else {
        return Ok(());
    };
    limit(seated, points, &mesh.faces, &mut trial, stop)?;
    let after = scan(&trial, stop).map_err(author::failure)?;
    if after.len() >= before.len() {
        return Ok(());
    }
    if accepts(&surface, points, &trial, Samples::Material(&samples), stop)? {
        points.copy_from_slice(&trial);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_knuckle_between_three_clear_corners_still_lifts_the_panel() -> Result<()> {
        use ad_domain::{Face, VertexId};
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut body = ad_import::read(&fixture)?.mesh;
        // A flat top on a narrow post. The panel clips its sides while
        // the corners are beyond its outline and more than 4 mm away.
        let corners = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
        body.positions = [0., -0.01]
            .into_iter()
            .flat_map(|z| corners.map(|[x, y]| DVec3::new(x * 0.003, y * 0.003, z)))
            .collect();
        let face = |v: [u32; 3]| Face {
            vertices: v.map(VertexId),
            slot: 0,
        };
        body.faces = [
            [0, 1, 2],
            [0, 2, 3],
            [0, 4, 5],
            [0, 5, 1],
            [1, 5, 6],
            [1, 6, 2],
            [2, 6, 7],
            [2, 7, 3],
            [3, 7, 4],
            [3, 4, 0],
            [4, 6, 5],
            [4, 7, 6],
        ]
        .map(face)
        .into();
        let mut mesh = body.clone();
        mesh.faces = vec![face([0, 1, 2])];
        mesh.positions = vec![
            DVec3::new(-0.02, -0.01, -0.001),
            DVec3::new(0.02, -0.01, -0.001),
            DVec3::new(0., 0.02, -0.001),
        ];
        let stop = &AtomicBool::new(false);
        let surface = ad_geometry::Surface::build(&body, stop).map_err(author::failure)?;
        assert!(
            mesh.positions
                .iter()
                .all(|&p| surface.nearest(p).distance > 0.004)
        );
        assert_eq!(
            surface
                .crossed_faces(&mesh, stop)
                .map_err(author::failure)?
                .len(),
            1
        );
        let mut points = mesh.positions.clone();
        finish(&body, &mesh, &mesh.positions, &mut points, stop)?;
        assert!(
            surface
                .crossed_faces_at(&mesh, &points, stop)
                .map_err(author::failure)?
                .is_empty()
        );
        assert!(points.iter().all(|p| p.z > 0. && p.z < 0.005));
        Ok(())
    }

    #[test]
    fn a_tight_bevel_does_not_cancel_existing_clearance_on_other_digits() -> Result<()> {
        use ad_domain::{Face, VertexId};
        let rest = [
            DVec3::ZERO,
            DVec3::X * 0.00005,
            DVec3::Y * 0.01,
            DVec3::Z * 0.02,
            DVec3::X * 0.01,
            DVec3::Y * 0.02,
            DVec3::ZERO,
        ];
        let faces = [[0, 1, 2], [3, 4, 5]].map(|v| Face {
            vertices: v.map(VertexId),
            slot: 0,
        });
        let current = rest.map(|p| p + DVec3::Z * 0.007);
        let mut trial = current;
        trial[1].z -= 0.004;
        trial[6].z -= 0.001;
        for p in &mut trial[3..6] {
            p.z += 0.008;
        }
        limit(&rest, &current, &faces, &mut trial, &AtomicBool::new(false))?;
        assert_eq!(trial[0], trial[6]);
        assert!(trial[0].z > 0.004);
        assert!(trial[3].z - current[3].z > 0.004);
        assert!(trial[0].distance(trial[1]) < 0.000065);
        assert!(
            trial
                .iter()
                .zip(rest)
                .all(|(p, r)| p.distance(r) <= 0.012000001)
        );
        Ok(())
    }
}
