//! Ordered self-intersection batches over borrowed mesh and BVH storage.
use super::{
    contact::{NodePair, ScanError},
    invoke,
    nearest::Index,
};
use crate::FaceId;
use ScanError::Invalid;
use std::sync::atomic::AtomicBool;

const BATCH: usize = 32;
pub const MAX_HITS: usize = BATCH * 8 * 8;

#[repr(C)]
struct PairTraversal {
    pending: usize,
    tested: usize,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct SelfHit {
    pub first: FaceId,
    pub second: FaceId,
    pub coplanar: u32,
}

blood_layout!(PairTraversal: 16, 8, tested: 8);
blood_layout!(SelfHit: 12, 4, second: 4, coplanar: 8);

blood_api! {
    fn ad_self_intersections(
        points: &Index, workers: usize, budget: usize, walk: &mut SelfWalk,
        jobs: &mut [NodePair], hits: &mut [SelfHit], stop: &AtomicBool,
    ) -> usize;
}

// A median tree needs at most two pending children per level.
#[repr(C)]
pub struct SelfWalk {
    state: PairTraversal,
    stack: [NodePair; 128],
}

blood_layout!(SelfWalk: 2064, 8, state: 0, stack: 16);

impl SelfWalk {
    pub fn begin(root: NodePair) -> Self {
        let mut stack = [[0; 2]; 128];
        stack[0] = root;
        Self {
            state: PairTraversal {
                pending: 1,
                tested: 0,
            },
            stack,
        }
    }

    pub fn pending(&self) -> bool {
        self.state.pending != 0
    }

    pub fn tested(&self) -> usize {
        self.state.tested
    }

    pub fn partition(
        index: &Index<'_>,
        workers: usize,
        stop: &AtomicBool,
    ) -> Result<Vec<NodePair>, ScanError> {
        // A sparse 128-way cut needs only its diagonal. For denser cuts,
        // resume directly in the new tail up to the triangular bound.
        let mut jobs = Vec::new();
        let mut walk = Self::begin([0, 0]);
        for capacity in [128, 1024, 128 * 129 / 2] {
            super::check_stop(stop, ScanError::Cancelled)?;
            let start = jobs.len();
            super::resize_buffer(&mut jobs, capacity).map_err(|_| ScanError::Allocation)?;
            let tail = &mut jobs[start..];
            let code = ad_self_intersections(index, workers, 0, &mut walk, tail, &mut [], stop);
            let count = ScanError::page(code)?;
            let rows = tail.get(..count).ok_or(Invalid)?;
            if walk.tested() != 0 || rows.iter().flatten().any(|&i| i >= index.nodes.len()) {
                return Err(Invalid);
            }
            if !walk.pending() {
                jobs.truncate(start + count);
                return Ok(jobs);
            }
            if count != tail.len() || walk.state.pending > walk.stack.len() {
                return Err(Invalid);
            }
        }
        Err(ScanError::PairLimit)
    }

    pub fn scan<'a>(
        &mut self,
        index: &Index<'_>,
        budget: usize,
        hits: &'a mut [SelfHit],
        stop: &AtomicBool,
    ) -> Result<&'a [SelfHit], ScanError> {
        let start = self.tested();
        let code = ad_self_intersections(index, 0, budget, self, &mut [], hits, stop);
        let count = ScanError::page(code)?;
        if self.state.pending > self.stack.len()
            || (count == 0 && self.pending() && self.tested() <= budget)
        {
            return Err(Invalid);
        }
        let tested = self.tested().checked_sub(start).ok_or(Invalid)?;
        let hits = hits.get(..count).ok_or(Invalid)?;
        (self.tested() <= budget.saturating_add(1)
            && count <= MAX_HITS
            && count <= tested
            && hits.iter().all(|hit| {
                hit.first < hit.second
                    && (hit.second.0 as usize) < index.faces.len()
                    && hit.coplanar <= 1
            }))
        .then_some(hits)
        .ok_or(Invalid)
    }
}
