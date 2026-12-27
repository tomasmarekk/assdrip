//! Non-destructive checks in the current authoring pose.
use super::*;
use ad_domain::{
    VertexId,
    kernel::diagnosis::{self as kernel, EdgeIssue, Findings},
};
use std::collections::BTreeMap;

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
    fn collect(&mut self, kinds: &[Kind], counts: &[usize], examples: &[EdgeIssue]) {
        let site = |row: &EdgeIssue| Site {
            vertex: row.vertex,
            first: (row.first.0 != u32::MAX).then_some(row.first),
            second: (row.second.0 != u32::MAX).then_some(row.second),
            count: row.count as usize,
        };
        for ((&kind, &count), rows) in kinds.iter().zip(counts).zip(examples.chunks_exact(1024)) {
            if count > 0 {
                let sites = rows.iter().take(count).map(site).collect();
                self.groups.insert(kind, Group { count, sites });
            }
        }
    }
    fn crossing(&mut self, mesh: &Mesh, i: FaceId, j: FaceId, coplanar: bool) {
        let kind = if coplanar {
            Kind::Overlap
        } else {
            Kind::Crossing
        };
        let group = self.groups.entry(kind).or_default();
        group.count += 1;
        if group.sites.len() < 1024 {
            group.sites.push(Site {
                vertex: mesh.faces[i.0 as usize].vertices[0],
                first: Some(i),
                second: Some(j),
                count: 1,
            });
        }
    }
}

pub fn inspect(mesh: &Mesh, stop: &AtomicBool) -> Result<Report> {
    use Kind::*;
    let mut report = Report::default();
    let scan = kernel::inspect(mesh, stop, |batch| match batch {
        Findings::Faces(counts, sites) => report.collect(&[Collapsed, FlatUv], counts, sites),
        Findings::Edges(counts, sites, repair) => {
            report.open_edges = counts[3];
            report.collect(&[Winding, NonManifold], counts, sites);
            report.reverse = repair;
        }
        Findings::Graph(counts, sites) => {
            report.collect(&[Island, Isolated, Opening, Branch], counts, sites)
        }
    })?;
    if scan {
        let surface = Surface::build(mesh, stop)?;
        surface.self_intersections(stop, |i, j, coplanar| {
            report.crossing(mesh, i, j, coplanar);
        })?;
    }
    check(stop)?;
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
    fn only_a_nondegenerate_surface_needs_pair_testing_after_connectivity() {
        for (c, expected) in [(2. * X, false), (Y, true)] {
            let m = mesh(vec![O, X, c, Z], &[[0, 1, 2]]);
            let mut graphs = 0;
            let scan = kernel::inspect(&m, &AtomicBool::new(false), |batch| {
                if let Findings::Graph(counts, sites) = batch {
                    graphs += 1;
                    assert_eq!(counts[1], 1);
                    let vertex = sites[1024];
                    assert_eq!(vertex.vertex, VertexId(3));
                    assert_eq!([vertex.first, vertex.second], [FaceId(u32::MAX); 2]);
                }
            })
            .unwrap();
            assert_eq!(graphs, 1);
            assert_eq!(scan, expected);
            let summary = inspect(&m, &AtomicBool::new(false)).unwrap();
            let site = summary.groups[&Kind::Isolated].sites[0];
            assert_eq!((site.first, site.second), (None, None));
        }
    }

    #[test]
    fn collapsed_faces_keep_counts_but_cap_sites_and_ignore_bad_uvs() {
        let mut m = mesh(vec![O, X, 2. * X, Y], &[[0, 1, 2]; 1025]);
        m.corners[3 * 1024].uv[0] = Vec2::NAN;
        let report = inspect(&m, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.count(Kind::Collapsed), 1025);
        let sites = &report.groups[&Kind::Collapsed].sites;
        assert_eq!(sites.len(), 1024);
        assert_eq!(sites[1023].first, Some(FaceId(1023)));
        assert_eq!(report.count(Kind::Isolated), 1);
        assert_eq!(report.groups[&Kind::Isolated].sites[0].vertex, VertexId(3));
        m.faces[1024].vertices[2] = VertexId(3);
        assert!(matches!(
            inspect(&m, &AtomicBool::new(false)),
            Err(Failure::InvalidInput)
        ));
    }

    #[test]
    fn only_a_complete_ordered_inspection_can_produce_a_graph() {
        let mut m = mesh(vec![O, X, Y], &[[0, 1, 2]; 1025]);
        for limit in 0..=3 {
            let stop = AtomicBool::new(limit == 0);
            let mut stages = Vec::new();
            let result = kernel::inspect(&m, &stop, |batch| {
                stages.push(match batch {
                    Findings::Faces(..) => 1,
                    Findings::Edges(..) => 2,
                    Findings::Graph(..) => 3,
                });
                stop.store(stages.len() == limit, Ordering::Relaxed);
            });
            assert_eq!(result, Err(ad_domain::kernel::GeometryError::Cancelled));
            assert_eq!(stages, &[1, 2, 3][..limit]);
        }
        let stop = AtomicBool::new(false);
        assert!(kernel::inspect(&m, &stop, |_| {}).unwrap());
        // A bad UV beyond the old 1024-face boundary cannot be skipped.
        m.corners[3 * 1024].uv[0] = Vec2::NAN;
        for _ in 0..2 {
            assert_eq!(
                kernel::inspect(&m, &stop, |_| panic!("incomplete report")),
                Err(ad_domain::kernel::GeometryError::Invalid)
            );
        }
        m.faces.clear();
        m.corners.clear();
        assert!(kernel::inspect(&m, &stop, |_| panic!("empty inspection")).is_err());
    }

    #[test]
    fn late_winding_contradiction_discards_earlier_repair_suggestions() {
        let stop = AtomicBool::new(false);
        let mut points = vec![O, X, Y, -Y];
        let mut faces = vec![[0, 1, 2], [0, 1, 3]];
        for i in 2..1024 {
            let at = X * (i as f64 * 2.);
            let id = points.len() as u32;
            points.extend([at, at + X, at + Y]);
            faces.push([id, id + 1, id + 2]);
        }
        let m = mesh(points.clone(), &faces);
        assert_eq!(inspect(&m, &stop).unwrap().reverse, [FaceId(1)]);
        // The last two columns join in reverse to form a Möbius strip.
        let id = points.len() as u32;
        points.extend([O, X, Y, X + Y, Z, Z + X].map(|p| p + 4096. * X));
        faces.extend(
            [
                [0, 1, 2],
                [2, 1, 3],
                [2, 3, 4],
                [4, 3, 5],
                [4, 5, 1],
                [1, 5, 0],
            ]
            .map(|f| f.map(|v| id + v)),
        );
        let m = mesh(points, &faces);
        let mut edge_reports = 0;
        assert!(
            kernel::inspect(&m, &stop, |batch| {
                if let Findings::Edges(_, _, reverse) = batch {
                    edge_reports += 1;
                    assert!(reverse.is_empty());
                }
            })
            .unwrap()
        );
        assert_eq!(edge_reports, 1);
        let report = inspect(&m, &stop).unwrap();
        assert_eq!(report.count(Kind::NonManifold), 0);
        assert!(report.count(Kind::Winding) > 1);
        assert!(report.reverse.is_empty());
        assert_eq!(
            inspect(&m, &AtomicBool::new(true)).unwrap_err(),
            Failure::Cancelled
        );
    }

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
