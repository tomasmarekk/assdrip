//! Sleeves resting against the waist or a skirt in a full-length set.
//! Determine the two arm panels by connectivity before bending them.
//! An X mask alone can pull the hip or a pleat out to the wrist.
use super::*;

const PIT: f64 = 0.195;

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    source: &[DVec3],
    points: &[DVec3],
    (floor, ground, height): (f64, f64, f64),
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    if !(0.035..0.38).contains(&floor) || points.iter().any(|p| p.x.abs() > 0.28 || p.z.abs() > 0.2)
    {
        return Ok(None);
    }
    let labels = super::super::contour::panels_at(mesh, source, points, PIT, stop)?;
    // Without faces each label contains only exact seam copies. Such a
    // group cannot span a sleeve or trigger a cancelled face traversal.
    if mesh.faces.is_empty() {
        return Ok(None);
    }
    let (Some(left), Some(right)) = (joints(profile, -1.), joints(profile, 1.)) else {
        return Ok(None);
    };
    kernel::draped(
        points,
        labels,
        &profile.body.positions,
        [left, right],
        (floor, ground, height),
        stop,
    )
    .map_err(pattern_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_size_guards_precede_sleeve_registration() -> Result<()> {
        let profile = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
        )?;
        let mesh = &profile.body;
        assert!(!mesh.faces.is_empty());
        let points = vec![DVec3::new(0.13, -0.29, 0.); mesh.positions.len()];
        let stop = AtomicBool::new(true);
        assert!(
            fit(
                &profile,
                mesh,
                &mesh.positions,
                &points,
                (0.1, 0., 1.75),
                &stop
            )
            .is_err()
        );
        assert!(
            fit(
                &profile,
                mesh,
                &mesh.positions,
                &points,
                (0.38, 0., 1.75),
                &stop
            )?
            .is_none()
        );
        Ok(())
    }
}
