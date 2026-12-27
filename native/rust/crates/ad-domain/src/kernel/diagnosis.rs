//! Batch face inspection and manifold orientation in stable face-ID order.
use super::{GeometryError, allocate as scratch, invoke, mesh_io::corner_bytes};
use crate::{Face, FaceId, Mesh, VertexId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Edge {
    a: VertexId,
    b: VertexId,
    directed_face: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct EdgeIssue {
    pub vertex: VertexId,
    pub first: FaceId,
    pub second: FaceId,
    pub count: u32,
}

// Initialized C-layout scratch. Blood alone interprets the fields.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Connectivity([u32; 5]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BoundaryLink([u32; 2]);

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Neighbors {
    a: FaceId,
    b: FaceId,
    c: FaceId,
    count: u8,
    same_a: u8,
    same_b: u8,
    same_c: u8,
}

blood_layout!(Edge: 12, 4, a: 0, b: 4, directed_face: 8);
blood_layout!(EdgeIssue: 16, 4, vertex: 0, first: 4, second: 8, count: 12);
blood_layout!(Connectivity: 20, 4);
blood_layout!(BoundaryLink: 8, 4);
blood_layout!(Neighbors: 16, 4, a: 0, b: 4, c: 8, count: 12, same_a: 13, same_b: 14, same_c: 15);

blood_api! {
    fn ad_inspect_index(
        points: &[DVec3], faces: &[Face], corners: &[u8], sets: u32,
        used: &mut [u8], classes: &mut [u8], rows: &mut [Neighbors], edges: &mut [Edge],
        sites: &mut [EdgeIssue], counts: &mut [usize], ends: &mut [FaceId],
        graph: &mut [Connectivity], links: &mut [BoundaryLink], stop: &AtomicBool,
    ) -> u32 as InspectIndexCall;
}

blood_enum! {
    #[derive(PartialEq, Eq)]
    enum Need(usize) {
        Faces => 1,
        Edges => 2,
        Orient => 3,
        Graph => 4,
        Done => 5,
        Crossings => 6,
    }
}

/// The consumer copies only completed examples into its unpublished report.
pub enum Findings<'a> {
    Faces(&'a [usize], &'a [EdgeIssue]),
    Edges(&'a [usize], &'a [EdgeIssue], Vec<FaceId>),
    Graph(&'a [usize], &'a [EdgeIssue]),
}

#[derive(Default)]
struct Storage {
    used: Vec<u8>,
    classes: Vec<u8>,
    edges: Vec<Edge>,
    adjacent: Vec<Neighbors>,
    sites: Vec<EdgeIssue>,
    counts: [usize; 6],
    queue: Vec<FaceId>,
}

impl Storage {
    // The boundary walk initializes every entry it reads. Reuse the
    // vertex offsets unless winding actually needs another queue size.
    fn queue(&mut self, size: usize) -> Option<()> {
        if self.queue.len() != size {
            self.queue = Vec::new();
            self.queue = scratch(size)?;
        }
        Some(())
    }

    fn advance(&mut self, mesh: &Mesh, stop: &AtomicBool) -> Option<Need> {
        let (vertices, links) = if Need::decode(self.counts[5]) == Some(Need::Graph) {
            (self.used.len(), self.counts[3].checked_mul(2)?)
        } else {
            (0, 0)
        };
        let status = InspectIndexCall {
            points: &mesh.positions,
            faces: &mesh.faces,
            corners: corner_bytes(mesh),
            sets: mesh.uv_sets,
            used: &mut self.used,
            classes: &mut self.classes,
            rows: &mut self.adjacent,
            edges: &mut self.edges,
            sites: &mut self.sites,
            counts: &mut self.counts,
            ends: &mut self.queue,
            graph: &mut scratch(vertices)?,
            links: &mut scratch(links)?,
            stop,
        }
        .invoke()?;
        GeometryError::check(stop).ok()?;
        if status != 1 {
            return None;
        }
        Need::decode(self.counts[5])
    }
}

/// Allocate only at a change of workspace. The kernel selects every seed
/// and decides whether a winding queue or later pair traversal is needed.
pub fn inspect(
    mesh: &Mesh,
    stop: &AtomicBool,
    mut receive: impl FnMut(Findings<'_>),
) -> Result<bool, GeometryError> {
    GeometryError::check(stop)?;
    let result = inspect_inner(mesh, stop, &mut receive);
    GeometryError::check(stop)?;
    result.ok_or(GeometryError::Invalid)
}

fn inspect_inner(
    mesh: &Mesh,
    stop: &AtomicBool,
    receive: &mut impl FnMut(Findings<'_>),
) -> Option<bool> {
    let n = mesh.faces.len();
    let v = mesh.positions.len();
    let mut work = Storage::default();
    if work.advance(mesh, stop)? != Need::Faces {
        return None;
    }
    work.used = scratch(v)?;
    work.classes = scratch(n)?;
    work.sites = scratch(2048)?;
    if work.advance(mesh, stop)? != Need::Edges
        || work.counts[2] != n
        || work.counts[0].checked_add(work.counts[1])? > n
    {
        return None;
    }
    receive(Findings::Faces(&work.counts[..2], &work.sites));

    GeometryError::check(stop).ok()?;
    work.edges = scratch(mesh.corners.len())?;
    work.adjacent = scratch(n)?;
    work.queue(v)?;
    let mut need = work.advance(mesh, stop)?;
    if work.counts[4] != 0 {
        return None;
    }
    if need == Need::Orient {
        work.queue(n)?;
        need = work.advance(mesh, stop)?;
    }
    let [winding, manifold, count, open, repair, _] = work.counts;
    if need != Need::Graph
        || count > work.edges.len()
        || open > count
        || winding > count / 2
        || manifold > count / 3
        || repair > n / 2
    {
        return None;
    }
    // Release the winding working set before copying any repairs.
    work.edges.truncate(count);
    work.classes = Vec::new();
    work.adjacent = Vec::new();
    let flips = work.queue.get(..repair)?;
    if flips.last().is_some_and(|id| id.0 as usize >= n) || flips.windows(2).any(|p| p[0] >= p[1]) {
        return None;
    }
    let mut reverse = super::reserved(repair).ok()?;
    reverse.extend_from_slice(flips);
    receive(Findings::Edges(&work.counts[..4], &work.sites, reverse));

    GeometryError::check(stop).ok()?;
    work.queue(v)?;
    super::resize_buffer(&mut work.sites, 4096).ok()?;
    let scan = match work.advance(mesh, stop)? {
        Need::Crossings if count != 0 => true,
        Need::Done if count == 0 => false,
        _ => return None,
    };
    for (row, total) in work.sites.chunks_exact(1024).zip(work.counts) {
        if total > v
            || row
                .iter()
                .take(total)
                .any(|s| s.vertex.0 as usize >= v || [s.first, s.second] != [FaceId(u32::MAX); 2])
        {
            return None;
        }
    }
    receive(Findings::Graph(&work.counts[..4], &work.sites));
    Some(scan)
}
