// The same fixture is compiled with each solver's own domain and geometry types.
use super::Summary;
use ad_domain::{Bone, Corner, Face, Influence, Skeleton};
use glam::{DMat4, Vec2, Vec3};
use std::sync::atomic::AtomicBool;

type Error = String;
type Result<T> = std::result::Result<T, Error>;
fn invalid(message: impl ToString) -> Error {
    message.to_string()
}
mod author {
    pub fn failure(e: super::ad_geometry::Failure) -> String {
        format!("{e:?}")
    }
}

// Only the influence budget is read from the profile metadata.
struct Limit(u64);
impl Limit {
    fn as_u64(&self) -> Option<u64> {
        Some(self.0)
    }
}
struct Profile {
    body: Mesh,
    rig: Skeleton,
    meta: std::collections::BTreeMap<&'static str, Limit>,
}

fn unskinned(positions: Vec<DVec3>, faces: Vec<Face>) -> Profile {
    Profile {
        body: Mesh {
            positions,
            faces,
            corners: vec![],
            slots: 1,
            uv_sets: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        },
        rig: Skeleton(vec![]),
        meta: Default::default(),
    }
}

// Half the fixtures deliberately use collapsed edges to expose ties
// between signed zeros. The others also include nonzero projections.
pub(super) fn signed_zero(case: u32) -> Vec<u64> {
    let mut points = vec![DVec3::new(-0.2, 1.75, 0.), DVec3::new(0.2, 1.75, 0.)];
    let mut seed = case.wrapping_mul(123_456_789).wrapping_add(1);
    let mut sample = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let sign = if seed >> 31 == 0 { 1. } else { -1. };
        sign * if case >= 48 && ((seed >> 27) & 1) == 1 {
            0.121
        } else {
            0.
        }
    };
    for j in 0..=9u32 {
        points.push(DVec3::new(sample(), f64::from(j / 3) * 0.37, sample()));
    }
    let faces = (2..9)
        .map(|i| Face {
            vertices: [i, i + 3, i + 1].map(VertexId),
            slot: 0,
        })
        .collect();
    let profile = unskinned(points, faces);
    let env = Envelope::new(&profile, &AtomicBool::new(false)).unwrap();
    let mut sections = Vec::new();
    for i in 0..100 {
        let (row, _) = env.section((f64::from(i) + 0.5) * 1.75 / 160.);
        sections.extend(row.map(f64::to_bits));
    }
    sections
}

pub(super) fn prepare_envelope(rings: usize, sides: u32) -> impl Fn() {
    let points = crate::shape(1.75, rings, sides as usize, 0.1, 0.11, 3);
    let faces = crate::faces(rings, sides)
        .into_iter()
        .map(|tri| Face {
            vertices: tri.map(VertexId),
            slot: 0,
        })
        .collect();
    let profile = unskinned(points, faces);
    let stop = AtomicBool::new(false);
    move || {
        std::hint::black_box(Envelope::new(&profile, &stop).unwrap());
    }
}

fn weighted_body(
    body_points: &[DVec3],
    body_faces: &[[u32; 3]],
    orientation: i32,
    limit: u32,
) -> Profile {
    use ad_domain::BoneId;
    let mut names = [
        "pelvis",
        "thigh_l",
        "thigh_r",
        "spine_04",
        "upperarm_l",
        "upperarm_r",
        "neck",
    ];
    if orientation == 0 {
        names[2] = "rightleg";
    }
    let rig = Skeleton(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let x = match i {
                    1 => 0.12 * orientation as f64,
                    2 => -0.12 * orientation as f64,
                    _ => 0.,
                };
                Bone {
                    name: name.to_string(),
                    parent: None,
                    bind: DMat4::from_translation(DVec3::X * x),
                    inverse_bind: DMat4::from_translation(-DVec3::X * x),
                }
            })
            .collect(),
    );
    let mut body = Mesh {
        positions: body_points.to_vec(),
        faces: body_faces
            .iter()
            .map(|&v| Face {
                vertices: v.map(VertexId),
                slot: 0,
            })
            .collect(),
        corners: vec![
            Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.,
                uv: [Vec2::ZERO; 4]
            };
            body_faces.len() * 3
        ],
        slots: 1,
        uv_sets: 1,
        skin: Skin {
            bones: 7,
            offsets: vec![0],
            influences: vec![],
        },
    };
    for (i, p) in body_points.iter().enumerate() {
        let a = match i % 67 {
            1 => 4,
            2 => 5,
            _ => {
                if p.x > 0. {
                    1
                } else {
                    2
                }
            }
        };
        for (j, w) in [(0, 0.125f32), (a, 0.5), (3, 0.25), (6, 0.125)] {
            body.skin.influences.push(Influence {
                bone: BoneId(j),
                weight: w,
            });
        }
        body.skin.offsets.push(body.skin.influences.len() as u32);
    }
    Profile {
        body,
        rig,
        meta: [("max_garment_influences", Limit(limit.into()))].into(),
    }
}

fn skin_bits(s: Skin) -> super::SkinContent {
    (
        s.offsets,
        s.influences
            .iter()
            .map(|w| (w.bone.0, w.weight.to_bits()))
            .collect(),
    )
}

pub(super) fn panels(
    body_points: &[DVec3],
    body_faces: &[[u32; 3]],
    pelvis: bool,
) -> impl Fn(&[DVec3], bool, bool) -> Result<super::SkinContent> {
    let mut profile = weighted_body(body_points, body_faces, 1, 8);
    if !pelvis {
        profile.rig.0[0].name.clear();
    }
    let env = Envelope::new(&profile, &AtomicBool::new(false)).unwrap();
    move |samples, align, cancelled| {
        bind(&profile, &env, samples, align, &AtomicBool::new(cancelled)).map(skin_bits)
    }
}

pub(super) fn run(
    body_points: &[DVec3],
    body_faces: &[[u32; 3]],
    raw: &[DVec3],
    samples: &[DVec3],
    options: super::DressOptions,
) -> Summary {
    let super::DressOptions {
        align,
        gap,
        hem,
        orientation,
        limit,
    } = options;
    let mut profile = weighted_body(body_points, body_faces, orientation, limit);
    let stop = AtomicBool::new(false);
    let mut mesh = profile.body.clone();
    mesh.positions = raw.to_vec();
    let env = Envelope::new(&profile, &stop).unwrap();
    let sections = (0..165)
        .flat_map(|i| env.section(env.floor + env.height * i as f64 / 160.).0)
        .map(f64::to_bits)
        .collect();
    let shape = shape(&env, &mesh, gap, align, hem, &stop);
    let compare = if let Ok(ref x) = shape {
        comparison_pose(raw, x, env.height, align)
    } else {
        vec![]
    };
    let binding = bind(&profile, &env, samples, align, &stop).map(skin_bits);
    for p in &mut profile.body.positions {
        p.x = p.x * 1.08 + 0.001;
        p.y = p.y * 0.945 - 0.034;
        p.z = p.z * 0.98 + 0.004;
    }
    let to = Envelope::new(&profile, &stop).unwrap();
    let resize = resize_case(&env, &to, &mesh);
    Summary {
        sections,
        shape,
        compare,
        binding,
        resize,
        torso: env.torso,
        flared: flared(raw),
    }
}

// Separate islands form a flared skirt, two shoulder straps, a pleated
// collar, two clasps and a pendant above a flat support plane.
pub(super) fn neckline_case(case: u32) -> super::NeckCheck {
    let empty = || Mesh {
        positions: vec![],
        faces: vec![],
        corners: vec![],
        slots: 1,
        uv_sets: 1,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let append = |mesh: &mut Mesh, points: Vec<DVec3>| {
        let first = mesh.positions.len() as u32;
        mesh.positions.extend(points);
        for i in first..mesh.positions.len() as u32 - 2 {
            mesh.faces.push(Face {
                vertices: [i, i + 1, i + 2].map(VertexId),
                slot: 0,
            });
            mesh.corners.extend(vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4],
                };
                3
            ]);
        }
    };
    let mut body = empty();
    append(
        &mut body,
        vec![
            DVec3::new(-1., 0., 0.),
            DVec3::new(1., 0., 0.),
            DVec3::Y * 1.75,
        ],
    );
    let profile = Profile {
        body,
        rig: Skeleton(vec![]),
        meta: Default::default(),
    };
    let mut mesh = empty();
    append(
        &mut mesh,
        vec![
            DVec3::new(-0.45, 0., 0.35),
            DVec3::new(0.45, 0., -0.35),
            DVec3::new(0., 0.805, 0.12),
        ],
    );
    let n = [24, 130, 482, 1030][(case % 4) as usize];
    // The dense case crosses both the 256-point contact batch and the
    // 4096-point bounds and torque batches with a nonempty tail.
    let detail = match case {
        32 => 4103,
        _ if case % 5 == 1 => 263,
        _ => 12,
    };
    let strip =
        |n: usize, x: f64, half_width: f64, y: f64, height: f64, z: f64, depth: f64| -> Vec<_> {
            (0..n)
                .map(|i| {
                    let u = i as f64 / (n - 1) as f64;
                    let sign = if i % 2 == 0 { 1. } else { -1. };
                    DVec3::new(
                        x + sign * half_width,
                        y + height * u,
                        z + sign * depth + 0.0003 * (37. * u).cos(),
                    )
                })
                .collect()
        };
    append(&mut mesh, strip(n, 0., 0.056, 0.87, 0.13, 0., 0.061));
    for side in [-1., 1.] {
        let strap = if case == 32 && side < 0. { 4113 } else { 64 };
        append(
            &mut mesh,
            strip(strap, side * 0.069, 0.008, 0.78, 0.15, 0., 0.066),
        );
        append(
            &mut mesh,
            strip(detail, side * 0.072, 0.005, 0.851, 0.054, 0.068, 0.004),
        );
    }
    append(
        &mut mesh,
        strip(detail, 0., 0.005, 0.91, 0.057, 0.073, 0.004),
    );
    let scale = 0.92 + case as f64 * 0.007;
    let baseline = mesh
        .positions
        .iter()
        .map(|p| {
            DVec3::new(
                p.x * scale + 0.036 * p.z,
                0.023 + p.y * 1.16 + 0.012 * p.x,
                0.009 + 0.013 * (case % 3) as f64 + 0.006 * p.x + p.z * 0.011,
            )
        })
        .collect::<Vec<_>>();
    neckline::exercise(
        case,
        &profile,
        &mesh,
        &baseline,
        (case as f64 - 12.) * 0.0006,
        &AtomicBool::new(false),
    )
}

// Exercise the real resize loop with a vertical obstacle. Its distance
// determines whether the first, second or third expansion will clear it.
// Only shoulder offsets and trim approval are controlled by this fixture.
struct Projection {
    centre: DVec2,
    torso: [bool; 2],
}

mod projection {
    use super::*;
    pub(super) struct Target<'a> {
        pub cut: Option<()>,
        pub torso: Option<&'a [bool]>,
        pub locked: &'a [bool],
        pub gap: f64,
        pub pull: f64,
    }

    pub(super) fn conform(
        _: &Profile,
        _: &Mesh,
        points: &mut [DVec3],
        target: Target<'_>,
        _: &AtomicBool,
    ) -> Result<()> {
        assert!(target.cut.is_none() && target.locked.is_empty());
        assert_eq!((target.gap, target.pull), (0.003, 0.));
        let flags = target.torso.unwrap();
        if flags[0] && flags[1] {
            return Err(invalid("projection rejected"));
        }
        let delta = if flags[0] {
            0.125
        } else if flags[1] {
            0.25
        } else {
            -0.02
        };
        for p in points {
            p.x += delta;
        }
        Ok(())
    }

    pub(super) fn preserve_trim(mesh: &Mesh, points: &mut [DVec3], _: &AtomicBool) -> Result<bool> {
        Ok(points[0].x - mesh.positions[0].x < 0.2)
    }
}

pub(super) fn retry(
    trial: u32,
    mode: u32,
    origin: DVec2,
    cancelled: bool,
) -> Result<Vec<[u64; 3]>> {
    let b = Projection {
        centre: origin,
        torso: [mode & 1 != 0, mode & 2 != 0],
    };
    let x = 1. + (trial as f64 - 0.5) * 0.01;
    let offset = DVec3::new(origin.x, 0., origin.y);
    let triangle = |coords: [[f64; 3]; 3]| {
        let points = coords.map(|p| DVec3::from_array(p) + offset);
        weighted_body(&points, &[[0, 1, 2]], 1, 8)
    };
    let to = triangle([[x, -1., -1.], [x, 1., -1.], [x, 0., 1.]]);
    let mut mesh = triangle([[1., 0., -0.5], [1., 0., 0.5], [1.2, 0., 0.]]).body;
    let next = mesh.positions.clone();
    retry_case(&to, &mut mesh, &b, next, &AtomicBool::new(cancelled))?;
    Ok(mesh
        .positions
        .iter()
        .map(|p| p.to_array().map(f64::to_bits))
        .collect())
}
