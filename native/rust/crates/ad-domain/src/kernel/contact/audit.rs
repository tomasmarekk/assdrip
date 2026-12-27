//! Freeze the clip's ranking, chart and IPC selection in one pass after sampling.
use super::{AuditSelection, invoke};
use crate::{Face, FaceId, VertexId};
use glam::DVec3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub depth: f64,
    pub minimum: f64,
    pub percent: f64,
    pub stretch: f64,
    pub crossings: usize,
    pub touches: usize,
    pub folds: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Bar {
    pub depth: f32,
    pub pairs: f32,
    pub marks: u16,
    pub partial: u8,
    pub focus: u8,
}

#[repr(C)]
#[derive(Default)]
pub struct AuditEntry {
    pub frame: Frame,
    pub end: u32,
    pub bar: Bar,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct AuditPeaks {
    pub worst: usize,
    pub stretch: usize,
    pub fold: usize,
    total: u64,
    depth: f64,
    revision: u64,
    previous: u64,
    depth_delta: f64,
    pair_delta: i64,
}

impl AuditPeaks {
    pub fn delta(&self) -> Option<(crate::Revision, f64, i64)> {
        (self.previous != self.revision).then_some((
            crate::Revision(self.previous),
            self.depth_delta,
            self.pair_delta,
        ))
    }
}

#[derive(Clone, Copy)]
pub enum Detail {
    Crossing(FaceId),
    Fold([FaceId; 2]),
    Stretch(FaceId, [VertexId; 2]),
}

pub enum Visit {
    Frame { reference: bool },
    Detail(Detail),
    Next,
}

#[repr(C)]
#[derive(Default)]
pub struct AuditFocus {
    pub center: DVec3,
    pub vertex: VertexId,
    face: FaceId,
    pub span: f32,
}

blood_layout!(AuditFocus: 40, 8, vertex: 24, face: 28, span: 32);
blood_layout!(AuditPeaks: 72, 8, total: 24, stretch: 8, fold: 16, depth: 32, revision: 40, previous: 48, depth_delta: 56, pair_delta: 64);
blood_layout!(Frame: 56, 8, minimum: 8, folds: 48);
blood_layout!(Bar: 12, 4, marks: 8, pairs: 4, partial: 10, focus: 11);
blood_layout!(AuditEntry: 72, 8, frame: 0, end: 56, bar: 60);

blood_api! {
    fn ad_audit_focus(
        points: &[DVec3], faces: &[Face], hits: &[FaceId], action: u32, kind: u32,
        first: u32, second: u32, primary: u32, out: &mut AuditFocus,
    ) -> u32 as FocusCall;
    fn ad_audit_clip(
        entries: &mut [AuditEntry], mode: usize, stored: usize, revision: u64, prior: &[AuditPeaks],
        peaks: &mut AuditPeaks,
    ) -> u32;
}

impl Visit {
    pub fn locate(
        self,
        points: &[DVec3],
        faces: &[Face],
        hits: &[FaceId],
        current: Option<Detail>,
        primary: Option<VertexId>,
    ) -> Option<(Option<AuditFocus>, Option<Detail>)> {
        let (action, pick) = match self {
            Self::Frame { reference } => (u32::from(reference), current),
            Self::Detail(d) => (2, Some(d)),
            Self::Next => (3, current),
        };
        let (kind, first, second) = match pick {
            None => (0, 0, 0),
            Some(Detail::Crossing(id)) => (1, id.0, 0),
            Some(Detail::Fold([id, _])) => (2, id.0, 0),
            Some(Detail::Stretch(_, [a, b])) => (3, a.0, b.0),
        };
        let mut out = AuditFocus::default();
        let status = FocusCall {
            points,
            faces,
            hits,
            action,
            kind,
            first,
            second,
            primary: primary.map_or(u32::MAX, |v| v.0),
            out: &mut out,
        }
        .invoke()?;
        let selected = match status {
            1 => None,
            2 => Some(pick?),
            3 if (out.face.0 as usize) < faces.len() => Some(Detail::Crossing(out.face)),
            4 => return Some((None, None)),
            _ => return None,
        };
        ((out.vertex.0 as usize) < points.len()
            && out.center.as_vec3().is_finite()
            && matches!(out.span, 0.18 | 0.28))
        .then_some((Some(out), selected))
    }
}

pub enum Adjustment<'a> {
    Placement(&'a [DVec3], &'a [DVec3]),
    Correction { unresolved: usize },
    Neckline(&'a [Face], &'a [FaceId], &'a [u8]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Reject,
    Accept,
    Unchanged,
    Partial,
}

pub use crate::kernel::studio::author::assess;

/// The caller owns a pending table and discards it on a rejected summary.
pub fn summarize(
    entries: &mut [AuditEntry],
    view: AuditSelection,
    stored: usize,
    revision: crate::Revision,
    prior: Option<AuditPeaks>,
) -> Option<AuditPeaks> {
    let mut peaks = AuditPeaks::default();
    let prior = prior.as_slice();
    if ad_audit_clip(entries, view.mode, stored, revision.0, prior, &mut peaks)? != 1
        || peaks.revision != revision.0
        || peaks.total > i64::MAX as u64
        || [peaks.worst, peaks.stretch, peaks.fold]
            .iter()
            .any(|&i| i >= entries.len())
    {
        return None;
    }
    Some(peaks)
}
