//! Synchronous batches for bind-space garment transfer.
//! Blood consumes the checked topology in place, including the island end bits.
use super::{
    contour::Nodes,
    exact::Site,
    invoke,
    nearest::{Index, SurfaceHit},
    seams::Error,
    solver::{Outcome, Solver},
};
use crate::{Face, FaceId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Default, PartialEq)]
#[repr(C)]
pub struct Stats {
    pub adjusted: usize,
    pub largest: f64,
    first: usize,
    sweep: usize,
    changed: usize,
    attempt: usize,
    height: f64,
    width: f64,
    used: usize,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct MotionSum {
    sum: DVec3,
    total: f64,
}

blood_layout!(Stats: 72, 8, largest: 8, first: 16, sweep: 24, changed: 32, attempt: 40, height: 48, width: 56, used: 64);
blood_layout!(MotionSum: 32, 8, total: 24);

blood_api! {
    fn ad_resize_transport(
        points: &Index,
        source: &[DVec3], target: &[DVec3], rest: &[DVec3], members: &[u32], fixed: &[u8],
        hits: &mut [SurfaceHit], delta: &mut [DVec3], missing: &mut [u8], stop: &AtomicBool,
    ) -> u64 as ResizeTransport;
    fn ad_resize_smooth(
        offsets: &[u64], cols: &[u64],
        delta: &[DVec3], fixed: &[u8], missing: &[u8], points: &mut [DVec3],
        system: &mut [f64], x: &mut [f64], rp: &mut [f64], z: &mut [f64], stop: &AtomicBool,
    ) -> u32 as ResizeSmoothCall;
    fn ad_resize_protect(
        body: &[DVec3], rest: &[DVec3], faces: &[Face], fixed: &[u8], before: &[DVec3],
        points: &mut [DVec3], stats: &mut Stats, sites: &mut [Site], buckets: &mut [u32],
        grid: &mut [MotionSum], stop: &AtomicBool,
    ) -> u64 as ResizeRepair;
}

pub enum Fault {
    Collapsed(FaceId),
    Flipped(FaceId),
    Invalid,
    NoConvergence,
    Cancelled,
    Unassigned(Vec<usize>),
}

fn fault(code: Option<u64>, faces: usize) -> Fault {
    let Some(value) = code else {
        return Fault::Invalid;
    };
    let id = FaceId((value >> 32) as u32);
    if id.0 as usize >= faces {
        return Fault::Invalid;
    }
    match value as u32 {
        3 => Fault::Collapsed(id),
        4 => Fault::Flipped(id),
        _ => Fault::Invalid,
    }
}

/// Return the solved offsets, missing contacts and whether any island was rigid.
/// The unvisited value 2 and temporary outputs stay private until success.
pub fn transport(
    surface: &Index,
    [source, target]: [&[DVec3]; 2],
    rest: &[DVec3],
    graph: &super::topology::Compact,
    fixed: &[bool],
    hits: &mut [SurfaceHit],
    stop: &AtomicBool,
) -> Result<(Vec<DVec3>, Vec<u8>, bool), Fault> {
    let mut delta = super::filled(rest.len(), DVec3::ZERO).ok_or(Fault::Invalid)?;
    let mut missing = super::filled(rest.len(), 2).ok_or(Fault::Invalid)?;
    let code = ResizeTransport {
        points: surface,
        source,
        target,
        rest,
        members: graph.order(),
        fixed: super::flag_bytes(fixed),
        hits,
        delta: &mut delta,
        missing: &mut missing,
        stop,
    }
    .invoke();
    match code {
        Some(1 | 2) => Ok((delta, missing, code == Some(2))),
        Some(6) => Err(Fault::Cancelled),
        Some(x) if x as u32 == 5 => {
            let group = graph
                .groups()
                .nth((x >> 32) as usize)
                .ok_or(Fault::Invalid)?;
            let mut ids = Vec::new();
            ids.try_reserve_exact(group.len())
                .map_err(|_| Fault::Invalid)?;
            ids.extend(group);
            Err(Fault::Unassigned(ids))
        }
        Some(x) if x as u32 == 7 && (x >> 32) < rest.len() as u64 => {
            Err(Fault::Unassigned(vec![(x >> 32) as usize]))
        }
        _ => Err(fault(code, surface.faces.len())),
    }
}

/// Only publish the private trial on convergence of all three axes.
pub fn smooth(
    system: &mut Solver,
    delta: &[DVec3],
    fixed: &[bool],
    missing: &[u8],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Outcome {
    let Some((offsets, cols, [system, x, rp, z])) = system.buffers() else {
        return Outcome::Invalid;
    };
    Outcome::from_status(
        ResizeSmoothCall {
            offsets,
            cols,
            delta,
            fixed: super::flag_bytes(fixed),
            missing,
            points,
            system,
            x,
            rp,
            z,
            stop,
        }
        .invoke(),
    )
}

impl Stats {
    /// A false reply requests the initial snapshot before the first write.
    /// On any error the entire trial is private and must be discarded.
    pub fn protect(
        &mut self,
        [body, rest]: [&[DVec3]; 2],
        faces: &[Face],
        fixed: &[bool],
        before: &[DVec3],
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<bool, Fault> {
        let (mut sites, mut buckets, mut grid) = (Vec::new(), Vec::new(), Vec::new());
        let limit = rest.len().saturating_mul(8).min(u32::MAX as usize);
        loop {
            let code = ResizeRepair {
                body,
                rest,
                faces,
                fixed: super::flag_bytes(fixed),
                before,
                points,
                stats: self,
                sites: &mut sites,
                buckets: &mut buckets,
                grid: &mut grid,
                stop,
            }
            .invoke();
            match code {
                Some(1)
                    if self.adjusted <= rest.len()
                        && self.largest.is_finite()
                        && self.largest >= 0. =>
                {
                    return Ok(true);
                }
                Some(5) if before.is_empty() && !points.is_empty() => return Ok(false),
                Some(7) => return Err(Fault::NoConvergence),
                Some(8) => return Err(Fault::Cancelled),
                Some(x) if x as u32 == 6 => {
                    let need = (x >> 32) as usize;
                    if need <= sites.len() || need > limit || self.used > sites.len() {
                        return Err(Fault::Invalid);
                    }
                    // Grow only between borrows, keeping the populated prefix and
                    // site IDs intact. A new width reuses the same allocations.
                    let capacity = need.max(sites.len() * 2).min(limit);
                    if buckets.is_empty() {
                        buckets = super::allocate(Nodes::bucket_count(rest.len()))
                            .ok_or(Fault::Invalid)?;
                    }
                    super::resize_buffer(&mut sites, capacity).map_err(|_| Fault::Invalid)?;
                    super::resize_buffer(&mut grid, capacity).map_err(|_| Fault::Invalid)?;
                }
                _ => return Err(fault(code, faces.len())),
            }
        }
    }
}

/// A standalone displacement field starts at the same resampling step
/// with no triangles to repair. Only return the completed gather.
pub fn motion(
    rest: &[DVec3],
    proposed: &[DVec3],
    fixed: &[bool],
    width: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>, Error> {
    if !width.is_finite()
        || width < 1e-8
        || proposed.len() != rest.len()
        || fixed.len() != rest.len()
    {
        return Err(Error::Invalid);
    }
    let mut trial = super::allocate(rest.len()).ok_or(Error::Invalid)?;
    let mut state = Stats {
        width,
        ..Stats::default()
    };
    match state.protect([&[], rest], &[], fixed, proposed, &mut trial, stop) {
        Ok(true) => Ok(trial),
        Err(Fault::Cancelled) => Err(Error::Cancelled),
        _ => Err(Error::Invalid),
    }
}
