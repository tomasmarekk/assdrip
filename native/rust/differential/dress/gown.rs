//! Compare the actual source geometry and trunk detector from the trusted
//! checkout, including the axis that reaches the second shoulder pass.
use super::old::gown as reference;
use glam::DVec3;
use new_domain::{
    Mesh, Skin,
    kernel::{
        dress::{
            Body, Fault,
            gown::{Source, surrounds},
        },
        pattern::orientation,
    },
};
use std::sync::atomic::AtomicBool;

fn mesh(points: Vec<DVec3>) -> Mesh {
    Mesh {
        positions: points,
        faces: vec![],
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    }
}

fn channel(case: usize) -> Mesh {
    let sign = if case.is_multiple_of(2) { 1. } else { -1. };
    let height = [1., 1.32, 132., 0.025][case / 2 % 4];
    let floor = [-0.001, -0., 0., 0.105, 0.17, 0.25, 0.251][case / 8 % 7];
    let n = [19, 8191, 8192, 8193, 16385][case % 5];
    let mut points = vec![DVec3::new(-0., 0., sign * height * (floor + 0.4)); n];
    for i in 0..=4 {
        for j in 0..4 {
            let at = (4 * i + j) * (n - 1) / 19;
            let x = if j & 1 == 0 { 0.1 } else { -0.1 };
            let y = if j & 2 == 0 { 0.09 } else { -0.09 };
            let z = sign * (floor + i as f64 / 4.);
            let mut p = DVec3::new(x, y, z);
            match case / 56 {
                1 if i < 3 && j == 0 => p.x = 0.01,
                2 => p.x *= 2.5,
                3 => p = DVec3::new(x, z, y),
                _ => {}
            }
            points[at] = p * height;
        }
    }
    mesh(points)
}

pub(super) fn compare() {
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let mut rotated = 0;
    let mut covered = 0;
    for case in 0..224 {
        let input = channel(case);
        let points = &input.positions;
        let source = Source::scan(points, &stop).unwrap();
        assert_eq!(
            source.low.to_bits(),
            reference::hem_bits(points),
            "hem {case}"
        );
        assert_eq!((source.high, source.cuff), (0.879, 0.58));
        let axis = reference::vertical_channel(points);
        let bits = |m: glam::DMat3| m.to_cols_array().map(f64::to_bits);
        assert_eq!(source.rotation().map(bits), axis.map(bits), "axis {case}");
        if let Some(rotation) = axis {
            let up = orientation::transformed(&input, source.rotation(), 0, &stop).unwrap();
            let original: Vec<_> = points.iter().map(|&p| rotation * p).collect();
            for (p, q) in original.iter().zip(&up.positions) {
                assert_eq!(
                    p.to_array().map(f64::to_bits),
                    q.to_array().map(f64::to_bits),
                    "turn {case}"
                );
            }
            assert_eq!(
                source.upright.to_bits(),
                reference::hem_bits(&original),
                "upright {case}"
            );
            rotated += 1;
        }
        let body = Body {
            origin: if case.is_multiple_of(2) {
                DVec3::ZERO
            } else {
                DVec3::new(0.5, -1., 0.35)
            },
            height: [1., 1.22, 1.77][case % 3],
        };
        let mut trial = vec![body.origin; points.len()];
        let at = |x, y, z| body.origin + body.height * DVec3::new(x, y, z);
        let x = [0., 0.049, 0.05, 0.06][case / 3 % 4];
        let y = [0.58, 0.59, 0.69, 0.67][case / 12 % 4];
        let z = [0.02, 0.0201, 0.10][case / 4 % 3];
        let last = trial.len() - 1;
        trial[0] = at(x, y, z);
        trial[1] = at(x, 0.64, -z);
        trial[last - 1] = at(x, 0.64, z);
        trial[last] = at(x, y, -z);
        let found = surrounds(&trial, body, &stop).unwrap();
        assert_eq!(
            found,
            reference::surrounds(&trial, body.origin, body.height),
            "trunk {case}"
        );
        covered += usize::from(found);
        assert_eq!(Source::scan(points, &cancel).err(), Some(Fault::Cancelled));
        assert_eq!(surrounds(&trial, body, &cancel), Err(Fault::Cancelled));
    }
    assert!(rotated > 0 && rotated < 224 && covered > 0 && covered < 224);
    println!(
        "224 gown sources, {rotated} exact rotations, {covered} covered trunks and both cancellation paths matched"
    );
}
