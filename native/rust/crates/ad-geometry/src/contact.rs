//! Full resolution body–garment checks. All internal distances are metres.
//! A local signed sample is only evidence near a reliably oriented surface.
//! Neither that sample nor the area of affected faces represents a volume.
use super::*;
use ad_domain::{
    Skeleton, VertexId,
    kernel::{
        contact::{self as kernel, FacePair},
        contact_walk::{FaceWork, Probe, Tracking},
        intersections::{self, SelfHit},
        refit,
    },
};
use glam::DMat4;
pub use kernel::audit::{Adjustment, Decision};
use kernel::{AuditSelection, Scan};
use std::sync::atomic::AtomicUsize;

fn workers(n: usize) -> usize {
    if n < 32_768 {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8)
    }
}

// Workers take independent ranges as they become available. Collect
// in input order so downstream constraints remain deterministic.
fn ordered_jobs<T: Send>(
    workers: usize,
    n: usize,
    run: impl Fn(usize) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut work = Vec::new();
        for _ in 0..workers {
            work.push(
                std::thread::Builder::new()
                    .spawn_scoped(scope, || -> Result<_> {
                        let mut out = Vec::new();
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= n {
                                break;
                            }
                            match run(i) {
                                Ok(value) => out.push((i, value)),
                                Err(error) => {
                                    next.store(n, Ordering::Relaxed);
                                    return Err(error);
                                }
                            }
                        }
                        Ok(out)
                    })
                    .map_err(|_| Failure::NoConvergence)?,
            );
        }
        let mut results = Vec::with_capacity(n);
        for worker in work {
            results.extend(worker.join().map_err(|_| Failure::NoConvergence)??);
        }
        results.sort_unstable_by_key(|(i, _)| *i);
        Ok(results.into_iter().map(|(_, value)| value).collect())
    })
}

// Bound pathological overlaps while allowing the same per-face work
// on explicitly requested dense meshes as on 250k working meshes.
fn pair_limit(faces: usize) -> usize {
    faces.clamp(250_000, 2_000_000) * 16
}
type Tri = [DVec3; 3];

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Kind {
    Nearby,
    Touch,
    Crossing,
    Inside,
}
#[derive(Debug, Copy, Clone)]
pub struct Finding {
    pub garment: FaceId,
    pub body: FaceId,
    pub vertex: VertexId,
    pub kind: Kind,
}
#[derive(Debug, Default, Clone)]
pub struct Report {
    pub crossings: usize,
    pub touches: usize,
    pub nearby: usize,
    pub faces: usize,
    pub percent: f64,
    pub depth_mm: f64,
    pub minimum_mm: f64,
    pub unknown: usize,
    pub stretch: f64,
    pub stretch_edge: Option<(FaceId, [VertexId; 2])>,
    pub cloth_pairs: usize,
    pub cloth_example: Option<[FaceId; 2]>,
    pub focus: Option<Finding>,
}
impl Report {
    pub fn frame(&self) -> kernel::audit::Frame {
        kernel::audit::Frame {
            depth: self.depth_mm,
            minimum: self.minimum_mm,
            percent: self.percent,
            stretch: self.stretch,
            crossings: self.crossings,
            touches: self.touches,
            folds: self.cloth_pairs,
        }
    }
    pub fn assess(&self, before: &Self, change: Adjustment<'_>) -> Result<Decision> {
        kernel::audit::assess(&before.frame(), &self.frame(), change).ok_or(Failure::InvalidInput)
    }

    pub fn worse_than(&self, other: &Self) -> bool {
        self.depth_mm
            .total_cmp(&other.depth_mm)
            .then(self.crossings.cmp(&other.crossings))
            .then(self.touches.cmp(&other.touches))
            .then(self.percent.total_cmp(&other.percent))
            .then(other.minimum_mm.total_cmp(&self.minimum_mm))
            .is_gt()
    }
}

/// Transverse crossing only. Coincident surfaces and touching edges are
/// handled separately by the complete contact scan.
pub fn crosses(a: Tri, b: Tri) -> bool {
    // The single-pair API shares the same classifier as the batched walk.
    // A collapsed input cannot produce a transverse cut.
    let points = [a[0], a[1], a[2], b[0], b[1], b[2]];
    let faces = [[0, 1, 2], [3, 4, 5]].map(|ids| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    });
    let index = Index {
        points: &points,
        faces: &faces,
        order: &[0, 1],
        flags: &[],
        nodes: &[Node::leaf(DVec3::ZERO, DVec3::ZERO, &(0..2))],
    };
    intersections::SelfWalk::begin([0, 0])
        .scan(
            &index,
            1,
            &mut [SelfHit::default()],
            &AtomicBool::new(false),
        )
        .is_ok_and(|hits| hits.first().is_some_and(|h| h.coplanar == 0))
}

impl Surface<'_> {
    fn self_batch(
        &self,
        root: [usize; 2],
        stop: &AtomicBool,
        mut found: impl FnMut(&[SelfHit]) -> Result<()>,
    ) -> Result<usize> {
        let limit = pair_limit(self.mesh.faces.len());
        let index = self.query_index();
        let mut walk = intersections::SelfWalk::begin(root);
        let mut hits = [SelfHit::default(); intersections::MAX_HITS];
        while walk.pending() {
            let results = walk.scan(&index, limit, &mut hits, stop)?;
            if !results.is_empty() {
                found(results)?;
            }
            if walk.tested() > limit {
                return Err(Failure::PairLimit);
            }
        }
        Ok(walk.tested())
    }

    /// Every point in an overlap is significant, even across a shared
    /// edge. Process independent node pairs concurrently on large meshes
    /// and replay their findings in the exact original order for repair.
    pub(super) fn self_intersections(
        &self,
        stop: &AtomicBool,
        mut found: impl FnMut(FaceId, FaceId, bool),
    ) -> Result<()> {
        self.self_batches(stop, |hits| {
            for hit in hits {
                found(hit.first, hit.second, hit.coplanar != 0);
            }
            Ok(())
        })
    }

    fn self_batches(
        &self,
        stop: &AtomicBool,
        mut found: impl FnMut(&[SelfHit]) -> Result<()>,
    ) -> Result<()> {
        let n = self.mesh.faces.len();
        let workers = workers(n);
        if workers == 1 {
            return self.self_batch([0, 0], stop, found).map(|_| ());
        }
        let jobs = intersections::SelfWalk::partition(&self.query_index(), workers, stop)?;
        let limit = pair_limit(n);
        let tests = AtomicUsize::new(0);
        // Keep buffering bounded even on heavily overlapping input. Once
        // full, stream the remaining ranges sequentially in the same order.
        let buffered = AtomicUsize::new(0);
        const MAX_HITS: usize = 262_144;
        let batches = ordered_jobs(workers, jobs.len(), |i| {
            if buffered.load(Ordering::Relaxed) >= MAX_HITS {
                return Ok(None);
            }
            let mut pairs = Vec::new();
            let count = self.self_batch(jobs[i], stop, |hits| {
                let keep = hits.len().min(MAX_HITS - pairs.len());
                pairs
                    .try_reserve(keep)
                    .map_err(|_| Failure::NoConvergence)?;
                pairs.extend_from_slice(&hits[..keep]);
                Ok(())
            })?;
            if pairs.len() >= MAX_HITS
                || buffered.fetch_add(pairs.len(), Ordering::Relaxed) + pairs.len() > MAX_HITS
            {
                buffered.store(MAX_HITS, Ordering::Relaxed);
                return Ok(None);
            }
            if tests.fetch_add(count, Ordering::Relaxed) + count > limit {
                return Err(Failure::PairLimit);
            }
            Ok(Some(pairs))
        })?;
        let mut tested = tests.into_inner();
        for (root, batch) in jobs.into_iter().zip(batches) {
            check(stop)?;
            if let Some(pairs) = batch {
                for hits in pairs.chunks(intersections::MAX_HITS) {
                    check(stop)?;
                    found(hits)?;
                }
            } else {
                tested += self.self_batch(root, stop, &mut found)?;
                if tested > limit {
                    return Err(Failure::PairLimit);
                }
            }
        }
        Ok(())
    }
}

impl From<kernel::ScanError> for Failure {
    fn from(error: kernel::ScanError) -> Self {
        match error {
            kernel::ScanError::Invalid => Self::InvalidInput,
            kernel::ScanError::Cancelled => Self::Cancelled,
            kernel::ScanError::PairLimit => Self::PairLimit,
            kernel::ScanError::Allocation => Self::NoConvergence,
        }
    }
}

impl From<refit::FaceError> for Failure {
    fn from(error: refit::FaceError) -> Self {
        match error {
            refit::FaceError::InvalidInput => Self::InvalidInput,
            refit::FaceError::Collapsed(index) => Self::CollapsedFace(FaceId(index as u32)),
            refit::FaceError::Cancelled => Self::Cancelled,
        }
    }
}

fn prepare_boxes(boxes: &mut Vec<Box3>, len: usize) -> Result<()> {
    if boxes.len() != len {
        boxes
            .try_reserve_exact(len.saturating_sub(boxes.len()))
            .map_err(|_| Failure::NoConvergence)?;
        boxes.resize(len, [DVec3::ZERO; 2]);
    }
    Ok(())
}

impl<'a> Surface<'a> {
    /// Strict crossings only, using the existing BVH. Each face of the other
    /// mesh appears once even when it cuts through multiple folds.
    pub fn crossed_faces(&self, other: &Mesh, stop: &AtomicBool) -> Result<Vec<FaceId>> {
        self.crossed_faces_at(other, &other.positions, stop)
    }

    /// Check a placement without cloning the source's corners, UVs and weights.
    pub fn crossed_faces_at(
        &self,
        other: &Mesh,
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<FaceId>> {
        self.scan_crossings(other, points, stop)
    }

    /// Recheck the same topology against this fixed obstacle after local
    /// corrections. Both meshes are borrowed for the whole series. A cached
    /// answer is valid only if all three positions match exactly.
    pub fn track_crossings(
        &self,
        topology: &Mesh,
    ) -> impl FnMut(&[DVec3], &AtomicBool) -> Result<Vec<FaceId>> {
        let mut last = Vec::new();
        let mut changes = Vec::new();
        let mut work = vec![FaceWork::default(); topology.faces.len()];
        move |points, stop| {
            let result = self
                .scan_range(
                    topology,
                    points,
                    stop,
                    || {
                        changes.resize(last.len(), 0);
                        (&mut last, &mut changes, &mut work)
                    },
                    0..topology.faces.len(),
                )
                .map(|(hits, _, _)| hits);
            // A failed pass may have overwritten both coordinates and costs.
            if result.is_err() {
                last.clear();
                changes.clear();
            } else if last.is_empty() {
                last.extend_from_slice(points);
            }
            result
        }
    }

    fn scan_crossings(
        &self,
        other: &Mesh,
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<FaceId>> {
        let n = other.faces.len();
        let workers = workers(n);
        if workers == 1 {
            return self
                .scan_range(other, points, stop, Default::default, 0..n)
                .map(|(hits, _, _)| hits);
        }
        let width = n.div_ceil(4 * workers);
        let limit = pair_limit(n);
        let visited = AtomicUsize::new(0);
        let tests = AtomicUsize::new(0);
        let batches = ordered_jobs(workers, n.div_ceil(width), |i| {
            let first = i * width;
            let (hits, v, t) = self.scan_range(
                other,
                points,
                stop,
                Default::default,
                first..(first + width).min(n),
            )?;
            if visited.fetch_add(v, Ordering::Relaxed) + v > 4 * limit
                || tests.fetch_add(t, Ordering::Relaxed) + t > limit
            {
                return Err(Failure::PairLimit);
            }
            Ok(hits)
        })?;
        Ok(batches.into_iter().flatten().collect())
    }

    fn scan_range<'t>(
        &self,
        other: &Mesh,
        points: &[DVec3],
        stop: &AtomicBool,
        tracking: impl FnOnce() -> Tracking<'t>,
        range: std::ops::Range<usize>,
    ) -> Result<(Vec<FaceId>, usize, usize)> {
        check(stop)?;
        if points.len() != other.positions.len() {
            return Err(Failure::InvalidInput);
        }
        let probe = Probe::Crossings {
            panels: &other.faces[..range.end],
            tracking: tracking(),
            limit: pair_limit(other.faces.len()),
            first: range.start,
        };
        Ok(probe.collect(self.query_index(), points, stop)?)
    }

    /// Candidate face IDs for repeated local edits within a bounded distance
    /// of the supplied triangle. As in crossed_faces, the narrow phase must
    /// still test the individual triangles.
    pub fn nearby_faces(&self, tri: Tri, radius: f64, stop: &AtomicBool) -> Result<Vec<FaceId>> {
        Ok(Probe::Nearby(radius)
            .collect(self.query_index(), &tri, stop)?
            .0)
    }

    /// Refit the existing partition, preserving face and vertex identities.
    pub fn set_pose(&mut self, positions: Vec<DVec3>, stop: &AtomicBool) -> Result<()> {
        self.refit(Cow::Owned(positions), stop)
    }

    // Preserve the topology, face IDs and partition across the entire clip.
    fn refit(&mut self, points: Cow<'a, [DVec3]>, stop: &AtomicBool) -> Result<()> {
        if points.len() != self.mesh.positions.len() {
            return Err(Failure::InvalidInput);
        }
        // Invalid coordinates outrank cancellation and allocation failures.
        // On the first pose ask Blood to validate before reserving scratch.
        // Already-sized buffers are safe to reuse without a preflight.
        let boxes = &mut self.face_scratch;
        let staged = &mut self.node_scratch;
        let cancelled = stop.load(Ordering::Relaxed);
        if cancelled || boxes.len() != self.mesh.faces.len() || staged.len() != self.nodes.len() {
            refit::stage(&points, &[], &[], &[], &mut [], &mut [], stop)?;
            if cancelled {
                return Err(Failure::Cancelled);
            }
            prepare_boxes(boxes, self.mesh.faces.len())?;
            prepare_boxes(staged, self.nodes.len())?;
        }
        refit::stage(
            &points,
            &self.mesh.faces,
            &self.nodes,
            &self.order,
            boxes,
            staged,
            stop,
        )?;
        for (node, &[low, high]) in self.nodes.to_mut().iter_mut().zip(staged.iter()) {
            node.low = low;
            node.high = high;
        }
        self.points = points;
        Ok(())
    }
}

/// Check candidate positions against *identities* of existing intersections.
/// Trading an old contact for a new one elsewhere is still a regression.
/// The broad phase reuses the initial partition and refits just its bounds.
pub struct SelfGuard<'a> {
    surface: Surface<'a>,
    allowed: Vec<FacePair>,
}
impl<'a> SelfGuard<'a> {
    pub fn new(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        // Self-intersection checks use triangle positions only.
        let surface = Surface::unsigned(mesh, stop)?;
        if surface.order.len() != mesh.faces.len() {
            return Err(Failure::InvalidInput);
        }
        let mut allowed = vec![];
        surface.self_batches(stop, |hits| {
            allowed
                .try_reserve(hits.len())
                .map_err(|_| Failure::NoConvergence)?;
            allowed.extend(hits.iter().map(|hit| FacePair {
                first: hit.first,
                second: hit.second,
            }));
            Ok(())
        })?;
        if allowed.len() > 1 && !kernel::index(&mut allowed) {
            return Err(Failure::InvalidInput);
        }
        Ok(Self { surface, allowed })
    }
    /// Transfer the immutable face partition to a full check. The next
    /// measure refits every face and validates the supplied positions anew.
    pub fn into_scanner(self, body: &'a Mesh, gap: f64, stop: &AtomicBool) -> Result<Scanner<'a>> {
        self.with_body(Surface::build(body, stop)?, gap, stop)
    }

    pub(super) fn with_body(
        self,
        body: Surface<'a>,
        gap: f64,
        stop: &AtomicBool,
    ) -> Result<Scanner<'a>> {
        Scanner::from_indices(body, self.surface, gap, stop)
    }

    pub fn initial(&self) -> usize {
        self.allowed.len()
    }

    /// Refit the same partition after each local correction. A free trim
    /// preserves missing contacts as well as preventing new ones.
    pub fn fit_patches(
        &mut self,
        points: &mut [DVec3],
        desired: Option<&[DVec3]>,
        fixed: Option<&[bool]>,
        seams: Vec<usize>,
        stop: &AtomicBool,
    ) -> Result<bool> {
        ad_domain::kernel::shape::fit_patches(
            self.surface.mesh,
            points,
            desired,
            fixed,
            seams,
            &self.allowed,
            |pose, visit| {
                self.surface.refit(Cow::Owned(pose.to_vec()), stop)?;
                self.surface.self_batches(stop, |hits| {
                    visit(hits);
                    Ok(())
                })
            },
        )?
        .ok_or(Failure::InvalidInput)
    }

    /// Accumulate the vertices of each new pair into the caller's backtracking map.
    /// Return the total number of candidate pairs, including previously existing ones.
    pub fn check_positions(
        &mut self,
        points: &[DVec3],
        rejected: &mut [bool],
        stop: &AtomicBool,
    ) -> Result<usize> {
        self.mark_positions(points, rejected, stop)
    }

    /// Also accept byte masks from a native solver without reinterpreting
    /// foreign data as Rust booleans or copying each solver pass.
    pub fn mark_positions(
        &mut self,
        points: &[DVec3],
        rejected: &mut [impl From<bool>],
        stop: &AtomicBool,
    ) -> Result<usize> {
        if rejected.len() != points.len() {
            return Err(Failure::InvalidInput);
        }
        let mesh = self.surface.mesh;
        self.visit_new_pairs(points, stop, |a, b| {
            for id in [a, b] {
                for v in mesh.faces[id.0 as usize].vertices {
                    rejected[v.0 as usize] = true.into();
                }
            }
        })
    }

    /// On a size change a missing contact can mean trim pulled apart.
    /// Visit the symmetric difference, including separated pairs.
    pub fn visit_changed_pairs(
        &mut self,
        points: &[DVec3],
        stop: &AtomicBool,
        visit: impl FnMut(FaceId, FaceId),
    ) -> Result<usize> {
        self.visit_pairs(points, stop, true, visit)
    }

    /// Visit each new intersecting face pair exactly once. Existing overlaps
    /// still contribute to the total, but need no displacement constraint.
    pub fn visit_new_pairs(
        &mut self,
        points: &[DVec3],
        stop: &AtomicBool,
        visit: impl FnMut(FaceId, FaceId),
    ) -> Result<usize> {
        self.visit_pairs(points, stop, false, visit)
    }

    fn visit_pairs(
        &mut self,
        points: &[DVec3],
        stop: &AtomicBool,
        include_removed: bool,
        mut visit: impl FnMut(FaceId, FaceId),
    ) -> Result<usize> {
        self.surface.refit(Cow::Owned(points.to_vec()), stop)?;
        let mut present = vec![
            0;
            if include_removed {
                self.allowed.len()
            } else {
                0
            }
        ];
        let mut added = [0; intersections::MAX_HITS];
        let mut scan = Scan::default();
        self.surface.self_batches(stop, |hits| {
            let flags = &mut added[..hits.len()];
            let changes = (&self.allowed[..], &mut present[..], &mut *flags);
            if !scan.folds(&self.surface.mesh.faces, hits, &mut [], Some(changes)) {
                return Err(Failure::InvalidInput);
            }
            for (hit, flag) in hits.iter().zip(flags) {
                if *flag != 0 {
                    visit(hit.first, hit.second);
                }
            }
            Ok(())
        })?;
        // Missing baseline pairs follow all newly seen pairs in sorted order.
        for (pair, seen) in self.allowed.iter().zip(present) {
            if seen == 0 {
                visit(pair.first, pair.second);
            }
        }
        Ok(scan.cloth_pairs)
    }
}

pub struct Scanner<'a> {
    body: Surface<'a>,
    // A failed refit may have overwritten part of face_scratch even though
    // the points and nodes still describe the previously accepted pose.
    reference_ready: bool,
    garment: Surface<'a>,
    gap: f64,
    crossing_faces: Vec<FaceId>,
    pending_crossings: Vec<FaceId>,
    point_marks: Vec<u8>,
    face_marks: Vec<u8>,
    folded: Vec<bool>,
    stretched: Vec<bool>,
}
fn reserve_crossings(faces: &mut Vec<FaceId>, count: usize) -> Result<()> {
    faces.try_reserve(count).map_err(|_| Failure::NoConvergence)
}

impl<'a> Scanner<'a> {
    pub fn new(body: &'a Mesh, garment: &'a Mesh, gap: f64, stop: &AtomicBool) -> Result<Self> {
        // Signed samples come exclusively from the body.
        Self::from_indices(
            Surface::build(body, stop)?,
            Surface::unsigned(garment, stop)?,
            gap,
            stop,
        )
    }

    fn from_indices(
        body: Surface<'a>,
        garment: Surface<'a>,
        gap: f64,
        stop: &AtomicBool,
    ) -> Result<Self> {
        if !(0.0..=1.).contains(&gap) {
            return Err(Failure::InvalidInput);
        }
        for surface in [&body, &garment] {
            if surface.order.len() != surface.mesh.faces.len() {
                refit::stage(
                    &surface.points,
                    &surface.mesh.faces,
                    &[],
                    &[],
                    &mut [],
                    &mut [],
                    stop,
                )?;
                return Err(Failure::CollapsedFace(FaceId(0)));
            }
        }
        let folded = vec![false; garment.points.len()];
        let stretched = vec![false; garment.points.len()];
        Ok(Self {
            body,
            reference_ready: false,
            garment,
            gap,
            crossing_faces: vec![],
            pending_crossings: vec![],
            point_marks: vec![],
            face_marks: vec![],
            folded,
            stretched,
        })
    }
    /// Count all overlaps at the current position. Before the first
    /// measure on a fresh scanner this is the input garment.
    pub fn cloth_pairs(&self, stop: &AtomicBool) -> Result<usize> {
        let mut count = 0;
        self.garment.self_batches(stop, |hits| {
            count += hits.len();
            Ok(())
        })?;
        Ok(count)
    }

    /// Borrow the most recently refitted garment pose. Use immediately after
    /// a successful measurement, before advancing to the next frame.
    pub fn garment_points(&self) -> &[DVec3] {
        &self.garment.points
    }

    /// Finish a successful scan. An owned candidate (measure_reference)
    /// becomes the accepted mesh without copying its vertices again.
    pub fn into_garment_points(self) -> Vec<DVec3> {
        self.garment.points.into_owned()
    }

    /// Strict body crossings in traversal order, or the selected prefix in
    /// source order after sample_selected. Invalid pose or offset
    /// dimensions clear this list. Cancellation and the pair limit leave
    /// the last completed pose intact, without exposing partial results.
    pub fn crossing_faces(&self) -> &[FaceId] {
        &self.crossing_faces
    }
    /// Points on either side of every self-intersection in the last successful sample.
    pub fn folded_vertices(&self) -> &[bool] {
        &self.folded
    }
    /// Editing aid only. This threshold does not certify deformation quality.
    pub const STRETCH_ALERT: f64 = 1.5;
    pub fn stretched_vertices(&self) -> &[bool] {
        &self.stretched
    }
    pub fn sample(&mut self, rig: &Skeleton, pose: &[DMat4], stop: &AtomicBool) -> Result<Report> {
        self.sample_selected(rig, pose, stop, &mut AuditSelection::default())
    }

    /// Advance the clip's bounded face index only on a complete frame.
    /// Summary metrics always cover all contacts, including omitted faces.
    pub fn sample_selected(
        &mut self,
        rig: &Skeleton,
        pose: &[DMat4],
        stop: &AtomicBool,
        selection: &mut AuditSelection,
    ) -> Result<Report> {
        check(stop)?;
        let [body, garment] = self
            .body
            .mesh
            .deform_frame(rig, pose, Some(self.garment.mesh))
            .ok_or(Failure::InvalidInput)?;
        self.measure_pose(Some(body), Cow::Owned(garment), stop, None, selection)
    }
    pub fn measure(
        &mut self,
        body: Vec<DVec3>,
        garment: Vec<DVec3>,
        stop: &AtomicBool,
    ) -> Result<Report> {
        self.measure_with_offsets(body, garment, stop, None)
    }

    /// Compare a pending fit with this scanner's immutable reference body.
    /// The first call validates its triangles and refits the partition as
    /// usual. Consecutive fits can then reuse those exact bounds.
    pub fn measure_reference(&mut self, garment: Vec<DVec3>, stop: &AtomicBool) -> Result<Report> {
        self.measure_pose(
            None,
            Cow::Owned(garment),
            stop,
            None,
            &mut AuditSelection::default(),
        )
    }

    /// As above, when the proposal can outlive the scanner. No coordinate
    /// copy is needed and the last measured pose remains inspectable.
    pub fn measure_borrowed(&mut self, garment: &'a [DVec3], stop: &AtomicBool) -> Result<Report> {
        self.measure_pose(
            None,
            Cow::Borrowed(garment),
            stop,
            None,
            &mut AuditSelection::default(),
        )
    }

    /// Scan the original bind pose before the animated frames. Both
    /// position buffers already outlive the scanner.
    pub fn measure_bind_with_offsets(
        &mut self,
        stop: &AtomicBool,
        offsets: &mut [DVec3],
    ) -> Result<Report> {
        self.measure_pose(
            None,
            Cow::Borrowed(self.garment.mesh.positions.as_slice()),
            stop,
            Some(offsets),
            &mut AuditSelection::default(),
        )
    }

    /// Optional per-point suggestions in the same frame as the measured mesh.
    /// Unknown contacts never generate an offset.
    pub fn measure_with_offsets(
        &mut self,
        body: Vec<DVec3>,
        garment: Vec<DVec3>,
        stop: &AtomicBool,
        offsets: Option<&mut [DVec3]>,
    ) -> Result<Report> {
        self.measure_pose(
            Some(body),
            Cow::Owned(garment),
            stop,
            offsets,
            &mut AuditSelection::default(),
        )
    }

    fn measure_pose(
        &mut self,
        body: Option<Vec<DVec3>>,
        garment: Cow<'a, [DVec3]>,
        stop: &AtomicBool,
        mut offsets: Option<&mut [DVec3]>,
        selection: &mut AuditSelection,
    ) -> Result<Report> {
        check(stop)?;
        if let Some(buf) = &mut offsets {
            if buf.len() != garment.len() {
                self.crossing_faces.clear();
                return Err(Failure::InvalidInput);
            }
            buf.fill(DVec3::ZERO);
        }
        // A collapsed pose has no valid crossing list. Preserve the original
        // invalid-input behavior separately from cancellation while refitting.
        let reference = body.is_none();
        let refit = if reference && self.reference_ready {
            Ok(())
        } else {
            let points = body.map_or(
                Cow::Borrowed(self.body.mesh.positions.as_slice()),
                Cow::Owned,
            );
            let result = self.body.refit(points, stop);
            self.reference_ready = reference && result.is_ok();
            result
        };
        if let Err(e) = refit.and_then(|_| self.garment.refit(garment, stop)) {
            if matches!(e, Failure::InvalidInput | Failure::CollapsedFace(_)) {
                self.crossing_faces.clear();
            }
            return Err(e);
        }
        use ad_domain::kernel::contact::SurfacePair;
        let pair = SurfacePair {
            cloth: self.garment.query_index(),
            cloth_boxes: &self.garment.face_scratch,
            body: self.body.query_index(),
            body_boxes: &self.body.face_scratch,
            rest: &self.garment.mesh.positions,
            gap: self.gap,
            alert: Self::STRETCH_ALERT,
            limit: pair_limit(self.garment.mesh.faces.len()),
            stop,
        };
        let mut scan = Scan::new(*selection);
        let under = &mut self.point_marks;
        let flags = &mut self.face_marks;
        under.clear();
        under.resize(pair.cloth.points.len(), 0);
        flags.clear();
        flags.resize(pair.cloth.faces.len(), 0);
        self.pending_crossings.clear();
        let bound = pair.cloth.faces.len();
        let offsets = offsets.unwrap_or(&mut []);
        scan.measure(&pair, flags, under, offsets, &mut self.pending_crossings)?;
        // Keep fold and stretch bits in the signed sample buffer until the
        // entire traversal and all report indices have been validated.
        self.garment.self_batches(stop, |hits| {
            if !scan.folds(pair.cloth.faces, hits, under, None) {
                return Err(Failure::InvalidInput);
            }
            Ok(())
        })?;
        let capacity = scan
            .allocation(*selection, bound)
            .ok_or(Failure::InvalidInput)?;
        if capacity != 0 {
            reserve_crossings(&mut self.pending_crossings, capacity)?;
            self.pending_crossings.resize(capacity, FaceId(0));
        }
        // The entire ordered face pass shares one cancellable call. The
        // previous traversal-order output stays immutable on this path.
        scan.measure(&pair, flags, under, offsets, &mut self.pending_crossings)?;
        let mut stats = Report {
            unknown: scan.unknown,
            depth_mm: scan.depth_mm,
            minimum_mm: scan.minimum_mm,
            crossings: scan.crossings,
            touches: scan.touches,
            nearby: scan.nearby,
            faces: scan.faces,
            percent: scan.percent,
            stretch: scan.stretch,
            cloth_pairs: scan.cloth_pairs,
            cloth_example: (scan.cloth_pairs != 0).then_some([scan.cloth_first, scan.cloth_second]),
            ..Report::default()
        };
        if scan.stretch > 0. {
            stats.stretch_edge = Some(
                scan.stretch_edge(&pair.cloth)
                    .ok_or(Failure::InvalidInput)?,
            );
        }
        if scan.kind != 0 {
            let (garment, body, vertex) = scan.focus(&pair).ok_or(Failure::InvalidInput)?;
            let kind = match scan.kind {
                1 => Kind::Nearby,
                2 => Kind::Touch,
                3 => Kind::Crossing,
                4 => Kind::Inside,
                _ => return Err(Failure::InvalidInput),
            };
            stats.focus = Some(Finding {
                garment,
                body,
                vertex,
                kind,
            });
        }
        if !scan.complete(*selection, bound, &self.pending_crossings) {
            return Err(Failure::InvalidInput);
        }
        self.commit_sample(stop)?;
        *selection = scan.selection;
        Ok(stats)
    }

    fn commit_sample(&mut self, stop: &AtomicBool) -> Result<()> {
        check(stop)?;
        std::mem::swap(&mut self.crossing_faces, &mut self.pending_crossings);
        for ((folded, stretched), &mark) in self
            .folded
            .iter_mut()
            .zip(&mut self.stretched)
            .zip(&self.point_marks)
        {
            *folded = mark & 2 != 0;
            *stretched = mark & 4 != 0;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Skin};
    use glam::{Vec2, Vec3};

    #[test]
    fn placement_correction_and_neckline_keep_distinct_acceptance_thresholds() {
        let before = Report {
            depth_mm: 2.,
            crossings: 1,
            cloth_pairs: 1,
            ..Report::default()
        };
        let faces = [Face {
            vertices: [VertexId(0), VertexId(2), VertexId(3)],
            slot: 0,
        }];
        let a = [DVec3::ZERO];
        let b = [DVec3::X];
        let neck = before.depth_mm + 1e-6;
        let fit = before.depth_mm + 0.1;
        for depth_mm in [0., 2., neck, neck.next_up(), fit, fit.next_up()] {
            for crossings in 0..=2 {
                for cloth_pairs in 0..=2 {
                    let after = Report {
                        depth_mm,
                        crossings,
                        cloth_pairs,
                        ..Report::default()
                    };
                    let worse = crossings > before.crossings || depth_mm > fit;
                    for points in [&a, &b] {
                        let expected = if worse || cloth_pairs > before.cloth_pairs {
                            Decision::Reject
                        } else if points == &a {
                            Decision::Unchanged
                        } else {
                            Decision::Accept
                        };
                        let change = Adjustment::Placement(&a, points);
                        assert_eq!(after.assess(&before, change).unwrap(), expected);
                    }
                    for unresolved in [0, 1, usize::MAX] {
                        let expected = if worse {
                            Decision::Reject
                        } else if crossings > 0 || unresolved > 0 {
                            Decision::Partial
                        } else {
                            Decision::Accept
                        };
                        let change = Adjustment::Correction { unresolved };
                        assert_eq!(after.assess(&before, change).unwrap(), expected);
                    }
                    for vertex in 0..4 {
                        let mut changed = [0; 4];
                        changed[vertex] = 1;
                        let hits = [FaceId(0); 2];
                        let change = Adjustment::Neckline(&faces, &hits[..crossings], &changed);
                        let expected = if crossings > before.crossings
                            || depth_mm > neck
                            || (crossings > 0 && vertex != 1)
                        {
                            Decision::Reject
                        } else {
                            Decision::Accept
                        };
                        assert_eq!(after.assess(&before, change).unwrap(), expected);
                    }
                }
            }
        }
        for invalid in [
            Adjustment::Placement(&a, &[]),
            Adjustment::Neckline(&faces, &[FaceId(1)], &[0; 4]),
            Adjustment::Neckline(&faces, &[FaceId(0)], &[0; 3]),
        ] {
            assert!(matches!(
                before.assess(&before, invalid),
                Err(Failure::InvalidInput)
            ));
        }
    }

    fn mesh(t: Tri) -> Mesh {
        Mesh {
            positions: t.to_vec(),
            faces: vec![Face {
                vertices: [VertexId(0), VertexId(1), VertexId(2)],
                slot: 0,
            }],
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4]
                };
                3
            ],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        }
    }
    const ZERO: DVec3 = DVec3::ZERO;
    const X: DVec3 = DVec3::X;
    const Y: DVec3 = DVec3::Y;
    const Z: DVec3 = DVec3::Z;

    #[test]
    fn failed_crossing_reservation_keeps_prior_faces_and_the_resource_error() {
        let mut pending = vec![FaceId(3)];
        assert_eq!(
            reserve_crossings(&mut pending, usize::MAX),
            Err(Failure::NoConvergence)
        );
        assert_eq!(pending, [FaceId(3)]);
    }

    #[test]
    fn traversal_keeps_the_order_across_multiple_contact_batches() {
        const N: u32 = 4099;
        let body = mesh([ZERO, X * 10_000., Y * 2.]);
        let mut cloth = mesh([ZERO, X, Y]);
        cloth.positions.clear();
        cloth.faces.clear();
        for i in 0..N {
            let p = (N - i) as f64 * X + 0.1 * Y;
            cloth.positions.extend([p - Z, p + Z, p + Y]);
            cloth.faces.push(Face {
                vertices: [3 * i, 3 * i + 1, 3 * i + 2].map(VertexId),
                slot: 0,
            });
        }
        let stop = AtomicBool::new(false);
        let mut scan = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let hits = scan.measure_borrowed(&cloth.positions, &stop).unwrap();
        let first = scan.crossing_faces().to_owned();
        assert_eq!(hits.crossings, N as usize);
        assert!(first.windows(2).any(|p| p[0] > p[1]));
        let mut sorted = first.clone();
        sorted.sort_unstable();
        assert!(sorted.into_iter().eq((0..N).map(FaceId)));
        let away = cloth.positions.iter().map(|p| *p + Z * 2.).collect();
        assert_eq!(scan.measure_reference(away, &stop).unwrap().crossings, 0);
        assert!(scan.crossing_faces().is_empty());
        scan.measure_borrowed(&cloth.positions, &stop).unwrap();
        assert_eq!(scan.crossing_faces(), first);
    }

    #[test]
    fn clip_views_select_from_the_same_face_pass_without_copying_the_pose() {
        let body = mesh([ZERO, X * 3000., Y * 2.]);
        let mut cloth = mesh([ZERO, X, Y]);
        cloth.positions.clear();
        cloth.faces.clear();
        // Reverse the spatial order. The first 256 hits in traversal
        // order must not replace the first 256 source IDs.
        for i in 0..1027u32 {
            let p = (1027 - i) as f64 * X + 0.1 * Y;
            cloth.positions.extend([p - Z, p + Z, p + Y]);
            cloth.faces.push(Face {
                vertices: [3 * i, 3 * i + 1, 3 * i + 2].map(VertexId),
                slot: 0,
            });
        }
        let stop = AtomicBool::new(false);
        let mut scan = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let original = scan.measure_borrowed(&cloth.positions, &stop).unwrap();
        assert_eq!(scan.garment_points().as_ptr(), cloth.positions.as_ptr());
        let buffers = (scan.point_marks.as_ptr(), scan.face_marks.as_ptr());
        let mut sorted = scan.crossing_faces().to_vec();
        sorted.sort_unstable_by_key(|face| face.0);
        assert_eq!(sorted.len(), 1027);
        assert_ne!(sorted, scan.crossing_faces());
        for (mut selection, expected) in [
            (AuditSelection::editor(), &sorted[..]),
            (AuditSelection::studio(), &sorted[..256]),
        ] {
            let result = scan
                .measure_pose(
                    None,
                    Cow::Borrowed(&cloth.positions),
                    &stop,
                    None,
                    &mut selection,
                )
                .unwrap();
            assert_eq!(format!("{result:?}"), format!("{original:?}"));
            assert_eq!(scan.crossing_faces(), expected);
            assert_eq!(selection.retained(), Some(1027));
            assert_eq!(
                (scan.point_marks.as_ptr(), scan.face_marks.as_ptr()),
                buffers
            );
            let cancelled = AtomicBool::new(true);
            assert!(matches!(
                scan.measure_pose(
                    None,
                    Cow::Borrowed(&cloth.positions),
                    &cancelled,
                    None,
                    &mut selection
                ),
                Err(Failure::Cancelled)
            ));
            assert_eq!(selection.retained(), Some(1027));
            assert_eq!(scan.crossing_faces(), expected);
        }
        for (mut selection, limit) in [
            (AuditSelection::studio(), 256),
            (AuditSelection::metrics(), 0),
        ] {
            let mut view = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
            for _ in 0..3 {
                let result = view
                    .measure_pose(
                        None,
                        Cow::Borrowed(&cloth.positions),
                        &stop,
                        None,
                        &mut selection,
                    )
                    .unwrap();
                assert_eq!(format!("{result:?}"), format!("{original:?}"));
                assert_eq!(view.crossing_faces(), &sorted[..limit]);
                assert!(view.crossing_faces.capacity() < sorted.len());
                if limit == 0 {
                    assert_eq!(view.crossing_faces.capacity(), 0);
                }
            }
        }
    }

    #[test]
    fn fully_overlapping_tree_bounds_jobs_and_stops_after_the_current_hit_page() {
        let stop = AtomicBool::new(false);
        let mut cloth = mesh([ZERO, X, Y]);
        cloth.faces.resize(32_768, cloth.faces[0].clone());
        let surface = Surface::unsigned(&cloth, &stop).unwrap();
        let index = surface.query_index();
        for (workers, roots) in [(2, 32), (3, 64), (5, 128), (8, 128)] {
            let jobs = intersections::SelfWalk::partition(&index, workers, &stop).unwrap();
            assert_eq!(jobs.len(), roots * (roots + 1) / 2);
        }
        assert!(matches!(
            intersections::SelfWalk::partition(&index, 8, &AtomicBool::new(true)),
            Err(kernel::ScanError::Cancelled)
        ));
        let mut first = 0;
        let result = surface.self_batch([0, 0], &stop, |hits| {
            assert_eq!(first, 0);
            assert!(hits.iter().all(|h| h.coplanar == 1));
            first = hits.len();
            stop.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert_eq!(result, Err(Failure::Cancelled));
        assert!((1..=intersections::MAX_HITS).contains(&first));

        // A whole page at the budget boundary still reports the hits
        // before the first over-budget test, preserving the traversal prefix.
        let mut walk = intersections::SelfWalk::begin([0, 0]);
        let mut page = [SelfHit::default(); intersections::MAX_HITS];
        let n = walk
            .scan(&index, 31, &mut page, &AtomicBool::new(false))
            .unwrap()
            .len();
        assert_eq!((n, walk.tested()), (31, 32));
        assert!(matches!(
            walk.scan(&index, 31, &mut page, &AtomicBool::new(false)),
            Err(kernel::ScanError::Invalid)
        ));
    }

    #[test]
    fn large_scans_keep_pair_order_and_face_ids_across_subtrees() {
        let stop = AtomicBool::new(false);
        let mut cloth = mesh([ZERO, X, Y]);
        cloth.positions.clear();
        cloth.faces.clear();
        // Non-coplanar crossings and coplanar trim on alternating tiles.
        for i in 0..16_384u32 {
            let at = X * (i as f64 * 2.);
            let second = if i % 2 == 0 {
                [0.25 * X - Z, 0.25 * X + Z, Y + Z]
            } else {
                [ZERO, X, Y]
            };
            for tri in [[ZERO, X, Y], second] {
                let base = cloth.positions.len() as u32;
                cloth.positions.extend(tri.map(|p| at + p));
                cloth.faces.push(Face {
                    vertices: [base, base + 1, base + 2].map(VertexId),
                    slot: 0,
                });
            }
        }
        let surface = Surface::unsigned(&cloth, &stop).unwrap();
        let mut serial = Vec::new();
        surface
            .self_batch([0, 0], &stop, |hits| {
                serial.extend(hits.iter().map(|h| (h.first, h.second, h.coplanar != 0)));
                Ok(())
            })
            .unwrap();
        let mut parallel = Vec::new();
        surface
            .self_intersections(&stop, |a, b, flat| parallel.push((a, b, flat)))
            .unwrap();
        assert_eq!(serial.len(), 16_384);
        assert!(serial.iter().any(|pair| pair.2));
        assert!(serial.iter().any(|pair| !pair.2));
        assert_eq!(parallel, serial);

        let expected = surface
            .scan_range(
                &cloth,
                &cloth.positions,
                &stop,
                Default::default,
                0..cloth.faces.len(),
            )
            .unwrap()
            .0;
        assert_eq!(surface.crossed_faces(&cloth, &stop).unwrap(), expected);
        assert_eq!(expected.len(), 16_384);
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            surface.self_intersections(&cancelled, |_, _, _| unreachable!()),
            Err(Failure::Cancelled)
        );
        assert_eq!(
            surface.crossed_faces(&cloth, &cancelled),
            Err(Failure::Cancelled)
        );
    }

    #[test]
    fn invalid_or_cancelled_probes_never_allocate_tracking_buffers() {
        let body = mesh([ZERO, X, Y]);
        let stop = AtomicBool::new(false);
        let surface = Surface::unsigned(&body, &stop).unwrap();
        let unused = || unreachable!("tracking should be deferred");
        assert_eq!(
            surface.scan_range(&body, &[], &stop, unused, 0..1),
            Err(Failure::InvalidInput)
        );
        let stopped = AtomicBool::new(true);
        assert_eq!(
            surface.scan_range(&body, &body.positions, &stopped, unused, 0..1),
            Err(Failure::Cancelled)
        );
    }

    #[test]
    fn fit_reports_match_a_separate_scan_with_pinned_and_moving_vertices() {
        let body = mesh([ZERO, X, Y]);
        let cloth = mesh([X * 0.1 + Y * 0.1, X * 0.2 + Y * 0.1, X * 0.1 + Y * 0.2]);
        let stop = AtomicBool::new(false);
        for locked in [[false; 3], [true, false, false], [true; 3]] {
            let surface = Surface::build(&body, &stop).unwrap();
            let fit = fit_with_controls(&surface, &cloth, 0.003, &locked, 50, 50, &stop).unwrap();
            let mut independent = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
            let a = independent
                .measure_borrowed(&cloth.positions, &stop)
                .unwrap();
            let b = independent.measure_borrowed(&fit.points, &stop).unwrap();
            let (proposal, before, after) =
                fit_and_measure(surface, &cloth, 0.003, &locked, 50, 50, &stop).unwrap();
            let bits = |p: &DVec3| p.to_array().map(f64::to_bits);
            assert!(
                fit.points
                    .iter()
                    .map(bits)
                    .eq(proposal.points.iter().map(bits))
            );
            assert_eq!(format!("{a:?} {b:?}"), format!("{before:?} {after:?}"));
            assert_eq!(
                format!("{:?}", fit.report),
                format!("{:?}", proposal.report)
            );
            assert_eq!(fit.report.steps == 0, locked == [true; 3]);
        }
        for cancel in [false, true] {
            let surface = Surface::build(&body, &stop).unwrap();
            let err = fit_and_measure(
                surface,
                &cloth,
                0.003,
                &[],
                101,
                50,
                &AtomicBool::new(cancel),
            )
            .err();
            assert_eq!(
                err,
                Some(if cancel {
                    Failure::Cancelled
                } else {
                    Failure::InvalidInput
                })
            );
        }
    }

    #[test]
    fn transferred_trim_index_rechecks_the_current_pose_and_rejects_collapses() {
        let stop = AtomicBool::new(false);
        let body = mesh([ZERO, X, Y]);
        let cloth = mesh([Z, X + Z, Y + Z]);
        let mut guard = SelfGuard::new(&cloth, &stop).unwrap();
        let crossing = vec![0.2 * X + 0.2 * Y - Z, 0.2 * X + 0.2 * Y + Z, Y + Z];
        guard
            .visit_changed_pairs(&crossing, &stop, |_, _| unreachable!())
            .unwrap();
        let mut scanner = guard.into_scanner(&body, 0.003, &stop).unwrap();
        assert_eq!(scanner.cloth_pairs(&stop), Ok(0));
        assert_eq!(
            scanner
                .measure(body.positions.clone(), cloth.positions.clone(), &stop)
                .unwrap()
                .crossings,
            0
        );
        assert_eq!(
            scanner
                .measure(body.positions.clone(), crossing, &stop)
                .unwrap()
                .crossings,
            1
        );
        assert!(matches!(
            scanner.measure(body.positions.clone(), vec![Z; 3], &stop),
            Err(Failure::CollapsedFace(_))
        ));
    }

    #[test]
    fn cached_surface_retains_bind_pose_across_independent_edits() {
        let stop = AtomicBool::new(false);
        let reference = std::sync::Arc::new(mesh([ZERO, X, Y]));
        let index = crate::StaticSurface::build(reference, |m| m, &stop).unwrap();
        let other = mesh([ZERO, X, Y].map(|p| p + Z));
        let crossing = [0.2 * X + 0.2 * Y - Z, 0.2 * X + 0.2 * Y + Z, Y + Z];
        let mut pose = index.view();
        assert_eq!(
            pose.crossed_faces_at(&other, &crossing, &stop).unwrap(),
            [FaceId(0)]
        );
        assert!(pose.crossed_faces(&other, &stop).unwrap().is_empty());
        assert!(
            pose.crossed_faces_at(&other, &crossing[..2], &stop)
                .is_err()
        );
        pose.set_pose([ZERO, X, Y].map(|p| p + Z * 2.).to_vec(), &stop)
            .unwrap();
        assert!(
            pose.crossed_faces_at(&other, &crossing, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            index
                .view()
                .crossed_faces_at(&other, &crossing, &stop)
                .unwrap(),
            [FaceId(0)]
        );
        assert_eq!(index.view().nearest(Z).point, ZERO);
        assert!(
            index
                .view()
                .crossed_faces(&other, &AtomicBool::new(true))
                .is_err()
        );
    }

    #[test]
    fn nearby_candidates_follow_the_refitted_pose_and_query_radius() {
        let stop = AtomicBool::new(false);
        let mesh = mesh([ZERO, X, Y]);
        let mut surface = Surface::build(&mesh, &stop).unwrap();
        let other = [ZERO, X, Y].map(|p| p + 0.004 * Z);
        assert!(
            surface
                .nearby_faces(other, 0.003, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            surface.nearby_faces(other, 0.005, &stop).unwrap(),
            [FaceId(0)]
        );
        surface.set_pose(other.to_vec(), &stop).unwrap();
        assert_eq!(surface.nearby_faces(other, 0., &stop).unwrap(), [FaceId(0)]);
        assert!(
            surface
                .nearby_faces(other, 0., &AtomicBool::new(true))
                .is_err()
        );
        assert!(surface.nearby_faces(other, f64::NAN, &stop).is_err());
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            surface.nearby_faces(other, 0., &cancelled),
            Err(Failure::Cancelled)
        );
        for (tri, radius) in [
            (other, f64::NAN),
            (other, -0.01),
            (other, 1.01),
            ([ZERO, X, DVec3::INFINITY], 1.),
        ] {
            assert_eq!(
                surface.nearby_faces(tri, radius, &cancelled),
                Err(Failure::InvalidInput)
            );
        }
    }

    #[test]
    fn crossed_faces_matches_full_scan_and_skips_coplanar_contact() {
        let stop = AtomicBool::new(false);
        let mut a = mesh([ZERO, X, Y]);
        a.faces.push(a.faces[0].clone());
        a.corners.extend_from_within(..3);
        let mut b = mesh([ZERO, X, Y]);
        b.positions.extend([X * 0.2 - Z, X * 0.2 + Z, X * 0.2 + Y]);
        b.faces.push(Face {
            vertices: [VertexId(3), VertexId(4), VertexId(5)],
            slot: 0,
        });
        b.corners.extend_from_within(..3);
        let surface = Surface::build(&a, &stop).unwrap();
        let crossed = surface.crossed_faces(&b, &stop).unwrap();
        assert_eq!(crossed, [FaceId(1)]);
        let mut scanner = Scanner::new(&a, &b, 0.003, &stop).unwrap();
        let report = scanner
            .measure(a.positions.clone(), b.positions.clone(), &stop)
            .unwrap();
        assert_eq!(report.crossings, 2);
        assert_eq!(crossed, scanner.crossing_faces());
        assert!(surface.crossed_faces(&b, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn unsigned_obstacle_preserves_nearest_points_and_rejects_signed_gaps() {
        let stop = AtomicBool::new(false);
        let mut cloth = mesh([ZERO, X, Y]);
        for i in 1..16 {
            let origin = if i % 2 == 0 { Z } else { -Z } * (i as f64 + 1.).div_euclid(2.);
            cloth.positions.extend([origin, origin + X, origin + Y]);
            cloth.faces.push(Face {
                vertices: [0, 1, 2].map(|j| VertexId(3 * i + j)),
                slot: 0,
            });
            cloth.corners.extend_from_within(..3);
        }
        let full = Surface::build(&cloth, &stop).unwrap();
        let light = Surface::unsigned(&cloth, &stop).unwrap();
        for n in -18..=18 {
            for xy in [0., 0.25, 0.5, 1.5] {
                let p = DVec3::new(xy, xy, n as f64 * 0.5);
                let reference = full.nearest(p);
                assert_eq!(light.nearest_point(p), reference.point);
                assert_eq!(light.nearest(p).face, reference.face);
                assert_eq!(light.nearest(p).normal, reference.normal);
                assert_eq!(light.nearest(p).gap(p), None);
            }
        }
        assert!(Surface::unsigned(&cloth, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn repeated_layer_checks_match_full_scans_after_partial_edits_and_recovery() {
        let stop = AtomicBool::new(false);
        let body = mesh([ZERO, X, Y]);
        let surface = Surface::build(&body, &stop).unwrap();
        let mut outer = mesh([ZERO, X, Y]);
        let crossing = [X * 0.2 - Z, X * 0.2 + Z, X * 0.2 + Y];
        outer.positions.extend(crossing);
        outer.faces.push(Face {
            vertices: [VertexId(3), VertexId(4), VertexId(5)],
            slot: 0,
        });
        let mut tracked = surface.track_crossings(&outer);
        let mut points = outer.positions.clone();
        let full = |p: &[DVec3]| surface.crossed_faces_at(&outer, p, &stop);
        assert_eq!(tracked(&points, &stop), Ok(vec![FaceId(1)]));
        for change in [0, 0, 3, 5, 1, 2, 4, 3] {
            points[change] = crossing[change % 3] + (change as f64) * X * 0.07;
            assert_eq!(tracked(&points, &stop), full(&points));
        }
        assert_eq!(
            tracked(&points, &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        );
        assert_eq!(tracked(&points, &stop), full(&points));
        points[0] += Z * 5.;
        points[4] = DVec3::NAN;
        assert_eq!(tracked(&points, &stop), Err(Failure::InvalidInput));
        assert_eq!(tracked(&outer.positions, &stop), full(&outer.positions));
        assert_eq!(tracked(&points[..4], &stop), Err(Failure::InvalidInput));
    }

    #[test]
    fn new_pair_is_reported_even_when_total_does_not_change() {
        let stop = AtomicBool::new(false);
        let mut m = mesh([ZERO, X, Y]);
        let cross = [X * 0.2 - Z, X * 0.2 + Z, X * 0.2 + Y];
        for i in [3, 6] {
            m.positions
                .extend(cross.map(|v| v + if i == 3 { ZERO } else { 2. * X }));
            m.faces.push(Face {
                vertices: [VertexId(i), VertexId(i + 1), VertexId(i + 2)],
                slot: 0,
            });
            m.corners.extend_from_within(..3);
        }
        let mut guard = SelfGuard::new(&m, &stop).unwrap();
        assert_eq!(guard.initial(), 1);
        let mut p = m.positions.clone();
        let mut pairs = vec![];
        guard
            .visit_new_pairs(&p, &stop, |a, b| pairs.push((a, b)))
            .unwrap();
        assert!(pairs.is_empty());
        p[3..].rotate_left(3);
        let count = guard
            .visit_new_pairs(&p, &stop, |a, b| pairs.push((a, b)))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(pairs, [(FaceId(0), FaceId(2))]);
        pairs.clear();
        let count = guard
            .visit_changed_pairs(&p, &stop, |a, b| pairs.push((a, b)))
            .unwrap();
        pairs.sort_unstable();
        assert_eq!(count, 1);
        assert_eq!(pairs, [(FaceId(0), FaceId(1)), (FaceId(0), FaceId(2))]);
        guard
            .visit_changed_pairs(&m.positions, &stop, |_, _| {
                panic!("Original contact changed")
            })
            .unwrap();
    }

    fn folding_cloth() -> (Mesh, Vec<DVec3>) {
        let mut cloth = mesh([ZERO, X, Y]);
        cloth.positions.extend([ZERO, X, Y].map(|p| p + Z));
        cloth.faces.push(Face {
            vertices: [VertexId(3), VertexId(4), VertexId(5)],
            slot: 0,
        });
        cloth.corners.extend_from_within(..);
        let mut fold = cloth.positions.clone();
        fold[3] = DVec3::new(0.2, 0.2, -1.);
        fold[4] = DVec3::new(0.2, 0.2, 2.);
        (cloth, fold)
    }

    #[test]
    fn guarded_fold_pass_keeps_locked_components_and_distinguishes_removed_contacts() {
        let (mut cloth, mut trial) = folding_cloth();
        let original = cloth.positions.clone();
        let folded = trial.clone();
        let stop = AtomicBool::new(false);
        let seams = || (0..original.len()).collect::<Vec<_>>();
        let mut guard = SelfGuard::new(&cloth, &stop).unwrap();
        assert_eq!(guard.initial(), 0);
        let cancelled = AtomicBool::new(true);
        assert!(matches!(
            guard.fit_patches(&mut trial, None, None, seams(), &cancelled),
            Err(Failure::Cancelled)
        ));
        assert_eq!(trial, folded);
        assert!(
            guard
                .fit_patches(&mut trial, None, Some(&[true]), seams(), &stop)
                .unwrap()
        );
        assert_eq!(trial, original);

        cloth.positions = folded.clone();
        let mut guard = SelfGuard::new(&cloth, &stop).unwrap();
        assert_eq!(guard.initial(), 1);
        assert!(
            guard
                .fit_patches(&mut trial, None, Some(&[]), seams(), &stop)
                .unwrap()
        );
        assert_eq!(trial, original);
        assert!(
            guard
                .fit_patches(&mut trial, Some(&folded), None, seams(), &stop)
                .unwrap()
        );
        assert_eq!(trial, folded);
    }

    #[test]
    fn accepted_fit_reclaims_the_scanned_candidate_without_copying() {
        let body = mesh([ZERO, X, Y].map(|p| p - Z * 0.5));
        let (cloth, fold) = folding_cloth();
        let stop = AtomicBool::new(false);
        let mut scan = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let storage = fold.as_ptr();
        scan.measure_reference(fold, &stop).unwrap();
        let accepted = scan.into_garment_points();
        assert_eq!(accepted.as_ptr(), storage);
    }

    #[test]
    fn bind_offsets_borrow_both_sources_after_an_animated_pose() {
        let body = mesh([ZERO, X, Y].map(|p| p - Z * 0.001));
        let (cloth, fold) = folding_cloth();
        let stop = AtomicBool::new(false);
        let mut scan = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let mut reference = vec![ZERO; cloth.positions.len()];
        let expected = scan
            .measure_with_offsets(
                body.positions.clone(),
                cloth.positions.clone(),
                &stop,
                Some(&mut reference),
            )
            .unwrap();
        let faces = scan.crossing_faces().to_vec();
        scan.measure(body.positions.iter().map(|p| *p + Z).collect(), fold, &stop)
            .unwrap();
        let mut borrowed = vec![Y; cloth.positions.len()];
        let actual = scan
            .measure_bind_with_offsets(&stop, &mut borrowed)
            .unwrap();
        assert_eq!(format!("{expected:?}"), format!("{actual:?}"));
        assert_eq!(faces, scan.crossing_faces());
        assert_eq!(reference, borrowed);
        assert_eq!(scan.body.points.as_ptr(), body.positions.as_ptr());
        assert_eq!(scan.garment_points().as_ptr(), cloth.positions.as_ptr());
        assert!(matches!(
            scan.measure_bind_with_offsets(&stop, &mut borrowed[..1]),
            Err(Failure::InvalidInput)
        ));
    }

    #[test]
    fn reference_boxes_are_rebuilt_after_a_late_failed_or_dynamic_body_refit() {
        let mut body = mesh([ZERO, X, Y].map(|p| p - Z * 0.5));
        for i in 1..=1024u32 {
            let at = i as f64 * 2. * X;
            body.positions.extend([at, at + X, at + Y]);
            body.faces.push(Face {
                vertices: [3 * i, 3 * i + 1, 3 * i + 2].map(VertexId),
                slot: 0,
            });
            body.corners.extend_from_within(..3);
        }
        let (cloth, fold) = folding_cloth();
        let stop = AtomicBool::new(false);
        let mut scan = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let original = scan.measure_reference(fold.clone(), &stop).unwrap();
        assert_eq!(scan.crossing_faces(), &[FaceId(1)]);
        assert!(matches!(scan.body.points, Cow::Borrowed(_)));
        assert_eq!(scan.body.points.as_ptr(), body.positions.as_ptr());
        let first = scan.body.face_scratch[0];
        let reference = |scan: &mut Scanner<'_>| {
            let report = scan.measure_reference(fold.clone(), &stop).unwrap();
            assert_eq!(format!("{original:?}"), format!("{report:?}"));
            assert_eq!(scan.crossing_faces(), &[FaceId(1)]);
            assert_eq!(scan.body.face_scratch[0], first);
            assert!(matches!(scan.body.points, Cow::Borrowed(_)));
        };
        reference(&mut scan);

        let away = body
            .positions
            .iter()
            .map(|p| *p + 5. * Z)
            .collect::<Vec<_>>();
        let mut broken = away.clone();
        broken[3073] = broken[3072];
        assert!(matches!(
            scan.measure(broken, fold.clone(), &stop),
            Err(Failure::CollapsedFace(FaceId(1024)))
        ));
        assert!(scan.crossing_faces().is_empty());
        // An early face was staged before the later collapse. No new nodes were published.
        assert_ne!(scan.body.face_scratch[0], first);
        reference(&mut scan);

        assert!(matches!(
            scan.measure_reference(fold.clone(), &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        ));
        assert_eq!(scan.crossing_faces(), &[FaceId(1)]);
        scan.measure(away, fold.clone(), &stop).unwrap();
        assert!(scan.crossing_faces().is_empty());
        assert!(matches!(scan.body.points, Cow::Owned(_)));
        reference(&mut scan);
    }

    #[test]
    fn invalid_pose_clears_crossings_while_cancellation_keeps_the_complete_sample() {
        let body = mesh([ZERO, X, Y].map(|p| p - Z * 0.5));
        let (cloth, fold) = folding_cloth();
        let stop = AtomicBool::new(false);
        let mut scanner = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        scanner
            .measure(body.positions.clone(), fold.clone(), &stop)
            .unwrap();
        let accepted = |s: &Scanner<'_>| {
            assert_eq!(s.folded_vertices(), &[true; 6]);
            assert_eq!(
                s.stretched_vertices(),
                &[false, false, false, true, true, true]
            );
        };
        accepted(&scanner);
        assert_eq!(scanner.crossing_faces(), &[FaceId(1)]);
        assert!(matches!(
            scanner.measure(body.positions.clone(), vec![ZERO; 6], &stop),
            Err(Failure::CollapsedFace(_))
        ));
        accepted(&scanner);
        assert!(scanner.crossing_faces().is_empty());
        scanner
            .measure(body.positions.clone(), fold, &stop)
            .unwrap();
        assert_eq!(scanner.crossing_faces(), &[FaceId(1)]);

        // Cancel after staging a different set of crossings and marks.
        scanner.pending_crossings.push(FaceId(0));
        stop.store(true, Ordering::Relaxed);
        assert_eq!(scanner.commit_sample(&stop), Err(Failure::Cancelled));
        accepted(&scanner);
        assert_eq!(scanner.crossing_faces(), &[FaceId(1)]);
        stop.store(false, Ordering::Relaxed);
        scanner
            .measure(body.positions.clone(), cloth.positions.clone(), &stop)
            .unwrap();
        assert!(scanner.crossing_faces().is_empty());
        assert_eq!(scanner.folded_vertices(), &[false; 6]);
        assert_eq!(scanner.stretched_vertices(), &[false; 6]);
    }

    #[test]
    fn cloth_folds_and_stretch_follow_each_pose_independently_of_body_hits() {
        let body = mesh([ZERO, X, Y].map(|p| p - Z * 2.));
        let (cloth, fold) = folding_cloth();
        let stop = AtomicBool::new(false);
        let mut scanner = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let report = scanner
            .measure(body.positions.clone(), fold, &stop)
            .unwrap();
        assert_eq!((report.crossings, report.cloth_pairs), (0, 1));
        assert_eq!(report.cloth_example, Some([FaceId(0), FaceId(1)]));
        assert_eq!(
            report.stretch_edge,
            Some((FaceId(1), [VertexId(3), VertexId(4)]))
        );
        assert_eq!(report.stretch, 3.);
        assert_eq!(scanner.folded_vertices(), &[true; 6]);
        assert_eq!(
            &scanner.stretched_vertices()[..5],
            &[false, false, false, true, true]
        );
        let report = scanner
            .measure(body.positions.clone(), cloth.positions.clone(), &stop)
            .unwrap();
        assert_eq!((report.cloth_example, report.cloth_pairs), (None, 0));
        assert_eq!(report.stretch, 1.);
        assert_eq!(scanner.folded_vertices(), &[false; 6]);
        assert_eq!(scanner.stretched_vertices(), &[false; 6]);
    }
    #[test]
    fn interior_crossing_coplanar_touch_and_edge_clearance() {
        let a = [ZERO, X, Y];
        let b = [
            DVec3::new(0.4, -1., -1.),
            DVec3::new(0.4, 2., -1.),
            DVec3::new(0.4, 0., 1.),
        ];
        let pair = |cloth: Tri, body: Tri| {
            let stop = AtomicBool::new(false);
            let (body, cloth) = (mesh(body), mesh(cloth));
            let mut scanner = Scanner::new(&body, &cloth, 0.1, &stop).unwrap();
            let r = scanner
                .measure(body.positions.clone(), cloth.positions.clone(), &stop)
                .unwrap();
            let kind = match (r.crossings, r.touches, r.nearby) {
                (1, 0, 0) => Kind::Crossing,
                (0, 1, 0) => Kind::Touch,
                (0, 0, 1) => Kind::Nearby,
                _ => panic!("Expected one triangle pair, got {r:?}"),
            };
            (kind, (r.minimum_mm / 1000.).powi(2))
        };
        assert_eq!(pair(a, b), (Kind::Crossing, 0.));
        assert_eq!(pair(b, a), (Kind::Crossing, 0.));
        assert_eq!(pair(a, [X, X * 2., X + Y]), (Kind::Touch, 0.));
        assert_eq!(
            pair(a, [0.2 * X + 0.2 * Y, 0.6 * X + 0.2 * Y, 0.5 * X + 0.4 * Y]),
            (Kind::Touch, 0.)
        );
        let c = [0.5 * X - Y, 0.5 * X + Y, 2. * X].map(|p| p + 0.002 * Z);
        let (kind, d) = pair(a, c);
        assert_eq!(kind, Kind::Nearby);
        assert!((d.sqrt() - 0.002).abs() < 1e-12);
        let parallel = [Z * 0.002 - X, Z * 0.002 + X, Z * 0.002 + Y];
        let base = [-Y, Y, X];
        let (kind, d) = pair(parallel, base);
        assert_eq!(kind, Kind::Nearby);
        assert!((d.sqrt() - 0.002).abs() < 1e-12);
    }
    #[test]
    fn signed_sample_and_focus_follow_motion_and_cancel() {
        let body = mesh([ZERO, X, Y]);
        let cloth = mesh([0.1 * X + 0.1 * Y, 0.2 * X + 0.1 * Y, 0.1 * X + 0.2 * Y]);
        let stop = AtomicBool::new(false);
        let mut scanner = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let pose = |delta: f64, flip: bool| {
            let rotate = |p: DVec3| if flip { DVec3::new(-p.x, p.y, -p.z) } else { p };
            let b = body.positions.iter().copied().map(rotate).collect();
            let c = cloth
                .positions
                .iter()
                .enumerate()
                .map(|(i, p)| rotate(*p + Z * if i == 1 { delta } else { 0.005 }))
                .collect();
            (b, c)
        };
        let mut worst: Option<(usize, Report)> = None;
        for i in 0..31 {
            let (body, cloth) = pose(if i == 17 { -0.004 } else { 0.005 }, i > 12);
            let mut offsets = [DVec3::splat(1.); 3];
            let report = scanner
                .measure_with_offsets(body, cloth, &stop, Some(&mut offsets))
                .unwrap();
            if i == 17 {
                assert_eq!(scanner.crossing_faces(), &[FaceId(0)]);
                assert!(offsets[1].distance(-Z * 0.007) < 1e-10);
            } else {
                assert!(scanner.crossing_faces().is_empty());
                assert_eq!(offsets, [DVec3::ZERO; 3]);
            }
            if i != 17 {
                assert_eq!(report.faces, 0);
                assert!((report.minimum_mm - 5.).abs() < 1e-10);
            }
            if worst.as_ref().is_none_or(|(_, r)| report.worse_than(r)) {
                worst = Some((i, report));
            }
        }
        let (i, r) = worst.unwrap();
        assert_eq!((i, r.crossings, r.faces, r.unknown), (17, 1, 1, 0));
        assert!((r.depth_mm - 4.).abs() < 1e-8);
        let f = r.focus.unwrap();
        assert_eq!(
            (f.kind, f.vertex, f.garment, f.body),
            (Kind::Inside, VertexId(1), FaceId(0), FaceId(0))
        );
        let (b, c) = pose(0., false);
        stop.store(true, Ordering::Relaxed);
        assert!(matches!(
            scanner.measure(b, c, &stop),
            Err(Failure::Cancelled)
        ));
    }
}
