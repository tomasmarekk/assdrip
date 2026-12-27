// Exercise named-joint lookup and the original sparse bone order, including
// re-ordered palettes, incomplete calf helpers and coincident spine anchors.
use glam::DMat4;

fn fixture(seed: usize) -> Profile {
    let mode = (seed / 13) % 12;
    let mut bones = vec![];
    let mut place = |name: &str, p: DVec3| {
        let bind = DMat4::from_translation(p);
        bones.push(Bone {
            name: if mode == 7 {
                name.to_uppercase()
            } else {
                name.into()
            },
            parent: None,
            bind,
            inverse_bind: bind.inverse(),
        });
    };
    for (side, sign) in [("l", 1.), ("r", -1.)] {
        let root = DVec3::new(sign * 0.1, 0.07, 0.);
        let calf = [
            0.42, 0.21, 0.47, 0.15, 0.36, 0.5, 0.05, 0.37, 0.48, 0.39, 0.44, 0.4,
        ][mode];
        if mode != 2 {
            let hip = if mode == 4 { calf - 0.01 } else { 0.91 };
            place(&format!("thigh_{side}"), root.with_y(hip));
        }
        if !matches!(mode, 1 | 3) {
            place(&format!("calf_{side}"), root.with_y(calf));
        }
        if matches!(mode, 0 | 1 | 5 | 7) {
            place(&format!("calf_twist_01_{side}"), root.with_y(calf * 0.65));
        }
        place(&format!("foot_{side}"), root);
        if !(mode == 11 && side == "r") {
            let axis = if mode == 5 {
                DVec3::ZERO
            } else {
                DVec3::new(sign * 0.03, -0.05, 0.139)
            };
            place(&format!("ball_{side}"), root + axis);
        }
        place(&format!("hand_{side}"), DVec3::X * sign * 0.34);
    }
    place("head", DVec3::Y * 1.72);
    place("spine_01", DVec3::Y * 0.93);
    for (j, name) in ["spine_02", "spine_03", "spine_04", "spine_05", "neck_01"]
        .iter()
        .enumerate()
    {
        if (mode == 1 && j != 3) || (mode == 3 && j == 2) || (mode == 11 && j == 3) {
            continue;
        }
        let y = match mode {
            2 => [1.15, 1.15, 1.21, 1.32, 1.32][j],
            5 => [1.14, 1.49, 1.21, 1.32, 1.12][j],
            6 => [0., -0., 0.0001, 0.0002, 0.0003][j],
            _ => 1.04 + j as f64 * 0.136,
        };
        place(name, DVec3::Y * y);
    }
    if mode.is_multiple_of(2) {
        bones.reverse();
    }
    let n = bones.len();
    bones.rotate_left(seed % n);
    Profile {
        rig: Skeleton(bones),
    }
}

type Packed = (Vec<u32>, Vec<(u32, u32)>);

pub fn run(seed: usize) -> std::result::Result<Packed, String> {
    let profile = fixture(seed);
    let kind = if seed >= 156 {
        Kind::Gloves
    } else {
        [
            Kind::Left,
            Kind::Right,
            Kind::Pair,
            Kind::Tie,
            Kind::Belt,
            Kind::Backpack,
            Kind::Hat,
            Kind::Hood,
            Kind::Glasses,
            Kind::GloveLeft,
            Kind::GloveRight,
            Kind::Pair,
            Kind::Tie,
        ][seed % 13]
    };
    let mut state = 481 + seed as u64;
    let mut uniform = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as f64 / u32::MAX as f64
    };
    let mut points = Vec::new();
    let mut sides = Vec::new();
    for i in 0..4097 + seed {
        let left = uniform() > 0.45;
        let y = if kind == Kind::Tie {
            [1.15, 1.32, 0., -0., 0.00005, 0.00025]
                .get(i)
                .copied()
                .unwrap_or_else(|| uniform() * 1.97)
        } else if i.is_multiple_of(3) {
            uniform() * 1.1 - 0.02
        } else {
            uniform() * 0.22 - 0.018
        };
        points.push(DVec3::new(
            if left { 0.1 } else { -0.1 } + (uniform() - 0.5) * 0.20,
            y,
            uniform() * 0.25 - 0.045,
        ));
        sides.push(left);
    }
    let pair = (kind == Kind::Pair && !(seed / 13 == 9 && seed % 13 == 11))
        || (kind == Kind::Gloves && seed != 157);
    let skin =
        assign(&profile, &points, kind, pair.then_some(&sides)).map_err(|e| e.to_string())?;
    assert_eq!(skin.bones as usize, profile.rig.0.len());
    assert_eq!(skin.offsets.len(), points.len() + 1);
    for pair in skin.offsets.windows(2) {
        let row = &skin.influences[pair[0] as usize..pair[1] as usize];
        assert!((1..=4).contains(&row.len()));
        if kind != Kind::Tie {
            assert!(row.windows(2).all(|p| p[0].bone < p[1].bone));
        }
        assert!((row.iter().map(|w| w.weight).sum::<f32>() - 1.).abs() < 1e-6);
    }
    Ok((
        skin.offsets,
        skin.influences
            .iter()
            .map(|w| (w.bone.0, w.weight.to_bits()))
            .collect(),
    ))
}
