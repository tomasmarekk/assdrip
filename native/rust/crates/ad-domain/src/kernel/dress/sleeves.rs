//! Fit both dress sleeves to the rig. All writes are to a pending placement.
use super::{Body, Fault, buffer, check, invoke};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Region {
    lo: DVec3,
    hi: DVec3,
    count: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct Sleeve {
    top: DVec3,
    elbow: DVec3,
    pub end: DVec3,
    width: f64,
}

pub struct Pair {
    pub sides: [Sleeve; 2],
    pub mask: Vec<u8>,
}

blood_layout!(Region: 56, 8, count: 48, hi: 24);
blood_layout!(Sleeve: 80, 8, width: 72, elbow: 24, end: 48);

blood_api! {
    fn ad_dress_sleeve_source(
        points: &[DVec3], height: f64, scale: &mut f64, source: &mut [DVec3],
    ) -> u32;
    fn ad_dress_sleeve_map(
        sleeves: &[Sleeve], mask: &[u8], joints: &[DVec3], body: &Body, scale: f64,
        points: &mut [DVec3],
    ) -> u32;
    fn ad_dress_walk(
        body: &Body, calf: f64, points: &mut [DVec3],
    ) -> u32;
    fn ad_dress_sleeve_trace(
        points: &[DVec3], labels: &[usize], begin: u64, end: u64, regions: &mut [Region],
        sleeves: &mut [Sleeve], mask: &mut [u8],
    ) -> u32;
}

fn accepted(status: Option<u32>) -> Result<bool, Fault> {
    match status {
        Some(1) => Ok(true),
        Some(2) => Ok(false),
        _ => Err(Fault::Kernel),
    }
}

pub fn source(points: &[DVec3], height: f64) -> Result<Option<(Vec<DVec3>, f64)>, Fault> {
    let mut source = buffer(points.len(), DVec3::ZERO)?;
    let mut scale = 0.;
    // SAFETY: immutable source mesh, independent initialized outputs.
    let status = ad_dress_sleeve_source(points, height, &mut scale, &mut source);
    Ok(accepted(status)?.then_some((source, scale)))
}

pub fn trace(points: &[DVec3], labels: &[usize], stop: &AtomicBool) -> Result<Option<Pair>, Fault> {
    let n = points.len();
    if labels.len() != n {
        return Err(Fault::Kernel);
    }
    if n == 0 {
        return Ok(None);
    }
    let mut regions = buffer(n, Region::default())?;
    let mut sides = [Sleeve::default(), Sleeve::default()];
    let mut mask = buffer(n, 0)?;
    for begin in (0..n).step_by(2048) {
        check(stop)?;
        let end = (begin + 2048).min(n);
        // SAFETY: labels have the same 64-bit layout as Blood u64. Three
        // independent buffers live through every batch and the final scan.
        let status = ad_dress_sleeve_trace(
            points,
            labels,
            begin as u64,
            end as u64,
            &mut regions,
            &mut sides,
            &mut mask,
        );
        if !accepted(status)? {
            return Ok(None);
        }
    }
    Ok(Some(Pair { sides, mask }))
}

impl Pair {
    pub fn map(
        &self,
        joints: [DVec3; 6],
        body: Body,
        scale: f64,
        points: &mut [DVec3],
    ) -> Result<bool, Fault> {
        // SAFETY: borrowed rig and panel data are read-only. The pending
        // positions are exclusive and discarded by the caller on any failure.
        accepted(ad_dress_sleeve_map(
            &self.sides,
            &self.mask,
            &joints,
            &body,
            scale,
            points,
        ))
    }
}

pub fn walking_room(points: &mut [DVec3], body: Body, calf: f64) -> Result<(), Fault> {
    // SAFETY: body is immutable, only the borrowed positions can change.
    match ad_dress_walk(&body, calf, points) {
        Some(1) => Ok(()),
        _ => Err(Fault::Kernel),
    }
}
