// Both solvers receive the same two independent oval tables, then bind
// against the same plane. Repeated edges are distinct source UV charts.
struct PairTables {
    sides: [[Oval; STEPS + 1]; 2],
}
fn table_pair(width: f64) -> PairTables {
    PairTables {
        sides: [1., 1.15].map(|s| {
            std::array::from_fn(|i| {
                let t = i as f64 / STEPS as f64;
                Oval {
                    mid: DVec2::new(width * (1. - 0.2 * t), 0.025 * t),
                    radius: DVec2::new(width * t * s, 0.049 + 0.06 * t),
                }
            })
        }),
    }
}

pub(crate) fn exercise(case: u32, turned: bool) -> Option<crate::HoseCheck> {
    use ad_domain::BoneId;
    let stop = AtomicBool::new(false);
    let mut mesh = Mesh {
        positions: vec![],
        faces: vec![],
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: Skin {
            bones: 4,
            offsets: vec![0],
            influences: vec![],
        },
    };
    let n = if case == 32 { 805 } else { 20 + case };
    for (x, r, lo, hi) in [
        (-0.09, 0.04, 0., 0.71),
        (0.09, 0.04, 0., 0.71),
        (0., 0.19, 0.68, 1.),
    ] {
        for i in 0..n {
            let at = mesh.positions.len() as u32;
            for j in [i, i + 1] {
                for dx in [-r, r] {
                    mesh.positions.push(DVec3::new(
                        x + dx,
                        lo + (hi - lo) * j as f64 / n as f64,
                        dx,
                    ));
                    mesh.skin.influences.push(Influence {
                        bone: BoneId(3),
                        weight: 1.,
                    });
                    mesh.skin.offsets.push(mesh.skin.influences.len() as u32);
                }
            }
            mesh.faces.extend([[0, 1, 2], [1, 3, 2]].map(|ids| Face {
                vertices: ids.map(|j| VertexId(at + j)),
                slot: 0,
            }));
        }
    }
    let corner = Corner {
        normal: Vec3::Z,
        tangent: Vec3::X,
        sign: 1.,
        uv: [Vec2::ZERO; 4],
    };
    mesh.corners = vec![corner.clone(); mesh.faces.len() * 3];
    match case % 8 {
        4 => mesh.faces[0].vertices[0] = VertexId(4 * n + 2),
        7 => mesh.positions[0].x = 0.,
        _ => {}
    }
    let up = if turned {
        DMat3::from_cols(DVec3::X, -DVec3::Z, DVec3::Y)
    } else {
        DMat3::IDENTITY
    };
    if turned {
        for p in &mut mesh.positions {
            *p = up.transpose() * (*p * 0.953 + DVec3::Y * 0.112);
        }
    }
    let pattern = Pattern {
        low: if case.is_multiple_of(2) { 0.226 } else { 0.015 },
        high: 0.51 + case as f64 * 0.003,
    };
    let pair = pattern.detect(&mesh, up, &stop).unwrap()?;
    let (placed, hem) = pair
        .projected(&mesh, pattern, case as f64 * 0.0005, &stop)
        .unwrap();
    let mut legs = placed.iter();
    for (v, &selected) in mesh.positions.iter_mut().zip(&pair.stocking) {
        if u8::from(selected) == 1 {
            *v = *legs.next().unwrap()
        }
    }
    assert!(legs.next().is_none());
    let body = Mesh {
        positions: vec![
            DVec3::new(-1., 0., 0.),
            DVec3::new(1., 0., 0.),
            DVec3::Y * 1.75,
        ],
        faces: vec![Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }],
        corners: vec![corner; 3],
        uv_sets: 0,
        slots: 1,
        skin: Skin {
            bones: 4,
            offsets: vec![0, 1, 2, 3],
            influences: (0..3)
                .map(|b| Influence {
                    bone: BoneId(b),
                    weight: 1.,
                })
                .collect(),
        },
    };
    let profile = Profile {
        body,
        rig: Skeleton(vec![]),
        meta: [("max_garment_influences", Limit((1 + case % 8) as u64))].into(),
    };
    pair.bind(&profile, &mut mesh, &stop).unwrap();
    Some(crate::HoseCheck {
        mask: pair.stocking.into_iter().map(u8::from).collect(),
        hem: hem.to_bits(),
        positions: placed
            .into_iter()
            .map(|p| p.to_array().map(f64::to_bits))
            .collect(),
        offsets: mesh.skin.offsets,
        weights: mesh
            .skin
            .influences
            .into_iter()
            .map(|i| (i.bone.0, i.weight.to_bits()))
            .collect(),
    })
}
