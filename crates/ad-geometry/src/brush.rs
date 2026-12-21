//! Pointer hits and geodesic falloff in the edited reference pose.
use super::{area_vector, normals, project, triangle};
use ad_domain::Face;
use glam::DVec3;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub face: usize,
    pub point: DVec3,
    pub normal: DVec3,
    pub depth: f64,
}

pub fn pick(faces: &[Face], points: &[DVec3], origin: DVec3, dir: DVec3) -> Option<Contact> {
    pick_visible(faces, points, origin, dir, |_| true)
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
    let dir = dir.try_normalize()?;
    let mut closest = f64::INFINITY;
    let mut result = None;
    for (face, f) in faces.iter().enumerate() {
        let [a, b, c] = triangle(f, points);
        let normal = (b - a).cross(c - a);
        let signed = normal.dot(dir);
        if signed.abs() <= 1e-14 {
            continue;
        }
        let depth = normal.dot(a - origin) / signed;
        if depth < 0. || depth >= closest {
            continue;
        }
        let point = origin + dir * depth;
        let inside = [(a, b), (b, c), (c, a)]
            .into_iter()
            .all(|(p, q)| (q - p).cross(point - p).dot(normal) >= -1e-10 * normal.length_squared());
        if inside && visible(face, point) {
            closest = depth;
            result = Some(Contact {
                face,
                point,
                normal: normal.normalize(),
                depth,
            });
        }
    }
    result
}
pub fn mirror(faces: &[Face], points: &[DVec3], hit: Contact, tolerance: f64) -> Option<Contact> {
    let flip = DVec3::new(-1., 1., 1.);
    let target = hit.point * flip;
    let mut closest = tolerance * tolerance;
    let mut found = None;
    for (face, f) in faces.iter().enumerate() {
        let tri = triangle(f, points);
        let n = area_vector(tri).normalize_or_zero();
        if n.dot(hit.normal * flip) < 0.4 {
            continue;
        }
        let w = project(tri, target);
        let point = tri[0] * w.x + tri[1] * w.y + tri[2] * w.z;
        let d2 = point.distance_squared(target);
        if d2 < closest {
            closest = d2;
            found = Some(Contact {
                face,
                point,
                normal: n,
                depth: hit.depth,
            });
        }
    }
    found
}

/// Some importers give each side of a UV seam separate point IDs. Connect
/// the brush across an exact shared edge only when the two triangles use it
/// in opposite directions. A single contact point, nearby cloth, duplicate
/// faces and edges with more than two incident faces are not a stitch.
/// This mapping never replaces mesh indices, UVs, weights or material slots.
pub fn sculpt_points(faces: &[Face], points: &[DVec3]) -> Vec<usize> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<_> = (0..points.len()).collect();
    let mut first = std::collections::HashMap::with_capacity(points.len());
    let mut duplicate = vec![false; points.len()];
    let mut position = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let key = p.to_array().map(|x| if x == 0. { 0 } else { x.to_bits() });
        let id = *first.entry(key).or_insert(i);
        position.push(id);
        if id != i {
            duplicate[id] = true;
        }
    }
    if first.len() == points.len() {
        return parent;
    }
    drop(first);
    let mut edges = Vec::new();
    for f in faces {
        let [a, b, c] = f.vertices.map(|i| i.0 as usize);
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
            let p = root(&mut parent, p);
            let q = root(&mut parent, q);
            parent[p.max(q)] = p.min(q);
        }
    }
    for i in 0..parent.len() {
        parent[i] = root(&mut parent, i);
    }
    parent
}

pub struct Patch {
    adjacent: Vec<Vec<usize>>,
    pub normals: Vec<DVec3>,
}
impl Patch {
    /// Only edges from the active part are present. UV splits do not add neighbors.
    pub fn neighbors(&self, index: usize) -> Option<&[usize]> {
        self.adjacent.get(index).map(Vec::as_slice)
    }

    pub fn new(faces: &[Face], points: &[DVec3]) -> Self {
        let mut adjacent = vec![vec![]; points.len()];
        for f in faces {
            let [a, b, c] = f.vertices.map(|i| i.0 as usize);
            for (p, q) in [(a, b), (b, c), (c, a)] {
                adjacent[p].push(q);
                adjacent[q].push(p);
            }
        }
        for list in &mut adjacent {
            list.sort_unstable();
            list.dedup();
        }
        Self {
            adjacent,
            normals: normals(faces, points),
        }
    }

    /// The heap contains only finite, non-negative distances. Their bit
    /// representations have the same ordering as their numeric values.
    pub fn footprint(
        &self,
        face: &Face,
        center: DVec3,
        points: &[DVec3],
        radius: f64,
    ) -> BTreeMap<usize, f64> {
        let mut out = BTreeMap::new();
        if radius <= 0. || !radius.is_finite() {
            return out;
        }
        let mut heap = BinaryHeap::new();
        for v in face.vertices {
            let i = v.0 as usize;
            let d = points[i].distance(center);
            if d < radius {
                heap.push(Reverse((d.to_bits(), i)));
            }
        }
        while let Some(Reverse((bits, i))) = heap.pop() {
            if out.contains_key(&i) {
                continue;
            }
            let d = f64::from_bits(bits);
            let t = d / radius;
            out.insert(i, (1. - t).powi(2) * (1. + 2. * t));
            for &j in &self.adjacent[i] {
                if !out.contains_key(&j) {
                    let next = d + points[i].distance(points[j]);
                    if next < radius {
                        heap.push(Reverse((next.to_bits(), j)));
                    }
                }
            }
        }
        out
    }

    /// Redistribute vertices along the tangent plane without rounding over a
    /// fold. Keep open borders and non-manifold joins in place. Bounding each
    /// displacement by a fifth of the shortest incident altitude also protects
    /// skinny triangles when all three corners move in the same stroke.
    pub fn relax(
        &self,
        faces: &[Face],
        points: &[DVec3],
        samples: &BTreeMap<usize, (f64, bool)>,
        frozen: &BTreeSet<usize>,
        strength: f64,
    ) -> Vec<DVec3> {
        let mut limit = vec![f64::INFINITY; points.len()];
        let mut counts = std::collections::HashMap::<(usize, usize), u32>::new();
        for f in faces {
            let [a, b, c] = f.vertices.map(|i| i.0 as usize);
            let max_edge = points[a]
                .distance_squared(points[b])
                .max(points[b].distance_squared(points[c]))
                .max(points[c].distance_squared(points[a]));
            let area = area_vector([points[a], points[b], points[c]]).length();
            let step = if max_edge > 0. {
                0.2 * area / max_edge.sqrt()
            } else {
                0.
            };
            for (p, q) in [(a, b), (b, c), (c, a)] {
                limit[p] = limit[p].min(step);
                *counts.entry((p.min(q), p.max(q))).or_default() += 1;
            }
        }
        for ((p, q), count) in counts {
            if count != 2 {
                limit[p] = 0.;
                limit[q] = 0.;
            }
        }
        let mut out = points.to_vec();
        for (&i, &(falloff, _)) in samples {
            let normal = self.normals[i];
            let edges = &self.adjacent[i];
            if frozen.contains(&i) || limit[i] == 0. || edges.is_empty() || normal == DVec3::ZERO {
                continue;
            }
            let average = edges.iter().map(|&j| points[j]).sum::<DVec3>() / edges.len() as f64;
            let shift = average - points[i];
            let tangent = shift - normal * shift.dot(normal);
            out[i] += tangent.clamp_length_max(limit[i]) * (strength * falloff).clamp(0., 1.);
        }
        out
    }

    pub fn sculpt(
        &self,
        points: &[DVec3],
        samples: &BTreeMap<usize, (f64, bool)>,
        frozen: &BTreeSet<usize>,
        tool: Shape,
    ) -> Vec<DVec3> {
        let mut changed = points.to_vec();
        for (&i, &(falloff, reflected)) in samples {
            if frozen.contains(&i) {
                continue;
            }
            let delta = match tool {
                Shape::Move(mut d) => {
                    if reflected {
                        d.x = -d.x;
                    }
                    d
                }
                Shape::Offset(distance) => self.normals[i] * distance,
                Shape::Smooth(strength) => {
                    let edges = &self.adjacent[i];
                    if edges.is_empty() {
                        continue;
                    }
                    let average =
                        edges.iter().map(|&j| points[j]).sum::<DVec3>() / edges.len() as f64;
                    strength * (average - points[i])
                }
            };
            changed[i] += delta * falloff;
        }
        changed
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
