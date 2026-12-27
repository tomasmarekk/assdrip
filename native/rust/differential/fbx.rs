//! Compile each Studio serializer with its own mesh and skeleton types.
//! The material draft and edit layout are shared immutable inputs.
use ad_interchange::{Error, Result};
use glam::{Vec2, Vec3};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

fn invalid(s: impl ToString) -> Error {
    Error::new("AD_STUDIO", s)
}

#[derive(Clone, Copy, Debug)]
struct Case {
    faces: u32,
    joints: u32,
    uv: u32,
    slots: u32,
    all: bool,
}

// A fan gives long edge chains and a mix of hard and smooth normals.
macro_rules! common {
    ($domain:ident) => {
        use ad_domain::{Bone, BoneId, Corner, Face, Influence, Skin, VertexId};
        use $domain as ad_domain;
        pub(super) struct Profile {
            pub(super) rig: Skeleton,
        }
        pub(super) fn scene(config: Case, stress: bool) -> (Mesh, Profile) {
            let Case {
                faces: n,
                joints: nj,
                uv,
                slots,
                all,
            } = config;
            let sk = Skeleton(
                (0..nj)
                    .map(|id| {
                        let bind = if stress {
                            challenging_bind(id)
                        } else {
                            DMat4::from_translation(DVec3::new(id as f64 * 0.0001, 0., 0.875))
                                * DMat4::from_euler(EulerRot::ZYX, 0.2, 0.35, -0.5)
                        };
                        Bone {
                            name: format!("Kost_{}🌄ž", id),
                            parent: (id > 0).then(|| BoneId(if stress { 0 } else { (id - 1) / 2 })),
                            bind,
                            inverse_bind: bind.inverse(),
                        }
                    })
                    .collect(),
            );
            let mut influences = vec![];
            let mut offsets = vec![0];
            let positions = (0..n + 2)
                .map(|i| {
                    let bone = if all { i % nj } else { 0 };
                    if all && nj > 1 {
                        influences.push(Influence {
                            bone: BoneId(bone),
                            weight: 0.25,
                        });
                        influences.push(Influence {
                            bone: BoneId((bone + 1) % nj),
                            weight: 0.75,
                        });
                    } else {
                        influences.push(Influence {
                            bone: BoneId(bone),
                            weight: 1.,
                        });
                    }
                    offsets.push(influences.len() as u32);
                    if i == 0 {
                        DVec3::new(-0.0, 0., 0.)
                    } else {
                        let t = std::f64::consts::TAU * (i - 1) as f64 / (n + 1) as f64;
                        DVec3::new(t.cos(), t.sin(), 0.05 * t.cos())
                    }
                })
                .collect();
            let faces = (0..n)
                .map(|i| Face {
                    vertices: [0, i + 1, i + 2].map(VertexId),
                    slot: i % slots,
                })
                .collect();
            let corners = (0..n * 3)
                .map(|i| Corner {
                    normal: if i % 17 == 0 { Vec3::Y } else { Vec3::Z },
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: std::array::from_fn(|j| Vec2::new(0.1 * j as f32, (i as f32).sin())),
                })
                .collect();
            let m = Mesh {
                positions,
                faces,
                corners,
                uv_sets: uv,
                slots,
                skin: Skin {
                    bones: nj,
                    offsets,
                    influences,
                },
            };
            (m, Profile { rig: sk })
        }
    };
}

mod old {
    use super::*;
    common!(old_domain);
    include!("original.rs");
}
mod new {
    use super::*;
    use ad_domain::{Mesh, Skeleton};
    use glam::{DMat4, DVec3, EulerRot};
    common!(new_domain);
    include!("candidate.rs");
}

fn draft(mesh: old_domain::Mesh) -> ad_import::Draft {
    ad_import::Draft {
        materials: (0..mesh.slots)
            .map(|i| ad_import::Material {
                name: format!("Sukně {i}"),
                color: [0.5, 0.9, 0.1],
                base: (i & 1 == 0).then_some(0),
                normal: (i & 2 == 0).then_some(0),
                orm: (i & 4 == 0).then_some(0),
                metallic: 0.2,
                roughness: 0.125,
                two_sided: true,
            })
            .collect(),
        textures: vec![image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([11, 23, 222, 255]),
        )],
        mesh,
        parts: Vec::new(),
        source: Vec::new(),
        warnings: Vec::new(),
        inputs: Default::default(),
    }
}

fn filenames(folder: &Path) -> Vec<std::ffi::OsString> {
    let mut list = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().file_name())
        .collect::<Vec<_>>();
    list.sort();
    list
}

// A star-shaped rig isolates each nonuniform scale. Its root keeps the
// authored basis so we also exercise exact singular rotations and signed zero.
fn challenging_bind(i: u32) -> glam::DMat4 {
    use glam::{DMat4, DVec3, EulerRot};
    use std::f64::consts::{FRAC_PI_2, PI};
    let t = f64::from(i);
    match i {
        0 => DMat4::IDENTITY,
        1 => DMat4::from_rotation_z(FRAC_PI_2),
        2 => DMat4::from_rotation_z(-FRAC_PI_2),
        3 => DMat4::from_rotation_z(FRAC_PI_2 - 32. * f64::EPSILON),
        4 => DMat4::from_rotation_x(PI),
        5 => DMat4::from_rotation_y(-PI),
        6 => DMat4::from_scale(DVec3::new(1., -1., 1.)),
        _ => {
            DMat4::from_translation(DVec3::new(-0., t.sin(), t * 0.001))
                * DMat4::from_euler(EulerRot::XYZ, 1.9 * t, 3.2 * t, 2.65 * t)
                * DMat4::from_scale(DVec3::new(
                    if i.is_multiple_of(2) { -2. } else { 0.25 },
                    1.25,
                    0.7,
                ))
        }
    }
}

fn rejected_binds() {
    let layout = ad_project::edit::Layout::new(0);
    let stop = AtomicBool::new(false);
    let config = Case {
        faces: 5,
        joints: 3,
        uv: 1,
        slots: 1,
        all: true,
    };
    for (shear, nul) in [(1, 2), (2, 1)] {
        let (m, mut profile) = old::scene(config, false);
        let draft = draft(m);
        let (mesh, mut next) = new::scene(config, false);
        profile.rig.0[shear].bind.y_axis.x += 1.;
        next.rig.0[shear].bind.y_axis.x += 1.;
        profile.rig.0[nul].name.push('\0');
        next.rig.0[nul].name.push('\0');
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let old = old::write(&draft.mesh, &profile, &draft, &layout, &a, &stop).unwrap_err();
        let new = new::write(&mesh, &next, &draft, &layout, &b, &stop).unwrap_err();
        assert_eq!(
            old.to_string(),
            format!(
                "AD_STUDIO  Cannot represent bone {} in the FBX reference pose.",
                profile.rig.0[1].name
            )
        );
        assert_eq!(old.to_string(), new.to_string());
        assert!(filenames(b.path()).is_empty());
    }
}

fn main() {
    rejected_binds();
    let mut bytes = 0;
    let mut png = 0;
    let mut n = 0;
    for ((faces, joints, uv, slots, all), stress) in [
        (1, 1, 0, 1, false),
        (2, 2, 1, 2, true),
        (17, 8, 2, 8, true),
        (999, 16, 3, 16, true),
        (31, 128, 4, 8, false),
        (500, 4, 2, 2, true),
        (511, 7, 3, 1, true),
        (512, 10, 1, 4, false),
        (513, 16, 1, 3, true),
        (1023, 64, 3, 32, true),
        (1024, 512, 4, 8, true),
        (1025, 1024, 4, 8, true),
        (8191, 127, 0, 2, true),
        (8192, 63, 2, 31, true),
        (8193, 16, 2, 4, true),
        (16383, 64, 0, 32, true),
        (16384, 1024, 4, 32, true),
        (16385, 12, 4, 3, true),
        (32769, 1, 4, 2, false),
        (65536, 2, 1, 1, false),
        (70001, 2048, 4, 32, true),
        (4101, 4096, 1, 2, true),
        (4095, 4096, 1, 2, false),
        (1, 65535, 0, 1, false),
    ]
    .into_iter()
    .map(|config| (config, false))
    .chain([((509, 512, 2, 3, true), true)])
    {
        let config = Case {
            faces,
            joints,
            uv,
            slots,
            all,
        };

        let (m, profile) = old::scene(config, stress);
        let draft = draft(m);
        let (mesh, next) = new::scene(config, stress);
        let mut layout = ad_project::edit::Layout::new(0);
        layout.finishes.insert(
            0,
            ad_project::edit::Finish {
                color: [0.1, 0.9, 0.2],
                roughness: 0.2,
                metallic: 0.3,
            },
        );
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let stop = AtomicBool::new(true);
        let old = || old::write(&draft.mesh, &profile, &draft, &layout, &a, &stop);
        let new = || new::write(&mesh, &next, &draft, &layout, &b, &stop);
        let error = old().unwrap_err().to_string();
        assert_eq!(error, "AD_STUDIO  Skeletal mesh export cancelled.");
        assert_eq!(new().unwrap_err().to_string(), error);
        assert!(filenames(a.path()).is_empty() && filenames(b.path()).is_empty());
        stop.store(false, Ordering::Relaxed);
        assert_eq!(old().unwrap(), new().unwrap());
        let files = filenames(a.path());
        assert_eq!(files, filenames(b.path()));
        let maps = draft
            .materials
            .iter()
            .map(|m| [m.base, m.normal, m.orm].into_iter().flatten().count())
            .sum::<usize>();
        assert_eq!(files.len(), maps + 1);
        assert!(a.path().join("SK_fixture.fbx").is_file());
        for file in files {
            let reference = std::fs::read(a.path().join(&file)).unwrap();
            let candidate = std::fs::read(b.path().join(&file)).unwrap();
            assert!(!reference.is_empty());
            assert_eq!(reference.len(), candidate.len(), "{config:?} {file:?}");
            if let Some(i) = reference.iter().zip(&candidate).position(|(a, b)| a != b) {
                panic!(
                    "{config:?} {file:?} byte {i} expected {} got {}",
                    reference[i], candidate[i]
                );
            }
            if file == "SK_fixture.fbx" {
                bytes += reference.len();
            } else {
                png += 1;
            }
        }
        n += 1;
    }
    println!(
        "{n} identical exports and cancellations, {bytes} FBX bytes and {png} PNG files matched"
    );
}
