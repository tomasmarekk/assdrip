// Both revisions run their own align(), including orientation, band and
// shaft solvers. Only rig data and accessory points are supplied here.
struct Profile {
    rig: Skeleton,
    body: Mesh,
}
#[derive(Clone, Copy)]
struct Accessory {
    kind: Kind,
    turns: u8,
    keep: bool,
    under_collar: bool,
}
type Outcome = std::result::Result<Vec<[f64; 3]>, String>;

fn wearer() -> Profile {
    let mut body = surface_grid(2, 1., 0., 0., 0., false);
    body.positions = vec![DVec3::ZERO, DVec3::Y * 1.8];
    let mut bones = vec![];
    let mut joint = |name: &str, p: DVec3| {
        bones.push(Bone {
            name: name.to_owned(),
            parent: None,
            bind: glam::DMat4::from_translation(p),
            inverse_bind: glam::DMat4::from_translation(-p),
        })
    };
    for (name, y) in [
        ("head", 1.58),
        ("neck_01", 1.48),
        ("spine_05", 1.35),
        ("spine_03", 1.14),
        ("spine_01", 0.968),
    ] {
        joint(name, DVec3::new(0.002, y, -0.01));
    }
    for (side, sign) in [("l", 1.), ("r", -1.)] {
        let hand = DVec3::new(0.52 * sign, 0.81, -0.02);
        for (part, off) in [
            ("hand", DVec3::ZERO),
            ("middle_03", DVec3::new(0.04 * sign, -0.12, -0.05)),
            ("index_01", DVec3::new(0.02 * sign, -0.07, 0.03)),
            ("pinky_01", DVec3::new(-0.02 * sign, -0.08, -0.03)),
        ] {
            joint(&format!("{part}_{side}"), hand + off);
        }
        let foot = DVec3::new(0.15 * sign, 0.07, -0.035);
        for (part, offset) in [
            ("foot", DVec3::ZERO),
            ("ball", DVec3::new(sign * 0.015, -0.04, 0.18)),
            ("calf", DVec3::new(sign * 0.03, 0.47, 0.01)),
            ("thigh", DVec3::new(0., 0.93, 0.01)),
        ] {
            joint(&format!("{part}_{side}"), foot + offset);
        }
        for y in [0., 0.05, 0.085] {
            for z in [-0.05, 0.08, 0.22] {
                for x in [-0.043, 0.059] {
                    body.positions.push((foot + DVec3::new(x, 0., z)).with_y(y));
                }
            }
        }
    }
    for i in 0..=180u32 {
        let y = 0.90 + 0.005 * f64::from(i);
        let width = if y > 1.5 { 0.081 } else { 0.15 };
        for x in [-width, 0., width] {
            for z in [-0.1, 0.09 + 0.005 * (12. * y).sin()] {
                body.positions.push(DVec3::new(x, y, z));
            }
        }
    }
    Profile {
        rig: Skeleton(bones),
        body,
    }
}

fn cloud(kind: Kind, variant: u32) -> Vec<DVec3> {
    match kind {
        Kind::Left | Kind::Right => super::footwear::scan(variant),
        Kind::Tie | Kind::Belt if variant == 0 => {
            let mut rim = vec![];
            for i in 0..96 {
                let t = std::f64::consts::TAU * f64::from(i) / 96.;
                for z in [-1.05, -1.] {
                    rim.push(DVec3::new(0.16 * t.cos(), 0.11 * t.sin(), z));
                }
            }
            rim.push(DVec3::new(0., -0.15, -0.65));
            rim
        }
        Kind::Tie | Kind::Belt => {
            let mut points = vec![];
            for i in 0..=60 {
                let t = f64::from(i) / 60.;
                for side in [-1., 0., 1.] {
                    points.push(DVec3::new(
                        side * (0.02 + 0.055 * t.powi(9)),
                        t * 0.43,
                        0.05 - t.powi(7) * side.abs() * 0.16,
                    ));
                }
            }
            points
        }
        Kind::Hood => {
            let mut points = vec![
                DVec3::new(-0.2, 0., -0.2),
                DVec3::new(0.2, 0., -0.2),
                DVec3::new(0., -0.2, 0.2),
                DVec3::new(0., 0.2, 0.15),
            ];
            if variant != 0 {
                points.push(DVec3::new(0., 0., -0.2));
            }
            points
        }
        Kind::Glasses => {
            let mut points = vec![DVec3::new(0., 0., 0.1)];
            if variant == 0 {
                points.push(DVec3::new(0., 0., -0.1));
            }
            for side in [-1., 1.] {
                for i in 0..=17 {
                    let t = f64::from(i) / 17.;
                    points.push(DVec3::new(0.08 * side, 0.02 * t, 0.1 - 0.2 * t));
                }
            }
            points
        }
        Kind::Hat => {
            let (width, depth, height) = [
                (0.08, 0.14, 0.065),
                (0.14, 0.14, 0.34),
                (0.12, 0.13, 0.25),
                (0.12, 0.12, 0.14),
            ][variant as usize];
            let mut points = vec![DVec3::new(0., height, 0.)];
            for i in 0..80 {
                let t = std::f64::consts::TAU * f64::from(i) / 80.;
                let (s, c) = t.sin_cos();
                let p = DVec3::new(width * c, 0.007 * s + 0.03 * depth * s, depth * s);
                points.push(p);
                points.push(DVec3::new(
                    p.x * if variant == 1 { 0.37 } else { 0.93 },
                    height * 0.81,
                    p.z * 0.65,
                ));
            }
            points
        }
        _ => unreachable!(),
    }
}

fn trial(profile: &Profile, points: &[DVec3], spec: Accessory, cancel: bool) -> Outcome {
    align(profile, points, spec, &AtomicBool::new(cancel))
        .map(|v| v.into_iter().map(|p| p.to_array()).collect())
        .map_err(|error| error.to_string())
}

pub fn cases() -> Vec<(String, Outcome)> {
    let p = wearer();
    let mut cases = Vec::new();
    for kind in [
        Kind::Left,
        Kind::Right,
        Kind::Belt,
        Kind::Hood,
        Kind::Glasses,
        Kind::Hat,
        Kind::Tie,
    ] {
        for variant in 0..4 {
            let points = cloud(kind, variant);
            for turns in 0..8 {
                for keep in [false, true] {
                    let spec = Accessory {
                        kind,
                        turns,
                        keep,
                        under_collar: variant % 2 == 0 || turns == 4,
                    };
                    let result = trial(&p, &points, spec, false);
                    assert!(
                        result.as_ref().is_ok_and(|v| v.len() == points.len()
                            && v.iter().flatten().all(|n| n.is_finite())),
                        "{kind:?}/{variant}/{turns}/{keep} {:?}",
                        result.as_ref().err()
                    );
                    cases.push((format!("{kind:?}/{variant}/{turns}/{keep}"), result));
                }
            }
        }
    }
    for left in [false, true] {
        let kind = if left {
            Kind::GloveLeft
        } else {
            Kind::GloveRight
        };
        for keep in [false, true] {
            for turns in 0..=8 {
                let spec = Accessory {
                    kind,
                    turns,
                    keep,
                    under_collar: false,
                };
                for axis in 0..3 {
                    let mut points = cloud(Kind::Tie, 1);
                    match axis {
                        1 => points
                            .iter_mut()
                            .for_each(|p| *p = DVec3::new(p.z, p.y, p.x)),
                        2 => points.iter_mut().for_each(|p| p.y = 0.),
                        _ => (),
                    }
                    let result: Outcome = glove(&p, &points, left, spec, &AtomicBool::new(false))
                        .map(|v| v.into_iter().map(|p| p.to_array()).collect())
                        .map_err(|error| error.to_string());
                    assert_eq!(result.is_ok(), turns < 8 && axis != 2);
                    cases.push((format!("{kind:?}/{turns}/{keep}/{axis}"), result));
                }
            }
        }
    }
    // Missing joints take priority over a degenerate axis. The first
    // ASCII-insensitive occurrence wins even on a malformed duplicate.
    for left in [false, true] {
        let side = if left { "l" } else { "r" };
        let kind = if left {
            Kind::GloveLeft
        } else {
            Kind::GloveRight
        };
        let spec = Accessory {
            kind,
            keep: false,
            turns: 1,
            under_collar: false,
        };
        let points = cloud(Kind::Tie, 1);
        for missing in 0..=5 {
            let mut profile = wearer();
            let names =
                ["hand", "middle_03", "index_01", "pinky_01"].map(|n| format!("{n}_{side}"));
            let hand = profile
                .rig
                .0
                .iter()
                .find(|b| b.name == names[0])
                .unwrap()
                .clone();
            let mid = profile
                .rig
                .0
                .iter_mut()
                .find(|b| b.name == names[1])
                .unwrap();
            if missing < 5 {
                mid.bind = hand.bind;
                profile
                    .rig
                    .0
                    .retain(|b| !names[missing..].contains(&b.name));
            } else {
                let mut duplicate = mid.clone();
                duplicate.bind = hand.bind;
                mid.name.make_ascii_uppercase();
                profile.rig.0.push(duplicate);
            }
            let result: Outcome = glove(&profile, &points, left, spec, &AtomicBool::new(false))
                .map(|v| v.into_iter().map(|p| p.to_array()).collect())
                .map_err(|e| e.to_string());
            assert_eq!(result.is_ok(), missing == 5);
            cases.push((format!("{kind:?}/missing-{missing}"), result));
        }
    }
    for (kind, err) in [
        (Kind::Left, "foot"),
        (Kind::Belt, "waist"),
        (Kind::Glasses, "temples"),
        (Kind::Tie, "missing"),
        (Kind::Hat, "cancel"),
        (Kind::Hat, "turns"),
        (Kind::Right, "size"),
    ] {
        let mut profile = wearer();
        let mut points = cloud(kind, 1);
        let mut spec = Accessory {
            kind,
            turns: 4,
            keep: false,
            under_collar: false,
        };
        match err {
            "missing" => profile.rig.0.retain(|b| b.name != "neck_01"),
            "turns" => spec.turns = 8,
            "size" => points.fill(DVec3::ZERO),
            "cancel" => (),
            _ => profile.body.positions = vec![DVec3::ZERO, DVec3::Y * 1.8],
        }
        let result = trial(&profile, &points, spec, err == "cancel");
        assert!(result.is_err(), "{err}");
        cases.push((err.to_string(), result));
    }
    // Resolve only the landmarks needed by the selected route. In
    // particular, a recognized collar finishes before asking for the waist.
    for (name, kind, missing, variant, turns, collapsed, stop, success) in [
        (
            "cancelled before root",
            Kind::Left,
            "foot_l",
            1,
            8,
            true,
            true,
            false,
        ),
        (
            "root before dimensions",
            Kind::Left,
            "foot_l",
            1,
            8,
            true,
            false,
            false,
        ),
        (
            "dimensions before turn",
            Kind::Left,
            "ball_l",
            1,
            8,
            true,
            false,
            false,
        ),
        (
            "turn before toe",
            Kind::Left,
            "ball_l",
            1,
            8,
            false,
            false,
            false,
        ),
        (
            "valid turn missing toe",
            Kind::Right,
            "ball_r",
            1,
            0,
            false,
            false,
            false,
        ),
        (
            "band missing root",
            Kind::Belt,
            "spine_01",
            0,
            0,
            false,
            false,
            false,
        ),
        (
            "collar missing neck",
            Kind::Tie,
            "neck_01",
            0,
            0,
            false,
            false,
            false,
        ),
        (
            "collar without waist",
            Kind::Tie,
            "spine_03",
            0,
            0,
            false,
            false,
            true,
        ),
        (
            "flat tie without waist",
            Kind::Tie,
            "spine_03",
            1,
            0,
            false,
            false,
            false,
        ),
        (
            "absolute tie without waist",
            Kind::Tie,
            "spine_03",
            0,
            4,
            false,
            false,
            false,
        ),
        (
            "optional knee",
            Kind::Left,
            "calf_l",
            2,
            0,
            false,
            false,
            true,
        ),
        (
            "optional hip",
            Kind::Right,
            "thigh_r",
            2,
            0,
            false,
            false,
            true,
        ),
    ] {
        let mut profile = wearer();
        profile.rig.0.retain(|b| b.name != missing);
        let mut points = cloud(kind, variant);
        if collapsed {
            points.fill(DVec3::ZERO);
        }
        let spec = Accessory {
            kind,
            keep: false,
            turns,
            under_collar: true,
        };
        let result = trial(&profile, &points, spec, stop);
        assert_eq!(
            result.is_ok(),
            success,
            "{name} {:?}",
            result.as_ref().err()
        );
        cases.push((name.into(), result));
    }
    for (kind, landmark) in [
        (Kind::Left, "foot_l"),
        (Kind::Right, "ball_r"),
        (Kind::Tie, "neck_01"),
    ] {
        let mut profile = wearer();
        let joint = profile
            .rig
            .0
            .iter_mut()
            .find(|b| b.name == landmark)
            .unwrap();
        let mut duplicate = joint.clone();
        duplicate.bind = glam::DMat4::from_translation(DVec3::splat(1e6));
        joint.name.make_ascii_uppercase();
        profile.rig.0.push(duplicate);
        let points = cloud(kind, 1);
        let spec = Accessory {
            kind,
            keep: false,
            turns: 0,
            under_collar: false,
        };
        let result = trial(&profile, &points, spec, false);
        assert_eq!(result, trial(&p, &points, spec, false));
        cases.push((format!("first joint {landmark}"), result));
    }
    cases
}
