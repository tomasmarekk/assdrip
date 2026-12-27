use ad_domain::{Face, VertexId};

fn face(indices: [u32; 3]) -> Face {
    Face {
        vertices: indices.map(VertexId),
        slot: 0,
    }
}

fn tube(radius: f64, start: f64, end: f64) -> Mesh {
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    mesh.faces.clear();
    mesh.positions.clear();
    for h in 0..=16 {
        let y = start + (end - start) * f64::from(h) / 16.;
        for (j, (x, z)) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)]
            .into_iter()
            .enumerate()
        {
            mesh.positions.push(DVec3::new(radius * x, y, radius * z));
            if h < 16 {
                let a = 4 * h + j as u32;
                let b = 4 * h + (j as u32 + 1) % 4;
                mesh.faces
                    .extend([face([a, a + 4, b]), face([b, a + 4, b + 4])]);
            }
        }
    }
    for corner in &mut mesh.corners {
        corner.normal = glam::Vec3::ZERO;
    }
    mesh.corners
        .resize(mesh.faces.len() * 3, mesh.corners[0].clone());
    mesh.skin.offsets.resize(mesh.positions.len() + 1, 0);
    mesh
}

pub fn run(seed: usize) -> (Vec<bool>, Vec<&'static str>, u64, Vec<usize>, Vec<bool>) {
    let stop = AtomicBool::new(false);
    let mut body = tube(0.045, -1.05, 0.95);
    for p in &mut body.positions {
        p.x += 0.007 + (seed as f64 * 1.1).sin() * 0.001;
    }
    let rig = ad_domain::Skeleton(
        [("neck_01", -0.1), ("head", 0.1)]
            .map(|(name, y)| {
                let bind = glam::DMat4::from_translation(DVec3::Y * y);
                ad_domain::Bone {
                    name: name.into(),
                    parent: None,
                    bind,
                    inverse_bind: bind.inverse(),
                }
            })
            .into(),
    );
    let profile = Profile { body, rig };
    let mut m = tube(0.075, -0.8, 0.);
    m.faces.extend([face([64, 66, 65]), face([64, 67, 66])]);
    match seed % 8 {
        1 => {
            for p in &mut m.positions {
                p.y *= 0.1;
            }
        }
        2 | 3 => {
            m.positions.extend_from_within(64..68);
            m.faces[128..].clone_from_slice(&[face([68, 70, 69]), face([68, 71, 70])]);
            if seed % 8 == 3 {
                for p in &mut m.positions[68..] {
                    p.x += 0.002;
                }
            }
        }
        4 => m.faces.extend_from_within(128..130),
        5 | 6 => {
            for p in &mut m.positions {
                p.y *= 1.25;
            }
            for p in &mut m.positions[60..64] {
                p.y = -0.008;
            }
            m.faces.extend([face([60, 61, 62]), face([60, 62, 63])]);
            if seed % 8 == 6 {
                for f in &mut m.faces[130..] {
                    f.vertices.swap(0, 1);
                }
            }
        }
        7 => {
            for p in &mut m.positions {
                p.x = p.x.signum() * 0.11 + 0.055;
                p.z = p.z.signum() * 0.11 + 0.055;
            }
        }
        _ => {}
    }
    m.corners.resize(m.faces.len() * 3, m.corners[0].clone());
    m.skin.offsets.resize(m.positions.len() + 1, 0);
    let cut = [
        Cut::Upper,
        Cut::Legs,
        Cut::Placed,
        Cut::Sleeves,
        Cut::Outfit,
    ][seed % 5];
    let detection = find(&profile, &m, &m.positions, cut, &stop).unwrap();
    let area = fraction(&m, &m.positions, &detection.mask).to_bits();
    let parents = vertex_islands(&m, &stop).unwrap();
    m.positions = vec![DVec3::ZERO; 240];
    m.faces = (0..236)
        .map(|i| {
            let v = if i < 230 { i } else { i + 2 };
            face([v, v + 1, v + 2])
        })
        .collect();
    let hits = (0..20)
        .chain(230..234 + seed as u32 % 3)
        .map(FaceId)
        .collect::<Vec<_>>();
    let mask = components(&m, &hits, &stop).unwrap();
    (detection.mask, detection.regions, area, parents, mask)
}

type Extracted = std::result::Result<(Vec<bool>, String), String>;

pub fn split(seed: usize, axis: usize, positive: bool) -> Extracted {
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    mesh.faces.clear();
    mesh.positions.clear();
    let gap = (seed % 13) as f64 * 0.36;
    for (a, b) in [(0., 1.), (1. + gap, 10.)] {
        let i = mesh.positions.len() as u32;
        for (x, y) in [(0., a), (1., a), (0., b)] {
            let mut p = DVec3::ZERO;
            p[axis] = y;
            p[(axis + 1) % 3] = x;
            mesh.positions.push(p);
        }
        mesh.faces.push(face([i, i + 1, i + 2]));
    }
    if seed % 7 == 1 {
        mesh.faces[0].vertices[2] = VertexId(4);
    }
    if seed.is_multiple_of(4) {
        for _ in 0..11 {
            mesh.faces.extend_from_within(..);
        }
    }
    choose(
        &mesh,
        Selection::Side { axis, positive },
        &AtomicBool::new(false),
    )
    .map_err(|e| e.to_string())
}

pub fn material(n: usize, slots: Vec<usize>) -> Extracted {
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    mesh.faces = vec![face([0, 1, 2]); n];
    mesh.slots = 32;
    mesh.faces[n - 1].slot = 31;
    choose(
        &mesh,
        Selection::Materials { slots },
        &AtomicBool::new(false),
    )
    .map_err(|e| e.to_string())
}

pub fn stop(axis: usize) -> Extracted {
    let mesh = surface_grid(2, 1., 0., 0., 0., false);
    choose(
        &mesh,
        Selection::Side {
            axis,
            positive: true,
        },
        &AtomicBool::new(true),
    )
    .map_err(|e| e.to_string())
}
