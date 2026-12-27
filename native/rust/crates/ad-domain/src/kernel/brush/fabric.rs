//! Movement-map edits share the same sampled vertices as the other Studio tools.
//! The caller commits a new map only after validating the entire stroke.
use super::{KernelError, buffer, invoke, stroke::Failure};
use crate::{Bone, Skin, kernel::paths::assets::pack};
use glam::DVec3;
use std::collections::BTreeSet;

blood_api! {
    fn ad_fabric_preset(
        points: &[DVec3], skin: &Skin, names: &[u8], ends: &[u32],
        parents: &mut [u32], mask: &mut [u8],
    ) -> u32;
}

pub(super) fn flags<'a>(
    n: usize,
    frozen: impl IntoIterator<Item = &'a usize>,
) -> Result<Vec<u8>, KernelError> {
    if n > 5_000_000 {
        return Err(KernelError::Capacity);
    }
    let mut flags = buffer(n, 0)?;
    for &i in frozen {
        *flags.get_mut(i).ok_or(KernelError::Rejected)? = 1;
    }
    Ok(flags)
}

pub fn preset(
    points: &[DVec3],
    skin: &Skin,
    rig: &[Bone],
    frozen: &BTreeSet<usize>,
) -> Result<Vec<u8>, Failure> {
    let mut mask = flags(points.len(), frozen)?;
    let (names, ends) = pack(rig.iter().map(|b| &b.name)).ok_or(KernelError::Capacity)?;
    let mut parents = crate::kernel::reserved(rig.len()).map_err(|_| KernelError::Capacity)?;
    parents.extend(rig.iter().map(|b| b.parent.map_or(u32::MAX, |p| p.0)));
    // Both mutable tables are private scratch until the entire edit succeeds.
    match ad_fabric_preset(points, skin, &names, &ends, &mut parents, &mut mask) {
        Some(1) => Ok(mask),
        Some(3) => Ok(Vec::new()),
        Some(2) => Err(Failure::Flat),
        Some(_) => Err(KernelError::Rejected.into()),
        None => Err(KernelError::RuntimeFailure.into()),
    }
}
