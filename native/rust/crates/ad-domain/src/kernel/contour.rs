//! Surface-relative displacement and sampling. The host owns the BVH
//! and fallible lattice storage. Blood owns each cancellable projection.
use super::{
    exact::Site,
    invoke,
    layout::Placement,
    nearest::{Index, SurfaceHit},
    panel::Stencil,
    refit::Node,
    seams::Error,
};
use crate::{Face, Mesh, Samples, Skin};
use glam::{DMat4, DVec3};
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Sample {
    pub index: usize,
    pub strength: f64,
    pub nodes: Stencil,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Plane(pub usize, pub DVec3, pub f64);

const _: () = {
    assert!(size_of::<Plane>() == 40 && std::mem::offset_of!(Plane, 1) == 8);
    assert!(std::mem::offset_of!(Plane, 2) == 32);
};

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Clearance {
    pub normal: DVec3,
    pub gap: f64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SlideStep {
    delta: DVec3,
    correction: DVec3,
}

blood_layout!(SlideStep: 48, 8, correction: 24);
blood_layout!(Sample: 144, 8, nodes: 16, strength: 8);
blood_layout!(Clearance: 32, 8, gap: 24);

#[derive(Default)]
#[repr(C)]
struct MotionCursor {
    read: usize,
    count: usize,
}

blood_layout!(MotionCursor: 16, 8, count: 8);

blood_api! {
    fn ad_contour_repair(
        source: &[DVec3], full: &[DVec3], crossings: usize, pairs: usize, initial: usize,
        saved: &mut [DVec3], trial: &mut [DVec3], plan: &mut Repair, stop: &AtomicBool,
    ) -> u32 as ContourRepairCall;
    fn ad_contour_planes(
        body: &[DVec3], faces: &[Face], base: &[DVec3], points: &[DVec3], posed: &[DVec3],
        hits: &[SurfaceHit], samples: &[Sample], cursor: &mut MotionCursor, skin: &Skin, palette: &[f64], hold: &mut [f64],
        planes: &mut [Plane],
    ) -> u32 as ContourPlanesCall;
    fn ad_contour_protect(
        samples: &[Sample], planes: &[Plane], hold: &[f64], base: &[DVec3],
        field: &mut [DVec3], points: &mut [DVec3], stop: &AtomicBool,
    ) -> u32;
    fn ad_contour_plan(
        body: &[DVec3], gap: f64, pull: f64, placed: u8, upper: u8, torso: u8, plan: &mut ContourPlan,
    ) -> u32;
    fn ad_contour_solve(
        body: &Index,
        mask: &[u8], selected: &[usize], trunk: &[Node], samples: &[Sample], weights: &[f64],
        limits: &mut [Clearance], field: &mut [DVec3], scratch: &mut [DVec3],
        points: &mut [DVec3], plan: &mut ContourPlan, stop: &AtomicBool,
    ) -> u32 as ContourSolveCall;
    fn ad_slide_targets(
        skin: &Index, points: &[DVec3], first: usize, anchors: &[Clearance], bind: &mut [Clearance], steps: &mut [SlideStep],
    ) -> u32;
    fn ad_slide_move(
        samples: &[Sample], weights: &[f64], anchors: &[Clearance], distance: f64,
        placement: &[Placement], remaining: u32, steps: &mut [SlideStep],
        field: &mut [DVec3], points: &mut [DVec3],
    ) -> u32 as SlideMoveCall;
    fn ad_contour_poses(
        globals: &[f64], bones: usize, output: &mut [usize],
    ) -> u32;
}

#[derive(Default)]
#[repr(C)]
struct Grid {
    used: usize,
    rows: usize,
}

blood_layout!(Grid: 16, 8, rows: 8);

blood_api! {
    fn ad_contour_cells(
        points: &[DVec3], first: usize, pitch: f64, locked: &[u8], floor: f64, height: f64,
        sites: &mut [Site], buckets: &mut [u32], samples: &mut [Sample], weights: &mut [f64], grid: &mut Grid,
    ) -> u32 as ContourCellsCall;
    fn ad_contour_links(
        sites: &[Site], buckets: &[u32], stop: &AtomicBool, pairs: &mut [usize],
    ) -> usize;

}

/// One private lattice per pending field. Blood assigns site IDs and owns
/// the digital search tree. The host can move its arrays between batches.
pub struct Nodes {
    sites: Vec<Site>,
    buckets: Vec<u32>,
    used: usize,
}

impl Nodes {
    pub(super) fn bucket_count(points: usize) -> usize {
        // Four buckets per input shorten lookups for sparse grids. Cap the
        // hint at 1 MiB. Even one bucket handles every distinct key.
        points.clamp(4, 65_536).next_power_of_two() * 4
    }

    pub fn new(points: usize) -> Self {
        let count = Self::bucket_count(points);
        Self {
            sites: Vec::new(),
            buckets: vec![0; count],
            used: 0,
        }
    }

    pub fn clear(&mut self) {
        self.buckets.fill(0);
        self.used = 0;
    }

    pub fn len(&self) -> usize {
        self.used
    }

    pub fn is_empty(&self) -> bool {
        self.used == 0
    }

    pub(super) fn sites(&self) -> &[Site] {
        &self.sites[..self.used]
    }

    pub(super) fn buckets(&self) -> &[u32] {
        &self.buckets
    }

    /// A zero growth allowance lends just the active prefix for a read pass.
    pub(super) fn extend(
        &mut self,
        extra: usize,
        fill: impl FnOnce(&mut [Site], &mut [u32], usize) -> Option<usize>,
    ) -> Option<()> {
        let end = self.used.checked_add(extra)?;
        if end > u32::MAX as usize {
            return None;
        }
        if end > self.sites.len() {
            self.sites.try_reserve(end - self.sites.len()).ok()?;
            self.sites.resize(end, Site::default());
        }
        let used = fill(&mut self.sites[..end], &mut self.buckets, self.used)?;
        if !(self.used..=end).contains(&used) {
            return None;
        }
        self.used = used;
        Some(())
    }

    /// One edge at most per positive axis. Only publish a complete graph.
    pub fn links(&self, stop: &AtomicBool) -> Result<Vec<[usize; 2]>, Error> {
        Error::check(stop)?;
        let mut pairs = Vec::<[usize; 2]>::new();
        let limit = self.used.checked_mul(3).ok_or(Error::Invalid)?;
        let status = super::append_counted(&mut pairs, limit, |out| {
            ad_contour_links(self.sites(), &self.buckets, stop, out.as_flattened_mut())
        });
        Error::check(stop)?;
        status.ok_or(Error::Invalid)?;
        Ok(pairs)
    }
}

#[derive(Default)]
pub struct Lattice {
    pub samples: Vec<Sample>,
    pub weights: Vec<f64>,
}

impl Nodes {
    // Blood indexes every page in the garment's coordinate system. Lend
    // only initialized scratch, then copy validated rows in source order.
    fn cells(
        &mut self,
        points: &[DVec3],
        pitch: f64,
        mask: (&[bool], Option<(f64, f64)>),
        mut mass: Option<&mut Vec<f64>>,
        stop: &AtomicBool,
        mut append: impl FnMut(&[Sample]) -> Option<()>,
    ) -> Result<(), Error> {
        let locked = super::flag_bytes(mask.0);
        let (floor, height) = mask.1.unwrap_or_default();
        let mut scratch = [Sample::default(); 256];
        for (page, batch) in points.chunks(scratch.len()).enumerate() {
            let first = page * scratch.len();
            if first.is_multiple_of(1024) {
                super::check_stop(stop, Error::Cancelled)?;
            }
            let samples = &mut scratch[..batch.len()];
            let mut grid = Grid::default();
            self.extend(8 * batch.len(), |sites, buckets, used| {
                grid.used = used;
                let weights = if let Some(w) = &mut mass {
                    if sites.len() > w.len() {
                        w.try_reserve(sites.len() - w.len()).ok()?;
                        w.resize(sites.len(), 0.);
                    }
                    w.as_mut_slice()
                } else {
                    &mut []
                };
                let result = ContourCellsCall {
                    points: batch,
                    first,
                    pitch,
                    locked,
                    floor,
                    height,
                    sites,
                    buckets,
                    samples,
                    weights,
                    grid: &mut grid,
                }
                .invoke()?;
                (result == 1).then_some(grid.used)
            })
            .ok_or(Error::Invalid)?;
            let rows = samples.get(..grid.rows).ok_or(Error::Invalid)?;
            let indices = first..first + batch.len();
            if rows.windows(2).any(|p| p[0].index >= p[1].index)
                || rows.iter().any(|r| {
                    !indices.contains(&r.index) || r.nodes.iter().any(|w| w.0 >= grid.used)
                })
            {
                return Err(Error::Invalid);
            }
            append(rows).ok_or(Error::Invalid)?;
        }
        Ok(())
    }

    pub fn stencils(
        &mut self,
        points: &[DVec3],
        pitch: f64,
        stop: &AtomicBool,
    ) -> Result<Vec<Stencil>, Error> {
        let mut out = Vec::new();
        out.try_reserve_exact(points.len())
            .map_err(|_| Error::Invalid)?;
        self.cells(points, pitch, (&[], None), None, stop, |rows| {
            out.extend(rows.iter().map(|r| r.nodes));
            Some(())
        })?;
        (out.len() == points.len())
            .then_some(out)
            .ok_or(Error::Invalid)
    }
}

impl Lattice {
    pub fn sample<const WEIGHTED: bool>(
        &mut self,
        points: &[DVec3],
        pitch: f64,
        locked: &[bool],
        torso: Option<(f64, f64)>,
        nodes: &mut Nodes,
        stop: &AtomicBool,
    ) -> Result<(), Error> {
        nodes.clear();
        self.samples.clear();
        if !WEIGHTED {
            self.weights.clear();
        }
        let mass = WEIGHTED.then_some(&mut self.weights);
        nodes.cells(points, pitch, (locked, torso), mass, stop, |rows| {
            self.samples.try_reserve(rows.len()).ok()?;
            self.samples.extend_from_slice(rows);
            Some(())
        })?;
        self.weights.truncate(nodes.len());
        Ok(())
    }
}

/// Ignore root travel and repeated poses when choosing samples from a loop.
pub fn poses(samples: &Samples, limit: usize) -> Option<Vec<usize>> {
    let mut output = Vec::new();
    super::append_counted(&mut output, limit.min(256), |ids| {
        ad_contour_poses(
            super::matrix_scalars(&samples.globals),
            samples.bones as usize,
            ids,
        )
    })?;
    output
        .iter()
        .all(|&id| id < samples.frames())
        .then_some(output)
}

#[derive(Debug)]
pub enum PlaneError {
    Contour,
    Gradient,
}

pub struct Protection<'a> {
    samples: &'a [Sample],
    base: &'a [DVec3],
    hold: Vec<f64>,
    planes: Vec<Plane>,
}

impl<'a> Protection<'a> {
    pub fn new(samples: &'a [Sample], base: &'a [DVec3], nodes: usize) -> Self {
        Self {
            samples,
            base,
            hold: vec![0.; nodes],
            planes: vec![],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.planes.is_empty() && self.hold.iter().all(|&h| h == 0.)
    }

    /// Borrow the adjusted garment points without cloning the mesh or skin.
    pub fn pose(mesh: &Mesh, points: &[DVec3], palette: &[DMat4], out: &mut [DVec3]) -> bool {
        if palette.len() != mesh.skin.bones as usize || points.len() != mesh.positions.len() {
            return false;
        }
        let mut frame = super::Deform::new(palette, &mut [], Some(mesh), None);
        frame.positions = points;
        frame.output = out;
        frame.invoke() == Some(1)
    }

    /// Discard this session on error. A rejected pose publishes no planes,
    /// but may already have contributed to the cumulative hold field.
    pub fn collect(
        &mut self,
        body: &Mesh,
        points: &[DVec3],
        skin: &Skin,
        pose: Option<(&[DVec3], &[DMat4])>,
        hits: &[SurfaceHit],
    ) -> Result<&[Plane], PlaneError> {
        let (posed, palette) = pose.unwrap_or_default();
        if hits.len() != points.len()
            || pose.is_some() && (posed.len() != points.len() || palette.is_empty())
        {
            return Err(PlaneError::Contour);
        }
        let start = self.planes.len();
        let mut cursor = MotionCursor::default();
        while cursor.read < hits.len() {
            let remaining = hits.len() - cursor.read;
            if self.planes.try_reserve(remaining.min(512)).is_err() {
                self.planes.truncate(start);
                return Err(PlaneError::Contour);
            }
            let extra = remaining.min(self.planes.capacity() - self.planes.len());
            self.planes
                .resize(self.planes.len() + extra, Plane::default());
            let (before, previous_count) = (cursor.read, cursor.count);
            let status = ContourPlanesCall {
                body: &body.positions,
                faces: &body.faces,
                base: self.base,
                points,
                posed,
                hits,
                samples: self.samples,
                cursor: &mut cursor,
                skin,
                palette: super::matrix_scalars(palette),
                hold: &mut self.hold,
                planes: &mut self.planes[start..],
            }
            .invoke();
            let available = self.planes.len() - start;
            let advanced = cursor.read > before
                && cursor.count >= previous_count
                && cursor.count - previous_count <= cursor.read - before;
            match status {
                Some(1) if advanced && cursor.read == hits.len() && cursor.count <= available => {
                    self.planes.truncate(start + cursor.count);
                }
                Some(2) if advanced && cursor.read < hits.len() && cursor.count == available => (),
                _ => {
                    self.planes.truncate(start);
                    return Err(if status == Some(3) {
                        PlaneError::Gradient
                    } else {
                        PlaneError::Contour
                    });
                }
            }
        }
        Ok(&self.planes[start..])
    }

    pub fn apply(
        &self,
        field: &mut [DVec3],
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<(), Error> {
        match ad_contour_protect(
            self.samples,
            &self.planes,
            &self.hold,
            self.base,
            field,
            points,
            stop,
        ) {
            Some(1) => Ok(()),
            Some(2) => Err(Error::Cancelled),
            _ => Err(Error::Invalid),
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct ContourPlan {
    floor: f64,
    pub height: f64,
    pub center: f64,
    pitch: f64,
    desired: f64,
    pull: f64,
    pass: u32,
    count: u8,
    placed: u8,
    torso: u8,
}

blood_layout!(ContourPlan: 56, 8, pass: 48, torso: 54);

pub fn plan(
    body: &[DVec3],
    gap: f64,
    pull: f64,
    placed: bool,
    upper: bool,
    torso: bool,
) -> Option<ContourPlan> {
    let mut plan = ContourPlan::default();
    let [placed, upper, torso] = [placed, upper, torso].map(u8::from);
    let status = ad_contour_plan(body, gap, pull, placed, upper, torso, &mut plan)?;
    (status == 1).then_some(plan)
}

impl ContourPlan {
    /// Lend the same mesh with two different trees. Rebuild the lattice
    /// only when Blood requests resampling on the newly projected pose.
    /// Reuse initialized scratch between poses. No page cursor crosses the ABI.
    pub fn solve(
        mut self,
        skin: Index<'_>,
        torso: Option<Index<'_>>,
        locked: &[bool],
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<(Vec<Sample>, Vec<DVec3>), Error> {
        let trunk = torso.as_ref();
        if trunk.is_some_and(|t| {
            !std::ptr::eq(t.points, skin.points) || !std::ptr::eq(t.faces, skin.faces)
        }) {
            return Err(Error::Invalid);
        }
        let band = trunk.map(|_| (self.floor, self.height));
        let mut nodes = Nodes::new(points.len());
        let mut grid = Lattice::default();
        let mut limits = Vec::new();
        let mut field = Vec::new();
        let mut scratch = Vec::new();
        loop {
            grid.sample::<true>(points, self.pitch, locked, band, &mut nodes, stop)?;
            if grid.samples.is_empty() {
                return Ok((grid.samples, Vec::new()));
            }
            let count = nodes.len();
            super::resize_buffer(&mut field, count).map_err(|_| Error::Invalid)?;
            super::resize_buffer(&mut limits, grid.samples.len()).map_err(|_| Error::Invalid)?;
            if trunk.is_none() {
                super::resize_buffer(&mut scratch, count).map_err(|_| Error::Invalid)?;
            }
            let pass = self.pass;
            let result = ContourSolveCall {
                body: &skin,
                mask: trunk.map_or(&[], |t| t.flags),
                selected: trunk.map_or(&[], |t| t.order),
                trunk: trunk.map_or(&[], |t| t.nodes),
                samples: &grid.samples,
                weights: &grid.weights,
                limits: &mut limits,
                field: &mut field,
                scratch: &mut scratch,
                points,
                plan: &mut self,
                stop,
            }
            .invoke();
            match result {
                Some(1) if self.pass > pass => return Ok((grid.samples, field)),
                Some(2) if self.pass > pass && self.pass < self.count.into() => (),
                Some(3) => return Err(Error::Cancelled),
                _ => return Err(Error::Invalid),
            }
        }
    }
}

impl Lattice {
    /// Borrow the immutable registration and a pending pose. Blood supplies
    /// the number of target passes still required before span protection.
    pub fn advance(
        &self,
        anchors: &[Clearance],
        distance: f64,
        edit: Option<(&Placement, u32)>,
        steps: &mut [SlideStep],
        field: &mut [DVec3],
        points: &mut [DVec3],
    ) -> Option<u32> {
        let (placement, remaining) = edit
            .map(|(p, n)| (std::slice::from_ref(p), n))
            .unwrap_or_default();
        let next = SlideMoveCall {
            samples: &self.samples,
            weights: &self.weights,
            anchors,
            distance,
            placement,
            remaining,
            steps,
            field,
            points,
        }
        .invoke()?
        .checked_sub(1)?;
        let valid = match edit {
            None => next == 0,
            Some((_, 0)) => (1..=12).contains(&next),
            Some((_, n)) => next + 1 == n,
        };
        valid.then_some(next)
    }
}

/// Each worker supplies either a disjoint anchor batch or the matching
/// movement batch. The surface index is never mutated.
pub fn targets(
    index: &Index<'_>,
    points: &[DVec3],
    first: usize,
    anchors: &[Clearance],
    bind: &mut [Clearance],
    steps: &mut [SlideStep],
) -> Option<()> {
    (ad_slide_targets(index, points, first, anchors, bind, steps)? == 1).then_some(())
}

#[repr(C)]
#[derive(Default)]
pub struct Repair {
    attempt: usize,
    crossings: usize,
    added: usize,
}
blood_layout!(Repair: 24, 8, crossings: 8, added: 16);

pub enum Request {
    Cancelled,
    Reference,
    Fit,
    Finished(bool),
}

impl Repair {
    pub fn reference(&mut self, crossings: usize) {
        self.crossings = crossings;
    }

    pub fn advance(
        &mut self,
        source: &[DVec3],
        full: &[DVec3],
        counts: (usize, usize, usize),
        saved: &mut [DVec3],
        trial: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Option<Request> {
        let before = self.attempt;
        // SAFETY: the state and two pending shapes have exclusive, independent
        // storage. The source and full displacement remain borrowed until return.
        match (ContourRepairCall {
            source,
            full,
            crossings: counts.0,
            pairs: counts.1,
            initial: counts.2,
            saved,
            trial,
            plan: self,
            stop,
        })
        .invoke()?
        {
            1 => Some(Request::Cancelled),
            2 if before == 0 && self.attempt == 1 && saved.is_empty() => Some(Request::Reference),
            3 if before < self.attempt && (2..=3).contains(&self.attempt) => Some(Request::Fit),
            4 => Some(Request::Finished(true)),
            5 => Some(Request::Finished(false)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_cancellation_precedes_clean_scan_and_preserves_pending_data() {
        let mut plan = Repair::default();
        let base = [DVec3::ZERO; 4097];
        let full = [DVec3::X; 4097];
        let mut points = full;
        let mut saved = base;
        let stop = AtomicBool::new(true);
        assert!(matches!(
            plan.advance(&base, &full, (0, 0, 0), &mut [], &mut points, &stop),
            Some(Request::Cancelled)
        ));
        assert_eq!(plan.attempt, 0);
        stop.store(false, Ordering::Relaxed);
        assert!(matches!(
            plan.advance(&base, &full, (2, 1, 1), &mut [], &mut points, &stop),
            Some(Request::Reference)
        ));
        plan.reference(3);
        stop.store(true, Ordering::Relaxed);
        assert!(matches!(
            plan.advance(&base, &full, (2, 1, 1), &mut saved, &mut points, &stop),
            Some(Request::Cancelled)
        ));
        assert_eq!(saved, base);
        assert_eq!(points, full);
        stop.store(false, Ordering::Relaxed);
        assert!(matches!(
            plan.advance(&base, &full, (2, 1, 1), &mut saved, &mut points, &stop),
            Some(Request::Fit)
        ));
        assert_eq!(saved, full);
        assert_eq!(points[4096].x, 0.88);
    }
    #[test]
    fn cancelled_or_mismatched_contour_never_starts_projection() {
        let body = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [Face {
            vertices: [0, 1, 2].map(crate::VertexId),
            slot: 0,
        }];
        let nodes = [Node::leaf(DVec3::ZERO, DVec3::ONE, &(0..1))];
        let index = || Index {
            points: &body,
            faces: &faces,
            flags: &[0],
            order: &[0],
            nodes: &nodes,
        };
        let stop = AtomicBool::new(true);
        let p = plan(&body, 0.001, 1., false, true, true).unwrap();
        let initial = vec![DVec3::new(0.1, 0.6, 0.02); 1025];
        let mut points = initial.clone();
        assert!(matches!(
            p.solve(index(), Some(index()), &[], &mut points, &stop),
            Err(Error::Cancelled)
        ));
        stop.store(false, Ordering::Relaxed);
        let other = [DVec3::ZERO, DVec3::X, DVec3::Z];
        let trunk = Index {
            points: &other,
            ..index()
        };
        assert!(matches!(
            p.solve(index(), Some(trunk), &[], &mut points, &stop),
            Err(Error::Invalid)
        ));
        let broken = Index {
            order: &[1],
            ..index()
        };
        assert!(matches!(
            p.solve(index(), Some(broken), &[], &mut points, &stop),
            Err(Error::Invalid)
        ));
        assert_eq!(points, initial);
        let (samples, field) = p
            .solve(index(), Some(index()), &[true; 512], &mut points, &stop)
            .unwrap();
        assert_eq!(samples.len(), 513);
        assert!(field.len() >= 8);
        assert_eq!(&points[..512], &initial[..512]);
        assert!(points[1024].z < initial[1024].z);
        assert_eq!(p.count, 5);
        let mut retry = initial;
        p.solve(index(), Some(index()), &[true; 512], &mut retry, &stop)
            .unwrap();
        assert_eq!(retry, points);
    }

    #[test]
    fn later_malformed_contact_precedes_an_earlier_bad_gradient() {
        let points = [DVec3::ZERO; 513];
        let body = Mesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            faces: vec![Face {
                vertices: [0, 1, 2].map(crate::VertexId),
                slot: 0,
            }],
            corners: vec![],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 1,
                offsets: vec![],
                influences: vec![],
            },
        };
        let samples: Vec<_> = (0..points.len())
            .map(|index| Sample {
                index,
                ..Sample::default()
            })
            .collect();
        let mut plan = Protection::new(&samples, &points, 1);
        let mut hits = [SurfaceHit {
            normal: DVec3::Z,
            bary: DVec3::X,
            ..SurfaceHit::default()
        }; 513];
        let pose = Some((points.as_slice(), [DMat4::IDENTITY].as_slice()));
        assert!(matches!(
            plan.collect(&body, &points, &body.skin, pose, &hits),
            Err(PlaneError::Gradient)
        ));
        hits[512].normal.z = f64::NAN;
        assert!(matches!(
            plan.collect(&body, &points, &body.skin, pose, &hits),
            Err(PlaneError::Contour)
        ));
        assert!(plan.planes.is_empty());
    }

    #[test]
    fn projection_keeps_the_final_plane_beyond_the_page_and_obeys_stop() {
        let mut sample = Sample::default();
        sample.nodes[0].1 = 1.;
        let base = [DVec3::ZERO];
        let samples = [sample];
        let mut motion = Protection::new(&samples, &base, 1);
        motion.planes.resize(8192, Plane(0, DVec3::Z, 0.));
        motion.planes.push(Plane(0, DVec3::Z, 0.001));
        let mut field = [DVec3::ZERO];
        let mut points = [DVec3::X];
        let stop = AtomicBool::new(true);
        assert_eq!(
            motion.apply(&mut field, &mut points, &stop),
            Err(Error::Cancelled)
        );
        assert_eq!(points, [DVec3::X]);
        stop.store(false, Ordering::Relaxed);
        motion.apply(&mut field, &mut points, &stop).unwrap();
        let mut expected = 0.;
        for _ in 0..4 {
            expected += 0.55 * (0.001 - expected);
        }
        assert_eq!(points[0].z, expected);
    }
}

#[cfg(test)]
mod lattice_tests {
    use super::*;

    #[test]
    fn biased_lattice_keys_restore_signed_sites_including_the_upper_corner() {
        let p = DVec3::new(-1e20, 1e20, -0.5);
        let mut nodes = Nodes::new(1);
        nodes.stencils(&[p], 1., &AtomicBool::new(false)).unwrap();
        assert_eq!(nodes.sites()[0].key, [0, 4_294_967_295, 2_147_483_647]);
        assert_eq!(nodes.sites()[7].key, [1, 4_294_967_296, 2_147_483_648]);
    }

    #[test]
    fn page_masks_keep_source_order_and_cancellation_drops_stale_mass() {
        let points = vec![DVec3::new(0., 0.75, 0.); 2051];
        let mut locked = vec![true; 1025];
        locked[255] = false;
        locked[256] = false;
        let mut nodes = Nodes::new(points.len());
        let mut grid = Lattice::default();
        let stop = AtomicBool::new(false);
        grid.sample::<true>(&points, 1., &locked, Some((0., 1.)), &mut nodes, &stop)
            .unwrap();
        assert!(
            grid.samples
                .iter()
                .map(|s| s.index)
                .eq([255, 256].into_iter().chain(1025..2051))
        );
        assert_eq!(nodes.len(), 8);
        assert_eq!(grid.weights.iter().sum::<f64>(), 1028.);
        stop.store(true, Ordering::Relaxed);
        assert_eq!(
            grid.sample::<false>(&points, 1., &[], None, &mut nodes, &stop),
            Err(Error::Cancelled)
        );
        assert!(grid.weights.is_empty() && grid.samples.is_empty() && nodes.is_empty());
        assert_eq!(
            nodes.stencils(&points, 1., &stop).err(),
            Some(Error::Cancelled)
        );
        assert!(nodes.is_empty());
    }

    #[test]
    fn exact_first_insertion_order_survives_reuse_and_collisions() {
        let points: Vec<_> = (0..4097)
            .map(|i| DVec3::new(i as f64 * 2., (i % 13) as f64, -1.))
            .collect();
        let mut nodes = Nodes::new(0);
        // Use the smallest permitted index to force collisions independently
        // of the bucket function. No coordinate is shared by adjacent rows.
        nodes.buckets.truncate(1);
        for size in [points.len(), 3] {
            nodes.clear();
            let rows = nodes
                .stencils(&points[..size], 1., &AtomicBool::new(false))
                .unwrap();
            assert_eq!(rows.len(), size);
            for (i, row) in rows.into_iter().enumerate() {
                for (corner, node) in row.into_iter().enumerate() {
                    assert_eq!(node.0, i * 8 + corner);
                    assert_eq!(node.1, if corner == 0 { 1. } else { 0. });
                }
            }
            assert_eq!(nodes.len(), size * 8);
            assert_eq!(nodes.links(&AtomicBool::new(true)), Err(Error::Cancelled));
            let links = nodes.links(&AtomicBool::new(false)).unwrap();
            assert!(links.windows(2).all(|p| p[0] < p[1]));
            assert!(links.len() >= size * 12);
            assert!(links.iter().flatten().all(|&id| id < nodes.len()));
        }
    }
}
