// Include both hand scales, an absent landmark, UV duplicates and a grid
// large enough to cross both relief and edge projection batch boundaries.
pub fn reserve_trial(seed: usize) -> (bool, bool, Vec<DVec3>) {
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let mut profile = rig(seed, false);
    let left = seed % 2 == 1;
    let phase = seed as f64 * 0.13;
    let n = [3, 7, 11, 33, 47, 92][seed / 2 % 6];
    let mut mesh = surface_grid(n, 0.18, phase, 0.002, 0.012, left);
    let mut current = Vec::new();
    let mut sides = Vec::new();
    for (i, p) in mesh.positions.iter_mut().enumerate() {
        let side = if seed % 3 == 1 {
            i % (n as usize) < n as usize / 2
        } else {
            left
        };
        let hand = fixture_hand(&profile, side).unwrap();
        current.push(hand.root + hand.frame * (*p - DVec3::Y * 0.077));
        sides.push(side);
        *p *= if side { 100. } else { 1. };
    }
    if seed % 4 == 1 {
        current[1] = current[0];
        mesh.positions[1] = mesh.positions[0];
    }
    if seed % 8 == 3 {
        profile.rig.0.retain(|b| b.name != "lowerarm_l");
    }
    let spread = |stop| reserve::finger_clearance(&profile, &mesh, &sides, &current, stop);
    assert!(spread(&cancel).is_err());
    let padded = spread(&stop).unwrap();
    let accepted = padded.is_some();
    let mut out = padded.unwrap_or_default();
    let mut trial = reserve::eased(&profile, &sides, &current).unwrap_or_else(|| current.clone());
    out.extend_from_slice(&trial);
    for (i, v) in trial.iter_mut().enumerate().step_by(7) {
        v.z += 0.014 + 0.01 * (phase + i as f64).sin();
    }
    let before = trial.clone();
    assert!(reserve::restore(&mesh, &current, &sides, &mut trial, &cancel).is_err());
    reserve::restore(&mesh, &current, &sides, &mut trial, &stop).unwrap();
    let limited = trial != before;
    out.extend(trial);
    if n <= 11 {
        profile.body = surface_grid(17, 1.25, phase, 0.01, 0.03, false);
        for p in &mut profile.body.positions {
            p.y += 1.19;
        }
        reserve::finish(&profile, &mesh, &sides, &mut current, &stop).unwrap();
        out.extend(current);
    }
    (accepted, limited, out)
}

// Only the final face supports the second hand. Sampling must follow
// original face numbers even after whole batches of collapsed faces.
pub fn reserve_boundary(count: usize, mixed: bool) -> Vec<[u64; 3]> {
    let current = [
        DVec3::ZERO,
        DVec3::X * 0.02,
        DVec3::Y * 0.03,
        DVec3::X,
        DVec3::X + DVec3::Y * 0.02,
        DVec3::X + DVec3::Z * 0.04,
        DVec3::ZERO,
    ];
    let sides = [false, false, false, true, true, true, false];
    let mut mesh = surface_grid(3, 0.18, 0., 0.002, 0.012, false);
    mesh.positions = current.to_vec();
    for p in &mut mesh.positions[3..6] {
        *p *= 100.;
    }
    mesh.positions[6] = DVec3::splat(1.);
    mesh.faces = (0..count)
        .map(|i| {
            let ids = if i + 1 == count {
                if mixed { [3, 0, 1] } else { [3, 4, 5] }
            } else if i == 0 || i % 7 == 1 {
                [6, 1, 2]
            } else {
                [0, 6, 0]
            };
            Face {
                vertices: ids.map(VertexId),
                slot: 0,
            }
        })
        .collect();
    let mut trial = current;
    trial[0].z += 0.01;
    trial[4].y += 0.012;
    trial[6].x += 0.025;
    let before = trial;
    if count > 0 {
        assert!(
            reserve::restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(true)).is_err()
        );
        assert_eq!(trial, before);
    } else {
        reserve::restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(true)).unwrap();
        assert_eq!(trial, current);
        trial = before;
    }
    reserve::restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(false)).unwrap();
    let supported = count > 1 && !mixed && (count - 1).is_multiple_of(count.div_ceil(8192));
    assert_eq!(trial != current, supported);
    assert_eq!(trial[0], trial[6]);
    trial
        .iter()
        .map(|p| p.to_array().map(f64::to_bits))
        .collect()
}
