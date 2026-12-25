//! Full resolution body–garment checks. All internal distances are metres.
//! A local signed sample is only evidence near a reliably oriented surface.
//! Neither that sample nor the area of affected faces represents a volume.
use super::*;
use ad_domain::{Skeleton, VertexId};
use glam::DMat4;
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

const TOUCH: f64 = 1e-8;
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

// Clip a triangle to the plane through the other. When it straddles the
// plane, project the intersection segment onto their common line.
fn slice(t: Tri, origin: DVec3, n: DVec3, line: DVec3) -> Option<(f64, f64)> {
    let d = t.map(|p| (p - origin).dot(n));
    if !d.iter().any(|&v| v < -TOUCH) || !d.iter().any(|&v| v > TOUCH) {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for i in 0..3 {
        let j = (i + 1) % 3;
        if (d[i] < 0.) != (d[j] < 0.) {
            let v = t[i].lerp(t[j], d[i] / (d[i] - d[j])).dot(line);
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    Some((lo, hi))
}
/// Transverse crossing only. Coincident surfaces and touching edges are
/// handled separately by the complete contact scan.
pub fn crosses(a: Tri, b: Tri) -> bool {
    let na = area_vector(a).normalize();
    let nb = area_vector(b).normalize();
    let Some(line) = na.cross(nb).try_normalize() else {
        return false;
    };
    let Some((lo, hi)) = slice(a, b[0], nb, line) else {
        return false;
    };
    let Some((l, h)) = slice(b, a[0], na, line) else {
        return false;
    };
    hi.min(h) - lo.max(l) > TOUCH
}

// Strict area overlap, not point contact or touching edges. This check is
// necessary even on adjacent faces folded back over their shared edge.
fn coplanar_overlap(a: Tri, b: Tri) -> bool {
    let n = area_vector(a).normalize();
    if b.iter().any(|&v| (v - a[0]).dot(n).abs() > TOUCH) {
        return false;
    }
    let m = area_vector(b).normalize();
    if a.iter().any(|&v| (v - b[0]).dot(m).abs() > TOUCH) {
        return false;
    }
    for t in [a, b] {
        for i in 0..3 {
            let axis = n.cross(t[(i + 1) % 3] - t[i]).normalize();
            let project = |tri: Tri| {
                let v = tri.map(|p| (p - t[i]).dot(axis));
                (v[0].min(v[1]).min(v[2]), v[0].max(v[1]).max(v[2]))
            };
            let (lo, hi) = project(a);
            let (l, h) = project(b);
            if hi.min(h) - lo.max(l) <= TOUCH {
                return false;
            }
        }
    }
    true
}

impl Surface<'_> {
    /// Partition the same ordered walk for both serial and parallel scans.
    /// A zero cut visits leaf pairs, a positive cut hands whole subtrees
    /// to the next walk without reordering or skipping a candidate.
    fn pair_ranges(
        &self,
        root: (usize, usize),
        cut: usize,
        stop: &AtomicBool,
        mut visit: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<()> {
        let mut stack = vec![root];
        let mut visited = 0;
        while let Some((l, r)) = stack.pop() {
            if visited % 512 == 0 {
                check(stop)?;
            }
            visited += 1;
            let (a, b) = (&self.nodes[l], &self.nodes[r]);
            if Bounds(a.low, a.high).gap_sq(Bounds(b.low, b.high)) > TOUCH * TOUCH {
                continue;
            }
            if cut > 0 && a.range.len().max(b.range.len()) <= cut {
                visit(l, r)?;
                continue;
            }
            if l == r
                && let Some((i, j)) = a.children
            {
                stack.extend([(i, i), (i, j), (j, j)]);
                continue;
            }
            if let Some((i, j)) = a.children
                && (b.children.is_none() || a.range.len() >= b.range.len())
            {
                stack.extend([(i, r), (j, r)]);
                continue;
            }
            if let Some((i, j)) = b.children {
                stack.extend([(l, i), (l, j)]);
                continue;
            }

            visit(l, r)?;
        }
        Ok(())
    }

    fn self_batch(
        &self,
        root: (usize, usize),
        stop: &AtomicBool,
        mut found: impl FnMut(FaceId, FaceId, bool),
    ) -> Result<usize> {
        let limit = pair_limit(self.mesh.faces.len());
        let mut tests = 0;
        self.pair_ranges(root, 0, stop, |l, r| {
            let (a, b) = (&self.nodes[l], &self.nodes[r]);
            for &i in &self.order[a.range.clone()] {
                let t = self.tri(i);
                let bb = Bounds::new(t);
                for &j in &self.order[b.range.clone()] {
                    if l == r && i >= j {
                        continue;
                    }
                    let u = self.tri(j);
                    if bb.gap_sq(Bounds::new(u)) > TOUCH * TOUCH {
                        continue;
                    }
                    tests += 1;
                    if tests > limit {
                        return Err(Failure::PairLimit);
                    }
                    let crossing = crosses(t, u);
                    if crossing || coplanar_overlap(t, u) {
                        found(FaceId(i.min(j) as u32), FaceId(i.max(j) as u32), !crossing);
                    }
                }
            }

            Ok(())
        })?;
        Ok(tests)
    }

    /// Every point in an overlap is significant, even across a shared
    /// edge. Process independent node pairs concurrently on large meshes
    /// and replay their findings in the exact original order for repair.
    pub(super) fn self_intersections(
        &self,
        stop: &AtomicBool,
        mut found: impl FnMut(FaceId, FaceId, bool),
    ) -> Result<()> {
        let n = self.mesh.faces.len();
        let workers = workers(n);
        if workers == 1 {
            return self.self_batch((0, 0), stop, found).map(|_| ());
        }
        let mut jobs = Vec::new();
        self.pair_ranges((0, 0), n.div_ceil(16 * workers), stop, |l, r| {
            jobs.push((l, r));
            Ok(())
        })?;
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
            let count = self.self_batch(jobs[i], stop, |a, b, flat| {
                if pairs.len() < MAX_HITS {
                    pairs.push((a, b, flat));
                }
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
                for (a, b, flat) in pairs {
                    found(a, b, flat);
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

fn segment_distance_sq(p: DVec3, q: DVec3, a: DVec3, b: DVec3) -> f64 {
    let u = q - p;
    let v = b - a;
    let w = p - a;
    let uu = u.dot(u);
    let uv = u.dot(v);
    let vv = v.dot(v);
    let uw = u.dot(w);
    let vw = v.dot(w);
    let det = u.cross(v).length_squared();
    let mut s = if det > 1e-24 * uu * vv {
        ((uv * vw - vv * uw) / det).clamp(0., 1.)
    } else {
        0.
    };
    let t = (uv * s + vw) / vv;
    if t < 0. {
        s = (-uw / uu).clamp(0., 1.);
    } else if t > 1. {
        s = ((uv - uw) / uu).clamp(0., 1.);
    }
    (w + u * s - v * t.clamp(0., 1.)).length_squared()
}

fn closest(t: Tri, p: DVec3) -> DVec3 {
    let b = project(t, p);
    t[0] * b.x + t[1] * b.y + t[2] * b.z
}
/// Coplanar overlap has a contained vertex or overlapping/intersecting edges.
fn pair(a: Tri, b: Tri) -> (Kind, f64) {
    if crosses(a, b) {
        return (Kind::Crossing, 0.);
    }
    let mut best = f64::INFINITY;
    for i in 0..3 {
        best = best
            .min(a[i].distance_squared(closest(b, a[i])))
            .min(b[i].distance_squared(closest(a, b[i])));
        for j in 0..3 {
            best = best.min(segment_distance_sq(
                a[i],
                a[(i + 1) % 3],
                b[j],
                b[(j + 1) % 3],
            ));
        }
    }
    if best <= TOUCH * TOUCH {
        (Kind::Touch, 0.)
    } else {
        (Kind::Nearby, best)
    }
}

#[derive(Clone, Copy)]
struct Bounds(DVec3, DVec3);
impl Bounds {
    fn new([a, b, c]: Tri) -> Self {
        Self(a.min(b).min(c), a.max(b).max(c))
    }
    fn gap_sq(self, other: Self) -> f64 {
        (self.0 - other.1)
            .max(other.0 - self.1)
            .max(DVec3::ZERO)
            .length_squared()
    }
}
// The per-face work is part of the safety limit even when a later pass
// can reuse the answer. Both limits are below u32::MAX (see pair_limit).
#[derive(Clone, Copy, Default)]
struct FaceWork {
    visited: u32,
    tested: u32,
    crossed: bool,
}

impl Surface<'_> {
    fn tri(&self, i: usize) -> Tri {
        triangle(&self.mesh.faces[i], &self.points)
    }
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
        self.scan_crossings(other, points, stop, &[], &mut [])
    }

    /// Recheck the same topology against this fixed obstacle after local
    /// corrections. Both meshes are borrowed for the whole series. A cached
    /// answer is valid only if all three positions match exactly.
    pub fn track_crossings(
        &self,
        topology: &Mesh,
    ) -> impl FnMut(&[DVec3], &AtomicBool) -> Result<Vec<FaceId>> {
        let mut last = Vec::new();
        let mut work = vec![FaceWork::default(); topology.faces.len()];
        move |points, stop| {
            let result = self.scan_crossings(topology, points, stop, &last, &mut work);
            // A cancelled or invalid pass may have overwritten part of work.
            last.clear();
            if result.is_ok() {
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
        last: &[DVec3],
        work: &mut [FaceWork],
    ) -> Result<Vec<FaceId>> {
        let n = other.faces.len();
        let workers = workers(n);
        // A tracked scan owns mutable per-face state. Do not share that
        // state between jobs. Only split independent one-shot checks.
        if workers == 1 || !work.is_empty() || !last.is_empty() {
            return self
                .scan_range(other, points, stop, last, work, 0..n)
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
                &[],
                &mut [],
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

    fn scan_range(
        &self,
        other: &Mesh,
        points: &[DVec3],
        stop: &AtomicBool,
        last: &[DVec3],
        work: &mut [FaceWork],
        range: std::ops::Range<usize>,
    ) -> Result<(Vec<FaceId>, usize, usize)> {
        check(stop)?;
        if points.len() != other.positions.len() {
            return Err(Failure::InvalidInput);
        }
        let mut found = Vec::new();
        let mut stack = Vec::new();
        let mut visited = 0;
        let limit = pair_limit(other.faces.len());
        let mut tested = 0;
        for i in range {
            let face = &other.faces[i];
            if face
                .vertices
                .iter()
                .any(|id| id.0 as usize >= other.positions.len())
            {
                return Err(Failure::InvalidInput);
            }
            if i % 1024 == 0 {
                check(stop)?;
            }
            if !last.is_empty()
                && face.vertices.iter().all(|id| {
                    let v = id.0 as usize;
                    points[v] == last[v]
                })
            {
                let cached = work[i];
                visited += cached.visited as usize;
                tested += cached.tested as usize;
                if visited > limit * 4 || tested > limit {
                    return Err(Failure::PairLimit);
                }
                if cached.crossed {
                    found.push(FaceId(i as u32));
                }
                continue;
            }
            let start = (visited, tested, found.len());
            let tri = triangle(face, points);
            if tri.iter().any(|p| !p.is_finite()) {
                return Err(Failure::InvalidInput);
            }
            let bounds = Bounds::new(tri);
            stack.clear();
            stack.push(0);
            while let Some(node) = stack.pop() {
                if visited % 512 == 0 {
                    check(stop)?;
                }
                visited += 1;
                if visited > limit * 4 {
                    return Err(Failure::PairLimit);
                }
                let n = &self.nodes[node];
                if bounds.gap_sq(Bounds(n.low, n.high)) > TOUCH * TOUCH {
                    continue;
                }
                if let Some((l, r)) = n.children {
                    stack.extend([l, r]);
                    continue;
                }
                for &j in &self.order[n.range.clone()] {
                    let t = self.tri(j);
                    if bounds.gap_sq(Bounds::new(t)) > TOUCH * TOUCH {
                        continue;
                    }
                    tested += 1;
                    if tested > limit {
                        return Err(Failure::PairLimit);
                    }
                    if crosses(tri, t) {
                        found.push(FaceId(i as u32));
                        stack.clear();
                        break;
                    }
                }
            }
            if let Some(entry) = work.get_mut(i) {
                *entry = FaceWork {
                    visited: (visited - start.0) as u32,
                    tested: (tested - start.1) as u32,
                    crossed: found.len() != start.2,
                };
            }
        }
        Ok((found, visited, tested))
    }

    /// Candidate face IDs for repeated local edits within a bounded distance
    /// of the supplied triangle. As in crossed_faces, the narrow phase must
    /// still test the individual triangles.
    pub fn nearby_faces(&self, tri: Tri, radius: f64, stop: &AtomicBool) -> Result<Vec<FaceId>> {
        if tri.iter().any(|p| !p.is_finite()) || !(0.0..=1.).contains(&radius) {
            return Err(Failure::InvalidInput);
        }
        let bounds = Bounds::new(tri);
        let mut stack = vec![0];
        let mut found = Vec::new();
        let limit = radius * radius;
        let mut visited = 0;
        while let Some(node) = stack.pop() {
            if visited % 512 == 0 {
                check(stop)?;
            }
            visited += 1;
            let n = &self.nodes[node];
            if bounds.gap_sq(Bounds(n.low, n.high)) > limit {
                continue;
            }
            if let Some((l, r)) = n.children {
                stack.extend([l, r]);
            } else {
                for &i in &self.order[n.range.clone()] {
                    if bounds.gap_sq(Bounds::new(self.tri(i))) <= limit {
                        found.push(FaceId(i as u32));
                    }
                }
            }
        }
        Ok(found)
    }

    /// Refit the existing partition, preserving face and vertex identities.
    pub fn set_pose(&mut self, positions: Vec<DVec3>, stop: &AtomicBool) -> Result<()> {
        self.refit(positions, stop).map(|_| ())
    }

    // Preserve the topology, face IDs and partition across the entire clip.
    fn refit(&mut self, points: Vec<DVec3>, stop: &AtomicBool) -> Result<Vec<Bounds>> {
        if points.len() != self.mesh.positions.len() || points.iter().any(|p| !p.is_finite()) {
            return Err(Failure::InvalidInput);
        }
        let mut boxes = Vec::with_capacity(self.mesh.faces.len());
        for (i, f) in self.mesh.faces.iter().enumerate() {
            if i % 1024 == 0 {
                check(stop)?;
            }
            let tri = triangle(f, &points);
            if area_vector(tri).length_squared() < 1e-28 {
                return Err(Failure::CollapsedFace(FaceId(i as u32)));
            }
            boxes.push(Bounds::new(tri));
        }
        let nodes = self.nodes.to_mut();
        for i in (0..nodes.len()).rev() {
            let node = &nodes[i];
            let bounds = if let Some((l, r)) = node.children {
                let (l, r) = (&nodes[l], &nodes[r]);
                Bounds(l.low.min(r.low), l.high.max(r.high))
            } else {
                let mut bbox = boxes[self.order[node.range.start]];
                for &k in &self.order[node.range.clone()] {
                    bbox.0 = bbox.0.min(boxes[k].0);
                    bbox.1 = bbox.1.max(boxes[k].1);
                }
                bbox
            };
            nodes[i].low = bounds.0;
            nodes[i].high = bounds.1;
        }
        self.points = std::borrow::Cow::Owned(points);
        Ok(boxes)
    }
}

/// Check candidate positions against *identities* of existing intersections.
/// Trading an old contact for a new one elsewhere is still a regression.
/// The broad phase reuses the initial partition and refits just its bounds.
pub struct SelfGuard<'a> {
    surface: Surface<'a>,
    allowed: Vec<(FaceId, FaceId)>,
}
impl<'a> SelfGuard<'a> {
    pub fn new(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        // Self-intersection checks use triangle positions only.
        let surface = Surface::unsigned(mesh, stop)?;
        if surface.order.len() != mesh.faces.len() {
            return Err(Failure::InvalidInput);
        }
        let mut allowed = vec![];
        surface.self_intersections(stop, |i, j, _| allowed.push((i, j)))?;
        allowed.sort_unstable();
        Ok(Self { surface, allowed })
    }
    /// Transfer the immutable face partition to a full check. The next
    /// measure refits every face and validates the supplied positions anew.
    pub fn into_scanner(self, body: &'a Mesh, gap: f64, stop: &AtomicBool) -> Result<Scanner<'a>> {
        Scanner::from_indices(Surface::build(body, stop)?, self.surface, gap)
    }

    pub fn initial(&self) -> usize {
        self.allowed.len()
    }
    /// Accumulate the vertices of each new pair into the caller's backtracking map.
    /// Return the total number of candidate pairs, including previously existing ones.
    pub fn check_positions(
        &mut self,
        points: &[DVec3],
        rejected: &mut [bool],
        stop: &AtomicBool,
    ) -> Result<usize> {
        if rejected.len() != points.len() {
            return Err(Failure::InvalidInput);
        }
        let mesh = self.surface.mesh;
        self.visit_new_pairs(points, stop, |a, b| {
            for id in [a, b] {
                for v in mesh.faces[id.0 as usize].vertices {
                    rejected[v.0 as usize] = true;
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
        mut visit: impl FnMut(FaceId, FaceId),
    ) -> Result<usize> {
        self.surface.refit(points.to_vec(), stop)?;
        let mut present = vec![false; self.allowed.len()];
        let mut count = 0;
        self.surface.self_intersections(stop, |a, b, _| {
            count += 1;
            match self.allowed.binary_search(&(a, b)) {
                Ok(i) => present[i] = true,
                Err(_) => visit(a, b),
            }
        })?;
        for (&(a, b), seen) in self.allowed.iter().zip(present) {
            if !seen {
                visit(a, b);
            }
        }
        Ok(count)
    }

    /// Visit each new intersecting face pair exactly once. Existing overlaps
    /// still contribute to the total, but need no displacement constraint.
    pub fn visit_new_pairs(
        &mut self,
        points: &[DVec3],
        stop: &AtomicBool,
        mut visit: impl FnMut(FaceId, FaceId),
    ) -> Result<usize> {
        self.surface.refit(points.to_vec(), stop)?;
        let mut count = 0;
        self.surface.self_intersections(stop, |a, b, _| {
            count += 1;
            if self.allowed.binary_search(&(a, b)).is_err() {
                visit(a, b);
            }
        })?;
        Ok(count)
    }
}

pub struct Scanner<'a> {
    body: Surface<'a>,
    garment: Surface<'a>,
    gap: f64,
    crossing_faces: Vec<FaceId>,
    folded: Vec<bool>,
    stretched: Vec<bool>,
}
impl<'a> Scanner<'a> {
    pub fn new(body: &'a Mesh, garment: &'a Mesh, gap: f64, stop: &AtomicBool) -> Result<Self> {
        // Signed samples come exclusively from the body.
        Self::from_indices(
            Surface::build(body, stop)?,
            Surface::unsigned(garment, stop)?,
            gap,
        )
    }

    fn from_indices(body: Surface<'a>, garment: Surface<'a>, gap: f64) -> Result<Self> {
        if !(0.0..=1.).contains(&gap) {
            return Err(Failure::InvalidInput);
        }
        for surface in [&body, &garment] {
            if surface.order.len() != surface.mesh.faces.len() {
                let f = surface
                    .mesh
                    .faces
                    .iter()
                    .position(|f| {
                        area_vector(triangle(f, &surface.points)).length_squared() < 1e-28
                    })
                    .unwrap_or(0);
                return Err(Failure::CollapsedFace(FaceId(f as u32)));
            }
        }
        let folded = vec![false; garment.points.len()];
        let stretched = vec![false; garment.points.len()];
        Ok(Self {
            body,
            garment,
            gap,
            crossing_faces: vec![],
            folded,
            stretched,
        })
    }
    /// Count all overlaps at the current position. Before the first
    /// measure on a fresh scanner this is the input garment.
    pub fn cloth_pairs(&self, stop: &AtomicBool) -> Result<usize> {
        let mut count = 0;
        self.garment
            .self_intersections(stop, |_, _, _| count += 1)?;
        Ok(count)
    }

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
        check(stop)?;
        let deform = |s: &Surface<'_>| s.mesh.deform(rig, pose).ok_or(Failure::InvalidInput);
        self.measure(deform(&self.body)?, deform(&self.garment)?, stop)
    }
    pub fn measure(
        &mut self,
        body: Vec<DVec3>,
        garment: Vec<DVec3>,
        stop: &AtomicBool,
    ) -> Result<Report> {
        self.measure_with_offsets(body, garment, stop, None)
    }

    /// Optional per-point suggestions in the same frame as the measured mesh.
    /// Unknown contacts never generate an offset.
    pub fn measure_with_offsets(
        &mut self,
        body: Vec<DVec3>,
        garment: Vec<DVec3>,
        stop: &AtomicBool,
        mut offsets: Option<&mut [DVec3]>,
    ) -> Result<Report> {
        check(stop)?;
        self.crossing_faces.clear();
        if let Some(buf) = &mut offsets {
            if buf.len() != garment.len() {
                return Err(Failure::InvalidInput);
            }
            buf.fill(DVec3::ZERO);
        }
        let body_boxes = self.body.refit(body, stop)?;
        let garment_boxes = self.garment.refit(garment, stop)?;
        let mut stats = Report::default();
        let mut min_sq = f64::INFINITY;
        let mut under = vec![false; self.garment.points.len()];
        let mut deepest = None;
        for (i, &p) in self.garment.points.iter().enumerate() {
            if i % 256 == 0 {
                check(stop)?;
            }
            let hit = self.body.nearest(p);
            min_sq = min_sq.min(hit.distance * hit.distance);
            let Some(d) = hit.gap(p).filter(|v| *v >= -0.025) else {
                stats.unknown += 1;
                continue;
            };
            if let Some(buf) = &mut offsets
                && d < self.gap
            {
                buf[i] = hit.normal * (self.gap - d);
            }
            if d < -TOUCH {
                under[i] = true;
                if -d * 1000. > stats.depth_mm {
                    stats.depth_mm = -d * 1000.;
                    deepest = Some((VertexId(i as u32), hit.face));
                }
            }
        }
        let mut bad = vec![false; self.garment.mesh.faces.len()];
        let mut crossed = vec![false; bad.len()];
        let mut stack = vec![(0, 0)];
        let limit = pair_limit(self.garment.mesh.faces.len());
        let mut tested = 0;
        let mut visited = 0;
        let gap_sq = self.gap.max(TOUCH).powi(2);
        while let Some((ia, ib)) = stack.pop() {
            visited += 1;
            if visited % 512 == 0 {
                check(stop)?;
            }
            if visited > limit * 4 {
                return Err(Failure::PairLimit);
            }
            let a = &self.garment.nodes[ia];
            let b = &self.body.nodes[ib];
            if Bounds(a.low, a.high).gap_sq(Bounds(b.low, b.high)) > min_sq.max(gap_sq) {
                continue;
            }
            if let Some((l, r)) = a.children
                && (a.range.len() >= b.range.len() || b.children.is_none())
            {
                stack.extend([(l, ib), (r, ib)]);
                continue;
            }
            if let Some((l, r)) = b.children {
                stack.extend([(ia, l), (ia, r)]);
                continue;
            }
            for &i in &self.garment.order[a.range.clone()] {
                for &j in &self.body.order[b.range.clone()] {
                    if garment_boxes[i].gap_sq(body_boxes[j]) > min_sq.max(gap_sq) {
                        continue;
                    }
                    tested += 1;
                    if tested > limit {
                        return Err(Failure::PairLimit);
                    }
                    let (kind, d) = pair(self.garment.tri(i), self.body.tri(j));
                    let closer = d < min_sq;
                    min_sq = min_sq.min(d);
                    if d > gap_sq {
                        continue;
                    }
                    bad[i] = true;
                    match kind {
                        Kind::Crossing => {
                            stats.crossings += 1;
                            if !crossed[i] {
                                crossed[i] = true;
                                self.crossing_faces.push(FaceId(i as u32));
                            }
                        }
                        Kind::Touch => stats.touches += 1,
                        _ => stats.nearby += 1,
                    }
                    if stats.focus.is_none_or(|old| match old.kind {
                        Kind::Nearby => kind != Kind::Nearby || closer,
                        Kind::Touch => kind == Kind::Crossing,
                        _ => false,
                    }) {
                        let t = self.body.tri(j);
                        let distance = |v: VertexId| {
                            let p = self.garment.points[v.0 as usize];
                            p.distance_squared(closest(t, p))
                        };
                        let vertex = self.garment.mesh.faces[i]
                            .vertices
                            .into_iter()
                            .min_by(|&p, &q| distance(p).total_cmp(&distance(q)))
                            .unwrap();
                        stats.focus = Some(Finding {
                            garment: FaceId(i as u32),
                            body: FaceId(j as u32),
                            vertex,
                            kind,
                        });
                    }
                }
            }
        }
        // Use the refitted garment BVH for this pose. Retain one deterministic
        // pair to locate in the viewport without buffering all cloth contacts.
        self.folded.fill(false);
        self.stretched.fill(false);
        let faces = &self.garment.mesh.faces;
        self.garment.self_intersections(stop, |a, b, _| {
            stats.cloth_pairs += 1;
            for id in [a, b] {
                for v in faces[id.0 as usize].vertices {
                    self.folded[v.0 as usize] = true;
                }
            }
            if stats.cloth_example.is_none_or(|old| [a, b] < old) {
                stats.cloth_example = Some([a, b]);
            }
        })?;
        let (mut affected, mut area) = (0., 0.);
        for (i, f) in self.garment.mesh.faces.iter().enumerate() {
            let deformed = self.garment.tri(i);
            let rest = triangle(f, &self.garment.mesh.positions);
            let size = area_vector(deformed).length();
            area += size;
            if bad[i] || f.vertices.iter().any(|v| under[v.0 as usize]) {
                affected += size;
                stats.faces += 1;
            }
            if let Some((vertex, body)) = deepest
                && f.vertices.contains(&vertex)
            {
                stats.focus = Some(Finding {
                    garment: FaceId(i as u32),
                    body,
                    vertex,
                    kind: Kind::Inside,
                });
                deepest = None;
            }
            for k in 0..3 {
                let j = (k + 1) % 3;
                let ratio = deformed[k].distance(deformed[j]) / rest[k].distance(rest[j]);
                if ratio > Self::STRETCH_ALERT {
                    self.stretched[f.vertices[k].0 as usize] = true;
                    self.stretched[f.vertices[j].0 as usize] = true;
                }
                if ratio > stats.stretch {
                    stats.stretch = ratio;
                    stats.stretch_edge = Some((FaceId(i as u32), [f.vertices[k], f.vertices[j]]));
                }
            }
        }
        stats.minimum_mm = min_sq.sqrt() * 1000.;
        stats.percent = 100. * affected / area;
        check(stop)?;
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Skin};
    use glam::{Vec2, Vec3};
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
            .self_batch((0, 0), &stop, |a, b, flat| serial.push((a, b, flat)))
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
                &[],
                &mut [],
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
    #[test]
    fn cloth_folds_and_stretch_follow_each_pose_independently_of_body_hits() {
        let body = mesh([ZERO, X, Y].map(|p| p - Z * 2.));
        let mut cloth = mesh([ZERO, X, Y]);
        cloth.positions.extend([ZERO, X, Y].map(|p| p + Z));
        cloth.faces.push(Face {
            vertices: [VertexId(3), VertexId(4), VertexId(5)],
            slot: 0,
        });
        cloth.corners.extend_from_within(..);
        let stop = AtomicBool::new(false);
        let mut scanner = Scanner::new(&body, &cloth, 0.003, &stop).unwrap();
        let mut fold = cloth.positions.clone();
        fold[3] = DVec3::new(0.2, 0.2, -1.);
        fold[4] = DVec3::new(0.2, 0.2, 2.);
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
        assert!(
            (segment_distance_sq(Z * 0.002 - X, Z * 0.002 + X, -Y, Y).sqrt() - 0.002).abs() < 1e-12
        );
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
