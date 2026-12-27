// Both right and left hands, optional twist helpers and independently
// skewed axes. Keep units and bind transforms identical across variants.
use glam::DMat4;

fn rig(seed: usize, collapsed: bool) -> Profile {
    let mut bones = vec![];
    for (left, side) in [(false, "r"), (true, "l")] {
        let sign = if left { 1. } else { -1. };
        let root = DVec3::new(0.37 * sign, 1.19, 0.01);
        let r = DMat3::from_rotation_z(sign * 0.15 + seed as f64 * 0.017);
        let mut add = |name: &str, p: DVec3| {
            let bind = DMat4::from_translation(root + r * p);
            bones.push(Bone {
                name: format!("{name}_{side}"),
                parent: None,
                bind,
                inverse_bind: bind.inverse(),
            });
        };
        add("hand", DVec3::ZERO);
        add("lowerarm", DVec3::new(0.018 * sign, 0.28, 0.04));
        if !seed.is_multiple_of(4) {
            add("lowerarm_twist_01", DVec3::Y * 0.08)
        }
        if seed % 4 >= 2 {
            add("lowerarm_twist_02", DVec3::Y * 0.15)
        }
        for (name, x) in [
            ("thumb", 0.055),
            ("pinky", -0.043),
            ("ring", -0.022),
            ("middle", 0.),
            ("index", 0.028),
        ] {
            let x = if collapsed && name == "ring" {
                -0.042
            } else {
                x
            };
            for (i, y) in [(1, -0.075), (2, -0.11), (3, -0.15)] {
                let z = if i == 3 { 0. } else { 0.007 };
                add(&format!("{name}_0{i}"), DVec3::new(sign * x, y, z));
            }
        }
    }
    Profile {
        rig: Skeleton(bones),
        limit: 8,
        body: surface_grid(2, 1., 0., 0., 0., false),
    }
}

pub fn rigid(seed: usize) -> Option<Vec<DVec3>> {
    let mut profile = rig(seed, false);
    let phase = seed as f64 * 0.13;
    profile.body = surface_grid(9, 0.48, phase, -0.02, 0.016, seed % 2 == 1);
    // Exercise the last exact page and the first spill into a second.
    let n = match seed {
        34 => 1024,
        35 => 1025,
        _ => [2, 8, 24, 25, 48, 101][seed % 6],
    };
    let mut points = Vec::new();
    for j in 0..n {
        let y = j as f64 / (n - 1) as f64 - 0.5;
        let width = [0.25, 0.47, 0.71, 1.][seed / 6 % 4];
        for i in 0..8 {
            let a = i as f64 * std::f64::consts::FRAC_PI_4;
            let z = if seed.is_multiple_of(13) { 0.01 } else { 0.14 };
            let q = DVec3::new(0.5 * width * a.cos(), y, z * a.sin());
            let oriented = match seed / 2 % 3 {
                0 => q,
                1 => DVec3::new(-y, q.z, q.x),
                _ => DVec3::new(q.z, q.x, y),
            };
            points.push(oriented * [0.3, 1., 300.][seed / 5 % 3]);
        }
    }
    let root = DVec3::new(0.02, -0.035, 0.014);
    let frame = DMat3::from_rotation_x(phase) * DMat3::from_rotation_z(0.13);
    let run = |stop| seat(&profile, &points, root, frame, 0.16, &AtomicBool::new(stop));
    let answer = run(false).unwrap();
    if matches!(seed, 34 | 35) {
        assert_eq!(answer.as_ref().map(Vec::len), Some(points.len()));
    }
    if answer.is_some() {
        assert!(run(true).is_err());
    }
    answer
}

pub fn clouds(seed: usize) -> (bool, Option<[Vec<[u64; 3]>; 4]>) {
    let mut profile = rig(seed, false);
    let left = seed.is_multiple_of(2);
    let hand = fixture_hand(&profile, left).unwrap();
    let frame = landmarks::proper(&hand);
    let world = |p| hand.root + frame * p * hand.length;
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    let quantity = [
        63, 64, 130, 479, 480, 481, 1023, 1024, 1025, 4097, 8192, 17651,
    ][seed % 12];
    let span = [1., 0.0001, 200., 1e-10, 0.43, 4.][seed / 12 % 6];
    let offset = if span == 4. {
        1e16
    } else {
        seed as f64 * 0.017
    };
    // Visit the cell centers in permuted order. Extra laps introduce
    // slightly displaced duplicates so selecting the wrong point differs.
    let mut current = Vec::new();
    mesh.positions.clear();
    for i in 0..quantity {
        let n = i * 389 % 5832;
        let x = (n % 18) as f64;
        let y = (n / 18 % 18) as f64;
        let z = (n / 324) as f64;
        let local = (DVec3::new(x, y, z) - DVec3::splat(8.5)) / 17.;
        mesh.positions
            .push(local * span + DVec3::splat(offset + (i / 5832) as f64 * 1e-9));
        current.push(world(local + DVec3::X * (i as f64 * 0.0001)));
    }
    profile.body.positions.clear();
    for i in 0..[31, 32, 291, 4095, 4096, 4097, 9097][seed % 7] {
        let n = i * 293 % 2304;
        let x = (n % 12) as f64 * 0.10 - 0.55;
        let y = (n / 12 % 16) as f64 * 0.10 - 1.35;
        let z = (n / 192) as f64 * 0.10 - 0.55;
        let v = DVec3::new(x, y, z + (i / 2304) as f64 * 0.001);
        profile.body.positions.push(world(v));
    }
    let turn = DMat3::from_rotation_x(0.13) * DMat3::from_rotation_y(seed as f64 * 0.019);
    let shift = DVec3::new(-0.2, 0.123, 0.04);
    let run = |stop| {
        coverage::clouds(
            &profile,
            &mesh,
            left,
            &current,
            turn,
            shift,
            &AtomicBool::new(stop),
        )
    };
    let cancelled = run(true).is_err();
    let bits = run(false).unwrap().map(|outputs| {
        outputs.map(|v| {
            v.into_iter()
                .map(|p| p.to_array().map(f64::to_bits))
                .collect()
        })
    });
    (cancelled, bits)
}

pub fn outline(seed: usize, detailed: bool) -> (bool, Vec<u64>) {
    let sign = if seed.is_multiple_of(2) { 1. } else { -1. };
    let mut skin = Vec::new();
    for j in 0..13 {
        for i in -2..=2 {
            for z in [-0.08, 0.08] {
                let x = i as f64 * 0.16 + 0.003 * (seed % 4) as f64 * j as f64;
                skin.push(DVec3::new(x, -1.2 + j as f64 * 0.12, z));
            }
        }
    }
    let tilt = DMat3::from_rotation_x(0.6 + (seed % 4) as f64 * 0.1)
        * DMat3::from_rotation_y((seed % 3) as f64 * 0.37);
    let source = skin.iter().map(|p| tilt * *p * 0.6).collect::<Vec<_>>();
    let fitted = if seed % 5 == 4 { &skin } else { &source };
    let run = |stop| {
        coverage::alignment(
            &source,
            fitted,
            &skin,
            sign,
            detailed,
            &AtomicBool::new(stop),
        )
    };
    let cancelled = run(true).is_err();
    let mut bits = vec![];
    if let Some((turn, shift)) = run(false).unwrap() {
        assert!(turn.determinant() > 0.);
        bits.extend(turn.to_cols_array().map(f64::to_bits));
        bits.extend(shift.to_array().map(f64::to_bits));
    }
    (cancelled, bits)
}

pub fn palms(seed: usize) -> (Vec<u64>, usize) {
    let mut profile = rig(seed, false);
    profile.body = surface_grid(27, 1.12, seed as f64 * 0.1, 0.0, 0.003, false);
    for p in &mut profile.body.positions {
        p.y += 1.1;
    }
    let size = [17, 23, 33, 65][seed % 4];
    let mut cloth = surface_grid(size, 0.19, seed as f64, 0.0045, 0.003, false);
    let shift = DVec3::new(if seed.is_multiple_of(2) { 0.37 } else { -0.37 }, 1.1, 0.0);
    for p in &mut cloth.positions {
        *p += shift;
    }
    let mut points = cloth.positions.clone();
    assert!(ease_palms(&profile, &cloth, &mut points, &AtomicBool::new(true)).is_err());
    assert_eq!(points, cloth.positions);
    ease_palms(&profile, &cloth, &mut points, &AtomicBool::new(false)).unwrap();
    let changed = points
        .iter()
        .zip(&cloth.positions)
        .filter(|(p, q)| p != q)
        .count();
    (
        points
            .into_iter()
            .flat_map(|p| p.to_array().map(f64::to_bits))
            .collect(),
        changed,
    )
}

pub fn bind(seed: usize) -> (usize, Vec<(u32, u32)>, Vec<u32>) {
    let rejected = seed % 8 == 7;
    let mut p = rig(seed, rejected);
    if seed % 8 == 6 {
        p.limit = 4;
    }
    let mode = match seed % 3 {
        0 => ShellFit::Unmatched,
        1 => ShellFit::FingerRow,
        _ => ShellFit::OppositeHand,
    };
    let mut points = vec![];
    let mut sides = vec![];
    let mut state = seed as u64 + 1;
    let mut uniform = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((state >> 32) as u32) as f64 / u32::MAX as f64
    };
    for i in 0..(2051 + seed) {
        let left = i.is_multiple_of(2);
        let x = if left { 0.37 } else { -0.37 };
        points.push(DVec3::new(
            x + (uniform() - 0.5) * 0.18,
            1. + uniform() * 0.33,
            (uniform() - 0.5) * 0.16,
        ));
        sides.push(left);
    }
    let test = |stop| shell::shell_binding(&p, &points, &sides, mode, &AtomicBool::new(stop));
    let out = test(false).unwrap();
    if p.limit < 8 || rejected {
        assert!(out.is_none());
        return (0, vec![], vec![]);
    }
    assert!(test(true).is_err());
    let skin = out.unwrap();
    assert_eq!(skin.offsets.len(), points.len() + 1);
    for range in skin.offsets.windows(2) {
        let row = &skin.influences[range[0] as usize..range[1] as usize];
        assert!((1..=8).contains(&row.len()));
        assert!(row.windows(2).all(|p| p[0].bone.0 < p[1].bone.0));
        assert!((row.iter().map(|w| w.weight).sum::<f32>() - 1.).abs() < 1e-6);
    }
    (
        points.len(),
        skin.influences
            .iter()
            .map(|i| (i.bone.0, i.weight.to_bits()))
            .collect(),
        skin.offsets,
    )
}

pub fn proposal(seed: usize) -> Vec<DVec3> {
    let p = rig(seed, false);
    let left = seed.is_multiple_of(2);
    let hand = fixture_hand(&p, left).unwrap();
    let closed = seed % 6 == 4;
    let correct = seed % 6 == 5;
    let mut src = vec![];
    let mut faces = vec![];
    for row in 0..=96 {
        let t = row as f64 / 96.;
        let y = if row == 90 { 0.94 } else { t };
        let flare = if y < 0.145 { 0.12 } else { 0.10 };
        let depth = if y < 0.145 { 0.04 } else { 0.10 };
        let thumb = if (0.15..0.30).contains(&y) { 0.065 } else { 0. };
        for j in 0..=24 {
            let angle = (j % 24) as f64 * std::f64::consts::TAU / 24.;
            let k = src.len() as u32;
            src.push(DVec3::new(
                thumb + angle.cos() * flare,
                y,
                angle.sin() * depth,
            ));
            if row != 0 && j != 0 {
                for tri in [[k - 26, k - 25, k - 1], [k - 1, k - 25, k]] {
                    faces.push(Face {
                        vertices: tri.map(VertexId),
                        slot: 0,
                    });
                }
            }
        }
    }
    if closed {
        src.extend([DVec3::Y * 0.94; 128]);
    }
    // A duplicated forearm point cannot alter the rim or thumb. Force
    // both orientations onto and across a normalization page boundary.
    if seed < 4 {
        src.resize([4095, 4096, 4097, 8192][seed], src[1250]);
    }
    let export = match (seed / 2) % 3 {
        0 => DMat3::IDENTITY,
        1 => DMat3::from_cols(DVec3::X, -DVec3::Z, DVec3::Y),
        _ => DMat3::from_cols(DVec3::Z, -DVec3::X, -DVec3::Y),
    };
    let current = src
        .iter()
        .map(|v| {
            let y = if correct { v.y } else { -v.y };
            hand.root + hand.frame * DVec3::new(v.x, y, v.z) * hand.length
        })
        .collect::<Vec<_>>();
    let units = [0.18, 1., 100., 1000.][seed % 4];
    let mesh = Mesh {
        positions: src
            .iter()
            .map(|v| export * *v * units + DVec3::new(0.2, 0.4, 0.3))
            .collect(),
        faces,
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let stop = AtomicBool::new(false);
    assert!(gauntlet::run(&p, &mesh, left, &current, &AtomicBool::new(true)).is_err());
    let trial = gauntlet::run(&p, &mesh, left, &current, &stop).unwrap();
    if closed || correct {
        assert!(trial.is_none());
        return vec![];
    }
    let (rigid, mut seated) = trial.unwrap();
    assert_ne!(rigid, seated);
    let mut values = rigid.clone();
    values.extend_from_slice(&seated);
    // Perturb across a shared seam and a very short bevel.
    seated[24].x += 0.1;
    seated[1].y -= 0.02;
    assert!(bound_correction(&rigid, &mesh.faces, &mut seated, &AtomicBool::new(true)).is_err());
    bound_correction(&rigid, &mesh.faces, &mut seated, &stop).unwrap();
    assert_eq!(seated[0], seated[24]);
    values.extend(seated);
    values
}

// Both implementations receive the same ordered set of faces. The old
// solver takes expanded triangles, the new one borrows their original IDs.
trait PressureFace {
    fn from_face(mesh: &Mesh, id: usize) -> Self;
}
impl PressureFace for [DVec3; 3] {
    fn from_face(mesh: &Mesh, id: usize) -> Self {
        mesh.faces[id]
            .vertices
            .map(|v| mesh.positions[v.0 as usize])
    }
}
impl PressureFace for ad_domain::FaceId {
    fn from_face(_: &Mesh, id: usize) -> Self {
        Self(id.try_into().unwrap())
    }
}

// Exercise each projection schedule, including partial stencil batches,
// repeated seam points, faces straddling several cells and a rejected fit.
pub fn pressure(seed: usize) -> (Vec<u64>, Vec<DVec3>, bool) {
    let phase = seed as f64 * 0.35;
    let n = [11, 23, 33, 47][seed % 4];
    let span = [0.045, 0.078, 0.105][seed / 4 % 3];
    let body = surface_grid(27, 0.145, phase, 0., 0.002, false);
    let z = if seed.is_multiple_of(3) {
        -0.0045
    } else {
        -0.0007
    };
    let mut mesh = surface_grid(n, span, 0.2 - phase, z, 0.003, false);
    mesh.positions.push(mesh.positions[0]);
    let stop = &AtomicBool::new(false);
    let cancelled = &AtomicBool::new(true);
    let surface = ad_geometry::Surface::build(&body, stop).unwrap();
    let base = &mesh.positions;
    let mut rest = base.clone();
    for p in &mut rest {
        p.z -= (p.x * 126.).sin() * 0.001;
    }
    let crossings: Vec<_> = (0..mesh.faces.len())
        .map(|i| PressureFace::from_face(&mesh, i))
        .collect();
    let mut audit = vec![];
    let mut values = vec![];
    for mode in [
        Projection::Seat,
        Projection::Lift,
        Projection::Follow,
        Projection::Finish {
            mesh: &mesh,
            seated: &rest,
            crossings: &crossings,
        },
    ] {
        let final_pass = matches!(mode, Projection::Finish { .. });
        let Pressure { mut trial, samples } = hand_pressure(&surface, base, mode, false, stop)
            .unwrap()
            .unwrap();
        assert_ne!(trial, *base);
        let (count, sum) = sampled_depth(&surface, &trial, &samples, stop).unwrap();
        audit.extend([samples.len() as u64, count as u64, sum.to_bits()]);
        audit.extend(samples.into_iter().map(|i| i as u64));
        values.extend_from_slice(&trial);
        if final_pass {
            // A narrow bevel uses the local rebalance followed by a global gain.
            trial[1].z += 0.02;
            trial.last_mut().unwrap().x += 0.004;
            release::limit(&rest, base, &mesh.faces, &mut trial, stop).unwrap();
            assert_eq!(trial[0], *trial.last().unwrap());
            values.extend_from_slice(&trial);
            assert!(release::limit(&rest, base, &mesh.faces, &mut trial, cancelled).is_err());
            values.extend(trial);
        }
    }
    assert!(hand_pressure(&surface, base, Projection::Seat, false, cancelled).is_err());
    let clear = vec![DVec3::Z * 0.01; 23];
    assert!(
        hand_pressure(&surface, &clear, Projection::Seat, true, stop)
            .unwrap()
            .is_none()
    );
    // A shell marked clear still needs projection if any initial material
    // force strictly exceeds its clearance. Plane contacts alone do not count.
    // Compare both the decision and every resulting row against the reference.
    for mode in [
        Projection::Seat,
        Projection::Lift,
        Projection::Follow,
        Projection::Finish {
            mesh: &mesh,
            seated: &rest,
            crossings: &crossings,
        },
    ] {
        match hand_pressure(&surface, base, mode, true, stop).unwrap() {
            None => audit.push(0),
            Some(Pressure { trial, samples }) => {
                audit.push(1 + samples.len() as u64);
                audit.extend(samples.into_iter().map(|id| id as u64));
                values.extend(trial);
            }
        }
    }
    let mut trial = base.clone();
    release::finish(&body, &mesh, &rest, &mut trial, stop).unwrap();
    let changed = trial != *base;
    values.extend(trial);
    (audit, values, changed)
}
