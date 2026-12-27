// Compiled once for each checkout inside equipment, with the original
// source_turns and vertex_islands used by Studio on each side.
include_equipment!("strap_helpers");
mod pattern {
    use super::*;
    include_equipment!("strap_turns");
}

#[derive(Clone, Copy)]
struct Accessory {
    turns: u8,
    keep: bool,
}

impl Kind {
    fn joint(self) -> &'static str {
        assert!(self == Self::Belt);
        "spine_01"
    }
}

mod band {
    include_equipment!("band");

    pub(super) fn exercise(profile: &Profile, seed: u32, values: &mut Vec<f64>) {
        let n = [96u32, 1023, 1024, 1025][seed as usize / 8];
        let kind = if seed.is_multiple_of(2) {
            Kind::Belt
        } else {
            Kind::Tie
        };
        let (w, h) = if seed & 2 == 0 {
            (0.16, 0.11)
        } else {
            (0.10, 0.14)
        };
        let mut points = Vec::new();
        for i in 0..n {
            let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            let (s, c) = angle.sin_cos();
            let x = w * c + f64::from(seed % 3) * 0.001;
            let y = h * s;
            points.extend([DVec3::new(x, y, -1.05), DVec3::new(x, y, -1.)]);
        }
        let sign = if seed & 4 == 0 { -1. } else { 1. };
        let tail = if seed & 2 == 0 { DVec3::X } else { DVec3::Y };
        points.push(tail * (sign * 0.15) - DVec3::Z * 0.65);
        let run = AtomicBool::new(false);
        let (lo, hi) = bounds(points.iter().copied());
        let band = measure(&points, kind, lo, hi, &run)
            .unwrap()
            .expect("closed band");
        values.extend(band.turn.to_cols_array());
        values.extend(band.origin.to_array());
        values.extend([band.width, band.depth]);
        let out = place(profile, &points, kind, lo, hi, 1.74, &run)
            .unwrap()
            .expect("body slice");
        values.extend(out.iter().flat_map(|p| p.to_array()));

        let cancel = AtomicBool::new(true);
        assert!(measure(&points, kind, lo, hi, &cancel).is_err());
        assert!(
            measure(&points, kind, lo, hi.with_z(0.), &cancel)
                .unwrap()
                .is_none()
        );
        assert!(
            measure(&points[..42], kind, lo, hi, &run)
                .unwrap()
                .is_none()
        );
        let mut absent = Profile {
            body: profile.body.clone(),
            joints: profile.joints.clone(),
        };
        absent.body.positions.clear();
        assert!(
            place(&absent, &points, kind, lo, hi, 1.74, &run)
                .unwrap()
                .is_none()
        );
        absent.joints.clear();
        assert!(place(&absent, &points, kind, lo, hi, 1.74, &run).is_err());
    }
}

mod harness {
    include_equipment!("harness");

    pub(super) fn exercise(profile: &Profile, seed: u32, values: &mut Vec<f64>) {
        let folded = seed & 4 == 0;
        let reach = if folded { 0.2 } else { 0.42 };
        let center = (reach - 0.35) * 0.5;
        let n = [11u32, 510, 511, 1024][seed as usize / 8];
        let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
        mesh.faces.clear();
        mesh.positions = vec![
            DVec3::new(0., 0.35, -0.35),
            DVec3::new(0., 0.4, 0.),
            DVec3::new(0.35, 0., -0.1),
            DVec3::new(-0.35, 1., -0.1),
            DVec3::new(0.35, 0.4, center),
            DVec3::new(-0.35, 0.4, center),
        ];
        for sign in [-1., 1.] {
            // Two independent UV islands on each side need a shared bend.
            for seam in [0., 0.015] {
                let first = mesh.positions.len() as u32;
                for i in 0..n {
                    let t = f64::from(i) / f64::from(n - 1);
                    mesh.positions.push(DVec3::new(
                        sign * (0.13 + seam + 0.12 * t * t),
                        0.1 + (0.75 - seam) * t,
                        -0.11 + (reach + 0.11) * t,
                    ));
                    if i >= 2 {
                        let j = first + i;
                        mesh.faces.push(ad_domain::Face {
                            vertices: [j - 2, j - 1, j].map(ad_domain::VertexId),
                            slot: 0,
                        });
                    }
                }
            }
        }
        let rot = yaw((seed % 4) as u8);
        let units = if seed < 16 { 1. } else { 1000. };
        for p in &mut mesh.positions {
            *p = rot * *p * units + DVec3::new(-2., 5., 8.);
        }
        let run = AtomicBool::new(false);
        let fit = |turns, keep| place(profile, &mesh, Accessory { turns, keep }, &run);
        let automatic = fit(0, false).unwrap();
        let fixed = fit(4 + ((4 - seed % 4) % 4) as u8, false).unwrap();
        if folded {
            assert_eq!(
                &automatic[..6],
                &fixed[..6],
                "unexpected source direction {seed}"
            );
        } else {
            assert_eq!(automatic[0], fixed[0], "the rigid rear panel moved");
        }
        assert_ne!(&automatic[6..], &fixed[6..], "strap correction did not run");
        for points in [
            automatic,
            fixed,
            fit(1, false).unwrap(),
            fit(0, true).unwrap(),
        ] {
            values.extend(points.iter().flat_map(|p| p.to_array()));
        }
        assert!(fit(8, false).is_err());
        if folded {
            let spec = Accessory {
                turns: 0,
                keep: false,
            };
            assert!(place(profile, &mesh, spec, &AtomicBool::new(true)).is_err());
        }
    }
}

pub fn straps(seed: u32) -> Vec<f64> {
    let mut body = surface_grid(2, 1., 0., 0., 0., false);
    body.positions = vec![DVec3::ZERO, DVec3::Y * 1.74];
    for s in [-1., 1.] {
        body.positions.extend([
            DVec3::new(s * 0.06, 1.575, s * 0.047),
            DVec3::new(s * 0.14, 0.92, s * 0.115),
            DVec3::new(s * 0.105, 1.56, -0.082),
            DVec3::new(s * 0.110, 1.41, -0.125),
        ]);
    }
    let profile = Profile {
        body,
        joints: vec![
            ("neck_01", DVec3::Y * 1.55),
            ("spine_05", DVec3::Y * 1.43),
            ("spine_01", DVec3::Y * 0.92),
        ],
    };
    let mut out = vec![];
    band::exercise(&profile, seed, &mut out);
    harness::exercise(&profile, seed, &mut out);
    out
}
