//! Borrow-only adapters for the ordered adjacency and vertex normal kernels.
use super::invoke;
use crate::{Face, FaceId, Skin};
use glam::DVec3;

blood_api! {
    fn ad_rigid_islands(
        order: &[u32], skin: &Skin, fixed: &mut [u8],
    ) -> u32;
    fn ad_reweight_mask(
        parents: &[usize], offsets: &[u32], count: usize, movement: &[u8], fixed: &mut [u8],
    ) -> u32;
    fn ad_vertex_normals(
        points: &[DVec3], faces: &[Face], fresh: u8, diagnostic: u8, output: &mut [DVec3],
    ) -> u32;
    fn ad_mesh_topology(
        points: &[DVec3], faces: &[Face], diagnostic: u8, offsets: &mut [u32], storage: &mut [u32],
        marks: &mut [u8], degenerate: &mut [FaceId], counts: &mut [u32], labels: &mut [u32],
    ) -> u32 as MeshTopologyCall;
}

#[derive(Debug, Clone, Copy)]
pub enum KernelError {
    Capacity,
    Rejected,
    RuntimeFailure,
    MalformedOutput,
}

pub(super) fn accepted(status: Option<u32>) -> Result<(), KernelError> {
    match status {
        Some(1) => Ok(()),
        Some(_) => Err(KernelError::Rejected),
        None => Err(KernelError::RuntimeFailure),
    }
}

/// Discard the contents of output on error.
pub fn normals(points: &[DVec3], faces: &[Face], output: &mut [DVec3]) -> Result<(), KernelError> {
    // SAFETY: repr(C) records contain only the fields checked above. Slice
    // lengths count records. The unique output borrow spans the entire call.
    accepted(ad_vertex_normals(points, faces, 0, 0, output))
}

/// Strict callers cannot consume a partially initialized normal field.
pub fn normal_buffer(
    points: &[DVec3],
    faces: &[Face],
    output: &mut Vec<DVec3>,
) -> Result<(), KernelError> {
    output.clear();
    super::resize_buffer(output, points.len()).map_err(|_| KernelError::Capacity)?;
    accepted(ad_vertex_normals(points, faces, 1, 0, output))
}

/// The compatibility API ignores a whole face if even one index is bad.
pub fn diagnostic_normals(
    points: &[DVec3],
    faces: &[Face],
    output: &mut Vec<DVec3>,
) -> Result<(), KernelError> {
    output.clear();
    output.resize(points.len(), DVec3::ZERO);
    accepted(ad_vertex_normals(points, faces, 1, 1, output))
}

pub struct Adjacency {
    pub adjacent: Vec<Vec<usize>>,
    pub components: Vec<Vec<usize>>,
    pub open_edges: usize,
    pub inconsistent_edges: usize,
    pub non_manifold_edges: usize,
    pub degenerate: Vec<FaceId>,
}

fn buffer<T: Default + Clone>(len: usize) -> Result<Vec<T>, KernelError> {
    super::allocate(len).ok_or(KernelError::Capacity)
}

const END: u32 = 1 << 31;

/// Validated Blood output. The tail of storage holds ordered components.
/// Keep the fields private so consumers never see unchecked CSR indices.
pub struct Compact {
    offsets: Vec<u32>,
    storage: Vec<u32>,
    counts: [usize; 3],
    degenerate: Vec<FaceId>,
}

fn fixed_mask(
    n: usize,
    fill: impl FnOnce(&mut [u8]) -> Option<u32>,
) -> Result<Vec<bool>, KernelError> {
    // Foreign writes are always bytes. Convert only a complete binary mask.
    let mut mask = buffer::<u8>(n)?;
    accepted(fill(&mut mask))?;
    if mask.iter().any(|&v| v > 1) {
        return Err(KernelError::MalformedOutput);
    }
    Ok(mask.into_iter().map(|v| v != 0).collect())
}

pub fn reweight_mask(
    parents: &[usize],
    skin: &Skin,
    movement: &[u8],
) -> Result<Vec<bool>, KernelError> {
    fixed_mask(parents.len(), |fixed| {
        ad_reweight_mask(
            parents,
            &skin.offsets,
            skin.influences.len(),
            movement,
            fixed,
        )
    })
}

impl Compact {
    /// Counts in the same order as the topology kernel.
    pub fn edge_counts(&self) -> [usize; 3] {
        self.counts
    }

    /// Topology order for the transfer kernel. Bit 31 ends each component.
    pub fn order(&self) -> &[u32] {
        &self.storage[self.storage.len() - (self.offsets.len() - 1)..]
    }

    pub fn rigid_mask(&self, skin: &Skin) -> Result<Vec<bool>, KernelError> {
        let order = self.order();
        fixed_mask(order.len(), |fixed| ad_rigid_islands(order, skin, fixed))
    }

    /// Borrow the validated tail without expanding each adjacency row.
    pub fn groups(
        &self,
    ) -> impl Iterator<Item = impl ExactSizeIterator<Item = usize> + Clone + '_> {
        self.order()
            .split_inclusive(|&id| id & END != 0)
            .map(|group| group.iter().map(|&v| (v & !END) as usize))
    }

    pub(super) fn csr(&self) -> (&[u32], &[u32]) {
        (
            &self.offsets,
            &self.storage[..self.offsets[self.offsets.len() - 1] as usize],
        )
    }

    pub(super) fn into_csr(mut self) -> (Vec<u32>, Vec<u32>) {
        self.storage
            .truncate(self.offsets[self.offsets.len() - 1] as usize);
        (self.offsets, self.storage)
    }
}

fn validate_graph(
    offsets: &[u32],
    edges: &[u32],
    order: &[u32],
    marks: &mut [u8],
    labels: &[u32],
) -> Result<(), KernelError> {
    let n = marks.len();
    if (!labels.is_empty() && labels.len() != n)
        || offsets.len() != n + 1
        || offsets[0] != 0
        || !offsets.is_sorted()
        || offsets[n] as usize > edges.len()
        || edges[..offsets[n] as usize]
            .iter()
            .any(|&v| v as usize >= n)
        || order.len() != n
        || order.last().is_some_and(|id| id & END == 0)
    {
        return Err(KernelError::MalformedOutput);
    }
    // A permutation of n marked vertices must consume each mark exactly once.
    let mut component = 0u32;
    for &encoded in order {
        let v = (encoded & !END) as usize;
        if v >= n || marks[v] != 1 || (!labels.is_empty() && labels[v] != component) {
            return Err(KernelError::MalformedOutput);
        }
        marks[v] = 0;
        component += encoded >> 31;
    }
    Ok(())
}

pub fn compact(points: &[DVec3], faces: &[Face]) -> Result<Compact, KernelError> {
    build(points, faces, false, &mut [])
}

/// Request the inverse mapping only for lining and shoulder transfers.
pub fn labeled(points: &[DVec3], faces: &[Face]) -> Result<(Compact, Vec<u32>), KernelError> {
    if points.len() > (1 << 31) {
        return Err(KernelError::Capacity);
    }
    let mut labels = buffer(points.len())?;
    let graph = build(points, faces, false, &mut labels)?;
    Ok((graph, labels))
}

fn build(
    points: &[DVec3],
    faces: &[Face],
    diagnostic: bool,
    labels: &mut [u32],
) -> Result<Compact, KernelError> {
    let vertices = points.len();
    // One temporary direction bit per neighbour, up to six incidences per face.
    if vertices > (1 << 31) || faces.len() > u32::MAX as usize / 6 {
        return Err(KernelError::Capacity);
    }
    let mut offsets = buffer::<u32>(vertices + 1)?;
    let edge_capacity = 6 * faces.len();
    let mut storage = buffer::<u32>(edge_capacity + vertices)?;
    let mut marks = buffer::<u8>(vertices)?;
    let mut degenerate = buffer::<FaceId>(faces.len())?;
    let mut counts = [0; 4];
    // SAFETY: same input layout as normals. Independently allocated output
    // slices are disjoint, initialized and exclusively borrowed until return.
    // FaceId is a transparent u32. Blood retains no pointers.
    accepted(
        MeshTopologyCall {
            points,
            faces,
            diagnostic: diagnostic.into(),
            offsets: &mut offsets,
            storage: &mut storage,
            marks: &mut marks,
            degenerate: &mut degenerate,
            counts: &mut counts,
            labels,
        }
        .invoke(),
    )?;
    let (edges, order) = storage.split_at(edge_capacity);
    validate_graph(&offsets, edges, order, &mut marks, labels)?;
    let [open, inconsistent, non_manifold, count] = counts.map(|x| x as usize);
    if count > faces.len() {
        return Err(KernelError::MalformedOutput);
    }
    degenerate.truncate(count);
    if degenerate.iter().any(|id| id.0 as usize >= faces.len()) {
        return Err(KernelError::MalformedOutput);
    }
    Ok(Compact {
        offsets,
        storage,
        counts: [open, inconsistent, non_manifold],
        degenerate,
    })
}

pub fn adjacency(points: &[DVec3], faces: &[Face]) -> Result<Adjacency, KernelError> {
    expand(compact(points, faces)?)
}

pub fn diagnostic_adjacency(points: &[DVec3], faces: &[Face]) -> Result<Adjacency, KernelError> {
    expand(build(points, faces, true, &mut [])?)
}

fn expand(graph: Compact) -> Result<Adjacency, KernelError> {
    let (offsets, edges) = graph.csr();
    let mut components = Vec::new();
    for group in graph.groups() {
        let mut ids = super::reserved(group.len()).map_err(|_| KernelError::Capacity)?;
        ids.extend(group);
        components
            .try_reserve(1)
            .map_err(|_| KernelError::Capacity)?;
        components.push(ids);
    }
    let mut adjacent = super::reserved(graph.order().len()).map_err(|_| KernelError::Capacity)?;
    for pair in offsets.windows(2) {
        let row = &edges[pair[0] as usize..pair[1] as usize];
        let mut neighbours = super::reserved(row.len()).map_err(|_| KernelError::Capacity)?;
        neighbours.extend(row.iter().map(|&v| v as usize));
        adjacent.push(neighbours);
    }
    let [open_edges, inconsistent_edges, non_manifold_edges] = graph.edge_counts();
    let mut degenerate = graph.degenerate;
    degenerate.shrink_to_fit();
    Ok(Adjacency {
        adjacent,
        components,
        open_edges,
        inconsistent_edges,
        non_manifold_edges,
        degenerate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Influence, VertexId, kernel::solver::Solver};

    #[test]
    fn masks_keep_member_order_and_allow_partial_skin_tables() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z, DVec3::ONE];
        let faces = [Face {
            vertices: [0, 3, 1].map(VertexId),
            slot: 0,
        }];
        let edges = compact(&points, &faces).unwrap();
        let (_, labels) = labeled(&points, &faces).unwrap();
        assert_eq!(labels, [0, 0, 1, 0, 2]);
        let members: Vec<Vec<_>> = edges.groups().map(Iterator::collect).collect();
        assert_eq!(members, vec![vec![0, 3, 1], vec![2], vec![4]]);
        let mut skin = Skin {
            bones: 2,
            offsets: vec![0, 1, 2, 4, 5],
            influences: vec![
                Influence {
                    bone: crate::BoneId(0),
                    weight: 1.
                };
                5
            ],
        };
        assert_eq!(
            edges.rigid_mask(&skin).unwrap(),
            [true, true, false, true, false]
        );
        skin.influences[4].bone = crate::BoneId(1);
        assert_eq!(edges.rigid_mask(&skin).unwrap(), [false; 5]);
        let parents = [0, 1, 2, 3, 4];
        assert_eq!(
            reweight_mask(&parents, &skin, &[]).unwrap(),
            [true, true, false, true, true]
        );
        assert_eq!(
            reweight_mask(&[0, 1, 2, 2, 4], &skin, &[]).unwrap(),
            [true; 5]
        );
        assert_eq!(
            reweight_mask(&parents, &skin, &[0, 0, 1]).unwrap(),
            [true; 5]
        );
        assert!(reweight_mask(&[5], &skin, &[]).is_err());
    }

    #[test]
    fn compact_solver_preserves_first_seen_edges_and_excludes_component_storage() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z, DVec3::ONE];
        let faces = [[0, 3, 1], [1, 3, 2], [1, 3, 2], [3, 3, 0]].map(|ids| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        let edges = compact(&points, &faces).unwrap();
        let solver = Solver::from_compact(edges).unwrap();
        assert_eq!(solver.offsets(), [0, 2, 5, 7, 10, 10]);
        assert_eq!(solver.columns(), [3, 1, 3, 0, 2, 3, 1, 0, 1, 2]);

        let empty = Solver::from_compact(compact(&[], &[]).unwrap()).unwrap();
        assert_eq!(empty.offsets(), [0]);
        assert!(empty.columns().is_empty());
    }

    #[test]
    fn compact_validation_rejects_bad_rows_and_incomplete_components() {
        let check = |offsets: &[u32], edges: &[u32], order: &[u32], mut marks: [u8; 2]| {
            validate_graph(offsets, edges, order, &mut marks, &[])
        };
        let offsets = [0, 1, 2];
        let edges = [1, 0, u32::MAX]; // Unused capacity is not part of the graph.
        let order = [0, END | 1];
        assert!(validate_graph(&offsets, &edges, &order, &mut [1; 2], &[0, 1]).is_err());
        assert!(check(&offsets, &edges, &order, [1; 2]).is_ok());
        for rows in [[1, 1, 2], [0, 2, 1], [0, 1, 3], [0, 1, u32::MAX]] {
            assert!(check(&rows, &edges, &order, [1; 2]).is_err());
        }
        for ids in [[0, 1], [0, END], [2, END | 1]] {
            assert!(check(&offsets, &edges, &ids, [1; 2]).is_err());
        }
        assert!(check(&offsets, &edges, &order, [0, 1]).is_err());
        assert!(check(&offsets, &edges, &order[..1], [1; 2]).is_err());
    }
}
