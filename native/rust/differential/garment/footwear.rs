// The physical data supplied by the editor is reduced to four joints.
// Both checkouts run their own orientation, plane search and corrections.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Left,
    Right,
}

impl Kind {
    fn joint(self) -> &'static str {
        if self == Kind::Left {
            "foot_l"
        } else {
            "foot_r"
        }
    }
}

struct Profile {
    ankle: DVec3,
    ball: DVec3,
    knee: DVec3,
    hip: DVec3,
}
fn bone(profile: &Profile, name: &str) -> Result<(usize, DVec3)> {
    let point = match name {
        "foot_l" | "foot_r" => profile.ankle,
        "ball_l" | "ball_r" => profile.ball,
        "calf_l" | "calf_r" => profile.knee,
        "thigh_l" | "thigh_r" => profile.hip,
        _ => return Err(invalid("unexpected foot joint")),
    };
    Ok((0, point))
}

include_foot!("footwear");

mod sole {
    include_foot!("sole");
}
mod shaft {
    include_foot!("shaft");
}

pub fn scan(seed: u32) -> Vec<DVec3> {
    let mut shoe = vec![];
    match seed % 6 {
        0 => {
            for (height, offset, first, last, width) in [
                (0., 0., -0.06, 0.21, 0.06),
                (0.4, -0.05, -0.06, 0.07, 0.065),
                (1., -0.12, -0.10, 0.11, 0.085),
            ] {
                for x in [-width, width] {
                    for z in [first, last] {
                        shoe.push(DVec3::new(x + offset, height, z))
                    }
                }
            }
        }
        1 => {
            for (height, width, depth) in [(0., 1., 1.), (1., 0.8, 0.42)] {
                for x in [-width, width] {
                    for z in [0., depth] {
                        shoe.push(DVec3::new(0.5 * x, height, z))
                    }
                }
            }
        }
        2 => {
            for (z, w, y, top) in [
                (0., 0.12, 0.28, 0.4),
                (0.3, 0.22, 0., 0.4),
                (0.75, 0.14, 0.08, 0.21),
                (1., 0.1, 0., 0.2),
            ] {
                for x in [-w, w] {
                    shoe.push(DVec3::new(x, y, z));
                    shoe.push(DVec3::new(x, top, z));
                }
            }
        }
        _ => {
            let n = if seed == 95 { 8200 } else { 21 + seed };
            for i in 0..n {
                let z = f64::from(i) / f64::from(n - 1);
                let width = 0.15 + 0.055 * (z * 3.1).sin();
                let top = 0.17 + 0.29 * (1. - z).powi(3);
                let bottom = 0.05 * z.powi(6);
                for x in [-width, width] {
                    shoe.push(DVec3::new(x, top, z));
                    shoe.push(DVec3::new(x, bottom, z));
                }
            }
        }
    }
    let roll = std::f64::consts::FRAC_PI_2 * f64::from((seed / 6) % 4);
    let angle = if seed % 6 == 1 {
        std::f64::consts::FRAC_PI_2
    } else {
        f64::from(seed) * 0.103
    };
    let turn = DMat3::from_rotation_x(roll) * DMat3::from_rotation_y(angle);
    for p in &mut shoe {
        *p = turn * *p * 1.14 + DVec3::new(0.1, -0.06, -0.18)
    }
    shoe
}

pub(super) fn pair(seed: u32) -> Mesh {
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    mesh.faces.clear();
    mesh.positions.clear();
    let gap = if seed.is_multiple_of(3) { 0.002 } else { 0.45 };
    let angle = if seed.is_multiple_of(3) {
        0.
    } else {
        f64::from(seed) * 0.115
    };
    let turn = DMat3::from_rotation_y(angle);
    for side in [-1., 1.] {
        let first = mesh.positions.len() as u32;
        for i in 0..8 {
            let u = f64::from(i & 1);
            let width = if side > 0. && seed % 2 == 1 { 1.24 } else { 1. };
            mesh.positions.push(
                turn * DVec3::new(
                    side * (gap * 0.5 + u * width),
                    0.4 * f64::from((i / 2) & 1),
                    1.2 * f64::from(i / 4),
                ),
            )
        }
        for ids in [
            [0, 1, 2],
            [1, 2, 3],
            [4, 5, 6],
            [5, 6, 7],
            [0, 2, 4],
            [4, 2, 6],
            [1, 3, 5],
            [5, 3, 7],
        ] {
            mesh.faces.push(ad_domain::Face {
                vertices: ids.map(|id| ad_domain::VertexId(first + id)),
                slot: 0,
            });
        }
    }
    if seed % 4 == 3 {
        mesh.faces[0].vertices[0] = ad_domain::VertexId(8);
    }
    mesh
}

pub fn run(seed: u32) -> (Vec<f64>, bool, bool, bool) {
    let points = scan(seed);
    let (turn, tall) = checked!(heading(&points));
    let (a, b) = bounds(points.iter().copied());
    if seed % 6 == 1 {
        let size = b - a;
        assert!(size.max_element() > 0. && size.min_element() >= 0.9999 * size.max_element());
    }
    assert_eq!(turn, checked!(orientation(&points)));
    let mut out = turn.to_cols_array().to_vec();
    let plane = checked!(separation(&pair(seed)));
    if let Some((axis, mid)) = plane {
        out.extend(axis.to_array());
        out.push(mid);
    }
    let profile = Profile {
        ankle: DVec3::new(0.1, 0.05, -0.03),
        ball: DVec3::new(0.115, 0.01, 0.16),
        knee: DVec3::new(0.14, 0.49, 0.02),
        hip: DVec3::new(0.08, 0.94, -0.01),
    };
    let kind = if seed.is_multiple_of(2) {
        Kind::Left
    } else {
        Kind::Right
    };
    let dir = profile.ball - profile.ankle;
    let basis = DMat3::from_rotation_y(dir.x.atan2(dir.z));
    let mut local = vec![];
    for i in 0..=40 {
        let z = f64::from(i) / 40.;
        let y = match seed % 4 {
            0 if (6..18).contains(&i) => 0.22,
            1 if i >= 32 => 0.087,
            2 if (6..18).contains(&i) => 0.39,
            _ => 0.,
        };
        for x in [-0.16, 0.16] {
            local.push(profile.ankle + basis * DVec3::new(x, y, z) * 0.31);
        }
    }
    sole_case(seed, &profile, kind, &local, &mut out);
    let alternative =
        sole::alternative(&profile, kind, None, &local, &AtomicBool::new(false)).unwrap();
    let moved = alternative.is_some();
    for p in alternative.unwrap_or(local) {
        out.extend(p.to_array())
    }
    let n = if seed == 95 { 16535 } else { 53 + seed };
    let mut boot: Vec<_> = (0..n)
        .map(|i| {
            let t = f64::from(i) / f64::from(n - 1);
            DVec3::new(
                0.1 + t * f64::from(seed % 9) * 0.046,
                0.01 + 0.98 * t,
                0.045 * (t * 71.).cos(),
            )
        })
        .collect();
    assert!(
        shaft::seat(
            &profile,
            kind,
            profile.ankle,
            &mut boot,
            &AtomicBool::new(true)
        )
        .is_err()
    );
    shaft::seat(
        &profile,
        kind,
        profile.ankle,
        &mut boot,
        &AtomicBool::new(false),
    )
    .unwrap();
    for p in boot {
        out.extend(p.to_array())
    }
    detail_case(seed, &mut out);
    (out, tall, plane.is_some(), moved)
}

// A pair is stored in mesh order. Sometimes only one side needs a lift,
// or the scan contains no points from the other side.
fn sole_case(seed: u32, profile: &Profile, kind: Kind, foot: &[DVec3], out: &mut Vec<f64>) {
    let count = if seed == 95 { 16_385 } else { foot.len() };
    let mut pair = Vec::new();
    let mut sides = Vec::new();
    for &p in foot.iter().cycle().take(count) {
        let q = if seed.is_multiple_of(3) {
            p.with_y(profile.ankle.y)
        } else {
            p
        };
        pair.extend([p, q + DVec3::X * 0.21]);
        sides.extend([true, seed.is_multiple_of(7)]);
    }
    let trial =
        |stop| sole::alternative(profile, kind, Some(&sides), &pair, &AtomicBool::new(stop));
    assert!(trial(true).is_err());
    let alt = trial(false).unwrap();
    out.push(f64::from(alt.is_some()));
    let initial = alt.unwrap_or(pair);
    let mut shifted = initial.clone();
    for (i, p) in shifted.iter_mut().enumerate() {
        out.extend(p.to_array());
        *p += match i % 5 {
            0 => DVec3::X * 0.025,
            1 => -DVec3::Y * 0.004,
            2 => DVec3::new(0.01, -0.02, 0.03),
            3 => DVec3::new(-0.02, -0.012, 0.002),
            _ => DVec3::ZERO,
        };
    }
    let first = sole::contact(initial, &mut shifted).unwrap();
    for p in first.into_iter().chain(shifted) {
        out.extend(p.to_array());
    }
}

// A tiny edge is split between triangles, so an otherwise accepted
// correction can introduce a crossing on the far side of the UV seam.
fn detail_case(seed: u32, out: &mut Vec<f64>) {
    let mode = seed % 8;
    let mut body = surface_grid(5, 1.0, 0.0, 0.0, 0.0, false);
    let mut mesh = body.clone();
    mesh.positions.clear();
    mesh.faces.clear();
    let count = match seed {
        89 => 2049,
        93 => 8193,
        _ => 1 + seed % 9,
    };
    let mut points = Vec::new();
    for i in 0..count {
        let origin = DVec3::new(
            0.013 + 0.003 * f64::from(i % 83),
            -0.198 + 0.002 * f64::from(i / 83),
            0.,
        );
        let width = match mode {
            0 => 0.00026,
            5 => 0.00009,
            _ => 0.0000003,
        };
        let twin = origin + DVec3::X * width;
        let first = mesh.positions.len() as u32;
        mesh.positions.extend([
            origin,
            twin,
            origin + DVec3::Y * 0.0009,
            origin,
            origin - DVec3::Y * 0.0008,
            origin - DVec3::X * 0.0009,
        ]);
        for ids in [[0, 1, 2], [3, 4, 5]] {
            mesh.faces.push(ad_domain::Face {
                vertices: ids.map(|j| ad_domain::VertexId(first + j)),
                slot: 0,
            });
        }
        let (a, b, floor) = match mode {
            2 => (-0.0008, 0.0007, 0.0001),
            3 => (-0.012, 0.001, 0.001),
            4 => (-0.004, 0.004, -0.0007),
            7 => (0.0, 0.0001, 0.0),
            _ => (0.003, 0.008, 0.003),
        };
        let zs = [a, b, 0.0007, a, floor, floor];
        for (j, p) in mesh.positions[first as usize..].iter().enumerate() {
            points.push(*p + DVec3::Z * zs[j]);
        }
    }
    let old = points.clone();
    let apply = |body: &Mesh, p: &mut [DVec3], cancel| {
        detail::restore(body, &mesh, &mesh.positions, p, &AtomicBool::new(cancel))
    };
    assert!(apply(&body, &mut points, true).is_err());
    assert_eq!(points, old);
    if mode == 6 {
        body.faces.clear();
    }
    let result = apply(&body, &mut points, false);
    assert_eq!(result.is_err(), mode == 6);
    match mode {
        0 | 6 | 7 => assert_eq!(old, points),
        1 | 2 | 5 => assert_ne!(old, points),
        4 => {
            assert_eq!(points[0], old[0]);
            assert_ne!(points[1], old[1]);
        }
        _ => {}
    }
    for p in points.chunks_exact(6) {
        assert_eq!(p[0], p[3]);
        for point in p {
            out.extend(point.to_array());
        }
    }
}
