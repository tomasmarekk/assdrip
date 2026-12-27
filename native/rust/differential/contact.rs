//! Full scanner parity across poses, including ordered IDs, suggestions,
//! stretch and fold masks. The two sides reuse their own BVH partitions.
use super::{coordinates, grid, measure};
use glam::{DVec3, Vec2, Vec3};
use std::sync::atomic::AtomicBool;

// Convert only the nominal ID and error types. Order, multiplicity and
// the complete error variant have to match across both checkouts.
macro_rules! ids {
    ($result:expr) => {
        $result
            .map(|hits| hits.into_iter().map(|v| v.0).collect::<Vec<_>>())
            .map_err(|e| format!("{e:?}"))
    };
}

fn surface(n: u32) -> (ad_domain::Mesh, new_domain::Mesh) {
    let (mut a, mut b) = grid(n);
    for p in &mut a.positions {
        p.z *= 0.015;
    }
    b.positions.clone_from(&a.positions);
    a.corners = vec![
        ad_domain::Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv: [Vec2::ZERO; 4],
        };
        3 * a.faces.len()
    ];
    b.corners = vec![
        new_domain::Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv: [Vec2::ZERO; 4],
        };
        3 * b.faces.len()
    ];
    (a, b)
}

pub(super) fn compare() {
    compare_guards();
    compare_clip_views();
    let mut next = coordinates();
    let run = AtomicBool::new(false);
    let mut accepted = 0;
    let mut crossings = 0;
    let mut touches = 0;
    let mut nearby = 0;
    for shape in 0..32 {
        let (body, other_body) = surface(3 + shape % 9);
        let (cloth, other_cloth) = surface(4 + shape % 13);
        let gap = [0., 0.002, 0.01, 0.04][shape as usize % 4];
        let mut a = ad_geometry::contact::Scanner::new(&body, &cloth, gap, &run).unwrap();
        let mut b =
            new_geometry::contact::Scanner::new(&other_body, &other_cloth, gap, &run).unwrap();
        let left = ad_geometry::Surface::build(&body, &run).unwrap();
        let right = new_geometry::Surface::build(&other_body, &run).unwrap();
        let mut track_left = left.track_crossings(&cloth);
        let mut track_right = right.track_crossings(&other_cloth);
        for pose in 0..8 {
            let mut p = body.positions.clone();
            let mut q = cloth.positions.clone();
            for v in &mut p {
                v.z = if pose == 0 { 0. } else { v.z + 0.001 * next() };
            }
            for (i, v) in q.iter_mut().enumerate() {
                match pose {
                    0 => v.z = 0.,
                    1 => v.z += 0.2,
                    2 => v.z -= 0.05,
                    3 if i % 11 == 0 => *v += DVec3::new(0.13, 0.07, -0.01),
                    4 => *v = DVec3::new(next(), next(), next()) * 0.6,
                    _ => v.z += next() * 0.005,
                }
            }
            if pose == 6 {
                q[1] = q[0];
            }
            let stop = AtomicBool::new(pose == 7 && shape % 5 == 0);
            let expected = ids!(left.crossed_faces_at(&cloth, &q, &stop));
            assert_eq!(
                expected,
                ids!(right.crossed_faces_at(&other_cloth, &q, &stop))
            );
            // Repeat identical poses to exercise cached work and then change
            // a single vertex while all other cache entries remain valid.
            for _ in 0..2 {
                assert_eq!(expected, ids!(track_left(&q, &stop)));
                assert_eq!(expected, ids!(track_right(&q, &stop)));
            }
            let mut partial = q.clone();
            partial[0].z += 0.006;
            assert_eq!(
                ids!(track_left(&partial, &run)),
                ids!(track_right(&partial, &run))
            );
            let t = ad_geometry::triangle(&cloth.faces[0], &q);
            for radius in [0., 0.001, 0.06, 1., f64::NAN] {
                assert_eq!(
                    ids!(left.nearby_faces(t, radius, &stop)),
                    ids!(right.nearby_faces(t, radius, &stop))
                );
            }
            let mut x = vec![DVec3::X; q.len()];
            let mut y = x.clone();
            let lhs = a.measure_with_offsets(p.clone(), q.clone(), &stop, Some(&mut x));
            let rhs = b.measure_with_offsets(p, q, &stop, Some(&mut y));
            assert_eq!(
                format!("{lhs:?}"),
                format!("{rhs:?}"),
                "shape={shape} pose={pose}"
            );
            if let (Ok(r), Ok(s)) = (&lhs, &rhs) {
                assert_eq!(
                    [r.stretch, r.percent, r.minimum_mm, r.depth_mm].map(f64::to_bits),
                    [s.stretch, s.percent, s.minimum_mm, s.depth_mm].map(f64::to_bits),
                );
            }
            for (i, (v, w)) in x.iter().zip(&y).enumerate() {
                assert_eq!(
                    v.to_array().map(f64::to_bits),
                    w.to_array().map(f64::to_bits),
                    "shape={shape} pose={pose} offset={i}"
                );
            }
            assert!(
                a.crossing_faces()
                    .iter()
                    .map(|id| id.0)
                    .eq(b.crossing_faces().iter().map(|id| id.0)),
                "crossing order shape={shape} pose={pose}"
            );
            assert_eq!(a.folded_vertices(), b.folded_vertices());
            assert_eq!(a.stretched_vertices(), b.stretched_vertices());
            if let Ok(report) = lhs {
                accepted += 1;
                crossings += report.crossings;
                touches += report.touches;
                nearby += report.nearby;
            }
        }
        // Switch back from animated poses and repeat the same reference
        // body across valid, collapsed and cancelled garment measurements.
        for trial in 0..5 {
            let mut q = cloth.positions.clone();
            for point in &mut q {
                point.z += 0.001 * (trial as f64 - 2.);
            }
            if trial == 1 {
                q[1] = q[0];
            }
            let stop = AtomicBool::new(trial == 3);
            let lhs = a.measure(body.positions.clone(), q.clone(), &stop);
            let rhs = b.measure_reference(q, &stop);
            assert_eq!(
                format!("{lhs:?}"),
                format!("{rhs:?}"),
                "reference shape={shape} trial={trial}"
            );
            if let (Ok(r), Ok(s)) = (&lhs, &rhs) {
                assert_eq!(
                    [r.stretch, r.percent, r.minimum_mm, r.depth_mm].map(f64::to_bits),
                    [s.stretch, s.percent, s.minimum_mm, s.depth_mm].map(f64::to_bits)
                );
            }
            assert!(
                a.crossing_faces()
                    .iter()
                    .map(|f| f.0)
                    .eq(b.crossing_faces().iter().map(|f| f.0))
            );
            assert_eq!(a.folded_vertices(), b.folded_vertices());
            assert_eq!(a.stretched_vertices(), b.stretched_vertices());
        }
    }
    assert!(accepted > 192 && accepted < 256 && crossings > 0 && touches > 0 && nearby > 0);
    println!(
        "contacts {accepted} accepted, {} rejected, {crossings} crossings, {touches} touches, {nearby} nearby",
        256 - accepted
    );
    println!("PASS 160 reference comparisons after moving poses");
    println!("PASS 256 one-shot, 768 cached crossing queries and 1280 radius queries");
    walk_bench();
    // Both the BVH walk and the face summary must span multiple batches.
    for n in [24, 48] {
        let (body, other_body) = surface(n);
        let (cloth, other_cloth) = surface(n);
        let mut a = ad_geometry::contact::Scanner::new(&body, &cloth, 0.003, &run).unwrap();
        let mut b =
            new_geometry::contact::Scanner::new(&other_body, &other_cloth, 0.003, &run).unwrap();
        let mut q = cloth.positions.clone();
        for p in &mut q {
            *p += DVec3::new(0.001, 0.001, next() * 0.004);
        }
        let mut x = || a.measure(body.positions.clone(), q.clone(), &run).unwrap();
        let mut y = || {
            b.measure(other_body.positions.clone(), q.clone(), &run)
                .unwrap()
        };
        assert_eq!(format!("{:?}", x()), format!("{:?}", y()));
        measure(&format!("contacts_{}", cloth.faces.len()), 1, x, y);
        assert!(
            a.crossing_faces()
                .iter()
                .map(|id| id.0)
                .eq(b.crossing_faces().iter().map(|id| id.0))
        );
        assert_eq!(a.stretched_vertices(), b.stretched_vertices());
    }
}

fn walk_bench() {
    let run = AtomicBool::new(false);
    for n in [32, 130] {
        let (body, other_body) = surface(n);
        let (cloth, other_cloth) = surface(n);
        let mut points = cloth.positions.clone();
        for (i, p) in points.iter_mut().enumerate() {
            p.z += if i.is_multiple_of(3) { -0.003 } else { 0.001 };
        }
        let mut left = ad_geometry::Surface::build(&body, &run).unwrap();
        let mut right = new_geometry::Surface::build(&other_body, &run).unwrap();
        let mut posed = body.positions.clone();
        for p in &mut posed {
            p.x += 0.0001;
        }
        left.set_pose(posed.clone(), &run).unwrap();
        right.set_pose(posed, &run).unwrap();
        let count = cloth.faces.len();
        let t = ad_geometry::triangle(&cloth.faces[count / 2], &points);
        let x = || left.nearby_faces(t, 1., &run);
        let y = || right.nearby_faces(t, 1., &run);
        assert_eq!(ids!(x()), ids!(y()));
        assert!(x().unwrap().len() > 512);
        measure(
            &format!("nearby_{count}"),
            4,
            || x().unwrap(),
            || y().unwrap(),
        );
        let x = || left.crossed_faces_at(&cloth, &points, &run);
        let y = || right.crossed_faces_at(&other_cloth, &points, &run);
        assert_eq!(ids!(x()), ids!(y()));
        assert!(x().unwrap().len() > 512);
        measure(
            &format!("crossings_{count}"),
            1,
            || x().unwrap(),
            || y().unwrap(),
        );
        let mut a = left.track_crossings(&cloth);
        let mut b = right.track_crossings(&other_cloth);
        assert_eq!(ids!(a(&points, &run)), ids!(b(&points, &run)));
        measure(
            &format!("cached_{count}"),
            8,
            || a(&points, &run).unwrap(),
            || b(&points, &run).unwrap(),
        );
    }
}

// The baseline must contain real overlaps. Moving the same number to a
// different pair of faces tests identity and both halves of the difference.
fn compare_guards() {
    let stop = AtomicBool::new(false);
    let mut total = 0;
    for n in [8u32, 32, 72, 128, 264, 520] {
        let mut points = Vec::new();
        let mut moved = Vec::new();
        let mut faces = Vec::new();
        for i in 0..n {
            for p in [DVec3::ZERO, DVec3::X, DVec3::Y] {
                points.push(p + DVec3::X * (2 * (i % 4)) as f64);
                moved.push(p + DVec3::X * (2 * ((i / 2) % 4)) as f64);
            }
            faces.push([3 * i, 3 * i + 1, 3 * i + 2]);
        }
        let (old, new) = super::meshes(points, faces);
        let mut a = ad_geometry::contact::SelfGuard::new(&old, &stop).unwrap();
        let mut b = new_geometry::contact::SelfGuard::new(&new, &stop).unwrap();
        assert_eq!(a.initial(), b.initial());
        for shift in [&moved, &old.positions] {
            let mut lhs = vec![];
            let mut rhs = vec![];
            let x = a
                .visit_changed_pairs(shift, &stop, |i, j| lhs.push((i.0, j.0)))
                .unwrap();
            let y = b
                .visit_changed_pairs(shift, &stop, |i, j| rhs.push((i.0, j.0)))
                .unwrap();
            assert_eq!(x, a.initial());
            assert_eq!(x, y);
            assert_eq!(lhs, rhs);
            total += lhs.len();
            let mut first = vec![];
            let mut second = vec![];
            assert_eq!(
                a.visit_new_pairs(shift, &stop, |i, j| first.push((i.0, j.0)))
                    .unwrap(),
                x
            );
            assert_eq!(
                b.visit_new_pairs(shift, &stop, |i, j| second.push((i.0, j.0)))
                    .unwrap(),
                y
            );
            assert_eq!(first, second);
            assert!(lhs.starts_with(&first));
            let mut l = vec![false; shift.len()];
            let mut r = l.clone();
            l[0] = true;
            r[0] = true;
            assert_eq!(a.check_positions(shift, &mut l, &stop).unwrap(), x);
            assert_eq!(b.check_positions(shift, &mut r, &stop).unwrap(), x);
            assert_eq!(l, r);
            let mut marks = vec![0u8; shift.len()];
            marks[0] = 1;
            assert_eq!(b.mark_positions(shift, &mut marks, &stop).unwrap(), x);
            assert!(marks.into_iter().eq(l.into_iter().map(u8::from)));
        }
        if n == 264 {
            measure(
                "changed_pairs_264",
                1,
                || a.visit_changed_pairs(&moved, &stop, |_, _| {}).unwrap(),
                || b.visit_changed_pairs(&moved, &stop, |_, _| {}).unwrap(),
            );
        }
        let end = moved.len() - 1;
        moved[end] = moved[end - 1];
        let x = a
            .visit_changed_pairs(&moved, &stop, |_, _| unreachable!())
            .unwrap_err();
        let y = b
            .visit_changed_pairs(&moved, &stop, |_, _| unreachable!())
            .unwrap_err();
        assert_eq!(format!("{x:?}"), format!("{y:?}"));
    }
    assert!(total > 2048);
    // Locate the original collapsed face after the first bounds batch.
    let (mut old, mut new) = surface(24);
    let last = old.positions.len() - 1;
    old.positions[last] = old.positions[last - 1];
    new.positions.clone_from(&old.positions);
    let a = ad_geometry::contact::Scanner::new(&old, &old, 0.001, &stop)
        .err()
        .unwrap();
    let b = new_geometry::contact::Scanner::new(&new, &new, 0.001, &stop)
        .err()
        .unwrap();
    assert!(matches!(a, ad_geometry::Failure::CollapsedFace(id) if id.0 > 256));
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
    let mut next = coordinates();
    for i in 0..16384 {
        let z = [0.0, 1e-8, 2e-8, 1e-5, 1.0][i % 5];
        let mut point = || DVec3::new(next(), next(), next() * z);
        let left = [point(), point(), point()];
        let mut right = [point(), point(), point()];
        if i % 23 == 0 {
            right[2] = right[1];
        }
        assert_eq!(
            ad_geometry::contact::crosses(left, right),
            new_geometry::contact::crosses(left, right),
            "crossing {i}"
        );
    }
    println!(
        "PASS {total} ordered symmetric-difference pairs, marked vertices, collapsed faces and 16384 independent cuts"
    );
}

// Keep the original scanner's full traversal as the oracle. The editor
// orders distinct IDs by face, while Studio serializes only a short prefix.
fn compare_clip_views() {
    use glam::DMat4;
    use new_domain::{Bone, BoneId, Influence, Skeleton, kernel::contact::AuditSelection};

    let (mut body, mut current) = surface(3);
    for p in &mut body.positions {
        p.z = 0.;
    }
    current.positions.clone_from(&body.positions);
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for i in 0..257 {
        let p = DVec3::new(f64::from(257 - i) / 800., 0.01, 0.);
        points.extend([p - DVec3::Z, p + DVec3::Z, p + DVec3::Y * 0.01]);
        faces.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    let (cloth, mut garment) = super::meshes(points, faces);
    let run = AtomicBool::new(false);
    let mut original = ad_geometry::contact::Scanner::new(&body, &cloth, 0.003, &run).unwrap();
    let report = original
        .measure(body.positions.clone(), cloth.positions.clone(), &run)
        .unwrap();
    let mut ids = original
        .crossing_faces()
        .iter()
        .map(|x| x.0)
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 257);
    ids.sort_unstable();
    for m in [&mut current, &mut garment] {
        m.skin.bones = 1;
        m.skin.offsets = (0..=m.positions.len() as u32).collect();
        m.skin.influences = vec![
            Influence {
                bone: BoneId(0),
                weight: 1.
            };
            m.positions.len()
        ];
    }
    let rig = Skeleton(vec![Bone {
        name: String::new(),
        parent: None,
        bind: DMat4::IDENTITY,
        inverse_bind: DMat4::IDENTITY,
    }]);
    let pose = [DMat4::IDENTITY];
    let mut scanner = new_geometry::contact::Scanner::new(&current, &garment, 0.003, &run).unwrap();
    let mut studio = AuditSelection::studio();
    let mut editor = AuditSelection::editor();
    for i in 0..257 {
        let frame = scanner
            .sample_selected(&rig, &pose, &run, &mut studio)
            .unwrap();
        assert_eq!(format!("{frame:?}"), format!("{report:?}"));
        let take = if i < 256 { 256 } else { 0 };
        assert!(
            scanner
                .crossing_faces()
                .iter()
                .map(|id| id.0)
                .eq(ids[..take].iter().copied())
        );
        assert_eq!(studio.retained(), Some((i + 1) * 257));
        assert_eq!(studio.stored(), ((i + 1) * 256).min(65536));
        if i == 255 {
            let stop = AtomicBool::new(true);
            assert!(matches!(
                scanner.sample_selected(&rig, &pose, &stop, &mut studio),
                Err(new_geometry::Failure::Cancelled)
            ));
            assert_eq!(studio.retained(), Some(256 * 257));
            assert_eq!(scanner.crossing_faces().len(), 256);
        }
    }
    scanner
        .sample_selected(&rig, &pose, &run, &mut editor)
        .unwrap();
    assert!(scanner.crossing_faces().iter().map(|id| id.0).eq(ids));
    println!("PASS 257 Studio samples, 65536 marks, interruption and editor replay");
}
