//! Fit one spread glove without retaining an extra cloud of body points.
#[cfg(test)]
use super::Ordering;
use super::{AtomicBool, invoke};
use crate::kernel::{contour::Nodes, exact::Site, flag_bytes};
use glam::{DMat3, DVec3};

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    Rejected,
}

#[derive(Default)]
#[repr(C)]
pub struct Fit {
    root: DVec3,
    length: f64,
    frame: DMat3,
    pub pivot: DVec3,
    pub scale: f64,
    pub turn: DMat3,
    count: u64,
    anchors: [[DVec3; 2]; 30],
}

blood_layout!(Fit: 1656, 8, pivot: 104, anchors: 216);

blood_api! {
    fn ad_glove_anchors(
        samples: &[DVec3], row: &mut [DVec3], joints: &[DVec3], body: &[DVec3], detect: u32,
        fit: &mut Fit, stop: &AtomicBool,
    ) -> u32;
}

pub fn spread(points: &[DVec3]) -> Result<Option<[DVec3; 5]>, super::Rejected> {
    let mut row = [DVec3::ZERO; 5];
    let status = ad_glove_anchors(
        points,
        &mut row,
        &[],
        &[],
        1,
        &mut Fit::default(),
        &AtomicBool::new(false),
    );
    super::detection(status, row)
}

impl Fit {
    pub fn new(root: DVec3, length: f64, frame: DMat3) -> Self {
        Self {
            root,
            length,
            frame,
            ..Self::default()
        }
    }

    /// False means the hand cannot be matched. Never expose a partial batch
    /// or use a runtime failure as evidence for another orientation.
    pub fn scan(
        &mut self,
        samples: &[DVec3],
        row: &[DVec3; 5],
        joints: &[DVec3; 15],
        body: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<bool, Failure> {
        self.register(samples, Some(row), joints, body, stop)
    }

    pub fn register(
        &mut self,
        samples: &[DVec3],
        row: Option<&[DVec3; 5]>,
        joints: &[DVec3; 15],
        body: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<bool, Failure> {
        let mut sites = row.copied().unwrap_or_default();
        let status = ad_glove_anchors(
            samples,
            &mut sites,
            joints,
            body,
            row.is_none().into(),
            self,
            stop,
        );
        self.matched(status)
    }

    fn matched(&mut self, status: Option<u32>) -> Result<bool, Failure> {
        let count = std::mem::take(&mut self.count);
        match status {
            Some(1) if count == 0 => Ok(false),
            Some(2) if (6..=30).contains(&count) => {
                self.count = count;
                Ok(true)
            }
            Some(3) => Err(Failure::Cancelled),
            _ => Err(Failure::Rejected),
        }
    }

    pub fn support(&self) -> impl Iterator<Item = (DVec3, DVec3)> + '_ {
        self.anchors
            .iter()
            .take(self.count as usize)
            .map(|&[p, d]| (p, d))
    }
}

#[derive(Default)]
#[repr(C)]
struct SpreadCloud {
    low: DVec3,
    high: DVec3,
    center: DVec3,
    span: f64,
    axis: DMat3,
    count: usize,
    attempt: usize,
}

blood_layout!(SpreadCloud: 168, 8, axis: 80, count: 152);

blood_api! {
    fn ad_spread_source(
        points: &[DVec3], sides: &[u8], left: u32, ids: &mut [u32], s: &mut SpreadCloud,
        joints: &[DVec3], body: &[DVec3], fit: &mut Fit, stop: &AtomicBool,
    ) -> u32 as SpreadSourceCall;
    fn ad_spread_grid(
        points: &[DVec3], ids: &[u32], source: &SpreadCloud, pose: &Fit, step: f64,
        sites: &mut [Site], buckets: &mut [u32], start: usize, field: &[DVec3],
        rigid: &mut [DVec3], placed: &mut [DVec3],
    ) -> usize as SpreadGridCall;
}

fn running(stop: &AtomicBool) -> Result<(), Failure> {
    crate::kernel::check_stop(stop, Failure::Cancelled)
}

fn buffer<T: Default + Clone>(n: usize) -> Result<Vec<T>, Failure> {
    crate::kernel::allocate(n).ok_or(Failure::Rejected)
}

pub struct Cloud<'a> {
    points: &'a [DVec3],
    ids: Vec<u32>,
    source: SpreadCloud,
    pose: Fit,
}

impl<'a> Cloud<'a> {
    /// Keep the side IDs, chosen orientation and matching pose together.
    /// No sampled cloud survives registration.
    pub fn register(
        points: &'a [DVec3],
        sides: &[bool],
        left: bool,
        hand: &super::HandFrame,
        body: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Option<Self>, Failure> {
        if points.len() != sides.len() || points.len() > u32::MAX as usize {
            return Err(Failure::Rejected);
        }
        if points.len() < 2500 {
            return Ok(None);
        }
        running(stop)?;
        let mut ids = buffer(points.len())?;
        let mut source = SpreadCloud::default();
        let mut pose = Fit::new(hand.root, hand.length, hand.proper);
        let status = SpreadSourceCall {
            points,
            sides: flag_bytes(sides),
            left: left.into(),
            ids: &mut ids,
            s: &mut source,
            joints: hand.spread().map_or(&[], |j| j),
            body,
            fit: &mut pose,
            stop,
        }
        .invoke();
        if !pose.matched(status)? {
            return Ok(None);
        }
        if !(2500..=ids.len()).contains(&source.count) || !(1..=4).contains(&source.attempt) {
            return Err(Failure::Rejected);
        }
        ids.truncate(source.count);
        Ok(Some(Self {
            points,
            ids,
            source,
            pose,
        }))
    }

    /// Build and sample in the exact same source order. The first pass
    /// grows only the sparse index. The second may not add any sites.
    pub fn place(
        &self,
        step: f64,
        out: (&mut [DVec3], &mut [DVec3]),
        stop: &AtomicBool,
    ) -> Result<(), Failure> {
        let pose = &self.pose;
        let ids = &self.ids;
        let mut nodes = Nodes::new(ids.len());
        let mut pass = |nodes: &mut Nodes, field: &[DVec3]| -> Result<(), Failure> {
            for batch in ids.chunks(1024) {
                running(stop)?;
                let grow = field.is_empty();
                let extra = if grow { 8 * batch.len() } else { 0 };
                nodes
                    .extend(extra, |sites, buckets, start| {
                        let (rigid, placed) = if grow {
                            (&mut [][..], &mut [][..])
                        } else {
                            (&mut *out.0, &mut *out.1)
                        };
                        // SAFETY: the two pending positions never alias the source
                        // or the sparse index. No references survive the batch.
                        SpreadGridCall {
                            points: self.points,
                            ids: batch,
                            source: &self.source,
                            pose,
                            step,
                            sites,
                            buckets,
                            start,
                            field,
                            rigid,
                            placed,
                        }
                        .invoke()?
                        .checked_sub(1)
                    })
                    .ok_or(Failure::Rejected)?;
            }
            running(stop)
        };
        pass(&mut nodes, &[])?;
        let links = nodes.links(stop).map_err(|error| match error {
            crate::kernel::GeometryError::Cancelled => Failure::Cancelled,
            crate::kernel::GeometryError::Invalid => Failure::Rejected,
        })?;
        let field = Grid::Nodes(&nodes).field(
            &pose.anchors[..pose.count as usize],
            pose.turn,
            step,
            &links,
            stop,
        )?;
        drop(links);
        if field.is_empty() || field.len() != nodes.len() {
            return Err(Failure::Rejected);
        }
        pass(&mut nodes, &field)
    }
}

/// Production reads the stored lattice keys. Explicit coordinates support
/// the same solver on user-supplied lattices in a fixed site order.
pub enum Grid<'a> {
    Nodes(&'a Nodes),
    Points(&'a [DVec3]),
}

impl Grid<'_> {
    pub fn field(
        self,
        anchors: &[[DVec3; 2]],
        turn: DMat3,
        step: f64,
        links: &[[usize; 2]],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>, Failure> {
        let (sites, points) = match self {
            Self::Nodes(nodes) => (nodes.sites(), &[][..]),
            Self::Points(points) => (&[][..], points),
        };
        running(stop)?;
        let mut field = buffer(sites.len() + points.len())?;
        match (super::FieldCall {
            points,
            anchors,
            spread: 1,
            sites,
            step,
            turn: &[turn],
            links,
            offsets: &mut field,
            stop,
        })
        .invoke()
        {
            Some(1) => Ok(field),
            Some(3) => Err(Failure::Cancelled),
            _ => Err(Failure::Rejected),
        }
    }
}

#[test]
fn rejected_or_cancelled_spread_never_becomes_a_missing_digit() {
    let mut fit = Fit::new(DVec3::ZERO, 1., DMat3::IDENTITY);
    let sites = [DVec3::ZERO; 5];
    let chain = [DVec3::ZERO; 15];
    let stop = AtomicBool::new(false);
    assert_eq!(fit.scan(&sites, &sites, &chain, &sites, &stop), Ok(false));
    assert_eq!(fit.register(&sites, None, &chain, &sites, &stop), Ok(false));
    for n in [0, 8191, 8192, 8193] {
        let body = vec![DVec3::ZERO; n];
        assert_eq!(
            fit.register(&[DVec3::NAN], None, &chain, &body, &stop),
            Err(Failure::Rejected)
        );
    }
    assert!(matches!(
        spread(&vec![DVec3::ZERO; 48_001]),
        Err(super::Rejected)
    ));
    fit.length = 0.;
    assert_eq!(
        fit.scan(&sites, &sites, &chain, &sites, &stop),
        Err(Failure::Rejected)
    );
    stop.store(true, Ordering::Relaxed);
    assert_eq!(
        fit.scan(&sites, &sites, &chain, &sites, &stop),
        Err(Failure::Cancelled)
    );
    assert_eq!(
        fit.register(&sites, None, &chain, &sites, &stop),
        Err(Failure::Cancelled)
    );
    assert_eq!(fit.support().count(), 0);
}

#[test]
fn cloud_respects_source_order_cancellation_and_partial_batches() {
    let n: usize = 96_002;
    let sides: Vec<_> = (0..n).map(|i| i.is_multiple_of(2)).collect();
    let mut points: Vec<_> = (0..n)
        .map(|i| DVec3::new(i as f64, (i % 19) as f64 * 2048., (i % 17) as f64 * 4096.))
        .collect();
    let hand = super::HandFrame::default();
    let stop = AtomicBool::new(false);
    let inspect = |points: &[DVec3], sides: &[bool], left: bool| {
        Cloud::register(points, sides, left, &hand, &[], &stop).map(|scan| scan.is_some())
    };
    assert_eq!(
        inspect(&points, &sides[..n - 1], true),
        Err(Failure::Rejected)
    );
    assert_eq!(inspect(&points[..4999], &sides[..4999], false), Ok(false));
    // The exact coordinates of all four rotations are checked in the
    // Blood source-order test. No partial rig may publish a placement.
    assert_eq!(inspect(&points, &sides, true), Ok(false));
    stop.store(true, Ordering::Relaxed);
    assert_eq!(inspect(&points, &sides, true), Err(Failure::Cancelled));
    assert_eq!(inspect(&points[..2499], &sides[..2499], true), Ok(false));
    stop.store(false, Ordering::Relaxed);
    points[n - 2] = DVec3::NAN;
    assert_eq!(inspect(&points, &sides, true), Err(Failure::Rejected));
    assert_eq!(inspect(&points, &sides, false), Ok(false));
}
