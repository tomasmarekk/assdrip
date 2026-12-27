// Include complete crown and visor solvers. Only the body and the head
// joint are supplied by the fixture. The BVH, crossings and queries are real.
struct Profile {
    body: Mesh,
    shell: std::cell::RefCell<Vec<DVec3>>,
}
fn bone(_: &Profile, name: &str) -> Result<(usize, DVec3)> {
    if name == "neck_01" {
        return Err(invalid("No neck in the fixture"));
    }
    assert_eq!(name, "head");
    Ok((0, DVec3::new(0., -0.045, 0.)))
}

include_head!("headwear");

pub fn support(n: usize, glasses: bool) -> Vec<u64> {
    let kind = if glasses { Kind::Glasses } else { Kind::Hat };
    let body = [DVec3::Y * 0.15];
    let mut points = vec![DVec3::Y * 0.147; n];
    // Crossing 16K changes the stride and whether the deeper sample is visited.
    if n > 1 {
        points[1].y -= 0.012;
    }
    let shifts = checked!(offsets(&body, &points, DVec3::ZERO, 0.15, kind));
    assert_eq!(shifts.len(), 5);
    shifts
        .into_iter()
        .flat_map(|v| v.to_array().map(f64::to_bits))
        .collect()
}

pub fn orientation(points: &[DVec3], mid: DVec3, size: DVec3, hat: bool) -> [u64; 9] {
    let kind = if hat { Kind::Hat } else { Kind::Glasses };
    let fallback = DMat3::from_rotation_y(0.137);
    checked!(orient(points, mid, size, kind, fallback))
        .to_cols_array()
        .map(f64::to_bits)
}

fn shell_boundary(profile: &Profile, candidate: &[DVec3]) -> Result<()> {
    profile.shell.replace(candidate.to_vec());
    Err(invalid("Reached the contour solver"))
}

pub fn adjust(seed: usize) -> (Vec<u64>, bool, usize) {
    let profile = Profile {
        body: surface_grid(16, 0.3, seed as f64 * 0.137, 0., 0.004, false),
        shell: Default::default(),
    };
    let stop = AtomicBool::new(false);
    let skin = ad_geometry::Surface::build(&profile.body, &stop).unwrap();
    let kind = if seed.is_multiple_of(2) {
        Kind::Glasses
    } else {
        Kind::Hat
    };
    let span = if seed % 4 == 3 { 0.26 } else { 0.12 };
    let amplitude = [0.001, 0.028, 0.091, 0.144][seed / 2 % 4];
    let mut mesh = surface_grid(
        [9, 17, 25, 30][seed / 3 % 4],
        span,
        0.31 * seed as f64,
        0.,
        amplitude,
        false,
    );
    if seed % 8 == 6 {
        for p in &mut mesh.positions {
            p.z += 0.20;
        }
    }
    let mut points = mesh.positions.clone();
    assert!(
        adjust_headwear(
            &profile,
            &mesh,
            &mut points,
            kind,
            &skin,
            &AtomicBool::new(true)
        )
        .is_err()
    );
    assert_eq!(points, mesh.positions);
    let result = adjust_headwear(&profile, &mesh, &mut points, kind, &skin, &stop);
    let shell = profile.shell.into_inner();
    if shell.is_empty() {
        result.unwrap();
    } else {
        assert_eq!(
            result.unwrap_err().to_string(),
            "Reached the contour solver"
        );
    }
    let changed = points
        .iter()
        .zip(&mesh.positions)
        .filter(|(p, q)| p != q)
        .count();
    let boundary = !shell.is_empty();
    (
        points
            .into_iter()
            .chain(shell)
            .flat_map(|p| p.to_array().map(f64::to_bits))
            .collect(),
        boundary,
        changed,
    )
}

fn face(ids: [u32; 3]) -> ad_domain::Face {
    ad_domain::Face {
        vertices: ids.map(ad_domain::VertexId),
        slot: 0,
    }
}

fn finalize(mesh: &mut Mesh) {
    mesh.corners
        .resize(mesh.faces.len() * 3, mesh.corners[0].clone());
    mesh.skin.offsets.resize(mesh.positions.len() + 1, 0);
}

mod crown {
    use super::ad_domain;
    use super::ad_geometry;
    pub(super) fn run(
        seed: u32,
        profile: &Profile,
        skin: &Surface<'_>,
        out: &mut Vec<f64>,
    ) -> bool {
        let stop = AtomicBool::new(false);
        let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
        mesh.faces.clear();
        mesh.positions = vec![DVec3::Y * 0.14, DVec3::ZERO];
        let tilt = match seed % 4 {
            0 => DMat3::IDENTITY,
            1 => DMat3::from_rotation_x(std::f64::consts::FRAC_PI_2),
            2 => DMat3::from_rotation_z(std::f64::consts::PI),
            _ => DMat3::from_rotation_z(0.31),
        };
        let n = if seed == 1 { 848 } else { 18 + seed };
        for i in 0..n {
            let t = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            let d = DVec3::new(0.105 * t.cos(), 0., 0.124 * t.sin());
            let h = DVec3::Y * (0.14 + 0.009 * t.sin());
            mesh.positions
                .extend([d, d + h, d * 1.72 + DVec3::Z * 0.012]);
            let a = 2 + i * 3;
            let b = 2 + ((i + 1) % n) * 3;
            for ids in [
                [a, b, a + 1],
                [b, b + 1, a + 1],
                [a + 2, b + 2, a],
                [b + 2, b, a],
            ] {
                mesh.faces.push(face(ids));
            }
            if seed % 8 != 4 {
                mesh.faces.push(face([0, a + 1, b + 1]));
            }
            if seed % 8 == 6 {
                mesh.faces.push(face([1, b, a]));
            }
        }
        for p in &mut mesh.positions {
            *p = tilt * *p;
        }
        finalize(&mut mesh);
        let hole = band(&mesh, &mesh.positions, &stop).unwrap();
        if let Some(h) = hole {
            out.extend(h.turn.to_cols_array());
            out.extend(h.center.to_array());
            out.extend(h.span.to_array());
            out.push(h.score);
        }
        let mut points = mesh.positions.clone();
        let accepted = seat(profile, &mesh, &mut points, skin, &stop).unwrap();
        out.push(u8::from(accepted) as f64);
        out.extend(points.into_iter().flat_map(|p| p.to_array()));
        hole.is_some()
    }

    include_head!("crown");
}

mod visor {
    use super::ad_domain;
    use super::ad_geometry;
    fn model(seed: u32) -> Mesh {
        let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
        mesh.faces.clear();
        mesh.positions.clear();
        let n = if seed == 1 { 2070 } else { 22 + seed };
        let basis = match seed % 3 {
            0 => DMat3::IDENTITY,
            1 => DMat3::from_rotation_x(std::f64::consts::FRAC_PI_2),
            _ => DMat3::from_rotation_z(std::f64::consts::FRAC_PI_2),
        } * DMat3::from_rotation_y(0.041 * f64::from(seed));
        for i in 0..n {
            let t = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            for r in [0.35, 0.42] {
                mesh.positions.push(
                    basis
                        * DVec3::new(
                            r * t.cos(),
                            0.012 * t.sin() + 0.004 * t.cos(),
                            1.08 * r * t.sin(),
                        ),
                );
            }
            if seed % 2 == 1 && t.sin() < -0.49 {
                continue;
            }
            let a = 2 * i;
            let b = 2 * ((i + 1) % n);
            mesh.faces
                .extend([face([a, b, a + 1]), face([a + 1, b, b + 1])]);
        }
        if seed == 5 {
            // A large display floor below a much smaller headset.
            mesh.positions.resize(1024, mesh.positions[0]);
            mesh.positions.extend([
                DVec3::new(-1., -0.2, -1.),
                DVec3::new(1., -0.2, -1.),
                DVec3::new(-1., -0.2, 1.),
                DVec3::new(1., -0.2, 1.),
            ]);
            mesh.faces
                .extend([face([1024, 1025, 1026]), face([1025, 1027, 1026])]);
        } else if seed % 8 == 7 {
            let a = mesh.positions.len() as u32;
            mesh.positions.extend([
                DVec3::new(-0.49, -0.1, 0.4),
                DVec3::new(0.49, -0.1, 0.4),
                DVec3::new(0., 0.1, 0.4),
            ]);
            mesh.faces.push(face([a, a + 1, a + 2]));
        }
        finalize(&mut mesh);
        mesh
    }

    pub(super) fn run(
        seed: u32,
        profile: &Profile,
        skin: &Surface<'_>,
        out: &mut Vec<f64>,
    ) -> (bool, usize) {
        let mesh = model(seed);
        let points = &mesh.positions;
        let (lo, hi) = bounds(points.iter().copied());
        let size = hi - lo;
        let stop = AtomicBool::new(false);
        let hole = aperture(&mesh, lo, size.max_element(), &stop).unwrap();
        if let Some(h) = &hole {
            out.push(h.up as f64);
            out.extend(h.mid.to_array());
            out.extend(h.span.to_array());
        }
        let sample: Vec<_> = points
            .iter()
            .step_by(points.len().div_ceil(4096))
            .copied()
            .collect();
        let (score, sym) = checked!(symmetric(&sample, size.min_position()));
        out.push(score);
        out.extend(sym.to_cols_array());
        for kind in [Kind::Glasses, Kind::Hat] {
            let rot = checked!(orient(points, (lo + hi) * 0.5, size, kind, DMat3::IDENTITY));
            out.extend(rot.to_cols_array());
            let shifts = checked!(offsets(
                &profile.body.positions,
                points,
                DVec3::ZERO,
                0.17,
                kind
            ));
            for v in shifts {
                out.extend(v.to_array())
            }
        }
        let (a, b) = (DVec3::splat(-0.08), DVec3::splat(0.09));
        if let Some((scale, p)) = checked!(band(points, size, a, b, 0.04)) {
            out.push(scale);
            out.extend(p.to_array());
        }
        let Some(f) = frame(&mesh, 0.176, 0.19, &stop).unwrap() else {
            return (hole.is_some(), 0);
        };
        out.extend(f.turn.to_cols_array());
        out.extend(f.bridge.to_array());
        out.push(f.scale);
        let mut local: Vec<_> = points
            .iter()
            .map(|&p| (f.turn * p - f.bridge) * f.scale)
            .collect();
        let flex = checked!(spread_arms(&mut local, 0.154));
        out.push(u8::from(flex) as f64);
        if flex {
            for p in &local {
                out.extend(p.to_array())
            }
        }
        let dest = DVec3::new(0., 0.02, 0.012);
        let mut ranked = 0;
        for (at, turn) in proposals(&mesh, &local, dest, skin, &stop).unwrap() {
            out.extend(at.to_array());
            out.extend(turn.to_cols_array());
            ranked += 1;
        }
        assert!(proposals(&mesh, &local, dest, skin, &AtomicBool::new(true)).is_err());
        let mut candidate: Vec<_> = local.iter().map(|q| *q - DVec3::Z * 0.003).collect();
        let cancelled = AtomicBool::new(true);
        assert!(inside(skin, &candidate, &cancelled).is_err());
        let before = candidate.clone();
        assert!(seat_frame(profile, &mesh, &mut candidate, skin, &cancelled).is_err());
        assert_eq!(candidate, before);
        out.push(inside(skin, &candidate, &stop).unwrap() as f64);
        seat_frame(profile, &mesh, &mut candidate, skin, &stop).unwrap();
        for p in candidate {
            out.extend(p.to_array())
        }
        (hole.is_some(), ranked)
    }

    pub(super) fn penetration(n: usize) -> usize {
        let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
        mesh.positions = vec![DVec3::ZERO, DVec3::X, DVec3::Y];
        mesh.faces = vec![face([0, 1, 2])];
        finalize(&mut mesh);
        for c in &mut mesh.corners {
            c.normal = glam::Vec3::Z;
        }
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&mesh, &stop).unwrap();
        let probes = [
            DVec3::new(0.25, 0.25, -0.00010000001),
            DVec3::new(0.25, 0.25, -0.0001),
            DVec3::new(0.25, 0.25, 0.001),
            DVec3::new(-1., -1., -0.01),
            DVec3::new(0.25, 0., -0.001),
        ];
        let query = probes.into_iter().cycle().take(n).collect::<Vec<_>>();
        let count = inside(&skin, &query, &stop).unwrap();
        assert_eq!(count, n.div_ceil(probes.len()));
        count
    }

    pub(super) fn relief(side: u32) -> usize {
        let mesh = surface_grid(24, 0.3, 0.63, 0., 0.013, false);
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&mesh, &stop).unwrap();
        let probes = surface_grid(side, 0.19, 0.08, -0.003, 0.005, false);
        let count = inside(&skin, &probes.positions, &stop).unwrap();
        assert!(count > 0 && count < probes.positions.len());
        count
    }

    include_head!("visor");
}

pub fn penetration(n: usize) -> usize {
    visor::penetration(n)
}

pub fn relief(side: u32) -> usize {
    visor::relief(side)
}

pub fn run(seed: u32) -> (Vec<f64>, bool, bool, usize) {
    let profile = Profile {
        body: surface_grid(16, 0.3, f64::from(seed) * 0.02, 0., 0.004, false),
        shell: Default::default(),
    };
    let skin = ad_geometry::Surface::build(&profile.body, &AtomicBool::new(false)).unwrap();
    let mut out = Vec::new();
    let hat = crown::run(seed, &profile, &skin, &mut out);
    let (closed, n) = visor::run(seed, &profile, &skin, &mut out);
    (out, hat, closed, n)
}
