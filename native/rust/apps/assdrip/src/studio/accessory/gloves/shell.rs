//! A nearest-finger transfer can split a mitten or a plate when the fingers
//! spread. Use a smooth wrist hinge and interpolate between neighbouring
//! knuckles in the seated hand frame, independent of welds and tessellation.
use super::*;

use ad_domain::kernel::gloves::Shell;

pub(in crate::studio::accessory) fn shell_binding(
    profile: &Profile,
    points: &[DVec3],
    sides: &[bool],
    fit: ShellFit,
    stop: &AtomicBool,
) -> Result<Option<Skin>> {
    // At most two neighbouring fingers, the thumb, hand and wrist overlap.
    // Truncating a near-tie can pull tiny bevels apart on low-budget rigs.
    if profile.meta["max_garment_influences"].as_u64().unwrap_or(8) < 8 {
        return Ok(None);
    }
    if points.len() != sides.len() {
        return Err(invalid("Invalid glove side count."));
    }
    let shell = |left| {
        HandFrame::read(&profile.rig, left, fit == ShellFit::FingerRow)
            .map(|hand| hand.map(|h| h.shell).unwrap_or_default())
            .map_err(|_| invalid("Could not bind the glove shell."))
    };
    let hands = [shell(false)?, shell(true)?];
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: vec![0],
        influences: Vec::new(),
    };
    for (batch, mask) in points.chunks(1024).zip(sides.chunks(1024)) {
        ad_geometry::check(stop).map_err(author::failure)?;
        if !Shell::append(&hands, batch, mask, &mut skin)
            .map_err(|_| invalid("Could not bind the glove shell."))?
        {
            return Ok(None);
        }
    }
    Ok(Some(skin))
}
