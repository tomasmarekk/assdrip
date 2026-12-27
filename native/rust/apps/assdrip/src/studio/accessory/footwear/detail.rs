//! A dense photogrammetry scan can have submicron edges on a trim.
//! Nearest-point projection can send their endpoints to opposite sides
//! of a crease. Couple their *displacements* in registered metres.
use super::*;

pub(in crate::studio::accessory) fn restore(
    body: &Mesh,
    mesh: &Mesh,
    rest: &[DVec3],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    use kernel::detail::{Action, Stitches};
    let Some(mut links) = Stitches::collect(rest, points, &mesh.faces, || {
        !stop.load(std::sync::atomic::Ordering::Relaxed)
    })
    .map_err(rejected)?
    else {
        return Ok(());
    };
    let seam = contour::seam_parents(rest, stop)?;
    let skin = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let index = skin.query_index();
    let mut scan = skin.track_crossings(mesh);
    let mut trial = points.to_vec();
    let mut hits = Vec::new();
    loop {
        ad_geometry::check(stop).map_err(author::failure)?;
        match links
            .advance(&index, points, &seam, &hits, &mut trial)
            .map_err(rejected)?
        {
            Action::Continue => {}
            Action::Original => hits = scan(points, stop).map_err(author::failure)?,
            Action::Trial => hits = scan(&trial, stop).map_err(author::failure)?,
            Action::Discard => return Ok(()),
            Action::Apply => {
                ad_geometry::check(stop).map_err(author::failure)?;
                points.copy_from_slice(&trial);
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn projected_stitches_follow_their_twin_across_a_split_uv_seam() -> Result<()> {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let body = ad_import::read(&file)?.mesh;
        let mut shoe = body.clone();
        let origin = DVec3::splat(100.);
        let twin = origin + DVec3::X * 0.0000003;
        let rest = [
            origin,
            twin,
            origin + DVec3::Z * 0.01,
            twin,
            origin + DVec3::X * 0.02,
        ];
        shoe.positions = rest.to_vec();
        shoe.faces = [[0, 1, 2], [2, 3, 4]]
            .map(|ids| Face {
                vertices: ids.map(VertexId),
                slot: 0,
            })
            .into();
        let mut points = rest;
        points[1].y += 0.006;
        points[3] = points[1];
        let stop = AtomicBool::new(false);
        restore(&body, &shoe, &rest, &mut points, &stop)?;
        assert!(points[0].distance(points[1]) < 0.0000005);
        assert_eq!(points[1], points[3]);
        assert_eq!(points[2], rest[2]);
        assert_eq!(points[4], rest[4]);
        let done = points;
        restore(&body, &shoe, &rest, &mut points, &stop)?;
        assert_eq!(points, done);
        assert!(restore(&body, &shoe, &rest, &mut points, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
