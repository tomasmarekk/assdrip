// The source editor owns these two import records. The solvers use
// exactly the original mesh, names and triangle ranges in both versions.
mod ad_import {
    pub struct Part {
        pub name: String,
        pub faces: std::ops::Range<usize>,
    }
    pub struct Draft {
        pub mesh: super::Mesh,
        pub parts: Vec<Part>,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Pair = 2,
    Gloves,
    GloveLeft,
    GloveRight,
}

fn hands(seed: u32) -> Mesh {
    let mut m = surface_grid(2, 1., 0., 0., 0., false);
    sample(&mut m, seed % 7 != 2);
    let half = m.positions.len() / 2;
    // Two small tabs or a single unmatched one. They may also both lie
    // near the left hand, where attaching one to each side would be wrong.
    for i in 0..[0, 1, 2, 2, 2, 0][(seed / 3 % 6) as usize] {
        let v = m.positions[if seed.is_multiple_of(11) { 0 } else { i * half }];
        let base = m.positions.len() as u32;
        m.positions.extend([
            v + DVec3::Y * 0.012,
            v + DVec3::X * 0.01,
            v + DVec3::Z * 0.013,
        ]);
        m.faces.push(ad_domain::Face {
            vertices: [base, base + 1, base + 2].map(ad_domain::VertexId),
            slot: 0,
        });
    }
    let turn = DMat3::from_rotation_x(f64::from(seed % 9) * 0.05)
        * DMat3::from_rotation_z(f64::from(seed % 5) * 0.06);
    for p in &mut m.positions {
        *p = turn * *p * [1., 0.1, 1000.][(seed / 6 % 3) as usize];
    }
    // Duplicate corner IDs without changing positions or the face sequence.
    if seed % 5 <= 1 {
        for f in m.faces.iter_mut().step_by(9) {
            let old = m.positions[f.vertices[0].0 as usize];
            f.vertices[0] = ad_domain::VertexId(m.positions.len() as u32);
            m.positions.push(old);
        }
    }
    if seed.is_multiple_of(13) {
        m.faces[0].vertices[0] = ad_domain::VertexId(half as u32);
    }
    m
}

pub fn run(seed: u32) -> [Option<Vec<bool>>; 3] {
    use ad_import::{Draft, Part};
    let mut mesh = if seed < 96 {
        footwear::pair(seed)
    } else {
        hands(seed)
    };
    let mut parts = vec![];
    if seed < 96 {
        if seed % 8 <= 2 {
            let first = mesh.positions[..8].to_vec();
            mesh.positions[8..].copy_from_slice(&first);
            if seed % 8 == 1 {
                mesh.positions[8].z += 3.;
            }
        }
        let count = if seed % 3 == 2 { 4 } else { 2 };
        for i in 0..count {
            let tag = match (i < count / 2, seed % 6) {
                (true, 0 | 2) => "Glove.Right",
                (false, 0 | 2) => "GLOVES-Left.001",
                (true, 1) => "glove_right_left",
                _ => "piece",
            };
            parts.push(Part {
                name: tag.into(),
                faces: i * 16 / count..(i + 1) * 16 / count,
            });
        }
        match seed % 13 {
            2 => parts[1].faces.start += 1,
            3 => mesh.positions.push(DVec3::ZERO),
            4 => parts[0].faces.end -= 1,
            _ => (),
        }
    } else {
        parts.push(Part {
            name: "mesh".into(),
            faces: 0..mesh.faces.len(),
        });
    }
    let draft = Draft { mesh, parts };
    for kind in [Kind::GloveLeft, Kind::GloveRight] {
        assert_eq!(
            assignment(&draft, kind).unwrap().unwrap(),
            vec![kind == Kind::GloveLeft; draft.mesh.positions.len()]
        );
    }
    let request = |kind| match assignment(&draft, kind) {
        Ok(v) => v,
        Err(e) => {
            assert_eq!(
                e.to_string(),
                "Choose Both for two separate pieces. For one piece, select a side or use Self-position."
            );
            None
        }
    };
    let gloves = request(Kind::Gloves);
    assert_eq!(supports_pair(&draft), gloves.is_some());
    if let Some(sides) = &gloves {
        let mut seen = std::collections::BTreeMap::new();
        let mut shared = false;
        let rest: Vec<_> = draft
            .mesh
            .positions
            .iter()
            .zip(sides)
            .map(|(&p, &left)| {
                let key = p.to_array().map(|x| if x == 0. { 0 } else { x.to_bits() });
                shared |= *seen.entry(key).or_insert(left) != left;
                if left { p + DVec3::X * 5. } else { p }
            })
            .collect();
        let separate = pair::fixture(&draft.mesh, sides, &rest);
        assert_eq!(separate.is_some(), shared);
        if let Some(m) = separate {
            assert_eq!(m.positions, rest);
            assert_eq!(m.faces, draft.mesh.faces);
        }
    }
    [gloves, request(Kind::Pair), named_glove_sides(&draft)]
}
