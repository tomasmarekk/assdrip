// The same whole-outfit solver runs with each revision's own Mesh and Surface.
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq)]
enum Cut {
    Outfit = 2,
}
#[derive(Clone, Copy)]
struct Pattern {
    cut: Cut,
    low: f64,
    high: f64,
    cuff: f64,
    turns: u8,
    straighten: f64,
    pose: Option<()>,
    skip_correction: bool,
    sleeve_weights: bool,
}
thread_local! {
    static TRIALS: Cell<(u32,bool)> = const { Cell::new((0,false)) };
}
fn record(p: Pattern) {
    TRIALS.with(|log| {
        let (n, _) = log.get();
        log.set((n + 1, p.low == 0.29 && p.high == 0.85));
    });
}
fn tube(rings: usize, sides: usize, height: f64, width: f64, depth: f64, kind: u32) -> Mesh {
    let positions = crate::shape(height, rings, sides, width, depth, kind);
    let faces = crate::faces(rings, sides as u32)
        .into_iter()
        .map(|v| Face {
            vertices: v.map(VertexId),
            slot: 0,
        })
        .collect();
    Mesh {
        positions,
        faces,
        corners: vec![
            Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.,
                uv: [Vec2::ZERO; 4]
            };
            6 * rings * sides
        ],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    }
}

// A cuff and a pleat can occupy the same range in X. Only the UV seam
// connects the two halves of each sleeve across the missing middle faces.
pub(crate) fn draped_case(case: u32) -> Result<Option<Vec<DVec3>>> {
    let mut profile = unskinned(tube(32, 24, 1.75, 0.12, 0.11, 3).positions, vec![]);
    let scenario = case % 16;
    for (suffix, sign) in [("r", -1.0), ("l", 1.0)] {
        for (name, x, y) in [
            ("upperarm", 0.15, 1.38),
            ("lowerarm", 0.3, 1.11),
            ("hand", 0.42, 0.92),
        ] {
            if scenario == 5 && name == "hand" && suffix == "r" {
                continue;
            }
            let p = DVec3::new(sign * x, y, 0.011);
            profile.rig.0.push(Bone {
                name: format!("{name}_{suffix}"),
                parent: None,
                bind: DMat4::from_translation(p),
                inverse_bind: DMat4::from_translation(-p),
            });
        }
    }
    let mut mesh = unskinned(vec![], vec![]).body;
    let compact = (case / 16).is_multiple_of(2);
    let rings = if scenario == 15 { 2100 } else { 16 };
    for sign in [-1., 1.] {
        for fold in [false, true] {
            let mut end = if fold { -0.98 } else { -0.46 };
            if !fold && scenario == 6 {
                end = -0.56;
            }
            let x = if compact { 0.127 } else { 0.135 };
            let wide = if compact { 0.165 } else { 0.19 };
            let depth = match scenario {
                2 => 0.038,
                3 => 0.03800000000001,
                4 => 0.201,
                _ => 0.064,
            };
            let z = if fold {
                0.011
            } else {
                sign * f64::from(case / 16) * 0.003
            };
            for j in 0..=rings {
                let t = f64::from(j) / f64::from(rings);
                let y = -0.195 + t * (end + 0.195);
                let a = DVec3::new(sign * x, y, z - depth * 0.5);
                let b = DVec3::new(sign * wide, y, z + depth * 0.5);
                let id = mesh.positions.len() as u32;
                mesh.positions.extend([a, b]);
                if j != 0 && !(scenario == 1 && sign > 0. && !fold) {
                    for ids in [[id - 2, id - 1, id], [id - 1, id + 1, id]] {
                        mesh.faces.push(Face {
                            vertices: ids.map(VertexId),
                            slot: 0,
                        });
                    }
                }
                if j == rings / 2 {
                    let mut copies = [a, b];
                    if scenario == 7 && !fold {
                        for p in &mut copies {
                            p.z += 1e-8;
                        }
                    }
                    mesh.positions.extend(copies);
                }
            }
        }
    }
    if scenario == 8 {
        mesh.faces.clear();
    }
    if scenario == 9 {
        mesh.positions[0].x = 0.281;
    }
    if scenario == 10 {
        mesh.positions[0].z = 0.201;
    }
    if scenario == 11 {
        mesh.faces.reverse();
    }
    let floor = match scenario {
        12 => 0.38,
        13 => 0.035,
        _ => 0.1,
    };
    let stop = AtomicBool::new(matches!(scenario, 9 | 10 | 12 | 14));
    arms::drape_test(&profile, &mesh, floor, &stop)
}

pub(crate) fn exercise(case: u32) -> (Result<Vec<DVec3>>, (u32, bool)) {
    let mut pattern = Pattern {
        cut: Cut::Outfit,
        low: 0.052,
        high: 0.879,
        cuff: 0.58,
        turns: 0,
        straighten: 0.,
        pose: None,
        skip_correction: false,
        sleeve_weights: false,
    };
    let mut body = tube(
        40,
        24,
        1.75,
        if case == 40 { 0.30 } else { 0.124 },
        0.122,
        3,
    );
    let mut mesh = tube(
        if case == 41 { 511 } else { 32 },
        32,
        1.,
        0.095 + 0.009 * (case % 13) as f64,
        0.112,
        case % 4,
    );
    let mut joints = vec![];
    if case % 3 != 1 {
        for (suffix, sign) in [("r", -1.0), ("l", 1.0)] {
            for (name, x, y) in [
                ("upperarm", 0.15, 1.38),
                ("lowerarm", 0.3, 1.11),
                ("hand", 0.42, 0.92),
                ("middle_03", 0.46, 0.87),
            ] {
                let position = DVec3::new(sign * x, y, 0.011);
                joints.push(Bone {
                    name: format!("{name}_{suffix}"),
                    parent: None,
                    bind: DMat4::from_translation(position),
                    inverse_bind: DMat4::from_translation(-position),
                });
            }
        }
    }
    match case {
        40 => {
            // Wide cuffs overshoot either side, with a continuous two-sided
            // skirt and a torso close to the wearer at knee length.
            mesh = tube(40, 32, 1., 0.106, 0.11, 3);
            for sign in [-1., 1.] {
                for j in 0..160 {
                    mesh.positions
                        .push(DVec3::new(0.512 * sign, 0.49 + j as f64 * 0.0002, 0.));
                }
            }
        }
        41 => {
            for p in &mut mesh.positions {
                *p = DVec3::new(p.x, -p.z, p.y);
            }
        }
        42 => mesh.positions.clear(),
        43 => body.positions.clear(),
        44 => mesh.positions.iter_mut().for_each(|p| p.y = 0.),
        45 => pattern.turns = 2,
        61 => {
            // A planar, nondegenerate surface has no vertical torso or cuff bands.
            for p in &mut body.positions {
                p.x *= 1.0 + p.y * 0.23;
                p.z *= 1.0 + p.y * 0.23;
                p.y = 0.;
            }
        }
        46.. => {
            mesh = sample();
            let delta = 0.00015 * f64::from(case - 46);
            for p in &mut mesh.positions {
                p.y += delta;
                p.x *= 1.0 + delta;
            }
            match case % 5 {
                1 => mesh.faces.push(Face {
                    vertices: [0, 1, 14].map(VertexId),
                    slot: 0,
                }),
                2 => mesh.positions[3].z = -70.,
                3 => mesh.positions[13].x += 0.05,
                _ => (),
            }
        }
        _ => {
            for p in &mut mesh.positions {
                *p = match case % 8 {
                    1 => DVec3::new(p.x, -p.z, p.y),
                    2 => DVec3::new(p.x, p.z, -p.y),
                    3 => DVec3::new(p.x, -p.y, -p.z),
                    4 => DVec3::new(p.x, -p.y - 0.55, -p.z),
                    5 => DVec3::new(p.x, 0.7 - p.y, -p.z),
                    6 if p.y > 0.82 => p.with_x(p.x + 0.115),
                    7 => *p * 100.0,
                    _ => *p,
                };
            }
            if case % 5 == 2 {
                pattern.turns = 1;
            }
            if case % 7 == 4 {
                pattern.low = 0.108;
            }
        }
    }
    let profile = Profile {
        body,
        rig: Skeleton(joints),
        meta: Default::default(),
    };
    TRIALS.with(|log| log.set((0, false)));
    let fit = arms::register_outfit(&profile, &mesh, pattern, &AtomicBool::new(case == 45));
    (fit, TRIALS.with(Cell::get))
}
