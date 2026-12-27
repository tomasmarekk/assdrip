//! A long dress can have both cuffs level with the waist. Trace its two
//! sleeves below the armholes before rotating them around the shoulder.
//! All coordinates during detection are fractions of the garment height.
use super::super::pattern::Cut;
use super::*;
use kernel::sleeves::{self as registration, Pair};

fn trace(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Pair>> {
    let labels = contour::panels_below(mesh, points, 0.17, stop)?;
    registration::trace(points, &labels, stop).map_err(dress_error)
}

pub(super) fn fit(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some((mut source, scale)) =
        registration::source(&mesh.positions, env.height).map_err(dress_error)?
    else {
        return Ok(None);
    };
    let Some(pair) = trace(mesh, &source, stop)? else {
        return Ok(None);
    };
    let guides = &env.lattice.guides;
    if guides.paired == 0 {
        return Ok(None);
    }
    if !pair
        .map(guides.arms, env.guide(guides.chest_z), scale, &mut source)
        .map_err(dress_error)?
    {
        return Ok(None);
    }
    contour::strain::limit(mesh, &mut source, stop)?;
    contour::conform(
        profile,
        mesh,
        &mut source,
        contour::Target {
            cut: Some(Cut::Placed),
            torso: None,
            locked: &[],
            gap,
            pull: 0.15,
        },
        stop,
    )?;
    contour::strain::resolve(&profile.body, mesh, &mut source, stop)?;
    registration::walking_room(&mut source, env.lattice.body, guides.calf).map_err(dress_error)?;
    Ok(Some(source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    fn sample() -> Result<Mesh> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions.clear();
        mesh.faces.clear();
        // An open seam on each of the two sleeves. The torso is also
        // vertically continuous but extends below both cuffs.
        for (x, r, step) in [
            (-0.15, 0.038, 0.018),
            (0.15, 0.038, 0.018),
            (0., 0.09, 0.045),
        ] {
            let start = mesh.positions.len() as u32;
            for i in 0..=20 {
                for j in 0..=8 {
                    let dir = DVec2::from_angle(f64::from(j % 8) * std::f64::consts::TAU / 8.);
                    mesh.positions.push(DVec3::new(
                        x + r * dir.x,
                        -0.09 - f64::from(i) * step,
                        r * dir.y,
                    ));
                    if i > 0 && j > 0 {
                        let k = start + i * 9 + j;
                        for indices in [[k - 10, k - 1, k], [k, k - 9, k - 10]] {
                            mesh.faces.push(Face {
                                vertices: indices.map(VertexId),
                                slot: 0,
                            });
                        }
                    }
                }
            }
        }
        Ok(mesh)
    }

    #[test]
    fn hanging_sleeves_must_form_a_pair_and_end_above_the_hem() -> Result<()> {
        let mut mesh = sample()?;
        let stop = AtomicBool::new(false);
        let sleeves = trace(&mesh, &mesh.positions, &stop)?.unwrap();
        assert!(sleeves.sides[0].end.y < -0.40 && sleeves.sides[0].end.x < -0.10);
        assert!(sleeves.sides[1].end.x > 0.10);
        assert!(sleeves.mask[188] != 0 && sleeves.mask[377] != 0);
        assert!(sleeves.mask[378..].iter().all(|&v| v == 0));
        assert!(trace(&mesh, &mesh.positions, &AtomicBool::new(true)).is_err());
        // A continuous side panel reaching the floor isn't a second sleeve.
        for p in &mut mesh.positions[..189] {
            p.y *= 2.;
        }
        assert!(trace(&mesh, &mesh.positions, &stop)?.is_none());
        Ok(())
    }
    // The wrist rotation and radius regression runs in dress_sleeve_tests.blood.
    #[test]
    fn only_a_close_continuous_hem_needs_calf_room() {
        let origin = DVec3::new(0.13, -0.21, 0.17);
        let height = 1.65;
        let points = |depth: f64| {
            let mut panel = Vec::new();
            for y in [0.09, 0.14, 0.2, 0.57] {
                for x in [-0.08, -0.07, -0.06, 0., 0.06, 0.07, 0.08] {
                    for z in [-depth, 0.08] {
                        panel.push(origin + height * DVec3::new(x, y, z));
                    }
                }
            }
            panel
        };
        let narrow = points(0.039);
        let mut eased = narrow.clone();
        let calf = 0.036 * height;
        let body = Body { origin, height };
        registration::walking_room(&mut eased, body, calf).unwrap();
        assert!(eased[0].z < narrow[0].z - 0.02);
        assert!(eased[1].z > narrow[1].z);
        assert_eq!(&eased[42..], &narrow[42..]);
        assert!(
            eased
                .iter()
                .zip(&narrow)
                .all(|(p, q)| p.y == q.y && p.distance(*q) < height * 0.03)
        );
        let mut split = narrow.clone();
        split.retain(|p| p.x != origin.x);
        let short = narrow[14..].to_vec();
        for (mut panel, radius) in [
            (split, calf),
            (short, calf),
            (points(0.09), calf),
            (points(0.04999), calf),
            (narrow, f64::NAN),
        ] {
            let before = panel.clone();
            registration::walking_room(&mut panel, body, radius).unwrap();
            assert_eq!(panel, before);
        }
    }
}
