//! Double precision spatial queries and authoring in metres.
pub mod align;
pub mod brush;
pub mod contact;
pub mod coverage;
pub mod diagnosis;
pub mod resize;
mod solve;
use ad_domain::{Face, FaceId, Mesh};
use glam::DVec3;
pub use solve::*;
use std::{
    borrow::Cow,
    collections::HashMap,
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
pub fn area_vector([a, b, c]: [DVec3; 3]) -> DVec3 {
    (b - a).cross(c - a)
}
pub fn normals(faces: &[Face], points: &[DVec3]) -> Vec<DVec3> {
    let mut n = vec![DVec3::ZERO; points.len()];
    for f in faces {
        let cross = area_vector(triangle(f, points));
        for id in f.vertices {
            n[id.0 as usize] += cross;
        }
    }
    n.into_iter().map(DVec3::normalize_or_zero).collect()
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
        let mut t = Self {
            adjacent: vec![vec![]; mesh.positions.len()],
            ..Default::default()
        };
        let mut edges = HashMap::<(usize, usize), (usize, i32)>::new();
        for (i, f) in mesh.faces.iter().enumerate() {
            if area_vector(triangle(f, &mesh.positions)).length_squared() < 1e-28 {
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

#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub face: FaceId,
    pub bary: DVec3,
    pub point: DVec3,
    pub normal: DVec3,
    pub distance: f64,
    pub ambiguous: bool,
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

#[derive(Clone)]
struct Node {
    low: DVec3,
    high: DVec3,
    children: Option<(usize, usize)>,
    range: std::ops::Range<usize>,
}
impl Node {
    fn distance_squared(&self, p: DVec3) -> f64 {
        p.distance_squared(p.clamp(self.low, self.high))
    }
}
pub struct Surface<'a> {
    mesh: &'a Mesh,
    points: Cow<'a, [DVec3]>,
    order: Cow<'a, [usize]>,
    nodes: Cow<'a, [Node]>,
    boundary: Cow<'a, [[bool; 3]]>,
}

/// Keep one immutable mesh and its search tree together between queries.
/// A view borrows the exact same mesh, including its bind normals. No geometry
/// is copied and no index can be attached to a different character.
pub struct StaticSurface<T> {
    owner: Arc<T>,
    mesh: fn(&T) -> &Mesh,
    order: Vec<usize>,
    nodes: Vec<Node>,
    boundary: Vec<[bool; 3]>,
}
impl<T> StaticSurface<T> {
    pub fn build(owner: Arc<T>, mesh: fn(&T) -> &Mesh, stop: &AtomicBool) -> Result<Self> {
        let surface = Surface::build(mesh(&owner), stop)?;
        Ok(Self {
            order: surface.order.into_owned(),
            nodes: surface.nodes.into_owned(),
            boundary: surface.boundary.into_owned(),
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
            boundary: Cow::Borrowed(&self.boundary),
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
        Self::index(mesh, stop, include, true)
    }

    /// Build a contact obstacle when no signed distances are needed.
    /// Skip the oriented edge table. Mark every hit ambiguous so a caller
    /// cannot accidentally treat open cloth as a closed body.
    pub fn unsigned(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        Self::index(mesh, stop, |_| true, false)
    }

    fn index(
        mesh: &'a Mesh,
        stop: &AtomicBool,
        include: impl Fn(&Face) -> bool,
        signed: bool,
    ) -> Result<Self> {
        check(stop)?;
        let mut order = Vec::with_capacity(mesh.faces.len());
        let mut edges = HashMap::new();
        for (i, f) in mesh.faces.iter().enumerate() {
            if i % 1024 == 0 {
                check(stop)?;
            }
            if !include(f) || area_vector(triangle(f, &mesh.positions)).length_squared() < 1e-28 {
                continue;
            }
            order.push(i);
            if !signed {
                continue;
            }
            let [a, b, c] = f.vertices;
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let entry = edges.entry((p.min(q), p.max(q))).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += if p < q { 1 } else { -1 };
            }
        }
        if order.is_empty() {
            return Err(Failure::EmptySurface);
        }
        let boundary = if !signed {
            vec![]
        } else {
            mesh.faces
                .iter()
                .map(|f| {
                    let [a, b, c] = f.vertices;
                    [(b, c), (c, a), (a, b)]
                        .map(|(p, q)| edges.get(&(p.min(q), p.max(q))) != Some(&(2, 0)))
                })
                .collect()
        };
        let mut s = Self {
            mesh,
            points: Cow::Borrowed(&mesh.positions),
            order: Cow::Owned(order),
            boundary: Cow::Owned(boundary),
            nodes: Cow::Owned(vec![]),
        };
        s.partition(0..s.order.len(), stop)?;
        Ok(s)
    }
    fn partition(&mut self, range: std::ops::Range<usize>, stop: &AtomicBool) -> Result<usize> {
        check(stop)?;
        let mut low = DVec3::splat(f64::INFINITY);
        let mut high = -low;
        let mesh = self.mesh;
        let tri = |i: usize| triangle(&mesh.faces[i], &mesh.positions);
        for &id in &self.order[range.clone()] {
            for p in tri(id) {
                low = low.min(p);
                high = high.max(p);
            }
        }
        let index = self.nodes.len();
        self.nodes.to_mut().push(Node {
            low,
            high,
            children: None,
            range: range.clone(),
        });
        if range.len() > 8 {
            let axis = (high - low).max_position();
            let key = |i| {
                let [a, b, c] = tri(i);
                a[axis] + b[axis] + c[axis]
            };
            let mid = range.len() / 2;
            self.order.to_mut()[range.clone()]
                .select_nth_unstable_by(mid, |&a, &b| key(a).total_cmp(&key(b)).then(a.cmp(&b)));
            let split = range.start + mid;
            let l = self.partition(range.start..split, stop)?;
            let r = self.partition(split..range.end, stop)?;
            self.nodes.to_mut()[index].children = Some((l, r));
        }
        Ok(index)
    }
    pub fn nearest(&self, p: DVec3) -> Hit {
        let mut best = None;
        self.visit::<true>(0, p, &mut best);
        best.expect("Nonempty surface")
    }

    /// Same closest point and tie break as nearest, without evaluating
    /// normals or the reliability of a signed contact.
    pub fn nearest_point(&self, p: DVec3) -> DVec3 {
        let mut best = None;
        self.visit::<false>(0, p, &mut best);
        best.expect("Nonempty surface").point
    }
    fn visit<const ORIENT: bool>(&self, node: usize, p: DVec3, best: &mut Option<Hit>) {
        let n = &self.nodes[node];
        if best
            .as_ref()
            .is_some_and(|b| n.distance_squared(p) > (b.distance + 1e-7).powi(2))
        {
            return;
        }
        if let Some((l, r)) = n.children {
            let left_first = self.nodes[l].distance_squared(p) <= self.nodes[r].distance_squared(p);
            let (a, b) = if left_first { (l, r) } else { (r, l) };
            self.visit::<ORIENT>(a, p, best);
            self.visit::<ORIENT>(b, p, best);
            return;
        }
        for &i in &self.order[n.range.clone()] {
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
            let reference = self.mesh.corners[3 * i..3 * i + 3]
                .iter()
                .map(|c| c.normal.as_dvec3())
                .sum::<DVec3>();
            // Corner normals belong to the bind pose. Orient against the same
            // winding there, including after a rotation through 90 degrees.
            let bind = triangle(&self.mesh.faces[i], &self.mesh.positions);
            if area_vector(bind).dot(reference) < 0. {
                normal = -normal;
            }
            let mut ambiguous =
                self.boundary.is_empty() || (0..3).any(|k| bary[k] < 1e-8 && self.boundary[i][k]);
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
