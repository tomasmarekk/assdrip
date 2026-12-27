//! Rigid shoe orientation, separation and optional corrections. The editor
//! owns the temporary pose and discards it on cancellation or rejection.
pub mod detail;
use super::invoke;
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
pub(super) struct PairPart {
    start: usize,
    end: usize,
    name_end: usize,
}

#[derive(Clone, Copy, PartialEq)]
#[repr(u32)]
pub enum Partition {
    Probe,
    Hands,
    Feet,
    RepeatedHands,
    RepeatedFeet,
    Names,
    Available = 8,
    Gloves,
    Shoes,
    Named,
}

#[derive(Default)]
#[repr(C)]
pub struct DraftLayer {
    pub body: u8,
    pub source: u8,
    pub same: u8,
    pub motion: u8,
    pub linked: u8,
    pub adopt_body: u8,
    pub adopt_motion: u8,
    pub neckline: u8,
    pub pair: u8,
}

blood_layout!(DraftLayer: 9, 1, source: 1, same: 2, motion: 3, linked: 4, adopt_body: 5, adopt_motion: 6, neckline: 7, pair: 8);

pub struct Pair {
    pub axis: Option<usize>,
    pub sides: Vec<bool>,
}

#[repr(C)]
#[derive(Default)]
struct SoleSupport {
    low: DVec3,
    length: f64,
    tip: f64,
    rise: f64,
}

blood_layout!(SoleSupport: 48, 8, length: 24, tip: 32, rise: 40);
blood_layout!(PairPart: 24, 8, name_end: 16, end: 8);

blood_api! {
    fn ad_foot_support(
        points: &[DVec3], sides: &[u8], left: u32, origin: &DVec3, toe: &DVec3,
        plan: &mut SoleSupport, out: &mut [DVec3],
    ) -> u32;
    fn ad_foot_limit(rest: &[DVec3], points: &mut [DVec3], floor: &mut f64) -> u32;
    fn ad_foot_seat(
        points: &mut [DVec3], leg: &[DVec3], stop: &AtomicBool,
    ) -> u32;
    fn ad_draft_features(
        points: &[DVec3], faces: &[Face], parts: &[PairPart], names: &[u8], mode: u32,
        labels: &mut [u8], axis: &mut [DVec3], mid: &mut [f64], draft: &mut [DraftLayer],
    ) -> u32 as PairCall;
}

pub use crate::kernel::GeometryError as Rejected;

impl PairPart {
    pub(super) fn pack<'a>(
        parts: impl ExactSizeIterator<Item = (&'a str, &'a std::ops::Range<usize>)>,
    ) -> Option<(Vec<Self>, Vec<u8>)> {
        let mut ranges = super::reserved(parts.len()).ok()?;
        let mut names = Vec::new();
        for (name, faces) in parts {
            names.try_reserve(name.len()).ok()?;
            names.extend_from_slice(name.as_bytes());
            ranges.push(Self {
                start: faces.start,
                end: faces.end,
                name_end: names.len(),
            });
        }
        Some((ranges, names))
    }
}

pub fn partition<'a>(
    mesh: &Mesh,
    mode: Partition,
    parts: impl ExactSizeIterator<Item = (&'a str, &'a std::ops::Range<usize>)>,
    draft: &mut [DraftLayer],
) -> Result<Option<Pair>, &'static str> {
    use Partition::*;
    let failed = if mode == Available {
        "Cannot validate the garment layer."
    } else {
        "Cannot resolve the footwear geometry."
    };
    let (ranges, names) = PairPart::pack(parts).ok_or(failed)?;
    let n = mesh.positions.len();
    let mut labels = if matches!(mode, Probe | Available) {
        Vec::new()
    } else {
        super::allocate(n).ok_or(failed)?
    };
    let status = PairCall {
        points: &mesh.positions,
        faces: &mesh.faces,
        parts: &ranges,
        names: &names,
        mode: mode as u32,
        labels: &mut labels,
        axis: &mut [],
        mid: &mut [],
        draft,
    }
    .invoke()
    .ok_or(failed)?;
    if mode == Available {
        if status == 7 {
            return Err(
                "That garment was fitted to another body. Open it separately and resize a copy first.",
            );
        }
        let [row] = draft else { return Err(failed) };
        if status != 1
            || row.adopt_body > row.source
            || row.adopt_motion > row.linked
            || row.neckline > 1
            || row.pair > 1
        {
            return Err(failed);
        }
        return Ok(None);
    }
    let axis = match status {
        1 => return Ok(None),
        2 => None,
        3 => Some(0),
        4 => Some(2),
        5 => return Err("Cannot estimate the glove direction."),
        6 => return Err("Cannot inspect the glove cross-section."),
        _ => return Err(failed),
    };
    if labels.iter().any(|&v| v != 1 && v != 2) {
        return Err("Invalid pair labels.");
    }
    Ok(Some(Pair {
        axis,
        sides: labels.into_iter().map(|v| v == 2).collect(),
    }))
}

pub fn separation(mesh: &Mesh) -> Result<Option<(DVec3, f64)>, Rejected> {
    let mut axis = DVec3::ZERO;
    let mut mid = 0.;
    // SAFETY: repr(C) points and faces are read-only. Independent outputs
    // are used only when the solver returns a valid split plane.
    let status = PairCall {
        points: &mesh.positions,
        faces: &mesh.faces,
        parts: &[],
        names: &[],
        mode: 12,
        labels: &mut [],
        axis: std::slice::from_mut(&mut axis),
        mid: std::slice::from_mut(&mut mid),
        draft: &mut [],
    }
    .invoke();
    match status {
        Some(1) => Ok(None),
        Some(2) if axis.is_normalized() && mid.is_finite() => Ok(Some((axis, mid))),
        _ => Err(Rejected::Invalid),
    }
}

/// Measure one side without gathering its indices or vertices. Allocate
/// scratch only on the first correction. Discard the whole pose on error.
pub fn support(
    points: &[DVec3],
    mask: Option<(&[bool], bool)>,
    origin: DVec3,
    toe: DVec3,
    alternate: &mut Option<Vec<DVec3>>,
) -> Result<(), Rejected> {
    let (sides, left) = match mask {
        Some((sides, left)) if sides.len() == points.len() => {
            (super::flag_bytes(sides), u32::from(left))
        }
        Some(_) => return Err(Rejected::Invalid),
        None => (&[][..], 0),
    };
    let mut plan = SoleSupport::default();
    match ad_foot_support(points, sides, left, &origin, &toe, &mut plan, &mut []) {
        Some(1) => return Ok(()),
        Some(2) => (),
        _ => return Err(Rejected::Invalid),
    }
    let out = alternate.get_or_insert_with(Vec::new);
    if out.is_empty() {
        out.try_reserve_exact(points.len())
            .map_err(|_| Rejected::Invalid)?;
        out.extend_from_slice(points);
    }
    match ad_foot_support(points, sides, left, &origin, &toe, &mut plan, out) {
        Some(2) => Ok(()),
        _ => Err(Rejected::Invalid),
    }
}

/// Register against the initial pose, or reuse its floor after refinement.
pub fn limit(rest: &[DVec3], points: &mut [DVec3], floor: &mut f64) -> Result<(), Rejected> {
    match ad_foot_limit(rest, points, floor) {
        Some(1) => Ok(()),
        _ => Err(Rejected::Invalid),
    }
}

pub fn seat(points: &mut [DVec3], leg: [DVec3; 3], stop: &AtomicBool) -> Result<(), Rejected> {
    match ad_foot_seat(points, &leg, stop) {
        Some(1) => Ok(()),
        Some(2) => Err(Rejected::Cancelled),
        _ => Err(Rejected::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_orientation_and_cancelled_shaft_are_errors() {
        use crate::kernel::accessory::placement::Plan;
        let heading = |points: &[DVec3]| Plan::default().measure(points, DVec3::ZERO, DVec3::ZERO);
        assert!(heading(&[DVec3::NAN]).is_err());
        assert_eq!(heading(&[]).unwrap().evidence, 0);
        let mut points = [DVec3::ZERO, DVec3::Y];
        let leg = [DVec3::ZERO, DVec3::Y, DVec3::Y * 2.];
        assert_eq!(
            seat(&mut points, leg, &AtomicBool::new(true)),
            Err(Rejected::Cancelled)
        );
        assert_eq!(points, [DVec3::ZERO, DVec3::Y]);
        let mut scratch = None;
        support(&points, None, DVec3::ZERO, DVec3::Z, &mut scratch).unwrap();
        assert!(scratch.is_none());
        assert_eq!(
            support(&points, None, DVec3::NAN, DVec3::Z, &mut scratch),
            Err(Rejected::Invalid)
        );
        assert_eq!(
            support(
                &points,
                Some((&[], false)),
                DVec3::ZERO,
                DVec3::Z,
                &mut scratch
            ),
            Err(Rejected::Invalid)
        );
        assert!(scratch.is_none());
        seat(&mut points[..1], leg, &AtomicBool::new(true)).unwrap();
    }
}
