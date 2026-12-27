//! Final body-relative registration of a pending, normalized ensemble.
use super::{Fault, check, invoke};
use crate::{Face, Mesh, kernel::seams::buffer};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
struct Sleeve {
    offset: DVec3,
    elbow: DVec3,
    axis: DVec3,
    rotation: [f64; 4],
    bend: DVec3,
    stretch: DVec3,
    measured: u64,
}

#[repr(C)]
#[derive(Default)]
struct EnsembleScan {
    roots: usize,
    cuffs: usize,
    next: usize,
    mode: u32,
}

#[repr(C)]
#[derive(Default)]
struct EnsembleFit {
    sleeves: [Sleeve; 2],
    next: usize,
}

blood_layout!(Sleeve: 160, 8, measured: 152, elbow: 24);
blood_layout!(EnsembleScan: 32, 8, cuffs: 8, next: 16, mode: 24);
blood_layout!(EnsembleFit: 328, 8, next: 320);

blood_api! {
    fn ad_ensemble_source(
        source: &[DVec3], faces: &[Face], points: &mut [DVec3], roots: &mut [usize],
        gloves: &mut [usize], scan: &mut EnsembleScan,
    ) -> u32;
    fn ad_ensemble_register(
        body: &[DVec3], faces: &[Face], floor: f64, height: f64, joints: &[DVec3],
        points: &mut [DVec3], fit: &mut EnsembleFit,
    ) -> u32;
}

pub struct Source {
    pub points: Vec<DVec3>,
    pub gloves: Vec<usize>,
}

/// Keep the normalized mesh private across the optional connectivity pass.
/// A train or a pair of boots without loose bands needs no forest.
pub fn source(mesh: &Mesh, stop: &AtomicBool) -> Result<Option<Source>, Fault> {
    check(stop)?;
    let n = mesh.positions.len();
    let mut points = buffer(n)?;
    let mut scan = EnsembleScan::default();
    let mut gloves = Vec::new();
    let mut roots = Vec::new();
    loop {
        let before = (scan.mode, scan.next);
        let status = ad_ensemble_source(
            &mesh.positions,
            &mesh.faces,
            &mut points,
            &mut roots,
            &mut gloves,
            &mut scan,
        );
        // The first trap has precedence over a simultaneous stop. Later
        // face and detail pages are private until the final stop check.
        if before.0 == 0 && status.is_none() {
            return Err(Fault::Kernel);
        }
        check(stop)?;
        match status {
            Some(1) if gloves.iter().all(|&id| id < n) => {
                return Ok(Some(Source { points, gloves }));
            }
            Some(2) => return Ok(None),
            Some(3) if before.0 == 0 && scan.mode != 0 && scan.cuffs <= n && scan.roots <= n => {
                gloves = buffer(scan.cuffs)?;
                roots.try_reserve_exact(scan.roots)?;
                roots.extend(0..scan.roots);
                check(stop)?;
            }
            Some(4) if scan.next > before.1 && scan.next <= mesh.faces.len() => (),
            _ => return Err(Fault::Kernel),
        }
    }
}

/// Only publish the pending points when the whole call returns Ok(true).
pub fn register(
    body: &[DVec3],
    faces: &[Face],
    floor: f64,
    height: f64,
    joints: [DVec3; 4],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<bool, Fault> {
    let mut fit = EnsembleFit::default();
    loop {
        check(stop)?;
        let before = fit.next;
        let status = ad_ensemble_register(body, faces, floor, height, &joints, points, &mut fit);
        match status {
            Some(1) if fit.next == points.len() + 1 => return Ok(true),
            Some(2) if before == 0 => return Ok(false),
            Some(3) if fit.next > before && fit.next <= points.len() => (),
            _ => return Err(Fault::Kernel),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;
    #[test]
    fn exact_boundary_without_a_wrist_band_declines_the_candidate() {
        let mut points = [DVec3::new(0.25, 0.68, 0.)];
        let stop = AtomicBool::new(false);
        let faces = [Face {
            vertices: [VertexId(1); 3],
            slot: 0,
        }];
        let test = |faces: &[Face], p: &mut [DVec3], flag: &AtomicBool| {
            register(&[DVec3::Y], faces, 0., 1., [DVec3::ZERO; 4], p, flag)
        };
        assert_eq!(test(&[], &mut points, &stop), Ok(false));
        assert_eq!(test(&faces, &mut points, &stop), Err(Fault::Kernel));
        assert_eq!(
            test(&[], &mut points, &AtomicBool::new(true)),
            Err(Fault::Cancelled)
        );
    }
}
