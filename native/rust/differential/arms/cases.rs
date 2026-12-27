use super::{Fixture, candidate, original};
use glam::{DMat3, DVec3 as P};
use std::f64::consts::TAU;

fn compare(a: &[P], b: &[P]) -> usize {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(
            x.to_array().map(f64::to_bits),
            y.to_array().map(f64::to_bits),
            "point {i}: {x:?} versus {y:?}"
        );
    }
    a.len() * 3
}
impl Fixture {
    fn panel(&mut self, pts: impl IntoIterator<Item = P>) {
        let first = self.points.len() as u32;
        self.points.extend(pts);
        for i in first + 2..self.points.len() as u32 {
            self.faces.push([first, i - 1, i]);
        }
    }

    fn ring(&mut self, n: u32, start: f64, end: f64, at: impl Fn(f64, f64) -> P) {
        const SIDES: u32 = 16;
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let y = start + (end - start) * t;
            for j in 0..=SIDES {
                // Duplicate the first UV seam vertex at the end of the row.
                let angle = TAU * (j % SIDES) as f64 / SIDES as f64;
                let id = self.points.len() as u32;
                self.points.push(at(y, angle));
                if i > 0 && j > 0 {
                    let a = id - SIDES - 2;
                    self.faces.extend([[a, a + 1, id - 1], [a + 1, id, id - 1]]);
                }
            }
        }
    }
}

fn assembly(mode: usize, units: f64, reject: bool) -> Fixture {
    let mut m = Fixture::default();
    for sign in [-1., 1.] {
        let p = |x, y, z| P::new(sign * x, y, z);
        if sign > 0. && reject {
            continue;
        }
        match mode {
            0 => m.panel([p(0.06, 0., -0.08), p(0.11, 0., 0.12), p(0.08, 0.12, -0.01)]),
            1 => {
                m.panel([p(0.04, -0.30, -0.09), p(0.11, -0.29, 0.09), p(0.08, 0., 0.)]);
                m.panel([
                    p(0.24, 0.12, 0.03),
                    p(0.30, 0.30, -0.02),
                    p(0.23, 0.30, 0.04),
                ]);
            }
            2 => {
                m.panel([
                    p(0.04, -0.10, -0.12),
                    p(0.11, -0.89, 0.12),
                    p(0.06, -0.2, 0.),
                ]);
                m.panel([
                    p(0.14, -0.51, 0.09),
                    p(0.20, -0.83, -0.09),
                    p(0.17, -0.62, 0.05),
                ]);
            }
            _ => m.panel([
                p(0.06, -0.07, -1.),
                p(0.13, 0.08, -0.04),
                p(0.09, 0.07, -0.97),
            ]),
        }
    }
    match mode {
        0 => {
            m.panel([
                P::new(-0.06, 0.9, -0.1),
                P::new(0.06, 0.9, 0.1),
                P::new(0., 1., 0.),
            ]);
            m.panel([
                P::new(-0.3, -0.08, -0.54),
                P::new(0.3, 0.08, -0.54),
                P::new(0., 0., -0.8),
            ]);
        }
        1 => m.panel([
            P::new(-0.14, 0.45, -0.10),
            P::new(0.14, 0.45, 0.1),
            P::new(0., 1., 0.),
        ]),
        2 => {
            m.panel([
                P::new(-0.12, -0.58, 0.04),
                P::new(0.12, -0.58, -0.04),
                P::new(0., -1., 0.),
            ]);
            m.panel([
                P::ZERO,
                P::new(0.01, -0.01, 0.),
                P::new(0.01, -0.011, 0.002),
            ]);
            for i in 0..132 {
                let p = P::new(0.08, -0.15 - 0.005 * i as f64, 0.003);
                m.panel([p, p + P::X * 0.002, p + P::Z * 0.002]);
            }
        }
        _ => {
            let mut pts = vec![];
            for sign in [-1., 1.] {
                for y in [-0.025, 0.025] {
                    for z in [-0.028, 0.028] {
                        pts.push(P::new(sign * 0.5, y, z))
                    }
                }
                for z in [-0.09, 0.09] {
                    pts.push(P::new(sign * 0.14, -0.66, z))
                }
                pts.push(P::new(sign * 0.13, -0.17, 0.05));
            }
            pts.push(P::Y * 0.095);
            let r = DMat3::from_rotation_x(0.75);
            m.panel(pts.into_iter().map(|p| r * p * 0.46 + P::Z * 0.115));
            for p in [P::new(0.09, 0.02, -0.94), P::new(0.11, 0., 0.10)] {
                m.panel([p, p + P::Y * 0.005, p + P::X * 0.005]);
            }
        }
    }
    for p in &mut m.points {
        *p *= units;
    }
    m
}

#[test]
fn disconnected_frames() {
    let mut exact = 0;
    for mode in 0..4 {
        for units in [0.01, 0.45, 1., 1.72, 100., 1000.] {
            for reject in [false, true] {
                let m = assembly(mode, units, reject);
                let a = original::assembly(&m, false).unwrap();
                let b = candidate::assembly(&m, false).unwrap();
                assert_eq!(a.is_some(), !reject, "mode {mode}, units {units}");
                assert_eq!(a.is_some(), b.is_some());
                if let Some(a) = a {
                    exact += compare(&a, &b.unwrap());
                }
            }
        }
        let m = assembly(mode, 1., false);
        assert!(original::assembly(&m, true).is_err());
        assert!(candidate::assembly(&m, true).is_err());
    }
    eprintln!("48 assemblies, 24 accepted across four layouts, {exact} bit-exact coordinates");
}

pub(super) fn shirt(kind: usize, facing: f64, turn: usize) -> Fixture {
    let mut m = Fixture::default();
    let short = kind >= 2;
    let padded = kind == 1;
    let width = if padded { 0.20 } else { 0.19 };
    m.ring(80, 0., 1., |y, a| {
        P::new(width * a.cos(), y, 0.14 * a.sin())
    });
    let (x, r) = if padded { (0.29, 0.095) } else { (0.35, 0.068) };
    let start = match kind {
        2 => 0.81,
        3 => 0.56,
        _ => 0.075,
    };
    let end = if short { 0.91 } else { 0.75 };
    for side in [-1., 1.] {
        m.ring(48, start, end, |y, a| {
            let z = if short { 0. } else { facing * (0.6 - y) * 0.18 };
            P::new(side * (x + r * a.cos()), y, z + 0.07 * a.sin())
        });
    }
    if short {
        m.points.push(P::new(0., 1., 0.12 * facing));
        m.points.push(P::new(0., 0.92, -0.12 * facing));
    }
    let basis = match turn {
        0 => DMat3::IDENTITY,
        1 => DMat3::from_cols(P::X, -P::Y, -P::Z),
        _ => DMat3::from_cols(P::X, -P::Z, P::Y),
    };
    for p in &mut m.points {
        *p = basis * *p * [1., 0.27, 100.][turn] + P::new(-0.07, 0.125, -0.28);
    }
    m
}

#[test]
fn hanging_sleeves() {
    let mut exact = 0;
    for kind in 0..4 {
        for facing in [-1., 1.] {
            for turn in 0..3 {
                let m = shirt(kind, facing, turn);
                for depth in [0., -0.06] {
                    let a = original::shirt(&m, kind >= 2, depth, false).unwrap();
                    let b = candidate::shirt(&m, kind >= 2, depth, false).unwrap();
                    assert!(a.is_some(), "kind {kind}, facing {facing}, turn {turn}");
                    let (a, pull) = a.unwrap();
                    let (b, new_pull) = b.unwrap();
                    assert_eq!(pull, if depth == 0. { 0.18 } else { 0.37 });
                    assert_eq!(pull, new_pull);
                    exact += compare(&a, &b);
                }
            }
        }
        let m = shirt(kind, 1., 0);
        assert!(original::shirt(&m, kind >= 2, 0., true).is_err());
        assert!(candidate::shirt(&m, kind >= 2, 0., true).is_err());
    }
    eprintln!(
        "48 hanging shirts, including padded shells and short UV-split cuffs, {exact} bit-exact coordinates"
    );
}

#[test]
fn hanging_yaw_and_cuff_selection() {
    let mut exact = 0;
    let mut accepted = 0;
    for kind in 0..4 {
        for yaw in [-0.62, -0.32, -0.16, 0., 0.16, 0.32, 0.62] {
            let mut m = shirt(kind, 1., 0);
            let rotation = DMat3::from_rotation_y(yaw);
            for p in &mut m.points {
                *p = rotation * *p;
            }
            for short in [false, true] {
                let a = original::shirt(&m, short, 0., false).unwrap();
                let b = candidate::shirt(&m, short, 0., false).unwrap();
                assert_eq!(
                    a.is_some(),
                    b.is_some(),
                    "kind {kind}, yaw {yaw}, short {short}"
                );
                if let Some((points, pull)) = a {
                    let (out, new_pull) = b.unwrap();
                    assert_eq!(pull.to_bits(), new_pull.to_bits());
                    exact += compare(&points, &out);
                    accepted += 1;
                }
            }
        }
    }
    assert_eq!(accepted, 28);
    eprintln!(
        "56 hanging rotations and cuff settings, {accepted} fits, {exact} bit-exact coordinates"
    );
}

#[test]
fn hanging_rim_order_duplicate_faces_and_cancel() {
    let mut exact = 0;
    for left in [0.30, 0.33, 0.36] {
        for offset in [-0.02, 0., 0.02] {
            let mut m = Fixture::default();
            for (x, y) in [(-left, -0.42), (-0.38, -0.42 + offset), (0.33, -0.41)] {
                m.ring(8, y, -0.17, |y, a| {
                    P::new(x + 0.06 * a.cos(), y, 0.06 * a.sin())
                });
            }
            let (tips, weights) = original::rims(&m, false).unwrap().unwrap();
            let (out, mask) = candidate::rims(&m, false).unwrap().unwrap();
            exact += compare(&tips, &out);
            assert!((tips[0].x - if offset <= 0. { 0.38 } else { left }).abs() < 1e-14);
            assert_eq!(weights.len(), mask.len());
            assert!(
                weights
                    .iter()
                    .zip(&mask)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
            exact += weights.len();
            assert!(original::rims(&m, true).is_err());
            assert!(candidate::rims(&m, true).is_err());
            m.faces.extend_from_within(..);
            assert!(original::rims(&m, false).unwrap().is_none());
            assert!(candidate::rims(&m, false).unwrap().is_none());
        }
    }
    eprintln!(
        "9 paired UV rims with height ties, duplicate faces and cancellation, {exact} exact values"
    );
}

#[test]
fn hanging_rims_across_face_batches_and_the_last_sweep() {
    // At 32 rows the two cuffs fill exactly one 2048-face batch.
    // Numbering every third row together limits propagation to three
    // more rows per pass, so the long case reaches the 24-pass limit.
    for rows in [31u32, 32, 33, 161] {
        let mut m = Fixture::default();
        for x in [-0.33, 0.33] {
            m.ring(rows, -0.42, -0.17, |y, a| {
                P::new(x + 0.06 * a.cos(), y, 0.06 * a.sin())
            });
        }
        if rows > 32 {
            m.faces.push([0, 16, 0]); // all corners coincide after joining the seam
            m.faces.reverse();
        }
        if rows == 161 {
            let index =
                |i: u32| (i / 17 % 3) * (m.points.len() as u32 / 3) + (i / 51) * 17 + i % 17;
            let mut reordered = m.points.clone();
            for (i, p) in m.points.iter().enumerate() {
                reordered[index(i as u32) as usize] = *p;
            }
            for face in &mut m.faces {
                *face = face.map(index);
            }
            m.points = reordered;
        }
        let (tips, expected) = original::rims(&m, false).unwrap().unwrap();
        let (actual, weights) = candidate::rims(&m, false).unwrap().unwrap();
        compare(&tips, &actual);
        assert_eq!(expected.len(), weights.len());
        assert!(expected.iter().any(|&w| w > 0. && w < 1.));
        if rows == 161 {
            // Row 72 is first reached on pass 24. Row 75 would need pass 25.
            assert!(expected[24 * 17] > 0.);
            assert_eq!(expected[25 * 17], 0.);
        }
        for (i, (&a, &b)) in expected.iter().zip(&weights).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "row count {rows}, vertex {i}");
        }
    }
}

fn suit(crest: bool, bent: bool, train: bool, units: f64) -> Fixture {
    let mut m = Fixture::default();
    for sign in [-1., 1.] {
        let p = |x, y, z| P::new(sign * x, y, z);
        m.points
            .extend([p(0.055, 1., 0.), p(0.115, 0.79, 0.), p(0.24, 0.57, 0.01)]);
        if crest {
            m.points.extend([p(0.05, 0.91, 0.06), p(0.02, 0.93, -0.05)])
        }
        if bent {
            for i in 0..=70 {
                let center = P::new(0.16, 0.72, -0.05).lerp(P::new(0.32, 0.56, 0.), i as f64 / 70.);
                for j in 0..16 {
                    let a = TAU * j as f64 / 16.;
                    let q = center + P::new(a.cos(), a.cos(), a.sin()) * 0.02;
                    m.points.push(p(q.x, q.y, q.z));
                }
            }
        }
        for x in [0.09, 0.15] {
            for z in [-0.062, 0.078] {
                m.points.push(p(x, 0.002, z))
            }
        }
        if train {
            m.points.push(p(0.38, 0., -0.60))
        }
    }
    for p in &mut m.points {
        *p *= P::new(1., -1., -1.) * units;
    }
    m
}

#[test]
fn normalized_suits_keep_unit_boundaries_clasps_and_bands() {
    let mut matched = 0;
    let mut skipped = 0;
    let mut exact = 0;
    let mut cuffs = 0;
    let mut moved = [0; 2];
    for height in [1.35, 1.6, 1.8, 2.24] {
        let raw = |x, y: f64, z: f64| P::new(x, -y, -z) * height;
        for variant in 0..24 {
            let mut m = suit(false, false, false, height);
            for i in 2..m.points.len() as u32 {
                m.faces.push([0, i - 1, i]);
            }
            let first = m.points.len() as u32;
            let boots = variant < 12;
            let start;
            if boots {
                for side in [-1., 1.] {
                    for [x, y, z] in [
                        [230., -10., -150.],
                        [185., -20., 100.],
                        [170., -400., 75.],
                        [180., -200., -10.],
                    ] {
                        m.points.push(P::new(side * x, y, z));
                    }
                    m.points.push(raw(side * 0.26, 0.01, 0.02));
                }
                start = m.points.len();
                for z in [0., 0.17] {
                    let n = 48 + 4 * variant;
                    m.panel((0..n).map(|i| {
                        let a = TAU * f64::from(i) / f64::from(n);
                        raw(a.cos() * 0.085, a.sin() * 0.09, z)
                    }));
                }
                match variant {
                    2 => m.points[start] = P::ZERO,
                    3 => m.faces.push([0, first, first + 1]),
                    4 => m.faces.push([0, first + 4, first + 9]),
                    5 => m.points.push(P::splat(22.)),
                    6 => m.faces.push([0, start as u32, start as u32 + 1]),
                    7 => m.points[first as usize].y = -700.,
                    8 => m.points[first as usize].z = -340.,
                    _ => {}
                }
            } else {
                m.points.extend([
                    P::new(-0.15, 0.02, -0.75) * height,
                    P::new(0.15, -0.04, -0.76) * height,
                ]);
                for sign in [-1., 1.] {
                    let n = if variant == 13 { 95 } else { 96 };
                    m.panel((0..n).map(|i| {
                        let delta = if i % 2 == 0 { -0.01 } else { 0.01 };
                        raw(0.06 * sign + delta, 0.775 + delta, 0.05 - delta)
                    }));
                }
                start = m.points.len();
                m.panel(
                    (0..24).map(|j| raw(0.12 * f64::from(j) / 23., -0.01, -0.004 * f64::from(j))),
                );
                match variant {
                    14 => m.faces.push([0, first, first + 1]),
                    15 => m.points.push(P::new(0., 0., -0.2) * height),
                    16 => m.points[first as usize].z = -0.96 * height,
                    17 => m.points[start] = raw(-0.01, -0.01, 0.),
                    18 => m.points[start + 23] = raw(0.16, -0.01, -0.092),
                    19 => m.faces.push([0, start as u32, start as u32 + 1]),
                    20 => m.points[first as usize].z = -0.55 * height,
                    21 => m.points.push(raw(0., 0.6, 0.8)),
                    _ => {}
                }
            }
            match (original::normalized(&m), candidate::normalized(&m)) {
                (Some((a, ids)), Some((b, actual))) => {
                    exact += compare(&a, &b);
                    assert_eq!(ids, actual);
                    cuffs += ids.len();
                    matched += 1;
                    moved[usize::from(boots)] += usize::from(a[start].y > 0.4);
                }
                (None, None) => skipped += 1,
                _ => panic!("suit origin mismatch at height {height}, variant {variant}"),
            }
        }
    }
    assert!(skipped > 0 && cuffs > 0 && moved.iter().all(|n| *n > 0));
    eprintln!(
        "96 source suits, {matched} matched, {skipped} skipped, {cuffs} cuffs, {moved:?} chain/band moves, {exact} bit-exact coordinates"
    );
}

#[test]
fn layered_suits() {
    let mut exact = 0;
    for crest in [false, true] {
        for bent in [false, true] {
            for train in [false, true] {
                for units in [1.75, 1750.] {
                    let m = suit(crest, bent, train, units);
                    for (floor, height) in [(0., 1.), (-0.012, 1.67), (0.034, 1.9)] {
                        let a = original::suit(&m, floor, height, false).unwrap();
                        let b = candidate::suit(&m, floor, height, false).unwrap();
                        assert_eq!(a.is_some(), train);
                        assert_eq!(a.is_some(), b.is_some());
                        if let Some(a) = a {
                            assert!(a[0].y >= floor + height);
                            assert!(
                                a[3 + usize::from(crest) * 2 + usize::from(bent) * 1136].y < floor
                            );
                            exact += compare(&a, &b.unwrap());
                        }
                    }
                }
            }
        }
    }
    let m = suit(true, true, true, 1.8);
    assert!(original::suit(&m, 0., 1., true).is_err());
    assert!(candidate::suit(&m, 0., 1., true).is_err());
    eprintln!("48 suits, 24 accepted, {exact} bit-exact coordinates");
}

fn coat(units: f64, depth: f64, rib: f64, blocked: bool) -> Fixture {
    let mut m = Fixture::default();
    for sign in [-1., 1.] {
        let p = |x, y, z| P::new(sign * x, y, z) * units;
        let end = 1.95 + 0.06 * sign;
        m.points.extend([
            p(0.68, -2.5, 0.12),
            p(0.52, 0., sign * 0.5),
            p(0.98, -0.13, 0.),
            p(0.93, -end, depth),
            p(0.91, -end, depth),
        ]);
        if blocked && sign > 0. {
            m.panel([p(0.16, -end, 0.), p(1., -end, 0.), p(0.19, -end + 0.17, 0.)]);
        } else {
            for _ in 0..570 {
                m.panel([
                    p(0.17, -end, 0.18),
                    p(rib, -end + 0.12, -0.12),
                    p(0.29, -end + 0.18, 0.04),
                ]);
                m.panel([
                    p(0.74, -end, depth),
                    p(1., -end + 0.12, -0.10),
                    p(0.95, -end + 0.18, 0.04),
                ]);
            }
        }
        // Include both signs of zero and points in the blended transition.
        for i in 0..=64 {
            let t = i as f64 / 64.;
            m.points.push(p(t, -0.16 - 1.15 * t, depth * t));
        }
    }
    m
}

#[test]
fn dropped_coat_seams() {
    let mut exact = 0;
    for units in [0.01, 1., 1000.] {
        for depth in [-0.08, 0.11] {
            for rib in [0.55, 0.606, 0.688] {
                for blocked in [false, true] {
                    let m = coat(units, depth, rib, blocked);
                    for height in [1.32, 1.812] {
                        let a = original::coat(&m, height, false).unwrap();
                        let b = candidate::coat(&m, height, false).unwrap();
                        assert_eq!(a.is_some(), !blocked);
                        assert_eq!(a.is_some(), b.is_some());
                        if let Some((a, pull)) = a {
                            let (b, other) = b.unwrap();
                            assert_eq!(pull.to_bits(), other.to_bits());
                            exact += compare(&a, &b);
                        }
                    }
                }
            }
        }
    }
    let mut m = coat(1., 0.12, 0.64, false);
    assert!(original::coat(&m, 1.7, true).is_err());
    assert!(candidate::coat(&m, 1.7, true).is_err());
    m.faces.last_mut().unwrap()[2] = m.points.len() as u32;
    assert!(candidate::coat(&m, 1.7, false).is_err());
    eprintln!("72 dropped coats, 36 accepted, {exact} bit-exact coordinates");
}

fn clasp(mode: usize, units: f64, zoom: f64, layout: usize) -> Fixture {
    let mut m = Fixture::default();
    let (front, lo) = if mode == 3 { (-1., -0.18) } else { (1., -0.15) };
    let top = if mode >= 2 { -1.06 } else { -1.115 };
    m.points.extend([
        P::new(-0.2, lo, -1.15),
        P::new(0.2, 0.13, -0.15),
        P::new(0.005, 0.12 * front, top),
        P::new(-0.005, 0.12 * front, top),
    ]);
    m.points.resize(4095, P::new(0.05, 0.02, -0.67));
    for (x, y, z) in [
        (0., 0.21, -1.65),
        (0.005, 0.215, -1.638),
        (0., 0.212, -1.64),
    ] {
        m.points.push(P::new(x, y, z) * zoom)
    }
    for p in &mut m.points {
        *p *= units
    }
    m.faces.resize(2070, [0, 1, 2]);
    match layout {
        0 => m.faces[2069] = [4095, 4096, 4097],
        1 => m.faces[2001..].fill([4095, 4096, 4097]),
        2 => m.faces[2000..].fill([4095, 4096, 4097]),
        3 => m.faces[2069] = [4095, 4096, 2],
        _ => {}
    }
    m
}

#[test]
fn arm_weights_require_a_complete_rig_and_six_close_samples_per_side() {
    let mut matched = 0;
    for scale in [0.01, 1., 1000.] {
        let elbow = P::new(0.3, 0.1, 0.) * scale;
        let wrist = P::new(0.55, 0.2, 0.) * scale;
        let limb = Some([P::ZERO, elbow, wrist]);
        let mid = elbow.lerp(wrist, 0.42);
        let radius = (0.16 * elbow.distance_squared(wrist)).sqrt();
        for rig in [[limb; 2], [None, limb], [limb, None], [None; 2]] {
            for z in [0., radius.next_down(), radius, radius.next_up()] {
                for n in [5, 6, 8] {
                    let mut points = vec![mid.with_x(-mid.x); 6];
                    points.extend(std::iter::repeat_n(mid.with_z(z), n));
                    let expected = original::forearms(&points, rig);
                    assert_eq!(candidate::forearms(&points, rig), expected);
                    if z == 0. {
                        assert_eq!(expected, n >= 6 && rig == [limb; 2]);
                    }
                    matched += 1;
                }
            }
        }
    }
    eprintln!("{matched} forearm proximity and partial rig decisions matched");
}

#[test]
fn distant_fastening() {
    let mut exact = 0;
    for mode in 0..4 {
        for units in [0.01, 1., 1000.] {
            for zoom in [1., 10.] {
                for layout in 0..5 {
                    let m = clasp(mode, units, zoom, layout);
                    let a = original::clasp(&m, mode, false).unwrap();
                    let b = candidate::clasp(&m, mode, false).unwrap();
                    assert_eq!(a.is_some(), layout <= 1);
                    assert_eq!(a.is_some(), b.is_some());
                    if let Some(a) = a {
                        assert_ne!(a[4096], m.points[4096]);
                        exact += compare(&a, &b.unwrap());
                    }
                }
            }
        }
    }
    let mut m = clasp(0, 1., 1., 0);
    assert!(original::clasp(&m, 0, true).is_err());
    assert!(candidate::clasp(&m, 0, true).is_err());
    m.faces.last_mut().unwrap()[2] = m.points.len() as u32;
    assert!(candidate::clasp(&m, 0, false).is_err());
    eprintln!("120 fasteners, 48 accepted, {exact} bit-exact coordinates");
}

fn loose(tilt: f64, layout: usize, ornament: bool) -> Fixture {
    let mut m = Fixture::default();
    m.ring(38, -1., -0.03, |y, a| {
        P::new((0.2 - y * 0.12) * a.sin(), y, 0.14 * a.cos())
    });
    for sign in [-1., 1.] {
        if sign < 0. && layout == 1 {
            continue;
        }
        let p = |x, y, z| P::new(x * sign, y, z);
        m.ring(55, -0.65, -0.095, |y, a| {
            p(0.24 - y * 0.09 + 0.036 * a.sin(), y, 0.04 * a.cos())
        });
        if sign > 0. && layout == 2 {
            m.panel([p(0.45, -0.6, 0.), p(0.44, -0.10, 0.), p(0.46, -0.1, 0.02)])
        }
        if ornament {
            m.panel([
                p(0.31, -0.70, 0.01),
                p(0.295, -0.705, 0.02),
                p(0.315, -0.69, -0.015),
            ])
        }
    }
    for p in &mut m.points {
        *p = DMat3::from_rotation_y(tilt) * *p + P::new(0.024, 0., -0.038)
    }
    m
}

#[test]
fn loose_outfit_panels() {
    let mut exact = 0;
    for tilt in [-0.411, -0.013, 0., 0.55] {
        for layout in 0..3 {
            for ornament in [false, true] {
                let m = loose(tilt, layout, ornament);
                for height in [1.32, 1.812, 2.1] {
                    let a = original::loose(&m, height, false).unwrap();
                    let b = candidate::loose(&m, height, false).unwrap();
                    assert_eq!(a.is_some(), layout == 0);
                    assert_eq!(a.is_some(), b.is_some());
                    if let Some(a) = a {
                        exact += compare(&a, &b.unwrap());
                    }
                }
            }
        }
    }
    let m = loose(-0.03, 0, true);
    assert!(original::loose(&m, 1.7, true).is_err());
    assert!(candidate::loose(&m, 1.7, true).is_err());
    eprintln!("72 outfits with loose sleeves, 24 accepted, {exact} bit-exact coordinates");
}

#[test]
fn normalization_and_registration_resume_at_their_exact_boundaries() {
    for count in [2047, 2048, 2049, 4096, 4097] {
        let mut mesh = suit(false, false, false, 1.8);
        mesh.points
            .extend([P::new(-0.3, 0.1, -1.35), P::new(0.3, -0.2, -1.36)]);
        mesh.faces.resize(count, [0, 1, 2]);
        let (expected, ids) = original::normalized(&mesh).unwrap();
        let (actual, gloves) = candidate::normalized(&mesh).unwrap();
        compare(&expected, &actual);
        assert_eq!(ids, gloves);

        let mut mesh = suit(true, false, true, 1.8);
        mesh.points.resize(count, P::new(-0.02, -0.85, 0.02));
        let expected = original::suit(&mesh, -0.012, 1.67, false).unwrap().unwrap();
        let actual = candidate::suit(&mesh, -0.012, 1.67, false)
            .unwrap()
            .unwrap();
        assert_eq!(compare(&expected, &actual), 3 * count);
    }
}
