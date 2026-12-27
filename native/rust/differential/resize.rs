//! Compare public garment transfer, pinned smoothing and ordered reports.
use super::{coordinates, grid, measure, meshes};
use glam::{DVec3, Vec2, Vec3};
use std::sync::atomic::AtomicBool;

fn corners(old: &mut ad_domain::Mesh, new: &mut new_domain::Mesh) {
    old.uv_sets = 1;
    new.uv_sets = 1;
    for i in 0..old.faces.len() * 3 {
        let uv = [[Vec2::ZERO, Vec2::X, Vec2::Y][i % 3]; 4];
        old.corners.push(ad_domain::Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv,
        });
        new.corners.push(new_domain::Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv,
        });
    }
}

fn compare_diagnosis() {
    let mut reversed = 0;
    let mut rejected = 0;
    for seed in 0..128 {
        let (mut old, mut new) = grid(3 + seed % 16);
        for i in (0..old.faces.len()).step_by(2 + seed as usize % 11) {
            old.faces[i].vertices.swap(1, 2);
            new.faces[i].vertices.swap(1, 2);
        }
        if seed % 7 == 0 {
            old.faces.push(old.faces[0].clone());
            new.faces.push(new.faces[0].clone());
        }
        if seed % 9 == 0 {
            old.positions[1] = old.positions[0];
            new.positions[1] = new.positions[0];
        }
        if seed % 4 == 0 {
            old.positions.push(DVec3::Z);
            new.positions.push(DVec3::Z);
        }
        corners(&mut old, &mut new);
        if seed % 5 == 0 {
            old.corners[1].uv[0] = Vec2::Y;
            new.corners[1].uv[0] = Vec2::Y;
        }
        if seed % 17 == 0 {
            old.corners[1].uv[0].y = f32::NAN;
            new.corners[1].uv[0].y = f32::NAN;
        }
        let stop = AtomicBool::new(seed % 37 == 0);
        let a = ad_geometry::diagnosis::inspect(&old, &stop);
        let b = new_geometry::diagnosis::inspect(&new, &stop);
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "diagnosis {seed}");
        match b {
            Ok(report) => reversed += report.reverse.len(),
            Err(_) => rejected += 1,
        }
    }
    assert!(reversed > 100 && rejected > 0);
    println!("diagnosis 128 ordered reports, {reversed} face reversals, {rejected} rejections");
}

fn compare_winding_pages() {
    let stop = AtomicBool::new(false);
    for pairs in [511u32, 512, 513, 1025] {
        let mut points = Vec::new();
        let mut ids = Vec::new();
        for i in 0..pairs {
            let at = DVec3::X * (i as f64 * 2.);
            points.extend([at, at + DVec3::X, at + DVec3::Y, at - DVec3::Y]);
            let j = 4 * i;
            // Each component is tied. Keep the first face in source order.
            ids.extend([[j, j + 1, j + 2], [j, j + 1, j + 3]]);
        }
        let (mut old, mut new) = meshes(points, ids);
        corners(&mut old, &mut new);
        let a = ad_geometry::diagnosis::inspect(&old, &stop).unwrap();
        let b = new_geometry::diagnosis::inspect(&new, &stop).unwrap();
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "tied pairs {pairs}");
        assert!(
            b.reverse
                .iter()
                .map(|id| id.0)
                .eq((1..pairs * 2).step_by(2))
        );
    }
    // A single component can visit more than one batch of seed faces.
    let (mut old, mut new) = grid(34);
    for i in 1..old.faces.len() {
        old.faces[i].vertices.swap(1, 2);
        new.faces[i].vertices.swap(1, 2);
    }
    corners(&mut old, &mut new);
    let a = ad_geometry::diagnosis::inspect(&old, &stop).unwrap();
    let b = new_geometry::diagnosis::inspect(&new, &stop).unwrap();
    assert_eq!(format!("{a:?}"), format!("{b:?}"), "large component");
    assert_eq!(b.reverse, [new_domain::FaceId(0)]);
    println!("diagnosis 5 ordered winding repairs across seed and report boundaries");
}

fn compare_report_limits() {
    let stop = AtomicBool::new(false);
    for n in [1023u32, 1024, 1025, 2049] {
        let mut points = Vec::new();
        let mut ids = Vec::new();
        for i in 0..n {
            let at = DVec3::X * (i as f64 * 2.);
            let last = if n == 2049 { at } else { at + DVec3::Y };
            points.extend([at, at + DVec3::X, last]);
            ids.push([3 * i, 3 * i + 1, 3 * i + 2]);
        }
        points.extend(std::iter::repeat_n(DVec3::Z, n as usize));
        let (mut old, mut new) = meshes(points, ids);
        corners(&mut old, &mut new);
        old.uv_sets = 0;
        new.uv_sets = 0;
        let a = ad_geometry::diagnosis::inspect(&old, &stop).unwrap();
        let b = new_geometry::diagnosis::inspect(&new, &stop).unwrap();
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "diagnosis limit {n}");
        let isolated = &b.groups[&new_geometry::diagnosis::Kind::Isolated];
        assert_eq!(isolated.count, n as usize);
        assert_eq!(isolated.sites.len(), n.min(1024) as usize);

        let bad = DVec3::splat(f64::INFINITY);
        *old.positions.last_mut().unwrap() = bad;
        *new.positions.last_mut().unwrap() = bad;
        let a = ad_geometry::diagnosis::inspect(&old, &stop).unwrap_err();
        let b = new_geometry::diagnosis::inspect(&new, &stop).unwrap_err();
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    }
    println!(
        "diagnosis 4 capped reports across batch boundaries, 4 nonfinite isolated point rejections"
    );
}

fn compare_offsets() {
    let mut next = coordinates();
    for seed in 0..256 {
        let (old, new) = grid(2 + seed % 12);
        let mut graph = ad_geometry::Topology::build(&old).adjacent;
        let delta: Vec<_> = (0..graph.len())
            .map(|_| DVec3::new(next(), next(), next()))
            .collect();
        let fixed: Vec<_> = (0..graph.len()).map(|_| next() > 0.6).collect();
        if seed % 19 == 0 {
            graph[0].push(usize::MAX);
        }
        let stop = AtomicBool::new(seed % 29 == 0);
        let a = ad_geometry::resize::relax_offsets(&old, &graph, &delta, &fixed, &stop);
        let b = new_geometry::resize::relax_offsets(&new, &graph, &delta, &fixed, &stop);
        match (a, b) {
            (Ok(a), Ok(b)) => same_points(&a, &b, seed),
            (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}"), "offsets {seed}"),
            _ => panic!("inconsistent offsets at {seed}"),
        }
    }
    println!("relax_offsets 256 systems, equal outcomes and bitwise-equal positions");
}

// Exercise retained solver scratch as both the fixed set and the first
// nonzero right-hand side change. Rust rebuilds the reference each time.
fn compare_reused_offsets() {
    let (old, new) = grid(33);
    let graph = ad_geometry::Topology::build(&old).adjacent;
    let mut system = new_domain::kernel::solver::Solver::new(&graph).unwrap();
    let mut next = coordinates();
    for seed in 0u32..24 {
        let mut delta = vec![DVec3::ZERO; graph.len()];
        for d in &mut delta {
            if seed % 4 != 3 {
                d[seed as usize % 4] = next();
            }
        }
        let fixed: Vec<_> = (0..graph.len())
            .map(|i| (i + seed as usize).is_multiple_of(9) || seed.is_multiple_of(5))
            .collect();
        let stop = AtomicBool::new(seed % 7 == 1);
        let a = ad_geometry::resize::relax_offsets(&old, &graph, &delta, &fixed, &stop);
        let b = new_geometry::resize::relax_with_solver(&new, &mut system, &delta, &fixed, &stop);
        match (a, b) {
            (Ok(x), Ok(y)) if seed % 7 != 1 => same_points(&x, &y, seed),
            (Err(ad_geometry::Failure::Cancelled), Err(new_geometry::Failure::Cancelled))
                if seed % 7 == 1 => {}
            _ => panic!("reused solver mismatch at {seed}"),
        }
    }
    println!("resize 24 repeated solves with changing axes, pins and cancellation");
}

fn same_points(a: &[DVec3], b: &[DVec3], seed: u32) {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(
            x.to_array().map(f64::to_bits),
            y.to_array().map(f64::to_bits),
            "seed {seed}, vertex {i}, {x:?} versus {y:?}"
        );
    }
}

#[cfg(reference_motion)]
mod direct {
    use super::{AtomicBool, DVec3, meshes, same_points};
    use ad_domain::Mesh;
    use ad_geometry::{Failure, Result, check};
    use new_domain::kernel::{resize::motion, seams::Error};
    use std::collections::HashMap;

    include!(env!("AD_RESIZE_REFERENCE"));

    fn point(seed: usize, i: usize, width: f64) -> DVec3 {
        let q = (i * 17 + seed) as f64;
        let edge = 9223372036854775808.0;
        match seed % 8 {
            0 => DVec3::new(-0.25, 0.125, -0.0),
            1 => DVec3::new((i % 31) as f64 - 17., (i % 43) as f64 - 23., 0.) * width,
            2 => DVec3::new(q.sin() * 0.22, q.cos() * 0.13, (q * 0.4325).sin() * 0.04),
            3 => DVec3::new(
                (i % 128) as f64 / 128. - 0.5,
                (i / 128) as f64 / 128. - 0.5,
                (q * 0.4325).sin() * 0.002,
            ),
            4 => DVec3::new(q * 0.031, (i % 43) as f64 * 0.7, 0.031),
            5 => DVec3::new(-edge, edge - 1024., (i % 31) as f64 * 0.04),
            6 => DVec3::new(f64::from_bits(1), -f64::from_bits(1), q.sin()),
            _ => DVec3::new(((i % 17) as f64 - 8.) * 2f64.powi(40), q.cos(), -0.0),
        }
    }

    pub(super) fn compare() {
        let run = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        let sizes = [
            0, 1, 2, 127, 255, 256, 257, 511, 512, 513, 1023, 1024, 1025, 4097,
        ];
        let widths = [1.0e-8, 0.014, 0.028, 0.056, 1., 2.8];
        let mut total = 0;
        for seed in 0..192usize {
            // Keep the large signed keys exactly representable. Exercise
            // both sides of the reference and candidate batch boundaries.
            let width = match seed % 8 {
                5 | 7 => 1.,
                _ => widths[seed / 8 % widths.len()],
            };
            let n = sizes[(seed / 8 + seed % 8) % sizes.len()];
            let points = (0..n).map(|i| point(seed, i, width)).collect();
            let (old, new) = meshes(points, vec![]);
            let proposed: Vec<_> = old
                .positions
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    let t = (seed + i * 3) as f64;
                    p + DVec3::new((t * 0.01).cos() * 0.01, t.sin() * 0.03, t.cos() * 0.005)
                })
                .collect();
            let fixed: Vec<_> = (0..n)
                .map(|i| (i + seed).is_multiple_of(13) || seed.is_multiple_of(37))
                .collect();
            let a = sample_motion(&old, &proposed, &fixed, width, &run).unwrap();
            let b = motion(&new.positions, &proposed, &fixed, width, &run).unwrap();
            assert_eq!(a.len(), n);
            same_points(&a, &b, seed as u32);
            total += 3 * n;
            let a = sample_motion(&old, &proposed, &fixed, width, &cancel);
            let b = motion(&new.positions, &proposed, &fixed, width, &cancel);
            if n == 0 {
                assert_eq!(a, Ok(vec![]));
                assert_eq!(b, Ok(vec![]));
            } else {
                assert_eq!(a, Err(Failure::Cancelled));
                assert_eq!(b, Err(Error::Cancelled));
            }
        }
        println!(
            "resize motion 192 direct cases and 192 cancellation checks, {total} coordinates bit-exact"
        );
    }
}

fn garment(n: u32, seed: u32) -> (ad_domain::Mesh, new_domain::Mesh) {
    let (mut old, mut new) = grid(n);
    for (i, p) in old.positions.iter_mut().enumerate() {
        p.z *= 0.02;
        if seed.is_multiple_of(13) || (seed % 7 == 1 && i % 17 == 2) {
            p.x += 3.;
        }
    }
    new.positions.clone_from(&old.positions);
    if seed.is_multiple_of(4) {
        let len = n * n;
        old.skin.bones = 2;
        old.skin.offsets = (0..=len).collect();
        old.skin.influences = vec![
            ad_domain::Influence {
                bone: ad_domain::BoneId(1),
                weight: 1.
            };
            len as usize
        ];
        new.skin.bones = 2;
        new.skin.offsets = (0..=len).collect();
        new.skin.influences = vec![
            new_domain::Influence {
                bone: new_domain::BoneId(1),
                weight: 1.
            };
            len as usize
        ];
    }
    (old, new)
}

// Refitting moves the search surface only. Both labelled frames still
// come from bind space. Exercise an exact page, a tail and several pages.
fn posed_pages(old_body: &ad_domain::Mesh, new_body: &new_domain::Mesh) {
    let run = AtomicBool::new(false);
    let mut a = ad_geometry::Surface::build(old_body, &run).unwrap();
    let mut b = new_geometry::Surface::build(new_body, &run).unwrap();
    let pose: Vec<_> = old_body
        .positions
        .iter()
        .map(|p| *p + DVec3::new(0.125, -0.25, 0.02 + p.x * 0.003))
        .collect();
    a.set_pose(pose.clone(), &run).unwrap();
    b.set_pose(pose, &run).unwrap();
    let mut t = old_body.clone();
    let mut u = new_body.clone();
    for p in &mut t.positions {
        *p = DVec3::new(p.x * 1.03, p.y * 0.99, p.x * 0.008);
    }
    u.positions.clone_from(&t.positions);
    use new_domain::{
        Revision,
        kernel::wardrobe_refit::{Transfer, transfer},
    };
    let mut plan = transfer([new_body, &u], true);
    for n in [16, 17, 33] {
        for seed in [2, 4] {
            let (old, new) = garment(n, seed);
            let x = ad_geometry::resize::resize(&a, &t, &old, &run).unwrap();
            let y = new_geometry::resize::resize(&b, &u, &new, &run).unwrap();
            assert_eq!(x.rigid.len(), usize::from(seed == 4));
            assert_eq!(format!("{:?}", x.rigid), format!("{:?}", y.rigid));
            assert_eq!(x.adjusted, y.adjusted);
            assert_eq!(
                x.largest_adjustment_mm.to_bits(),
                y.largest_adjustment_mm.to_bits()
            );
            same_points(&x.points, &y.points, n * 10 + seed);
            let (_, route) = plan(Revision(0), false, &new, Some(&new)).unwrap();
            if seed == 4 {
                let Some(Transfer::Contour(pair)) = route else {
                    panic!("expected a contour")
                };
                let z = new_geometry::resize::resize_layer(&b, &u, &new, &run, Some(pair)).unwrap();
                same_points(&x.points, &z.points, n * 10 + seed);
                assert_eq!(x.adjusted, z.adjusted);
                assert_eq!(
                    x.largest_adjustment_mm.to_bits(),
                    z.largest_adjustment_mm.to_bits()
                );
                assert_eq!(format!("{:?}", x.rigid), format!("{:?}", z.rigid));
                let (_, route) = plan(Revision(0), false, &new, Some(&new)).unwrap();
                let Some(Transfer::Contour(pair)) = route else {
                    panic!("expected a contour")
                };
                let (points, locked) =
                    new_geometry::resize::resize_contour(&b, &u, &new, &run, pair).unwrap();
                same_points(&x.points, &points, n * 10 + seed);
                let mut expected = vec![false; x.points.len()];
                for (_, members) in &x.rigid {
                    for &id in members {
                        expected[id] = true;
                    }
                }
                assert_eq!(locked, expected);
            } else {
                assert!(route.is_none());
            }
        }
    }
    // A soft island with only a late anchor cannot be rejected on page one.
    for keep_anchor in [true, false] {
        let (mut old, mut new) = garment(33, 2);
        for p in &mut old.positions {
            p.x += 3.;
        }
        if keep_anchor {
            old.positions.last_mut().unwrap().x -= 3.;
        }
        new.positions.clone_from(&old.positions);
        let x = ad_geometry::resize::resize(&a, &t, &old, &run);
        let y = new_geometry::resize::resize(&b, &u, &new, &run);
        match (x, y) {
            (Ok(x), Ok(y)) if keep_anchor => same_points(&x.points, &y.points, 333),
            (Err(x), Err(y)) => {
                assert_eq!(format!("{x:?}"), format!("{y:?}"));
                assert_eq!(
                    matches!(x, ad_geometry::Failure::Unassigned(_)),
                    !keep_anchor
                );
            }
            _ => panic!("late anchor mismatch"),
        }
    }
    println!("resize 8 posed transfers and 3 matched layers across soft and rigid page boundaries");
}

pub(super) fn compare() {
    compare_diagnosis();
    compare_report_limits();
    compare_winding_pages();
    compare_offsets();
    compare_reused_offsets();
    #[cfg(reference_motion)]
    direct::compare();
    let (mut old_body, mut new_body) = meshes(
        vec![
            DVec3::new(-1., -1., 0.),
            DVec3::new(2., -1., 0.),
            DVec3::new(2., 2., 0.),
            DVec3::new(-1., 2., 0.),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    corners(&mut old_body, &mut new_body);
    posed_pages(&old_body, &new_body);
    let run = AtomicBool::new(false);
    let a = ad_geometry::Surface::build(&old_body, &run).unwrap();
    let b = new_geometry::Surface::build(&new_body, &run).unwrap();
    let mut next = coordinates();
    let (mut accepted, mut rigid, mut corrected) = (0, 0, 0);
    for seed in 0..256 {
        let (old, new) = garment(3 + seed % 18, seed);
        let mut t = old_body.clone();
        let mut u = new_body.clone();
        for p in &mut t.positions {
            *p += DVec3::new(next(), next(), next()) * 0.35;
        }
        if seed % 23 == 0 {
            t.positions.swap(0, 2);
        } else if seed % 29 == 0 {
            t.positions.fill(DVec3::ZERO);
        }
        if seed % 31 == 0 {
            t.corners[0].uv[1] = Vec2::Y;
            u.corners[0].uv[1] = Vec2::Y;
        }
        u.positions.clone_from(&t.positions);
        let stop = AtomicBool::new(seed % 41 == 0);
        let x = ad_geometry::resize::resize(&a, &t, &old, &stop);
        let y = new_geometry::resize::resize(&b, &u, &new, &stop);
        match (x, y) {
            (Ok(x), Ok(y)) => {
                same_points(&x.points, &y.points, seed);
                assert_eq!(x.adjusted, y.adjusted);
                assert_eq!(
                    x.largest_adjustment_mm.to_bits(),
                    y.largest_adjustment_mm.to_bits()
                );
                assert_eq!(format!("{:?}", x.rigid), format!("{:?}", y.rigid));
                accepted += 1;
                rigid += x.rigid.len();
                corrected += x.adjusted;
            }
            (Err(x), Err(y)) => assert_eq!(format!("{x:?}"), format!("{y:?}"), "resize {seed}"),
            _ => panic!("inconsistent resize at {seed}"),
        }
    }
    assert!(accepted > 128 && accepted < 256 && rigid > 16 && corrected > 0);
    println!(
        "resize {accepted} accepted, {} rejected, {rigid} rigid islands, {corrected} corrected vertices",
        256 - accepted
    );
    let (mut old, mut new) = garment(48, 2);
    corners(&mut old, &mut new);
    let mut t = old_body.clone();
    let mut u = new_body.clone();
    t.positions[2].z = 0.1;
    u.positions[2].z = 0.1;
    let x = || ad_geometry::resize::resize(&a, &t, &old, &run).unwrap();
    let y = || new_geometry::resize::resize(&b, &u, &new, &run).unwrap();
    same_points(&x().points, &y().points, 256);
    measure("resize_2304", 1, x, y);
    for i in (0..old.faces.len()).step_by(9) {
        old.faces[i].vertices.swap(0, 1);
        new.faces[i].vertices.swap(0, 1);
    }
    let x = || ad_geometry::diagnosis::inspect(&old, &run).unwrap();
    let y = || new_geometry::diagnosis::inspect(&new, &run).unwrap();
    assert_eq!(format!("{:?}", x()), format!("{:?}", y()));
    measure("diagnosis_4418", 1, x, y);
}
