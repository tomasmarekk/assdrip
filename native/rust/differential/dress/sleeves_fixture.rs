// A tube with open UV seams, including a duplicate on every ring.
fn tube(mesh: &mut Mesh, x: f64, width: f64, drop: f64, shift: DVec2, rings: u32) {
    for i in 0..=rings {
        let t = f64::from(i) / f64::from(rings);
        for j in 0..=16 {
            let k = mesh.positions.len() as u32;
            let unit = DVec2::from_angle(f64::from(j % 16) * std::f64::consts::TAU / 16.);
            let centre = DVec2::new(x, 0.) + t * shift;
            let p = centre + width * unit;
            mesh.positions.push(DVec3::new(p.x, -drop * t, p.y));
            if i > 0 && j > 0 {
                for tri in [[k - 18, k - 1, k], [k, k - 17, k - 18]] {
                    mesh.faces.push(Face {
                        vertices: tri.map(VertexId),
                        slot: 0,
                    });
                }
            }
        }
    }
}

pub(crate) fn prepare(case: u32) -> Result<impl Fn() -> Result<Option<Vec<DVec3>>>> {
    let height = 1.52 + f64::from(case % 13) * 0.035;
    let mut body = Mesh {
        positions: crate::shape(height, 40, 24, 0.106, 0.118, 3),
        faces: crate::faces(40, 24)
            .into_iter()
            .map(|tri| Face {
                vertices: tri.map(VertexId),
                slot: 0,
            })
            .collect(),
        corners: vec![],
        slots: 1,
        uv_sets: 1,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    for p in &mut body.positions {
        *p += DVec3::new(0.021, -0.035, -0.008);
    }
    let mut mesh = Mesh {
        positions: vec![],
        faces: vec![],
        ..body.clone()
    };
    let mut joints = vec![];
    let rings = match case {
        40 => 321,
        41 => 80,
        _ => 40,
    };
    for (suffix, sign) in [("r", -1.), ("l", 1.)] {
        let drop = match (case, suffix) {
            (42, "l") => 0.93,
            (43, "l") => 0.59,
            _ => 0.43 + 0.007 * f64::from(case % 9),
        };
        let shift = match case {
            44 => DVec2::new(sign * 0.006, sign * 0.089),
            45 => DVec2::new(sign * -0.085, 0.),
            46 | 47 => DVec2::ZERO,
            _ => DVec2::new(sign * 0.002 * f64::from(case % 8), 0.012),
        };
        let width = 0.023 + f64::from(case % 7) * 0.004;
        tube(&mut mesh, sign * 0.145, width, drop, shift, rings);
        let shoulder = DVec3::new(0.17 * sign, 0.85 * height, 0.001);
        let elbow = DVec3::new(0.31 * sign, 0.69 * height, 0.029);
        let hand = match case {
            46 => elbow + DVec3::Y * 0.21,
            47 => elbow - DVec3::Y * 0.21,
            48 => elbow,
            _ => DVec3::new(0.44 * sign, 0.59 * height, 0.09),
        };
        for (name, p) in [("upperarm", shoulder), ("lowerarm", elbow), ("hand", hand)] {
            if case == 49 && suffix == "r" && name == "hand" {
                continue;
            }
            joints.push(ad_domain::Bone {
                name: format!("{name}_{suffix}"),
                parent: None,
                bind: DMat4::from_translation(p),
                inverse_bind: DMat4::from_translation(-p),
            });
        }
        // Separate trim near each cuff, and a point over the skirt.
        mesh.positions
            .push(DVec3::new(sign * 0.146, -drop + 0.015, 0.027));
        mesh.positions.push(DVec3::new(sign * 0.146, -0.82, 0.027));
    }
    if case == 50 {
        mesh.positions
            .extend([DVec3::new(0., -1., 0.085), DVec3::new(0., -1., -0.085)]);
    } else {
        tube(&mut mesh, 0., 0.094, 1., DVec2::new(0., -0.023), rings);
    }
    let floor = [0., 0.06, 0.21, 1.][case as usize % 4];
    let unit = [1., 0.001, 100., 1_000., 0.2][case as usize % 5];
    for p in &mut mesh.positions {
        *p = (*p + DVec3::new(0.123, 1. + floor, -0.097)) * unit;
    }
    let profile = Profile {
        body,
        rig: Skeleton(joints),
        meta: Default::default(),
    };
    let env = Envelope::new(&profile, &AtomicBool::new(false))?;
    let stop = AtomicBool::new(case == 51);
    Ok(move || fit(&env, &profile, &mesh, 0.003, &stop))
}

pub(crate) fn hem(case: u32) -> (Vec<DVec3>, bool) {
    let height = 1.5 + 0.011 * f64::from(case);
    let origin = DVec3::new(0.04, -0.12, -0.09);
    let mut points = Vec::new();
    let depth = 0.028 + 0.005 * f64::from(case % 7);
    for y in [0.085, 0.12, 0.21, 0.45, 0.60] {
        for x in [-0.08, -0.07, -0.06, 0., 0.06, 0.07, 0.08] {
            if x == 0. && case.is_multiple_of(11) {
                continue;
            }
            for z in [-(depth + 0.01 * x), 0.07] {
                points.push(origin + height * DVec3::new(x, y, z));
            }
        }
    }
    if case.is_multiple_of(3) {
        points.push(origin + height * DVec3::new(-0.078, 0.135, -0.037));
    }
    let calf = match case {
        50 => 0.,
        51 => f64::NAN,
        _ => 0.037 * height,
    };
    let first = points[0];
    move_hem(&mut points, origin, height, calf);
    let changed = points[0] != first;
    (points, changed)
}
