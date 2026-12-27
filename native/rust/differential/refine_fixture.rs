// The same synthetic fixture builder and recorder run in both modules.
// Only the UI, storage and error shell are replaced. The complete scan,
// proposal, patch search and reweighting routines come from each checkout.
use crate::{Error, Relief, Result, Snapshot, bits};
use ad_geometry::Surface;
use glam::DMat4;

mod ad_project {
    pub mod edit {
        #[derive(Default)]
        pub struct Layout {
            pub gap_mm: f64,
            pub frozen: std::collections::BTreeSet<usize>,
            pub movement: Vec<u8>,
            pub lining: Vec<(usize, usize)>,
            pub weight_locks: Vec<(usize, u32, f32)>,
        }
    }
}

mod ad_interchange {
    use super::ad_domain::{Mesh, Samples, Skeleton};
    pub struct Profile {
        pub hash: u64,
        pub rig: Skeleton,
        pub body: Mesh,
    }
    pub struct Id(pub String);
    pub struct Clip {
        pub id: Id,
        pub profile_hash: u64,
        pub samples: Samples,
    }
}

mod author {
    pub fn failure(status: super::ad_geometry::Failure) -> crate::Error {
        crate::Error(format!("{status:?}"))
    }
}

fn panel(points: Vec<glam::DVec3>, weights: &[f32]) -> ad_domain::Mesh {
    panel_with_bones(points, weights, 2)
}

fn panel_with_bones(points: Vec<glam::DVec3>, weights: &[f32], bones: u32) -> ad_domain::Mesh {
    use ad_domain::{BoneId, Corner, Face, Influence, Mesh, Skin, VertexId};
    let faces = (0..points.len() / 3)
        .map(|k| {
            let v = 3 * k as u32;
            Face {
                vertices: [v, v + 1, v + 2].map(VertexId),
                slot: 0,
            }
        })
        .collect::<Vec<_>>();
    let mut skin = Skin {
        bones,
        offsets: vec![0],
        influences: vec![],
    };
    for (i, &w) in weights.iter().enumerate() {
        skin.influences.push(Influence {
            bone: BoneId(0),
            weight: 1. - w,
        });
        if w != 0. {
            // Vary row lengths in one patch, including the last usable bone.
            let count = bones.saturating_sub(i as u32).max(2);
            let extra = w / 16.;
            skin.influences.push(Influence {
                bone: BoneId(1),
                weight: w - extra * (count - 2) as f32,
            });
            for id in 2..count {
                skin.influences.push(Influence {
                    bone: BoneId(id),
                    weight: extra,
                });
            }
        }
        skin.offsets.push(skin.influences.len() as u32);
    }
    Mesh {
        positions: points,
        corners: vec![
            Corner {
                normal: glam::Vec3::Z,
                tangent: glam::Vec3::X,
                sign: 1.,
                uv: [glam::Vec2::ZERO; 4]
            };
            faces.len() * 3
        ],
        faces,
        skin,
        uv_sets: 0,
        slots: 1,
    }
}

fn contour_error() -> Error {
    error("Cannot evaluate garment contour.")
}

// Leave only the last triangle folded. A clearance failure in the middle
// and an independent valid edit at the start must survive the batch boundary.
pub fn guard_batches() -> Result<Vec<crate::VecBits>> {
    let stop = AtomicBool::new(false);
    let p = DVec3::new;
    let body = panel(vec![p(-1., -1., 0.), p(1., -1., 0.), DVec3::Y], &[0.; 3]);
    let reference = Surface::build(&body, &stop).map_err(author::failure)?;
    let mut points = Vec::new();
    for i in 0..16_385 {
        let x = f64::from(i % 128) * 0.003 - 0.19;
        let y = f64::from(i / 128) * 0.003 - 0.19;
        let a = p(x, y, 0.006);
        points.extend([a, a + 0.001 * DVec3::X, a + 0.001 * DVec3::Y]);
    }
    let mesh = panel(points.clone(), &vec![0.; points.len()]);
    let last = points.len() - 1;
    points[0].z += 0.001;
    points[24_576].z = -0.006;
    points[last].y -= 0.002;
    let pairs = backtrack(&reference, &mesh, &mesh, &mut points, 0.003, &stop)?;
    assert_eq!(pairs, (0, 0));
    assert_eq!(points[0].z, 0.007);
    assert!(points[24_576].z >= 0.003 - 1e-8);
    assert!(points[last].y > points[last - 1].y && points[last].y < mesh.positions[last].y);
    Ok(bits(&points))
}

pub fn relief_case(seed: usize) -> Result<Relief> {
    use ad_domain::{Face, VertexId};
    let flat = seed.is_multiple_of(2) && seed != 98;
    let index = if seed >= 96 { 1 } else { seed / 2 };
    let p = DVec3::new;
    let (body, mut cloth) = if flat {
        let body = panel(
            vec![p(-0.2, -0.2, 0.), p(0.2, -0.2, 0.), p(0., 0.2, 0.)],
            &[0.; 3],
        );
        let depth = [-0.001, 0.007, 0.00005, 0.0001, 0.0002, 0.014, 0.025, 0.04][index % 8];
        let w = [0.02, 0.002, 0.008, 0.04, 0.065, 0.083][index / 8];
        let buried = p(0., 0., -depth);
        let left = p(-w, 0.02, 0.005);
        let cloth = vec![
            p(-w, -0.02, 0.005),
            buried,
            left,
            buried,
            p(w, 0., 0.005),
            left,
        ];
        (body, cloth)
    } else {
        let h = [-0.001, 0.004, 0.0001, 0.002, 0.009, 0.014, 0.016, 0.018][index % 8];
        let mut body = panel(
            vec![
                p(-0.16, -0.16, -0.045),
                p(0., -0.16, h),
                p(0.16, -0.16, -0.045),
                p(-0.16, 0.16, -0.045),
                p(0., 0.16, h),
                p(0.16, 0.16, -0.045),
            ],
            &[0.; 6],
        );
        body.faces = [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]]
            .map(|v| Face {
                vertices: v.map(VertexId),
                slot: 0,
            })
            .to_vec();
        body.corners.resize(12, body.corners[0].clone());
        let w = [0.03, 0.011, 0.023, 0.044, 0.055, 0.10][index / 8];
        let cloth = vec![
            p(-w, -0.01, 0.),
            p(w, -0.01, 0.),
            p(-w, 0.01, 0.),
            p(w, -0.01, 0.),
            p(w, 0.01, 0.),
            p(-w, 0.01, 0.),
        ];
        (body, cloth)
    };
    // At most 256 isolated crossings qualify for the second pass.
    if seed >= 97 {
        let triangle = [cloth[0], cloth[1], cloth[2]];
        for _ in 2..(256 + seed - 97) {
            cloth.extend(triangle);
        }
    }
    for k in 0..if seed == 96 { 2048 } else { 1 } {
        let x = 0.12 + f64::from(k) * 0.012;
        cloth.extend([p(x, 0., 0.), p(x, 0.01, 0.), p(x - 0.01, 0., 0.)]);
    }
    let weights = vec![0.; cloth.len()];
    let mesh = panel(cloth, &weights);
    let stop = AtomicBool::new(false);
    let skin = Surface::build(&body, &stop).map_err(author::failure)?;
    let scan = |points: &[DVec3]| -> Result<Vec<u32>> {
        Ok(skin
            .crossed_faces_at(&mesh, points, &stop)
            .map_err(author::failure)?
            .into_iter()
            .map(|id| id.0)
            .collect())
    };
    let mut points = mesh.positions.clone();
    let before = scan(&points)?;
    let cancelled = relief::ease(&skin, &mesh, &mut points, &AtomicBool::new(true)).unwrap_err();
    assert_eq!(points, mesh.positions);
    relief::ease(&skin, &mesh, &mut points, &stop)?;
    if points[1] != points[3] || points[2] != points[5] {
        return Err(contour_error());
    }
    Ok(Relief {
        before,
        after: scan(&points)?,
        positions: bits(&points),
        changed: points != mesh.positions,
        cancelled: cancelled.0,
    })
}

pub fn run(seed: usize) -> Result<Snapshot> {
    run_with_bones(seed, 2)
}

pub fn run_with_bones(seed: usize, bones: u32) -> Result<Snapshot> {
    use ad_domain::{Bone, BoneId, Samples, Skeleton};
    let stop = AtomicBool::new(false);
    let bind = DMat4::from_translation(DVec3::new(0.01, -0.01, 0.0));
    let mut rig = Skeleton(vec![
        Bone {
            name: "root".into(),
            parent: None,
            bind: DMat4::IDENTITY,
            inverse_bind: DMat4::IDENTITY,
        },
        Bone {
            name: "limb".into(),
            parent: Some(BoneId(0)),
            bind,
            inverse_bind: bind.inverse(),
        },
    ]);
    for id in 2..bones {
        rig.0.push(Bone {
            name: format!("helper{id}"),
            parent: Some(BoneId(1)),
            bind,
            inverse_bind: bind.inverse(),
        });
    }
    let mut body = panel(
        vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
        &[0.; 3],
    );
    body.skin.bones = bones;
    let profile = Profile { body, rig, hash: 5 };
    let mut globals = Vec::new();
    let frames = if seed.is_multiple_of(3) { 16 } else { 5 };
    for i in 0..frames {
        let t = i as f64 / (frames - 1) as f64;
        let amplitude = if seed.is_multiple_of(11) {
            0.0
        } else {
            0.004 + (seed % 7) as f64 * 0.0007
        };
        let rotation = if seed.is_multiple_of(2) { 0.0 } else { 0.014 };
        let motion = DMat4::from_translation(DVec3::new(0.001 * t, 0.0, -amplitude * t))
            * DMat4::from_rotation_y(rotation * t);
        globals.extend([DMat4::IDENTITY, motion * bind]);
        for id in 2..bones {
            globals.push(motion * DMat4::from_rotation_x(0.007 * f64::from(id) * t) * bind);
        }
    }
    let clip = Clip {
        id: ad_interchange::Id("sweep".into()),
        profile_hash: 5,
        samples: Samples {
            bones,
            rate_num: 30,
            rate_den: 1,
            globals,
        },
    };
    let mut pts = vec![
        DVec3::new(-0.02, -0.01, 0.003),
        DVec3::new(0.02, -0.01, 0.004),
        DVec3::new(0.0, 0.02, 0.004),
    ];
    let mut weights = vec![0.75, 0.25, 0.375];
    if seed % 3 == 1 {
        pts.extend([
            DVec3::new(-0.018, -0.009, 0.005),
            DVec3::new(0.018, -0.009, 0.006),
            DVec3::new(0.0, 0.017, 0.007),
        ]);
        weights.extend([0.75, 0.875, 0.625]);
    }
    // Keep the crossing patch and add 361 separate, clear triangles.
    // This also exercises a final partial clearance batch after point 1024.
    if seed == 106 {
        for i in 0..361 {
            let x = f64::from(i % 19) * 0.015 - 0.135;
            let y = f64::from(i / 19) * 0.015 - 0.355;
            pts.extend([
                DVec3::new(x, y, 0.012),
                DVec3::new(x + 0.005, y, 0.012),
                DVec3::new(x, y + 0.005, 0.012),
            ]);
            weights.extend([0.25, 0.5, 0.5]);
        }
    }
    if seed >= 120 {
        pts[0].z = -0.001;
    }
    let garment = panel_with_bones(pts, &weights, bones);
    let mut layout = ad_project::edit::Layout {
        gap_mm: 1.0 + (seed % 4) as f64,
        ..Default::default()
    };
    if seed % 5 == 1 {
        layout.frozen.insert(1);
    }
    if seed % 5 == 2 {
        layout.weight_locks.push((2, 0, 0.625));
    }
    if seed % 5 == 3 {
        layout.movement = vec![0, 255, 0];
    }
    if seed % 5 == 4 {
        layout.lining = vec![(0, 1)];
    }
    let ctx = context(
        comparison_graph!(&garment),
        &profile,
        &clip,
        &garment,
        &layout,
        &stop,
    )?;
    let scan = ctx.scan(&garment)?;
    let mut rows = (0..513)
        .map(|k| {
            (
                k % garment.positions.len(),
                DVec3::new(0.25, -0.5, (k as f64 * 0.1).cos()),
                0.001,
            )
        })
        .collect::<Vec<_>>();
    contour_gradients(
        &garment,
        &profile.rig,
        clip.samples.frame(frames - 1).unwrap(),
        &mut rows,
    )?;
    let score = scan.score;
    let surface = ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
    let mut moved = garment.positions.clone();
    moved[0].z = -0.008;
    moved[1].z += 0.0007;
    if seed % 4 == 3 {
        moved[2].y = -0.02;
    }
    let pairs = backtrack(&surface, &garment, &garment, &mut moved, ctx.gap, &stop)?;
    let mut local = garment.positions.clone();
    let mut adjusted = garment.clone();
    let mut exchanges = None;
    if !scan.contacts.is_empty() {
        local = patch::search(&ctx, &garment, &surface, &scan.contacts, &scan.offsets)?;
        exchanges = Some(patch::rebalance(
            &ctx,
            comparison_trial!(garment, adjusted),
            &scan.contacts,
            comparison_peak!(scan),
        )?);
    }
    let mut fit = garment.clone();
    let mut skin = garment.clone();
    let progress = std::cell::RefCell::new(Vec::new());
    let status = |s: &str| progress.borrow_mut().push(s.to_owned());
    let proposal = propose(&profile, &clip, &mut fit, &layout, &stop, &status).map_err(|e| e.0);
    if bones > 2 && proposal.is_ok() {
        // Interrupt verification of a real trial, after the temporary
        // positions have replaced the last accepted shape for scanning.
        let stop = AtomicBool::new(false);
        let mut pending = garment.clone();
        let cancel = |s: &str| {
            if s.starts_with("Verifying edits") {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let rejected = propose(&profile, &clip, &mut pending, &layout, &stop, &cancel).unwrap_err();
        assert_eq!(rejected.0, "Cancelled");
        assert_eq!(pending, garment);
    }
    let adapted =
        adapt_weights(&profile, &clip, &mut skin, &layout, &stop, &status).map_err(|e| e.0);
    if bones > 2 && adapted.is_ok() {
        // Cancel after a successful exchange, before the final clip scan.
        let stop = AtomicBool::new(false);
        let mut pending = garment.clone();
        let cancel = |s: &str| {
            if s.starts_with("Verifying weights") {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let rejected =
            adapt_weights(&profile, &clip, &mut pending, &layout, &stop, &cancel).unwrap_err();
        assert_eq!(rejected.0, "Cancelled");
        assert_eq!(pending, garment);
    }
    let weights = |m: &ad_domain::Mesh| {
        assert_eq!(m.skin.offsets, garment.skin.offsets);
        m.skin
            .influences
            .iter()
            .map(|w| (w.bone.0, w.weight.to_bits()))
            .collect::<Vec<_>>()
    };
    let cancelled = AtomicBool::new(true);
    let mut original = garment.clone();
    let cancellation =
        propose(&profile, &clip, &mut original, &layout, &cancelled, &|_| {}).unwrap_err();
    assert_eq!(original.positions, garment.positions);
    Ok(Snapshot {
        stats: [
            score.crossings,
            score.affected,
            score.cloth_pairs,
            score.unknown,
            score.bind_crossings,
        ],
        lengths: [score.depth, score.stretch, score.bind_depth].map(f64::to_bits),
        contacts: first_cuts(scan.contacts),
        peak_frame: comparison_peak!(scan),
        offsets: bits(&scan.offsets),
        contour: rows
            .into_iter()
            .map(|(_, n, _)| n.to_array().map(f64::to_bits))
            .collect(),
        gradients: scan
            .constraints
            .iter()
            .map(|c| (c.gradient.to_array().map(f64::to_bits), c.deficit.to_bits()))
            .collect(),
        peaks: scan.peak_deficit.into_iter().map(f64::to_bits).collect(),
        bind_faces: scan
            .bind_crossing_faces
            .into_iter()
            .map(|id| id.0)
            .collect(),
        pairs,
        guarded: bits(&moved),
        local: bits(&local),
        exchanges,
        rows: weights(&adjusted),
        accepted_fit: bits(&fit.positions),
        accepted_skin: weights(&skin),
        progress: progress.into_inner(),
        proposal,
        adapted,
        cancellation: cancellation.0,
    })
}
