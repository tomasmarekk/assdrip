#![allow(dead_code, unused_imports)]
use glam::{DMat3, DMat4, DVec3};
use std::sync::atomic::AtomicBool;
mod old {
    include!("old_arms.rs");
}
mod new {
    include!("new_arms.rs");
}
struct Profile {
    body: Mesh,
    rig: Rig,
}
struct Mesh {
    positions: Vec<DVec3>,
}
struct Rig(Vec<Bone>);
struct Bone {
    name: String,
    bind: DMat4,
}
struct Topology {
    components: Vec<Vec<usize>>,
}
type Result<T> = std::result::Result<T, ad_interchange::Error>;
mod ad_interchange {
    pub type Error = super::ad_geometry::Failure;
}
mod ad_geometry {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Failure {
        Cancelled,
        InvalidInput,
    }
    pub fn check(stop: &std::sync::atomic::AtomicBool) -> std::result::Result<(), Failure> {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    }
}
mod author {
    pub fn failure(f: super::ad_geometry::Failure) -> super::ad_interchange::Error {
        f
    }
}
fn split(points: &[DVec3]) -> Topology {
    let mut components = vec![vec![]; 4];
    for (i, p) in points.iter().enumerate() {
        let panel = 2 * usize::from(p.y < -0.45) + usize::from(p.x > 0.);
        components[panel].push(i);
    }
    components.retain(|g| !g.is_empty());
    Topology { components }
}

#[derive(Debug, PartialEq)]
struct Landmarks {
    orientation: Option<(DMat3, Option<f64>)>,
    short: Option<(DMat3, f64)>,
    crown: bool,
    brim: bool,
    boots: bool,
    ankles: Option<f64>,
    hands: Option<[(DVec3, DMat3, DVec3); 2]>,
    panels: Vec<bool>,
}
#[derive(Clone, Copy)]
struct Pattern {
    high: f64,
    low: f64,
    cuff: f64,
    straighten: f64,
    turns: u8,
    pose: Option<()>,
    skip_correction: bool,
}
fn ramp(a: f64, b: f64, v: f64) -> f64 {
    let x = ((v - a) / (b - a)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}
fn wearer(case: u32) -> Profile {
    let mut positions = vec![];
    let height = 1.61 + (case % 19) as f64 * 0.011;
    for t in 0..=165 {
        for j in 0..16 {
            let a = j as f64 * std::f64::consts::TAU / 16.;
            positions.push(DVec3::new(
                a.sin() * 0.13,
                (t as f64 / 165.) * height - 0.002,
                a.cos() * 0.134 + 0.001,
            ));
        }
    }
    let mut rig = Vec::new();
    for (suffix, sign) in [("_r", -1.), ("_l", 1.)] {
        for (name, x, y, z) in [
            ("upperarm", 0.15, 0.784, 0.01),
            ("lowerarm", 0.32, 0.64, -0.012),
            ("hand", 0.43, 0.52, 0.051),
            ("middle_03", 0.51, 0.475, 0.057),
        ] {
            if case % 11 == 4 && suffix == "_r" && name == "hand" {
                continue;
            }
            if case % 13 == 3 && name == "middle_03" {
                continue;
            }
            let v = DVec3::new(sign * (x + 0.005 * (case % 9) as f64), height * y, z);
            rig.push(Bone {
                name: format!("{name}{suffix}"),
                bind: DMat4::from_translation(v),
            });
        }
    }
    Profile {
        body: Mesh { positions },
        rig: Rig(rig),
    }
}
fn raw(case: u32, kind: u8, n: usize) -> (Mesh, Vec<bool>) {
    let mut points = Vec::new();
    let mut mask = Vec::new();
    let mut add = |p: DVec3, flag: bool| {
        points.push(p);
        mask.push(flag);
    };
    let mut state = 4471279u64 + case as u64;
    let mut rnd = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 12) as f64 / 4503599627370496.
    };
    for side in [-1., 1.] {
        let pos = |x: f64, y: f64, z: f64| DVec3::new(side * x, y, z);
        if kind == 0 {
            let depth = [0.44, 0.635, 0.885][(case % 3) as usize];
            let rise = if case % 11 == 6 { 0.52 } else { 0.03 };
            add(pos(0.33, rise, 0.), false);
            add(pos(0.27, -1.23, depth * 0.5), false);
            add(pos(0.27, -1.23, -depth * 0.5), false);
            for i in 0..(n / 2) {
                let u = i as f64 / (n / 2 - 1) as f64;
                let x = 0.36 + 0.64 * u;
                let shoulder = if u < 0.16 { -0.05 } else { -0.18 };
                let y = shoulder - u * 0.4 + (rnd() - 0.5) * 0.1;
                let z = (rnd() - 0.5) * 0.14;
                if case % 17 != 5 || !(0.36..=0.72).contains(&u) {
                    add(pos(x, y, z), true);
                }
            }
        } else if kind == 1 {
            let horiz = case.is_multiple_of(4);
            let range = if case % 9 == 3 {
                0.46
            } else if case.is_multiple_of(3) {
                0.25
            } else {
                0.39
            };
            for i in 0..(n / 4) {
                let u = i as f64 / (n / 4 - 1) as f64;
                let x = 0.086 + u * (range - 0.086);
                let y = if horiz { -0.078 } else { -0.083 - u * 0.313 };
                add(
                    pos(x, y + (rnd() - 0.5) * 0.043, (rnd() - 0.5) * 0.04),
                    true,
                );
                add(
                    pos(
                        0.079 + (rnd() - 0.5) * 0.061,
                        -0.46 - u * 0.54,
                        (rnd() - 0.49) * 0.12,
                    ),
                    false,
                );
            }
        } else {
            let dz = if case % 11 == 7 {
                0.11
            } else {
                0.0023 * (case % 21) as f64
            };
            for i in 0..(n / 4) {
                let u = i as f64 / (n / 4 - 1) as f64;
                let x = 0.163 + (rnd() - 0.5) * 0.028;
                add(
                    pos(x, -0.179 - 0.281 * u, side * dz + (rnd() - 0.5) * 0.03),
                    true,
                );
                add(
                    pos(
                        0.070 + (rnd() - 0.5) * 0.061,
                        -0.12 - u * 0.88,
                        (rnd() - 0.49) * 0.10,
                    ),
                    false,
                );
            }
        }
    }
    if kind == 2 {
        // The original fixture bypassed panel classification and its
        // random depth spanned only 0.03. Append two samples per sleeve
        // outside the measured bands, keeping all original point indices.
        for side in [-1., 1.] {
            for z in [-0.021, 0.021] {
                add(DVec3::new(0.163 * side, -0.211, z), true);
            }
        }
    }
    (Mesh { positions: points }, mask)
}
fn check(a: &[DVec3], b: &[DVec3], case: u32, kind: u8, max: &mut f64, differ: &mut usize) {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let d = (*x - *y).abs().max_element();
        *max = max.max(d);
        *differ += usize::from(x != y);
        assert!(
            x.to_array().map(f64::to_bits) == y.to_array().map(f64::to_bits),
            "case={case} kind={kind} i={i} old={x:?} vs new={y:?} diff={d:e}"
        );
    }
}
use super::measure;

fn compare_landmarks(profile: &Profile, case: u32) {
    let jitter = (case % 19) as f64 * 0.0007;
    let mut groups = Vec::new();
    let mut points = Vec::new();
    let mut add = |p: &[DVec3]| {
        let start = points.len();
        points.extend_from_slice(p);
        groups.push((start..points.len()).collect::<Vec<_>>());
    };
    match case % 8 {
        0 => {
            add(&[DVec3::new(-0.2, -1.6, -0.13), DVec3::new(0.2, jitter, 0.14)]);
        }
        1 => {
            add(&[DVec3::Y, DVec3::Y * 2.]);
            for (height, x) in [(0.13, 0.31), (0.56, 0.17 + jitter), (0.78, 0.2)] {
                add(&[
                    DVec3::new(-x, 1. + height, -0.15),
                    DVec3::new(x, 1. + height, 0.15),
                ]);
            }
        }
        2 => {
            add(&[DVec3::new(-0.16, -0.09, -0.12), DVec3::new(0.16, 0., 0.15)]);
            add(&[
                DVec3::new(-0.06, -0.16 + jitter, -0.02),
                DVec3::new(0.06, -0.16, -0.02),
            ]);
        }
        3 => {
            add(&[
                DVec3::new(-0.06, -0.05, 0.),
                DVec3::new(jitter, 0., 0.),
                DVec3::new(0.06, -0.05, 0.),
            ]);
            add(&[DVec3::new(-0.19, -0.19, 0.), DVec3::new(0.19, -0.19, 0.)]);
        }
        4 => {
            add(&[DVec3::NEG_Y]);
            for side in [-1., 1.] {
                add(&[
                    DVec3::new(0.03 * side, -0.87 + jitter, 0.04),
                    DVec3::new(0.12 * side, -0.82, -0.05),
                    DVec3::new(0.08 * side, -0.36, -0.03),
                ]);
            }
        }
        5 => {
            for side in [-1., 1.] {
                add(&[
                    DVec3::new(0.04 * side, -1., 0.11),
                    DVec3::new(0.12 * side, -0.9, -0.046 + jitter),
                ]);
            }
        }
        6 => {
            for side in [-1., 1.] {
                add(&[
                    DVec3::new(0.24 * side, -0.3, -0.031),
                    DVec3::new(0.35 * side, -0.42, 0.04 + jitter),
                ]);
            }
        }
        _ => {
            for side in [-1., 1.] {
                add(&[
                    DVec3::new(0.15 * side, -0.10, 0.),
                    DVec3::new(0.27 * side, -0.66 + jitter, 0.),
                ]);
            }
            add(&[DVec3::new(0.18, -0.65, 0.), DVec3::new(0., -0.8, 0.)]);
        }
    }
    if case % 11 == 1 {
        groups = vec![(0..points.len()).collect()];
    }
    let narrow = case % 3 != 1;
    assert_eq!(
        old::landmarks(&points, &groups, profile, narrow),
        new::landmarks(&points, &groups, profile, narrow),
        "ground landmarks case {case}"
    );
}
// A rejected grade precedes cancellation, while a missing hand, a flat
// wearer or a missing tube only matters after the first checkpoint.
fn compare_shirt_grades(pattern: Pattern) {
    let mut counts = [0; 3];
    let mut points = 0;
    for case in 0..288 {
        let variant = case % 16;
        let stop = AtomicBool::new(case / 16 % 2 == 1);
        let grade = case / 32 % 3;
        let mut profile = wearer(0);
        match variant {
            1 => profile.rig.0.retain(|b| b.name != "hand_l"),
            2 => profile.body.positions.fill(DVec3::ZERO),
            3 => profile.body.positions.clear(),
            _ => {}
        }
        let mut mesh = Mesh { positions: vec![] };
        let depth = match variant {
            4 => 0.52,
            5 => 0.70,
            6 => 1.10,
            7 => 1.31,
            8 => 1.311,
            _ => 0.41,
        };
        let hem = match variant {
            9 => 1.08,
            10 => 1.95,
            11 => 1.951,
            _ => 1.32,
        };
        let top = match variant {
            12 => 0.42,
            13 => 0.421,
            _ => 0.,
        };
        for side in [-1., 1.] {
            mesh.positions.push(DVec3::new(side, -0.18, 0.));
            mesh.positions.push(DVec3::new(side * 0.38, -0.18, 0.));
            if variant != 14 {
                mesh.positions.push(DVec3::new(side * 0.69, -0.18, 0.02));
            }
            mesh.positions
                .push(DVec3::new(0., -hem, side * depth * 0.5));
        }
        mesh.positions.push(DVec3::new(0.47, top, 0.));
        let count = if variant == 15 { 5 } else { 2057 };
        for i in 0..count {
            let y = if i < 10 {
                top
            } else if i % 2 == 1 {
                -0.
            } else {
                0.
            };
            mesh.positions.push(DVec3::new(0.36, y, 0.));
        }
        for p in &mut mesh.positions {
            match case / 96 {
                1 => *p = *p * 0.037 + DVec3::new(-1.3, 0.15, 2.08),
                2 => *p = *p * 953.52 - DVec3::new(13., -2., 4.),
                _ => {}
            }
        }
        let a = old::shirt(&profile, &mesh, pattern, grade, &stop);
        let b = new::shirt(&profile, &mesh, pattern, grade, &stop);
        match (a, b) {
            (Ok(Some((a, pull))), Ok(Some((b, value)))) => {
                assert_eq!(pull.to_bits(), value.to_bits(), "shirt pull {case}");
                check(&a, &b, case, 0, &mut 0., &mut 0);
                points += a.len();
                counts[0] += 1;
            }
            (Ok(None), Ok(None)) => counts[1] += 1,
            (Err(ad_geometry::Failure::Cancelled), Err(ad_geometry::Failure::Cancelled)) => {
                counts[2] += 1;
            }
            _ => panic!("shirt grade differs for {case}"),
        }
    }
    println!("288 shirt grades [fit, rejected, cancelled] {counts:?}, {points} exact points");
    assert_eq!((counts, points), ([50, 167, 71], 103_294));
}

pub fn run() {
    let stop = AtomicBool::new(false);
    let mut max = [0.; 3];
    let mut differ = [0; 3];
    let mut ok = [0; 3];
    for case in 0..=240u32 {
        let profile = wearer(case);
        compare_landmarks(&profile, case);
        let pat = Pattern {
            high: 0.852,
            low: 0.323 + 0.012 * (case % 9) as f64,
            cuff: 0.50 + (case % 14) as f64 * 0.021,
            straighten: (case % 9) as f64 - 4.,
            turns: (case % 2) as u8,
            pose: None,
            skip_correction: case % 7 == 3,
        };
        let n = if case == 240 {
            65536
        } else {
            2188 + 4 * (case % 53) as usize
        };
        let (mesh, _) = raw(case, 0, n);
        if case == 0 {
            compare_shirt_grades(pat);
        }
        let old_shirt = || old::shirt(&profile, &mesh, pat, case % 3, &stop).unwrap();
        let new_shirt = || new::shirt(&profile, &mesh, pat, case % 3, &stop).unwrap();
        let (a, b) = (old_shirt(), new_shirt());
        assert_eq!(a.is_some(), b.is_some(), "shirt result {case}");
        if let (Some((x, p)), Some((y, q))) = (a, b) {
            assert_eq!(p, q);
            check(&x, &y, case, 0, &mut max[0], &mut differ[0]);
            ok[0] += 1;
        }
        let (costume, _) = raw(case, 1, n);
        let old_outfit = || old::costume(&profile, &costume.positions, pat, case, &stop).unwrap();
        let new_outfit = || new::costume(&profile, &costume.positions, pat, case, &stop).unwrap();
        let (a, b) = (old_outfit(), new_outfit());
        check(&a, &b, case, 1, &mut max[1], &mut differ[1]);
        ok[1] += 1;
        let (drape, mask) = raw(case, 2, n);
        let floor = 0.051 + 0.019 * (case % 15) as f64;
        let old_drape =
            || old::draped(&profile, &drape.positions, mask.clone(), floor, &stop).unwrap();
        let new_drape =
            || new::draped(&profile, &drape.positions, mask.clone(), floor, &stop).unwrap();
        let (a, b) = (old_drape(), new_drape());
        assert_eq!(a.is_some(), b.is_some(), "draped result {case}");
        if let (Some(x), Some(y)) = (a, b) {
            check(&x, &y, case, 2, &mut max[2], &mut differ[2]);
            ok[2] += 1;
        }
        if n > 60000 {
            let a = measure(&mut || {
                std::hint::black_box(old_shirt());
            });
            let b = measure(&mut || {
                std::hint::black_box(new_shirt());
            });
            println!(
                "shirt {} points median9 old {a:.4}ms new {b:.4}ms",
                mesh.positions.len()
            );
            let old = measure(&mut || {
                std::hint::black_box((old_shirt(), old_outfit(), old_drape()));
            });
            let new = measure(&mut || {
                std::hint::black_box((new_shirt(), new_outfit(), new_drape()));
            });
            println!(
                "pattern 65536 source points plus four sleeve seams, shirt+costume+drape median9 old {old}ms new {new}ms"
            );
        }
    }
    assert_eq!(ok, [197, 241, 197]);
    println!("cases 241x3 matched, success {ok:?}, differing vectors {differ:?}, max {max:?}");
}
