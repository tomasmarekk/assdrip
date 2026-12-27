// The outer fit and weight mapper see the original module's own mesh types.
// The comparison includes both retained world axes and skirts near the origin.
#[derive(Clone, Copy)]
struct Pattern {
    low: f64,
    high: f64,
}
struct Shape {
    trunk: Vec<Oval>,
}

pub(crate) fn exercise(case: u32) -> crate::SkirtCheck {
    use ad_domain::BoneId;
    let stop = AtomicBool::new(false);
    let pattern = Pattern {
        low: 0.226,
        high: 0.57,
    };
    let n: usize = if case == 32 {
        257
    } else {
        40 + (case % 7) as usize * 7
    };
    let rows = if case == 32 { 39 } else { 15 };
    let mut mesh = Mesh {
        positions: vec![],
        faces: vec![],
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: Skin {
            bones: 8,
            offsets: vec![0],
            influences: vec![],
        },
    };
    let y0 = match case % 5 {
        1 => 0.03,
        2 => 0.35,
        _ => 0.,
    };
    for k in 0..=rows {
        let t = k as f64 / rows as f64;
        let r = 0.15 + (1. - t) * (0.18 + (case % 4) as f64 * 0.035);
        for j in 0..n {
            let a = std::f64::consts::TAU * j as f64 / n as f64;
            let x = a.cos() * r + 0.025 * (t * 6.24).sin();
            let z = a.sin() * r * 0.86 + if case % 3 == 2 { -0.085 } else { 0.0 };
            mesh.positions.push(DVec3::new(x, y0 + 0.91 * t, z));
            if k < rows {
                let left = (k * n + j) as u32;
                let right = (k * n + (j + 1) % n) as u32;
                for v in [
                    [left, right, left + n as u32],
                    [right, right + n as u32, left + n as u32],
                ] {
                    mesh.faces.push(Face {
                        vertices: v.map(VertexId),
                        slot: 0,
                    });
                }
            }
            // Unpaired torso, leg, twist, ankle and pelvis rows with a tight budget.
            for (bone, weight) in [
                (0, 0.0625),
                (if x < 0. { 1 } else { 2 }, 0.375),
                (if x < 0. { 3 } else { 4 }, 0.25),
                (if x < 0. { 5 } else { 6 }, 0.25),
                (7, 0.0625),
            ] {
                mesh.skin.influences.push(Influence {
                    bone: BoneId(bone),
                    weight,
                });
            }
            mesh.skin.offsets.push(mesh.skin.influences.len() as u32);
        }
    }
    let up = [DVec3::Y, -DVec3::Y, DVec3::Z, -DVec3::Z][(case % 4) as usize];
    let mut rotated = mesh
        .positions
        .iter()
        .map(|p| {
            let offset = if case % 7 == 5 {
                DVec3::splat(1.7)
            } else {
                DVec3::ZERO
            };
            offset + DVec3::X * p.x + up * p.y + up.cross(DVec3::X) * p.z
        })
        .collect::<Vec<_>>();
    let rotation = axis(&rotated, &stop);
    if let Some(up) = rotation {
        turn(&mut rotated, up, &stop);
    }
    let mut src = Sections::new(&mesh, &stop).unwrap();
    if case % 9 == 4 || case == 32 {
        src.rows = src
            .rows
            .iter()
            .map(|r| {
                let mut row = r.to_vec();
                if case % 9 == 4 {
                    row.retain(|p| p.x < 0.015);
                } else {
                    row.extend_from_within(..);
                    row.extend_from_within(..);
                }
                row
            })
            .collect();
    }
    let body = Sections {
        origin: DVec3::new(0.0, -0.01, 0.015),
        height: 1.75,
        rows: Default::default(),
    };
    let target = Shape {
        trunk: (0..=STEPS)
            .map(|i| {
                let t = i as f64 / STEPS as f64;
                Oval {
                    mid: DVec2::new(0.006 * t, 0.08 * t * t),
                    radius: DVec2::new(0.14, 0.08),
                }
            })
            .collect(),
    };
    let positions = fit(&mesh, &src, &body, &target, pattern, &stop);
    let names = [
        "pelvis",
        "thigh_l",
        "thigh_r",
        "calf_twist_01_l",
        "calf_twist_01_r",
        "ankle_l",
        "ankle_r",
        "spine",
    ];
    let rig = Skeleton(
        names
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let side = if i % 2 == 0 { -1. } else { 1. };
                let bind = DMat4::from_translation(
                    DVec3::X * side * if case.is_multiple_of(2) { 0.09 } else { -0.09 },
                );
                Bone {
                    name: name.into(),
                    parent: None,
                    bind,
                    inverse_bind: bind.inverse(),
                }
            })
            .collect(),
    );
    let mut profile = Profile {
        body: mesh.clone(),
        rig,
        meta: Default::default(),
    };
    profile.body.positions = vec![DVec3::ZERO, DVec3::Y];
    let mut tx = ad_motion::Transfer {
        skin: mesh.skin.clone(),
        loss: (0..mesh.positions.len())
            .step_by(5)
            .map(|i| (i, 0.0625))
            .collect(),
    };
    pattern
        .balance_hem(&profile, &mesh, &mut tx, 4 + (case as usize % 5), &stop)
        .unwrap();
    crate::SkirtCheck {
        axis: rotation,
        upright: rotated,
        fit: positions,
        changed: tx.skin != mesh.skin,
        offsets: tx.skin.offsets,
        weights: tx
            .skin
            .influences
            .iter()
            .map(|v| (v.bone.0, v.weight.to_bits()))
            .collect(),
        loss: tx.loss.into_iter().map(|(i, v)| (i, v.to_bits())).collect(),
    }
}

// A gap must fall between the relative waist and rib planes. Vary one
// boundary at a time, including the last point of a multi-page section.
pub(crate) fn separate_top(case: u32) -> Option<(u64, u64)> {
    let stop = AtomicBool::new(false);
    let above = match case {
        0 => 0.78,
        1 => 0.78f64.next_down(),
        2 => 1.12f64.next_down(),
        3 => 1.12,
        _ => 0.9,
    };
    let x = if case == 4 { 0.10f64.next_up() } else { -0.10 };
    let gap = match case {
        5 => 56,
        6 => 57,
        7 => 68,
        8 => 69,
        9 => 122,
        _ => 60,
    };
    let waist = match case {
        10 => 0.12,
        11 => 0.12f64.next_down(),
        12 => 0.2f64.next_down(),
        13 => 0.2,
        _ => 0.165,
    };
    let ribs = if case == 14 {
        0.145
    } else {
        0.145f64.next_up()
    };
    let hem = if case == 15 { waist * 1.35 } else { 0.29 };
    let depth = if case == 16 {
        0.002
    } else {
        0.002f64.next_up()
    };
    let rows = (0..=STEPS)
        .map(|i| {
            if i == gap {
                return Vec::new();
            }
            let width = match i {
                13 => hem,
                56 => waist,
                89 => ribs,
                _ => 0.07,
            };
            let mut row = vec![DVec2::new(-width, -depth)];
            if case >= 17 && [56, 89, 13][(case - 17) as usize % 3] == i {
                row.resize(
                    [2046, 2047, 2048, 4096][(case - 17) as usize / 3],
                    DVec2::ZERO,
                );
            }
            row.push(DVec2::new(width, depth));
            row
        })
        .collect();
    let src = Sections {
        origin: DVec3::new(x, above, 0.),
        height: 1.,
        rows,
    };
    parts(&src, &stop).map(|(low, high)| (low.to_bits(), high.to_bits()))
}

pub(crate) fn opening(points: &[DVec3]) -> Option<[u64; 9]> {
    axis(points, &AtomicBool::new(false)).map(|r| r.to_cols_array().map(f64::to_bits))
}
