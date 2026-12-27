// Mesh sizes cross the sampling and finger placement batch boundaries.
// Coincident web points share a row only after the two diffusion passes.
use glam::DMat4;

pub(super) struct Profile {
    rig: Skeleton,
    body: Mesh,
    meta: std::collections::BTreeMap<&'static str, Limit>,
}
struct Limit(Option<u64>);
impl Limit {
    fn as_u64(&self) -> Option<u64> {
        self.0
    }
}

fn anatomy(seed: usize, left: bool) -> Profile {
    let sign = if left { 1. } else { -1. };
    let side = if left { "l" } else { "r" };
    let mut bones = vec![];
    let mut body = surface_grid(
        if seed.is_multiple_of(3) { 69 } else { 29 },
        0.50,
        seed as f64,
        0.001,
        0.005,
        false,
    );
    for p in &mut body.positions {
        p.y -= 0.075;
    }
    let mut add = |name: &str, p: DVec3| {
        let bind = DMat4::from_translation(p);
        bones.push(Bone {
            name: format!("{name}_{side}"),
            parent: None,
            bind,
            inverse_bind: bind.inverse(),
        });
    };
    add("hand", DVec3::ZERO);
    add("lowerarm", DVec3::new(0.021 * sign, 0.275, 0.025));
    if !seed.is_multiple_of(4) {
        add("lowerarm_twist_01", DVec3::Y * 0.09);
    }
    if seed % 4 > 1 {
        add("lowerarm_twist_02", DVec3::Y * 0.15);
    }
    for (d, name) in DIGITS.iter().enumerate() {
        let x = if d == 0 && seed % 8 == 7 {
            0.6 * sign
        } else {
            [0.060, 0.023, 0., -0.022, -0.041][d] * sign
        };
        let y = if d == 0 {
            -0.121
        } else {
            -0.158 + d as f64 * 0.004
        };
        for j in 1..=3 {
            add(
                &format!("{name}_0{j}"),
                DVec3::new(x, y * j as f64 / 3., if j == 2 { 0.003 } else { 0. }),
            );
        }
        let tip = DVec3::new(x, y - 0.012, 0.0004);
        body.positions.push(if d == 0 && seed % 8 == 7 {
            DVec3::ZERO
        } else {
            tip
        });
    }
    for i in 0..20 {
        add(&format!("helper_{i}"), DVec3::X);
    }
    for i in 0..body.positions.len() {
        let n = if seed % 4 == 2 { 23 } else { 5 };
        let start = (i * 17) % (bones.len() - n);
        for k in 0..n {
            body.skin.influences.push(Influence {
                bone: BoneId((start + k) as u32),
                weight: (k + 1) as f32 / ((n * (n + 1) / 2) as f32),
            });
        }
    }
    body.skin.bones = bones.len() as u32;
    body.skin.offsets = (0..=body.positions.len())
        .map(|i| (i * body.skin.influences.len() / body.positions.len()) as u32)
        .collect();
    let limit = [None, Some(3), Some(8), Some(5)][seed % 4];
    Profile {
        rig: Skeleton(bones),
        body,
        meta: std::collections::BTreeMap::from([("max_garment_influences", Limit(limit))]),
    }
}

type Results = (Vec<DVec3>, Vec<u32>, Vec<(u32, u32)>);

pub fn run(seed: usize) -> Option<Results> {
    let left = seed.is_multiple_of(2);
    let p = anatomy(seed, left);
    let n = [24, 33, 51, 21][seed % 4];
    let mut mesh = surface_grid(n, 1., 0.2, 0., 0.01, false);
    let mut digits = vec![vec![]; 5];
    let mut state = seed as u64 + 1;
    let mut uniform = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as f64 / u32::MAX as f64
    };
    for (i, point) in mesh.positions.iter_mut().enumerate() {
        if i % 10 < 5 {
            let d = i % 5;
            digits[d].push(i);
            point.x = 0.235 - d as f64 * 0.116 + (uniform() - 0.5) * 0.064;
            point.y = if d == 0 {
                -0.28 + 0.20 * uniform()
            } else {
                -0.49 + 0.28 * uniform()
            };
        } else {
            point.x = (uniform() - 0.5) * 0.49;
            point.y = -0.16 + 0.68 * uniform();
        }
        point.z = (uniform() - 0.5) * 0.13;
    }
    mesh.positions[8] = mesh.positions[9];
    if mesh.positions.len() > 513 {
        mesh.positions[513] = mesh.positions[1];
    }
    let mut out = mesh.positions.clone();
    let glove = Glove {
        left,
        digits: groups(digits, out.len()),
        local: out.clone(),
        indices: (0..out.len()).rev().collect(),
    };
    let mut weights = vec![row(); out.len()];
    if !place(glove, &p, &mut out, &mut weights) {
        assert_eq!(seed % 8, 7);
        return None;
    }
    let mut skin = Skin {
        bones: p.body.skin.bones,
        offsets: vec![0],
        influences: vec![],
    };
    for w in weights {
        append_binding(&mut skin, w);
    }
    assert!(surface_binding(&p, &mesh, &out, skin.clone(), &AtomicBool::new(true)).is_err());
    let blended = surface_binding(&p, &mesh, &out, skin.clone(), &AtomicBool::new(false)).unwrap();
    assert_eq!(
        blended.at(ad_domain::VertexId(8)),
        blended.at(ad_domain::VertexId(9))
    );
    skin.offsets.extend(blended.offsets);
    skin.influences.extend(blended.influences);
    Some((
        out,
        skin.offsets,
        skin.influences
            .iter()
            .map(|w| (w.bone.0, w.weight.to_bits()))
            .collect(),
    ))
}

pub fn rounded_seams() -> (Vec<u32>, Vec<(u32, u32)>) {
    let p = anatomy(2, false);
    let mut mesh = surface_grid(48, 0.12, 0.2, 0., 0.001, false);
    let half = 0.5e-6_f64;
    let ids = [0, 511, 512, 513, 1023, 1024, 1535, 1536, 2048];
    let x = [
        0.,
        -0.,
        half.next_down(),
        -half.next_down(),
        half,
        half.next_up(),
        -half,
        -half.next_up(),
        0.,
    ];
    for (&i, x) in ids.iter().zip(x) {
        mesh.positions[i] = DVec3::new(x, 0., 0.);
    }
    let n = mesh.positions.len() as u32;
    let skin = Skin {
        bones: p.body.skin.bones,
        offsets: (0..=n).collect(),
        influences: (0..n)
            .map(|i| Influence {
                bone: BoneId(i % p.body.skin.bones),
                weight: 1.,
            })
            .collect(),
    };
    let blended =
        surface_binding(&p, &mesh, &mesh.positions, skin, &AtomicBool::new(false)).unwrap();
    let row = |i| blended.at(ad_domain::VertexId(i)).unwrap();
    for i in [511, 512, 513, 2048] {
        assert_eq!(row(0), row(i));
    }
    assert_eq!(row(1023), row(1024));
    assert_eq!(row(1535), row(1536));
    assert_ne!(row(0), row(1023));
    assert_ne!(row(1023), row(1535));
    (
        blended.offsets,
        blended
            .influences
            .iter()
            .map(|w| (w.bone.0, w.weight.to_bits()))
            .collect(),
    )
}

#[test]
fn finger_fit_needs_a_cuff_and_all_five_reaches() {
    for (seed, cuff) in [(0, true), (0, false), (7, true)] {
        let left = seed != 7;
        let p = anatomy(seed, left);
        let mut out = vec![];
        let mut digits = vec![];
        for d in 0..5 {
            let start = out.len();
            let x = 0.235 - d as f64 * 0.116;
            for y in [-0.5, -0.5 + 0.042, -0.2 - 0.045, -0.2] {
                out.push(DVec3::new(x, y, 0.));
            }
            digits.push((start..out.len()).rev().collect());
        }
        out.push(DVec3::Y * if cuff { 0.3 } else { 0.5 });
        let glove = Glove {
            left,
            digits: groups(digits, out.len()),
            local: out.clone(),
            indices: (0..out.len()).collect(),
        };
        let before = out.clone();
        let mut weights = vec![row(); out.len()];
        let matched = place(glove, &p, &mut out, &mut weights);
        assert_eq!(matched, seed == 0 && cuff);
        if !matched {
            assert_eq!(out, before);
        }
    }
}
