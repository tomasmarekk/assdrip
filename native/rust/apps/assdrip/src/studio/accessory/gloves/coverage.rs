//! A tilted work glove can have no straight cut through four fingertips.
//! Match its overall outline against the actual hand in both directions.
//! Merely moving a shell away from the fingers cannot improve coverage.
use super::*;
use ad_domain::kernel::gloves::{GloveClouds, OutlineError};

fn outline_error(why: OutlineError) -> Error {
    match why {
        OutlineError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        OutlineError::Invalid => invalid("Cannot estimate the glove direction."),
    }
}

fn alignment(
    samples: &[DVec3],
    current: &[DVec3],
    skin: &[DVec3],
    sign: f64,
    detailed: bool,
    stop: &AtomicBool,
) -> Result<Option<(DMat3, DVec3)>> {
    ad_domain::kernel::gloves::outline(samples, current, skin, sign, detailed, stop)
        .map_err(outline_error)
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    left: bool,
    current: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(hand) = hand_frame(profile, left)? else {
        return Ok(None);
    };
    let frame = hand.proper;
    let Some(mut clouds) = GloveClouds::sample(
        &mesh.positions,
        current,
        &profile.body.positions,
        hand.root,
        frame,
        hand.length,
        stop,
    )
    .map_err(outline_error)?
    else {
        return Ok(None);
    };
    // Preserve a successful coarse registration. Retry a rejected one
    // with an intermediate turn and finer adjustments at the cuff.
    for detailed in [false, true] {
        let (coarse, old, skin) = clouds.views();
        let Some((turn, shift)) = alignment(
            coarse,
            old,
            skin,
            if left { 1. } else { -1. },
            detailed,
            stop,
        )?
        else {
            continue;
        };
        let seated = clouds.seat(turn, shift, stop).map_err(outline_error)?;
        let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
        let mut scan = surface.track_crossings(mesh);
        let before = scan(current, stop).map_err(author::failure)?.len();
        if before == 0 {
            continue;
        }
        let Some(Pressure { mut trial, samples }) = Projection::Lift
            .solve(surface.query_index(), &seated, false, stop)
            .map_err(probe_failure)?
        else {
            continue;
        };
        bound_correction(&seated, &mesh.faces, &mut trial, stop)?;
        if !detailed && scan(&trial, stop).map_err(author::failure)?.len() >= before {
            continue;
        }
        // Compare completed candidates after the same contact pass that
        // produced the existing fit, including triangle interiors.
        release::finish(&profile.body, mesh, &seated, &mut trial, stop)?;
        if scan(&trial, stop).map_err(author::failure)?.len() >= before {
            continue;
        }
        if accepts(&surface, current, &trial, Samples::Material(&samples), stop)? {
            return Ok(Some(trial));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_requires_a_better_landmark_match_without_reflecting_the_shell() -> Result<()> {
        let mut cloud = Vec::new();
        for j in 0..13 {
            for i in -2..=2 {
                for z in [-0.08, 0.08] {
                    cloud.push(DVec3::new(i as f64 * 0.16, -1.2 + j as f64 * 0.12, z));
                }
            }
        }
        let stop = AtomicBool::new(false);
        let tilted = cloud
            .iter()
            .map(|p| DMat3::from_rotation_x(0.6) * *p * 0.6)
            .collect::<Vec<_>>();
        for detailed in [false, true] {
            let (turn, _) = alignment(&tilted, &tilted, &cloud, 1., detailed, &stop)?.unwrap();
            assert!(turn.determinant() > 0.);
            assert!(alignment(&tilted, &cloud, &cloud, 1., detailed, &stop)?.is_none());
            assert!(
                alignment(
                    &tilted,
                    &tilted,
                    &cloud,
                    1.,
                    detailed,
                    &AtomicBool::new(true)
                )
                .is_err()
            );
        }
        Ok(())
    }
}
