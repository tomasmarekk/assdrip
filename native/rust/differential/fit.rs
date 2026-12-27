//! Public solver and fitting APIs. Both sides see the same surface queries,
//! initial mesh, placement controls, locked vertices and cancellation signal.
use super::{coordinates, grid, measure, meshes};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn compare_solver() {
    let mut random = coordinates();
    for seed in 0..1024 {
        let n = 1 + seed % 50;
        let mut graph = vec![vec![]; n];
        for i in 1..n {
            graph[i - 1].push(i);
            graph[i].push(i - 1);
        }
        let mut d: Vec<f64> = graph
            .iter()
            .map(|row| row.len() as f64 + random().abs())
            .collect();
        let mut rhs: Vec<_> = (0..n).map(|_| random()).collect();
        if seed % 3 == 0 {
            d[0] = 0.;
            rhs[0] = 0.;
        }
        if seed % 7 == 0 {
            rhs.fill(0.);
        }
        if seed % 23 == 0 {
            d[0] = -1.;
        }
        let mut x: Vec<_> = (0..n).map(|_| random()).collect();
        let mut y = x.clone();
        let steps = seed % 51;
        let stop = AtomicBool::new(seed % 101 == 0);
        let a = ad_geometry::solve(&graph, &d, &rhs, &mut x, steps, &stop);
        let b = new_geometry::solve(&graph, &d, &rhs, &mut y, steps, &stop);
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "solver {seed}");
        assert_eq!(x, y, "solver iterate {seed}");
    }
    println!("PCG 1024 systems, equal outcomes and iterates");
}

fn garment(n: u32, seed: usize) -> (ad_domain::Mesh, new_domain::Mesh) {
    let (mut old, mut new) = grid(n);
    for (i, p) in old.positions.iter_mut().enumerate() {
        p.z = (p.x * 9.0 + seed as f64 * 0.1).sin() * 0.009 + p.y * 0.005 - 0.004;
        if seed % 5 == 2 && i % 23 == 1 {
            p.z = -0.035;
        }
        if seed % 7 == 3 && i % 11 == 0 {
            p.x = 2.4;
        }
    }
    new.positions.clone_from(&old.positions);
    (old, new)
}

fn compare_nearest() {
    let mut random = coordinates();
    let (mut old, mut new) = grid(41);
    for (i, face) in old.faces.iter().enumerate() {
        let normal = if i % 7 == 0 {
            -glam::Vec3::Z
        } else {
            glam::Vec3::Z
        };
        for _ in face.vertices {
            old.corners.push(ad_domain::Corner {
                normal,
                tangent: glam::Vec3::X,
                sign: 1.,
                uv: [glam::Vec2::ZERO; 4],
            });
            new.corners.push(new_domain::Corner {
                normal,
                tangent: glam::Vec3::X,
                sign: 1.,
                uv: [glam::Vec2::ZERO; 4],
            });
        }
    }
    let run = AtomicBool::new(false);
    let mut a = ad_geometry::Surface::build(&old, &run).unwrap();
    let mut b = new_geometry::Surface::build(&new, &run).unwrap();
    let probes: Vec<_> = (0..4096)
        .map(|i| {
            let p = old.positions[i % old.positions.len()];
            match i % 4 {
                0 => p,
                1 => p + DVec3::Z * random() * 1e-8,
                2 => p + DVec3::new(random(), random(), random()) * 0.02,
                _ => DVec3::new(random(), random(), random()),
            }
        })
        .collect();
    let bits = |v: DVec3| v.to_array().map(f64::to_bits);
    let mut out = vec![new_geometry::Hit::default(); probes.len()];
    for pose in 0..3 {
        if pose > 0 {
            let shift = glam::DQuat::from_rotation_x(pose as f64 * 1.7);
            let moved: Vec<_> = old.positions.iter().map(|p| shift * *p).collect();
            a.set_pose(moved.clone(), &run).unwrap();
            b.set_pose(moved, &run).unwrap();
        }
        b.nearest_batch(&probes, &mut out).unwrap();
        for (&p, h) in probes.iter().zip(&out) {
            let expected = a.nearest(p);
            assert_eq!(h.face.0, expected.face.0);
            assert_eq!(h.ambiguous, expected.ambiguous);
            assert_eq!(bits(h.bary), bits(expected.bary));
            assert_eq!(bits(h.point), bits(expected.point));
            assert_eq!(bits(h.normal), bits(expected.normal));
            assert_eq!(h.distance.to_bits(), expected.distance.to_bits());
        }
        b.nearest_unsigned_batch(&probes, &mut out).unwrap();
        for (&p, h) in probes.iter().zip(&out) {
            assert_eq!(bits(h.point), bits(a.nearest_point(p)));
            assert!(h.ambiguous && h.normal == DVec3::ZERO);
        }
        if pose == 0 {
            let mut reference = vec![a.nearest(probes[0]); probes.len()];
            measure(
                "nearest_4096",
                1,
                || {
                    for (h, &p) in reference.iter_mut().zip(&probes) {
                        *h = a.nearest(p);
                    }
                },
                || b.nearest_batch(&probes, &mut out).unwrap(),
            );
            measure(
                "nearest_one",
                1024,
                || a.nearest(std::hint::black_box(probes[0])),
                || b.nearest(std::hint::black_box(probes[0])),
            );
        }
    }
    println!("nearest: 12288 identical signed results and 12288 identical unsigned points");
}

pub(super) fn compare() {
    compare_solver();
    compare_nearest();
    let (mut old_body, mut new_body) = meshes(
        vec![
            DVec3::new(-1., -1., 0.),
            DVec3::new(2., -1., 0.),
            DVec3::new(2., 2., 0.),
            DVec3::new(-1., 2., 0.),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    // Surface::nearest orients each triangle against the bind-pose normals.
    old_body.corners = vec![
        ad_domain::Corner {
            normal: glam::Vec3::Z,
            tangent: glam::Vec3::X,
            sign: 1.,
            uv: [glam::Vec2::ZERO; 4],
        };
        6
    ];
    new_body.corners = vec![
        new_domain::Corner {
            normal: glam::Vec3::Z,
            tangent: glam::Vec3::X,
            sign: 1.,
            uv: [glam::Vec2::ZERO; 4],
        };
        6
    ];
    let run = AtomicBool::new(false);
    let old_surface = ad_geometry::Surface::build(&old_body, &run).unwrap();
    let new_surface = new_geometry::Surface::build(&new_body, &run).unwrap();
    // A fully locked mesh must still validate its surface and count all
    // initial intersections. No solver step may move a signed zero.
    let (mut old, mut new) = meshes(
        vec![
            DVec3::new(-0.0, 0., -0.002),
            DVec3::new(0.5, 0., -0.002),
            DVec3::new(0., 0.5, -0.002),
            DVec3::new(0.1, 0.1, -0.003),
            DVec3::new(0.3, 0.1, -0.001),
            DVec3::new(0.1, 0.3, -0.001),
        ],
        vec![[0, 1, 2], [3, 4, 5]],
    );
    let locked = [true; 6];
    let a = ad_geometry::fit(&old_surface, &old, 0.003, &locked, &run).unwrap();
    let b = new_geometry::fit(&new_surface, &new, 0.003, &locked, &run).unwrap();
    assert_eq!(
        (a.report.steps, a.report.locked, a.report.final_self_pairs),
        (0, 6, 1)
    );
    assert_eq!(format!("{:?}", a.report), format!("{:?}", b.report));
    let bits = |p: &DVec3| p.to_array().map(f64::to_bits);
    assert!(a.points.iter().map(bits).eq(b.points.iter().map(bits)));
    for faces in [1, 0] {
        old.faces.truncate(faces);
        new.faces.truncate(faces);
        if faces > 0 {
            old.faces[0].vertices[0] = ad_domain::VertexId(1);
            new.faces[0].vertices[0] = new_domain::VertexId(1);
        }
        for (gap, stopped) in [(0.003, false), (-1., false), (-1., true)] {
            let stop = AtomicBool::new(stopped);
            let a = ad_geometry::fit(&old_surface, &old, gap, &locked, &stop)
                .err()
                .unwrap();
            let b = new_geometry::fit(&new_surface, &new, gap, &locked, &stop)
                .err()
                .unwrap();
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
        }
    }
    let (old, new) = meshes(
        vec![
            DVec3::new(0.25, 0., 0.),
            DVec3::new(0.5, 0., 0.),
            DVec3::new(0.5, 0.25, 0.),
        ],
        vec![[0, 1, 2]],
    );
    for gap in [0.0001_f64, 0.0001_f64.next_up()] {
        let a = ad_geometry::fit(&old_surface, &old, gap, &[false; 3], &run).unwrap();
        let b = new_geometry::fit(&new_surface, &new, gap, &[false; 3], &run).unwrap();
        assert_eq!(a.report.steps > 0, gap > 0.0001);
        assert_eq!(format!("{:?}", a.report), format!("{:?}", b.report));
        assert!(a.points.iter().map(bits).eq(b.points.iter().map(bits)));
    }
    // One active row in a large, weakly anchored panel exhausts Jacobi.
    // The smaller system converges on retry, the larger one exhausts SSOR too.
    for n in [92, 140] {
        let (mut old, mut new) = grid(n);
        for p in &mut old.positions {
            p.z = 0.01;
        }
        old.positions[(n * (n / 2) + n / 2) as usize].z = -0.001;
        new.positions.clone_from(&old.positions);
        let mut locked = vec![false; old.positions.len()];
        locked[0] = true;
        let a = ad_geometry::fit_with_controls(&old_surface, &old, 0.003, &locked, 0, 100, &run);
        let b = new_geometry::fit_with_controls(&new_surface, &new, 0.003, &locked, 0, 100, &run);
        if n == 92 {
            let (a, b) = (a.unwrap(), b.unwrap());
            assert!(a.report.ssor_axes > 0);
            assert_eq!(format!("{:?}", a.report), format!("{:?}", b.report));
            let bits = |p: DVec3| p.to_array().map(f64::to_bits);
            assert!(
                a.points
                    .into_iter()
                    .map(bits)
                    .eq(b.points.into_iter().map(bits))
            );
        } else {
            assert!(matches!(
                a,
                Err(ad_geometry::Failure::FitConvergence { step: 1, axis: 2 })
            ));
            assert!(matches!(
                b,
                Err(new_geometry::Failure::FitConvergence { step: 1, axis: 2 })
            ));
        }
    }
    let mut accepted = 0;
    let mut updated = 0;
    let mut points = 0;
    for seed in 0..128 {
        let (old, new) = garment(4 + (seed % 15) as u32, seed);
        let locked: Vec<_> = (0..old.positions.len())
            .map(|i| (i + seed) % 17 == 0)
            .collect();
        let stop = AtomicBool::new(seed % 37 == 0);
        let gap = if seed % 59 == 0 {
            -0.01
        } else {
            (seed % 9) as f64 * 0.001
        };
        let retain = (seed * 23 % 101) as u8;
        let smooth = (seed * 31 % 101) as u8;
        let a =
            ad_geometry::fit_with_controls(&old_surface, &old, gap, &locked, retain, smooth, &stop);
        let b = new_geometry::fit_with_controls(
            &new_surface,
            &new,
            gap,
            &locked,
            retain,
            smooth,
            &stop,
        );
        match (a, b) {
            (Ok(a), Ok(b)) => {
                assert_eq!(
                    format!("{:?}", a.report),
                    format!("{:?}", b.report),
                    "fit report {seed}"
                );
                assert!(
                    a.points.iter().map(bits).eq(b.points.iter().map(bits)),
                    "fit positions {seed}"
                );
                accepted += 1;
                points += b.points.len();
                updated += usize::from(b.report.steps > 0);
            }
            (Err(a), Err(b)) => {
                assert_eq!(format!("{a:?}"), format!("{b:?}"), "fit rejection {seed}")
            }
            _ => panic!("inconsistent result at fit {seed}"),
        }
    }
    assert!(updated > 64);
    println!(
        "fit {accepted} accepted, {} rejected, {updated} moved, {points} positions",
        128 - accepted
    );
    let (old, new) = garment(40, 0);
    let locked = vec![false; old.positions.len()];
    let a = || ad_geometry::fit(&old_surface, &old, 0.003, &locked, &run).unwrap();
    let b = || new_geometry::fit(&new_surface, &new, 0.003, &locked, &run).unwrap();
    assert_eq!(a().points, b().points);
    measure("fit_1600", 1, a, b);
    let pinned = vec![true; old.positions.len()];
    let a = || ad_geometry::fit(&old_surface, &old, 0.003, &pinned, &run).unwrap();
    let b = || new_geometry::fit(&new_surface, &new, 0.003, &pinned, &run).unwrap();
    assert_eq!(format!("{:?}", a().report), format!("{:?}", b().report));
    measure("fit_pinned_1600", 1, a, b);
}
