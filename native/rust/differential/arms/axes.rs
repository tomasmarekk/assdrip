//! Compare the actual source frame selectors and the transformed vertices,
//! including handedness, signed zero, branch thresholds and angle overrides.
use super::{Fixture, candidate, original};
use glam::{DMat3, DVec2, DVec3};

fn compare(lo: DVec3, hi: DVec3, points: &[DVec3]) {
    let bits = |m: DMat3| m.to_cols_array().map(f64::to_bits);
    let a = original::axes(lo, hi, points);
    let b = candidate::axes(lo, hi, points);
    for (i, (expected, actual)) in a.into_iter().zip(b).enumerate() {
        assert_eq!(
            expected.map(bits),
            actual.map(bits),
            "axis {i}, bounds {lo:?} .. {hi:?}, {} points, {expected:?} vs {actual:?}",
            points.len()
        );
    }
}

#[test]
fn source_extent_cues_and_thresholds() {
    let mut state = 0xedb8_8321u32;
    let mut random = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(state) / f64::from(u32::MAX)
    };
    let mut tested = 0;
    for scale in [0.001, 1., 1000.] {
        for &r in &[
            0.0_f64, 0.2, 0.44, 0.85, 0.9, 0.94, 1.05, 1.12, 1.3, 1.32, 1.42, 2.1, 8.,
        ] {
            for ratio in [r.next_down(), r, r.next_up()] {
                for span in [
                    DVec3::new(ratio, 1., 1.),
                    DVec3::new(1., ratio, 1.),
                    DVec3::new(1., 1., ratio),
                    DVec3::new(1., 0.4, ratio),
                ] {
                    let span = span.abs() * scale;
                    for center in [
                        DVec3::ZERO,
                        DVec3::new(-0.035, -0.035, -1.5) * scale,
                        DVec3::new(0.16, 0., -ratio) * scale,
                        DVec3::new(ratio, 0., 0.) * scale,
                    ] {
                        let lo = center - 0.5 * span;
                        let hi = center + 0.5 * span;
                        let mut points = vec![lo, hi];
                        for _ in 0..24 {
                            points.push(lo + DVec3::new(random(), random(), random()) * span);
                        }
                        compare(lo, hi, &points);
                        tested += 1;
                    }
                }
            }
        }
        // Opposed cue strengths cover the outfit precedence rule. Both
        // arms must clear the threshold before sleeves can flip the frame.
        for sign in [-1., 1.] {
            for x in [0.035, 0.05, 0.15, 0.2, 0.25, 0.28, 0.42, 0.46] {
                for diff in [0., 0.035, 0.05, 0.15, 0.16, 0.26] {
                    let mut points = vec![];
                    for side in [-1., 1.] {
                        for (u, z) in [(0.01, -0.4), (0.01 + diff, 0.4), (x, -0.35), (0.46, 0.35)] {
                            points.push(scale * DVec3::new(u * side, 0., z * sign));
                        }
                        let extent = DVec3::new(0.5, 0.1, 0.5) * scale;
                        compare(-extent, extent, &points);
                        tested += 1;
                    }
                }
            }
        }
    }
    println!(
        "{} source frame decisions compared by column bits",
        tested * 10
    );
}

#[test]
fn repeated_waistcoat_fasteners_and_recessed_neckline() {
    for sign in [-1., 1.] {
        for shoulder in [0.11, 0.18, 0.36, 0.5] {
            for scale in [0.01, 1., 100.] {
                let size = DVec3::new(0.42, 0.34, 0.56) * scale;
                for count in [23, 24, 25, 32] {
                    for other in [0, 8, 9] {
                        let mut points = vec![];
                        for x in [-1., 1.] {
                            for (width, y, z) in [
                                (0.50, -0.5, -0.5),
                                (0.5, shoulder, -0.5),
                                (0.38, 0.5, 0.5),
                                (0.38, -0.5, 0.5),
                            ] {
                                points.push(size * DVec3::new(x * width, sign * y, z));
                            }
                        }
                        for z in [-0.25, -0.08, 0.1, 0.28] {
                            for (n, s) in [(count, sign), (other, -sign)] {
                                points.extend(std::iter::repeat_n(
                                    size * DVec3::new(0., 0.4 * s, z),
                                    n,
                                ));
                            }
                            compare(-0.5 * size, 0.5 * size, &points);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn skirt_channel_overrides_the_short_wide_box() {
    // A wide, shallow skirt with a waist opening on either vertical axis.
    // The second sample crosses the channel scanner's batch boundary.
    for around in [32, 832] {
        for axis in [DVec3::Y, DVec3::Z, -DVec3::Y, -DVec3::Z] {
            let mut points = vec![];
            for h in 0..10 {
                let t = f64::from(h) / 9.;
                let radius = 0.6 - t * 0.19;
                for i in 0..around {
                    let angle = std::f64::consts::TAU * f64::from(i) / f64::from(around);
                    let (s, c) = angle.sin_cos();
                    points.push(
                        axis * (0.65 + t * 0.41)
                            + DVec3::X * (radius * c)
                            + axis.cross(DVec3::X) * (radius * s),
                    );
                }
            }
            let lo = points.iter().copied().reduce(DVec3::min).unwrap();
            let hi = points.iter().copied().reduce(DVec3::max).unwrap();
            compare(lo, hi, &points);
            assert_eq!(original::axes(lo, hi, &points)[1].unwrap() * axis, DVec3::Y);
        }
    }
}

#[test]
fn five_leg_slices_and_manual_angles() {
    let aligned: Vec<_> = [-0.2, -0.04, 0.04, 0.2]
        .into_iter()
        .map(|x| DVec2::new(x, 0.))
        .collect();
    for mask in 0..32_u32 {
        for half_gap in [0.0059, 0.006, 0.0061, 0.01, 0.04] {
            let mut rows = vec![aligned.clone(); 121];
            for (i, index) in [10, 17, 24, 31, 38].into_iter().enumerate() {
                if mask & (1 << i) != 0 {
                    rows[index] = [0.2, -half_gap, 0.08, half_gap, -0.2]
                        .into_iter()
                        .map(|depth| DVec2::new(0., depth))
                        .collect();
                } else {
                    rows[index].truncate(i);
                }
            }
            for requested in 0..=8 {
                let a = original::yaw(rows.clone(), requested).map_err(|e| e.to_string());
                let b = candidate::yaw(rows.clone(), requested).map_err(|e| e.to_string());
                assert_eq!(a, b, "mask {mask}, gap {half_gap}, turns {requested}");
                if half_gap == 0.04 && requested == 0 {
                    assert_eq!(a.unwrap(), u8::from(mask.count_ones() >= 3));
                }
            }
        }
    }
}

#[test]
fn transformed_source_across_batches_preserves_signed_zero() {
    let axes = [
        None,
        Some(DMat3::IDENTITY),
        Some(DMat3::from_cols(DVec3::Y, -DVec3::Z, -DVec3::X)),
        Some(DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)),
    ];
    for n in [0, 1, 8191, 8192, 8193, 16_501] {
        let f = Fixture {
            points: (0..n)
                .map(|i| {
                    DVec3::new(
                        if i % 2 == 0 {
                            -0.
                        } else {
                            0.001 * f64::from(i)
                        },
                        if i % 3 == 0 { 0. } else { -2. },
                        if i % 5 == 0 { -0. } else { 3. },
                    )
                })
                .collect(),
            faces: vec![],
        };
        for axis in axes {
            for turns in [0, 1, 2, 3, 7, 255] {
                let a = original::apply(&f, axis, turns);
                let b = candidate::apply(&f, axis, turns);
                assert_eq!(a.len(), b.len());
                for (p, q) in a.iter().zip(b) {
                    assert_eq!(
                        p.to_array().map(f64::to_bits),
                        q.to_array().map(f64::to_bits)
                    );
                }
            }
        }
    }
}

#[test]
fn borrowed_orient_flip_and_realign_match_each_intermediate() {
    use new_domain::kernel::pattern::orientation;
    use std::sync::atomic::AtomicBool;

    let mut input = Fixture::default();
    let values = [
        -0.,
        0.,
        -f64::from_bits(1),
        f64::from_bits(1),
        -0.035,
        6.27,
        -1.381e200,
    ];
    for x in values {
        for y in values {
            for z in values {
                input.points.push(DVec3::new(x, y, z));
            }
        }
    }
    input.points = input.points.iter().copied().cycle().take(8193).collect();
    let stop = AtomicBool::new(false);
    let same = |a: &[DVec3], b: &[DVec3]| {
        assert_eq!(a.len(), b.len());
        for (i, (p, q)) in a.iter().zip(b).enumerate() {
            assert_eq!(
                p.to_array().map(f64::to_bits),
                q.to_array().map(f64::to_bits),
                "point {i}"
            );
        }
    };
    for up in [
        DVec3::X,
        -DVec3::X,
        DVec3::Y,
        -DVec3::Y,
        DVec3::Z,
        -DVec3::Z,
    ] {
        let side = if up.x == 0. { DVec3::X } else { DVec3::Y };
        let axis = DMat3::from_cols(side, up, side.cross(up)).transpose();
        let mut a = original::apply(&input, Some(axis), 0);
        let mut b = input.points.clone();
        orientation::apply(&mut b, Some(axis), 0, &stop).unwrap();
        for flip in [false, true] {
            if flip {
                for p in a.iter_mut().chain(&mut b) {
                    *p *= DVec3::new(1., -1., -1.);
                }
            }
            same(&a, &b);
            for yaw in [-0.62, -0.16, -0., 0., 0.16, 0.62] {
                let rotation = DMat3::from_rotation_y(yaw);
                let old: Vec<_> = a.iter().map(|&p| rotation * p).collect();
                let mut new = b.clone();
                orientation::apply(&mut new, Some(rotation), 0, &stop).unwrap();
                same(&old, &new);
            }
        }
    }
}
