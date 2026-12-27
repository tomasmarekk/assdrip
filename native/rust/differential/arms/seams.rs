//! Compare the complete discovery order, not just component membership.
use super::{DVec3, Fixture, candidate, original};
use std::time::Instant;

#[test]
fn shuffled_panels_reuse_topology_and_preserve_every_encounter() {
    let n = 98_304;
    let parts: Vec<_> = (0..n / 24)
        .map(|i| {
            (0..24)
                .map(|k| ((i * 24 + k) * 377) % n)
                .collect::<Vec<_>>()
        })
        .collect();
    for distinct in [257, n - 511, n] {
        let points: Vec<_> = (0..n)
            .map(|i| {
                let id = (i % distinct) as u64;
                let x = if id % 2 == 0 { -0.0 } else { 0.0 };
                DVec3::new(x, f64::from_bits(id / 2), 1.0)
            })
            .collect();
        let mut rust = Vec::new();
        let mut blood = Vec::new();
        for i in 0..34 {
            let old = || {
                let t = Instant::now();
                (original::seam_rows(&points, &parts), t.elapsed())
            };
            let new = || {
                let t = Instant::now();
                (candidate::seam_rows(&points, &parts), t.elapsed())
            };
            let ((expected, r), (actual, b)) = if i % 2 == 0 {
                (old(), new())
            } else {
                let current = new();
                (old(), current)
            };
            assert!(actual.iter().eq(expected.iter().map(Vec::as_slice)));
            if i >= 3 {
                rust.push(r);
                blood.push(b);
            }
        }
        rust.sort_unstable();
        blood.sort_unstable();
        println!(
            "panel seams {distinct} keys out of {n}, 31 pairs, Rust median {:?} p95 {:?}, Blood with host median {:?} p95 {:?}",
            rust[15], rust[29], blood[15], blood[29]
        );
    }
}

fn compare(input: &Fixture) -> Vec<Vec<usize>> {
    let reference = original::connected(input);
    let active = candidate::connected(input);
    assert!(
        active
            .iter()
            .eq(reference.components.iter().map(Vec::as_slice))
    );
    let expected = original::seams(input);
    for existing in [false, true] {
        let actual = candidate::seams(input, existing, false).unwrap();
        assert!(
            actual.iter().eq(expected.iter().map(Vec::as_slice)),
            "{} points, {} triangles, precomputed topology {existing}",
            input.points.len(),
            input.faces.len(),
        );
    }
    expected
}

#[test]
fn matching_coordinates_compare_all_bits_including_the_sign_of_zero() {
    let mut f = Fixture::default();
    for x in [0., -0., 0., f64::from_bits(1), -0.] {
        f.points.push(DVec3::new(x, 1., 2.));
    }
    assert_eq!(compare(&f), [vec![0, 2], vec![1, 4], vec![3]]);
    for existing in [false, true] {
        assert!(candidate::seams(&f, existing, true).is_err());
    }
}

#[test]
fn ordered_triangle_and_seam_bfs_cross_batch_boundaries() {
    for charts in [0, 1, 2, 7, 85, 2048, 8191, 8192, 8193] {
        let mut f = Fixture::default();
        for j in 0..charts {
            let first = f.points.len() as u32;
            let p = |i| DVec3::new(f64::from(i), 0., 0.);
            // A chain, a repeating key, and a disconnected point per chart.
            // Replacing successive-key links by a star changes BFS order.
            f.points.extend([
                p(j),
                p(-1 - j),
                p(j + 1),
                p(j % 13 + 9000),
                p(j + 20000),
                p(j + 30000),
            ]);
            for face in [[2, 0, 3], [3, 5, 4], [3, 0, 2], [4, 5, 5]] {
                f.faces.push(face.map(|id| id + first));
            }
        }
        let rows = compare(&f);
        assert_eq!(rows.iter().map(Vec::len).sum::<usize>(), f.points.len());
    }
}

#[test]
fn raw_panels_match_before_seam_join_and_reuse_the_flat_order() {
    use new_domain::kernel::pattern::ground::Islands;
    use std::{hint::black_box, sync::atomic::AtomicBool};
    let stop = AtomicBool::new(false);
    for stride in [1, 32, 8192] {
        let n = 98_304;
        let mut f = Fixture {
            points: (0..n)
                .map(|i| DVec3::new(f64::from(i % 128), f64::from(i / 128), 0.))
                .collect(),
            ..Default::default()
        };
        for start in (0..n).step_by(stride) {
            for i in start + 2..start + stride as u32 {
                f.faces
                    .extend([[i - 2, i, i - 1], [i - 1, i, i - 2], [i - 2, i - 2, i]]);
            }
        }
        let mesh = candidate::mesh(&f);
        let reference = original::connected(&f);
        let checked = Islands::connected(&mesh, &stop).unwrap();
        assert!(
            checked
                .iter()
                .eq(reference.components.iter().map(Vec::as_slice))
        );
        let mut old = Vec::new();
        let mut compact = Vec::new();
        for i in 0..34 {
            let previous = || {
                let t = Instant::now();
                (new_geometry::Topology::build(black_box(&mesh)), t.elapsed())
            };
            let current = || {
                let t = Instant::now();
                (
                    Islands::connected(black_box(&mesh), &stop).unwrap(),
                    t.elapsed(),
                )
            };
            let ((prior, a), (actual, b)) = if i % 2 == 0 {
                (previous(), current())
            } else {
                let flat = current();
                (previous(), flat)
            };
            assert!(actual.iter().eq(prior.components.iter().map(Vec::as_slice)));
            if i >= 3 {
                old.push(a);
                compact.push(b);
            }
        }
        old.sort_unstable();
        compact.sort_unstable();
        println!(
            "raw components {n} vertices {} faces {} groups, 31 pairs, full topology median {:?} p95 {:?}, flat median {:?} p95 {:?}",
            f.faces.len(),
            reference.components.len(),
            old[15],
            old[29],
            compact[15],
            compact[29]
        );
    }
}

#[test]
fn empty_charts_do_not_renumber_welded_or_isolated_panels() {
    let points = [DVec3::X, DVec3::Y, DVec3::X, DVec3::Z, DVec3::X];
    for gap in [0, 1, 4095, 4096, 4097, 8193] {
        let mut parts = vec![vec![]; 2 * gap + 5];
        for (i, row) in [0, gap + 1, gap + 2, 2 * gap + 3, 2 * gap + 4]
            .into_iter()
            .enumerate()
        {
            parts[row] = vec![i];
        }
        let expected = original::seam_rows(&points, &parts);
        let actual = candidate::seam_rows(&points, &parts);
        assert!(
            actual.iter().eq(expected.iter().map(Vec::as_slice)),
            "gap {gap}"
        );
    }
}
