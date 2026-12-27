//! Cancellable fit inspection and local selection on the exact BVH.
use crate::kernel::{GeometryError, allocate, invoke, nearest::Index, reserved};
use crate::{BoneId, Face, FaceId, Mesh, Skeleton};
use glam::DVec3;
use std::{
    collections::BTreeSet,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

#[repr(C)]
#[derive(Default)]
pub struct Review {
    pub layers: usize,
    pub first: usize,
    pub outer: usize,
    pub checks: usize,
    pub inside: usize,
    pub uncertain: usize,
    pub depth_mm: f64,
    pub marked: usize,
    cursor: usize,
    seen: usize,
    pub written: usize,
}

blood_layout!(Review: 88, 8, depth_mm: 48, first: 8, written: 80);

#[repr(C)]
#[derive(Default)]
struct RegionFilter {
    first: usize,
    end: usize,
    seed: usize,
    root: usize,
    cursor: usize,
    editable: usize,
    part: u8,
    island: u8,
    unknown: u8,
}

blood_layout!(RegionFilter: 56, 8, cursor: 32, editable: 40, part: 48, unknown: 50);

blood_api! {
    fn ad_review_points(
        points: &Index,
        queries: &[DVec3], gaps: &mut [f64],
    ) -> u32;
    fn ad_region(
        points: &Index, body: &[Face], skin: &Skin, parents: &mut [u32],
        panels: &[Face], garment: &[DVec3], locked: &mut [u8],
        q: &mut RegionFilter, initial: u8, name: &[u8], text: &mut [u8], stop: &AtomicBool,
    ) -> u32 as RegionCall;
    fn ad_review_marks(
        points: &[DVec3], faces: &[Face], hits: &[FaceId], gaps: &[f64],
        bits: &mut [u8], state: &mut Review, out: &mut [[f64; 3]], stop: &AtomicBool,
    ) -> u64 as ReviewCall;
}

pub fn review(index: &Index<'_>, queries: &[DVec3], gaps: &mut [f64]) -> bool {
    ad_review_points(index, queries, gaps) == Some(1)
}

impl Review {
    pub fn stack(layers: usize) -> Self {
        Self {
            layers,
            ..Self::default()
        }
    }

    /// Complete one inspection, borrowing the same output across stack pairs.
    /// A single fit also supplies the signed samples and its private face bits.
    pub fn inspect(
        &mut self,
        points: &[DVec3],
        faces: &[Face],
        hits: &[FaceId],
        samples: Option<(&[f64], &mut [u8])>,
        out: &mut Vec<[[f64; 3]; 3]>,
        stop: &AtomicBool,
    ) -> Result<(), GeometryError> {
        let layers = self.layers;
        let before = (self.first, self.outer);
        let (gaps, bits) = samples.unwrap_or_default();
        loop {
            let code = ReviewCall {
                points,
                faces,
                hits,
                gaps,
                bits,
                state: self,
                out: out.as_flattened_mut(),
                stop,
            }
            .invoke()
            .ok_or(GeometryError::Invalid)? as usize;
            if self.layers != layers || self.written > out.len() {
                return Err(GeometryError::Invalid);
            }
            let pair = (self.first, self.outer);
            let progressed = pair > before && self.first <= self.outer && self.outer <= layers;
            match code {
                1 if layers == 0 || progressed => return Ok(()),
                2 if self.layers == 0 => return Err(GeometryError::Cancelled),
                n if n > out.len() + 2 && n <= 2050 => {
                    crate::kernel::resize_buffer(out, n - 2).map_err(|_| GeometryError::Invalid)?
                }
                _ => return Err(GeometryError::Invalid),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Cancelled,
    Selection(String),
}

/// Keep the forest, bone parents and lock mask private until the last page.
/// A frozen point starts with the outside bit, even on an island boundary.
pub fn select(
    (index, body, rig): (&Index<'_>, &Mesh, &Skeleton),
    mesh: &Mesh,
    range: Option<&Range<usize>>,
    seed: Option<usize>,
    root: Option<BoneId>,
    frozen: &BTreeSet<usize>,
    stop: &AtomicBool,
) -> Result<(Vec<bool>, String), Error> {
    let n = mesh.positions.len();
    let mut q = RegionFilter {
        first: range.map_or(0, |r| r.start),
        end: range.map_or(0, |r| r.end),
        seed: seed.unwrap_or(0),
        root: root.map_or(usize::MAX, |id| id.0 as usize),
        part: range.is_some().into(),
        island: seed.is_some().into(),
        unknown: frozen.last().is_some_and(|&id| id >= n).into(),
        ..Default::default()
    };
    // Already-cancelled topology still needs the range and seed checks,
    // but no vertex, island or rig allocation.
    let stopped = (range.is_some() || seed.is_some()) && stop.load(Ordering::Relaxed);
    let mut locked = allocate(if stopped { 0 } else { n }).ok_or(Error::Invalid)?;
    for &id in frozen.range(..locked.len()) {
        locked[id] = 2;
    }
    let mut parents = Vec::new();
    if !stopped && root.is_some() {
        parents = reserved(rig.0.len()).map_err(|_| Error::Invalid)?;
        parents.extend(rig.0.iter().map(|b| b.parent.map_or(u32::MAX, |p| p.0)));
    }
    let name = rig.0.get(q.root).map_or("", |b| &b.name).as_bytes();
    // Two decimal u64s, separators and fixed text fit in 96 bytes.
    let mut text = allocate(96 + name.len()).ok_or(Error::Invalid)?;
    let outcome = RegionCall {
        points: index,
        body: &body.faces,
        skin: &body.skin,
        parents: &mut parents,
        panels: &mesh.faces,
        garment: &mesh.positions,
        locked: &mut locked,
        q: &mut q,
        initial: stopped.into(),
        name,
        text: &mut text,
        stop,
    }
    .invoke();
    match outcome {
        Some(1 | 3..=6 | 9) if q.editable <= n => {
            let message = crate::kernel::label(&text)
                .filter(|s| !s.is_empty())
                .ok_or(Error::Invalid)?
                .to_owned();
            if outcome != Some(1) {
                return Err(Error::Selection(message));
            }
            Ok((locked.into_iter().map(|v| v != 0).collect(), message))
        }
        Some(2) => Err(Error::Cancelled),
        _ => Err(Error::Invalid),
    }
}
