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
