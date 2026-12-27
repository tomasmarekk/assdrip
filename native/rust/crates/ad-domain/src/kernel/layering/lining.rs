//! Staged, cancellable lining repair. The same compact list holds the
//! original lining cells and, after pairing, the outward correction cells.
use super::{Face, Mesh, invoke};
use glam::DVec3;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

const BATCH: usize = 1024;
const FINAL_PAGE: usize = 11;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Cell {
    key: [i64; 3],
    id: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Pair {
    vertex: usize,
    face: usize,
    lift: DVec3,
    first: usize,
}

#[repr(C)]
#[derive(Default)]
struct LiningPasses {
    budget: usize,
    used: usize,
    phase: usize,
    start: usize,
    cells: usize,
    pairs: usize,
    locked: usize,
}

blood_layout!(Cell: 32, 8, id: 24);
blood_layout!(Pair: 48, 8, first: 40, face: 8, lift: 16);
blood_layout!(LiningPasses: 56, 8, used: 8, phase: 16, start: 24, cells: 32, pairs: 40, locked: 48);

blood_api! {
    fn ad_lining_step(
        rest: &[DVec3], moved: &[DVec3], faces: &[Face], scratch: &mut [DVec3],
        locked: &[u8], cells: &mut [Cell], pairs: &mut [Pair],
        work: &mut LiningPasses,
    ) -> u32 as LiningStepCall;
}

pub use crate::kernel::GeometryError as Failure;

fn resize<T: Copy + Default>(v: &mut Vec<T>, count: usize) -> Result<(), Failure> {
    crate::kernel::resize_buffer(v, count).map_err(|_| Failure::Invalid)
}

/// Only replace the private mesh positions after every triangle has
/// passed review. The previous buffer stays intact on skips or errors.
pub fn repair(
    mesh: &Mesh,
    moved: &mut Vec<DVec3>,
    frozen: &BTreeSet<usize>,
    stop: &AtomicBool,
) -> Result<(), Failure> {
    Failure::check(stop)?;
    let points = &mesh.positions;
    if moved.len() != points.len() {
        return Err(Failure::Invalid);
    }
    let mut scratch = crate::kernel::allocate(points.len()).ok_or(Failure::Invalid)?;
    let mut cells = Vec::<Cell>::new();
    let mut pairs = Vec::<Pair>::new();
    let mut work = LiningPasses::default();
    let mut pins = [0u8; BATCH];
    loop {
        Failure::check(stop)?;
        resize(&mut cells, work.cells)?;
        resize(&mut pairs, work.pairs)?;
        let locked = pins.get_mut(..work.locked).ok_or(Failure::Invalid)?;
        if !locked.is_empty() {
            let end = work.start.saturating_add(locked.len());
            if end > points.len() {
                return Err(Failure::Invalid);
            }
            locked.fill(0);
            for i in frozen.range(work.start..end) {
                locked[i - work.start] = 1;
            }
        }
        let before = (work.phase, work.start);
        let request = LiningStepCall {
            rest: points,
            moved,
            faces: &mesh.faces,
            scratch: &mut scratch,
            locked,
            cells: &mut cells,
            pairs: &mut pairs,
            work: &mut work,
        }
        .invoke()
        .ok_or(Failure::Invalid)?;
        match request {
            1 => {}
            2 => return Failure::check(stop),
            3 if before.0 == FINAL_PAGE
                && work.phase == FINAL_PAGE + 1
                && work.start == points.len() =>
            {
                Failure::check(stop)?;
                *moved = scratch;
                return Ok(());
            }
            _ => return Err(Failure::Invalid),
        }
        // Untrusted requests must advance one page or one phase, never
        // allocating above the point count or the fixed repair limits.
        let advanced = if work.phase == before.0 {
            (1..=BATCH).contains(&work.start.saturating_sub(before.1))
        } else {
            work.phase == before.0 + 1 && work.start == 0
        };
        if !advanced
            || work.phase > FINAL_PAGE
            || work.start > points.len().max(mesh.faces.len()).max(32_768)
            || work.cells > points.len().max(2048 * 27)
            || work.pairs > 32_768
        {
            return Err(Failure::Invalid);
        }
    }
}
