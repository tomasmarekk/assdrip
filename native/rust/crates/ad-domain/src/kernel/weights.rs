//! Ordered, sparse transfer rows and bounded buffers for Blood. The DLL
//! owns no host memory. Only verified calls can return a skin or a loss table.
use super::{filled as buffer, invoke, nearest::SurfaceHit};
use crate::{BoneId, Face, Influence, Mesh, Skin};
use std::collections::{BTreeMap, BTreeSet};

mod smooth;
pub use smooth::{Audit, Brush, BrushResult, Delta, Paint, Selection, correct, smooth};
mod review;
pub use review::{ReviewMap, TransferPoint};

pub(super) type Weights = BTreeMap<BoneId, f64>;
type Locks = BTreeMap<usize, Weights>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub(super) struct Weight {
    pub(super) bone: u32,
    pub(super) value: f64,
}

/// Half-open range into a transfer's binary64 values. The same ranges become
/// independent cursors when multiple harmonic edges share a fixed neighbour.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct BoundaryRow {
    pub(super) start: usize,
    pub(super) end: usize,
}

blood_layout!(BoundaryRow: 16, 8, end: 8);

/// Private work set for one transfer. Rows may arrive in component order
/// and change width between passes. No pointers survive a growth of values.
pub struct Sparse {
    pub(super) spans: Vec<BoundaryRow>,
    pub(super) values: Vec<Weight>,
}

impl Sparse {
    pub fn new(count: usize) -> Option<Self> {
        Some(Self {
            spans: super::allocate(count)?,
            values: Vec::new(),
        })
    }

    pub fn from_maps(rows: &[Weights]) -> Option<Self> {
        let mut table = Self::new(rows.len())?;
        let count = rows
            .iter()
            .try_fold(0usize, |n, row| n.checked_add(row.len()))?;
        table.values.try_reserve_exact(count).ok()?;
        for (i, row) in rows.iter().enumerate() {
            table.pin(i, row)?;
        }
        Some(table)
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    pub fn assigned(&self, id: usize) -> bool {
        self.spans.get(id).is_some_and(|r| r.start != r.end)
    }

    pub fn entries(&self, id: usize) -> impl Iterator<Item = (BoneId, f64)> + '_ {
        self.row(id)
            .unwrap_or_default()
            .iter()
            .map(|w| (BoneId(w.bone), w.value))
    }

    fn row(&self, id: usize) -> Option<&[Weight]> {
        let r = self.spans.get(id)?;
        self.values.get(r.start..r.end)
    }

    pub(super) fn pin(&mut self, id: usize, row: &Weights) -> Option<()> {
        let span = self.spans.get_mut(id)?;
        self.values.try_reserve(row.len()).ok()?;
        span.start = self.values.len();
        self.values.extend(entries(row));
        span.end = self.values.len();
        Some(())
    }

    /// Validate the complete page and reserve its worst case before the
    /// first change. A rejected page must not publish even its first row.
    pub(super) fn publish(
        &mut self,
        updates: impl Iterator<Item = (usize, usize)> + Clone,
        output: &[Weight],
    ) -> Option<()> {
        let mut start = 0;
        for (id, end) in updates.clone() {
            if id >= self.len() || end < start || end > output.len() {
                return None;
            }
            start = end;
        }
        self.values.try_reserve(start).ok()?;
        start = 0;
        for (id, end) in updates {
            self.put(id, &output[start..end])?;
            start = end;
        }
        Some(())
    }

    pub(super) fn put(&mut self, id: usize, row: &[Weight]) -> Option<()> {
        let r = self.spans.get_mut(id)?;
        if row.len() <= r.end - r.start {
            r.end = r.start + row.len();
            self.values[r.start..r.end].copy_from_slice(row);
        } else {
            self.values.try_reserve(row.len()).ok()?;
            r.start = self.values.len();
            self.values.extend_from_slice(row);
            r.end = self.values.len();
        }
        Some(())
    }
}

#[repr(C)]
struct Lock {
    vertex: usize,
    bone: u32,
    weight: f32,
}

#[derive(Default)]
#[repr(C)]
struct LockTarget {
    vertices: usize,
    bones: u32,
    frozen: bool,
    saved: bool,
    last: usize,
    working: usize,
}

impl LockTarget {
    fn new(vertices: usize, bones: u32) -> Self {
        Self {
            vertices,
            bones,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
struct EditRow {
    vertex: usize,
    end: usize,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Stroke {
    vertex: usize,
    end: u32,
    frozen: u8,
    alpha: f64,
}

blood_layout!(Weight: 16, 8, value: 8);
blood_layout!(Lock: 16, 8, bone: 8, weight: 12);
blood_layout!(LockTarget: 32, 8, bones: 8, frozen: 12, saved: 13, last: 16, working: 24);
blood_layout!(EditRow: 16, 8, end: 8);
blood_layout!(Stroke: 24, 8, alpha: 16, end: 8, frozen: 12);

blood_api! {
    fn ad_weight_locks(
        records: &mut [Lock], target: &LockTarget, faces: &[Face], working: &[Face],
        rows: &mut [EditRow], pins: &mut [Weight],
    ) -> usize;
    fn ad_weight_rigid(
        bones: u32, bone: u32, limit: usize, offsets: &mut [u32], skin: &mut [Influence],
        locks: &mut [Lock], frozen: &[usize], movement: &mut [u8], leaders: &mut [usize],
        samples: &[f64],
    ) -> u64 as WeightRigidCall;
    fn ad_weight_reduce(
        rows: &[BoundaryRow], flags: &mut [u8], terms: u32, source: &mut [Weight], fixed: &[Weight],
        limit: usize, taper: u8,
        output: &mut [Influence], offsets: &mut [u32], losses: &mut [f64],
    ) -> u32 as WeightReduceCall;
    fn ad_weight_sample(
        faces: &[Face], skin: &Skin, hits: &[SurfaceHit], oriented: u32, base: usize,
        ends: &mut [usize], weights: &mut [Weight],
    ) -> u32 as WeightSampleCall;
}

const EMPTY: Influence = Influence {
    bone: BoneId(0),
    weight: 0.0,
};

pub(super) fn entries(row: &Weights) -> impl Iterator<Item = Weight> + '_ {
    row.iter().map(|(id, &value)| Weight { bone: id.0, value })
}

fn lock_records(input: &[(usize, u32, f32)]) -> Option<Vec<Lock>> {
    let mut records = super::reserved(input.len()).ok()?;
    records.extend(input.iter().map(|&(vertex, bone, weight)| Lock {
        vertex,
        bone,
        weight,
    }));
    Some(records)
}

/// Sparse document locks ready for all passes of one editor operation.
#[derive(Debug, Default, PartialEq)]
pub struct PreparedLocks(Vec<EditRow>, Vec<Weight>);

impl PreparedLocks {
    pub fn new(input: &[(usize, u32, f32)], vertices: usize, bones: u32) -> Option<Self> {
        let mut records = lock_records(input)?;
        let mut rows = buffer(vertices.min(input.len()), EditRow::default())?;
        let mut pins = buffer(input.len(), Weight::default())?;
        let target = LockTarget::new(vertices, bones);
        let n = ad_weight_locks(&mut records, &target, &[], &[], &mut rows, &mut pins)?
            .checked_sub(1)?;
        if rows.get(..n)?.last().map_or(0, |row| row.end) != pins.len() {
            return None;
        }
        rows.truncate(n);
        Some(Self(rows, pins))
    }
}

impl TryFrom<&Locks> for PreparedLocks {
    type Error = ();

    fn try_from(map: &Locks) -> Result<Self, ()> {
        let mut rows = super::reserved(map.len()).map_err(|_| ())?;
        let count = map
            .values()
            .try_fold(0usize, |n, row| n.checked_add(row.len()))
            .ok_or(())?;
        let mut weights = super::reserved(count).map_err(|_| ())?;
        for (&vertex, row) in map {
            weights.extend(entries(row));
            rows.push(EditRow {
                vertex,
                end: weights.len(),
            });
        }
        Ok(Self(rows, weights))
    }
}

/// Validate without building a nested map that reopening would immediately drop.
/// None denotes bad locks. A valid lock table can still refer to a stale source.
pub fn saved_bindings(
    input: &[(usize, u32, f32)],
    frozen: &BTreeSet<usize>,
    bones: u32,
    mesh: &Mesh,
    checkpoint: Option<&Mesh>,
) -> Option<bool> {
    let target = LockTarget {
        vertices: mesh.positions.len(),
        bones,
        frozen: !frozen.is_empty(),
        last: frozen.last().copied().unwrap_or_default(),
        saved: checkpoint.is_some(),
        working: checkpoint.map_or(0, |m| m.positions.len()),
    };
    let working = checkpoint.map_or(&[][..], |m| m.faces.as_slice());
    let mut records = lock_records(input)?;
    match ad_weight_locks(
        &mut records,
        &target,
        &mesh.faces,
        working,
        &mut [],
        &mut [],
    )? {
        1 => Some(true),
        usize::MAX => Some(false),
        _ => None,
    }
}

/// Compatibility for map-based callers of ad_motion::paint. The editor
/// passes PreparedLocks directly and never constructs this second table.
pub fn lock_table(input: &[(usize, u32, f32)], vertices: usize, bones: u32) -> Option<Locks> {
    let mut records = lock_records(input)?;
    let target = LockTarget::new(vertices, bones);
    let status = ad_weight_locks(&mut records, &target, &[], &[], &mut [], &mut [])?;
    if status != 1 {
        return None;
    }
    let mut table = Locks::new();
    for r in records {
        table
            .entry(r.vertex)
            .or_default()
            .insert(BoneId(r.bone), f64::from(r.weight));
    }
    Some(table)
}

#[derive(Debug, PartialEq, Eq)]
pub enum RigidError {
    Empty,
    Entire,
    InvalidLocks,
    Locked,
    Frozen,
    Invalid,
}

#[derive(Debug, PartialEq)]
pub struct Attachment {
    pub skin: Skin,
    pub movement: Vec<u8>,
    pub selected: Vec<usize>,
}

/// Rigid attachment is transactional. Only publish an accepted skin, movement
/// map and selection together. A component transfers ownership of its welded
/// leaders, which the kernel reuses for the expanded vertex IDs.
pub fn rigid(
    skin: &Skin,
    bone: BoneId,
    limit: usize,
    locks: &[(usize, u32, f32)],
    frozen: &BTreeSet<usize>,
    movement: &[u8],
    part: Option<(Vec<usize>, &[f64])>,
) -> Result<Option<Attachment>, RigidError> {
    use RigidError::*;
    let (mut leaders, samples) = match part {
        Some((leaders, _)) if leaders.is_empty() => return Err(Empty),
        Some(component) => component,
        None => (Vec::new(), &[][..]),
    };
    let mut records = lock_records(locks).ok_or(Invalid)?;
    let blocked = frozen.iter().copied().collect::<Vec<_>>();
    let mut skin = skin.clone();
    let mut movement = movement.to_vec();
    let status = WeightRigidCall {
        bones: skin.bones,
        bone: bone.0,
        limit,
        offsets: &mut skin.offsets,
        skin: &mut skin.influences,
        locks: &mut records,
        frozen: &blocked,
        movement: &mut movement,
        leaders: &mut leaders,
        samples,
    }
    .invoke()
    .ok_or(Invalid)?;
    let mut selected = if leaders.is_empty() { blocked } else { leaders };
    match status {
        1 => return Ok(None),
        2 => return Err(Empty),
        3 => return Err(Entire),
        4 => return Err(InvalidLocks),
        5 => return Err(Locked),
        6 => return Err(Frozen),
        n if n > 8 && n - 8 <= selected.len() as u64 => selected.truncate((n - 8) as usize),
        _ => return Err(Invalid),
    }
    let used = *skin.offsets.last().ok_or(Invalid)? as usize;
    if used > skin.influences.len() {
        return Err(Invalid);
    }
    skin.influences.truncate(used);
    if movement.iter().all(|&v| v == 0) {
        movement.clear();
    }
    Ok(Some(Attachment {
        skin,
        movement,
        selected,
    }))
}

pub fn sample_batch(mesh: &Mesh, hits: &[SurfaceHit]) -> Option<Vec<Weights>> {
    let (mut ends, mut values) = (Vec::new(), Vec::new());
    for page in hits.chunks(256 * 64) {
        append_rows(mesh, page, false, &mut ends, &mut values)?;
    }
    sample_rows(&ends, &values)
}

// Both caches append directly to their unpublished binary64 rows. Oriented
// queries omit ambiguous contacts. Sleeves intentionally use unsigned hits.
pub(super) fn append_rows(
    body: &Mesh,
    hits: &[SurfaceHit],
    oriented: bool,
    ends: &mut Vec<usize>,
    weights: &mut Vec<Weight>,
) -> Option<()> {
    if hits.is_empty() {
        return Some(());
    }
    let first = ends.len();
    let base = weights.len();
    grow(ends, first.checked_add(hits.len())?)?;
    // Use observed row sizes after the first page. Wide rows can request
    // their exact capacity without re-querying the surface.
    let width = base.div_ceil(first.max(1)).clamp(12, 48);
    grow(weights, base.checked_add(width.checked_mul(hits.len())?)?)?;
    // Each face can reference at most three complete skin rows.
    let max_row = body.skin.influences.len().checked_mul(3)?;
    let bound = base.checked_add(max_row.checked_mul(hits.len())?)?;
    let ends = &mut ends[first..];
    write_rows(ends, weights, bound, |ends, weights| {
        WeightSampleCall {
            faces: &body.faces,
            skin: &body.skin,
            hits,
            oriented: oriented.into(),
            base,
            ends,
            weights,
        }
        .invoke()
    })?;
    let written = *ends.last()?;
    if !(base..=bound.min(weights.len())).contains(&written) {
        return None;
    }
    weights.truncate(written);
    Some(())
}

/// A short write reports the exact required length in the last slot.
/// Only that status grants one retry. On success the caller checks each
/// row using its own convention (including unchanged sleeve vertices).
pub(super) fn write_rows(
    ends: &mut [usize],
    output: &mut Vec<Weight>,
    bound: usize,
    mut write: impl FnMut(&mut [usize], &mut [Weight]) -> Option<u32>,
) -> Option<()> {
    let mut status = write(ends, output)?;
    if status == 2 {
        let needed = *ends.last()?;
        if needed <= output.len() || needed > bound {
            return None;
        }
        grow(output, needed)?;
        status = write(ends, output)?;
    }
    (status == 1).then_some(())
}

pub(super) fn grow<T: Clone + Default>(v: &mut Vec<T>, n: usize) -> Option<()> {
    super::resize_buffer(v, n).ok()
}

pub(super) fn sample_rows(ends: &[usize], output: &[Weight]) -> Option<Vec<Weights>> {
    let mut rows = super::reserved(ends.len()).ok()?;
    let mut start = 0;
    for &end in ends {
        let row = output.get(start..end)?;
        rows.push(row.iter().map(|w| (BoneId(w.bone), w.value)).collect());
        start = end;
    }
    Some(rows)
}

struct Page<'a> {
    rows: &'a [BoundaryRow],
    flags: &'a mut [u8],
    terms: u32,
    source: &'a mut [Weight],
}

fn run(
    page: Page<'_>,
    fixed: &[Weight],
    limit: usize,
    taper: bool,
    offsets: &mut [u32],
    losses: &mut [f64],
    output: &mut Vec<Influence>,
) -> Option<()> {
    let capacity = page
        .rows
        .len()
        .checked_mul(limit)?
        .min((page.terms as usize).checked_add(fixed.len())?);
    let start = output.len();
    let base = u32::try_from(start).ok()?;
    if offsets.first() != Some(&base) {
        return None;
    }
    output.try_reserve(capacity).ok()?;
    output.resize(start.checked_add(capacity)?, EMPTY);
    // Only the unpublished tail is writable, even if the kernel traps.
    let status = (WeightReduceCall {
        rows: page.rows,
        flags: page.flags,
        terms: page.terms,
        source: page.source,
        fixed,
        limit,
        taper: taper.into(),
        output: &mut output[start..],
        offsets,
        losses,
    })
    .invoke();
    let end = *offsets.last()? as usize;
    if status != Some(1) || offsets[0] != base || !(start..=output.len()).contains(&end) {
        output.truncate(start);
        return None;
    }
    output.truncate(end);
    Some(())
}

pub fn reduce(
    weights: &Weights,
    locked: &Weights,
    limit: usize,
    taper: bool,
) -> Option<(Vec<Influence>, f64)> {
    let terms = u32::try_from(weights.len()).ok()?;
    let count = weights.len().checked_add(locked.len())?;
    // A common single-vertex operation fits on the stack, including its locks.
    let mut inline = [Weight::default(); 16];
    let mut heap;
    let storage = if count <= inline.len() {
        &mut inline[..count]
    } else {
        heap = buffer(count, Weight::default())?;
        heap.as_mut_slice()
    };
    for (dst, w) in storage
        .iter_mut()
        .zip(entries(weights).chain(entries(locked)))
    {
        *dst = w;
    }
    let (free, fixed) = storage.split_at_mut(weights.len());
    let mut losses = [0.0];
    let mut out = Vec::new();
    run(
        Page {
            rows: &[BoundaryRow {
                start: 0,
                end: free.len(),
            }],
            flags: &mut [0],
            terms,
            source: free,
        },
        fixed,
        limit,
        taper,
        &mut [0; 2],
        &mut losses,
        &mut out,
    )?;
    Some((out, losses[0]))
}

/// A private skin across cancellation points. Only committed pages
/// contribute to the public skin and its ordered review.
pub struct Reduction {
    skin: Skin,
    next: usize,
    losses: Vec<f64>,
}

impl Reduction {
    /// Origin bits survive the reduction. Only a complete page can mark
    /// a loss for review, including on an interpolated or pinned row.
    pub const INTERPOLATED: u8 = 1;
    pub const DISCARDED: u8 = 4;

    pub fn new(bones: u32, vertices: usize) -> Option<Self> {
        Some(Self {
            skin: Skin {
                bones,
                offsets: buffer(vertices.checked_add(1)?, 0)?,
                influences: Vec::new(),
            },
            next: 0,
            losses: Vec::new(),
        })
    }

    /// The original sample flags retain pin and interpolation status
    /// through every repair. Retire only rows offered for in-place sorting.
    pub fn consume_page(
        &mut self,
        rows: &mut Sparse,
        page: std::ops::Range<usize>,
        limit: usize,
        taper: bool,
        flags: &mut [u8],
    ) -> Option<&[f64]> {
        let ranges = rows.spans.get_mut(page)?;
        if flags.len() != ranges.len() {
            return None;
        }
        let end = self.next.checked_add(ranges.len())?;
        let offsets = self.skin.offsets.get_mut(self.next..=end)?;
        let mut terms = 0u32;
        for r in ranges.iter() {
            let row = rows.values.get(r.start..r.end)?;
            // Reject invalid bones even if taper would discard them.
            if row.last().is_some_and(|w| w.bone >= self.skin.bones) {
                return None;
            }
            terms = terms.checked_add(row.len().try_into().ok()?)?;
        }
        grow(&mut self.losses, ranges.len())?;
        let result = run(
            Page {
                rows: ranges,
                flags,
                terms,
                source: &mut rows.values,
            },
            &[],
            limit,
            taper,
            offsets,
            &mut self.losses,
            &mut self.skin.influences,
        );
        ranges.fill(BoundaryRow::default());
        result?;
        self.next = end;
        Some(&self.losses)
    }

    pub fn finish(self) -> Option<Skin> {
        (self.next + 1 == self.skin.offsets.len()).then_some(self.skin)
    }
}

#[test]
fn short_weight_writes_allow_only_one_bounded_retry() {
    for (first, size, retry, calls, success) in [
        (None, 3, None, 1, false),
        (Some(0), 3, Some(1), 1, false),
        (Some(2), 1, Some(1), 1, false),
        (Some(2), 4, Some(1), 1, false),
        (Some(2), usize::MAX, Some(1), 1, false),
        (Some(2), 3, None, 2, false),
        (Some(2), 3, Some(2), 2, false),
        (Some(2), 3, Some(1), 2, true),
    ] {
        let mut output = vec![Weight::default()];
        let mut count = 0;
        let result = write_rows(&mut [0], &mut output, 3, |ends, page| {
            count += 1;
            if count == 1 {
                ends[0] = size;
                return first;
            }
            assert_eq!(page, &[Weight::default(); 3]);
            retry
        });
        assert_eq!(result.is_some(), success);
        assert_eq!(count, calls);
    }
}

#[test]
fn reopening_checks_the_original_face_order_after_lock_admission() {
    use crate::VertexId;
    let mesh = Mesh {
        positions: vec![glam::DVec3::ZERO; 4],
        faces: [[0, 1, 2], [1, 3, 2]]
            .map(|vertices| Face {
                vertices: vertices.map(VertexId),
                slot: 1,
            })
            .into(),
        corners: vec![],
        uv_sets: 0,
        slots: 2,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let mut fitted = mesh.clone();
    fitted.positions[0] = glam::DVec3::X;
    let mut shifted = fitted.clone();
    shifted.faces[1].slot = 0;
    let mut reversed = fitted.clone();
    reversed.faces.swap(0, 1);
    let mut short = fitted.clone();
    short.positions.pop();
    let locks = [(3, 1, 0.25), (3, 0, 0.75)];
    for saved in [
        None,
        Some(&fitted),
        Some(&shifted),
        Some(&reversed),
        Some(&short),
    ] {
        for frozen in [
            BTreeSet::new(),
            [0, 3].into(),
            [2, 4].into(),
            [usize::MAX].into(),
        ] {
            let stale = frozen.iter().any(|&v| v >= mesh.positions.len())
                || saved.is_some_and(|s| {
                    s.faces != mesh.faces || s.positions.len() != mesh.positions.len()
                });
            assert_eq!(
                saved_bindings(&locks, &frozen, 2, &mesh, saved),
                Some(!stale)
            );
            assert_eq!(saved_bindings(&[], &frozen, 0, &mesh, saved), Some(!stale));
            assert_eq!(saved_bindings(&locks, &frozen, 1, &mesh, saved), None);
            assert_eq!(
                saved_bindings(&[locks[0]; 2], &frozen, 2, &mesh, saved),
                None
            );
        }
    }
}

#[test]
fn failed_page_can_neither_publish_nor_overwrite_a_completed_row() {
    let row = Weights::from([(BoneId(1), 1.)]);
    let mut work = Reduction::new(2, 3).unwrap();
    let submit = |work: &mut Reduction, rows: &[Weights], flags: &[u8]| {
        let mut table = Sparse::from_maps(rows)?;
        work.consume_page(&mut table, 0..rows.len(), 1, false, &mut flags.to_vec())
            .map(<[_]>::to_vec)
    };
    assert!(Reduction::new(2, 3).unwrap().finish().is_none());
    assert!(Reduction::new(2, usize::MAX).is_none());
    assert_eq!(
        submit(&mut work, std::slice::from_ref(&row), &[0]),
        Some(vec![0.0])
    );
    assert!(submit(&mut work, &[row.clone(), Weights::new()], &[0, 1]).is_none());
    let bad = Weights::from([(BoneId(0), 1.), (BoneId(2), 1e-14)]);
    assert!(submit(&mut work, &[row.clone(), bad], &[0, 2]).is_none());
    assert!(submit(&mut work, &[row.clone(), row.clone()], &[0]).is_none());
    assert!(submit(&mut work, &[row.clone(), row.clone()], &[0, 3]).is_none());
    assert_eq!(work.skin.influences.len(), 1);
    assert_eq!(work.next, 1);
    assert_eq!(
        submit(&mut work, &[row.clone(), row], &[1, 2]),
        Some(vec![0., 0.])
    );
    let result = work.finish().unwrap();
    assert_eq!(result.offsets, [0, 1, 2, 3]);
    assert!(
        result
            .influences
            .iter()
            .all(|w| w.bone == BoneId(1) && w.weight == 1.)
    );
}

#[test]
fn failed_fragment_does_not_consume_adjacent_vertices() {
    let a = Weight {
        bone: 1,
        value: 0.25,
    };
    let b = Weight {
        bone: 2,
        value: 0.75,
    };
    let mut packed = Sparse::new(4).unwrap();
    // Physically place an unrelated row between two selected ones.
    packed.put(2, &[a, b]).unwrap();
    packed.put(3, &[a, b]).unwrap();
    packed.put(1, &[a, b]).unwrap();
    packed.put(0, &[a, b]).unwrap();
    let mut reduction = Reduction::new(3, 4).unwrap();
    let mut origin = [1];
    assert_eq!(
        reduction.consume_page(&mut packed, 0..1, 1, false, &mut origin),
        Some(&[0.25][..])
    );
    assert_eq!(origin[0], Reduction::INTERPOLATED | Reduction::DISCARDED);
    let before = packed.entries(3).collect::<Vec<_>>();
    packed
        .put(
            2,
            &[Weight {
                bone: 3,
                value: 0.0,
            }],
        )
        .unwrap();
    assert!(
        reduction
            .consume_page(&mut packed, 1..3, 1, false, &mut [1, 0])
            .is_none()
    );
    assert!(packed.assigned(1) && packed.assigned(2));
    // The following failure is in Blood after the first row was sorted.
    packed
        .put(
            2,
            &[Weight {
                bone: 0,
                value: f64::NAN,
            }],
        )
        .unwrap();
    assert!(
        reduction
            .consume_page(&mut packed, 1..3, 1, false, &mut [1, 0])
            .is_none()
    );
    assert!(!packed.assigned(1) && !packed.assigned(2));
    assert_eq!(packed.entries(3).collect::<Vec<_>>(), before);
    assert_eq!(reduction.next, 1);
    assert_eq!(reduction.skin.influences.len(), 1);
    assert_eq!(reduction.skin.offsets[1], 1);
    packed.put(1, &[a]).unwrap();
    packed.put(2, &[b]).unwrap();
    reduction
        .consume_page(&mut packed, 1..4, 1, false, &mut [1, 1, 2])
        .unwrap();
    let skin = reduction.finish().unwrap();
    assert_eq!(skin.offsets, [0, 1, 2, 3, 4]);
    assert!(skin.influences.iter().map(|w| w.bone.0).eq([2, 1, 2, 2]));
}

#[test]
fn sparse_projection_and_fragmented_reduction_keep_row_identity() {
    let mut table = Sparse::new(4).unwrap();
    let a = Weight {
        bone: 0,
        value: 0.25,
    };
    let b = Weight {
        bone: 1,
        value: 0.75,
    };
    table
        .publish([(1, 1), (0, 2), (2, 3), (3, 4)].into_iter(), &[b, a, b, a])
        .unwrap();
    let original = table.entries(0).collect::<Weights>();
    for ends in [[1, 0], [1, 3]] {
        assert!(
            table
                .publish([0, 2].into_iter().zip(ends), &[b, a])
                .is_none()
        );
        assert_eq!(table.entries(0).collect::<Weights>(), original);
    }
    assert!(
        table
            .publish([(0, 1), (4, 2)].into_iter(), &[b, a])
            .is_none()
    );
    assert_eq!(table.entries(0).collect::<Weights>(), original);
    table.put(0, &[a, b]).unwrap();
    let mut reduce = Reduction::new(2, 4).unwrap();
    assert_eq!(
        reduce.consume_page(&mut table, 0..2, 1, false, &mut [0, 2]),
        Some(&[0.25, 0.][..])
    );
    assert!(!table.assigned(0) && !table.assigned(1));
    assert!(table.assigned(2) && table.assigned(3));
    assert_eq!(
        reduce.consume_page(&mut table, 2..4, 1, false, &mut [0, 0]),
        Some(&[0., 0.][..])
    );
    assert!(!table.assigned(2) && !table.assigned(3));
    let skin = reduce.finish().unwrap();
    assert!(skin.influences.iter().map(|w| w.bone.0).eq([1, 1, 1, 0]));
}
