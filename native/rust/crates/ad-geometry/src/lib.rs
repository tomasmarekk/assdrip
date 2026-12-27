//! Double precision spatial queries and authoring in metres.
pub mod align;
#[cfg(any(test, feature = "inspection"))]
pub mod brush;
pub mod contact;
pub mod coverage;
pub mod diagnosis;
pub mod resize;
mod solve;
use ad_domain::{
    Face, FaceId, Mesh,
    kernel::nearest::{Index, SurfaceHit},
    kernel::refit::{Box3, Node},
    kernel::topology,
};
use glam::DVec3;
pub use solve::*;
use std::{
    borrow::Cow,
    sync::Arc,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    InvalidInput,
    NoConvergence,
    FitConvergence { step: usize, axis: usize },
    EmptySurface,
    PairLimit,
    CollapsedFace(FaceId),
    SurfaceMismatch,
    FlippedFrame(FaceId),
    Unassigned(Vec<usize>),
}
impl From<ad_domain::kernel::GeometryError> for Failure {
    fn from(error: ad_domain::kernel::GeometryError) -> Self {
        use ad_domain::kernel::GeometryError;
        match error {
            GeometryError::Cancelled => Self::Cancelled,
            GeometryError::Invalid => Self::InvalidInput,
        }
    }
}

pub type Result<T> = std::result::Result<T, Failure>;
pub fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

pub fn triangle(face: &Face, points: &[DVec3]) -> [DVec3; 3] {
    face.vertices.map(|id| points[id.0 as usize])
}

#[cfg(any(test, feature = "inspection"))]
mod inspection;
#[cfg(any(test, feature = "inspection"))]
use inspection::report_fallback;
#[cfg(any(test, feature = "inspection"))]
pub use inspection::{Topology, area_vector, components, normals, project};

#[derive(Debug, Clone, Copy, Default)]
pub struct Hit {
    pub face: FaceId,
    pub bary: DVec3,
    pub point: DVec3,
    pub normal: DVec3,
    pub distance: f64,
    pub ambiguous: bool,
}
impl From<SurfaceHit> for Hit {
    fn from(h: SurfaceHit) -> Self {
        Self {
            face: FaceId(h.face as u32),
            bary: h.bary,
            point: h.point,
            normal: h.normal,
            distance: h.distance,
            ambiguous: h.ambiguous != 0,
        }
    }
}
pub struct Surface<'a> {
    mesh: &'a Mesh,
    points: Cow<'a, [DVec3]>,
    order: Cow<'a, [usize]>,
    nodes: Cow<'a, [Node]>,
    flags: Cow<'a, [u8]>,
    // Allocate on the first pose change. Never retained in StaticSurface.
    face_scratch: Vec<Box3>,
    node_scratch: Vec<Box3>,
}

/// Keep one immutable mesh and its search tree together between queries.
/// A view borrows the exact same mesh, including its bind normals. No geometry
/// is copied and no index can be attached to a different character.
pub struct StaticSurface<T> {
    owner: Arc<T>,
    mesh: fn(&T) -> &Mesh,
    order: Vec<usize>,
    nodes: Vec<Node>,
    flags: Vec<u8>,
}
impl<T> StaticSurface<T> {
    pub fn build(owner: Arc<T>, mesh: fn(&T) -> &Mesh, stop: &AtomicBool) -> Result<Self> {
        let surface = Surface::build(mesh(&owner), stop)?;
        Ok(Self {
            order: surface.order.into_owned(),
            nodes: surface.nodes.into_owned(),
            flags: surface.flags.into_owned(),
            mesh,
            owner,
        })
    }

    pub fn view(&self) -> Surface<'_> {
        let mesh = (self.mesh)(&self.owner);
        Surface {
            mesh,
            points: Cow::Borrowed(&mesh.positions),
            order: Cow::Borrowed(&self.order),
            nodes: Cow::Borrowed(&self.nodes),
            flags: Cow::Borrowed(&self.flags),
            face_scratch: Vec::new(),
            node_scratch: Vec::new(),
        }
    }
}

impl<'a> Surface<'a> {
    pub fn build(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        Self::filtered(mesh, stop, |_| true)
    }
    pub fn filtered(
        mesh: &'a Mesh,
        stop: &AtomicBool,
        include: impl Fn(&Face) -> bool,
    ) -> Result<Self> {
        Self::index(mesh, stop, |_, face| include(face), true)
    }

    /// Build a contact obstacle when no signed distances are needed.
    /// Skip the oriented edge table. Mark every hit ambiguous so a caller
    /// cannot accidentally treat open cloth as a closed body.
    pub fn unsigned(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        Self::index(mesh, stop, |_, _| true, false)
    }

    fn index(
        mesh: &'a Mesh,
        stop: &AtomicBool,
        include: impl Fn(usize, &Face) -> bool,
        signed: bool,
    ) -> Result<Self> {
        check(stop)?;
        let prepared = ad_domain::kernel::nearest::prepare(mesh, include, signed, stop);
        check(stop)?;
        let (mut order, flags) = prepared.ok_or(Failure::InvalidInput)?;
        if order.is_empty() {
            return Err(Failure::EmptySurface);
        }
        let nodes = ad_domain::kernel::nearest::partition(mesh, &mut order, stop)?;
        Ok(Self {
            mesh,
            points: Cow::Borrowed(&mesh.positions),
            order: Cow::Owned(order),
            flags: Cow::Owned(flags),
            nodes: Cow::Owned(nodes),
            face_scratch: Vec::new(),
            node_scratch: Vec::new(),
        })
    }

    pub fn nearest_batch(&self, points: &[DVec3], out: &mut [Hit]) -> Result<()> {
        self.query_batch::<true>(points, out)
    }

    pub fn nearest_unsigned_batch(&self, points: &[DVec3], out: &mut [Hit]) -> Result<()> {
        self.query_batch::<false>(points, out)
    }

    fn query_batch<const ORIENT: bool>(&self, points: &[DVec3], out: &mut [Hit]) -> Result<()> {
        if points.len() != out.len() {
            return Err(Failure::InvalidInput);
        }
        let mut buffer = [SurfaceHit::default(); 256];
        for (queries, dest) in points.chunks(256).zip(out.chunks_mut(256)) {
            let hits = &mut buffer[..queries.len()];
            if !self.query_index().query(queries, ORIENT, hits) {
                return Err(Failure::InvalidInput);
            }
            for (hit, record) in dest.iter_mut().zip(hits) {
                *hit = Hit::from(*record);
            }
        }
        Ok(())
    }

    /// Borrow the current pose and its tree together for batched kernels.
    pub fn query_index(&self) -> Index<'_> {
        Index {
            points: &self.points,
            faces: &self.mesh.faces,
            flags: &self.flags,
            order: &self.order,
            nodes: &self.nodes,
        }
    }
}

#[cfg(test)]
mod topology_tests {
    use super::inspection::fallback_normals;
    use super::*;
    use ad_domain::{Skin, VertexId};

    fn mesh(positions: Vec<DVec3>, faces: Vec<Face>) -> Mesh {
        Mesh {
            positions,
            faces,
            corners: Vec::new(),
            slots: 0,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: Vec::new(),
                influences: Vec::new(),
            },
        }
    }

    fn face(ids: [u32; 3]) -> Face {
        Face {
            vertices: ids.map(VertexId),
            slot: u32::MAX,
        }
    }

    fn compare(m: &Mesh) {
        // Call the kernels directly so the fallback cannot mask a rejection.
        let expected = Topology::fallback(m);
        let actual = topology::adjacency(&m.positions, &m.faces).unwrap();
        assert_eq!(actual.adjacent, expected.adjacent);
        assert_eq!(actual.components, expected.components);
        assert_eq!(actual.open_edges, expected.open_edges);
        assert_eq!(actual.inconsistent_edges, expected.inconsistent_edges);
        assert_eq!(actual.non_manifold_edges, expected.non_manifold_edges);
        assert_eq!(actual.degenerate, expected.degenerate);
        let mut reference = vec![DVec3::NAN; m.positions.len()];
        let mut output = reference.clone();
        fallback_normals(&m.faces, &m.positions, &mut reference);
        topology::normals(&m.positions, &m.faces, &mut output).unwrap();
        let mut owned = vec![DVec3::NAN; m.positions.len() + 1];
        topology::normal_buffer(&m.positions, &m.faces, &mut owned).unwrap();
        for candidate in [output, owned] {
            assert_eq!(candidate.len(), reference.len());
            for (a, b) in candidate.iter().zip(&reference) {
                assert_eq!(
                    a.to_array().map(f64::to_bits),
                    b.to_array().map(f64::to_bits)
                );
            }
        }
    }

    #[test]
    fn components_follow_first_incidence_including_isolated_points() {
        compare(&mesh(Vec::new(), Vec::new()));
        let mut m = mesh(vec![DVec3::ZERO; 8], Vec::new());
        compare(&m);
        m.faces = [[5, 0, 3], [3, 5, 2], [4, 6, 4], [6, 6, 6]]
            .map(face)
            .to_vec();
        compare(&m);
        let t = Topology::build(&m);
        assert_eq!(
            t.components,
            [vec![0, 5, 3, 2], vec![1], vec![4, 6], vec![7]]
        );
        assert_eq!(t.degenerate, [FaceId(0), FaceId(1), FaceId(2), FaceId(3)]);
        assert_eq!(normals(&m.faces, &m.positions), vec![DVec3::ZERO; 8]);
    }

    #[test]
    fn kernels_match_scalar_order_and_normal_bits_across_mesh_densities() {
        let mut seed = 0x5ca1_ab1eu64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as u32
        };
        for size in [1, 2, 3, 7, 17, 127, 512] {
            for count in [1, 5, 27, 509, 4096] {
                let points = (0..size)
                    .map(|_| DVec3::from_array([(); 3].map(|_| next() as i32 as f64 * 1.7e-9)))
                    .collect();
                let faces = (0..count)
                    .map(|_| face([(); 3].map(|_| next() % size)))
                    .collect();
                compare(&mesh(points, faces));
            }
        }
        for x in [1e-200, 1e-14, 1e200, f64::INFINITY, f64::NAN] {
            compare(&mesh(
                vec![DVec3::ZERO, DVec3::X, DVec3::new(0.0, x, 0.0)],
                vec![face([0, 1, 2])],
            ));
        }
    }

    #[test]
    fn pose_errors_preserve_the_last_tree_and_absolute_face_ids_across_batches() {
        let stop = AtomicBool::new(false);
        let mut m = mesh(
            vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            vec![face([0, 1, 2]); 1024],
        );
        m.positions.push(DVec3::Z);
        m.faces.push(face([0, 1, 3]));
        let mut surface = Surface::unsigned(&m, &stop).unwrap();
        let moved: Vec<_> = m.positions.iter().map(|p| *p + DVec3::Z).collect();
        // Invalid coordinates take precedence over a simultaneous stop.
        // A cancelled initial fit must not reserve the per-face scratch.
        let mut invalid = moved.clone();
        invalid[3] = DVec3::NAN;
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            surface.set_pose(invalid.clone(), &stop),
            Err(Failure::InvalidInput)
        );
        assert_eq!(surface.face_scratch.capacity(), 0);
        assert_eq!(surface.node_scratch.capacity(), 0);
        assert_eq!(
            surface.set_pose(invalid.clone(), &cancelled),
            Err(Failure::InvalidInput)
        );
        assert!(surface.face_scratch.is_empty() && surface.node_scratch.is_empty());
        assert_eq!(surface.nearest_point(DVec3::ZERO), DVec3::ZERO);
        surface.set_pose(moved.clone(), &stop).unwrap();
        assert_eq!(
            surface.set_pose(invalid, &cancelled),
            Err(Failure::InvalidInput)
        );
        assert_eq!(surface.nearest_point(DVec3::ZERO), DVec3::Z);
        let mut invalid = m.positions.clone();
        invalid[3] = DVec3::X;
        assert_eq!(
            surface.set_pose(invalid, &stop),
            Err(Failure::CollapsedFace(FaceId(1024)))
        );
        assert_eq!(surface.nearest_point(DVec3::ZERO), DVec3::Z);
        assert_eq!(
            surface.set_pose(m.positions.clone(), &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        );
        assert_eq!(surface.nearest_point(DVec3::ZERO), DVec3::Z);
        let mut invalid = moved;
        invalid[1] = DVec3::NAN;
        assert_eq!(surface.set_pose(invalid, &stop), Err(Failure::InvalidInput));
        assert_eq!(surface.nearest_point(DVec3::ZERO), DVec3::Z);
    }

    #[test]
    fn surface_validates_only_selected_faces_and_refit_checks_all_indices() {
        let stop = AtomicBool::new(false);
        let m = mesh(
            vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            vec![face([0, 1, 2]), face([3, 0, 1])],
        );
        assert!(matches!(
            Surface::build(&m, &stop),
            Err(Failure::InvalidInput)
        ));
        assert!(matches!(
            Surface::unsigned(&m, &stop),
            Err(Failure::InvalidInput)
        ));
        assert!(matches!(
            Surface::filtered(&m, &stop, |_| false),
            Err(Failure::EmptySurface)
        ));
        let mut selected = Surface::filtered(&m, &stop, |f| f.vertices[0].0 == 0).unwrap();
        assert_eq!(selected.nearest_point(DVec3::Z), DVec3::ZERO);
        let moved = m.positions.iter().map(|p| *p + DVec3::Z).collect();
        assert_eq!(selected.set_pose(moved, &stop), Err(Failure::InvalidInput));
        assert_eq!(selected.nearest_point(DVec3::Z), DVec3::ZERO);
    }

    #[test]
    fn infallible_queries_keep_the_projected_point_when_distance_overflows() {
        let m = mesh(vec![DVec3::ZERO, DVec3::X, DVec3::Y], vec![face([0, 1, 2])]);
        let surface = Surface::unsigned(&m, &AtomicBool::new(false)).unwrap();
        let p = DVec3::new(1e200, 0., 0.);
        assert_eq!(
            surface.nearest_batch(&[p], &mut [Hit::default()]),
            Err(Failure::InvalidInput)
        );
        let hit = surface.nearest(p);
        assert!(hit.distance.is_infinite() && hit.ambiguous);
        assert_eq!(hit.point, DVec3::X);
        assert_eq!(surface.nearest_point(p), DVec3::X);
    }

    #[test]
    fn pinned_fit_still_checks_the_mesh_and_prioritizes_cancellation() {
        let run = AtomicBool::new(false);
        let body = mesh(vec![DVec3::ZERO, DVec3::X, DVec3::Y], vec![face([0, 1, 2])]);
        let surface = Surface::unsigned(&body, &run).unwrap();
        let mut garment = mesh(body.positions.clone(), vec![face([0, 1, u32::MAX])]);
        let failure =
            |mesh: &Mesh, gap, stop: &AtomicBool| fit(&surface, mesh, gap, &[true; 3], stop).err();
        assert_eq!(failure(&garment, 0.003, &run), Some(Failure::InvalidInput));
        garment.faces.clear();
        assert_eq!(failure(&garment, 0.003, &run), Some(Failure::EmptySurface));
        assert_eq!(failure(&garment, -1.0, &run), Some(Failure::InvalidInput));
        assert_eq!(
            failure(&garment, -1.0, &AtomicBool::new(true)),
            Some(Failure::Cancelled)
        );
        garment.positions[2] = DVec3::NAN;
        assert_eq!(failure(&garment, 0.003, &run), Some(Failure::InvalidInput));
    }

    #[test]
    fn invalid_faces_cannot_contribute_edges_or_normals_in_diagnostics() {
        let m = mesh(
            vec![DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z],
            [[0, 1, 2], [3, 0, u32::MAX], [4, 3, 2], [1, 7, 3]]
                .map(face)
                .to_vec(),
        );
        let expected = [DVec3::Z, DVec3::Z, DVec3::Z, DVec3::ZERO];
        let mut discarded = [DVec3::NAN; 4];
        fallback_normals(&m.faces, &m.positions, &mut discarded);
        assert_eq!(discarded, expected);
        let mut output = vec![DVec3::NAN; 7];
        topology::diagnostic_normals(&m.positions, &m.faces, &mut output).unwrap();
        assert_eq!(output, expected);
        let diagnostic = topology::diagnostic_adjacency(&m.positions, &m.faces).unwrap();
        assert_eq!(diagnostic.degenerate, [FaceId(1), FaceId(2), FaceId(3)]);
        assert_eq!(diagnostic.open_edges, 3);
        assert_eq!(diagnostic.components, [vec![0, 1, 2], vec![3]]);
        assert_eq!(
            diagnostic.adjacent,
            [vec![1, 2], vec![0, 2], vec![1, 0], vec![]]
        );
        assert_eq!(normals(&m.faces, &m.positions), expected);
        let t = Topology::build(&m);
        assert_eq!(t.adjacent, [vec![1, 2], vec![0, 2], vec![1, 0], vec![]]);
        assert_eq!(t.components, [vec![0, 1, 2], vec![3]]);
        assert_eq!(t.degenerate, [FaceId(1), FaceId(2), FaceId(3)]);
        assert_eq!(t.open_edges, 3);
        assert_eq!(t.non_manifold_edges, 0);
        assert_eq!(t.inconsistent_edges, 0);
        let empty = mesh(Vec::new(), vec![face([0, 0, 0])]);
        assert!(normals(&empty.faces, &empty.positions).is_empty());
        assert_eq!(Topology::build(&empty).degenerate, [FaceId(0)]);
    }

    #[test]
    fn kernel_adapter_rejects_bad_indices_and_output_lengths() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let invalid = [face([0, 1, u32::MAX])];
        assert!(matches!(
            topology::normal_buffer(&points, &invalid, &mut vec![]),
            Err(topology::KernelError::Rejected)
        ));
        let mut out = [DVec3::ZERO; 3];
        assert!(matches!(
            topology::normals(&points, &invalid, &mut out),
            Err(topology::KernelError::Rejected)
        ));
        assert!(matches!(
            topology::normals(&points, &[], &mut out[..2]),
            Err(topology::KernelError::Rejected)
        ));
        assert!(matches!(
            topology::adjacency(&points, &invalid),
            Err(topology::KernelError::Rejected)
        ));
    }
}
