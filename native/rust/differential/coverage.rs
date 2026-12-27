//! Differential coverage of the original body across bind and animated poses.
use super::{measure, meshes};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn panel(w: u32, span: f64, z: f64, variant: usize) -> (ad_domain::Mesh, new_domain::Mesh) {
    let coordinate = |i: u32| (i as f64 / (w - 1) as f64 - 0.5) * span;
    let mut points: Vec<_> = (0..w * w)
        .map(|i| {
            let x = coordinate(i % w);
            let y = coordinate(i / w);
            let fold = if variant & 1 == 0 {
                0.
            } else {
                0.015 * (40. * x).sin() * (18. * y).cos()
            };
            DVec3::new(x, y, z + fold)
        })
        .collect();
    let mut ids = Vec::new();
    for y in 1..w {
        for x in 1..w {
            if variant & 2 != 0 && x == w / 2 && y == w / 2 {
                continue;
            }
            let p = y * w + x;
            for mut face in [[p - w - 1, p - w, p], [p - w - 1, p, p - 1]] {
                if variant & 4 != 0 && x >= w / 2 {
                    // Simulate duplicated positions along UV islands.
                    for id in &mut face {
                        let position = points[*id as usize];
                        *id = points.len() as u32;
                        points.push(position);
                    }
                }
                if variant & 8 != 0 && (x + y) % 11 == 0 {
                    ids.push(face);
                }
                ids.push(face);
            }
        }
    }
    meshes(points, ids)
}

pub fn compare() {
    let stop = AtomicBool::new(false);
    let mut tested = 0;
    let mut covered = 0;
    let mut frames = 0;
    for seed in 0..96 {
        let w = 7 + (seed * 13 % 36) as u32;
        let z = [0.009, 0.0, 0.035, 0.035f64.next_up(), -0.001, 0.018][seed % 6];
        let (body, next_body) = panel(w, 0.18, 0., 0);
        let (cloth, next_cloth) = panel(w + 1, 0.2, z, seed % 16);
        let mut motion = vec![0; cloth.positions.len()];
        if seed % 3 == 0 {
            motion[cloth.positions.len() / 2] = 255
        }
        if seed % 11 == 0 {
            motion.clear()
        }
        let left = ad_geometry::coverage::fitted_faces(&body, &cloth, &motion, &stop).unwrap();
        let right =
            new_geometry::coverage::fitted_faces(&next_body, &next_cloth, &motion, &stop).unwrap();
        assert_eq!(left, right, "bind mask seed {seed}");
        tested += left.len();
        covered += left.iter().filter(|v| **v).count();

        let mut a: Vec<_> = (0..body.faces.len())
            .map(|i| (i + seed) % 307 != 0)
            .collect();
        let mut b = a.clone();
        let mut progress_a = Vec::new();
        let mut progress_b = Vec::new();
        let pose = |i: usize| {
            let warp = |p: &DVec3| DVec3::new(p.x, p.y, p.z + 0.008 * (i as f64 * p.y * 20.).sin());
            let cloth_at = |p: &DVec3| {
                let mut v = warp(p);
                if i == 2 && seed % 4 == 0 && p.x >= 0. {
                    v.z += 0.041
                }
                if i == 1 && seed % 5 == 0 {
                    v.x += 0.012
                }
                v
            };
            (
                body.positions.iter().map(warp).collect::<Vec<_>>(),
                cloth.positions.iter().map(cloth_at).collect::<Vec<_>>(),
            )
        };
        ad_geometry::coverage::covered_faces(
            &body,
            &cloth,
            &motion,
            &mut a,
            (0..3).map(|i| Ok(pose(i))),
            &stop,
            |n| progress_a.push(n),
        )
        .unwrap();
        new_geometry::coverage::covered_faces(
            &next_body,
            &next_cloth,
            &motion,
            &mut b,
            (0..3).map(|i| Ok(pose(i))),
            &stop,
            |n| progress_b.push(n),
        )
        .unwrap();
        assert_eq!(a, b, "animated mask seed {seed}");
        assert_eq!(progress_a, progress_b);
        assert_eq!(progress_a, [1, 2, 3]);
        tested += a.len();
        covered += a.iter().filter(|v| **v).count();
        frames += progress_a.len();
    }
    assert!(covered > 0 && covered < tested);
    println!(
        "Coverage 96 bind and 96 animated masks, {frames} frames, {tested} decisions, {covered} covered, identical progress"
    );
    let (body, next_body) = panel(64, 0.18, 0., 0);
    let (cloth, next_cloth) = panel(65, 0.20, 0.016, 3);
    let old = || ad_geometry::coverage::fitted_faces(&body, &cloth, &[], &stop).unwrap();
    let new = || new_geometry::coverage::fitted_faces(&next_body, &next_cloth, &[], &stop).unwrap();
    assert_eq!(old(), new());
    println!("Coverage timing, three warm-ups, 31 alternating paired samples, nearest-rank p95");
    measure("fitted_faces, 7938 body and 8190 cloth faces", 1, old, new);
}
