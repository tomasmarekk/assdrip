// Sections use the full source arrays, including zeroed coordinates on
// the opposite hand. Compare both the numeric frame and the exact stack
// order so duplicate edges and UV chains cannot cancel in a checksum.
pub struct Detected {
    pub left: bool,
    pub indices: Vec<usize>,
    pub digits: Vec<Vec<usize>>,
    pub local: Vec<DVec3>,
}

pub fn detect_case(seed: usize, check_cancel: bool) -> Option<Vec<Detected>> {
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    mesh.positions.clear();
    mesh.faces.clear();
    let mut sides = Vec::new();
    let case = seed % 16;
    let pair = !(seed / 16).is_multiple_of(3);
    let rotation = DMat3::from_axis_angle(
        [DVec3::X, DVec3::Y, DVec3::Z][seed % 3],
        std::f64::consts::FRAC_PI_2 * ((seed / 3) % 4) as f64,
    );
    let scale = [0.002, 0.1, 1., 1000.][(seed / 5) % 4];
    let levels = match case {
        4 => 1117,
        10 => 69,
        _ => 13,
    };
    for hand in 0..=usize::from(pair) {
        let left = (hand + seed / 2).is_multiple_of(2);
        let sign = if left && case != 6 { 1. } else { -1. };
        let side = left ^ (case == 8);
        let begin = mesh.positions.len();
        let transform = |p: DVec3| rotation * p * scale;
        for (finger, mut start) in [-0.39, -0.46, -0.50, -0.47, -0.27].into_iter().enumerate() {
            if case == 2 && finger == 4 {
                start = -0.47;
            }
            if case == 14 && finger == 4 {
                continue;
            }
            let mut last = 0;
            for k in 0..=levels {
                let t = f64::from(k) / f64::from(levels);
                let top = [-0.20, -0.14, -0.114, -0.27][seed % 4];
                let end = if case == 3 { -0.35 } else { top };
                let z = if case == 7 {
                    0.
                } else {
                    sign * 0.06 * (1. - t)
                };
                let u = (finger as f64 - 2.) * if case == 11 { 0.05 } else { 0.12 };
                let y = start + (end - start) * t;
                let id = mesh.positions.len() as u32;
                mesh.positions.push(transform(DVec3::new(u, y, z)));
                mesh.positions
                    .push(transform(DVec3::new(u + 0.018, y, z + 0.003 * sign)));
                if k > 0 {
                    for vertices in [[last, last + 1, id], [last + 1, id + 1, id]] {
                        mesh.faces.push(ad_domain::Face {
                            vertices: vertices.map(ad_domain::VertexId),
                            slot: 0,
                        });
                    }
                }
                last = id;
                if k == levels / 2 && case != 0 {
                    // The next two faces start on the other side of a seam.
                    // Multiple duplicates must link in predecessor order.
                    for _ in 0..=seed % 3 {
                        last = mesh.positions.len() as u32;
                        mesh.positions
                            .extend_from_within(id as usize..id as usize + 2);
                    }
                }
            }
        }
        if case == 12 {
            mesh.faces.push(ad_domain::Face {
                vertices: [begin as u32, begin as u32 + 2, begin as u32 + 34]
                    .map(ad_domain::VertexId),
                slot: 0,
            });
        }
        mesh.positions.push(transform(DVec3::new(0., 0.5, 0.)));
        sides.resize(mesh.positions.len(), side);
    }
    if case == 4 && pair && seed != 36 {
        // Alternate the two materials in source order across 2048-point
        // pages and repeat a corner exactly at a face batch boundary.
        let half = sides.len() / 2;
        let interleave = |i: usize| (i % half) * 2 + i / half;
        let old = mesh.positions.clone();
        let labels = sides.clone();
        for i in 0..sides.len() {
            mesh.positions[interleave(i)] = old[i];
            sides[interleave(i)] = labels[i];
        }
        let mut repeat = mesh.faces[2047].clone();
        repeat.vertices[2] = repeat.vertices[1];
        mesh.faces.insert(2048, repeat);
        for f in &mut mesh.faces {
            for id in &mut f.vertices {
                id.0 = interleave(id.0 as usize) as u32;
            }
        }
    }
    if case % 2 == 1 {
        mesh.faces.reverse();
        for face in &mut mesh.faces {
            face.vertices.swap(0, 1);
        }
    }
    if check_cancel {
        assert!(identify(&mesh, &sides, &AtomicBool::new(true)).is_err());
    }
    let hands = identify(&mesh, &sides, &AtomicBool::new(false)).unwrap()?;
    Some(
        hands
            .into_iter()
            .map(|g| Detected {
                left: g.left,
                indices: g.indices,
                // Do not materialize five nested lists inside the search benchmark.
                digits: if check_cancel {
                    ordered(g.digits)
                } else {
                    Vec::new()
                },
                local: g.local,
            })
            .collect(),
    )
}
