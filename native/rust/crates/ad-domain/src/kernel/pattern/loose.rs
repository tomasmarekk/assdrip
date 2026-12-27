//! Detached sleeves and their trim are classified by connected component.
//! Unmatched outfits retain the original coordinate frame for the next fit.
use super::{Fault, PatternPage, check, ground::Islands, invoke};
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

#[derive(Default)]
#[repr(C)]
struct Fit {
    turn: DMat3,
    center: DVec3,
    pivot: DVec3,
    scale: f64,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct Sleeve {
    start: DVec3,
    delta: DVec3,
    root: DVec3,
    elbow: DVec3,
    wrist: DVec3,
    rotation: DMat3,
    scale: f64,
}

blood_layout!(Fit: 128, 8, center: 72, pivot: 96, scale: 120);
blood_layout!(Sleeve: 200, 8, rotation: 120, delta: 24, scale: 192);

blood_api! {
    fn ad_loose_plan(
        points: &[DVec3], ids: &[usize], ends: &[usize], joints: &[DVec3], height: f64,
        high: f64, fit: &mut Fit, arms: &mut [Sleeve], labels: &mut [u8],
        output: &mut [DVec3], page: &mut PatternPage,
    ) -> u32 as LoosePlanCall;
}

pub fn fit_panels(
    points: &[DVec3],
    groups: &Islands,
    joints: [[DVec3; 3]; 2],
    height: f64,
    high: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>, Fault> {
    check(stop)?;
    let mut labels = crate::kernel::seams::buffer(points.len())?;
    let mut fit = Fit::default();
    let mut arms = [Sleeve::default(); 2];
    let joints = joints.as_flattened();
    super::fit_pages(points.len(), Vec::new(), stop, |output, page| {
        Ok(LoosePlanCall {
            points,
            ids: &groups.ids,
            ends: &groups.ends,
            joints,
            height,
            high,
            fit: &mut fit,
            arms: &mut arms,
            labels: &mut labels,
            output,
            page,
        }
        .invoke())
    })
}
