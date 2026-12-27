//! Hand-local samples and the ordered, duplicate-free fingertip graph.
use super::{
    AtomicBool, DVec3, Face, LandmarkError, Ordering, Registration, Scan, Sections, invoke,
};
use crate::kernel::{flag_bytes, resize_buffer};

#[derive(Default)]
#[repr(C)]
struct LandmarkGraph {
    low: DVec3,
    high: DVec3,
    axis: DVec3,
    origin: DVec3,
    phase: usize,
    cursor: usize,
    read: usize,
    write: usize,
    count: usize,
    active: usize,
    scan: Scan,
}

blood_layout!(LandmarkGraph: 488, 8, phase: 96, high: 24, active: 136, scan: 144);

blood_api! {
    fn ad_landmark_graph(
        points: &mut [DVec3], rigid: &mut [DVec3], sides: &[u8], faces: &[Face], left: u32,
        body: &[DVec3], joints: &[DVec3],
        fit: &mut Registration, g: &mut LandmarkGraph, buckets: &mut [u32],
        samples: &mut [DVec3], ids: &mut [u32], offsets: &mut [usize], links: &mut [usize],
    ) -> u32 as GraphCall;
}

fn buffer<T: Default + Clone>(len: usize) -> Result<Vec<T>, LandmarkError> {
    crate::kernel::allocate(len).ok_or(LandmarkError::Section)
}

/// The two surfaces are private candidates. Discard both on error.
pub struct Hand<'a> {
    pub left: bool,
    pub faces: &'a [Face],
    pub sides: &'a [bool],
    pub body: &'a [DVec3],
}

impl Hand<'_> {
    pub fn orient(
        self,
        points: &mut [DVec3],
        rigid: &mut [DVec3],
        fit: &mut Registration,
        lookup: impl Fn() -> Option<[DVec3; 12]>,
        stop: &AtomicBool,
    ) -> Result<(), LandmarkError> {
        use LandmarkError::*;
        let mut state = LandmarkGraph::default();
        let mut buckets = Vec::new();
        let mut samples = Vec::new();
        let mut ids = Vec::new();
        let mut edges = Sections::default();
        let mut joints: Option<[DVec3; 12]> = None;
        loop {
            if state.phase == 1 {
                // Add at most a page of cells, even on densely sampled scans.
                let goal = state.active.min(state.count + 4096);
                resize_buffer(&mut samples, goal).map_err(|_| Section)?;
                resize_buffer(&mut edges.offsets, goal + 1).map_err(|_| Section)?;
            }
            let progress = |s: &LandmarkGraph| (s.phase, s.cursor, s.read, s.scan.step);
            let before = progress(&state);
            // Points and the rigid control are disjoint. Only phase 8 writes
            // either surface. No graph storage is live during interpolation.
            let status = (GraphCall {
                points,
                rigid,
                sides: flag_bytes(self.sides),
                faces: self.faces,
                left: self.left.into(),
                body: self.body,
                joints: joints.as_slice().as_flattened(),
                fit,
                g: &mut state,
                buckets: &mut buckets,
                samples: &mut samples,
                ids: &mut ids,
                offsets: &mut edges.offsets,
                links: &mut edges.links,
            })
            .invoke();
            match status {
                Some(1) => return Ok(()),
                Some(2) if before.0 == 8 && state.cursor == points.len() => return Ok(()),
                Some(5) => return Err(Direction),
                Some(3 | 4) if progress(&state) > before => {}
                _ if before.0 == 8 => return Err(Interpolation),
                _ => return Err(Section),
            }
            if state.phase == 6 && !(state.scan.step < state.scan.total && state.scan.total <= 40) {
                return Err(Section);
            }
            if status != Some(4) && stop.load(Ordering::Relaxed) {
                return Err(Cancelled);
            }
            if state.phase == before.0 {
                continue;
            }
            match state.phase {
                1 if state.active <= points.len() => {
                    buckets = buffer(46 * 46 * 46)?;
                    ids = buffer(points.len())?;
                }
                2 if state.count <= samples.len() => {
                    buckets = Vec::new();
                    samples.truncate(state.count);
                    edges.offsets.truncate(state.count + 1);
                    edges.offsets.fill(0);
                }
                3 => {}
                4 if state.write <= 6 * self.faces.len() => edges.links = buffer(state.write)?,
                5 => ids.fill(0),
                6 if state.cursor == samples.len() && state.write <= edges.links.len() => {
                    ids = Vec::new();
                    edges.links.truncate(state.write);
                }
                7 => {
                    edges = Sections::default();
                    joints = lookup();
                }
                8 if (12..=27).contains(&fit.count) && fit.count.is_multiple_of(3) => {
                    samples = Vec::new();
                }
                _ => return Err(Section),
            }
        }
    }
}

// The independent registration fixture supplies its own measured row,
// before the end-to-end test repeats the search on a triangulated hand.
#[cfg(garment_differential)]
pub fn register_row(
    fit: &mut Registration,
    row: super::Row,
    samples: &[DVec3],
    body: &[DVec3],
    joints: Option<[DVec3; 12]>,
) -> bool {
    let n = samples.len();
    let mut g = LandmarkGraph {
        phase: 7,
        cursor: n,
        count: n,
        scan: Scan {
            best: row,
            step: 20,
            total: 20,
            ..Default::default()
        },
        ..Default::default()
    };
    let status = (GraphCall {
        points: &mut vec![DVec3::ZERO; n],
        rigid: &mut vec![DVec3::ZERO; n],
        sides: &vec![0; n],
        faces: &[],
        left: 0,
        body,
        joints: joints.as_slice().as_flattened(),
        fit,
        g: &mut g,
        buckets: &mut [],
        samples: &mut samples.to_vec(),
        ids: &mut [],
        offsets: &mut [],
        links: &mut [],
    })
    .invoke();
    match status {
        Some(1) => false,
        Some(3) if g.phase == 8 => true,
        _ => panic!("invalid glove registration status: {status:?}"),
    }
}
