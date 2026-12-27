//! Resolve stencil indices once, then separate parallel, immutable surface
//! queries from the ordered reduction into a single displacement field.
use super::{contour::Sample, invoke, nearest::Index, seams::Error};
use crate::{Face, FaceId};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Probe {
    offset: DVec3,
    normal: DVec3,
}
blood_layout!(Probe: 48, 8, normal: 24);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SpanRounds {
    cursor: usize,
    best: usize,
    round: usize,
    initial: usize,
    phase: usize,
}
blood_layout!(SpanRounds: 40, 8, best: 8, round: 16, initial: 24, phase: 32);

blood_api! {
    fn ad_span_project(
        samples: &[Sample], faces: &[Face], lookup: &[usize], probes: &[Probe], running: u32,
        spans: &mut [usize], field: &mut [DVec3], points: &mut [DVec3],
    ) -> usize as SpanProjectCall;
    fn ad_span_probe(
        skin: &Index, points: &[DVec3], samples: &[Sample], spans: &[usize], width: usize, out: &mut [Probe],
    ) -> u32;
    fn ad_span_clear(
        skin: &Index, garment: &[Face], crossed: &[FaceId],
        samples: &[Sample], lookup: &[usize], running: u32,
        start: &[DVec3], pitch: f64, anchor: &mut [DVec3],
        field: &mut [DVec3], points: &mut [DVec3], saved: &mut [DVec3], state: &mut SpanRounds,
    ) -> u32 as SpanClearCall;
}

pub struct Spans<'a> {
    samples: &'a [Sample],
    skin: Index<'a>,
    field: &'a mut [DVec3],
    lookup: Vec<usize>,
    spans: Vec<[usize; 3]>,
    saved: Vec<DVec3>,
    state: SpanRounds,
}

impl<'a> Spans<'a> {
    pub fn new(
        samples: &'a [Sample],
        size: usize,
        skin: Index<'a>,
        field: &'a mut [DVec3],
    ) -> Option<Self> {
        // Dense slides already store one sample per vertex in source order.
        // Keep the explicit one-based map for masked and reordered samples.
        let mut lookup = Vec::new();
        if samples.len() != size || samples.iter().enumerate().any(|(i, s)| s.index != i) {
            lookup = super::seams::buffer(size).ok()?;
            for (i, s) in samples.iter().enumerate() {
                *lookup.get_mut(s.index)? = i + 1;
            }
        }
        Some(Self {
            samples,
            skin,
            field,
            lookup,
            spans: Vec::new(),
            saved: Vec::new(),
            state: SpanRounds::default(),
        })
    }

    /// Consume the previous page, then prepare this batch for parallel reads.
    /// The empty batch applies the accumulated field after the last reduction.
    pub fn project(
        &mut self,
        faces: &[Face],
        hits: &mut Vec<[Probe; 4]>,
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<(), Error> {
        if hits.len() != self.spans.len() {
            return Err(Error::Invalid);
        }
        if hits.is_empty() && !faces.is_empty() {
            Error::check(stop)?;
        }
        let size = hits.len().max(faces.len());
        super::resize_buffer(&mut self.spans, size).map_err(|_| Error::Invalid)?;
        let count = SpanProjectCall {
            samples: self.samples,
            faces,
            lookup: &self.lookup,
            probes: hits.as_flattened(),
            running: (!stop.load(Ordering::Relaxed)).into(),
            spans: self.spans.as_flattened_mut(),
            field: self.field,
            points,
        }
        .invoke();
        let count = match count {
            Some(usize::MAX) => return Err(Error::Cancelled),
            Some(n) if n > 0 && n - 1 <= faces.len() => n - 1,
            _ => return Err(Error::Invalid),
        };
        if faces.is_empty() {
            self.spans = Vec::new();
        } else {
            // An empty selection never visits a worker's stop check.
            if count == 0 {
                Error::check(stop)?;
            }
            self.spans.truncate(count);
        }
        super::resize_buffer(hits, count).map_err(|_| Error::Invalid)
    }

    pub fn probe(&self, points: &[DVec3], offset: usize, out: &mut [[Probe; 4]]) -> Option<()> {
        let spans = self
            .spans
            .get(offset..offset.checked_add(out.len())?)?
            .as_flattened();
        let dst = out.as_flattened_mut();
        (ad_span_probe(&self.skin, points, self.samples, spans, 4, dst)? == 1).then_some(())
    }

    /// Process one contact list. A false result requests a fresh scan of
    /// the current points, including after rebasing a limited trial.
    pub fn clear(
        &mut self,
        points: &mut [DVec3],
        (garment, crossed): (&[Face], &[FaceId]),
        (start, anchor, pitch): (&[DVec3], &mut [DVec3], f64),
        mut running: impl FnMut() -> bool,
    ) -> Result<bool, Error> {
        if self.saved.is_empty() && !crossed.is_empty() {
            self.saved
                .try_reserve_exact(points.len())
                .map_err(|_| Error::Invalid)?;
            self.saved.extend_from_slice(points);
        }
        let mut clipping = false;
        loop {
            let prev = self.state;
            let status = SpanClearCall {
                skin: &self.skin,
                garment,
                crossed,
                samples: self.samples,
                lookup: &self.lookup,
                running: running().into(),
                start,
                pitch,
                anchor,
                field: self.field,
                points,
                saved: &mut self.saved,
                state: &mut self.state,
            }
            .invoke();
            // Cancellation after a limiter also takes precedence over its error.
            if clipping && status != Some(5) && !running() {
                return Err(Error::Cancelled);
            }
            let next = &self.state;
            let advanced = (next.phase, next.round) > (prev.phase, prev.round);
            match status {
                Some(1) => return Ok(true),
                Some(2) if next.cursor > prev.cursor && next.cursor < crossed.len() => {}
                Some(3) if next.cursor == 0 && advanced => return Ok(false),
                Some(5) if (next.phase, next.cursor) > (prev.phase, prev.cursor) => clipping = true,
                Some(4) => return Err(Error::Cancelled),
                _ => return Err(Error::Invalid),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_dense_identity_registration_omits_the_lookup() {
        let samples = [0usize, 1, 2].map(|index| Sample {
            index,
            ..Default::default()
        });
        assert!(
            Spans::new(&samples, 3, Index::default(), &mut [])
                .unwrap()
                .lookup
                .is_empty()
        );
        assert_eq!(
            Spans::new(&samples[..2], 3, Index::default(), &mut [])
                .unwrap()
                .lookup,
            [1, 2, 0]
        );
        assert_eq!(
            Spans::new(
                &[samples[2], samples[0], samples[1]],
                3,
                Index::default(),
                &mut []
            )
            .unwrap()
            .lookup,
            [2, 3, 1]
        );
        assert!(Spans::new(&samples, 2, Index::default(), &mut []).is_none());
        assert!(
            Spans::new(&samples, 3, Index::default(), &mut [])
                .unwrap()
                .project(
                    &[],
                    &mut vec![],
                    &mut [DVec3::ZERO; 2],
                    &AtomicBool::new(false)
                )
                .is_err()
        );
    }

    #[test]
    fn cancelled_placement_does_not_apply_the_next_batch() {
        let start = vec![DVec3::ZERO; 4097];
        let mut anchor = start.clone();
        let mut pending = vec![DVec3::Z; 4097];
        let mut checks = 0;
        let mut spans = Spans::new(&[], start.len(), Index::default(), &mut []).unwrap();
        let result = spans.clear(&mut pending, (&[], &[]), (&start, &mut anchor, 0.), || {
            checks += 1;
            checks < 3
        });
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(checks, 4); // scan, two limiter pages and trailing check
        assert!(pending[..4096].iter().all(|p| p.z == 0.008));
        assert_eq!(pending[4096], DVec3::Z);
        assert_eq!(
            spans.clear(
                &mut pending,
                (&[], &[]),
                (&start, &mut anchor[..1], 0.),
                || true
            ),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn cancelled_limiter_error_preserves_cancellation_priority() {
        let start = [DVec3::ZERO; 2];
        let mut anchor = start;
        let mut points = [DVec3::NAN; 2];
        for cancel in [false, true] {
            let mut spans = Spans::new(&[], 2, Index::default(), &mut []).unwrap();
            let mut polls = 0;
            let result = spans.clear(&mut points, (&[], &[]), (&start, &mut anchor, 0.), || {
                polls += 1;
                !cancel || polls < 3
            });
            assert_eq!(polls, 3);
            assert_eq!(
                result,
                Err(if cancel {
                    Error::Cancelled
                } else {
                    Error::Invalid
                })
            );
            assert_eq!(anchor, start);
        }
    }

    #[test]
    fn cancelled_page_skips_the_next_triangle_and_does_not_flush_the_field() {
        let samples = [0usize, 1, 2].map(|index| Sample {
            index,
            ..Default::default()
        });
        let mut points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let mut field = [DVec3::ZERO];
        let mut spans = Spans::new(&samples, 3, Index::default(), &mut field).unwrap();
        let mut hits = vec![];
        let mut face = Face {
            vertices: [0, 1, 2].map(crate::VertexId),
            slot: 0,
        };
        let next = std::slice::from_ref(&face);
        let stop = AtomicBool::new(true);
        assert_eq!(
            spans.project(next, &mut hits, &mut points, &stop),
            Err(Error::Cancelled)
        );
        assert!(hits.is_empty() && spans.spans.is_empty());
        stop.store(false, Ordering::Relaxed);
        spans.project(next, &mut hits, &mut points, &stop).unwrap();
        assert_eq!(hits.len(), 1);
        stop.store(true, Ordering::Relaxed);
        // An invalid previous reduction wins over cancellation of the
        // next page. The default zero weights cannot distribute a lift.
        assert_eq!(
            spans.project(next, &mut hits, &mut points, &stop),
            Err(Error::Invalid)
        );
        hits[0].fill(Probe {
            normal: DVec3::Z,
            offset: DVec3::Z,
        });
        face.vertices[0].0 = 99;
        assert_eq!(
            spans.project(&[face], &mut hits, &mut points, &stop),
            Err(Error::Cancelled)
        );
        assert_eq!(points, [DVec3::ZERO, DVec3::X, DVec3::Y]);
    }
}
