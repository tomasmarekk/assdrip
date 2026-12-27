//! Pinned CSR input and disjoint scratch arrays for Blood's iterative solver.
use super::{
    invoke,
    topology::Compact,
    weights::{BoundaryRow, Sparse, Weight, Weights},
};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct HarmonicTerm {
    row: u32,
    bone: u32,
    value: f64,
}

blood_layout!(HarmonicTerm: 16, 8, bone: 4, value: 8);

#[derive(Default)]
#[repr(C)]
struct HarmonicBatch {
    ready: u64,
    next: u64,
    used: usize,
    needed: usize,
}

const NO_BONE: u64 = 1 << 32;

blood_layout!(HarmonicBatch: 32, 8, next: 8, used: 16, needed: 24);

blood_api! {
    fn ad_harmonic_solve(
        batch: &mut HarmonicBatch, offsets: &[u32], neighbours: &[u32], unknown: &[usize],
        index: &mut [u32], rows: &mut [u64], edges: &mut [u64], spans: &[BoundaryRow],
        cursors: &mut [BoundaryRow], source: &[Weight], system: &mut [f64],
        x: &mut [f64], rp: &mut [f64], z: &mut [f64], terms: &mut [HarmonicTerm], values: &mut [Weight],
        stop: &AtomicBool,
    ) -> u32 as HarmonicSolveCall;
    fn ad_pcg_solve(
        rows: &[u64], cols: &[u64], d: &[f64], rhs: &[f64], x: &mut [f64],
        rp: &mut [f64], z: &mut [f64], limit: u64, ssor: u64, stop: &AtomicBool,
    ) -> u32 as PcgSolveCall;
}

#[derive(Clone, Copy)]
pub enum Preconditioner {
    Jacobi,
    Ssor,
}

pub enum Outcome {
    Invalid,
    Cancelled,
    Converged,
    NoConvergence,
}

type Equation<'a> = [&'a mut [f64]; 4];

pub struct Solver {
    rows: Vec<u64>,
    cols: Vec<u64>,
    scratch: Vec<f64>,
}

// Check each requested ID before reserving any edge storage. This also
// bounds the total by the number of edges in the supplied graph.
fn directed_edge_count(
    graph: &[Vec<usize>],
    unknown: &[usize],
    index: &mut [u32],
) -> Option<usize> {
    let mut size = 0usize;
    for &id in unknown {
        let mark = index.get_mut(id)?;
        if *mark != u32::MAX {
            return None;
        }
        *mark = 0;
        size = size.checked_add(graph.get(id)?.len())?;
    }
    Some(size)
}

// Even a single fixed vertex may feed thousands of directed edges.
// Poll while initializing all scratch pages, including large result rows.
fn grow<T: Clone + Default>(v: &mut Vec<T>, count: usize, stop: &AtomicBool) -> Option<bool> {
    let extra = count.checked_sub(v.len()).filter(|&n| n != 0)?;
    v.try_reserve_exact(extra).ok()?;
    while v.len() < count {
        if stop.load(Ordering::Relaxed) {
            return Some(false);
        }
        v.resize(count.min(v.len() + 4096), T::default());
    }
    Some(true)
}

// Explicit equations use full host indices. The directed interpolation
// path narrows just its selected rows and rejects overflow before solving.
fn packed_rows<'a, T: TryFrom<usize>>(
    graph: impl ExactSizeIterator<Item = &'a Vec<usize>>,
    size: usize,
) -> Option<(Vec<u64>, Vec<T>)> {
    let mut rows = super::reserved(graph.len().checked_add(1)?).ok()?;
    let mut cols = super::reserved(size).ok()?;
    rows.push(0);
    for row in graph {
        for &v in row {
            cols.push(T::try_from(v).ok()?);
        }
        rows.push(cols.len() as u64);
    }
    Some((rows, cols))
}

impl Solver {
    pub fn new(graph: &[Vec<usize>]) -> Option<Self> {
        let size = graph
            .iter()
            .try_fold(0usize, |n, row| n.checked_add(row.len()))?;
        let (rows, cols) = packed_rows(graph.iter(), size)?;
        Some(Self {
            rows,
            cols,
            scratch: Vec::new(),
        })
    }

    /// Consume the validated CSR prefix directly. Drop the u32 buffers and
    /// component tail before reserving work rows on the first solve.
    pub fn from_compact(graph: Compact) -> Option<Self> {
        fn widen(values: Vec<u32>) -> Option<Vec<u64>> {
            let mut out = super::reserved(values.len()).ok()?;
            out.extend(values.into_iter().map(u64::from));
            Some(out)
        }

        let (offsets, columns) = graph.into_csr();
        Some(Self {
            rows: widen(offsets)?,
            cols: widen(columns)?,
            scratch: Vec::new(),
        })
    }

    /// One pinned component. Reuse an all-u32::MAX scratch index across
    /// components. On invalid input or cancellation discard it and the results.
    pub fn interpolate(
        graph: &[Vec<usize>],
        unknown: &[usize],
        index: &mut [u32],
        weights: &mut [Weights],
        stop: &AtomicBool,
    ) -> Option<Outcome> {
        let mut packed = Sparse::from_maps(weights)?;
        let result = Self::interpolate_sparse(graph, unknown, index, &mut packed, stop)?;
        if matches!(result, Outcome::Converged) {
            for &id in unknown {
                weights.get_mut(id)?.extend(packed.entries(id));
            }
        }
        Some(result)
    }

    pub fn interpolate_sparse(
        graph: &[Vec<usize>],
        unknown: &[usize],
        index: &mut [u32],
        weights: &mut Sparse,
        stop: &AtomicBool,
    ) -> Option<Outcome> {
        if graph.len() != index.len() || graph.len() != weights.len() || unknown.len() > graph.len()
        {
            return None;
        }
        let size = directed_edge_count(graph, unknown, index)?;
        let selected = unknown.iter().map(|&id| {
            index[id] = u32::MAX;
            &graph[id]
        });
        let (rows, neighbours) = packed_rows(selected, size)?;
        Self::interpolate_rows(&[], &neighbours, rows, unknown, index, weights, stop)
    }

    /// The mesh path borrows the entire graph, even when solving just one
    /// small island. No per-component conversion of neighbour IDs is needed.
    pub fn interpolate_compact(
        graph: &Compact,
        unknown: &[usize],
        index: &mut [u32],
        weights: &mut Sparse,
        stop: &AtomicBool,
    ) -> Option<Outcome> {
        let (offsets, neighbours) = graph.csr();
        if offsets.len() != index.len().checked_add(1)? || unknown.len() > index.len() {
            return None;
        }
        let rows = super::allocate(unknown.len().checked_add(1)?)?;
        Self::interpolate_rows(offsets, neighbours, rows, unknown, index, weights, stop)
    }

    fn interpolate_rows(
        offsets: &[u32],
        neighbours: &[u32],
        mut rows: Vec<u64>,
        unknown: &[usize],
        index: &mut [u32],
        weights: &mut Sparse,
        stop: &AtomicBool,
    ) -> Option<Outcome> {
        let n = unknown.len();
        if weights.len() != index.len() {
            return None;
        }
        // Every selected edge becomes either a free column or one pin.
        // Bound the allocation before checking the component inside Blood.
        let size = if offsets.is_empty() {
            neighbours.len()
        } else {
            unknown.iter().try_fold(0usize, |total, &v| {
                let degree = offsets.get(v.checked_add(1)?)?.checked_sub(offsets[v])?;
                total.checked_add(degree as usize)
            })?
        };
        if size > neighbours.len() {
            return None;
        }
        let mut cols = super::allocate(size)?;
        let mut scratch = Vec::new();
        let [system, x, rp, z] = equations(&mut scratch, n)?;
        let mut batch = HarmonicBatch::default();
        let mut cursors = Vec::new();
        let mut terms = Vec::new();
        let mut values = Vec::new();
        let bound = n.saturating_mul(weights.values.len());
        loop {
            let previous = batch.next;
            let status = HarmonicSolveCall {
                batch: &mut batch,
                offsets,
                neighbours,
                unknown,
                index,
                rows: &mut rows,
                edges: &mut cols,
                spans: &weights.spans,
                cursors: &mut cursors,
                source: &weights.values,
                system,
                x,
                rp,
                z,
                terms: &mut terms,
                values: &mut values,
                stop,
            }
            .invoke()?;
            let grown = match status {
                // Invalid assembly is distinct from a numerical failure.
                0 if previous == 0 && batch.next == 0 => return None,
                5 if previous == 0 && batch.ready == NO_BONE && batch.next == NO_BONE => {
                    let count = cols.len().checked_sub(rows[n] as usize)?;
                    // Small components usually fit in one pass.
                    terms = super::allocate(bound.min(n.saturating_mul(4)).min(4096))?;
                    grow(&mut cursors, count, stop)?
                }
                6 if batch.ready < batch.next
                    && batch.next <= NO_BONE
                    && batch.used <= terms.len()
                    && batch.needed > terms.len()
                    && batch.needed <= bound
                    && batch.needed - batch.used <= n =>
                {
                    let capacity = batch.needed.max(terms.len().saturating_mul(2)).min(bound);
                    grow(&mut terms, capacity, stop)?
                }
                7 if batch.next == NO_BONE
                    && values.is_empty()
                    && batch.used != 0
                    && batch.used <= terms.len() =>
                {
                    grow(&mut values, batch.used, stop)?
                }
                2 if batch.next == NO_BONE
                    && batch.needed == 0
                    && rows[0] == 0
                    && rows[n] as usize == batch.used
                    && batch.used == values.len() =>
                {
                    drop(terms);
                    if stop.load(Ordering::Relaxed) {
                        return Some(Outcome::Cancelled);
                    }
                    let ends = rows[1..].iter().map(|&v| v as usize);
                    weights.publish(unknown.iter().copied().zip(ends), &values)?;
                    return Some(Outcome::Converged);
                }
                0 | 3 | 4 => return Some(Outcome::from_status(Some(status))),
                _ => return None,
            };
            if !grown {
                return Some(Outcome::Cancelled);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn offsets(&self) -> &[u64] {
        &self.rows
    }

    #[cfg(test)]
    pub(super) fn columns(&self) -> &[u64] {
        &self.cols
    }

    pub(super) fn buffers(&mut self) -> Option<(&[u64], &[u64], Equation<'_>)> {
        let work = equations(&mut self.scratch, self.rows.len() - 1)?;
        Some((&self.rows, &self.cols, work))
    }

    pub fn solve(
        &mut self,
        diagonal: &[f64],
        rhs: &[f64],
        x: &mut [f64],
        limit: usize,
        stop: &AtomicBool,
        method: Preconditioner,
    ) -> Outcome {
        // A caller supplying the diagonal, right-hand side and initial
        // solution only needs the three PCG rows, even on a large graph.
        let n = self.rows.len() - 1;
        let Some(work) = workspace(&mut self.scratch, n, 3) else {
            return Outcome::Invalid;
        };
        let (rp, z) = work.split_at_mut(2 * n);
        Outcome::from_status(
            PcgSolveCall {
                rows: &self.rows,
                cols: &self.cols,
                d: diagonal,
                rhs,
                x,
                rp,
                z,
                limit: limit as u64,
                ssor: u64::from(matches!(method, Preconditioner::Ssor)),
                stop,
            }
            .invoke(),
        )
    }
}

fn workspace(storage: &mut Vec<f64>, n: usize, rows: usize) -> Option<&mut [f64]> {
    let count = rows.checked_mul(n)?;
    if storage.len() < count {
        storage.try_reserve_exact(count - storage.len()).ok()?;
        storage.resize(count, 0.);
    }
    Some(&mut storage[..count])
}

// One fallible allocation for all assembled systems, reused across axes,
// retries and later solves. The two double rows are [diagonal, rhs] and
// [residual, direction]. No overlapping mutable views cross the ABI.
fn equations(storage: &mut Vec<f64>, n: usize) -> Option<Equation<'_>> {
    let (system, rest) = workspace(storage, n, 6)?.split_at_mut(2 * n);
    let (x, rest) = rest.split_at_mut(n);
    let (rp, z) = rest.split_at_mut(2 * n);
    Some([system, x, rp, z])
}

impl Outcome {
    pub(super) fn from_status(status: Option<u32>) -> Self {
        match status {
            Some(2) => Self::Converged,
            Some(3) => Self::NoConvergence,
            Some(4) => Self::Cancelled,
            _ => Self::Invalid,
        }
    }
}

#[test]
fn directed_storage_is_bounded_before_copying_repeated_rows() {
    // Repeating the first row 65,536 times would need 16 GiB just for
    // neighbour IDs. Exercise the count without allocating a matrix.
    let mut graph = vec![vec![]; 65_536];
    graph[0] = vec![1; 65_536];
    let mut index = vec![u32::MAX; graph.len()];
    let repeated = vec![0; graph.len()];
    assert_eq!(directed_edge_count(&graph, &repeated, &mut index), None);
    index.fill(u32::MAX);
    assert_eq!(
        directed_edge_count(&graph, &[1, 0], &mut index),
        Some(65_536)
    );
    index.fill(u32::MAX);
    assert_eq!(
        directed_edge_count(&graph, &[graph.len()], &mut index),
        None
    );
}

#[test]
fn explicit_and_assembled_systems_reuse_storage_without_stale_columns() {
    use glam::DVec3;
    let stop = AtomicBool::new(false);
    let mut system = Solver::new(&[vec![1], vec![0]]).unwrap();
    let direct = |solver: &mut Solver, method| {
        let mut x = [0.; 2];
        assert!(matches!(
            solver.solve(&[2., 2.], &[0., 3.], &mut x, 10, &stop, method),
            Outcome::Converged
        ));
        assert!((x[0] - 1.).abs() < 1e-10 && (x[1] - 2.).abs() < 1e-10);
    };
    direct(&mut system, Preconditioner::Jacobi);
    assert_eq!(system.scratch.len(), 6);
    let delta = [DVec3::new(1., 0., -3.); 2];
    let resize = |solver: &mut Solver| {
        let mut points = [DVec3::ZERO; 2];
        let result = super::resize::smooth(solver, &delta, &[false, true], &[], &mut points, &stop);
        assert!(matches!(result, Outcome::Converged));
        assert_eq!(points, delta);
    };
    resize(&mut system);
    assert_eq!(system.scratch.len(), 12);
    let storage = system.scratch.as_ptr();
    system.scratch.fill(f64::NAN);
    direct(&mut system, Preconditioner::Ssor);
    resize(&mut system);
    assert_eq!(storage, system.scratch.as_ptr());
    assert!(workspace(&mut system.scratch, usize::MAX, 6).is_none());
}

#[test]
fn harmonic_pages_keep_repeated_pins_and_validate_before_cancellation() {
    use crate::BoneId;
    let stop = AtomicBool::new(true);
    let mut index = [u32::MAX; 2];
    let mut weights = [Weights::new(), Weights::from([(BoneId(u32::MAX), 1.)])];
    let invalid = [vec![2], vec![]];
    let solve = |graph: &[Vec<usize>], index: &mut [u32], weights: &mut [Weights]| {
        Solver::interpolate(graph, &[0], index, weights, &stop)
    };
    assert!(solve(&invalid, &mut index, &mut weights).is_none());
    index.fill(u32::MAX);
    let repeated = [vec![1; 8193], vec![]];
    assert!(matches!(
        solve(&repeated, &mut index, &mut weights),
        Some(Outcome::Cancelled)
    ));
    assert!(weights[0].is_empty());
    assert_eq!(index, [u32::MAX; 2]);
    stop.store(false, Ordering::Relaxed);
    assert!(matches!(
        solve(&repeated, &mut index, &mut weights),
        Some(Outcome::Converged)
    ));
    assert_eq!(weights[0], weights[1]);
}

#[test]
fn harmonic_components_publish_only_after_the_last_sparse_bone() {
    use crate::BoneId;
    let stop = AtomicBool::new(false);
    let graph = [vec![2, 3], vec![2], vec![], vec![]];
    let mut index = [u32::MAX; 4];
    let mut fixed = Weights::new();
    for i in 0..16 {
        fixed.insert(BoneId(32 * i), 0.0625);
    }
    let mut rows = Sparse::from_maps(&[
        Weights::new(),
        Weights::new(),
        fixed.clone(),
        Weights::from([(BoneId(u32::MAX), f64::NAN)]),
    ])
    .unwrap();
    // Several fully solved columns and buffer growth precede the bad pin.
    let solve = |rows: &mut Sparse, index: &mut [u32]| {
        Solver::interpolate_sparse(&graph, &[1, 0], index, rows, &stop)
    };
    assert!(matches!(
        solve(&mut rows, &mut index),
        Some(Outcome::Invalid)
    ));
    assert_eq!(rows.values.len(), 17);
    assert!(!rows.assigned(0) && !rows.assigned(1));
    assert_eq!(index, [u32::MAX; 4]);
    rows.values[16].value = 1.;
    assert!(matches!(
        solve(&mut rows, &mut index),
        Some(Outcome::Converged)
    ));
    assert_eq!(rows.entries(1).collect::<Weights>(), fixed);
    let mut expected = fixed.clone();
    for mass in expected.values_mut() {
        *mass *= 0.5;
    }
    expected.insert(BoneId(u32::MAX), 0.5);
    assert!(rows.entries(0).eq(expected));
    assert!(rows.entries(2).eq(fixed));
    assert_eq!(index, [u32::MAX; 4]);
}
