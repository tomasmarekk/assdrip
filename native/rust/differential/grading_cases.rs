// The same section tables, joint frames and immutable garment points are
// passed to both production algorithms without precomputing any expected fit.
struct Case {
    mesh: Mesh,
    src: Sections,
    body: Sections,
    a: Shape,
    b: Shape,
    upper: Option<[UpperArm; 2]>,
    bent: Option<[Option<Forearm>; 2]>,
    high: Option<f64>,
}

fn table_rows(seed: usize, scale: f64) -> Vec<Oval> {
    (0..=STEPS)
        .map(|i| {
            let t = (i + seed * 3) as f64 * 0.051;
            Oval {
                mid: DVec2::new(0.054 + 0.004 * t.sin(), 0.012 * t.cos()),
                radius: DVec2::new(0.105 + 0.018 * t.cos(), 0.080 + 0.017 * t.sin()) * scale,
            }
        })
        .collect()
}

fn shape(seed: usize, cut: Cut, body: bool) -> Shape {
    let factor = if body { 0.8 } else { 1.15 };
    let split = match (cut, body) {
        (Cut::Legs, true) => 0.465,
        (Cut::Legs, false) => 0.685,
        (_, true) => 0.71,
        (_, false) => 0.55,
    };
    Shape {
        split,
        trunk: table_rows(seed, factor),
        sides: std::array::from_fn(|i| table_rows(seed + i + 1, 0.42 * factor)),
        sleeves: (cut == Cut::Sleeves).then(|| {
            std::array::from_fn(|i| Sleeve {
                end: 0.08 + i as f64 * 0.01,
                pit: split + i as f64 * 0.012,
                boundaries: (0..=STEPS)
                    .map(|j| 0.19 + (j as f64 * 0.041).sin() * 0.03)
                    .collect(),
                rows: table_rows(seed + 2 + i, 0.35 * factor),
            })
        }),
    }
}

fn scenario(seed: usize) -> (Pattern, Case) {
    let mode = seed % 8;
    let cut = match mode {
        0 => Cut::Upper,
        1 => Cut::Skirt,
        2 | 3 => Cut::Legs,
        _ => Cut::Sleeves,
    };
    let pattern = Pattern {
        cut,
        low: if mode == 3 { 0.48 } else { 0.07 },
        high: 0.81,
        cuff: 0.49,
        match_rise: true,
        turns: 0,
        straighten: (seed % 13) as f64 - 6.,
        pose: None,
        sleeve_weights: false,
        skip_correction: false,
    };
    let mut mesh = grid(
        if seed.is_multiple_of(9) { 47 } else { 17 },
        0.01,
        |x, y| 0.065 * ((x + y + seed) as f64 * 0.25).cos(),
    );
    for (i, p) in mesh.positions.iter_mut().enumerate() {
        p.x = ((i * 67 + seed * 3) % 113) as f64 / 151.0 - 0.36;
        p.y = ((i * 29 + seed) % 129) as f64 / 128.0;
    }
    let sections = |height| Sections {
        origin: DVec3::new(0.01, 0., 0.005),
        height,
        rows: Default::default(),
    };
    let case = Case {
        mesh,
        src: sections(1.),
        body: sections(1.71),
        a: shape(seed, cut, false),
        b: shape(seed + 3, cut, true),
        upper: (mode == 7).then(|| {
            std::array::from_fn(|i| UpperArm {
                shoulder: DVec3::new(0.258, 0.79, 0.01),
                target: DVec3::new(0.085, 0.80, 0.),
                seam: 0.21,
                map: DMat3::from_rotation_z(0.45 + i as f64 * 0.05) * 0.4,
            })
        }),
        bent: (cut == Cut::Sleeves).then(|| {
            std::array::from_fn(|i| {
                (mode >= 6 || (mode == 5 && i == 0)).then(|| Forearm {
                    source: DVec3::new(0.33, 0.31, 0.),
                    target: DVec3::new(0.18, 0.67, 0.),
                    frame: fixture_frame(DVec3::new(0.10, -0.98, 0.05).normalize()),
                    limb: fixture_frame(DVec3::new(0.35, -0.8, -0.10).normalize()),
                    span: 0.25,
                    reach: 0.13,
                    rows: table_rows(seed + i + 7, 0.47),
                })
            })
        }),
        high: Some(if mode == 2 { 0.87 } else { 0.81 }),
    };
    (pattern, case)
}

fn compare_sections(bytes: &mut Vec<u8>) {
    let start = bytes.len();
    let mut accepted = [0; 4];
    for seed in 0..48 {
        let rows = (0..=STEPS)
            .map(|height| {
                let mut row = vec![];
                if seed % 13 == 0 || (height + seed) % 17 == 0 {
                    return row;
                }
                for sign in [-1., 1.] {
                    let offset = if sign < 0. { 0.003 } else { 0. };
                    let scale = 1. + 0.13 * ((seed * 7 + height) as f64 * 0.046).cos();
                    for x in [0.009, 0.022, 0.052, 0.076] {
                        if height < 46 + seed % 32 || x > 0.03 {
                            row.push(DVec2::new(sign * x * scale, 0.051 * scale + offset));
                            row.push(DVec2::new(sign * x * scale, -0.063 * scale + offset));
                        }
                    }
                    if seed % 7 != 0 && (seed % 4..82 + seed % 9).contains(&height) {
                        let a = 0.234 + offset + 0.009 * scale;
                        for x in [a, a + 0.032, a + 0.079] {
                            row.push(DVec2::new(sign * x, 0.021 + offset));
                            row.push(DVec2::new(sign * x, -0.033 * scale));
                        }
                    }
                }
                row.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
                row
            })
            .collect();
        let sections = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows,
        };
        for (index, cut) in [Cut::Upper, Cut::Legs, Cut::Skirt, Cut::Sleeves]
            .into_iter()
            .enumerate()
        {
            for body in [false, true] {
                match Shape::new(&sections, cut, body) {
                    Err(e) => {
                        bytes.push(0);
                        bytes.extend_from_slice(e.detail.as_bytes());
                    }
                    Ok(s) => {
                        bytes.push(1);
                        accepted[index] += 1;
                        let mut record = |v: f64| bytes.extend_from_slice(&v.to_le_bytes());
                        record(s.split);
                        for o in s.trunk.iter().chain(s.sides.iter().flatten()) {
                            for v in [o.mid.x, o.mid.y, o.radius.x, o.radius.y] {
                                record(v);
                            }
                        }
                        for arm in s.sleeves.into_iter().flatten() {
                            record(arm.pit);
                            record(arm.end);
                            for x in arm.boundaries {
                                record(x);
                            }
                            for o in arm.rows {
                                for v in [o.mid.x, o.mid.y, o.radius.x, o.radius.y] {
                                    record(v);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(accepted.iter().all(|&n| n > 0 && n < 96));
    println!(
        "pattern shapes=384 valid={accepted:?} bytes={}",
        bytes.len() - start
    );
}

fn compare_cuffs(profile: &mut Profile, bytes: &mut Vec<u8>) {
    let start = bytes.len();
    let mut turned = 0;
    let mut angled = 0;
    for seed in 0..64 {
        let n = if seed % 16 == 0 { 93 } else { 23 + seed % 17 };
        let mut mesh = grid(n, 1. / (n - 1) as f64, |_, _| 0.);
        let scale = [0.001, 1., 1000.][seed % 3];
        for (i, p) in mesh.positions.iter_mut().enumerate() {
            p.x *= [0.7, 0.8, 1.43, 2.45][seed % 4];
            p.y += 0.29 * (p.x * 2.5).sin() + 0.01 * ((i + seed) as f64).cos();
            p.z = (i as f64 * 0.35).sin();
            *p = *p * scale + DVec3::new(0.35, -0.5, 0.12);
        }
        if let Some(aligned) = level(&mesh) {
            turned += 1;
            bytes.push(1);
            for p in aligned.positions {
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        } else {
            bytes.push(0);
        }
        let sections = |height| Sections {
            origin: DVec3::new(0.04, -0.07, 0.002),
            height,
            rows: (0..=STEPS).map(|_| vec![]).collect(),
        };
        let src = sections(scale);
        let body = sections(1.73);
        let sleeve = Sleeve {
            end: 0.05,
            pit: 0.6,
            boundaries: vec![0.21; 121],
            rows: (0..=120)
                .map(|i| {
                    let t = i as f64 / 120.;
                    Oval {
                        mid: DVec2::new(0.35 - t * 0.1, 0.01 * (3. * t).cos()),
                        radius: DVec2::splat(0.04),
                    }
                })
                .collect(),
        };
        for sign in [-1., 1.] {
            profile.rig.0.clear();
            for (name, x, y) in [
                ("lowerarm", 0.17, 0.65),
                ("hand", if seed % 11 == 1 { 0.15 } else { 0.23 }, 0.51),
            ] {
                let bind = glam::DMat4::from_translation(
                    body.origin + body.height * DVec3::new(sign * x, y, 0.011),
                );
                profile.rig.0.push(ad_domain::Bone {
                    name: format!("{name}_{}", if sign > 0. { "l" } else { "r" }),
                    parent: None,
                    bind,
                    inverse_bind: bind.inverse(),
                });
            }
            for (i, p) in mesh.positions.iter_mut().enumerate() {
                let angle = std::f64::consts::TAU * (i % n) as f64 / (n - 1) as f64;
                let radius = if seed % 9 == 1 {
                    0.001
                } else {
                    0.022 + 0.001 * (seed % 12) as f64
                };
                let y = 0.62 * (i / n) as f64 / (n - 1) as f64;
                *p = src.origin
                    + scale
                        * DVec3::new(
                            sign * (0.35 - 0.1 * y + radius * angle.cos()),
                            y,
                            0.01 * (3. * y).cos() + radius * angle.sin(),
                        );
            }
            let cuff = if seed % 13 == 3 { 0.65 } else { 0.47 };
            if let Some(arm) = trace(profile, &mesh, &src, &body, &sleeve, sign, cuff) {
                angled += 1;
                bytes.push(1);
                let mut record = |v: f64| bytes.extend_from_slice(&v.to_le_bytes());
                for p in [arm.source, arm.target] {
                    p.to_array().into_iter().for_each(&mut record);
                }
                for matrix in [arm.frame, arm.limb] {
                    matrix.to_cols_array().into_iter().for_each(&mut record);
                }
                record(arm.span);
                record(arm.reach);
                for r in arm.rows {
                    for v in [r.mid.x, r.mid.y, r.radius.x, r.radius.y] {
                        record(v);
                    }
                }
            } else {
                bytes.push(0);
            }
        }
    }
    assert!((1..64).contains(&turned) && (1..128).contains(&angled));
    println!(
        "pattern cuffs=64 turned={turned} forearms=128 angled={angled} bytes={}",
        bytes.len() - start
    );
}

fn fixture_frame(axis: DVec3) -> DMat3 {
    let z = axis.cross(DVec3::NEG_X).normalize();
    DMat3::from_cols(axis.cross(z), axis, z)
}

fn compare_shoulders(profile: &mut Profile, bytes: &mut Vec<u8>) {
    let mut accepted = 0;
    for seed in 0..192 {
        let scale = [0.001, 1., 1000.][seed % 3];
        let sign = if seed % 2 == 0 { 1. } else { -1. };
        let body = Sections {
            origin: DVec3::new(0.13, -0.5, 0.008),
            height: scale,
            rows: Default::default(),
        };
        let cap = if seed % 11 == 0 { 45 } else { 82 + seed % 36 };
        let count = if seed % 16 == 1 { 4096 } else { 12 + seed % 25 };
        let rows = (0..=120)
            .map(|height| {
                let mut row = vec![DVec2::new(0., -0.09)];
                // Keep the first 96 measured sides intact. In the next
                // batch fail one side at a time to test pair admission.
                if height <= 100 && (seed < 96 || seed % 3 != 0) {
                    row.extend([
                        DVec2::new(-sign * 0.25, 0.08),
                        DVec2::new(-sign * 0.34, -0.05),
                    ]);
                }
                if height <= cap {
                    for i in 0..count {
                        let t = i as f64 / (count - 1) as f64;
                        let z = if seed % 13 == 4 { 0.001 } else { 0.09 };
                        row.push(DVec2::new(sign * (0.25 + 0.1 * t), z * t - 0.03));
                    }
                }
                row.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
                row
            })
            .collect();
        let src = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows,
        };
        let sleeve = Sleeve {
            end: 0.04,
            pit: if seed % 17 == 0 {
                0.751
            } else {
                0.45 + 0.003 * seed as f64
            },
            boundaries: vec![if seed % 19 == 3 { 0.40 } else { 0.25 }; 121],
            rows: table_rows(seed, 0.2 + 0.25 * (seed % 8) as f64),
        };
        let lower = Forearm {
            source: DVec3::new(0.27, 0.36, 0.015),
            target: DVec3::new(if seed % 7 == 0 { 0.08 } else { 0.19 }, 0.65, -0.032),
            frame: DMat3::IDENTITY,
            limb: DMat3::IDENTITY,
            span: 0.19,
            reach: 0.23,
            rows: Default::default(),
        };
        profile.rig.0.clear();
        for side in [sign, -sign] {
            if (side == sign && seed % 23 == 1) || (side != sign && seed >= 96 && seed % 3 == 1) {
                continue;
            }
            let bind = glam::DMat4::from_translation(
                body.origin + scale * DVec3::new(0.12 * side, 0.81, 0.011),
            );
            profile.rig.0.push(ad_domain::Bone {
                name: if side > 0. {
                    "upperarm_l"
                } else {
                    "upperarm_r"
                }
                .into(),
                parent: None,
                bind,
                inverse_bind: bind.inverse(),
            });
        }
        let Some(upper) = shoulder_case(profile, &src, &body, &sleeve, &lower, sign) else {
            bytes.push(0);
            continue;
        };
        assert!(seed < 96 || seed % 3 == 2);
        accepted += 1;
        bytes.push(1);
        for value in upper
            .shoulder
            .to_array()
            .into_iter()
            .chain(upper.target.to_array())
            .chain(upper.map.to_cols_array())
            .chain([upper.seam])
        {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    assert!(accepted > 0 && accepted < 192);
    println!("pattern shoulders=192 accepted={accepted}");
}

fn compare_rise_pages(bytes: &mut Vec<u8>) {
    let stop = AtomicBool::new(false);
    let s = Sections {
        origin: DVec3::ZERO,
        height: 1.,
        rows: Default::default(),
    };
    // Two distant low points can meet through a single higher vertex.
    // The detached patch spans three face and two edge pages. It never joins
    // either leg, even when its height ties the last bridge exactly.
    let mut mesh = grid(2, 1., |_, _| 0.);
    mesh.positions = (0..8193)
        .map(|i| DVec3::new(i as f64 / 16384., 1., 0.))
        .collect();
    mesh.positions[0] = DVec3::new(-0.1, 0.2, 0.);
    mesh.positions[8192] = DVec3::new(0.1, 0.2, 0.);
    mesh.positions[6] = DVec3::new(-0.1, 0.2, 0.1);
    mesh.positions[7] = DVec3::new(0.1, 0.2, 0.1);
    let face = |ids: [u32; 3]| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    };
    mesh.faces = vec![face([3, 4, 5]); 8300];
    mesh.faces.extend([face([0, 2, 6]), face([8192, 2, 7])]);
    for (body, low, high) in [(false, 0.53f64, 0.88f64), (true, 0.435, 0.493)] {
        mesh.positions[3] = DVec3::new(0., low, 0.3);
        mesh.positions[4] = DVec3::new(0., low, 0.4);
        mesh.positions[5] = DVec3::new(0.01, low, 0.3);
        for y in [low.next_down(), low, low.next_up(), high, high.next_up()] {
            mesh.positions[2] = DVec3::new(0., y, 0.);
            let result = leg_join(&mesh, &s, body, &stop).unwrap();
            assert_eq!(result, (low..=high).contains(&y).then_some(y));
            bytes.extend_from_slice(&result.unwrap_or(-1.).to_le_bytes());
        }
    }
}

pub(super) fn compare(profile: &mut Profile) -> Vec<u8> {
    let mut bytes = Vec::new();
    compare_cuffs(profile, &mut bytes);
    compare_shoulders(profile, &mut bytes);
    compare_sections(&mut bytes);
    compare_rise_pages(&mut bytes);
    let mut found = 0;
    for seed in 0..64 {
        let n = 23 + seed % 16;
        let mut mesh = grid(n, 1. / (n - 1) as f64, |_, _| 0.);
        let middle = n / 2;
        let join = 0.39 + (seed % 24) as f64 * 0.023;
        mesh.faces.retain(|f| {
            let ids = f.vertices.map(|id| id.0 as usize);
            let gap = ids.iter().any(|i| i % n < middle) && ids.iter().any(|i| i % n >= middle);
            !gap || ids.iter().all(|i| mesh.positions[*i].y + 0.5 >= join)
        });
        let stop = AtomicBool::new(false);
        let s = Sections::new(&mesh, &stop).unwrap();
        for body in [false, true] {
            let result = leg_join(&mesh, &s, body, &stop).unwrap();
            found += usize::from(result.is_some());
            bytes.extend_from_slice(&result.unwrap_or(-1.).to_le_bytes());
            assert!(leg_join(&mesh, &s, body, &AtomicBool::new(true)).is_err());
        }
    }
    assert!(found > 0 && found < 128);
    println!("trouser rise=128 cancelled=128 found={found}");
    let mut samples = 0;
    for seed in 0..28 {
        let n = 5 + seed;
        let mut mesh = grid(n, 0.02, |x, y| 0.005 * ((x + y + seed) as f64).sin());
        if seed % 4 == 0 {
            for p in &mut mesh.positions {
                p.x *= 23.;
            }
        }
        let sections = Sections::new(&mesh, &AtomicBool::new(false)).unwrap();
        assert_eq!(sections.rows.iter().len(), STEPS + 1);
        check_endpoints(&sections);
        let shape = Shape::new(&sections, Cut::Upper, false).unwrap();
        for oval in &shape.trunk {
            for value in [oval.mid.x, oval.mid.y, oval.radius.x, oval.radius.y] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        assert!(Sections::new(&mesh, &AtomicBool::new(true)).is_err());
        for row in sections.rows.iter() {
            samples += row.len();
            bytes.extend_from_slice(&row.len().to_le_bytes());
            for p in row {
                bytes.extend_from_slice(&p.x.to_le_bytes());
                bytes.extend_from_slice(&p.y.to_le_bytes());
            }
        }
    }
    println!("pattern sections=28 cancelled=28 samples={samples}");
    for test in 0..96 {
        let (mut pattern, mut case) = scenario(2 + (test % 12) * 8);
        pattern.high = 0.53 + (test % 11) as f64 * 0.015;
        case.a.split = 0.54 + 0.003 * test as f64;
        case.high = None;
        let (points, _) = pattern.project(case, &AtomicBool::new(false)).unwrap();
        for p in points {
            assert!(p.is_finite());
            for n in p.to_array() {
                bytes.extend_from_slice(&n.to_le_bytes());
            }
        }
    }
    println!("pattern matched rises=96");
    let first_fit = bytes.len();
    for seed in 0..96 {
        let (pattern, case) = scenario(seed);
        assert!(pattern.match_rise && pattern.turns == 0 && pattern.pose.is_none());
        assert!(!pattern.sleeve_weights && !pattern.skip_correction);
        let count = case.mesh.positions.len();
        let (points, _) = pattern.project(case, &AtomicBool::new(false)).unwrap();
        assert_eq!(points.len(), count);
        for p in points {
            assert!(p.is_finite());
            for n in p.to_array() {
                bytes.extend_from_slice(&n.to_le_bytes());
            }
        }
        let (pattern, case) = scenario(seed);
        assert!(pattern.project(case, &AtomicBool::new(true)).is_err());
    }
    println!(
        "pattern fits=96 cancelled=96 coordinates={}",
        (bytes.len() - first_fit) / 8
    );
    bytes
}
