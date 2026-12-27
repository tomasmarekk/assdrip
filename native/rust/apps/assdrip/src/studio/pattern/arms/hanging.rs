//! Register shirts exported with arms down. Coordinates below are in
//! garment heights, with depth measured downwards from the collar.
//! Fit to the shoulder and elbow without stretching the side seams.
use super::super::{Sections, contour};
use super::*;
use ad_domain::kernel::pattern::hanging::{Alternative, HangingSource, Sleeves};

pub(in crate::studio::pattern) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let Some((lo, hi)) = bounds(mesh.positions.iter().copied()) else {
        return Ok(None);
    };
    let span = hi - lo;
    let up = if span.z > span.y * 1.35 {
        DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)
    } else {
        DMat3::IDENTITY
    };
    let size = (up * span).abs();
    if size.y < 1e-8
        || !(0.58..1.55).contains(&(size.x / size.y))
        || !(0.22..0.75).contains(&(size.z / size.y))
    {
        return Ok(None);
    }
    let mut work = mesh.positions.clone();
    // Even the identity matrix can change a signed zero. Apply it before
    // trying the component-wise flip, just as on the original mesh.
    kernel::orientation::apply(&mut work, Some(up), 0, stop).map_err(pattern_error)?;
    for flipped in [false, true] {
        if flipped {
            for p in &mut work {
                *p *= DVec3::new(1., -1., -1.);
            }
        }
        if let Attempt::Done(result) = attempt(profile, mesh, &work, pattern, stop, true)? {
            return Ok(result);
        }
    }
    Ok(None)
}

// Distinguish an unavailable sleeve configuration (try the other
// orientation) from a selected long sleeve that cannot be projected.
enum Attempt {
    TurnOver,
    Done(Option<(Vec<DVec3>, f64)>),
}

fn attempt(
    profile: &Profile,
    mesh: &Mesh,
    positions: &[DVec3],
    pattern: Pattern,
    stop: &AtomicBool,
    align: bool,
) -> Result<Attempt> {
    let sections = Sections::at_positions(mesh, positions, stop)?;
    let mut sleeves =
        Sleeves::measure(&sections.rows, align && pattern.cuff <= 0.64).map_err(pattern_error)?;
    if !sleeves.long() {
        let mut points: Vec<_> = positions
            .iter()
            .map(|&p| (p - sections.origin) / sections.height - DVec3::Y)
            .collect();
        let labels = if sleeves.needs_panels() {
            contour::panels_at(mesh, positions, &points, 0.46, stop)?
        } else {
            Vec::new()
        };
        match sleeves
            .alternative(&points, &labels, align)
            .map_err(pattern_error)?
        {
            Alternative::Absent => return Ok(Attempt::TurnOver),
            Alternative::Ready => {}
            Alternative::Rotate(angle) => {
                let rotate = DMat3::from_rotation_y(angle);
                // Reuse the temporary normalized array. Rotate the exact
                // pre-normalization coordinates, leaving the flip source intact.
                drop(labels);
                drop(sleeves);
                drop(sections);
                points.copy_from_slice(positions);
                kernel::orientation::apply(&mut points, Some(rotate), 0, stop)
                    .map_err(pattern_error)?;
                return attempt(profile, mesh, &points, pattern, stop, false);
            }
            Alternative::Hems => {
                if let Some((tips, weights)) = hems(mesh, positions, &points, stop)? {
                    sleeves.guide.tips[..2].copy_from_slice(&tips);
                    sleeves.cuffs = weights;
                }
            }
        }
    }
    let body = &profile.body.positions;
    let result = match (
        bounds(body.iter().copied()),
        joints(profile, -1.),
        joints(profile, 1.),
    ) {
        (Some((bottom, top)), Some(left), Some(right)) => HangingSource {
            origin: sections.origin,
            height: sections.height,
            floor: bottom.y,
            body_height: top.y - bottom.y,
            low: pattern.low,
            high: pattern.high,
        }
        .project(body, positions, [left, right], &sleeves, stop)
        .map_err(pattern_error)?,
        _ => None,
    };
    Ok(if sleeves.long() || result.is_some() {
        Attempt::Done(result)
    } else {
        Attempt::TurnOver
    })
}

// Follow an open hem through UV splits. A downward pointing short
// sleeve has a nearly horizontal rim well below its widest point.
fn hems(
    mesh: &Mesh,
    positions: &[DVec3],
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<([DVec3; 2], Vec<f64>)>> {
    let seam = contour::seam_parents(positions, stop)?;
    kernel::hanging::hems(points, &seam, &mesh.faces, stop).map_err(pattern_error)
}

#[cfg(test)]
mod tests {
    use super::super::super::STEPS;
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn a_torso_and_a_pocket_are_not_a_full_sleeve() {
        let mut rows = vec![vec![]; STEPS + 1];
        for (i, row) in rows.iter_mut().enumerate() {
            for x in 0..=22 {
                row.push(glam::DVec2::new(0.01 * x as f64, 0.));
            }
            if (10..=55).contains(&i) {
                for x in 28..=42 {
                    row.push(glam::DVec2::new(
                        0.01 * x as f64,
                        if x % 2 == 0 { -0.08 } else { 0.08 },
                    ));
                }
            }
        }
        let channel = Sleeves::measure(&rows.iter().cloned().collect(), true).unwrap();
        assert_ne!(channel.guide.channels & 2, 0);
        assert!((channel.cuts[STEPS + 1 + STEPS * 3 / 4] - 0.25).abs() < 1e-10);
        for row in &mut rows[18..] {
            row.truncate(23);
        }
        assert_eq!(
            Sleeves::measure(&rows.into_iter().collect(), true)
                .unwrap()
                .guide
                .channels
                & 2,
            0
        );
    }

    #[test]
    fn two_short_cuffs_share_motion_across_uv_splits_but_not_with_the_torso() -> Result<()> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions.clear();
        mesh.faces.clear();
        for side in [-1., 1.] {
            for y in [-0.44, -0.20] {
                for (x, z) in [
                    (-0.08, -0.06),
                    (0.08, -0.06),
                    (0.08, 0.06),
                    (-0.08, 0.06),
                    (-0.08, -0.06),
                ] {
                    mesh.positions.push(DVec3::new(0.33 * side + x, y, z));
                }
            }
            let start = mesh.positions.len() as u32 - 10;
            for i in start..start + 4 {
                for v in [[i, i + 1, i + 5], [i + 1, i + 6, i + 5]] {
                    mesh.faces.push(Face {
                        vertices: v.map(VertexId),
                        slot: 0,
                    });
                }
            }
        }
        let stop = AtomicBool::new(false);
        let (centers, weights) = hems(&mesh, &mesh.positions, &mesh.positions, &stop)?.unwrap();
        for p in centers {
            assert!(p.abs_diff_eq(DVec3::new(0.33, -0.44, 0.), 1e-10));
        }
        for chunk in weights.chunks_exact(10) {
            assert_eq!(chunk[..5], [1.; 5]);
            assert_eq!(chunk[5..], [0.; 5]);
        }
        assert!(
            hems(
                &mesh,
                &mesh.positions,
                &mesh.positions,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        mesh.faces.truncate(8);
        assert!(hems(&mesh, &mesh.positions, &mesh.positions, &stop)?.is_none());
        mesh.faces[0].vertices[0] = VertexId(u32::MAX);
        assert!(hems(&mesh, &mesh.positions, &mesh.positions, &stop).is_err());
        Ok(())
    }
}
