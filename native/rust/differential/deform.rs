//! Standalone Windows differential harness. Run through Test-Deform.ps1.
//! Only the candidate calls the Blood DLL, through its production Rust adapter.
use ad_domain::{Bone, BoneId, Influence, Mesh, Skeleton, Skin};
use glam::{DMat4, DVec3};
use new_domain as new;
use std::{hint::black_box, time::Instant};

// Fixed stream for repeatable test cases, including non-normalised weights
// allowed by the deformation API but rejected by the separate ADM1 validator.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as u32
    }
    fn r(&mut self) -> f64 {
        (self.next() as i32 as f64) / 1234567.89
    }
    fn mat(&mut self) -> DMat4 {
        let mut a = [0.0; 16];
        for i in 0..4 {
            for j in 0..3 {
                a[4 * i + j] = self.r()
            }
        }
        a[15] = 1.0;
        DMat4::from_cols_array(&a)
    }
}

fn scene(rng: &mut Rng, nb: u32) -> (Skeleton, Vec<DMat4>, Mesh) {
    let rig = Skeleton(
        (0..nb)
            .map(|_| Bone {
                name: String::new(),
                parent: None,
                bind: DMat4::IDENTITY,
                inverse_bind: rng.mat(),
            })
            .collect(),
    );
    let g = (0..nb).map(|_| rng.mat()).collect::<Vec<_>>();
    let mesh = Mesh {
        positions: vec![],
        faces: vec![],
        corners: vec![],
        uv_sets: 1,
        slots: 1,
        skin: Skin {
            bones: nb,
            offsets: vec![0],
            influences: vec![],
        },
    };
    (rig, g, mesh)
}

fn convert_rig(rig: &Skeleton) -> new::Skeleton {
    new::Skeleton(
        rig.0
            .iter()
            .map(|b| new::Bone {
                name: b.name.clone(),
                parent: b.parent.map(|p| new::BoneId(p.0)),
                bind: b.bind,
                inverse_bind: b.inverse_bind,
            })
            .collect(),
    )
}

fn convert(rig: &Skeleton, mesh: &Mesh) -> (new::Skeleton, new::Mesh) {
    let newmesh = new::Mesh {
        positions: mesh.positions.clone(),
        faces: vec![],
        corners: vec![],
        uv_sets: mesh.uv_sets,
        slots: mesh.slots,
        skin: new::Skin {
            bones: mesh.skin.bones,
            offsets: mesh.skin.offsets.clone(),
            influences: mesh
                .skin
                .influences
                .iter()
                .map(|x| new::Influence {
                    bone: new::BoneId(x.bone.0),
                    weight: x.weight,
                })
                .collect(),
        },
    };

    (convert_rig(rig), newmesh)
}

fn verify() {
    let mut rng = Rng(17);
    let mut valid = 0;
    let mut invalid = 0;
    let mut coords = 0;
    for seed in 0..12_000 {
        let nb = rng.next() % 16 + 1;
        let nv = rng.next() % 64 + 1;
        let (rig, g, mut mesh) = scene(&mut rng, nb);
        for _ in 0..nv {
            mesh.positions.push(DVec3::new(rng.r(), rng.r(), rng.r()));
            for _ in 0..(rng.next() % 8 + 1) {
                mesh.skin.influences.push(Influence {
                    bone: BoneId(rng.next() % nb),
                    weight: rng.r() as f32,
                });
            }
            mesh.skin.offsets.push(mesh.skin.influences.len() as u32)
        }
        match seed % 12 {
            0 => {
                mesh.skin.offsets.pop();
            }
            1 => mesh.skin.offsets[nv as usize] = u32::MAX,
            2 => mesh.skin.influences.last_mut().unwrap().bone = BoneId(nb),
            3 => mesh.skin.influences.last_mut().unwrap().weight = f32::NAN,
            4 => mesh.positions[0].y = f64::INFINITY,
            5 => mesh.skin.offsets[1] = 0,
            _ => {}
        }
        let want = mesh.deform(&rig, &g);
        let (mut newrig, newmesh) = convert(&rig, &mesh);
        let got = newmesh.deform(&newrig, &g);
        // Use the globals as a test bind. A malformed row still invalidates
        // the complete pose after a large deviation at an earlier vertex.
        for (bone, global) in newrig.0.iter_mut().zip(&g) {
            bone.bind = *global;
        }
        let review = new::kernel::profiles::reference_pose(&newmesh, &newrig);
        assert_eq!(review.is_some(), want.is_some(), "review {seed}");
        if let Some((metrics, valid)) = review {
            let error = want
                .as_ref()
                .unwrap()
                .iter()
                .zip(&mesh.positions)
                .map(|(p, q)| p.distance(*q))
                .fold(0., f64::max);
            let (low, high) = mesh
                .positions
                .iter()
                .map(|p| p.y)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                    (a.min(y), b.max(y))
                });
            assert_eq!(metrics.error_m.to_bits(), error.to_bits(), "error {seed}");
            assert_eq!(
                metrics.height_cm.to_bits(),
                ((high - low) * 100.).to_bits(),
                "height {seed}"
            );
            assert_eq!(valid, error <= 1e-6);
        }
        assert_eq!(got.is_some(), want.is_some(), "seed {seed}");
        if let Some(expected) = want {
            let actual = got.unwrap();
            assert_eq!(actual.len(), expected.len(), "seed {seed}");
            let out = actual.into_iter().flat_map(|x| x.to_array());
            valid += 1;
            for (i, (a, b)) in expected
                .iter()
                .flat_map(|x| x.to_array())
                .zip(out)
                .enumerate()
            {
                coords += 1;
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "seed {seed} coord {i}: {a} vs {b}"
                );
            }
        } else {
            invalid += 1;
        }
    }

    assert_eq!((valid, invalid, coords), (6000, 6000, 588792));
    println!("valid={valid}, rejected={invalid}, bit_exact_coords={coords}");
}

// Exercise the common palette and both publication orders, including
// mismatched ownership, unweighted rows, and a bad final garment vertex.
fn verify_frame() {
    let mut rng = Rng(317);
    let mut accepted = 0;
    for seed in 0..4096 {
        let n = 1 + rng.next() % 16;
        let (rig, mut globals, mut body) = scene(&mut rng, n);
        let mut cloth = body.clone();
        for mesh in [&mut body, &mut cloth] {
            for _ in 0..=rng.next() % 32 {
                mesh.positions.push(DVec3::new(rng.r(), rng.r(), rng.r()));
                for _ in 0..=rng.next() % 8 {
                    mesh.skin.influences.push(Influence {
                        bone: BoneId(rng.next() % n),
                        weight: rng.r() as f32,
                    });
                }
                mesh.skin.offsets.push(mesh.skin.influences.len() as u32);
            }
        }
        match seed % 16 {
            0 => globals.clear(),
            1 => cloth.skin.offsets.clear(),
            2 => body.skin.offsets[1] = 0,
            3 => cloth.skin.bones += 1,
            4 => body.skin.bones = 0,
            5 => cloth.skin.influences.last_mut().unwrap().bone = BoneId(n),
            6 => body.positions[0].x = f64::INFINITY,
            7 => cloth.positions.last_mut().unwrap().z = f64::NAN,
            8 => cloth.positions.clear(),
            9 => body.positions.clear(),
            _ => {}
        }
        let expected = body
            .deform(&rig, &globals)
            .zip(cloth.deform(&rig, &globals));
        let (skeleton, first) = convert(&rig, &body);
        let (_, second) = convert(&rig, &cloth);
        let result = first.deform_frame(&skeleton, &globals, Some(&second));
        let sample = first.sample_frame(&skeleton, &globals, Some(&second));
        assert_eq!(sample.is_some(), expected.is_some(), "sample {seed}");
        let palette = skeleton.palette(&globals);
        assert_eq!(palette.is_some(), !globals.is_empty());
        if let Some(palette) = &palette {
            assert_eq!(palette.len(), globals.len());
            for ((g, b), p) in globals.iter().zip(&rig.0).zip(palette) {
                assert_eq!(
                    p.to_cols_array().map(f64::to_bits),
                    (*g * b.inverse_bind).to_cols_array().map(f64::to_bits),
                    "palette {seed}"
                );
            }
        }
        if let Some((retained, points)) = sample {
            assert_eq!(retained, palette.unwrap());
            assert_eq!(Some(&points), result.as_ref());
        }
        assert_eq!(expected.is_some(), result.is_some(), "frame {seed}");
        if let Some((a, b)) = expected {
            accepted += 1;
            for (reference, new) in [a, b].into_iter().zip(result.unwrap()) {
                assert_eq!(reference.len(), new.len());
                for (p, q) in reference.into_iter().zip(new) {
                    assert_eq!(
                        p.to_array().map(f64::to_bits),
                        q.to_array().map(f64::to_bits),
                        "frame {seed}"
                    );
                }
            }
        }
    }
    assert_eq!(accepted, 2048);
    println!("paired frames accepted={accepted} rejected=2048");

    // Only the first bone contributes. Invalid unused matrices must not
    // cause a new early rejection of a valid body or reference capture.
    let (mut rig, mut globals, mut body) = scene(&mut rng, 2);
    rig.0[0].inverse_bind = DMat4::IDENTITY;
    rig.0[1].inverse_bind.x_axis.x = f64::NAN;
    globals[0] = DMat4::IDENTITY;
    globals[0].w_axis.y = -0.0;
    body.positions.push(DVec3::Y);
    body.skin.offsets.push(1);
    body.skin.influences.push(Influence {
        bone: BoneId(0),
        weight: 1.0,
    });
    let (skeleton, mesh) = convert(&rig, &body);
    assert_eq!(
        mesh.deform(&skeleton, &globals),
        body.deform(&rig, &globals)
    );
    assert!(
        new::kernel::profiles::reference_pose(&mesh, &skeleton)
            .unwrap()
            .1
    );
    assert!(skeleton.palette(&globals[..1]).is_none());
    assert!(new::Skeleton(vec![]).palette(&[]).is_none());
    println!("reference poses and retained palettes match");
}

fn verify_pose() {
    let mut rng = Rng(177);
    let mut accepted = 0;
    let mut rejected = 0;
    let mut exact = 0;
    let mut max_error = 0.0f64;
    let mut matrix_values = 0;
    for case in 0..4096 {
        let n = 1 + rng.next() % 16;
        let mut rig = Skeleton(
            (0..n)
                .map(|i| Bone {
                    name: String::new(),
                    parent: if i == 0 {
                        None
                    } else {
                        Some(BoneId(rng.next() % i))
                    },
                    bind: DMat4::IDENTITY,
                    inverse_bind: DMat4::IDENTITY,
                })
                .collect(),
        );
        let mut globals = Vec::new();
        for f in 0..2 {
            for b in &rig.0 {
                let parent = b
                    .parent
                    .map_or(DMat4::IDENTITY, |p| globals[(f * n + p.0) as usize]);
                let axis = DVec3::new(rng.r(), rng.r(), rng.r()).normalize();
                let q = glam::DQuat::from_axis_angle(axis, rng.r() / 512.0);
                let translation = DVec3::new(rng.r(), rng.r(), rng.r()) / 1024.0;
                let scale = DVec3::new(rng.r(), rng.r(), rng.r()) / 8192.0 + DVec3::ONE;
                globals
                    .push(parent * DMat4::from_scale_rotation_translation(scale, q, translation));
            }
        }
        let mut num = 30;
        let den = 1;
        let mut seconds = (rng.next() % 1000 + 1) as f64 / 30_001.0;
        match case % 16 {
            0 => seconds = 0.0,
            1 => {
                seconds = 1.0 / 30.0;
                globals[n as usize].x_axis.x = f64::NAN;
            }
            2 => globals[0] = DMat4::ZERO,
            3 => globals[0].x_axis = -globals[0].x_axis,
            4 => globals[0].y_axis += DVec3::X.extend(0.0),
            5 => rig.0[0].parent = Some(BoneId(u32::MAX)),
            6 => seconds = f64::NEG_INFINITY,
            7 => seconds = f64::NAN,
            8 => seconds = 1.0 / 20.0,
            9 => num = 0,
            10 => seconds = 1e-14,
            _ => {}
        }
        let reference = ad_domain::Samples {
            bones: n,
            rate_num: num,
            rate_den: den,
            globals,
        };
        let candidate = new::Samples {
            bones: n,
            rate_num: num,
            rate_den: den,
            globals: reference.globals.clone(),
        };
        let candidate_rig = convert_rig(&rig);
        let a = reference.pose(seconds, &rig);
        let b = candidate.pose(seconds, &candidate_rig);
        assert_eq!(a.is_some(), b.is_some(), "pose case {case}");
        let Some(a) = a else {
            rejected += 1;
            continue;
        };
        let b = b.unwrap();
        accepted += 1;
        let is_exact = (seconds * num as f64 / den as f64).fract() < 1e-10;
        if is_exact {
            exact += 1;
        }
        assert_eq!(a.len(), b.len());
        for (old, new) in a.iter().zip(&b) {
            for (x, y) in old.to_cols_array().into_iter().zip(new.to_cols_array()) {
                matrix_values += 1;
                if is_exact {
                    assert_eq!(x.to_bits(), y.to_bits(), "exact pose case {case}");
                } else {
                    let err = (x - y).abs();
                    assert!(err <= 1e-12, "interpolated pose case {case}: {x} vs {y}");
                    max_error = max_error.max(err);
                }
            }
        }
    }
    assert_eq!(
        (accepted, rejected, exact, matrix_values),
        (2304, 1792, 1024, 314208)
    );
    println!(
        "poses accepted={accepted} rejected={rejected} exact={exact} matrix_values={matrix_values} max_absolute_error={max_error:e}"
    );
}

// A synthetically malformed in-memory clip can bypass the ADC1 reader.
// The old API returned a matrix full of NaNs at zero time. Reject this case
// explicitly and report it separately from the agreement count.
fn verify_invalid_denominator() {
    let (rig, _, _) = scene(&mut Rng(1), 1);
    let clip = ad_domain::Samples {
        bones: 1,
        rate_num: 1,
        rate_den: 0,
        globals: vec![DMat4::IDENTITY; 2],
    };
    let candidate = new::Samples {
        bones: 1,
        rate_num: 1,
        rate_den: 0,
        globals: clip.globals.clone(),
    };
    let original = clip.pose(0.0, &rig).unwrap();
    assert!(original[0].to_cols_array().iter().all(|v| v.is_nan()));
    assert!(candidate.pose(0.0, &convert_rig(&rig)).is_none());
    println!("intentional difference: rate_den=0 at t=0 rejects a legacy NaN pose");
}

// Alternate the first implementation each round to reduce order bias. Each
// sample includes transform composition, output allocation and drop, plus the
// candidate's thread registration, ABI invocation and trap check.
fn measure() {
    let mut rng = Rng(17);
    for weights in [1u32, 4, 8] {
        let nb = 256;
        let nv = 100_000;
        let (rig, g, mut mesh) = scene(&mut rng, nb);
        for _ in 0..nv {
            mesh.positions.push(DVec3::new(rng.r(), rng.r(), rng.r()));
            let first = rng.next() % (nb - weights + 1);
            for bone in first..first + weights {
                mesh.skin.influences.push(Influence {
                    bone: BoneId(bone),
                    weight: 1.0 / weights as f32,
                });
            }
            mesh.skin.offsets.push(mesh.skin.influences.len() as u32)
        }
        let want = mesh.deform(&rig, &g).unwrap();
        let (newrig, newmesh) = convert(&rig, &mesh);
        assert_eq!(want, newmesh.deform(&newrig, &g).unwrap());
        let mut timings = [Vec::new(), Vec::new()];
        for round in 0..34 {
            for k in 0..2 {
                let mode = (k + round) % 2;
                let start = Instant::now();
                for _ in 0..4 {
                    if mode == 0 {
                        black_box(mesh.deform(black_box(&rig), black_box(&g)).unwrap());
                    } else {
                        black_box(newmesh.deform(black_box(&newrig), black_box(&g)).unwrap());
                    }
                }
                let us = start.elapsed().as_secs_f64() * 1_000_000.0 / 4.0;
                if round > 2 {
                    timings[mode].push(us)
                }
            }
        }
        for (mode, values) in timings.iter_mut().enumerate() {
            values.sort_by(f64::total_cmp);
            println!(
                "{weights} influences {} us/run min {:.3}, median {:.3}, p95 {:.3}",
                ["Rust original", "Blood + Rust wrapper"][mode],
                values[0],
                values[15],
                values[29]
            );
        }
    }
}

fn main() {
    verify();
    verify_frame();
    verify_pose();
    verify_invalid_denominator();
    println!(
        "100000 points, 256 bones, 3 warm-ups and 31 paired samples of 4 calls, nearest-rank p95"
    );
    measure();
}
