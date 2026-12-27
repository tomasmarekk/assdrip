//! Short-lived state of one ordered body-garment contact measurement.
pub mod audit;
use super::{
    intersections::SelfHit,
    invoke,
    nearest::Index,
    refit::{Box3, Node},
};
use crate::{Face, FaceId, VertexId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
#[repr(C)]
pub struct Scan {
    pub minimum_sq: f64,
    pub depth_mm: f64,
    pub unknown: usize,
    deepest: usize,
    deepest_body: usize,
    pub visited: usize,
    pub tested: usize,
    pending: usize,
    pub crossings: usize,
    pub touches: usize,
    pub nearby: usize,
    pub kind: usize,
    garment: usize,
    body: usize,
    vertex: usize,
    pub total_area: f64,
    pub affected_area: f64,
    pub faces: usize,
    pub stretch: f64,
    stretch_face: usize,
    stretch_a: usize,
    stretch_b: usize,
    pub minimum_mm: f64,
    pub percent: f64,
    pub cloth_pairs: usize,
    pub cloth_first: FaceId,
    pub cloth_second: FaceId,
    sampled: usize,
    distinct: usize,
    pub selection: AuditSelection,
    pub summarized: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FacePair {
    pub first: FaceId,
    pub second: FaceId,
}

/// A pending clip cursor. On cancellation the caller discards the copy
/// along with the unpublished face indices for that frame.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct AuditSelection {
    mode: usize,
    retained: usize,
    stored: usize,
    take: usize,
    written: usize,
}

impl AuditSelection {
    const MAX_INDICES: usize = 8 * 1024 * 1024;

    pub fn editor() -> Self {
        Self {
            mode: 1,
            ..Self::default()
        }
    }

    pub fn studio() -> Self {
        Self {
            mode: 2,
            ..Self::default()
        }
    }

    pub fn metrics() -> Self {
        Self {
            mode: 3,
            ..Self::default()
        }
    }

    pub fn retained(self) -> Option<usize> {
        (matches!(self.mode, 1 | 2) && self.retained <= Self::MAX_INDICES).then_some(self.retained)
    }

    pub fn stored(self) -> usize {
        self.stored
    }

    fn traversal(self) -> bool {
        self.mode == 0
    }

    // Bound a returned allocation without choosing the faces in the host.
    // The following frame cannot change modes or rewind the clip cursor.
    fn authorized(self, prior: Self, distinct: usize) -> bool {
        if self.mode != prior.mode
            || self.take > distinct
            || self.stored.checked_sub(prior.stored) != Some(self.take)
            || self.stored > self.retained
            || self.retained < prior.retained
            || self.retained > Self::MAX_INDICES + 1
        {
            return false;
        }
        match self.mode {
            0 | 3 => self.retained == 0,
            1 | 2 => {
                let full = self.retained > Self::MAX_INDICES;
                let logical = prior.retained.saturating_add(distinct);
                self.retained == logical.min(Self::MAX_INDICES + 1)
                    && (!full || self.take == 0)
                    && if self.mode == 1 {
                        full || self.take == distinct
                    } else {
                        self.take <= 256 && self.stored <= 65_536
                    }
            }
            _ => false,
        }
    }
}

pub(super) type NodePair = [usize; 2];

blood_layout!(AuditSelection: 40, 8, retained: 8, stored: 16, take: 24, written: 32);
blood_layout!(Scan: 272, 8, selection: 224, summarized: 264,
    distinct: 216, sampled: 208, total_area: 120, stretch_b: 168, cloth_second: 204
);
blood_layout!(FacePair: 8, 4, second: 4);
blood_layout!(NodePair: 16, 8);

blood_api! {
    fn ad_contact_index(
        pairs: &mut [FacePair],
    ) -> u32;
    fn ad_contact_folds(
        faces: &[Face], hits: &[SelfHit], marks: &mut [u8], scan: &mut Scan,
        ordered: &[FacePair], present: &mut [u8], added: &mut [u8],
    ) -> u32;
    fn ad_contact_scan(
        cloth: &[DVec3], cf: &[Face], co: &[usize], cn: &[Node], cb: &[Box3],
        wearer: &Index, bb: &[Box3], rest: &[DVec3], gap: f64, alert: f64,
        limit: usize, stack: &mut [NodePair], flags: &mut [u8], crossed: &mut [FaceId],
        under: &mut [u8], offsets: &mut [DVec3], scan: &mut Scan, stop: &AtomicBool,
    ) -> u32 as ContactScanCall;
}

pub fn index(pairs: &mut [FacePair]) -> bool {
    // SAFETY: the sorted slice is exclusively borrowed, with no escaping references.
    ad_contact_index(pairs) == Some(1)
}

pub struct SurfacePair<'a> {
    pub cloth: Index<'a>,
    pub cloth_boxes: &'a [Box3],
    pub body: Index<'a>,
    pub body_boxes: &'a [Box3],
    pub rest: &'a [DVec3],
    pub gap: f64,
    pub alert: f64,
    pub limit: usize,
    pub stop: &'a AtomicBool,
}

#[derive(Debug)]
pub enum ScanError {
    Invalid,
    Cancelled,
    PairLimit,
    Allocation,
}

impl ScanError {
    pub(super) fn page(code: Option<usize>) -> Result<usize, Self> {
        match code {
            Some(1) => Err(Self::Cancelled),
            Some(n) if n >= 2 => Ok(n - 2),
            _ => Err(Self::Invalid),
        }
    }
}

impl Scan {
    /// A complete traversal before fold collection, then a summary using
    /// the same accepted counters. Only expose the validated ID prefix.
    pub fn measure(
        &mut self,
        surfaces: &SurfacePair<'_>,
        flags: &mut [u8],
        under: &mut [u8],
        offsets: &mut [DVec3],
        ids: &mut Vec<FaceId>,
    ) -> Result<(), ScanError> {
        use ScanError::{Cancelled, Invalid, PairLimit};
        let finishing = self.visited != 0;
        let a = &surfaces.cloth;
        let b = &surfaces.body;
        // SAFETY: immutable borrowed indices and face boxes remain stable.
        // Each writable slice belongs to a distinct allocation or field.
        let traversal = self.selection.traversal();
        let mut stack = [NodePair::default(); 128];
        let mut page = [FaceId(0); 4096];
        loop {
            let distinct = self.distinct;
            let crossed = if finishing {
                ids.get_mut(..self.selection.take).ok_or(Invalid)?
            } else {
                &mut page[..]
            };
            let status = (ContactScanCall {
                cloth: a.points,
                cf: a.faces,
                co: a.order,
                cn: a.nodes,
                cb: surfaces.cloth_boxes,
                wearer: b,
                bb: surfaces.body_boxes,
                rest: surfaces.rest,
                gap: surfaces.gap,
                alert: surfaces.alert,
                limit: surfaces.limit,
                stack: &mut stack,
                flags,
                crossed,
                under,
                offsets,
                scan: self,
                stop: surfaces.stop,
            })
            .invoke();
            match status {
                Some(2) => return Err(Cancelled),
                Some(3) => return Err(PairLimit),
                Some(1) if self.pending == 0 => {}
                Some(4)
                    if !finishing
                        && traversal
                        && (1..=stack.len()).contains(&self.pending)
                        && self.distinct > distinct => {}
                _ => return Err(Invalid),
            }
            if self.sampled != a.points.len()
                || self.visited == 0
                || self.visited > surfaces.limit.saturating_mul(4)
                || self.tested > surfaces.limit
                || self.distinct > a.faces.len()
            {
                return Err(Invalid);
            }
            if finishing {
                return (self.distinct == distinct && self.summarized == a.faces.len())
                    .then_some(())
                    .ok_or(Invalid);
            }
            if self.summarized != 0 {
                return Err(Invalid);
            }
            if traversal {
                let count = self.distinct.checked_sub(distinct).ok_or(Invalid)?;
                let found = page.get(..count).ok_or(Invalid)?;
                if found.iter().any(|i| (i.0 as usize) >= a.faces.len()) {
                    return Err(Invalid);
                }
                ids.try_reserve(count).map_err(|_| ScanError::Allocation)?;
                ids.extend_from_slice(found);
            }
            if self.pending == 0 {
                return Ok(());
            }
        }
    }

    pub fn new(selection: AuditSelection) -> Self {
        Self {
            selection,
            minimum_sq: f64::INFINITY,
            ..Self::default()
        }
    }

    pub fn allocation(&self, prior: AuditSelection, bound: usize) -> Option<usize> {
        let s = self.selection;
        (s.written == 0 && self.distinct <= bound && s.authorized(prior, self.distinct))
            .then_some(s.take)
    }

    pub fn complete(&self, prior: AuditSelection, bound: usize, faces: &[FaceId]) -> bool {
        let s = self.selection;
        if s.written != s.take || self.distinct > bound || !s.authorized(prior, self.distinct) {
            return false;
        }
        if s.traversal() {
            return faces.len() == self.distinct;
        }
        s.take == faces.len()
            && faces.last().is_none_or(|f| (f.0 as usize) < bound)
            && faces.windows(2).all(|p| p[0].0 < p[1].0)
    }

    pub fn folds(
        &mut self,
        faces: &[Face],
        hits: &[SelfHit],
        marks: &mut [u8],
        changes: Option<(&[FacePair], &mut [u8], &mut [u8])>,
    ) -> bool {
        let (ordered, present, added) = changes.unwrap_or((&[], &mut [], &mut []));
        ad_contact_folds(faces, hits, marks, self, ordered, present, added) == Some(1)
            && (self.cloth_pairs == 0
                || (self.cloth_first < self.cloth_second
                    && (self.cloth_second.0 as usize) < faces.len()))
    }

    pub fn focus(&self, pair: &SurfacePair<'_>) -> Option<(FaceId, FaceId, VertexId)> {
        (self.garment < pair.cloth.faces.len()
            && self.body < pair.body.faces.len()
            && self.vertex < pair.cloth.points.len())
        .then_some((
            FaceId(self.garment as u32),
            FaceId(self.body as u32),
            VertexId(self.vertex as u32),
        ))
    }

    pub fn stretch_edge(&self, cloth: &Index<'_>) -> Option<(FaceId, [VertexId; 2])> {
        (self.stretch_face < cloth.faces.len()
            && self.stretch_a < cloth.points.len()
            && self.stretch_b < cloth.points.len())
        .then_some((
            FaceId(self.stretch_face as u32),
            [
                VertexId(self.stretch_a as u32),
                VertexId(self.stretch_b as u32),
            ],
        ))
    }
}

#[test]
fn traversal_requires_every_distinct_crossing_while_a_clip_may_keep_a_prefix() {
    let ids = [FaceId(3), FaceId(9)];
    let mut scan = Scan {
        distinct: 2,
        ..Scan::default()
    };
    let traversal = AuditSelection::default();
    assert!(scan.complete(traversal, 10, &ids));
    assert!(!scan.complete(traversal, 10, &ids[..1]));
    scan.selection.take = 1;
    scan.selection.written = 1;
    assert!(!scan.complete(traversal, 10, &ids));
    let studio = AuditSelection::studio();
    scan.selection.mode = 2;
    scan.selection.retained = 2;
    scan.selection.stored = 1;
    assert!(scan.complete(studio, 10, &ids[..1]));
    assert!(!scan.complete(studio, 10, &ids));
    scan.selection.written = 0;
    assert!(!scan.complete(studio, 10, &ids[..1]));
}

#[test]
fn damaged_clip_cursor_cannot_allocate_or_publish_invalid_face_ids() {
    let start = AuditSelection::studio();
    let mut scan = Scan::new(start);
    scan.distinct = 300;
    scan.selection.retained = 300;
    scan.selection.take = 257;
    scan.selection.stored = 257;
    assert_eq!(scan.allocation(start, 300), None);
    scan.selection.take = 256;
    scan.selection.stored = 256;
    assert_eq!(scan.allocation(start, 300), Some(256));
    assert_eq!(scan.allocation(AuditSelection::metrics(), 300), None);
    assert_eq!(scan.allocation(start, 299), None);
    let mut past = start;
    past.retained = 65_535;
    past.stored = 65_535;
    scan.selection.retained = 65_835;
    scan.selection.take = 2;
    scan.selection.stored = 65_537;
    assert_eq!(scan.allocation(past, 300), None);
    scan.selection.retained = 300;
    scan.selection.stored = 2;
    scan.selection.written = 2;
    for ids in [[3, 300], [3, 3], [9, 3], [u32::MAX, 9]] {
        assert!(!scan.complete(start, 300, &ids.map(FaceId)));
    }
    assert!(scan.complete(start, 300, &[3, 299].map(FaceId)));
    scan.selection.mode = 1;
    assert!(!scan.complete(start, 300, &[3, 299].map(FaceId)));
    let mut editor = AuditSelection::editor();
    editor.retained = AuditSelection::MAX_INDICES;
    editor.stored = editor.retained;
    scan.selection = editor;
    scan.selection.retained += 1;
    assert_eq!(scan.allocation(editor, 300), Some(0));
    scan.selection.stored += 1;
    scan.selection.take = 1;
    assert_eq!(scan.allocation(editor, 300), None);
}
