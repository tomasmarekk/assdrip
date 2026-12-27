//! Pointer hits and geodesic falloff in the edited reference pose.
use super::normals;
pub use ad_domain::kernel::brush::Contact;
use ad_domain::{
    Face, FaceId,
    kernel::{
        brush::{Area, Graph, Query, Sample, Stamp, contacts},
        topology::KernelError,
    },
};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet};

fn ray(origin: DVec3, dir: DVec3) -> Option<Contact> {
    Some(Contact {
        face: 0,
        point: origin,
        normal: dir.try_normalize()?,
        depth: 0.,
    })
}

pub fn pick(faces: &[Face], points: &[DVec3], origin: DVec3, dir: DVec3) -> Option<Contact> {
    let mut batch = [ray(origin, dir)?];
    (contacts(faces, points, Query::Nearest, f64::INFINITY, &mut batch)? == 1).then_some(batch[0])
}

/// Nearest face and clamped barycentric coordinates for a persistent anchor.
pub fn pick_anchor(
    faces: &[Face],
    points: &[DVec3],
    origin: DVec3,
    dir: DVec3,
) -> Option<(FaceId, DVec3)> {
    ad_domain::kernel::brush::anchor(faces, points, ray(origin, dir)?)
}

pub fn pick_visible(
    faces: &[Face],
    points: &[DVec3],
    origin: DVec3,
    dir: DVec3,
    visible: impl Fn(usize) -> bool,
) -> Option<Contact> {
    pick_where(faces, points, origin, dir, |i, _| visible(i))
}
pub fn pick_where(
    faces: &[Face],
    points: &[DVec3],
    origin: DVec3,
    dir: DVec3,
    visible: impl Fn(usize, DVec3) -> bool,
) -> Option<Contact> {
    let ray = ray(origin, dir)?;
    let mut closest = f64::INFINITY;
    let mut result = None;
    let mut start = 0;
    // Keep callbacks in face order. Once a visible candidate shortens
    // the ray, discard every subsequent hit outside its new depth.
    let mut batch = [ray; 64];
    while start < faces.len() {
        batch[0] = ray;
        let n = contacts(
            &faces[start..],
            points,
            Query::Filtered,
            closest,
            &mut batch,
        )?;
        for mut hit in batch[..n].iter().copied() {
            hit.face += start;
            if hit.depth < closest && visible(hit.face, hit.point) {
                closest = hit.depth;
                result = Some(hit);
            }
        }
        if n < batch.len() {
            break;
        }
        start += batch[n - 1].face + 1;
    }
    result
}

pub fn mirror(faces: &[Face], points: &[DVec3], hit: Contact, tolerance: f64) -> Option<Contact> {
    let mut batch = [hit];
    (contacts(faces, points, Query::Mirror, tolerance, &mut batch)? == 1).then_some(batch[0])
}

// A real DLL failure still needs an independent answer for infallible
// inspection. Two flat arrays bound memory even for adversarial input.
fn first_scalar(points: &[DVec3]) -> Vec<usize> {
    let key = |i: usize| {
        points[i]
            .to_array()
            .map(|x| if x == 0. { 0 } else { x.to_bits() })
    };
    let mut order: Vec<_> = (0..points.len()).collect();
    order.sort_unstable_by_key(|&i| (key(i), i));
    let mut links = vec![0; points.len()];
    for group in order.chunk_by(|&a, &b| key(a) == key(b)) {
        for &i in group {
            links[i] = group[0];
        }
    }
    links
}

/// Infallible mesh inspection also accepts slices outside the kernel's range.
fn first(points: &[DVec3]) -> Vec<usize> {
    let stop = std::sync::atomic::AtomicBool::new(false);
    ad_domain::kernel::seams::index(points, &[], &stop).unwrap_or_else(|_| {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "Blood ad_seam_index failed, rebuilding the index in Rust"
        );
        first_scalar(points)
    })
}

/// Some importers give each side of a UV seam separate point IDs. Connect
/// the brush across an exact shared edge only when the two triangles use it
/// in opposite directions. A single contact point, nearby cloth, duplicate
/// faces and edges with more than two incident faces are not a stitch.
/// This mapping never replaces mesh indices, UVs, weights or material slots.
pub fn sculpt_points(faces: &[Face], points: &[DVec3]) -> Vec<usize> {
    point_groups(faces, points, true).1
}

/// Seams and sculpt groups share one exact-position index. Avoid building
/// the edge table for body streams, which have no sculpt handles.
pub fn point_groups(faces: &[Face], points: &[DVec3], sculpt: bool) -> (Vec<usize>, Vec<usize>) {
    use ad_domain::kernel::seams;
    if !sculpt {
        return (first(points), Vec::new());
    }
    match seams::inspect(faces, points, true) {
        Ok(groups) => groups,
        Err(error) => {
            super::report_fallback("ad_seam_index", error);
            let position = first(points);
            let mut parent = vec![0; points.len()];
            stitch_scalar(faces, &position, &mut parent);
            (position, parent)
        }
    }
}

// The public mesh inspection API is infallible. Never retain a partial
// grouping when allocation or execution in the kernel failed.
fn stitch_scalar(faces: &[Face], position: &[usize], parent: &mut [usize]) {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut duplicate = vec![false; position.len()];
    for (i, entry) in parent.iter_mut().enumerate() {
        *entry = i;
        if position[i] != i {
            duplicate[position[i]] = true;
        }
    }
    let mut edges = Vec::new();
    for f in faces {
        let [a, b, c] = f.vertices.map(|i| i.0 as usize);
        if a.max(b).max(c) >= position.len() {
            continue;
        }
        for (p, q, r) in [(a, b, c), (b, c, a), (c, a, b)] {
            let (x, y) = (position[p], position[q]);
            if x != y && (duplicate[x] || duplicate[y]) {
                edges.push(((x.min(y), x.max(y)), [p, q, position[r]]));
            }
        }
    }
    edges.sort_unstable_by_key(|row| row.0);
    for group in edges.chunk_by(|a, b| a.0 == b.0) {
        let [(_, [a, b, c]), (_, [x, y, z])] = group else {
            continue;
        };
        if position[*a] != position[*y] || c == z {
            continue;
        }
        for (p, q) in [(*a, *y), (*b, *x)] {
            let p = root(parent, p);
            let q = root(parent, q);
            parent[p.max(q)] = p.min(q);
        }
    }
    for i in 0..parent.len() {
        parent[i] = root(parent, i);
    }
}

use ad_domain::kernel::brush::stroke::Inspection as Edges;

pub struct Patch {
    edges: Edges,
    pub normals: Vec<DVec3>,
}

impl Patch {
    /// Only edges from the active part are present. UV splits do not add neighbors.
    pub fn neighbors(&self, index: usize) -> Option<&[usize]> {
        let (offsets, links) = self.adjacency();
        let &[start, end] = offsets.get(index..)?.first_chunk()?;
        links.get(start..end)
    }

    /// A damaged face blocks stamping. Its intact neighbours remain available
    /// for inspection and the public smoothing API.
    pub fn adjacency(&self) -> (&[usize], &[usize]) {
        match &self.edges {
            Edges::Panel(graph) => graph.adjacency(),
            Edges::Partial(offsets, links, _) => (offsets, links),
        }
    }

    pub fn new(faces: &[Face], points: &[DVec3]) -> Self {
        let edges = match Graph::inspect(faces, points.len()) {
            Ok(edges) => edges,
            Err(error) => {
                super::report_fallback("ad_stroke_apply", error);
                let mut adjacent = vec![vec![]; points.len()];
                for f in faces {
                    let [a, b, c] = f.vertices.map(|i| i.0 as usize);
                    if a >= points.len() || b >= points.len() || c >= points.len() {
                        continue;
                    }
                    for (p, q) in [(a, b), (b, c), (c, a)] {
                        adjacent[p].push(q);
                        adjacent[q].push(p);
                    }
                }
                let mut offsets = Vec::with_capacity(points.len() + 1);
                let mut links = Vec::new();
                offsets.push(0);
                for mut list in adjacent {
                    list.sort_unstable();
                    list.dedup();
                    links.extend(list);
                    offsets.push(links.len());
                }
                Edges::Partial(offsets, links, error)
            }
        };
        Self {
            edges,
            normals: normals(faces, points),
        }
    }

    /// Borrow the active panel's validated adjacency for a fabric edit.
    pub fn graph(&self) -> Result<&Graph, KernelError> {
        match &self.edges {
            Edges::Panel(graph) => Ok(graph),
            Edges::Partial(_, _, reason) => Err(*reason),
        }
    }

    // The map API keeps single-dab callers independent of the preview buffer.
    fn try_footprint(
        &self,
        face: &Face,
        center: DVec3,
        points: &[DVec3],
        radius: f64,
    ) -> Result<BTreeMap<usize, f64>, KernelError> {
        if !center.is_finite() || !radius.is_finite() {
            return Err(KernelError::Rejected);
        }
        let hit = Contact {
            point: center,
            ..Default::default()
        };
        let mut rows = Vec::new();
        self.graph()?.frame(
            (points, std::slice::from_ref(face)),
            &[],
            Area::new([Some(hit), None], radius, [0.; 4], false),
            Stamp::Mark,
            &[],
            &mut rows,
        )?;
        Ok(rows
            .into_iter()
            .map(|s| (s.vertex as usize, s.falloff))
            .collect())
    }

    /// Compatibility API for callers that only need a best-effort sample.
    pub fn footprint(
        &self,
        face: &Face,
        center: DVec3,
        points: &[DVec3],
        radius: f64,
    ) -> BTreeMap<usize, f64> {
        self.try_footprint(face, center, points, radius)
            .unwrap_or_default()
    }

    /// Redistribute vertices along the tangent plane without rounding over a
    /// fold. Keep open borders and non-manifold joins in place.
    pub fn relax(
        &self,
        faces: &[Face],
        points: &[DVec3],
        samples: &BTreeMap<usize, (f64, bool)>,
        frozen: &BTreeSet<usize>,
        strength: f64,
    ) -> Vec<DVec3> {
        self.apply(points, samples, frozen, Stamp::Relax(faces, strength))
            .unwrap_or_else(|_| points.to_vec())
    }

    pub fn sculpt(
        &self,
        points: &[DVec3],
        samples: &BTreeMap<usize, (f64, bool)>,
        frozen: &BTreeSet<usize>,
        tool: Shape,
    ) -> Vec<DVec3> {
        let stamp = match tool {
            Shape::Move(d) => Stamp::Move(d),
            Shape::Offset(distance) => Stamp::Offset(distance),
            Shape::Smooth(strength) => Stamp::Smooth(strength),
        };
        self.apply(points, samples, frozen, stamp)
            .unwrap_or_else(|_| points.to_vec())
    }

    // Only the original map API needs conversion. A live stroke already owns
    // sorted sample records, including the reflection and protection flags.
    fn apply(
        &self,
        points: &[DVec3],
        samples: &BTreeMap<usize, (f64, bool)>,
        frozen: &BTreeSet<usize>,
        stamp: Stamp<'_>,
    ) -> Result<Vec<DVec3>, KernelError> {
        let graph = self.graph()?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(samples.len().min(points.len()))
            .map_err(|_| KernelError::Capacity)?;
        for (&i, &(falloff, reflected)) in samples {
            if frozen.contains(&i) {
                continue;
            }
            if i >= points.len() {
                return Err(KernelError::Rejected);
            }
            rows.push(Sample {
                vertex: i as u32,
                reflected: reflected.into(),
                frozen: 0,
                falloff,
            });
        }
        graph
            .frame(
                (points, &[]),
                &self.normals,
                Area::default(),
                stamp,
                &[],
                &mut rows,
            )?
            .ok_or(KernelError::MalformedOutput)
    }
}
#[derive(Clone, Copy)]
pub enum Shape {
    Move(DVec3),
    Offset(f64),
    Smooth(f64),
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::VertexId;

    #[test]
    fn rejected_stamp_does_not_contaminate_the_next_footprint() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let f = Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        let mut bad = f.clone();
        bad.vertices[2] = VertexId(u32::MAX);
        let patch = Patch::new(std::slice::from_ref(&f), &points);
        let expected = BTreeMap::from([(0, 1.), (1, 0.5), (2, 0.5)]);
        for _ in 0..3 {
            assert_eq!(
                patch.try_footprint(&f, points[0], &points, 2.).unwrap(),
                expected
            );
            assert!(matches!(
                patch.try_footprint(&bad, points[0], &points, 2.),
                Err(KernelError::Rejected)
            ));
            assert!(
                patch
                    .try_footprint(&f, DVec3::Z, &points, 0.1)
                    .unwrap()
                    .is_empty()
            );
            assert!(patch.footprint(&bad, points[0], &points, 2.).is_empty());
            assert_eq!(patch.footprint(&f, points[0], &points, 2.), expected);
            assert_eq!(
                patch.footprint(&f, points[1], &points, 1.),
                BTreeMap::from([(1, 1.)])
            );
        }
        let samples = BTreeMap::from([(0, (1., false)), (usize::MAX, (1., false))]);
        assert!(matches!(
            patch.apply(&points, &samples, &BTreeSet::new(), Stamp::Move(DVec3::Y)),
            Err(KernelError::Rejected)
        ));
        assert!(matches!(
            patch.apply(
                &points,
                &BTreeMap::from([(0, (1., false))]),
                &BTreeSet::new(),
                Stamp::Relax(&[bad], 0.5)
            ),
            Err(KernelError::Rejected)
        ));
        assert_eq!(
            patch.sculpt(&points, &samples, &BTreeSet::new(), Shape::Move(DVec3::Y)),
            points
        );
    }

    #[test]
    fn scalar_recovery_keeps_the_first_exact_position_even_for_nonfinite_points() {
        let mut points = Vec::new();
        for i in 0..4101 {
            let x = match i % 1027 {
                0 => -0.,
                1 => 0.,
                2 => f64::from_bits(1),
                3 | 4 => f64::from_bits(0x7ff8000000000000 + (i % 1027)),
                j => j as f64,
            };
            points.push(DVec3::new(x, 0., 1.));
        }
        let mut table = std::collections::HashMap::new();
        let expected = points
            .iter()
            .enumerate()
            .map(|(i, point)| {
                let key = point
                    .to_array()
                    .map(|x| if x == 0. { 0 } else { x.to_bits() });
                *table.entry(key).or_insert(i)
            })
            .collect::<Vec<_>>();
        assert_eq!(first_scalar(&points), expected);
        assert!(first_scalar(&[]).is_empty());
    }

    #[test]
    fn stitch_only_unambiguous_reverse_edges() {
        let p = [
            DVec3::ZERO,
            DVec3::X,
            DVec3::Y,
            DVec3::Y,
            DVec3::X,
            DVec3::ONE,
            DVec3::ZERO,
        ];
        let face = |v: [u32; 3]| Face {
            vertices: v.map(VertexId),
            slot: 0,
        };
        let a = face([0, 1, 2]);
        let b = face([3, 4, 5]);
        assert_eq!(
            sculpt_points(&[a.clone(), b.clone()], &p),
            [0, 1, 2, 2, 1, 5, 6]
        );
        for other in [[4, 3, 5], [3, 4, 6], [3, 5, 6]] {
            let mut adjacent = p;
            if other == [3, 5, 6] {
                adjacent[6] = DVec3::Z;
            }
            assert_eq!(
                sculpt_points(&[a.clone(), face(other)], &adjacent),
                [0, 1, 2, 3, 4, 5, 6]
            );
        }
        assert_eq!(
            sculpt_points(&[a, b, face([3, 4, 6])], &p),
            [0, 1, 2, 3, 4, 5, 6]
        );
    }

    #[test]
    fn emergency_neighbors_keep_sorted_unique_self_edges_and_skip_invalid_faces() {
        let p = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z];
        let faces = [[0, 2, 1], [0, 0, 1], [0, 3, u32::MAX]].map(|ids| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        let panel = Patch::new(&faces[..2], &p);
        assert!(panel.graph().is_ok());
        assert!(matches!(
            Graph::new(&faces, p.len()),
            Err(KernelError::Rejected)
        ));
        let Edges::Partial(offsets, links, KernelError::Rejected) =
            Graph::inspect(&faces, p.len()).unwrap()
        else {
            panic!("a damaged face must prevent stamping");
        };
        assert_eq!((offsets.as_slice(), links.as_slice()), panel.adjacency());
        let patch = Patch::new(&faces, &p);
        assert!(matches!(patch.graph(), Err(KernelError::Rejected)));
        assert_eq!(patch.neighbors(0), Some([0, 1, 2].as_slice()));
        assert_eq!(patch.neighbors(3), Some([].as_slice()));
        assert_eq!(patch.adjacency(), panel.adjacency());
        for i in 0..=p.len() {
            assert_eq!(patch.neighbors(i), panel.neighbors(i));
        }
    }

    #[test]
    fn rejected_seam_pass_rebuilds_every_group_even_after_partial_writes() {
        let p = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::X, DVec3::Z];
        let faces = [[0, 1, 2], [3, 0, 4], [0, 1, u32::MAX]].map(|ids| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        use ad_domain::kernel::seams;
        assert!(matches!(
            seams::panel(&faces, &p),
            Err(KernelError::Rejected)
        ));
        let inspected = seams::inspect(&faces, &p, true).unwrap();
        let (position, groups) = point_groups(&faces, &p, true);
        assert_eq!(inspected, (position.clone(), groups.clone()));
        assert_eq!(position, [0, 1, 2, 1, 4]);
        assert_eq!(groups, position);
        let mut partial = [usize::MAX; 5];
        stitch_scalar(&faces, &position, &mut partial);
        assert_eq!(partial, [0, 1, 2, 1, 4]);
    }

    #[test]
    fn relax_preserves_raised_fold_and_open_edges() {
        let points = [
            [0.24, 0., 0.45],
            [-1., -1., 0.],
            [1., -1., 0.],
            [1., 1., 0.],
            [-1., 1., 0.],
        ]
        .map(DVec3::from_array);
        let faces = [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 1]].map(|ids| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        let patch = Patch::new(&faces, &points);
        let samples = (0..5).map(|id| (id, (1., false))).collect();
        let out = patch.relax(&faces, &points, &samples, &BTreeSet::new(), 1.);
        assert_eq!(points[1..], out[1..]);
        assert!((0.05..0.08).contains(&out[0].x));
        assert_eq!(out[0].z, points[0].z);
        assert_eq!(
            patch.relax(&faces, &points, &samples, &BTreeSet::from([0]), 1.),
            points
        );
        let half = patch.relax(&faces, &points, &samples, &BTreeSet::new(), 0.5);
        assert!(half[0].distance((points[0] + out[0]) * 0.5) < 1e-10);
        let mut overlapping = faces.to_vec();
        overlapping.push(faces[0].clone());
        let joined = Patch::new(&overlapping, &points);
        assert_eq!(
            joined.relax(&overlapping, &points, &samples, &BTreeSet::new(), 1.),
            points
        );
    }
    #[test]
    fn front_sheet_only_with_mirror_and_mask() {
        let front = [
            DVec3::new(0.1, 0., 0.),
            DVec3::new(0.11, 0., 0.),
            DVec3::new(0.1, 0.04, 0.),
        ];
        let mut points = front.to_vec();
        points.extend(front.map(|p| p - DVec3::Z * 0.0001));
        points.extend(front.map(|p| DVec3::new(-p.x, p.y, p.z)));
        let faces = [[0, 1, 2], [3, 4, 5], [6, 8, 7]].map(|ids| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        let hit = pick(&faces, &points, front[0] + DVec3::Z, -DVec3::Z).unwrap();
        assert_eq!(hit.face, 0);
        let other = mirror(&faces, &points, hit, 0.02).unwrap();
        assert_eq!(other.face, 2);
        let patch = Patch::new(&faces, &points);
        let weights = patch.footprint(&faces[0], hit.point, &points, 0.020);
        assert_eq!(weights.len(), 2);
        assert!((weights[&1] - 0.5).abs() < 1e-10);
        let mut samples = weights
            .into_iter()
            .map(|(i, w)| (i, (w, false)))
            .collect::<BTreeMap<_, _>>();
        samples.insert(6, (1., true));
        let frozen = [1].into();
        for tool in [
            Shape::Move(DVec3::X * 0.002),
            Shape::Offset(0.003),
            Shape::Offset(-0.002),
            Shape::Smooth(0.1),
        ] {
            let out = patch.sculpt(&points, &samples, &frozen, tool);
            assert_eq!(points[1..6], out[1..6]);
            assert_eq!(points[7..], out[7..]);
            assert_ne!(points[0], out[0]);
            assert!((out[0].x + out[6].x).abs() < 1e-10);
            assert!((out[0].z - out[6].z).abs() < 1e-10);
        }
    }
}
