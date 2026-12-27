pub fn run(seed: usize) -> Vec<f64> {
    let mut out = vec![];
    let t = seed as f64;
    let turn = DMat3::from_rotation_x(t * 0.153) * DMat3::from_rotation_z(-t * 0.101);
    let mut points = Vec::new();
    let n = 8 + seed % 34;
    let mut adjacent = vec![vec![]; 4 * n];
    for (finger, length) in [0.26, 0.30, 0.22, 0.14].into_iter().enumerate() {
        for i in 0..n {
            let id = points.len();
            let x = 0.15 - finger as f64 * 0.1;
            let y = 0.01 + length * i as f64 / (n - 1) as f64;
            points.push(turn * DVec3::new(x, y, (i as f64 * 1.1 + t).sin() * 0.004));
            if i > 0 {
                adjacent[id - 1].push(id);
                adjacent[id].push(id - 1);
            }
        }
    }
    for i in 0..n {
        let id = points.len();
        points.push(turn * DVec3::new(0.06, -(i as f64) * 0.7 / (n as f64), 0.05));
        adjacent.push(vec![]);
        if i > 0 {
            adjacent[id - 1].push(id);
            adjacent[id].push(id - 1);
        }
    }
    let along = turn * DVec3::Y;
    out.extend(checked_scan(principal(&points)).unwrap().to_array());
    for r in [
        row_at(&points, &adjacent, along),
        best_row(&points, &adjacent, along, &AtomicBool::new(false)).unwrap(),
    ] {
        if let Some(row) = r {
            out.extend(row.across.to_array());
            out.extend(row.along.to_array());
            out.push(row.score);
            for f in row.digits {
                out.extend(f.base.to_array());
                out.extend(f.tip.to_array());
                out.push(f.height);
            }
        } else {
            out.push(-1.);
        }
    }
    out.push(checked_scan(palm_depth(&points, &adjacent, along)).unwrap_or(-1.));
    out
}
// Four unconnected tips above the cut and a wrist below. Vary the
// thumb in both depth directions and include ambiguous silhouettes.
pub fn palm_case(seed: usize) -> Option<f64> {
    let angle = (seed / 2) as f64;
    let turn = DMat3::from_rotation_x(0.137 * angle) * DMat3::from_rotation_z(-0.219 * angle);
    let mut points = Vec::new();
    let n = 12 + seed % 16;
    let mut graph = vec![vec![]; 4 * n];
    for (finger, length) in [0.26, 0.30, 0.22, 0.14].into_iter().enumerate() {
        for i in 0..n {
            let id = points.len();
            let x = 0.15 - finger as f64 * 0.1;
            let y = 0.01 + length * i as f64 / (n - 1) as f64;
            points.push(turn * DVec3::new(x, y, 0.));
            if i > 0 {
                graph[id - 1].push(id);
                graph[id].push(id - 1);
            }
        }
    }
    let width = match seed % 9 {
        0 => 0.149,
        1 => 0.51,
        _ => 0.255,
    };
    let depth = if seed.is_multiple_of(2) { -0.07 } else { 0.07 };
    for p in [
        DVec3::new(-0.15, -0.12, 0.),
        DVec3::new(0.15, -0.12, 0.),
        DVec3::new(width, -0.16, depth),
        DVec3::new(0., -0.45, 0.),
    ] {
        graph.push(vec![]);
        points.push(turn * p);
    }
    if seed.is_multiple_of(11) {
        graph[n - 1].push(2 * n - 1);
        graph[2 * n - 1].push(n - 1);
    }
    checked_scan(palm_depth(&points, &graph, turn * DVec3::Y))
}

pub fn blend(seed: usize) -> Vec<DVec3> {
    let t = seed as f64;
    let round = |x: f64| DVec3::new(x.sin() * 0.22, (x * 1.308).cos() * 0.64, x.cos() * 0.04);
    let anchors = (0..24)
        .map(|k| (round(t + k as f64), round(1.379 * t + k as f64) * 0.2))
        .collect();
    let points = (0..257)
        .map(|i| round((i as f64) * 1.37 + t * 0.49))
        .collect::<Vec<_>>();
    mapped(
        round(t) * 0.3,
        DMat3::from_rotation_z(t * 0.007),
        anchors,
        points,
    )
}

// Four independent tubes with a wide wrist. The source and wearer use
// different axes and scales. The seam duplicates the first vertex in
// each ring and crosses multiple 256-vertex application batches.
fn tube(mesh: &mut Mesh, x: f64, start: f64, end: f64, radius: f64) {
    for level in 0..=32 {
        let y = start + (end - start) * level as f64 / 32.;
        for side in 0..=8 {
            let angle = std::f64::consts::TAU * f64::from(side % 8) / 8.;
            let id = mesh.positions.len() as u32;
            mesh.positions.push(DVec3::new(
                x + radius * angle.cos(),
                y,
                radius.min(0.06) * angle.sin(),
            ));
            if level != 0 && side != 0 {
                for face in [[id - 10, id - 9, id], [id - 10, id, id - 1]] {
                    mesh.faces.push(ad_domain::Face {
                        vertices: face.map(ad_domain::VertexId),
                        slot: 0,
                    });
                }
            }
        }
    }
}

pub fn registration_case(seed: usize) -> (Option<Vec<DVec3>>, Vec<DVec3>, bool) {
    registration_with(seed, |_, _, _, _, _| {})
}

fn registration_with(
    seed: usize,
    inspect: impl FnOnce(&Profile, &Mesh, &HandFrame, &[bool], bool),
) -> (Option<Vec<DVec3>>, Vec<DVec3>, bool) {
    let left = seed.is_multiple_of(2);
    let side = if left { "l" } else { "r" };
    let case = (seed / 2) % 8;
    let turn =
        DMat3::from_rotation_x(0.19 * seed as f64) * DMat3::from_rotation_z(0.13 * seed as f64);
    let root = DVec3::new(if left { -0.5 } else { 0.5 }, 1.2, 0.07);
    let world = |p: DVec3| root + turn * p * (0.12 + seed as f64 * 0.0015);
    let mut body = surface_grid(2, 1., 0., 0., 0., false);
    body.positions.clear();
    body.faces.clear();
    let mut mesh = body.clone();
    let mut bones = vec![];
    let mut add = |name: &str, p: DVec3| {
        let bind = glam::DMat4::from_translation(world(p));
        bones.push(Bone {
            name: format!("{name}_{side}"),
            parent: None,
            bind,
            inverse_bind: bind.inverse(),
        });
    };
    add("hand", DVec3::ZERO);
    for (d, name) in ["pinky", "ring", "middle", "index"].iter().enumerate() {
        let x = [-0.28, -0.14, 0., 0.14][d];
        let tip = [-0.82, -0.94, -1., -0.93][d];
        for j in 1..=3 {
            if case == 4 && d == 1 && j == 2 {
                continue;
            }
            let y = if case == 6 && d == 1 && j == 2 {
                -1.02
            } else {
                tip * j as f64 / 3.
            };
            add(
                &format!("{name}_0{j}"),
                DVec3::new(x, y, if j == 2 { 0.013 } else { 0. }),
            );
        }
        if case != 5 || d != 1 {
            body.positions
                .push(world(DVec3::new(x, tip - 0.10, -0.006)));
        }
        let length = [0.14, 0.22, 0.30, 0.26][d];
        tube(
            &mut mesh,
            -0.15 + 0.1 * d as f64,
            0.01,
            length + 0.01,
            0.016,
        );
    }
    if case != 7 {
        tube(&mut mesh, 0., -0.69, -0.02, 0.17);
    }
    for y in [0.45, 0.28, 0., -0.24, -0.47] {
        let n = if case == 1 { 7 } else { 16 };
        for i in 0..n {
            let t = f64::from(i) * 0.59;
            let x = if case == 2 {
                0.24 + 0.04 * t.cos()
            } else {
                0.27 * t.cos()
            };
            body.positions.push(world(DVec3::new(x, y, 0.08 * t.sin())));
        }
    }
    let profile = Profile {
        body,
        rig: Skeleton(bones),
    };
    let hand = fixture_hand(&profile, left).unwrap();
    assert!(hand.hand.0 == 0);
    let row = Row {
        digits: std::array::from_fn(|i| {
            let base = DVec3::new(-0.15 + i as f64 * 0.1, 0.01, 0.);
            let height = [0.14, 0.22, 0.30, 0.26][i];
            Finger {
                base,
                tip: base + DVec3::Y * height,
                height,
            }
        }),
        across: DVec3::X,
        along: DVec3::Y,
        score: 1.,
    };
    let values = anchors(&profile, &hand, left, &mesh.positions, row);
    let axis = DMat3::from_rotation_z(0.007 * seed as f64);
    for p in &mut mesh.positions {
        *p = world(axis * *p);
    }
    let mut sides = vec![left; mesh.positions.len()];
    if case == 3 {
        mesh.positions.extend_from_within(..35);
        sides.resize(mesh.positions.len(), !left);
    }
    inspect(&profile, &mesh, &hand, &sides, left);
    let mut output = mesh.positions.clone();
    assert!(orient(&profile, &mesh, &sides, &mut output, &AtomicBool::new(true)).is_err());
    orient(
        &profile,
        &mesh,
        &sides,
        &mut output,
        &AtomicBool::new(false),
    )
    .unwrap();
    let changed = output != mesh.positions;
    (values, output, changed)
}
