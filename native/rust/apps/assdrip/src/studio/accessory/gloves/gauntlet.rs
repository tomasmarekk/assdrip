//! A long gauntlet has a broad open rim far above the wrist. The spikes
//! on a vambrace can be wider than the hand, so a bounding box alone can
//! seat it upside down. Require both the aperture and an offset thumb.
use super::*;

use ad_domain::kernel::gloves::{Gauntlet as Proposal, GauntletError};

fn propose(
    profile: &Profile,
    mesh: &Mesh,
    left: bool,
    current: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Proposal>> {
    let Some(hand) = hand_frame(profile, left)? else {
        return Ok(None);
    };
    Proposal::propose(
        &mesh.positions,
        current,
        hand.root,
        hand.proper,
        hand.length,
        || hand.gauntlet(),
        stop,
    )
    .map_err(|error| match error {
        GauntletError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        GauntletError::PositionCount => invalid("Invalid gauntlet position count."),
        GauntletError::Measurement => invalid("Could not measure the gauntlet."),
        GauntletError::Seating => invalid("Could not seat the gauntlet."),
    })
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    left: bool,
    current: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(Proposal { rigid, mut seated }) = propose(profile, mesh, left, current, stop)? else {
        return Ok(None);
    };
    bound_correction(&rigid, &mesh.faces, &mut seated, stop)?;
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let before = scan(current, stop).map_err(author::failure)?.len();
    if before == 0 {
        return Ok(None);
    }
    let mut trial = seated.clone();
    clear_hand(&profile.body, mesh, &seated, &mut trial, stop)?;
    release::finish(&profile.body, mesh, &seated, &mut trial, stop)?;
    if scan(&trial, stop).map_err(author::failure)?.len() >= before {
        return Ok(None);
    }
    Ok(accepts(&surface, current, &trial, Samples::Gauntlet, stop)?.then_some(trial))
}
