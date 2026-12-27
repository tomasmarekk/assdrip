//! Weight tools borrow all buffers for one call. A prepared panel stores the
//! locks and compact adjacency once, for use across cancellable passes.
use super::{EMPTY, EditRow, Face, Influence, PreparedLocks, Skin, Stroke, Weight, buffer, invoke};
use crate::kernel::{GeometryError, brush::Graph};
use std::{borrow::Cow, collections::BTreeSet, ops::Range, sync::atomic::AtomicBool};

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Audit {
    pub folds: usize,
    pub crossings: usize,
    pub unknown: usize,
    pub depth: f64,
    pub stretch: f64,
}

#[derive(Default)]
#[repr(C)]
pub struct Delta {
    pub changed: usize,
    worst: usize,
    pub peak: f32,
    remaining: u32,
}

impl Delta {
    pub fn worst(&self) -> Option<usize> {
        (self.worst != usize::MAX).then_some(self.worst)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Paint {
    Target = 0,
    Add = 1,
    Subtract = 2,
    Smooth = 3,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Brush {
    pub mode: Paint,
    pub bone: u32,
    pub amount: f64,
}

pub enum BrushResult {
    Unchanged,
    Edited(Skin, usize),
}

blood_layout!(Audit: 40, 8, depth: 24, crossings: 8, unknown: 16, stretch: 32);
blood_layout!(Delta: 24, 8, peak: 16, remaining: 20, worst: 8);
blood_layout!(Brush: 16, 8, amount: 8, bone: 4);

blood_api! {
    fn ad_smooth_select(
        faces: &[Face], first: usize, end: usize, frozen: &[usize], seeds: &[u8], strength: f64,
        strokes: &mut [Stroke], links: &mut [usize],
    ) -> usize as SmoothSelectCall;
    fn ad_weight_edit(
        brush: &[Brush], bones: u32, limit: usize, skin: &Skin,
        locks: &[EditRow], pins: &[Weight], strokes: &[Stroke], links: &[usize], graph: &[usize],
        changes: &[EditRow], edits: &[Weight], stop: &AtomicBool,
        spare: &mut [u32], work: &mut [Influence], result: &mut [u32], output: &mut [Influence],
        report: &mut Delta,
    ) -> u32 as WeightEditCall;
    fn ad_smooth_audit(
        total: &mut Audit, frame: &Audit, alert: f64, seeds: &mut [u8], folded: &[u8],
        stretched: &[u8], before: &[Audit],
    ) -> u32;
}

impl Audit {
    /// Source scans supply vertex flags. A proposal needs only aggregate
    /// measurements and the original totals at the end of the clip.
    pub fn observe(
        &mut self,
        frame: Audit,
        alert: f64,
        marks: Option<(&mut [u8], &[bool], &[bool])>,
        before: Option<&Audit>,
    ) -> Option<bool> {
        let (seeds, folded, stretched) = marks.unwrap_or_default();
        let base = before.map_or(&[][..], std::slice::from_ref);
        let code = ad_smooth_audit(
            self,
            &frame,
            alert,
            seeds,
            crate::kernel::flag_bytes(folded),
            crate::kernel::flag_bytes(stretched),
            base,
        )?;
        match (before, code) {
            (None, 1) | (Some(_), 2) => Some(true),
            (Some(_), 3) => Some(false),
            _ => None,
        }
    }
}

enum Method {
    Brush(Brush),
    Correction(PreparedLocks),
}

pub fn correct(
    skin: &Skin,
    locks: impl TryInto<PreparedLocks>,
    changes: &super::Locks,
    limit: usize,
) -> Option<Skin> {
    let patch = Selection {
        locks: locks.try_into().ok()?,
        method: Method::Correction(changes.try_into().ok()?),
        strokes: Vec::new(),
        graph: &[],
        links: Cow::Borrowed(&[]),
        active: 0,
    };
    patch.once(skin, limit).map(|(skin, _)| skin)
}

pub struct Selection<'a> {
    method: Method,
    strokes: Vec<Stroke>,
    graph: &'a [usize],
    links: Cow<'a, [usize]>,
    active: usize,
    locks: PreparedLocks,
}

impl Selection<'_> {
    pub fn new(
        vertices: usize,
        faces: &[Face],
        range: Range<usize>,
        frozen: &BTreeSet<usize>,
        locked: impl TryInto<PreparedLocks>,
        seeds: &[u8],
        strength: f64,
    ) -> Option<Self> {
        let selected = faces.get(range.clone())?;
        if vertices > 5_000_000 || faces.len() > 5_000_000 || frozen.len() > vertices {
            return None;
        }
        let locks = locked.try_into().ok()?;
        let mut blocked = crate::kernel::reserved(frozen.len()).ok()?;
        blocked.extend(frozen.iter().copied());
        let mut strokes = buffer(vertices, Stroke::default())?;
        let mut links = buffer(selected.len().checked_mul(6)?, 0)?;
        // SAFETY: distinct initialized buffers hold one stroke per vertex
        // and six directed incidences per face. All inputs are read-only.
        let count = (SmoothSelectCall {
            faces,
            first: range.start,
            end: range.end,
            frozen: &blocked,
            seeds,
            strength,
            strokes: &mut strokes,
            links: &mut links,
        })
        .invoke()?
        .checked_sub(1)?;
        if count > strokes.len() {
            return None;
        }
        strokes.truncate(count);
        let used = strokes.last().map_or(0, |row| row.end as usize);
        if used > links.len() {
            return None;
        }
        links.truncate(used);
        Some(Self {
            method: Method::Brush(Brush::SMOOTH),
            strokes,
            graph: &[],
            links: Cow::Owned(links),
            active: count,
            locks,
        })
    }

    pub fn factors(&self) -> impl ExactSizeIterator<Item = (usize, f64)> + '_ {
        self.strokes.iter().map(|r| (r.vertex, r.alpha))
    }

    /// One source and at most two alternating output skins. Every edited
    /// row either keeps its source length or fits the influence budget.
    pub fn run(
        &self,
        source: &Skin,
        limit: usize,
        passes: u8,
        stop: &AtomicBool,
    ) -> Result<(Skin, Delta), GeometryError> {
        use GeometryError::{Cancelled, Invalid};
        GeometryError::check(stop)?;
        if !(1..=16).contains(&passes) || source.offsets.is_empty() {
            return Err(Invalid);
        }
        let (brush, changes, edits, extra) = match &self.method {
            Method::Correction(rows) => (
                &[][..],
                rows.0.as_slice(),
                rows.1.as_slice(),
                self.locks.1.len().checked_add(rows.1.len()),
            ),
            Method::Brush(b) => {
                if !(1..=64).contains(&limit) {
                    return Err(Invalid);
                }
                let extra = if b.mode == Paint::Smooth {
                    self.active.checked_mul(limit)
                } else {
                    self.active.checked_add(self.locks.1.len())
                };
                (std::slice::from_ref(b), &[][..], &[][..], extra)
            }
        };
        let extra = extra.ok_or(Invalid)?;
        let capacity = source.influences.len().checked_add(extra).ok_or(Invalid)?;
        let allocate = || -> Result<Skin, GeometryError> {
            GeometryError::check(stop)?;
            Ok(Skin {
                bones: source.bones,
                offsets: buffer(source.offsets.len(), 0).ok_or(Invalid)?,
                influences: buffer(capacity, EMPTY).ok_or(Invalid)?,
            })
        };
        let mut report = Delta {
            remaining: passes.into(),
            worst: usize::MAX,
            ..Delta::default()
        };
        let mut out = allocate()?;
        let mut scratch = (passes > 1).then(allocate).transpose()?;
        let (spare, work) = match &mut scratch {
            Some(skin) => (skin.offsets.as_mut_slice(), skin.influences.as_mut_slice()),
            None => (&mut [][..], &mut [][..]),
        };
        // Blood owns the pass sequence. Only its final destination can be
        // returned. Any failure discards both initialized, disjoint buffers.
        let status = WeightEditCall {
            brush,
            changes,
            edits,
            bones: source.bones,
            limit,
            skin: source,
            locks: &self.locks.0,
            pins: &self.locks.1,
            strokes: &self.strokes,
            links: &self.links,
            graph: self.graph,
            stop,
            spare,
            work,
            result: &mut out.offsets,
            output: &mut out.influences,
            report: &mut report,
        }
        .invoke();
        let written = *out.offsets.last().ok_or(Invalid)? as usize;
        if status == Some(2) {
            return Err(Cancelled);
        }
        if status != Some(1)
            || written > capacity
            || report.remaining != 0
            || report.changed > self.active
            || report
                .worst()
                .is_some_and(|i| i >= source.offsets.len() - 1)
            || !report.peak.is_finite()
            || report.peak < 0.
        {
            return Err(Invalid);
        }
        GeometryError::check(stop)?;
        out.influences.truncate(written);
        Ok((out, report))
    }

    fn once(&self, skin: &Skin, limit: usize) -> Option<(Skin, Delta)> {
        self.run(skin, limit, 1, &AtomicBool::new(false)).ok()
    }
}

impl Brush {
    const SMOOTH: Self = Self {
        mode: Paint::Smooth,
        bone: 0,
        amount: 1.,
    };

    fn marks<'a>(
        &self,
        locked: impl TryInto<PreparedLocks>,
        samples: impl Iterator<Item = (usize, f64)>,
        frozen: &BTreeSet<usize>,
        (graph, links): (&'a [usize], &'a [usize]),
    ) -> Option<Selection<'a>> {
        let locks = locked.try_into().ok()?;
        let mut strokes = crate::kernel::reserved(samples.size_hint().0).ok()?;
        let mut active = 0;
        for (vertex, alpha) in samples {
            let blocked = frozen.contains(&vertex);
            active += usize::from(!blocked);
            strokes.try_reserve(1).ok()?;
            strokes.push(Stroke {
                vertex,
                end: 0,
                frozen: blocked.into(),
                alpha,
            });
        }
        Some(Selection {
            method: Method::Brush(*self),
            strokes,
            graph,
            links: Cow::Borrowed(links),
            active,
            locks,
        })
    }

    /// Studio already has an ordered falloff field. Preserve empty vertices
    /// as gaps in the index sequence, without building an intermediate map.
    pub fn apply_sorted(
        &self,
        skin: &Skin,
        locked: impl TryInto<PreparedLocks>,
        samples: impl Iterator<Item = (usize, f64)>,
        frozen: &BTreeSet<usize>,
        graph: Option<&Graph>,
        limit: usize,
    ) -> Option<BrushResult> {
        if !(1..=64).contains(&limit) {
            return None;
        }
        let links = graph
            .filter(|_| self.mode == Paint::Smooth)
            .map(Graph::adjacency)
            .unwrap_or_default();
        let selection = self.marks(locked, samples, frozen, links)?;
        if selection.active == 0 {
            return selection
                .strokes
                .windows(2)
                .all(|s| s[0].vertex < s[1].vertex)
                .then_some(BrushResult::Unchanged);
        }
        if self.mode == Paint::Smooth && graph.is_none() {
            return None;
        }
        let (updated, report) = selection.once(skin, limit)?;
        Some(if report.changed == 0 {
            BrushResult::Unchanged
        } else {
            BrushResult::Edited(updated, report.changed)
        })
    }
}

/// Public motion smoothing also checks pins on unselected vertices. Unlike
/// a direct brush it returns a complete skin even for an empty selection.
pub fn smooth(
    skin: &Skin,
    adjacency: (&[usize], &[usize]),
    locked: impl TryInto<PreparedLocks>,
    factors: &std::collections::BTreeMap<usize, f64>,
    limit: usize,
) -> Option<Skin> {
    let n = skin.offsets.len().checked_sub(1)?;
    if factors.len() > n || !(1..=64).contains(&limit) || adjacency.0.len() <= n {
        return None;
    }
    let samples = factors.iter().map(|(&vertex, &alpha)| (vertex, alpha));
    Brush::SMOOTH
        .marks(locked, samples, &BTreeSet::new(), adjacency)?
        .once(skin, limit)
        .map(|(out, _)| out)
}

#[test]
fn cancelled_smoothing_preserves_the_source_for_every_pass_count() {
    use crate::{BoneId, VertexId};
    let faces = [Face {
        vertices: [0, 1, 2].map(VertexId),
        slot: 0,
    }];
    let selection = Selection::new(
        3,
        &faces,
        0..1,
        &BTreeSet::new(),
        &super::Locks::new(),
        &[],
        0.65,
    )
    .unwrap();
    let source = Skin {
        bones: 3,
        offsets: vec![0, 1, 2, 3],
        influences: (0..3)
            .map(|i| Influence {
                bone: BoneId(i),
                weight: 1.0,
            })
            .collect(),
    };
    let original = source.clone();
    // The deterministic boundary-by-boundary checks run in smooth_tests.blood
    // inside the actual pass loop. Exercise the native token on both paths.
    let stop = AtomicBool::new(true);
    for passes in 1..=16 {
        assert!(matches!(
            selection.run(&source, 3, passes, &stop),
            Err(GeometryError::Cancelled)
        ));
        assert_eq!(source, original);
    }
    let stop = AtomicBool::new(false);
    let (smoothed, report) = selection.run(&source, 3, 16, &stop).unwrap();
    assert_eq!(smoothed.offsets, [0, 3, 6, 9]);
    assert_eq!(smoothed.influences.len(), 9);
    assert_eq!(report.changed, 3);
    assert_eq!(source, original);
    for passes in [0, 17] {
        assert!(matches!(
            selection.run(&source, 3, passes, &stop),
            Err(GeometryError::Invalid)
        ));
    }
}

#[test]
fn manual_marks_check_order_even_for_frozen_or_disconnected_rows() {
    use crate::{BoneId, VertexId};
    let graph = Graph::new(
        &[Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }],
        4,
    )
    .unwrap();
    let source = Skin {
        bones: 4,
        offsets: vec![0, 1, 2, 3, 4],
        influences: (0..4)
            .map(|id| Influence {
                bone: BoneId(id),
                weight: 1.,
            })
            .collect(),
    };
    let frozen = [0, 3, usize::MAX].into();
    let paint = |rows: &[(usize, f64)], graph| {
        Brush::SMOOTH.apply_sorted(
            &source,
            &super::Locks::new(),
            rows.iter().copied(),
            &frozen,
            graph,
            2,
        )
    };
    assert!(matches!(
        paint(&[(0, f64::NAN), (3, 0.), (usize::MAX, 1.)], None),
        Some(BrushResult::Unchanged)
    ));
    assert!(paint(&[(0, 1.), (0, 1.)], None).is_none());
    assert!(paint(&[(1, 1.), (0, 1.)], Some(&graph)).is_none());
    assert!(paint(&[(1, 1.)], None).is_none());
    assert!(paint(&[(1, f64::NAN)], Some(&graph)).is_none());
    assert!(paint(&[(4, 1.)], Some(&graph)).is_none());
    let Some(BrushResult::Edited(skin, 1)) =
        paint(&[(0, f64::NAN), (1, 1.), (usize::MAX, 1.)], Some(&graph))
    else {
        panic!("expected exactly one changed row")
    };
    assert_eq!(skin.at(VertexId(0)), source.at(VertexId(0)));
    assert_eq!(skin.at(VertexId(3)), source.at(VertexId(3)));
    assert_eq!(
        skin.at(VertexId(1))
            .unwrap()
            .iter()
            .map(|w| (w.bone.0, w.weight))
            .collect::<Vec<_>>(),
        [(0, 0.5), (2, 0.5)]
    );
}
