//! Orientation parity against the reference Rust implementation.
use ad_geometry::align as old;
use glam::DVec3;
use new_geometry::align as new;

pub fn compare() {
    editor_pairs();
    let mut next = super::coordinates();
    let mut statuses = [0; 5];
    let mut max_scale = 0f64;
    let mut max_point = 0f64;
    let mut exact = 0;
    for seed in 0..50_000 {
        let scale = match seed % 41 {
            0 => 1e-14,
            1 => 1e-7,
            2 => 1e200,
            _ => 1.,
        };
        let mut before = Vec::new();
        let mut after = Vec::new();
        for i in 0..seed % 23 {
            let mut a = DVec3::new(next(), next(), next()) * scale;
            let mut b = DVec3::new(next(), next(), next()) * scale;
            if seed % 13 == 0 {
                a.y = 0.;
                a.z = 0.;
            }
            if seed % 15 == 0 {
                b.z = 0.;
                b.x = 0.;
            }
            if seed % 7 == 0 {
                b = a * 2.7 + DVec3::Y;
            }
            let w = if seed % 83 == 0 {
                f64::NAN
            } else if seed % 53 == 0 {
                -1.
            } else if i == 3 {
                0.
            } else {
                next().abs()
            };
            before.push(old::Pair {
                garment: a,
                body: b,
                weight: w,
            });
            after.push(new::Pair {
                garment: a,
                body: b,
                weight: w,
            });
        }
        match (old::align(&before), new::align(&after)) {
            (Ok(a), Ok(b)) => {
                let ds = (a.scale - b.scale).abs();
                let p = DVec3::new(-1., 2., 3.);
                let dp = a.apply(p).distance(b.apply(p));
                max_scale = max_scale.max(ds);
                max_point = max_point.max(dp);
                if a.rotation == b.rotation && a.scale == b.scale && a.translation == b.translation
                {
                    exact += 1;
                }
                assert!(
                    ds < 1e-10 && dp < 1e-10,
                    "seed={seed} scale={ds} point={dp}"
                );
                statuses[0] += 1;
            }
            (Err(old::Error::InvalidPair), Err(new::Error::InvalidPair)) => statuses[1] += 1,
            (Err(old::Error::TooFewPoints), Err(new::Error::TooFewPoints)) => statuses[2] += 1,
            (Err(old::Error::Collinear), Err(new::Error::Collinear)) => statuses[3] += 1,
            (Err(old::Error::Ambiguous), Err(new::Error::Ambiguous)) => statuses[4] += 1,
            (a, b) => panic!("seed={seed}, before={a:?}, after={b:?}"),
        }
    }
    println!(
        "alignment: 50000 cases, statuses={statuses:?}, exact values={exact}, max scale error={max_scale:e}, max point error={max_point:e} m"
    );
}

fn editor_pairs() {
    use glam::{DQuat, EulerRot};
    use new_domain::{
        Face, FaceId, VertexId,
        kernel::{
            align::{SurfaceAnchor, place},
            layout::Placement,
        },
    };
    let mut next = super::coordinates();
    let mut exact = 0;
    for seed in 0..1024 {
        let n = 3 + seed % 17;
        let points = (0..n)
            .map(|_| DVec3::new(next(), next(), next()))
            .collect::<Vec<_>>();
        let target = points
            .iter()
            .map(|p| *p * 0.9 + DVec3::new(next(), next(), next()))
            .collect::<Vec<_>>();
        let faces = (0..n)
            .map(|i| Face {
                vertices: [i, (i + 1) % n, (i + 2) % n].map(VertexId),
                slot: 0,
            })
            .collect::<Vec<_>>();
        let mut picks = Vec::new();
        let mut pairs = Vec::new();
        let mut expected = Vec::new();
        for i in 0..n {
            let at = |id| {
                let (index, k) = faces
                    .iter()
                    .enumerate()
                    .find_map(|(j, f)| f.vertices.iter().position(|v| v.0 == id).map(|k| (j, k)))
                    .unwrap();
                SurfaceAnchor {
                    face: FaceId(index as u32),
                    bary: DVec3::AXES[k],
                    vertex: id,
                }
            };
            let mut rows = [at(i), at((i + 1) % n)];
            if i % 4 == 3 {
                rows[1].bary = DVec3::new(0.125, 0.25, 0.625);
            }
            let point = |p: SurfaceAnchor, src: &[DVec3]| {
                let [a, b, c] = faces[p.face.0 as usize]
                    .vertices
                    .map(|id| src[id.0 as usize]);
                a * p.bary.x + b * p.bary.y + c * p.bary.z
            };
            pairs.push(new::Pair {
                garment: point(rows[0], &points),
                body: point(rows[1], &target),
                weight: 1.,
            });
            expected.push(rows);
            rows[0].face = FaceId(u32::MAX);
            if i % 4 != 3 {
                rows[1].face = FaceId(u32::MAX);
            }
            picks.push(rows);
        }
        let base = Placement {
            mm: [next() * 1000., next(), -0.],
            angles: [next() * 180., next() * 90., next() * 180.],
            scale: 0.03,
            factors: [0.9, 1.1, 1.6],
        };
        let fit = new::align(&pairs).unwrap();
        let [a, b, c] = base.angles.map(f64::to_radians);
        let (x, y, z) =
            (fit.rotation * DQuat::from_euler(EulerRot::XYZ, a, b, c)).to_euler(EulerRot::XYZ);
        let angles = [x, y, z].map(f64::to_degrees);
        let shift = (fit.apply(DVec3::from_array(base.mm) * 0.001) * 1000.).to_array();
        let placed = place((&points, &faces), (&target, &faces), &mut picks, base).unwrap();
        for (u, v) in picks.as_flattened().iter().zip(expected.as_flattened()) {
            assert_eq!(u.face, v.face);
            assert_eq!(u.bary, v.bary);
        }
        assert_eq!(placed.factors, base.factors);
        assert_eq!(placed.scale, fit.scale * base.scale);
        assert_eq!(
            placed.angles.map(f64::to_bits),
            angles.map(f64::to_bits),
            "seed {seed}"
        );
        assert_eq!(
            placed.mm.map(f64::to_bits),
            shift.map(f64::to_bits),
            "seed {seed}"
        );
        exact += 1;
    }
    println!("alignment: {exact} bitwise editor placement and first-corner comparisons");
}
