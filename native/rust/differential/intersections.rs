//! Compare the order of every new self-intersection after a pose change.
use glam::DVec3;
use std::{hint::black_box, sync::atomic::AtomicBool};

pub fn compare() {
    let mut next = super::coordinates();
    let mut matches = 0;
    let mut pairs = 0;
    let stop = AtomicBool::new(false);
    for seed in 0..1024 {
        let n = seed % 151 + 2;
        let mut points = Vec::new();
        let mut faces = Vec::new();
        let mut changed = Vec::new();
        for i in 0..n {
            let p = DVec3::new(i as f64 * 2., 0., 0.);
            points.extend([p, p + DVec3::X, p + DVec3::Y]);
            faces.push([i * 3, i * 3 + 1, i * 3 + 2]);
            for _ in 0..3 {
                changed.push(DVec3::new(
                    next(),
                    next(),
                    match seed % 7 {
                        0 => 0.,
                        1 => next() * 1e-8,
                        2 => next() * 1e-7,
                        _ => next(),
                    },
                ));
            }
        }
        let (before, after) = super::meshes(points, faces);
        let mut a = ad_geometry::contact::SelfGuard::new(&before, &stop).unwrap();
        let mut b = new_geometry::contact::SelfGuard::new(&after, &stop).unwrap();
        assert_eq!(a.initial(), 0);
        assert_eq!(a.initial(), b.initial());
        let mut ra = vec![];
        let mut rb = vec![];
        let count = a
            .visit_new_pairs(&changed, &stop, |x, y| ra.push((x.0, y.0)))
            .unwrap();
        let count2 = b
            .visit_new_pairs(&changed, &stop, |x, y| rb.push((x.0, y.0)))
            .unwrap();
        assert_eq!(count, count2, "seed={seed}");
        assert!(ra == rb, "ordered hit list differs at seed={seed}");
        pairs += n * (n - 1) / 2;
        matches += count;
    }
    parallel_pairs(&stop);
    println!("self intersections: 1024 poses, {pairs} possible pairs, {matches} matched hits");
}

// Exercise the worker cut on a non-power-of-two tree. Eighteen identical
// faces per tile exceed the bounded parallel hit cache, forcing an ordered
// handoff to serial traversal while preserving all previously gathered hits.
fn parallel_pairs(stop: &AtomicBool) {
    let n = 32_769u32;
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for i in 0..n {
        let p = DVec3::X * (2 * i) as f64;
        points.extend([p, p + DVec3::X, p + DVec3::Y]);
        faces.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    let (old, new) = super::meshes(points, faces);
    let mut a = ad_geometry::contact::SelfGuard::new(&old, stop).unwrap();
    let mut b = new_geometry::contact::SelfGuard::new(&new, stop).unwrap();
    assert_eq!((a.initial(), b.initial()), (0, 0));
    for size in [2, 18] {
        let mut pose = Vec::new();
        for i in 0..n {
            let p = DVec3::X * (2 * (i / size)) as f64;
            pose.extend([p, p + DVec3::X, p + DVec3::Y]);
        }
        let mut left = Vec::new();
        let mut right = Vec::new();
        let expected = (0..n).map(|i| (i % size) as usize).sum::<usize>();
        assert_eq!(
            a.visit_new_pairs(&pose, stop, |x, y| left.push((x.0, y.0)))
                .unwrap(),
            expected
        );
        assert_eq!(
            b.visit_new_pairs(&pose, stop, |x, y| right.push((x.0, y.0)))
                .unwrap(),
            expected
        );
        assert!(left == right && right.len() == expected);
        println!("parallel self intersections: {n} faces, {expected} identical ordered pairs");
    }
}

pub fn benchmark() {
    let stop = AtomicBool::new(false);
    // Include a parallel scan above the 32,768 face threshold.
    for n in [32, 112, 160] {
        let (old, new) = super::grid(n);
        println!("vertices={} faces={}", old.positions.len(), old.faces.len());
        let a = ad_geometry::contact::Scanner::new(&old, &old, 0.001, &stop).unwrap();
        let b = new_geometry::contact::Scanner::new(&new, &new, 0.001, &stop).unwrap();
        assert_eq!(a.cloth_pairs(&stop).unwrap(), b.cloth_pairs(&stop).unwrap());
        super::measure(
            "cloth_pairs",
            1,
            || a.cloth_pairs(black_box(&stop)).unwrap(),
            || b.cloth_pairs(black_box(&stop)).unwrap(),
        );
    }
}
