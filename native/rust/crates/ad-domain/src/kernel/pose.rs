//! Interpolation ABI declared by the generated ad_core.h.
use super::invoke;
use crate::{Samples, Skeleton};
use glam::DMat4;

blood_api! {
    fn ad_pose(
        samples: &[f64], parents: &[u64], rate_num: u32, rate_den: u32, seconds: f64,
        output: &mut [f64],
    ) -> u32;
}

pub(crate) fn interpolate(clip: &Samples, rig: &Skeleton, seconds: f64) -> Option<Vec<DMat4>> {
    const { assert!(size_of::<DMat4>() == 16 * size_of::<f64>()) }
    let bones = rig.0.len();
    if clip.bones as usize != bones || bones == 0 || !seconds.is_finite() || seconds < 0. {
        return None;
    }

    // Reserve a sentinel outside the range of BoneId so even an invalid
    // u32::MAX parent reaches the hierarchy check instead of becoming a root.
    let mut parents = super::reserved(bones).ok()?;
    parents.extend(
        rig.0
            .iter()
            .map(|b| b.parent.map_or(u64::MAX, |p| p.0 as u64)),
    );
    let mut output = super::filled(bones, DMat4::ZERO)?;
    // SAFETY: DMat4 is repr(C) with four consecutive DVec4 columns. Both
    // lengths count scalar f64 values. The slices remain live, the output
    // has its own storage and the synchronous kernel retains no pointers.
    let status = ad_pose(
        crate::kernel::matrix_scalars(&clip.globals),
        &parents,
        clip.rate_num,
        clip.rate_den,
        seconds,
        crate::kernel::matrix_scalars_mut(&mut output),
    )?;
    (status == 1).then_some(output)
}
