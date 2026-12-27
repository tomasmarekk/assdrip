//! Standalone inspection for callers that require an infallible answer.
//! The desktop uses checked batch queries and never links this recovery path.
use super::{Face, FaceId, Hit, Mesh, Surface, SurfaceHit, triangle};
use ad_domain::kernel::topology;
use glam::DVec3;
use std::collections::HashMap;

pub fn area_vector([a, b, c]: [DVec3; 3]) -> DVec3 {
    (b - a).cross(c - a)
}

impl Hit {
    pub fn gap(&self, p: DVec3) -> Option<f64> {
        if self.ambiguous {
            return None;
        }
        let d = self.normal.dot(p - self.point);
        if self.distance > 1e-8 && d.abs() < self.distance * 0.5 {
            None
        } else {
            Some(d)
        }
    }
}

// Infallible compatibility calls alone need a scalar recovery path when
// the runtime cannot run, returns unusable data or exceeds CSR capacity.
// Invalid faces are ordinary diagnostic input handled in Blood.
pub(super) fn report_fallback(kernel: &str, error: topology::KernelError) {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "Blood {kernel} failed ({error:?}), using Rust fallback"
    );
}

pub fn normals(faces: &[Face], points: &[DVec3]) -> Vec<DVec3> {
    let mut n = Vec::new();
    if let Err(error) = topology::diagnostic_normals(points, faces, &mut n) {
        report_fallback("ad_vertex_normals", error);
        fallback_normals(faces, points, &mut n);
    }
    n
}

// A rejected mesh may contain an out-of-range index. Keep the identity of
// every usable face and isolate invalid records from both scalar paths.
fn checked_triangle(face: &Face, points: &[DVec3]) -> Option<[DVec3; 3]> {
    let [a, b, c] = face.vertices;
    Some([
        *points.get(a.0 as usize)?,
        *points.get(b.0 as usize)?,
        *points.get(c.0 as usize)?,
    ])
}

pub(super) fn fallback_normals(faces: &[Face], points: &[DVec3], n: &mut [DVec3]) {
    n.fill(DVec3::ZERO);
    for f in faces {
        let Some(tri) = checked_triangle(f, points) else {
            continue;
        };
        let cross = area_vector(tri);
        for id in f.vertices {
            n[id.0 as usize] += cross;
        }
    }
    for normal in n {
        *normal = normal.normalize_or_zero();
    }
}

#[derive(Default, Debug)]
pub struct Topology {
    pub adjacent: Vec<Vec<usize>>,
    pub components: Vec<Vec<usize>>,
    pub open_edges: usize,
    pub inconsistent_edges: usize,
    pub non_manifold_edges: usize,
    pub degenerate: Vec<FaceId>,
}
impl Topology {
    pub fn build(mesh: &Mesh) -> Self {
        match topology::diagnostic_adjacency(&mesh.positions, &mesh.faces) {
            Ok(data) => Self {
                adjacent: data.adjacent,
                open_edges: data.open_edges,
                inconsistent_edges: data.inconsistent_edges,
                non_manifold_edges: data.non_manifold_edges,
                degenerate: data.degenerate,
                components: data.components,
            },
            Err(error) => {
                report_fallback("ad_mesh_topology", error);
                Self::fallback(mesh)
            }
        }
    }

    pub(super) fn fallback(mesh: &Mesh) -> Self {
        let mut t = Self {
            adjacent: vec![vec![]; mesh.positions.len()],
            ..Default::default()
        };
        let mut edges = HashMap::<(usize, usize), (usize, i32)>::new();
        for (i, f) in mesh.faces.iter().enumerate() {
            let Some(tri) = checked_triangle(f, &mesh.positions) else {
                t.degenerate.push(FaceId(i as u32));
                continue;
            };
            if area_vector(tri).length_squared() < 1e-28 {
                t.degenerate.push(FaceId(i as u32));
            }
            let [a, b, c] = f.vertices.map(|v| v.0 as usize);
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if p == q {
                    continue;
                }
                let (count, orientation) = edges.entry((p.min(q), p.max(q))).or_default();
                if *count == 0 {
                    t.adjacent[p].push(q);
                    t.adjacent[q].push(p);
                }
                *count += 1;
                *orientation += if p < q { 1 } else { -1 };
            }
        }
        for (count, orientation) in edges.values() {
            match count {
                1 => t.open_edges += 1,
                2 if *orientation != 0 => t.inconsistent_edges += 1,
                2 => (),
                _ => t.non_manifold_edges += 1,
            }
        }
        t.components = components(&t.adjacent);
        t
    }
}
pub fn components(graph: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut seen = vec![false; graph.len()];
    let mut result = vec![];
    for seed in 0..graph.len() {
        if seen[seed] {
            continue;
        }
        seen[seed] = true;
        let mut group = vec![seed];
        let mut cursor = 0;
        while cursor < group.len() {
            for &n in &graph[group[cursor]] {
                if !seen[n] {
                    group.push(n);
                    seen[n] = true;
                }
            }
            cursor += 1;
        }
        result.push(group);
    }
    result
}

/// Orthogonal projection onto a triangle, clamped to its Voronoi regions.
/// Degenerate triangles have already been excluded from the index.
pub fn project([a, b, c]: [DVec3; 3], p: DVec3) -> DVec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0. && d2 <= 0. {
        return DVec3::X;
    }
    let (d3, d4) = (ab.dot(p - b), ac.dot(p - b));
    if d3 >= 0. && d4 <= d3 {
        return DVec3::Y;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0. && d1 >= 0. && d3 <= 0. {
        return DVec3::X.lerp(DVec3::Y, d1 / (d1 - d3));
    }
    let (d5, d6) = (ab.dot(p - c), ac.dot(p - c));
    if d6 >= 0. && d5 <= d6 {
        return DVec3::Z;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0. && d2 >= 0. && d6 <= 0. {
        return DVec3::X.lerp(DVec3::Z, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0. && d4 >= d3 && d5 >= d6 {
        return DVec3::Y.lerp(DVec3::Z, (d4 - d3) / (d4 - d3 + d5 - d6));
    }
    DVec3::new(va, vb, vc) / (va + vb + vc)
}

impl Surface<'_> {
    pub fn nearest(&self, p: DVec3) -> Hit {
        self.query_one::<true>(p)
    }

    /// Same closest point and tie break as nearest, without evaluating
    /// normals or the reliability of a signed contact.
    pub fn nearest_point(&self, p: DVec3) -> DVec3 {
        self.query_one::<false>(p).point
    }

    fn query_one<const ORIENT: bool>(&self, p: DVec3) -> Hit {
        let mut result = [SurfaceHit::default()];
        if self.query_index().query(&[p], ORIENT, &mut result) {
            return result[0].into();
        }
        // The scalar viewport API is infallible. Never consume a partial
        // result after a trap. Batched authoring operations return an error.
        let mut best = None;
        self.visit::<ORIENT>(0, p, &mut best);
        best.expect("Nonempty surface")
    }
    fn visit<const ORIENT: bool>(&self, node: usize, p: DVec3, best: &mut Option<Hit>) {
        let n = &self.nodes[node];
        if best
            .as_ref()
            .is_some_and(|b| n.distance_squared(p) > (b.distance + 1e-7).powi(2))
        {
            return;
        }
        if let Some((l, r)) = n.children() {
            let left_first = self.nodes[l].distance_squared(p) <= self.nodes[r].distance_squared(p);
            let (a, b) = if left_first { (l, r) } else { (r, l) };
            self.visit::<ORIENT>(a, p, best);
            self.visit::<ORIENT>(b, p, best);
            return;
        }
        for &i in &self.order[n.range()] {
            let t = triangle(&self.mesh.faces[i], &self.points);
            let bary = project(t, p);
            let point = t[0] * bary.x + t[1] * bary.y + t[2] * bary.z;
            let distance = point.distance(p);
            if best.is_some_and(|h| distance > h.distance + 1e-7) {
                continue;
            }
            if !ORIENT {
                let face = FaceId(i as u32);
                if best.is_none_or(|h| {
                    distance < h.distance || (distance == h.distance && i < h.face.0 as usize)
                }) {
                    *best = Some(Hit {
                        face,
                        distance,
                        point,
                        bary,
                        normal: DVec3::ZERO,
                        ambiguous: true,
                    });
                }
                continue;
            }
            let mut normal = area_vector(t).normalize();
            if self.flags[i] & 8 != 0 {
                normal = -normal;
            }
            let mut ambiguous = self.flags[i] & 16 != 0
                || (0..3).any(|k| bary[k] < 1e-8 && self.flags[i] & (1 << k) != 0);
            if let Some(h) = best {
                let conflict = (distance - h.distance).abs() <= 1e-7 && normal.dot(h.normal) < 0.;
                if distance > h.distance || (distance == h.distance && h.face.0 < i as u32) {
                    h.ambiguous |= conflict;
                    continue;
                }
                ambiguous |= conflict;
            }
            *best = Some(Hit {
                face: FaceId(i as u32),
                bary,
                point,
                normal,
                distance,
                ambiguous,
            });
        }
    }
}
