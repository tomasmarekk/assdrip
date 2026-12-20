//! Non-destructive checks in the current authoring pose.
use super::*;
use ad_domain::VertexId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Collapsed,
    NonManifold,
    Winding,
    Crossing,
    Overlap,
    FlatUv,
    Isolated,
    Branch,
    Opening,
    Island,
}
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub vertex: VertexId,
    pub first: Option<FaceId>,
    pub second: Option<FaceId>,
    pub count: usize,
}
#[derive(Default, Debug)]
pub struct Group {
    pub count: usize,
    pub sites: Vec<Site>,
}
#[derive(Default, Debug)]
pub struct Report {
    pub open_edges: usize,
    pub groups: BTreeMap<Kind, Group>,
    /// Canonical minimum set on each orientable component. A tie keeps its first face.
    pub reverse: Vec<FaceId>,
}
impl Report {
    pub fn count(&self, k: Kind) -> usize {
        self.groups.get(&k).map_or(0, |g| g.count)
    }
    fn add(&mut self, k: Kind, site: Site) {
        let group = self.groups.entry(k).or_default();
        group.count += 1;
        if group.sites.len() < 1024 {
            group.sites.push(site);
        }
    }
    fn faces(&mut self, mesh: &Mesh, k: Kind, i: FaceId, j: Option<FaceId>) {
        self.add(
            k,
            Site {
                vertex: mesh.faces[i.0 as usize].vertices[0],
                first: Some(i),
                second: j,
                count: 1,
            },
        );
    }
}
type Neighbors = Vec<Vec<(FaceId, bool)>>;
fn orient(adj: &Neighbors, stop: &AtomicBool) -> Result<Vec<FaceId>> {
    let mut flips = Vec::new();
    let mut seen = vec![None; adj.len()];
    for seed in 0..adj.len() {
        if seen[seed].is_some() {
            continue;
        }
        check(stop)?;
        seen[seed] = Some(false);
        let mut group = vec![seed];
        let mut cursor = 0;
        let mut reversed = 0;
        while cursor < group.len() {
            let i = group[cursor];
            let flip = seen[i].unwrap();
            reversed += usize::from(flip);
            cursor += 1;
            for &(j, same) in &adj[i] {
                let j = j.0 as usize;
                match seen[j] {
                    Some(previous) if previous != (flip ^ same) => return Ok(vec![]),
                    None => {
                        seen[j] = Some(flip ^ same);
                        group.push(j);
                    }
                    _ => {}
                }
            }
        }
        let invert = reversed * 2 > group.len();
        flips.extend(
            group
                .into_iter()
                .filter(|&i| seen[i] != Some(invert))
                .map(|i| FaceId(i as u32)),
        );
    }
    flips.sort_unstable();
    Ok(flips)
}

pub fn inspect(mesh: &Mesh, stop: &AtomicBool) -> Result<Report> {
    use Kind::*;
    check(stop)?;
    if mesh.faces.is_empty()
        || mesh.faces.len() > u32::MAX as usize
        || mesh.positions.len() > u32::MAX as usize
        || mesh.corners.len() != 3 * mesh.faces.len()
        || mesh.uv_sets > 4
        || mesh.positions.iter().any(|p| !p.is_finite())
        || mesh.faces.iter().any(|f| {
            f.vertices
                .iter()
                .any(|v| v.0 as usize >= mesh.positions.len())
        })
    {
        return Err(Failure::InvalidInput);
    }
    let mut report = Report::default();
    let mut links = vec![Vec::new(); mesh.positions.len()];
    let mut edges = Vec::with_capacity(mesh.corners.len());
    let mut used = vec![false; mesh.positions.len()];
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        let id = FaceId(i as u32);
        for v in f.vertices {
            used[v.0 as usize] = true;
        }
        if area_vector(triangle(f, &mesh.positions)).length_squared() < 1e-28 {
            report.faces(mesh, Collapsed, id, None);
            continue;
        }
        let [a, b, c] = [0, 1, 2].map(|j| mesh.corners[i * 3 + j].uv[0].as_dvec2());
        if !a.is_finite() || !b.is_finite() || !c.is_finite() {
            return Err(Failure::InvalidInput);
        }
        if mesh.uv_sets == 0 || (b - a).perp_dot(c - a).abs() < 1e-14 {
            report.faces(mesh, FlatUv, id, None);
        }
        let [a, b, c] = f.vertices;
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edges.push((u.min(v), u.max(v), id, u < v));
        }
    }
    edges.sort_unstable();
    check(stop)?;
    let mut adj: Neighbors = vec![Vec::new(); mesh.faces.len()];
    let mut boundary = BTreeMap::<VertexId, Vec<VertexId>>::new();
    for group in edges.chunk_by(|a, b| a.0 == b.0 && a.1 == b.1) {
        let (u, v, i, forward) = group[0];
        links[u.0 as usize].push(v.0 as usize);
        links[v.0 as usize].push(u.0 as usize);
        match group.len() {
            1 => {
                report.open_edges += 1;
                boundary.entry(u).or_default().push(v);
                boundary.entry(v).or_default().push(u);
            }
            2 => {
                let (_, _, j, other) = group[1];
                let same = forward == other;
                adj[i.0 as usize].push((j, same));
                adj[j.0 as usize].push((i, same));
                if same {
                    report.add(
                        Winding,
                        Site {
                            vertex: u,
                            first: Some(i),
                            second: Some(j),
                            count: 2,
                        },
                    );
                }
            }
            n => report.add(
                NonManifold,
                Site {
                    vertex: u,
                    first: Some(i),
                    second: Some(group[1].2),
                    count: n,
                },
            ),
        }
    }
    drop(edges);
    if report.count(Winding) > 0 && report.count(NonManifold) == 0 && report.count(Collapsed) == 0 {
        report.reverse = orient(&adj, stop)?;
    }
    drop(adj);
    for group in components(&links) {
        let seed = group[0];
        if group.len() > 1 || !used[seed] {
            report.add(
                if group.len() == 1 { Isolated } else { Island },
                Site {
                    vertex: VertexId(seed as u32),
                    first: None,
                    second: None,
                    count: group.len(),
                },
            );
        }
    }
    drop(links);
    let mut visited = BTreeSet::new();
    for &seed in boundary.keys() {
        if !visited.insert(seed) {
            continue;
        }
        let mut stack = vec![seed];
        let mut count = 0;
        let mut branch = None;
        while let Some(u) = stack.pop() {
            count += 1;
            if boundary[&u].len() != 2 {
                branch = Some(u);
            }
            for &v in &boundary[&u] {
                if visited.insert(v) {
                    stack.push(v);
                }
            }
        }
        report.add(
            if branch.is_some() { Branch } else { Opening },
            Site {
                vertex: branch.unwrap_or(seed),
                first: None,
                second: None,
                count,
            },
        );
    }
    drop(boundary);
    if report.count(Collapsed) < mesh.faces.len() {
        let surface = Surface::build(mesh, stop)?;
        surface.self_intersections(stop, |i, j, coplanar| {
            report.faces(mesh, if coplanar { Overlap } else { Crossing }, i, Some(j));
        })?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Skin};
    use glam::{Vec2, Vec3};
    fn mesh(positions: Vec<DVec3>, indices: &[[u32; 3]]) -> Mesh {
        let mut m = Mesh {
            positions,
            faces: vec![],
            corners: vec![],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        for f in indices {
            m.faces.push(Face {
                vertices: f.map(VertexId),
                slot: 0,
            });
            for uv in [Vec2::ZERO, Vec2::X, Vec2::Y] {
                m.corners.push(Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [uv; 4],
                });
            }
        }
        m
    }
    const O: DVec3 = DVec3::ZERO;
    const X: DVec3 = DVec3::X;
    const Y: DVec3 = DVec3::Y;
    const Z: DVec3 = DVec3::Z;
    #[test]
    fn replacing_a_crossing_with_a_different_pair_is_rejected() {
        let stop = AtomicBool::new(false);
        let m = mesh(
            vec![
                O,
                X,
                Y,
                0.2 * X + 0.2 * Y,
                0.3 * X + 0.2 * Y,
                0.2 * X + 0.3 * Y,
                2. * X,
                3. * X,
                2. * X + Y,
            ],
            &[[0, 1, 2], [3, 4, 5], [6, 7, 8]],
        );
        let mut guard = contact::SelfGuard::new(&m, &stop).unwrap();
        let mut rejected = [false; 9];
        assert_eq!(guard.initial(), 1);
        assert_eq!(
            guard
                .check_positions(&m.positions, &mut rejected, &stop)
                .unwrap(),
            1
        );
        assert_eq!(rejected, [false; 9]);
        let mut next = m.positions.clone();
        for p in &mut next[3..6] {
            *p += 2. * X;
        }
        assert_eq!(
            guard.check_positions(&next, &mut rejected, &stop).unwrap(),
            1
        );
        assert_eq!(&rejected[0..3], &[false; 3]);
        assert_eq!(&rejected[3..], &[true; 6]);
    }
    #[test]
    fn adjoining_faces_can_fold_over_without_being_flagged_at_a_normal_seam() {
        let stop = AtomicBool::new(false);
        let mut m = mesh(vec![O, X, Y, -Y], &[[0, 1, 2], [1, 0, 3]]);
        let orig = m.clone();
        let r = inspect(&m, &stop).unwrap();
        assert_eq!(r.count(Kind::Opening), 1);
        assert_eq!(r.count(Kind::Overlap), 0);
        assert_eq!(r.count(Kind::Winding), 0);
        assert_eq!(m, orig);
        m.positions[3] = Y * 0.25 + X * 0.1;
        let r = inspect(&m, &stop).unwrap();
        assert_eq!(r.count(Kind::Overlap), 1);
        assert_eq!(r.groups[&Kind::Overlap].sites[0].second, Some(FaceId(1)));
        assert_eq!(r.count(Kind::Crossing), 0);
        m.positions[3] = -Y;
        m.faces[1].vertices.swap(1, 2);
        let r = inspect(&m, &stop).unwrap();
        assert_eq!(r.count(Kind::Winding), 1);
        assert_eq!(r.reverse, [FaceId(1)]);
    }
    #[test]
    fn full_tree_matches_direct_pairs_and_malformed_inputs_are_rejected() {
        let stop = AtomicBool::new(false);
        let mut p = vec![];
        let mut f = vec![];
        for i in 0..15 {
            let at = X * (i as f64) * 3.;
            let j = p.len() as u32;
            p.extend(
                [
                    O,
                    X,
                    Y,
                    DVec3::new(0.4, -1., -1.),
                    DVec3::new(0.4, 2., -1.),
                    DVec3::new(0.4, 0., 1.),
                ]
                .map(|v| v + at),
            );
            f.extend([[j, j + 1, j + 2], [j + 3, j + 4, j + 5]]);
        }
        p.push(Z);
        let mut m = mesh(p, &f);
        let r = inspect(&m, &stop).unwrap();
        assert_eq!(r.count(Kind::Crossing), 15);
        assert_eq!(r.count(Kind::Opening), 30);
        assert_eq!(r.count(Kind::Isolated), 1);
        assert_eq!(r.count(Kind::Overlap), 0);
        let mut ids = r.groups[&Kind::Crossing]
            .sites
            .iter()
            .map(|s| s.first.unwrap().0)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, (0..30).step_by(2).collect::<Vec<_>>());
        m.positions[0] = X;
        assert_eq!(inspect(&m, &stop).unwrap().count(Kind::Collapsed), 1);
        m.positions[0] = DVec3::NAN;
        assert!(matches!(inspect(&m, &stop), Err(Failure::InvalidInput)));
        m.positions[0] = O;
        m.faces[0].vertices[0] = VertexId(999);
        assert!(matches!(inspect(&m, &stop), Err(Failure::InvalidInput)));
        assert!(matches!(
            inspect(&m, &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        ));
    }
}
