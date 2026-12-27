pub fn run(n: u32, seed: usize) -> (Vec<DVec3>, Vec<bool>) {
    let stop = AtomicBool::new(false);
    let skin = surface_grid(n + 1, 0.06, 0.5, 0., 0.0007, false);
    let mut glove = surface_grid(n, 0.04, seed as f64 * 0.1, 0.0002, 0.0015, false);
    if seed.is_multiple_of(3) {
        glove.positions[5] = glove.positions[0];
    }
    let sides: Vec<_> = glove.positions.iter().map(|p| p.x < 0.).collect();
    let surface = ad_geometry::Surface::build(&skin, &stop).unwrap();
    let mut tests = Vec::new();
    let mut out = Vec::new();
    for thumb in [true, false] {
        for z in [-0.025, -0.003, 0.003, 0.025] {
            let a = DVec3::new(-0.02, -0.01, z);
            let b = DVec3::new(-0.003, 0., z * 0.95);
            let c = DVec3::new(0.01, 0.005, z);
            for joints in [[a, b, c], [b, b, c], [a, b, b], [a - DVec3::X, b, c]] {
                let samples = sample(&surface, joints, thumb).unwrap();
                tests.push(samples.is_some());
                for p in samples.into_iter().flatten() {
                    out.push(p.centre);
                    out.push(DVec3::new(p.radius, 0., 0.));
                }
            }
        }
    }
    let probes = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| Probe {
                    centre: DVec3::new(i as f64 * 0.008 - 0.014, -0.016 + j as f64 * 0.009, -0.003),
                    radius: 0.005 + i as f64 * 0.0004,
                })
                .collect()
        })
        .collect();
    let solver = Solver {
        surface: &surface,
        mesh: &glove,
        sides: &sides,
        panel: Panel::new(&glove, &glove.positions, &stop).unwrap(),
        tracks: probes,
        stop: &stop,
    };
    let mut push = vec![DVec3::ZERO; glove.positions.len()];
    let mut current = push.clone();
    for (i, displacement) in push.iter_mut().enumerate() {
        if (i + seed).is_multiple_of(7) || n >= 64 {
            *displacement = DVec3::new((i as f64 * 0.3).sin() * 0.008, 0.001, -0.003);
        }
    }
    tests.push(extend(&solver.panel, &mut current, &push, &stop));
    out.extend(current);
    let mut relaxed = glove.positions.clone();
    for (p, q) in relaxed.iter_mut().zip(push) {
        *p += q;
    }
    tests.push(
        solver
            .panel
            .relax(&glove, &sides, &mut relaxed, &stop)
            .unwrap(),
    );
    out.extend(relaxed);
    if n < 64 {
        for steps in [0, 4] {
            let v = solver
                .run(
                    &glove.positions,
                    Sweep {
                        steps,
                        travel: 0.018,
                        slope: 0.21,
                        motion: 0.0015,
                        contact: 0.0008,
                    },
                )
                .unwrap();
            tests.push(v.is_some());
            if let Some(v) = v {
                out.extend(v);
            }
        }
    }
    (out, tests)
}

// Short, unequal and full-length tracks meet the production schedules.
// A flat grid supplies many exactly equal rest lengths. Preserve the host
// tie order when long and short edges alternate across the two hands.
pub fn sweep(seed: usize) -> (bool, Option<Vec<DVec3>>) {
    let n = [8, 12, 17, 26, 47, 65][seed % 6];
    let body = surface_grid(27, 0.06, 0.32, 0., 0.0007, seed.is_multiple_of(5));
    let mut glove = surface_grid(n, 0.04, 0., 0.00015, 0., false);
    if seed % 4 == 1 {
        glove.positions[6] = glove.positions[5];
    }
    let sides: Vec<_> = glove.positions.iter().map(|p| p.x < 0.).collect();
    let stop = AtomicBool::new(false);
    let surface = ad_geometry::Surface::build(&body, &stop).unwrap();
    let tracks = (0..[1, 2, 5, 10][seed % 4])
        .map(|i| {
            let n = [1, 3, 5, 17, 21, 33, 48, 64, 127, 192][i];
            (0..n)
                .map(|k| {
                    let t = k as f64 / n as f64;
                    Probe {
                        centre: DVec3::new(-0.018 + i as f64 * 0.004, -0.015 + 0.03 * t, -0.004),
                        radius: 0.0045 + 0.00015 * i as f64,
                    }
                })
                .collect()
        })
        .collect();
    let solver = Solver {
        surface: &surface,
        mesh: &glove,
        sides: &sides,
        panel: Panel::new(&glove, &glove.positions, &stop).unwrap(),
        tracks,
        stop: &stop,
    };
    let sweep = match seed / 6 % 3 {
        0 => Sweep {
            steps: 33,
            travel: 0.024,
            slope: 0.21,
            motion: 0.0015,
            contact: 0.0008,
        },
        1 => Sweep {
            steps: 48,
            travel: 0.033,
            slope: 0.185,
            motion: 0.0014,
            contact: 0.0006,
        },
        _ => Sweep {
            steps: 0,
            travel: 0.014,
            slope: 0.18,
            motion: 0.,
            contact: 0.0002,
        },
    };
    let output = solver.run(&glove.positions, sweep).unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    (solver.run(&glove.positions, sweep).is_err(), output)
}
