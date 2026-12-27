//! The source frame is selected before cutting horizontal sections. A
//! missing origin cue is distinct from a runtime trap or a malformed frame.
use super::{Fault, check, grading::Rows, invoke};
use crate::{
    Mesh,
    kernel::{refit::Box3, seams::buffer},
};
use glam::{DMat3, DVec2, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Axis {
    Upper,
    Skirt,
    Legs,
    Sleeves,
    Outfit,
    Ground,
    Raised,
    Shoulders,
    Trial,
    Extended,
}

blood_layout!(Box3: 48, 8);

/// Immutable settings and the route accepted for the current source.
/// The kernel never receives a mesh owner, graphics handle or Rust enum.
#[repr(C)]
#[derive(Default)]
pub struct PatternRoute {
    pub low: f64,
    pub high: f64,
    pub cuff: f64,
    pub straighten: f64,
    pub points: usize,
    pub cut: u8,
    pub posed: u8,
    pub skip: u8,
    pub sleeves: u8,
    pub valid: u8,
    pub manual: u8,
    pub exact: u8,
    pub outfit: u8,
    pub stockings: u8,
    pub fastening: u8,
    pub refine: u8,
    pub correct: u8,
    pub compare: u8,
    pub relief: u8,
    pub probe: u8,
    pub armholes: u8,
    pub maximum: u64,
    pub lined: u8,
    pub balance: u8,
}

blood_layout!(PatternRoute: 72, 8, points: 32, cut: 40, valid: 44, armholes: 55, maximum: 56, lined: 64, balance: 65);

impl PatternRoute {
    pub fn plan(mut self, turns: u8, fitted: &[DVec3], arms: &[DVec3]) -> Result<Self, Fault> {
        // An invalid direction (5) is reported only when registration
        // reaches yaw. A manual placement never consumes that result.
        let cap = self.maximum;
        let lined = self.lined;
        let cut = self.cut;
        let route = std::slice::from_mut(&mut self);
        let code = ad_pattern_plan(turns, 0, &[], &[], route, fitted, arms);
        let eligible = self.outfit == 1 && self.maximum >= 4 && lined == 0;
        let bounded = self.maximum <= 8 && self.maximum <= cap;
        let valid = self.cut == cut && self.armholes <= 1 && self.balance <= u8::from(eligible);
        (matches!(code, Some(1..=5)) && bounded && valid)
            .then_some(self)
            .ok_or(Fault::Kernel)
    }
}

blood_api! {
    fn ad_pattern_orient(
        cut: u32, turns: u8, source: &Box3, points: &[DVec3],
        axis: &mut [DVec3], distances: &mut [f64], stop: &AtomicBool,
    ) -> u32;
    fn ad_pattern_plan(
        requested: u8, automatic: u8, rows: &[DVec2], ends: &[usize], route: &mut [PatternRoute],
        fitted: &[DVec3], arms: &[DVec3],
    ) -> u32;
    fn ad_pattern_apply(
        axis: &[DVec3], turns: u32, points: &mut [DVec3], stop: &AtomicBool,
    ) -> u32;
}

/// Keep the variable-size skirt scratch under a fallible host reservation.
pub fn frame(
    cut: Axis,
    turns: u8,
    source: Box3,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<(DMat3, u8)>, Fault> {
    use Axis::*;
    let mut depth = if matches!(cut, Skirt) && turns < 4 {
        check(stop)?;
        buffer(points.len())?
    } else {
        Vec::new()
    };
    let mut axis = [DVec3::ZERO; 3];
    let code = ad_pattern_orient(
        cut as u32, turns, &source, points, &mut axis, &mut depth, stop,
    );
    match code {
        Some(1) => (),
        Some(2) if matches!(cut, Ground | Raised | Shoulders | Extended) => return Ok(None),
        Some(3) => return Err(Fault::Cancelled),
        Some(4) if turns == 0 && matches!(cut, Upper | Sleeves | Outfit | Trial) => (),
        _ => return Err(Fault::Kernel),
    }
    let [x, y, z] = axis;
    let basis = DMat3::from_cols(x, y, z);
    if !basis.is_finite()
        || basis.determinant() != 1.
        || basis.transpose() * basis != DMat3::IDENTITY
    {
        return Err(Fault::Kernel);
    }
    Ok(Some((basis, u8::from(code == Some(4)))))
}

/// A missing direction is a user error. A rejected row layout is a kernel failure.
pub fn yaw(requested: u8, automatic: u8, sections: Option<&Rows>) -> Result<Option<u8>, Fault> {
    let (rows, ends) = sections.map_or((&[][..], &[][..]), |s| {
        (s.values.as_slice(), s.offsets.as_slice())
    });
    match ad_pattern_plan(requested, automatic, rows, ends, &mut [], &[], &[]) {
        Some(code @ 1..=4) => Ok(Some(code as u8 - 1)),
        Some(5) => Ok(None),
        _ => Err(Fault::Kernel),
    }
}

pub fn transformed(
    mesh: &Mesh,
    up: Option<DMat3>,
    turns: u8,
    stop: &AtomicBool,
) -> Result<Mesh, Fault> {
    check(stop)?;
    transform_owned(mesh.clone(), up, turns, stop)
}

/// Reuse the private upright mesh when yaw can only be chosen after
/// cutting its sections. A cancelled transformation drops the whole draft.
pub fn transform_owned(
    mut work: Mesh,
    up: Option<DMat3>,
    turns: u8,
    stop: &AtomicBool,
) -> Result<Mesh, Fault> {
    apply(&mut work.positions, up, turns, stop)?;
    Ok(work)
}

/// Rotate only the pending coordinates when a registration pass borrows
/// its face topology from the original mesh. Discard the draft on failure.
pub fn apply(
    positions: &mut [DVec3],
    up: Option<DMat3>,
    turns: u8,
    stop: &AtomicBool,
) -> Result<(), Fault> {
    check(stop)?;
    let basis = up.map(|v| [v.x_axis, v.y_axis, v.z_axis]);
    let axis = basis.as_slice().as_flattened();
    match ad_pattern_apply(axis, turns.into(), positions, stop) {
        Some(1) => Ok(()),
        Some(3) => Err(Fault::Cancelled),
        _ => Err(Fault::Kernel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_candidates_never_publish_their_partial_frame() {
        let stop = AtomicBool::new(true);
        let points = [DVec3::ZERO; 2049];
        for cut in [Axis::Skirt, Axis::Extended] {
            assert_eq!(
                frame(cut, 0, [-DVec3::ONE, DVec3::ONE], &points, &stop),
                Err(Fault::Cancelled)
            );
        }
        let mut original = [DVec3::X, DVec3::Y];
        assert_eq!(apply(&mut original, None, 1, &stop), Err(Fault::Cancelled));
        assert_eq!(original, [DVec3::X, DVec3::Y]);
    }

    #[test]
    fn yaw_rejects_malformed_sections_before_reporting_a_bad_direction() {
        let rows = Rows {
            offsets: vec![0; 121],
            values: Vec::new(),
        };
        assert_eq!(yaw(8, 0, Some(&rows)), Err(Fault::Kernel));
        assert_eq!(yaw(8, 0, None), Ok(None));
        assert_eq!(yaw(1, 4, None), Err(Fault::Kernel));
    }
}
