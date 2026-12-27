fn wrist(root: DVec3, side: &str) -> Bone {
    let bind = glam::DMat4::from_translation(root);
    Bone {
        name: format!("hand_{side}"),
        parent: None,
        bind,
        inverse_bind: bind.inverse(),
    }
}

pub fn run(seed: usize) -> Vec<DVec3> {
    let mut cloud = vec![];
    let t = seed as f64;
    for x in [-0.33, -0.18, -0.03, 0.12] {
        for i in 0..21 {
            let s = (i as f64 * 0.71 + t).sin();
            cloud.push(DVec3::new(
                x + i as f64 * 0.004,
                -0.23 + s * 0.005,
                s * 0.012,
            ));
        }
    }
    if !seed.is_multiple_of(9) {
        cloud.push(DVec3::new(0.38, -0.11, -0.1));
    }
    if seed.is_multiple_of(3) {
        for i in 0..24 {
            cloud.push(DVec3::new(-0.25 + i as f64 * 0.003, -0.23, 0.));
        }
    }
    if let Some(row) = checked_scan(row(&cloud)) {
        let mut out = row.fingers.to_vec();
        out.push(row.thumb);
        out
    } else {
        vec![]
    }
}

// Use the measured row for both variants. Cases span both signs of palm
// depth, incomplete rigs and skin points on opposite sides of a batch.
pub fn anchor_case(seed: usize) -> Option<Vec<f64>> {
    let left = seed.is_multiple_of(2);
    let side = if left { "l" } else { "r" };
    let case = (seed / 2) % 16;
    let t = seed as f64;
    let sign = if left { 1. } else { -1. };
    let frame = DMat3::from_rotation_x(t * 0.31) * DMat3::from_rotation_z(t * 0.14);
    let hand = HandFrame {
        root: DVec3::new(0.5 * sign, 1.3, -0.17),
        length: 0.08 + t * 0.0007,
    };
    let world = |p: DVec3| hand.root + frame * p * hand.length;
    let mut body = surface_grid(2, 1., 0., 0., 0., false);
    body.positions.clear();
    body.faces.clear();
    let mut bones = vec![wrist(hand.root, side)];
    let mut samples = vec![];
    for (d, name) in ["pinky", "ring", "middle", "index", "thumb"]
        .iter()
        .enumerate()
    {
        let x = [-0.28, -0.135, 0., 0.135, 0.34][d];
        let y = [-0.84, -0.93, -1. + 0.09 * t.sin(), -0.92, -0.71][d];
        let z = if d == 4 { 0.24 } else { 0.06 } * sign;
        if d < 4 {
            let center = [-0.29, -0.14, 0.01, 0.16][d];
            for h in [0., 0.07, 0.14, 0.21] {
                if h > 0. && case == 11 {
                    continue;
                }
                for j in -10..=10 {
                    let a = (t + f64::from(j)).sin();
                    samples.push(DVec3::new(
                        center + 0.004 * f64::from(j),
                        -0.23 - h + 0.002 * a,
                        0.014 * a,
                    ));
                }
            }
        }
        for j in 1..=3 {
            if d == 1 && j == 2 && case == 2 {
                continue;
            }
            let height = match (case, d, j) {
                (3, 0, 2) => y,
                (5, 1, 2) => y - 0.10,
                _ => y * f64::from(j) / 3.,
            };
            let bind = glam::DMat4::from_translation(world(DVec3::new(x, height, z)));
            bones.push(Bone {
                name: format!("{name}_0{j}_{side}"),
                parent: None,
                bind,
                inverse_bind: bind.inverse(),
            });
        }
        if d == 4 && case == 8 {
            body.positions.resize(16_384, world(DVec3::splat(1.)));
        }
        if d != 1 || case != 4 {
            let reach = if case == 7 && d == 4 { 0.25 } else { 0.10 };
            body.positions.push(world(DVec3::new(x, y - reach, z)));
        }
    }
    samples.push(DVec3::new(0.38, -0.11, -0.1 * sign));
    if case != 6 {
        let offset = if case == 12 { -0.025 } else { 0.01 };
        samples.push(DVec3::new(offset, 0.31, 0.013));
    }
    for y in [0.2, 0., -0.25, -0.43] {
        if case != 9 {
            for x in [-0.11, 0.12] {
                body.positions.push(world(DVec3::new(x, y, x * 0.42)));
            }
        }
        if y != 0. {
            samples.push(DVec3::new(0.01, y / 1.5 + 0.31, -0.02));
        }
    }
    if case == 8 {
        samples.resize(48_000, DVec3::new(0., 0.55, 0.));
    }
    if case == 10 {
        body.positions.resize(8192, world(DVec3::splat(1.)));
    }
    let row = checked_scan(row(&samples)).expect("four distinct tubes and a thumb");
    let profile = Profile {
        rig: Skeleton(bones),
        body,
    };
    let fit = fitted(&profile, &hand, frame, left, &samples, row)?;
    let mut out = vec![fit.scale];
    out.extend(fit.pivot.to_array());
    out.extend(fit.turn.to_cols_array());
    for (p, shift) in fit.support {
        out.extend(p.to_array());
        out.extend(shift.to_array());
    }
    Some(out)
}

pub fn field(seed: usize) -> Vec<DVec3> {
    let t = seed as f64;
    let round = |x: f64| DVec3::new(x.sin() * 0.22, (x * 1.308).cos() * 0.64, x.cos() * 0.04);
    let m = Map {
        pivot: DVec3::ZERO,
        scale: 1.,
        turn: DMat3::from_rotation_y(0.07 * t),
        support: (0..27)
            .map(|i| {
                (
                    round(i as f64 + t * 0.5),
                    round(i as f64 + 1.623 * t) * 0.17,
                )
            })
            .collect(),
    };
    let mut nodes = std::collections::HashMap::new();
    for x in -5..6 {
        for y in -15..-4 {
            for z in -4..5 {
                let n = nodes.len();
                nodes.insert(glam::I64Vec3::new(x, y, z), n);
            }
        }
    }
    let mut out = field_case(&m, &nodes, &AtomicBool::new(false)).unwrap();
    out.extend((0..32).map(|i| m.shift((round(i as f64 + 0.125 * t) - m.pivot) * m.scale)));
    out
}

// The hand frames are input fixtures. Run place itself on both builds,
// including side filtering, rotation probes, field projection and edge limits.
impl HandFrame {
    fn new(_: &Profile, left: bool) -> Option<Self> {
        Some(Self {
            root: DVec3::new(if left { -0.52 } else { 0.52 }, 1.15, -0.1),
            length: if left { 0.091 } else { 0.103 },
        })
    }
}
mod landmarks {
    use super::*;
    pub(super) fn proper(hand: &HandFrame) -> DMat3 {
        DMat3::from_rotation_z(hand.root.x) * DMat3::from_rotation_x(0.413)
    }
}

pub fn placed(n: usize, flip: bool) -> Option<Vec<DVec3>> {
    let mut profile = Profile {
        rig: Skeleton(vec![]),
        body: surface_grid(2, 1., 0., 0., 0., false),
    };
    profile.body.positions.clear();
    let mut mesh = profile.body.clone();
    mesh.faces.clear();
    mesh.positions.resize(2 * n, DVec3::ZERO);
    let mut sides = vec![false; 2 * n];
    for left in [false, true] {
        let side = if left { "l" } else { "r" };
        let hand = HandFrame::new(&profile, left).unwrap();
        profile.rig.0.push(wrist(hand.root, side));
        let frame = landmarks::proper(&hand);
        let world = |p: DVec3| hand.root + frame * p * hand.length;
        let mut cloud = vec![
            DVec3::new(-0.38, -0.265, 0.),
            DVec3::new(0.38, -0.11, -0.1),
            DVec3::new(0., -0.5, 0.1),
            DVec3::new(0., 0.5, 0.),
            DVec3::new(0.01, 0.31, 0.013),
        ];
        for (d, name) in ["pinky", "ring", "middle", "index", "thumb"]
            .iter()
            .enumerate()
        {
            let x = [-0.28, -0.135, 0., 0.135, 0.34][d];
            let y = [-0.84, -0.93, -1., -0.92, -0.71][d];
            let z = if d == 4 { 0.24 } else { 0.06 };
            for j in 1..=3 {
                let p = world(DVec3::new(x, y * f64::from(j) / 3., z));
                let bind = glam::DMat4::from_translation(p);
                profile.rig.0.push(Bone {
                    name: format!("{name}_0{j}_{side}"),
                    parent: None,
                    bind,
                    inverse_bind: bind.inverse(),
                });
            }
            profile
                .body
                .positions
                .push(world(DVec3::new(x, y - 0.10, z)));
            if d < 4 {
                for j in -10..=10 {
                    cloud.push(DVec3::new(
                        -0.30 + 0.15 * d as f64 + f64::from(j) * 0.004,
                        -0.23,
                        f64::from(j).sin() * 0.013,
                    ));
                }
            }
        }
        let offset = usize::from(left == flip);
        let orient = if flip {
            DMat3::from_cols(DVec3::Y, DVec3::Z, DVec3::X)
        } else {
            DMat3::IDENTITY
        };
        let reverse = if left {
            DVec3::new(-1., 1., -1.)
        } else {
            DVec3::ONE
        };
        // Also force the two cuff-reversed searches, with and without
        // the additional half turn around the longitudinal axis.
        let reverse = if matches!(n, 4097 | 8193) {
            reverse * DVec3::new(1., -1., -1.)
        } else {
            reverse
        };
        for j in 0..n {
            let t = j as f64;
            let p = cloud.get(j / 2).copied().unwrap_or_else(|| {
                DVec3::new(
                    (t * 0.143).sin() * 0.21,
                    (t * 0.045).cos() * 0.23 + 0.10,
                    (t * 0.074).sin() * 0.08,
                )
            });
            let id = 2 * j + offset;
            mesh.positions[id] = hand.root + orient * (p * reverse) * hand.length;
            sides[id] = left;
            if j > 3 && j.is_multiple_of(9) {
                mesh.faces.push(ad_domain::Face {
                    vertices: [id - 6, id - 2, id].map(|i| ad_domain::VertexId(i as u32)),
                    slot: 0,
                });
            }
        }
    }
    place(&profile, &mesh, &sides, &AtomicBool::new(false)).unwrap()
}
