//! Candidate scans retain only extrema between calls. A later batch can
//! invalidate an opening, so only the final classification is committed.
use super::{
    Fault, candidate, check, invoke,
    skirt::{Oval, Range},
};
use crate::kernel::refit::Box3;
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
struct VestEdges {
    opening: [[f64; 12]; 2],
    neck: [f64; 2],
}

blood_layout!(VestEdges: 208, 8, neck: 192);
blood_layout!(Box3: 48, 8);
blood_layout!(Range: 80, 8);
blood_layout!(Oval: 32, 8);

blood_api! {
    fn ad_retention_bounds(
        points: &[DVec3], bounds: &mut Box3,
    ) -> u32;
    fn ad_retention_vest(
        bounds: &Box3, points: &[DVec3], edges: &mut VestEdges, axis: &mut DMat3,
    ) -> u32;
    fn ad_retention_chest(
        range: &Range, bounds: &Box3, trunk: &[Oval], close: u32, points: &[DVec3],
        output: &mut [DVec3],
    ) -> u32;
}

pub fn bounds(points: &[DVec3], stop: &AtomicBool) -> Result<Box3, Fault> {
    check(stop)?;
    let mut bounds = [*points.first().ok_or(Fault::Kernel)?; 2];
    super::batches(stop, points.chunks(8192), |batch| {
        ad_retention_bounds(batch, &mut bounds)
    })?;
    Ok(bounds)
}

pub(super) fn scan(
    points: &[DVec3],
    stop: &AtomicBool,
    mut probe: impl FnMut(&[DVec3]) -> Option<u32>,
) -> Result<bool, Fault> {
    check(stop)?;
    let mut found = false;
    for batch in points.chunks(2048) {
        check(stop)?;
        match probe(batch) {
            Some(3) => return Ok(false), // Definitive exclusion by size or a blocked core.
            result => found = candidate(result)?,
        }
    }
    Ok(found)
}

pub fn vest(bounds: Box3, points: &[DVec3], stop: &AtomicBool) -> Result<Option<DMat3>, Fault> {
    let mut edges = VestEdges {
        opening: [[1.; 12]; 2],
        neck: [0.5; 2],
    };
    let mut axis = DMat3::ZERO;
    let found = scan(points, stop, |batch| {
        // SAFETY: private, disjoint outputs are initialized and retained only
        // by the host. The next batch borrows the same fixed-size records.
        ad_retention_vest(&bounds, batch, &mut edges, &mut axis)
    })?;
    if found && (!axis.is_finite() || axis.determinant() != 1.) {
        return Err(Fault::Kernel);
    }
    Ok(found.then_some(axis))
}

pub fn chest(
    range: Range,
    trunk: &[Oval],
    close: bool,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>, Fault> {
    let extent = bounds(points, stop)?;
    super::map_points(points, 2048, stop, |_, batch, out| {
        ad_retention_chest(&range, &extent, trunk, close.into(), batch, out)
    })
}
