//! A dense photogrammetry scan can have submicron edges on a trim.
//! Nearest-point projection can send their endpoints to opposite sides
//! of a crease. Couple their *displacements* in registered metres.
use super::*;

fn springs(
    mesh: &Mesh,
    rest: &[DVec3],
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<(usize, usize)>> {
    let mut links = vec![];
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|id| id.0 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let d = rest[u].distance_squared(rest[v]);
            if d < 0.00025_f64.powi(2)
                && points[u].distance_squared(points[v]) > (64. * d).max(0.00015_f64.powi(2))
            {
                links.push((u, v));
            }
        }
    }
    Ok(links)
}

pub(in crate::studio::accessory) fn restore(
    body: &Mesh,
    mesh: &Mesh,
    rest: &[DVec3],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let links = springs(mesh, rest, points, stop)?;
    if links.is_empty() {
        return Ok(());
    }
    let seam = contour::seam_parents(rest);
    let skin = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let mut trial = points.to_vec();
    for _ in 0..10 {
        ad_geometry::check(stop).map_err(author::failure)?;
        for &(u, v) in &links {
            let (a, b) = (seam[u], seam[v]);
            let d = (trial[a] - rest[a]) - (trial[b] - rest[b]);
            let limit = rest[a].distance(rest[b]) * 0.6;
            if d.length_squared() <= limit * limit {
                continue;
            }
            let delta = (d - d.clamp_length_max(limit)) * 0.5;
            trial[a] -= delta;
            trial[b] += delta;
        }
    }
    for (i, &j) in seam.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if i == j && trial[i] != points[i] {
            let hit = skin.nearest(trial[i]);
            if let Some(gap) = hit.gap(trial[i])
                && gap < 0.0002
            {
                trial[i] += hit.normal * (0.0002 - gap).min(0.003);
            }
        }
        trial[i] = trial[j];
    }
    let mut scan = skin.track_crossings(mesh);
    let original = scan(points, stop).map_err(author::failure)?;
    let mut blocked = vec![false; points.len()];
    for (i, (&p, &q)) in points.iter().zip(&trial).enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if p != q
            && let Some(gap) = skin.nearest(q).gap(q)
            && gap < -0.0001
            && gap < skin.nearest(p).gap(p).unwrap_or_default()
        {
            blocked[seam[i]] = true;
        }
    }
    let mut allowed = vec![false; mesh.faces.len()];
    for id in original {
        allowed[id.0 as usize] = true;
    }
    for _ in 0..5 {
        for (i, &j) in seam.iter().enumerate() {
            if blocked[j] {
                trial[i] = points[i];
            }
        }
        let mut bad = false;
        for id in scan(&trial, stop).map_err(author::failure)? {
            if !allowed[id.0 as usize] {
                for v in mesh.faces[id.0 as usize].vertices {
                    blocked[seam[v.0 as usize]] = true;
                }
                bad = true;
            }
        }
        if !bad {
            let strain = |p: &[DVec3]| {
                links
                    .iter()
                    .map(|&(i, j)| {
                        p[i].distance_squared(p[j]) / rest[i].distance_squared(rest[j]).max(1e-20)
                    })
                    .sum::<f64>()
            };
            if strain(&trial) < strain(points) {
                points.copy_from_slice(&trial);
            }
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn projected_stitches_follow_their_twin_across_a_split_uv_seam() -> Result<()> {
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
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
