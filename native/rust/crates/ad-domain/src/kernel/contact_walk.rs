//! Blood advances each BVH query up to its next nonempty output page.
//! The host owns the bounded scratch and the fallible output allocation.
use super::{contact::ScanError, invoke, nearest::Index};
use crate::{Face, FaceId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct FaceWork {
    visited: u32,
    tested: u32,
    crossed: u32,
}

#[derive(Default)]
#[repr(C)]
struct ProbeState {
    next: usize,
    pending: usize,
    visited: usize,
    tested: usize,
    node_start: usize,
    test_start: usize,
    compared: usize,
}

blood_layout!(ProbeState: 56, 8, node_start: 32, compared: 48);
blood_layout!(FaceWork: 12, 4, tested: 4, crossed: 8);

blood_api! {
    fn ad_probe_faces(
        points: &Index, cloth: &[DVec3],
        panels: &[Face], last: &mut [DVec3], changes: &mut [u8], limit: usize, radius: f64, cache: &mut [FaceWork],
        stack: &mut [usize], ids: &mut [FaceId], scan: &mut ProbeState, stop: &AtomicBool,
    ) -> usize as ProbeFacesCall;
}

/// A tracked scan lends its previous pose, change mask and per-face costs
/// exclusively. The caller invalidates all three on failure.
pub type Tracking<'a> = (&'a mut [DVec3], &'a mut [u8], &'a mut [FaceWork]);

pub enum Probe<'a> {
    Nearby(f64),
    Crossings {
        panels: &'a [Face],
        tracking: Tracking<'a>,
        limit: usize,
        first: usize,
    },
}

impl Probe<'_> {
    pub fn collect(
        self,
        b: Index<'_>,
        cloth: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<(Vec<FaceId>, usize, usize), ScanError> {
        use ScanError::{Allocation, Invalid, PairLimit};
        let (panels, (last, changes, cache), first, limit, radius) = match self {
            Self::Nearby(r) => (&[][..], Tracking::default(), 0, 0, r),
            Self::Crossings {
                panels,
                tracking,
                first,
                limit,
            } => (panels, tracking, first, limit, 0.),
        };
        let mut scan = ProbeState {
            next: first,
            ..Default::default()
        };
        let mut stack = [0; 64];
        let mut output = [FaceId(0); 1024];
        let mut found = Vec::new();
        let (end, bound) = if limit == 0 {
            (1, b.faces.len())
        } else {
            (panels.len(), panels.len())
        };
        while scan.next < end {
            let before = (scan.compared, scan.next, scan.visited);
            let count = ScanError::page(
                ProbeFacesCall {
                    points: &b,
                    cloth,
                    panels,
                    last,
                    changes,
                    limit,
                    radius,
                    cache,
                    stack: &mut stack,
                    ids: &mut output,
                    scan: &mut scan,
                    stop,
                }
                .invoke(),
            )?;
            let hits = output.get(..count).ok_or(Invalid)?;
            if scan.next > end
                || scan.pending > stack.len()
                || scan.compared > last.len()
                || (scan.compared, scan.next, scan.visited) <= before
                || hits.iter().any(|v| v.0 as usize >= bound)
            {
                return Err(Invalid);
            }
            found.try_reserve(count).map_err(|_| Allocation)?;
            found.extend_from_slice(hits);
            if limit != 0 && (scan.visited > 4 * limit || scan.tested > limit) {
                return Err(PairLimit);
            }
            if count == 0 && scan.next != end {
                return Err(Invalid);
            }
        }
        Ok((found, scan.visited, scan.tested))
    }
}
