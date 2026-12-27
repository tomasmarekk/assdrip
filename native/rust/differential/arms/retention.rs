//! Exercise the optional fits before strain and contact corrections.
use super::{candidate, original};
use glam::{DMat3, DVec2, DVec3};
use std::sync::atomic::AtomicBool;

fn bits(m: DMat3) -> [u64; 9] {
    m.to_cols_array().map(f64::to_bits)
}

#[test]
fn vest_neckline_and_core_are_decided_after_the_last_batch() {
    for scale in [0.001, 1., 1000.] {
        let hi = scale * DVec3::new(0.20, 0.16, 0.30);
        for sign in [-1., 1.] {
            let mut rim = vec![scale * DVec3::new(0.2, 0., -0.275); 2047];
            for i in 0..12 {
                let z = ((i as f64 + 0.5) / 12. - 0.5) * 0.60;
                for side in [-1., 1.] {
                    let y = if (2..=4).contains(&i) { 0.06 } else { 0. };
                    rim.push(scale * DVec3::new(side * 0.2, y, z));
                    if side != sign || i >= 3 {
                        rim.push(scale * DVec3::new(0., side * 0.16, z));
                    }
                }
            }
            assert!(original::vest(-hi, hi, &rim).is_some());
            rim.resize(4096, rim[0]);
            for extra in [
                DVec3::new(0.2, 0., -0.275),
                DVec3::ZERO,
                DVec3::new(-0.2, 0., -0.125),
                DVec3::new(0., 0.16, -0.30),
            ] {
                rim.push(scale * extra);
                assert_eq!(
                    original::vest(-hi, hi, &rim).map(bits),
                    candidate::vest(-hi, hi, &rim).map(bits)
                );
                rim.pop();
            }
        }
    }
}

#[test]
fn both_sleeve_bands_follow_the_detected_source_axis() {
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    for tip in [0.415_f64.next_down(), 0.415, 0.415_f64.next_up(), 0.47] {
        for band in [0.25, 0.29, 0.32_f64.next_down(), 0.32] {
            for z_up in [false, true] {
                let mut p = vec![DVec3::new(0., -0.42, 0.12); 2044];
                p.push(DVec3::new(0., 0.07, -0.12));
                for s in [-1., 1.] {
                    for (x, y) in [(band, -0.1), (band, 0.06), (tip, -0.18), (0.5, -0.3)] {
                        p.push(DVec3::new(x * s, y, 0.));
                    }
                }
                if z_up {
                    for v in &mut p {
                        *v = 100. * DVec3::new(v.x, v.z, -v.y - 1.6);
                    }
                }
                let a = original::extended_axis(&p, &stop).unwrap();
                let b = candidate::extended_axis(&p, &stop).unwrap();
                assert_eq!(a.map(bits), b.map(bits));
                assert!(candidate::extended_axis(&p, &cancel).is_err());
            }
        }
    }
}

#[test]
fn chest_projection_preserves_every_coordinate_bit_across_scales_and_rows() {
    let rows = (0..=120)
        .map(|i| {
            let t = i as f64 / 120.;
            (
                DVec2::new(0.01 * t, -0.018 * t),
                DVec2::new(0.052 + 0.045 * t, 0.06 - 0.018 * t),
            )
        })
        .collect::<Vec<_>>();
    let target = (DVec3::new(-0.006, -0.03, 0.05), 1.72);
    let mut count = 0;
    for scale in [0.001, 1., 1000.] {
        for radius in [0.05, 0.35] {
            let origin = scale * DVec3::new(0.12, -0.25, 0.031);
            let source = (origin, scale);
            let mut points = (0..8193)
                .map(|i| {
                    let q = DVec3::new(
                        (i % 31) as f64 / 15. - 1.,
                        i as f64 / 8192.,
                        (i % 13) as f64 / 6. - 1.,
                    );
                    origin + scale * DVec3::new(q.x * radius, q.y, q.z * radius)
                })
                .collect::<Vec<_>>();
            // This last vertex changes the global radius and therefore
            // also affects the first batch. Below 0.06 the minimum wins.
            points.push(origin + scale * DVec3::new(radius * 1.1, 0.7, -radius));
            for close in [true, false] {
                assert!(original::chest(&points, source, target, &rows, close, true).is_err());
                assert!(candidate::chest(&points, source, target, &rows, close, true).is_err());
                let original =
                    original::chest(&points, source, target, &rows, close, false).unwrap();
                let candidate =
                    candidate::chest(&points, source, target, &rows, close, false).unwrap();
                assert_eq!(original.len(), points.len());
                assert_eq!(candidate.len(), points.len());
                for (a, b) in original.into_iter().zip(candidate) {
                    assert_eq!(
                        a.to_array().map(f64::to_bits),
                        b.to_array().map(f64::to_bits)
                    );
                    count += 1;
                }
            }
        }
    }
    println!("{count} chest positions compared bit for bit");
}
