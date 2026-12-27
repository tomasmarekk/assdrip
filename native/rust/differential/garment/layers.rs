fn arm(positive: bool) -> Armhole {
    Armhole {
        origin: DVec3::new(if positive { 0.03 } else { -0.03 }, 0.12, -0.01),
        outward: if positive { DVec3::X } else { DVec3::NEG_X },
        down: DVec3::NEG_Y,
        front: DVec3::Z,
        span: 0.26,
    }
}
pub fn run(n: u32, seed: usize) -> Vec<DVec3> {
    let stop = AtomicBool::new(false);
    let skin = surface_grid(
        n + 1,
        0.5,
        0.,
        0.,
        if seed.is_multiple_of(3) { 0. } else { 0.004 },
        seed % 5 == 1,
    );
    let top = surface_grid(
        n,
        0.36,
        seed as f64 * 0.1,
        0.012,
        if seed.is_multiple_of(3) { 0. } else { 0.003 },
        false,
    );
    let bottom = surface_grid(
        n + 2,
        0.43,
        seed as f64 * 0.4,
        0.012,
        if seed.is_multiple_of(3) { 0. } else { 0.012 },
        seed.is_multiple_of(2),
    );
    let arms = if seed.is_multiple_of(4) {
        vec![]
    } else {
        vec![arm(false), arm(true)]
    };
    let support = Support {
        skin: Surface::build(&skin, &stop).unwrap(),
        arms,
    };
    let source = Arc::new(top);
    let frozen = (0..source.positions.len())
        .filter(|i| (i + seed).is_multiple_of(11))
        .collect();
    let layer = Layer {
        source: source.clone(),
        settings: Layering {
            thickness_mm: 3,
            outward: 100,
            enabled: true,
            push_out: true,
            under_collar: false,
            ..Layering::default()
        },
        frozen,
    };
    let obstacle = Obstacle::new(&bottom, &stop).unwrap();
    assert_eq!(obstacle_points(&obstacle), bottom.positions.len());
    let mut output = Vec::new();
    for pressure in [1., 0.35, -0.62, 0.] {
        let mut mesh = source.clone();
        let gap = [0.0005, 0.003, 0.012][seed % 3];
        obstacle
            .displace(&support, &mut mesh, &layer, gap, pressure, &stop)
            .unwrap();
        for &i in &layer.frozen {
            assert_eq!(source.positions[i], mesh.positions[i]);
        }
        output.extend_from_slice(&mesh.positions);
    }
    for diffuse in [false, true] {
        let mut mesh = source.clone();
        let mut field = Field::default();
        for (i, &p) in source.positions.iter().enumerate() {
            if i % 7 == 0 {
                continue;
            }
            let dir = DVec3::new(p.x, p.y, 0.25).normalize();
            field.push(
                p,
                dir,
                if seed.is_multiple_of(7) {
                    0.004
                } else {
                    ((i + seed) % 37) as f64 * 0.0008
                },
            );
        }
        if diffuse {
            field.diffuse(&stop).unwrap();
        }
        field.apply(&mut mesh, &layer.frozen, &stop).unwrap();
        output.extend_from_slice(&mesh.positions);
    }
    let mut mesh = source.clone();
    obstacle
        .ease_armholes(
            &[arm(false), arm(true)],
            &mut mesh,
            &layer.frozen,
            0.012,
            &stop,
        )
        .unwrap();
    output.extend_from_slice(&mesh.positions);
    for p in &source.positions {
        let a = arm(p.x >= 0.);
        output.push(checked_direction(a.direction(*p, DVec3::Z)));
        output.push(checked_direction(support.direction(*p)));
        output.push(DVec3::splat(a.rib_share(*p)));
    }
    let neck = DVec3::new(0., 0., 0.035);
    let bind = glam::DMat4::from_translation(neck);
    let rig = ad_domain::Skeleton(vec![ad_domain::Bone {
        name: "neck_01".into(),
        parent: None,
        bind,
        inverse_bind: bind.inverse(),
    }]);
    let profile = Profile {
        rig,
        body: skin.clone(),
    };
    assert!(Armhole::new(&profile, "l").is_none());
    let shirt = layer;
    let tie = Layer {
        source: Arc::new(bottom.clone()),
        frozen: shirt.frozen.clone(),
        settings: Layering {
            under_collar: true,
            ..shirt.settings
        },
    };
    let mut meshes = vec![shirt.source.clone(), tie.source.clone()];
    fit_collar(&profile, &support.skin, &[shirt, tie], &mut meshes, &stop).unwrap();
    output.extend_from_slice(&meshes[0].positions);
    output.extend_from_slice(&meshes[1].positions);
    output
}

pub fn armhole_fixture(seed: usize) -> Vec<DVec3> {
    let stop = AtomicBool::new(false);
    let skin = surface_grid(9, 0.3, 0., 0., 0., seed.is_multiple_of(2));
    let mut obstacle = Obstacle::new(&skin, &stop).unwrap();
    // An overlap at the boundary remains eligible for the second arm.
    obstacle.lo.x = 0.;
    obstacle.hi.x = 0.;
    let phase = seed as f64 * 0.17;
    let spine = DVec3::new(0., 0.15, -0.041);
    let mut profile = Profile {
        rig: ad_domain::Skeleton(Vec::new()),
        body: skin.clone(),
    };
    let mut joint = |name: &str, position| {
        let bind = glam::DMat4::from_translation(position);
        profile.rig.0.push(ad_domain::Bone {
            name: name.into(),
            parent: None,
            bind,
            inverse_bind: bind.inverse(),
        });
    };
    joint("spine_05", spine);
    joint(
        "spine_03",
        spine + DVec3::new(0.03 * phase.sin(), -0.27, 0.01 * phase.cos()),
    );
    for (side, sign) in [("l", -1.), ("r", 1.)] {
        let p = spine + DVec3::new(sign * 0.006, 0.003 * phase.cos(), 0.001 * phase.sin());
        joint(&format!("upperarm_{side}"), p);
        joint(
            &format!("lowerarm_{side}"),
            p + DVec3::new(sign * 0.25, -0.04, 0.01 * phase),
        );
    }
    let mut arms = ["l", "r"].map(|side| Armhole::new(&profile, side).unwrap());
    let mut out = Vec::new();
    for a in &arms {
        out.extend([a.origin, a.down, a.front, a.outward, DVec3::splat(a.span)]);
    }
    let locked = BTreeSet::from([1, 127, 128, 255]);
    let mut source = skin.clone();
    source.positions = (0..259)
        .map(|i| {
            DVec3::new(
                if i % 11 == 2 { 0.001 } else { 0. },
                i as f64 * 0.00015,
                (i % 26) as f64 * 0.001,
            )
        })
        .collect();
    let mut moved = Vec::new();
    for _ in 0..2 {
        let mut mesh = Arc::new(source.clone());
        obstacle
            .ease_armholes(&arms, &mut mesh, &locked, 0.012, &stop)
            .unwrap();
        for &i in &locked {
            assert_eq!(mesh.positions[i], source.positions[i]);
        }
        assert_eq!(mesh.positions[2], source.positions[2]);
        for (&p, &q) in source.positions.iter().zip(&mesh.positions) {
            if p.z >= CELL {
                assert_eq!(p, q);
            }
        }
        moved.push(mesh.positions[0]);
        out.extend_from_slice(&mesh.positions);
        arms.reverse();
    }
    assert_ne!(moved[0], moved[1]);
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut cancelled = Arc::new(source.clone());
    assert!(
        obstacle
            .ease_armholes(&arms, &mut cancelled, &locked, 0.012, &stop)
            .is_err()
    );
    assert_eq!(cancelled.positions, source.positions);
    out
}

pub fn stack_fixture(seed: usize, neck: bool) -> (Vec<usize>, Vec<DVec3>, Vec<u8>) {
    let bind = glam::DMat4::from_translation(DVec3::new(0., 0., 0.035));
    let profile = Arc::new(Profile {
        rig: ad_domain::Skeleton(vec![ad_domain::Bone {
            name: if neck { "neck_01" } else { "other" }.into(),
            parent: None,
            bind,
            inverse_bind: bind.inverse(),
        }]),
        body: surface_grid(9, 0.45, 0.1, 0., 0.001, false),
    });
    let mut layers = (0..2 + seed % 4)
        .map(|i| {
            let code = seed * 7 + i * 11;
            Layer {
                source: Arc::new(surface_grid(
                    5 + (i % 2) as u32,
                    0.30,
                    i as f64,
                    0.011 + i as f64 * 0.0007,
                    0.003,
                    code.is_multiple_of(9),
                )),
                frozen: [0, 3 + code % 19].into_iter().collect(),
                settings: Layering {
                    enabled: !code.is_multiple_of(8),
                    thickness_mm: (code % 13) as u8,
                    push_out: code % 4 != 2,
                    outward: [0, 34, 100, 80, 100][code % 5],
                    inward: [70, 0, 100][code % 3],
                    tuck_in: code % 5 == 1,
                    tuck_strength: (code % 101) as u8,
                    under_collar: code % 6 == 1,
                },
            }
        })
        .collect::<Vec<_>>();
    let mut preview = StackPreview::default();
    let mut wire = StackPreview::default();
    let mut packets = Vec::new();
    let mut output = Vec::new();
    let mut prefixes = Vec::new();
    let stop = AtomicBool::new(false);
    for pass in 0..5 {
        let last = layers.len() - 1;
        match pass {
            2 => layers[last].settings.tuck_in ^= true,
            3 => layers[1].settings.under_collar ^= true,
            4 => {
                layers[last].frozen.insert(1);
            }
            _ => (),
        }
        prefixes.push(preview.reusable(&profile, &layers));
        packets.extend(wire.packet(&profile, &layers, &stop).unwrap());
        let meshes = preview.compute(&profile, &layers, &stop).unwrap();
        for m in meshes {
            output.extend_from_slice(&m.positions);
        }
    }
    (prefixes, output, packets)
}

pub fn tension_fixture(seed: usize) -> (Vec<DVec3>, bool) {
    let stop = AtomicBool::new(false);
    let n = match seed {
        23 => 39,
        24 => 33, // exactly 2,048 triangles
        25 => 64, // exactly 4,096 points
        26 => 65, // additional point batch and four full face batches
        27 => 66,
        _ => 8 + seed as u32,
    };
    let skin = surface_grid(n + 1, 0.45, 0., -0.02, 0.004, false);
    let body = Support {
        skin: Surface::build(&skin, &stop).unwrap(),
        arms: vec![],
    };
    let mut top = surface_grid(n, 0.32, seed as f64 * 0.24, 0.005, 0.005, false);
    // Split a subset of incident corners onto new UV vertices. These
    // stay attached to their first source point in the tension pass.
    let mut copies = Vec::new();
    if seed >= 27 {
        for face in top.faces.iter_mut().step_by(13) {
            let id = &mut face.vertices[0].0;
            copies.push(*id as usize);
            let p = top.positions[*id as usize];
            *id = top.positions.len() as u32;
            top.positions.push(p);
        }
    }
    let bottom = surface_grid(n + 2, 0.4, 0.1, 0., 0.012, seed.is_multiple_of(2));
    let mut layer = Layer {
        frozen: (0..top.positions.len())
            .filter(|i| (i + seed).is_multiple_of(13))
            .collect(),
        settings: Layering {
            outward: [30, 75, 100][seed % 3],
            ..Layering::default()
        },
        source: Arc::new(top),
    };
    let below = [(0, Obstacle::new(&bottom, &stop).unwrap())];
    let obstacles = if seed.is_multiple_of(3) {
        &below[..0]
    } else {
        &below[..]
    };
    let mut mesh = layer.source.clone();
    for (i, p) in Arc::make_mut(&mut mesh).positions.iter_mut().enumerate() {
        if (i + seed).is_multiple_of(7) && seed != 0 && !layer.frozen.contains(&i) {
            p.z += if seed % 2 == 1 { 0.025 } else { -0.017 };
            p.x += if seed.is_multiple_of(5) { 0.031 } else { 0.006 };
        }
    }
    for (i, &v) in copies.iter().enumerate() {
        let p = mesh.positions[v];
        Arc::make_mut(&mut mesh).positions[(n * n) as usize + i] = p;
    }
    let before = mesh.positions.clone();
    let cancelled = AtomicBool::new(true);
    assert!(layer.frozen.insert(usize::MAX));
    let err = tension::relax(&body, obstacles, &layer, &mut mesh, &cancelled).unwrap_err();
    assert_eq!(err.to_string(), "Invalid frozen point in layer.");
    assert_eq!(before, mesh.positions);
    assert!(layer.frozen.remove(&usize::MAX));
    assert!(tension::relax(&body, obstacles, &layer, &mut mesh, &cancelled).is_err());
    assert_eq!(before, mesh.positions);
    tension::relax(&body, obstacles, &layer, &mut mesh, &stop).unwrap();
    for (i, &v) in copies.iter().enumerate() {
        assert_eq!(mesh.positions[(n * n) as usize + i], mesh.positions[v]);
    }
    for &i in &layer.frozen {
        assert_eq!(before[i], mesh.positions[i]);
    }
    (mesh.positions.clone(), before != mesh.positions)
}

pub fn residuals(seed: usize) -> Vec<DVec3> {
    let stop = AtomicBool::new(false);
    // Include the largest legacy grid, exact batches, a one-point tail
    // and a denser sample with 66,049 vertices and 131,072 triangles.
    let n = match seed {
        22 => 97,
        23 => 128,
        24 => 129,
        25 => 257,
        _ => 8 + (seed % 11) as u32,
    };
    let skin = surface_grid(n + 1, 0.46, 0., -0.010, 0.004, false);
    let body = Support {
        skin: Surface::build(&skin, &stop).unwrap(),
        arms: vec![arm(false), arm(true)],
    };
    let phase = seed as f64 * 0.27;
    let top = surface_grid(n, 0.32, phase, 0.001, 0.006, false);
    let bottom = surface_grid(n + 2, 0.40, 0.1, 0., 0.012, seed.is_multiple_of(2));
    let layer = Layer {
        frozen: (0..top.positions.len())
            .filter(|i| (i + seed).is_multiple_of(13))
            .collect(),
        source: Arc::new(top),
        settings: Layering {
            outward: [30, 75, 100][seed % 3],
            ..Layering::default()
        },
    };
    let below = [(0, Obstacle::new(&bottom, &stop).unwrap())];
    let mut lifted = layer.source.clone();
    residual::lift(&body, &below[0].1.surface, &layer, &mut lifted, &stop).unwrap();
    let mut separated = layer.source.clone();
    let collar = seed
        .is_multiple_of(2)
        .then_some(DVec3::new(0.01, 0.04, -0.05));
    residual::separate(&body, &below, &layer, &mut separated, collar, &stop).unwrap();
    let mut values = lifted.positions.clone();
    values.extend_from_slice(&separated.positions);
    let mut lifted_blade = lifted.positions.clone();
    blade(
        &layer.source.positions,
        DVec3::new(0.01, 0.04, -0.05),
        &mut lifted_blade,
    );
    values.extend(lifted_blade);
    for &i in &layer.frozen {
        assert_eq!(layer.source.positions[i], lifted.positions[i]);
        assert_eq!(layer.source.positions[i], separated.positions[i]);
    }
    // More than one lower sheet can improve the total count while
    // reopening a previously clear seam. Include both obstacle orders.
    if seed < 22 {
        let middle = surface_grid(n + 1, 0.41, phase + 0.25, 0.004, 0.011, false);
        let mut obstacles = [
            (0, Obstacle::new(&bottom, &stop).unwrap()),
            (1, Obstacle::new(&middle, &stop).unwrap()),
        ];
        for _ in 0..2 {
            let mut candidate = layer.source.clone();
            residual::separate(&body, &obstacles, &layer, &mut candidate, collar, &stop).unwrap();
            for &i in &layer.frozen {
                assert_eq!(layer.source.positions[i], candidate.positions[i]);
            }
            values.extend_from_slice(&candidate.positions);
            obstacles.reverse();
        }
        let mut unchanged = layer.source.clone();
        let cancelled = AtomicBool::new(true);
        assert!(
            residual::separate(
                &body,
                &obstacles,
                &layer,
                &mut unchanged,
                collar,
                &cancelled
            )
            .is_err()
        );
        assert!(Arc::ptr_eq(&unchanged, &layer.source));
    }
    values
}

// A broad outer triangle crosses a finer, oppositely wound lining after
// interpolation. Duplicate interior faces exercise the proposal limit
// independently of the limit on distinct exterior panels.
pub fn lining_fixture(panels: usize, copies: usize, variant: usize) -> (Vec<DVec3>, usize) {
    let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
    mesh.faces.clear();
    mesh.positions.clear();
    let mut spaced = Vec::new();
    let mut frozen = BTreeSet::new();
    for i in 0..panels {
        let start = mesh.positions.len();
        let base = DVec3::new(i as f64 * 0.132 - 2.73, 0.0007 * (i % 7) as f64, 0.0002);
        let turn = if variant == 1 || variant == 6 {
            DMat3::from_rotation_z(0.38 + i as f64 * 0.005) * DMat3::from_rotation_y(0.52)
        } else {
            DMat3::IDENTITY
        };
        let mut triangle = |t: [DVec3; 3], layer: bool| {
            let at = mesh.positions.len() as u32;
            for (j, p) in t.into_iter().enumerate() {
                let lack = if layer && j == 1 {
                    match variant {
                        2 => 0.0029,
                        3 => 0.005,
                        4 => 0.,
                        _ => 0.004 + (i % 7) as f64 * 0.00003,
                    }
                } else {
                    0.
                };
                mesh.positions.push(base + turn * p);
                spaced.push(base + turn * (p + DVec3::Z * (0.012 + lack)));
            }
            mesh.faces.push(ad_domain::Face {
                vertices: [at, at + 1, at + 2].map(ad_domain::VertexId),
                slot: 0,
            });
        };
        triangle(
            [
                DVec3::new(-0.027, -0.020, 0.),
                DVec3::new(0.027, -0.020, 0.),
                DVec3::new(0., 0.029, 0.),
            ],
            false,
        );
        for _ in 0..copies {
            triangle(
                [
                    DVec3::new(-0.005, -0.006, -0.003),
                    DVec3::new(0., 0.004, if variant == 4 { 0.0002 } else { -0.003 }),
                    DVec3::new(0.005, -0.006, -0.003),
                ],
                true,
            );
        }
        if variant == 5 {
            frozen.extend(start..start + 3);
        } else if variant == 6 {
            frozen.insert(start + i % 3);
        }
    }
    let before = spaced.clone();
    assert_eq!(
        lining::separate(&mesh, &mut spaced, &frozen, &AtomicBool::new(true)),
        Err(ad_geometry::Failure::Cancelled)
    );
    assert_eq!(spaced, before);
    lining::separate(&mesh, &mut spaced, &frozen, &AtomicBool::new(false)).unwrap();
    let changed = spaced.iter().zip(&before).filter(|(p, q)| p != q).count();
    let expected = if panels > 2048 || copies > 32768 {
        0
    } else {
        match variant {
            0 | 1 => panels * 3,
            6 => panels * 2,
            _ => 0,
        }
    };
    assert_eq!(
        changed, expected,
        "panels {panels}, copies {copies}, case {variant}"
    );
    for &i in &frozen {
        assert_eq!(spaced[i], before[i]);
    }
    (spaced, changed)
}

pub fn peak_trial(peaks: [f64; 3], first: usize) -> (usize, Vec<[u64; 3]>) {
    let stop = AtomicBool::new(false);
    let mut mesh = surface_grid(2, 0.01, 0., 0., 0., false);
    for (i, p) in mesh.positions[..3].iter_mut().enumerate() {
        *p = DVec3::new(i as f64 * 2. + 0.5, 0.5, 0.5) * 0.022;
    }
    let mut field = Field::default();
    for j in 0..3 {
        let i = (first + j) % 3;
        field.push(
            mesh.positions[i],
            [DVec3::X, DVec3::Y, DVec3::Z][i],
            peaks[i],
        );
    }
    let reference = first_peak(&field, first);
    let mut mesh = Arc::new(mesh);
    field.diffuse(&stop).unwrap();
    field.apply(&mut mesh, &Default::default(), &stop).unwrap();
    (
        reference,
        mesh.positions
            .iter()
            .map(|p| p.to_array().map(f64::to_bits))
            .collect(),
    )
}

pub fn grid_trial(n: u32, span: f64) -> Vec<[u64; 3]> {
    let stop = AtomicBool::new(false);
    let mut mesh = Arc::new(surface_grid(n, span, 0.13, 0., 0.005, false));
    let mut field = Field::default();
    for (i, &p) in mesh.positions.iter().enumerate() {
        field.push(
            p,
            [DVec3::Y, DVec3::Z][i % 2],
            0.003 + (i % 14) as f64 * 0.001,
        );
    }
    field.diffuse(&stop).unwrap();
    field.apply(&mut mesh, &Default::default(), &stop).unwrap();
    mesh.positions
        .iter()
        .map(|p| p.to_array().map(f64::to_bits))
        .collect()
}
