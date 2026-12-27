//! Ordered pressure batches over a welded glove. The host checks cancellation
//! between query chunks and after every 4096 material-graph queue visits.
use super::{exact::Site, invoke, nearest::Index};
mod detect;
pub mod digits;
pub mod field;
mod hand;
pub use hand::HandFrame;
pub mod insertion;
pub mod landmarks;
pub mod room;
pub mod seat;
mod shell;
pub mod spread;
pub mod surface;
use crate::Face;
use glam::{DMat3, DVec3};
pub use shell::{Gauntlet, GauntletError, Shell, limit};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Finger {
    pub base: DVec3,
    pub tip: DVec3,
    pub height: f64,
}

#[repr(C)]
#[derive(Default)]
pub struct Row {
    pub digits: [Finger; 4],
    pub across: DVec3,
    pub along: DVec3,
    pub score: f64,
}

#[repr(C)]
#[derive(Default)]
struct Scan {
    best: Row,
    principal: DVec3,
    lo: f64,
    span: f64,
    step: u64,
    total: u64,
    depth: f64,
}

#[repr(u32)]
enum Operation {
    Section,
    Search,
    Palm,
}

#[derive(Debug)]
pub enum LandmarkError {
    Direction,
    Section,
    Interpolation,
    Cancelled,
}

const _: () = {
    assert!(size_of::<Finger>() == 56 && std::mem::offset_of!(Finger, height) == 48);
    assert!(size_of::<Row>() == 280 && std::mem::offset_of!(Row, score) == 272);
    assert!(size_of::<Scan>() == 344 && std::mem::offset_of!(Scan, step) == 320);
    assert!(size_of::<[usize; 2]>() == 16 && size_of::<[DVec3; 2]>() == 48);
};

blood_api! {
    fn ad_glove_scan(
        points: &[DVec3], offsets: &[usize], links: &[usize], axis: &DVec3, operation: u32,
        s: &mut Scan,
    ) -> u32;
    fn ad_glove_field(
        points: &[DVec3], anchors: &[[DVec3; 2]], spread: u32, sites: &[Site], step: f64,
        turn: &[DMat3], links: &[[usize; 2]], offsets: &mut [DVec3], stop: &AtomicBool,
    ) -> u32 as FieldCall;
}

#[derive(Debug)]
pub struct Rejected;

/// One side of a glove has twelve fingertip anchors and at most
/// fifteen wrist and palm anchors. Only a complete fit can be applied.
#[derive(Default)]
#[repr(C)]
pub struct Registration {
    pub root: DVec3,
    pub length: f64,
    pub frame: glam::DMat3,
    pub middle: DVec3,
    pub span: f64,
    pub pivot: DVec3,
    pub rotation: glam::DMat3,
    pub anchors: [[DVec3; 2]; 27],
    pub count: u64,
}

blood_layout!(Registration: 1536, 8, pivot: 136, anchors: 232, count: 1528);

#[derive(Default)]
#[repr(C)]
struct GloveOutline {
    turn: glam::DMat3,
    shift: DVec3,
    axis: DVec3,
    across: DVec3,
    vertical: DVec3,
    old: f64,
    best: f64,
    step: u64,
}

blood_layout!(GloveOutline: 192, 8, step: 184, shift: 72);

blood_api! {
    fn ad_glove_outline(
        samples: &[DVec3], current: &[DVec3], skin: &[DVec3], sign: f64, detailed: u32,
        cancelled: u32, fit: &mut GloveOutline,
    ) -> u32;
}

pub use crate::kernel::GeometryError as OutlineError;

#[derive(Default)]
#[repr(C)]
struct GloveSampling {
    root: DVec3,
    frame: glam::DMat3,
    length: f64,
    middle: DVec3,
    scale: f64,
    lo: DVec3,
    hi: DVec3,
    turn: glam::DMat3,
    shift: DVec3,
    cursor: usize,
    count: usize,
    skin: usize,
    phase: usize,
}

blood_layout!(GloveSampling: 312, 8, middle: 104, turn: 184, cursor: 280);

blood_api! {
    fn ad_glove_clouds(
        points: &[DVec3], current: &[DVec3], body: &[DVec3], words: &mut [u32],
        out: &mut [DVec3], s: &mut GloveSampling,
    ) -> u32;
}

/// Keep the same samples and normalization for both outline searches.
/// The scratch grid and source indices expire before searching the palm.
pub struct GloveClouds<'a> {
    points: &'a [DVec3],
    state: GloveSampling,
    data: Vec<DVec3>,
}

impl<'a> GloveClouds<'a> {
    pub fn sample(
        points: &'a [DVec3],
        current: &[DVec3],
        body: &[DVec3],
        root: DVec3,
        frame: glam::DMat3,
        length: f64,
        stop: &AtomicBool,
    ) -> Result<Option<Self>, OutlineError> {
        // At most 19 cells per source axis and 12 x 15 x 12 at the wrist.
        const CELLS: usize = 19 * 19 * 19;
        const SKIN: usize = 12 * 15 * 12;
        let mut words = vec![0; CELLS.div_ceil(32) + points.len().min(CELLS)];
        let mut data = vec![DVec3::ZERO; 2 * points.len().min(480) + body.len().min(SKIN)];
        let mut state = GloveSampling {
            root,
            frame,
            length,
            ..Default::default()
        };
        loop {
            let at = (state.phase, state.cursor);
            match ad_glove_clouds(points, current, body, &mut words, &mut data, &mut state) {
                Some(1) => return Ok(None),
                Some(2)
                    if state.phase == 3
                        && (1..=480).contains(&state.count)
                        && (32..=SKIN).contains(&state.skin)
                        && 2 * state.count + state.skin <= data.len() =>
                {
                    data.truncate(2 * state.count + state.skin);
                    return Ok(Some(Self {
                        points,
                        state,
                        data,
                    }));
                }
                Some(4) if state.phase == 0 && state.cursor > at.1 => continue,
                Some(3) if (state.phase, state.cursor) > at => {
                    OutlineError::check(stop)?;
                }
                _ => return Err(OutlineError::Invalid),
            }
        }
    }

    pub fn views(&self) -> (&[DVec3], &[DVec3], &[DVec3]) {
        let (source, rest) = self.data.split_at(self.state.count);
        let (old, skin) = rest.split_at(self.state.count);
        (source, old, skin)
    }

    pub fn seat(
        &mut self,
        turn: glam::DMat3,
        shift: DVec3,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>, OutlineError> {
        self.state.turn = turn;
        self.state.shift = shift;
        let mut output = Vec::with_capacity(self.points.len());
        for batch in self.points.chunks(1024) {
            OutlineError::check(stop)?;
            let start = output.len();
            output.resize(start + batch.len(), DVec3::ZERO);
            if ad_glove_clouds(
                batch,
                &[],
                &[],
                &mut [],
                &mut output[start..],
                &mut self.state,
            ) != Some(2)
            {
                return Err(OutlineError::Invalid);
            }
        }
        Ok(output)
    }
}

pub fn outline(
    samples: &[DVec3],
    current: &[DVec3],
    skin: &[DVec3],
    sign: f64,
    detailed: bool,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Option<(glam::DMat3, DVec3)>, OutlineError> {
    let mut fit = GloveOutline::default();
    loop {
        // SAFETY: immutable borrowed clouds are independent of the
        // initialized search state, the only mutable native argument.
        let result = ad_glove_outline(
            samples,
            current,
            skin,
            sign,
            detailed.into(),
            stop.load(std::sync::atomic::Ordering::Relaxed).into(),
            &mut fit,
        );
        match result {
            Some(1) => return Ok(None),
            Some(2) if fit.turn.is_finite() && fit.shift.is_finite() => {
                return Ok(Some((fit.turn, fit.shift)));
            }
            Some(3) => continue,
            Some(4) => return Err(OutlineError::Cancelled),
            _ => return Err(OutlineError::Invalid),
        }
    }
}

#[repr(C)]
pub struct Palm {
    pub root: DVec3,
    pub y: DVec3,
    pub z: DVec3,
    pub length: f64,
}

blood_layout!(Palm: 80, 8, length: 72, y: 24, z: 48);

blood_api! {
    fn ad_glove_palms(
        skin: &Index,
        hands: &[Palm], points: &mut [DVec3],
    ) -> u32;
}

pub fn palms(s: &Index<'_>, palms: &[Palm; 2], points: &mut [DVec3]) -> bool {
    // SAFETY: the two frames and the borrowed BVH cannot alias the
    // exclusive candidate positions. All pointers expire on return.
    ad_glove_palms(s, palms, points) == Some(1)
}

// A scan may legitimately lack a row of four fingers. A rejected call,
// unknown status or runtime trap must never take that fallback path.
fn detection<T>(status: Option<u32>, value: T) -> Result<Option<T>, Rejected> {
    match status {
        Some(1) => Ok(None),
        Some(2) => Ok(Some(value)),
        _ => Err(Rejected),
    }
}

pub fn principal(points: &[DVec3]) -> Result<Option<DVec3>, Rejected> {
    // The automatic search computes its principal axis before the first
    // cut. Only subsequent calls require adjacency.
    let mut s = Scan::default();
    let mode = Operation::Search as u32;
    match ad_glove_scan(points, &[], &[], &DVec3::Y, mode, &mut s) {
        Some(1 | 4) if s.principal.is_finite() => {
            Ok((s.principal != DVec3::ZERO).then_some(s.principal))
        }
        _ => Err(Rejected),
    }
}

#[derive(Default)]
pub struct Sections {
    offsets: Vec<usize>,
    links: Vec<usize>,
}

impl Sections {
    fn scan(
        &self,
        points: &[DVec3],
        axis: DVec3,
        operation: Operation,
        mut state: Scan,
        stop: Option<&AtomicBool>,
    ) -> Result<Option<Scan>, LandmarkError> {
        let mode = operation as u32;
        loop {
            let previous = (state.total, state.step);
            // SAFETY: all x64 slices stay borrowed while Blood updates only
            // the private, initialized scan. The graph itself never changes.
            let status = ad_glove_scan(points, &self.offsets, &self.links, &axis, mode, &mut state);
            match status {
                Some(1) => return Ok(None),
                Some(2) => return Ok(Some(state)),
                Some(3) => return Err(LandmarkError::Direction),
                Some(4)
                    if mode == Operation::Search as u32
                        && state.step < state.total
                        && state.total <= 40
                        && (state.total, state.step) > previous =>
                {
                    if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                        return Err(LandmarkError::Cancelled);
                    }
                }
                _ => return Err(LandmarkError::Section),
            }
        }
    }

    pub fn rank(digits: [Finger; 4], along: DVec3) -> Result<Option<Row>, LandmarkError> {
        let state = Scan {
            best: Row {
                digits,
                ..Row::default()
            },
            ..Scan::default()
        };
        Ok(Self::default()
            .scan(&[], along, Operation::Section, state, None)?
            .map(|s| s.best))
    }

    pub fn best(
        &self,
        points: &[DVec3],
        axis: DVec3,
        stop: &AtomicBool,
    ) -> Result<Option<Row>, LandmarkError> {
        Ok(self
            .scan(points, axis, Operation::Search, Scan::default(), Some(stop))?
            .map(|s| s.best))
    }

    pub fn palm(&self, points: &[DVec3], axis: DVec3) -> Result<Option<f64>, LandmarkError> {
        Ok(self
            .scan(points, axis, Operation::Palm, Scan::default(), None)?
            .map(|s| s.depth))
    }

    pub fn new(rows: &[Vec<usize>]) -> Self {
        let mut offsets = Vec::with_capacity(rows.len() + 1);
        let mut links = Vec::with_capacity(rows.iter().map(Vec::len).sum());
        offsets.push(0);
        for row in rows {
            links.extend_from_slice(row);
            offsets.push(links.len());
        }
        Self { offsets, links }
    }

    pub fn section(
        &self,
        points: &[DVec3],
        along: DVec3,
        cut: f64,
        span: f64,
    ) -> Result<Option<Row>, LandmarkError> {
        if self.offsets.is_empty() {
            return Err(LandmarkError::Section);
        }
        let state = Scan {
            lo: cut,
            span,
            ..Scan::default()
        };
        Ok(self
            .scan(points, along, Operation::Section, state, None)?
            .map(|s| s.best))
    }
}

pub use spread::spread;

pub struct Anchors(Vec<[DVec3; 2]>);

impl Anchors {
    pub fn new(support: &[(DVec3, DVec3)]) -> Self {
        Self(support.iter().map(|&(p, d)| [p, d]).collect())
    }

    pub fn blend(&self, points: &[DVec3], spread: bool, output: &mut [DVec3]) -> bool {
        let result = FieldCall {
            points,
            anchors: &self.0,
            spread: spread.into(),
            sites: &[],
            step: 0.,
            turn: &[],
            links: &[],
            offsets: output,
            stop: &AtomicBool::new(false),
        }
        .invoke();
        result == Some(1)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Probe {
    pub centre: DVec3,
    pub radius: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Edge {
    pub a: usize,
    pub b: usize,
    pub rest: f64,
}

const _: () = {
    assert!(size_of::<usize>() == 8 && size_of::<[usize; 3]>() == 24);
    assert!(size_of::<DVec3>() == 24 && align_of::<DVec3>() == 8);
    assert!(size_of::<Probe>() == 32 && std::mem::offset_of!(Probe, radius) == 24);
    assert!(size_of::<Edge>() == 24 && std::mem::offset_of!(Edge, rest) == 16);
};

blood_api! {
    fn ad_glove_track(
        points: &Index,
        joints: &[DVec3], thumb: u32, probes: &mut [Probe],
    ) -> u32 as GloveTrackCall;
}

pub fn track(index: Index<'_>, joints: [DVec3; 3], thumb: bool) -> Option<Vec<Probe>> {
    let mut probes = [Probe::default(); 3 * 64];
    let n = GloveTrackCall {
        points: &index,
        joints: &joints,
        thumb: thumb.into(),
        probes: &mut probes,
    }
    .invoke()?
    .checked_sub(1)? as usize;
    Some(probes.get(..n)?.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_match_is_distinct_from_a_rejected_scan_or_runtime_trap() {
        assert!(detection(None, ()).is_err());
        assert!(detection(Some(0), ()).is_err());
        assert!(detection(Some(3), ()).is_err());
        assert!(detection(Some(1), ()).unwrap().is_none());
        assert_eq!(detection(Some(2), 7).unwrap(), Some(7));
        assert!(spread(&[DVec3::ZERO]).unwrap().is_none());
        assert!(spread(&[DVec3::NAN]).is_err());
        let rows = Sections::new(&[vec![]]);
        assert!(
            rows.section(&[DVec3::ZERO], DVec3::Y, 0., 1.)
                .unwrap()
                .is_none()
        );
        assert!(rows.section(&[DVec3::ZERO; 2], DVec3::Y, 0., 1.).is_err());
        assert!(principal(&[DVec3::ZERO]).unwrap().is_none());
        assert!(principal(&[DVec3::NAN]).is_err());
        assert!(Sections::default().section(&[], DVec3::Y, 0., 1.).is_err());
        assert!(
            Sections::new(&[])
                .section(&[], DVec3::Y, 0., 1.)
                .unwrap()
                .is_none()
        );
    }
}
