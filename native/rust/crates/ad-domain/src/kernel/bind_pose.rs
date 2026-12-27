//! Fitting-pose work stays private until both body and garment succeed.
use super::{
    contour::Nodes,
    exact::Site,
    invoke,
    nearest::Index,
    panel::{Stencil, Weight},
};
use crate::{Influence, Skeleton, Skin};
use glam::{DMat4, DVec3};
use std::sync::atomic::AtomicBool;

// Six joints in character order (shoulder, elbow and wrist on each side).
#[repr(C)]
pub struct ArmFrame {
    pub joints: [[[f64; 3]; 3]; 2],
    pub palette: [DMat4; 5],
    pub pitch: f64,
}
blood_layout!(ArmFrame: 792, 8, palette: 144, pitch: 784);

blood_api! {
    fn ad_bind_sample(
        body: &Index, weights: &[f64], sites: &[Site], pitch: f64, samples: &mut [f64],
    ) -> u32;
    fn ad_bind_pose(
        frame: &mut ArmFrame, groups: &mut [usize], names: &[u8], ends: &[u32],
        rest: &[DVec3], pose: &[f64], offsets: &[u32], skin: &[Influence],
        points: &mut [DVec3], weights: &mut [f64], stop: &AtomicBool,
    ) -> u32 as BindCall;
    fn ad_bind_restore(
        inverse: &[f64], samples: &[f64], nodes: &[Weight], points: &mut [DVec3], stop: &AtomicBool,
    ) -> u32;
}

pub struct Arms {
    pub frame: ArmFrame,
    pub groups: Vec<usize>,
    pub moved: bool,
}

impl Arms {
    pub fn from_rig(rig: &Skeleton, pose: &[[f64; 4]]) -> Result<Self, &'static str> {
        const INVALID: &str = "This body has no compatible arm joints.";
        let (names, ends) =
            super::paths::assets::pack(rig.0.iter().map(|b| &b.name)).ok_or(INVALID)?;
        let mut groups = super::reserved(rig.0.len()).map_err(|_| INVALID)?;
        let mut rest = super::reserved(rig.0.len()).map_err(|_| INVALID)?;
        for b in &rig.0 {
            rest.push(b.bind.w_axis.truncate());
            groups.push(b.parent.map_or(usize::MAX, |p| p.0 as usize));
        }
        let mut frame = ArmFrame {
            joints: [[[0.; 3]; 3]; 2],
            palette: [DMat4::ZERO; 5],
            pitch: 0.,
        };
        let status = BindCall {
            frame: &mut frame,
            groups: &mut groups,
            names: &names,
            ends: &ends,
            rest: &rest,
            pose: pose.as_flattened(),
            offsets: &[],
            skin: &[],
            points: &mut [],
            weights: &mut [],
            stop: &AtomicBool::new(false),
        }
        .invoke();
        let moved = match status {
            Some(3) => {
                return Err("Reset the fitting pose and move the arms closer to the sleeves.");
            }
            Some(n @ (1 | 2))
                if frame.pitch.is_finite() && frame.pitch > 0. && groups.iter().all(|&g| g < 5) =>
            {
                n == 1
            }
            _ => return Err(INVALID),
        };
        Ok(Self {
            frame,
            groups,
            moved,
        })
    }

    pub fn pose(
        &mut self,
        skin: &Skin,
        points: &mut [DVec3],
        weights: &mut [[f64; 5]],
        stop: &AtomicBool,
    ) -> bool {
        BindCall {
            frame: &mut self.frame,
            groups: &mut self.groups,
            names: &[],
            ends: &[],
            rest: &[],
            pose: &[],
            offsets: &skin.offsets,
            skin: &skin.influences,
            points,
            weights: weights.as_flattened_mut(),
            stop,
        }
        .invoke()
            == Some(1)
    }
}

pub fn sample(
    body: &Index,
    weights: &[[f64; 5]],
    grid: &Nodes,
    pitch: f64,
    first: usize,
    out: &mut [[f64; 5]],
) -> bool {
    let Some(sites) = grid.sites().get(first..first.saturating_add(out.len())) else {
        return false;
    };
    ad_bind_sample(
        body,
        weights.as_flattened(),
        sites,
        pitch,
        out.as_flattened_mut(),
    ) == Some(1)
}

pub fn restore(
    inverse: &[DMat4; 5],
    samples: &[[f64; 5]],
    nodes: &[Stencil],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> bool {
    ad_bind_restore(
        crate::kernel::matrix_scalars(inverse),
        samples.as_flattened(),
        nodes.as_flattened(),
        points,
        stop,
    ) == Some(1)
}
