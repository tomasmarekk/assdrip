//! Run the actual panel solver from each checkout on identical narrow
//! openings. The runner provides that checkout's stencil and sampler.
use crate::studio as contour;
use ad_domain::{Corner, Face, Mesh, Skin, VertexId};
use ad_geometry::Surface;
use ad_geometry::contact::{Scanner, SelfGuard};
use ad_interchange::{Error, Profile, Result};
use glam::{DVec3, Vec2, Vec3};
use std::sync::atomic::AtomicBool;

#[path = "panel.rs"]
mod panel;
#[path = "strain/mod.rs"]
mod strain;
include!("queries.rs");

pub(super) fn invalid(message: impl ToString) -> Error {
    Error::new("AD_STUDIO", message)
}

mod author {
    pub(super) fn failure(f: ad_geometry::Failure) -> super::Error {
        super::invalid(format!("{f:?}"))
    }
}

fn grid(n: usize, pitch: f64, mut depth: impl FnMut(usize, usize) -> f64) -> Mesh {
    let mut positions = Vec::new();
    let mut faces = Vec::new();
    for y in 0..n {
        for x in 0..n {
            let at = |i: usize| (i as f64 - (n - 1) as f64 * 0.5) * pitch;
            let a = positions.len() as u32;
            positions.push(DVec3::new(at(x), at(y), depth(x, y)));
            if x + 1 == n || y + 1 == n {
                continue;
            }
            let b = a + n as u32;
            for ids in [[a, a + 1, b], [b, a + 1, b + 1]] {
                faces.push(Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                });
            }
        }
    }
    Mesh {
        corners: vec![
            Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.,
                uv: [Vec2::ZERO; 4]
            };
            faces.len() * 3
        ],
        skin: Skin {
            bones: 0,
            offsets: vec![0; positions.len() + 1],
            influences: vec![],
        },
        positions,
        faces,
        uv_sets: 1,
        slots: 1,
    }
}

pub(super) fn openings() -> Vec<u8> {
    let stop = AtomicBool::new(false);
    let mut bytes = Vec::new();
    let mut resolved = Vec::new();
    let mut changed = [0; 2];
    let mut state = 0xdda13cau32;
    for seed in 0..48 {
        let body = grid(7, 0.05, |x, _| {
            if x == 3 {
                0.0
            } else {
                -0.0001 * (seed % 4) as f64
            }
        });
        let surface = Surface::build(&body, &stop).unwrap();
        let size = 3 + seed % 9;
        let mesh = grid(size, 0.0015 + 0.0012 * (seed % 6) as f64, |x, y| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let d = 0.0001 + 0.0005 * f64::from(state) / f64::from(u32::MAX);
            if (x + y + seed) % 3 == 0 { -d } else { d }
        });
        let sides = vec![seed % 2 == 0; mesh.positions.len()];
        let mut fitted = mesh.positions.clone();
        if seed % 2 == 0 {
            fitted[0].x += 0.021;
            strain::limit(&mesh, &mut fitted, &stop).unwrap();
        }
        if seed % 3 == 0 {
            strain::resolve_stage(
                &body,
                &mesh,
                &mut fitted,
                strain::Stage::BeforeRefinement,
                &stop,
            )
            .unwrap();
        }
        strain::resolve(&body, &mesh, &mut fitted, &stop).unwrap();
        for p in fitted {
            assert!(p.is_finite());
            for v in p.to_array() {
                resolved.extend_from_slice(&v.to_le_bytes());
            }
        }
        for (i, support) in [panel::Support::Hand, panel::Support::Foot]
            .into_iter()
            .enumerate()
        {
            let mut points = mesh.positions.clone();
            let labels = (seed % 3 != 0).then_some(sides.as_slice());
            panel::ease(&mesh, &surface, &mut points, labels, support, &stop).unwrap();
            changed[i] += usize::from(points != mesh.positions);
            for p in points {
                assert!(p.is_finite());
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    assert!(changed.iter().all(|&n| n > 0));
    println!(
        "opening cases=96 changed hand={} foot={} coordinates={}",
        changed[0],
        changed[1],
        bytes.len() / 8
    );
    println!("strain cases=48 coordinates={}", resolved.len() / 8);
    bytes.extend(resolved);
    strain_cases(&mut bytes);
    correction_cases(&mut bytes);
    bevel_cases(&mut bytes);
    material_cases(&mut bytes);
    lattice_cases(&mut bytes);
    support_cases(&mut bytes);
    bytes
}

// Emit every bit across both kernel and cancellation batch boundaries.
fn lattice_cases(bytes: &mut Vec<u8>) {
    let mut total = 0;
    let mut pairs = 0;
    let mut state = 0xdda13cau32;
    let mut unit = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(state) / f64::from(u32::MAX)
    };
    for n in [0, 1, 255, 256, 257, 1023, 1024, 1025, 2049] {
        for pitch in [0.006, 0.023, 0.042] {
            let points: Vec<_> = (0..n)
                .map(|i| match i % 11 {
                    0 => DVec3::new(-1e20, 1e20, -0.),
                    1 | 2 => DVec3::new(0., -0., 0.),
                    3 => DVec3::new(0.06, 0.003, -0.002),
                    _ => DVec3::new(unit() * 0.2, unit() * 0.08, unit() * -0.1),
                })
                .collect();
            let (rows, links) = grid_case(&points, pitch);
            assert_eq!(rows.len(), n);
            assert!(links.windows(2).all(|w| w[0] < w[1]));
            total += rows.len();
            pairs += links.len();
            bytes.extend_from_slice(&links.len().to_le_bytes());
            for (id, weight) in rows.into_iter().flatten() {
                bytes.extend_from_slice(&id.to_le_bytes());
                bytes.extend_from_slice(&weight.to_le_bytes());
            }
            for id in links.into_iter().flatten() {
                bytes.extend_from_slice(&id.to_le_bytes());
            }
        }
    }
    println!("lattice cases=27 rows={total} ordered links={pairs}");
}

// Include both sides of the 2048-face collection boundary and both parities
// of the upper median. Interleave hands so their units can never be pooled.
fn material_cases(bytes: &mut Vec<u8>) {
    use ad_domain::FaceId;
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let mut accepted = 0;
    let mut cuts = 0;
    let mut combinations = 0;
    for n in [2, 33, 99, 100, 101, 2047, 2048, 2049, 4097] {
        let mut mesh = grid(2, 0.001, |_, _| 0.);
        mesh.positions.clear();
        mesh.faces.clear();
        let mut labels = vec![];
        let mut fit = vec![];
        for i in 0..n {
            let left = i % 2 == 1;
            let unit = if left { 0.01 } else { 100. };
            let at = mesh.positions.len() as u32;
            mesh.faces.push(Face {
                vertices: [at, at + 1, at + 2].map(VertexId),
                slot: 0,
            });
            let y = if i % 11 == 0 { 0. } else { 0.7 };
            let x = 1. + (i % 233) as f64 / 1000.;
            for p in [DVec3::ZERO, DVec3::X * x, DVec3::Y * y] {
                mesh.positions.push(p * unit);
                fit.push(p * (0.001 + 0.000001 * (i % 23) as f64));
                labels.push(left);
            }
        }
        assert!(panel::check_scales(&mesh, &fit, None, &cancel).is_err());
        assert!(validate_digits(&mesh, &fit, &labels, &cancel).is_err());
        for case in 0..7 {
            let mut sides = labels.clone();
            let mut trial = fit.clone();
            match case {
                1 => *sides.last_mut().unwrap() = !labels.last().unwrap(),
                2 => sides.fill(false),
                3 => trial.fill(DVec3::ZERO),
                4 => trial[1].x *= 3.,
                5 => {
                    for p in trial.iter_mut().skip(4).step_by(60) {
                        p.x *= 5.;
                    }
                }
                6 => sides.fill(true),
                _ => {}
            }
            for flags in [None, Some(sides.as_slice())] {
                let result = panel::check_scales(&mesh, &trial, flags, &stop).unwrap();
                assert_eq!(result.is_none(), case == 1 && flags.is_some());
                for ratio in result.unwrap_or([-1.; 2]) {
                    bytes.extend_from_slice(&ratio.to_le_bytes());
                }
            }
            let valid = validate_digits(&mesh, &trial, &sides, &stop).unwrap();
            bytes.push(u8::from(valid));
            accepted += usize::from(valid);
            combinations += 1;
        }
        for drop in [0., 0.0005, 0.0005000001, 0.0061] {
            let trial: Vec<_> = mesh
                .positions
                .iter()
                .map(|p| *p - DVec3::Y * drop)
                .collect();
            for support in [panel::Support::Foot, panel::Support::Hand] {
                for (a, b) in [(0, 0), (0, 1), (1, 0), (n - 1, n - 1)] {
                    let before = [FaceId(a as u32)];
                    let after = [FaceId(b as u32)];
                    let ok =
                        panel::check_cuts(&mesh, &trial, &before, &after, support, &stop).unwrap();
                    bytes.push(u8::from(ok));
                    cuts += 1;
                }
            }
        }
    }
    assert!(accepted > 0 && accepted < combinations);
    println!("panel materials={combinations} accepted={accepted} cut decisions={cuts}");
}

// Intersect the 4096-face cancellation boundary on both sides. Retain the
// signs of zero for the antiparallel arc and compare every output bit.
fn bevel_cases(bytes: &mut Vec<u8>) {
    let mut repairs = 0;
    for n in [2, 4, 46, 47, 65, 66] {
        let mut mesh = grid(n, 0.016, |x, y| 0.0007 * ((x + 3 * y) % 7) as f64);
        mesh.positions[0].z = 0.;
        mesh.positions[1].z = -0.;
        let end = mesh.positions.len() - 1;
        mesh.positions[end] = mesh.positions[0];
        for case in 0..7 {
            let mut fit: Vec<_> = mesh
                .positions
                .iter()
                .map(|&p| match case {
                    0 => p,
                    1 => DVec3::ZERO,
                    2 => DVec3::X * p.x,
                    3 => -DVec3::X * p.x,
                    4 => DVec3::new(p.x, p.y * 1e-12, 0.),
                    5 => DVec3::new(p.x, p.x * 0.33, -p.x * 0.46),
                    _ => DVec3::new(p.y, 0., p.y * 0.92),
                })
                .collect();
            let original = fit.clone();
            assert!(strain::check_area(&mesh, &mut fit, &AtomicBool::new(true)).is_err());
            assert_eq!(fit, original);
            strain::check_area(&mesh, &mut fit, &AtomicBool::new(false)).unwrap();
            assert_eq!(fit[0], fit[end]);
            for (p, q) in fit.into_iter().zip(original) {
                repairs += usize::from(p != q);
                assert!(p.is_finite());
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    assert!(repairs > 10000);
    println!("bevel cases=42 cancelled=42 changed={repairs}");
}

// Exercise the exact collection and grading cutoffs, a sparse panel,
// a collapsed panel, UV copies and distinct grading along all three axes.
fn strain_cases(bytes: &mut Vec<u8>) {
    let mut total = 0;
    let mut changed = 0;
    let mut cancelled = 0;
    let mut empty = 0;
    for n in [3, 5, 6, 32, 33, 34, 38, 39, 67, 96] {
        let mut mesh = grid(n, 0.003, |x, y| 0.002 * ((x * y + x + y) % 9) as f64);
        for case in 0..6 {
            let mut placed: Vec<_> = mesh
                .positions
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    let d = if i.is_multiple_of(11) { 0.019 } else { 0. };
                    p * DVec3::new(1.2, 1.8, 0.55) + DVec3::new(d, -d, d)
                })
                .collect();
            match case {
                1 => placed.fill(DVec3::ZERO),
                2 => {
                    for i in (0..placed.len()).step_by(7) {
                        mesh.positions[i] = DVec3::ZERO;
                    }
                }
                3 => mesh.faces.reverse(),
                4 => {
                    for (i, p) in mesh.positions.iter_mut().enumerate() {
                        if !i.is_multiple_of(32) {
                            *p = DVec3::ZERO;
                        }
                    }
                }
                5 => mesh.positions.fill(DVec3::ZERO),
                _ => {}
            }
            let slack = if case % 2 == 0 { 0.00035 } else { 0.00001 };
            let apply = |points: &mut [DVec3], stop| {
                strain::check_links(&mesh, points, slack, 1 + case, &AtomicBool::new(stop))
            };
            let original = placed.clone();
            assert!(apply(&mut placed, true).is_err());
            assert_eq!(placed, original);
            cancelled += 1;
            let links = apply(&mut placed, false).unwrap();
            total += links;
            empty += usize::from(links == 0);
            changed += usize::from(placed != original);
            bytes.extend_from_slice(&links.to_le_bytes());
            for p in placed {
                assert!(p.is_finite());
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    assert!(total > 100_000 && changed > 0 && empty >= 20);
    println!("strain grading links={total} empty={empty} changed={changed} cancelled={cancelled}");
}

// Exercise the entire last relaxation and the constrained fallback even
// when the outer contact search would already have found a clear proposal.
fn correction_cases(bytes: &mut Vec<u8>) {
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let body = grid(3, 0.25, |_, _| 0.);
    let skin = Surface::build(&body, &stop).unwrap();
    let mut changed = [0; 2];
    for n in [3, 31, 32, 33, 34, 39] {
        let mut mesh = grid(n, 0.003, |_, _| 0.006);
        let last = mesh.positions.len() - 1;
        mesh.positions[last] = mesh.positions[0];
        let seam = fixture_seam(&mesh.positions);
        for case in 0..4 {
            let mut start = mesh.positions.clone();
            for (i, p) in start.iter_mut().enumerate() {
                let d = if case == 0 || i % 11 == 0 { 0.017 } else { 0. };
                *p += DVec3::new(d, -d, if case == 2 { -d } else { d });
            }
            start[last] = start[0];
            if case == 3 {
                start[0].z = -0.001;
                start[last] = start[0];
            }
            for kind in 0..2 {
                let apply = |p: &mut [DVec3], flag: &AtomicBool| {
                    if kind == 0 {
                        strain::check_finish(&skin, &mesh, p, flag)
                    } else {
                        strain::contact::share_pressure(&mesh, &seam, &mesh.positions, p, flag)
                    }
                };
                let mut trial = start.clone();
                assert!(apply(&mut trial, &cancel).is_err());
                assert_eq!(trial, start);
                apply(&mut trial, &stop).unwrap();
                changed[kind] += usize::from(trial != start);
                assert_eq!(trial[0], trial[last]);
                for p in trial {
                    assert!(p.is_finite());
                    for v in p.to_array() {
                        bytes.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
    }
    assert!(changed.iter().all(|&n| n > 0));
    println!("pattern corrections=48 cancelled=48 changed={changed:?}");
}

pub(super) fn placements() -> Vec<u8> {
    let stop = AtomicBool::new(false);
    let mut bytes = vec![];
    let mut crossed = 0;
    for seed in 0..86 {
        let body = grid(11, 0.035, |x, y| {
            if seed >= 80 {
                0.
            } else {
                -0.0007 * ((x as f64 - 5.).powi(2) + (y as f64 - 5.).powi(2))
            }
        });
        let skin = Surface::build(&body, &stop).unwrap();
        let pitch = [0.006, 0.012, 0.014, 0.024][seed % 4];
        let mut mesh = if seed < 80 {
            grid(3 + seed % 9, pitch, |x, y| {
                0.0025 * ((x + seed + y * 2) % 7) as f64 - 0.006
            })
        } else {
            // Cross the parallel sampler's 2048-point boundary. The last three
            // grids have a short final face page, with or without active spans.
            grid(46, 0.004, |_, _| match seed {
                80 => 0.021,
                81 => 0.042,
                82 => 0.064,
                _ => 0.00155,
            })
        };
        if seed >= 83 {
            let short = mesh.faces[0].clone();
            let long = Face {
                vertices: [0, 5, 230].map(VertexId),
                slot: 0,
            };
            mesh.faces.resize(32768 + usize::from(seed != 83), short);
            mesh.faces[0] = long.clone();
            if seed == 85 {
                mesh.faces[32768] = long;
            }
            mesh.corners
                .resize(mesh.faces.len() * 3, mesh.corners[0].clone());
        }
        let slide = Slide::new(&skin, &mesh.positions, &stop).unwrap();
        let mut points = mesh.positions.clone();
        let placement = if seed >= 80 {
            let cancelled = AtomicBool::new(true);
            assert!(slide.clearance(&mut points, 0.002, &cancelled).is_err());
            assert!(
                slide
                    .apply(&skin, &mesh, &mut points, &Default::default(), &cancelled)
                    .is_err()
            );
            assert_eq!(points, mesh.positions);
            ad_project::edit::Placement {
                translation_mm: [18., 0., if seed < 83 { 1. } else { 0. }],
                ..Default::default()
            }
        } else if seed >= 64 {
            ad_project::edit::Placement {
                translation_mm: [
                    0.,
                    0.,
                    [
                        0.,
                        8.999999999999998,
                        9.,
                        9.000000000000002,
                        18.,
                        27.,
                        108.,
                        -132.,
                    ][seed % 8],
                ],
                factors: if seed >= 72 {
                    [1.01, 0.99, 1.04]
                } else {
                    [1.; 3]
                },
                ..Default::default()
            }
        } else {
            ad_project::edit::Placement {
                translation_mm: [seed as f64 - 32., 12., -3.],
                degrees: [-1., 2., seed as f64 / 3.],
                ..Default::default()
            }
        };
        let mut save = |values: &[DVec3]| {
            for p in values {
                assert!(p.is_finite());
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        };
        let distance = if seed >= 83 {
            0.0
        } else {
            (seed as f64 - 32.) * 0.0002
        };
        slide.clearance(&mut points, distance, &stop).unwrap();
        save(&points);
        crossed += skin.crossed_faces_at(&mesh, &points, &stop).unwrap().len();
        slide
            .apply(&skin, &mesh, &mut points, &placement, &stop)
            .unwrap();
        if seed >= 83 {
            assert!(points.iter().any(|point| point.z > 0.00155));
        }
        save(&points);
    }
    assert!(crossed > 0);
    println!(
        "placements=86 crossed before moves={crossed} coordinates={}",
        bytes.len() / 8
    );
    bytes
}

pub(super) fn distances() -> Vec<u8> {
    let stop = AtomicBool::new(false);
    let mut bytes = vec![];
    for seed in 0..14 {
        let mut mesh = grid(4 + seed, 0.008 + 0.001 * seed as f64, |x, y| {
            ((x + 1) as f64 * (y + seed) as f64 * 0.003).sin() * 0.06
        });
        if seed % 3 == 0 {
            for corner in &mut mesh.corners {
                corner.normal = -Vec3::Z;
            }
        }
        let packet = proximity::texture(&mesh, &stop).unwrap();
        assert!(packet[28..].iter().any(|&v| v > 0 && v < 128));
        assert!(packet[28..].iter().any(|&v| v > 128 && v < 255));
        bytes.extend(packet);
        assert!(proximity::texture(&mesh, &AtomicBool::new(true)).is_err());
    }
    println!("distance textures=14 bytes={}", bytes.len());

    // Cross both the 256-face batch boundary and the pitch threshold.
    // The last case requires several increases to stay below the voxel cap.
    let before = bytes.len();
    for (count, span, slope) in [
        (255, 1.567999, 0.),
        (256, 1.568, 0.),
        (257, 1.568001, 0.),
        (288, 2.5, 2.5),
    ] {
        let mut mesh = grid(13, span / 12., |x, _| slope * (x as f64 / 12.));
        mesh.faces.truncate(count);
        mesh.corners.truncate(3 * count);
        let packet = proximity::texture(&mesh, &stop).unwrap();
        assert!(packet.len() <= 28 + 1_800_000);
        if slope > 0. {
            let pitch = f32::from_le_bytes(packet[12..16].try_into().unwrap());
            assert!(pitch > (span / 224.) as f32);
        }
        bytes.extend(packet);
    }
    let mut tiny = grid(2, 0.01, |_, _| 0.);
    tiny.faces.clear();
    tiny.corners.clear();
    let empty = proximity::texture(&tiny, &stop).unwrap();
    assert!(empty[28..].iter().all(|&v| v == 255));
    bytes.extend(empty);
    for p in &mut tiny.positions {
        *p *= 0.99;
    }
    let err = proximity::texture(&tiny, &stop).unwrap_err();
    assert_eq!(err.detail, "Invalid body bounds.");
    println!(
        "distance limits=5 rejected=1 bytes={}",
        bytes.len() - before
    );
    bytes
}

pub(super) fn motion_clearance(profile: &Profile, clip: &ad_interchange::Clip) -> Vec<u8> {
    let stop = AtomicBool::new(false);
    let mut bytes = vec![];
    let mut changed = 0;
    let mesh = &profile.body;
    for seed in 0..12 {
        let scale = 0.968 + 0.004 * f64::from(seed);
        let mut points: Vec<_> = mesh
            .positions
            .iter()
            .map(|&v| v * DVec3::new(scale, 1., scale) + DVec3::X * (0.001 * f64::from(seed)))
            .collect();
        let prev = points.clone();
        protect_motion(profile, mesh, &mut points, clip, &stop).unwrap();
        changed += usize::from(points != prev);
        for p in points {
            assert!(p.is_finite());
            for v in p.to_array() {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    assert!(changed > 0);
    println!(
        "motion clearance=12 changed={changed} coordinates={}",
        bytes.len() / 8
    );
    bytes
}

// A single obstacle spans every crossing triangle. Exactly 2048 pairs
// at n=33 exercise a final empty batch, n=32 fills one projection batch,
// and n=34 spans both limits. Wide caps stay outside patch relief.
fn pressure_projection(bytes: &mut Vec<u8>) {
    let stop = AtomicBool::new(false);
    let mut body = grid(2, 1., |_, _| 0.);
    body.faces.truncate(1);
    body.corners.truncate(3);
    let skin = Surface::build(&body, &stop).unwrap();
    let mut moved = 0;
    for n in [3, 32, 33, 34] {
        let pitch = if n == 3 { 0.1 } else { 0.004 };
        let mut mesh = grid(
            n,
            pitch,
            |x, y| {
                if (x + y) % 2 == 0 { -0.0007 } else { 0.0006 }
            },
        );
        for p in &mut mesh.positions {
            *p -= DVec3::new(0.2, 0.2, 0.);
        }
        let mut scan = skin.track_crossings(&mesh);
        let hits = scan(&mesh.positions, &stop).unwrap().len();
        assert_eq!(hits, mesh.faces.len());
        let mut points = mesh.positions.clone();
        let relieve = |p: &mut [DVec3], cancel| {
            strain::contact::relieve(
                &body,
                &skin,
                &mesh,
                p,
                strain::Stage::Final,
                &AtomicBool::new(cancel),
            )
        };
        assert!(relieve(&mut points, true).is_err());
        assert_eq!(points, mesh.positions);
        relieve(&mut points, false).unwrap();
        let remaining = scan(&points, &stop).unwrap().len();
        if n == 3 {
            assert_eq!(points, mesh.positions);
        } else {
            assert!(remaining < hits);
            moved += points
                .iter()
                .zip(&mesh.positions)
                .filter(|(p, q)| p != q)
                .count();
        }
        bytes.extend_from_slice(&remaining.to_le_bytes());
        for v in points {
            assert!(v.is_finite());
            for value in v.to_array() {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    assert!(moved > 2048);
    println!("pressure projection moved={moved} caps=1 cancelled=4");
}

fn pressure_cases(bytes: &mut Vec<u8>) {
    let stop = AtomicBool::new(false);
    let body = grid(5, 0.1, |_, _| 0.);
    let skin = Surface::build(&body, &stop).unwrap();
    let mut counts = [0; 3];
    let mut depths = [0; 3];
    for n in [3, 32, 33, 34, 65] {
        let mesh = grid(n, 0.004, |_, _| -0.001);
        let last = mesh.positions.len() - 1;
        for variant in 0..11 {
            let mut trial = mesh.positions.clone();
            let moved = trial.last_mut().unwrap();
            match variant {
                0 => {}
                1 => moved.z = -0.00101,
                2 => moved.z = -0.00101001,
                3 => moved.z = -0.0001,
                4 => moved.x += 0.004 * 0.35,
                5 => moved.x += 0.004 * 0.37,
                6 => *moved = mesh.positions[last - 1],
                7 => trial.iter_mut().for_each(|p| p.z -= 0.000009),
                8 => trial.iter_mut().for_each(|p| p.z -= 0.000011),
                9 => trial.iter_mut().for_each(|p| p.x += 0.5),
                _ => {}
            }
            let check = strain::contact::safe(
                &skin,
                &mesh,
                &mesh.positions,
                &trial,
                &AtomicBool::new(variant == 10),
            );
            let mark = match check {
                Ok(true) => 0u8,
                Ok(false) => 1,
                Err(_) if variant == 10 => 2,
                Err(error) => panic!("pressure {n}/{variant}: {error}"),
            };
            assert_eq!(mark == 2, variant == 10);
            counts[mark as usize] += 1;
            bytes.push(mark);
            let accepted = panel::check_depth(
                &skin,
                &mesh.positions,
                &trial,
                &AtomicBool::new(variant == 10),
            );
            let score = match accepted {
                Ok(true) => 0u8,
                Ok(false) => 1,
                Err(_) if variant == 10 => 2,
                Err(error) => panic!("depth {n}/{variant}: {error}"),
            };
            assert_eq!(score == 2, variant == 10);
            depths[score as usize] += 1;
            bytes.push(score);
        }
    }
    assert!(counts.iter().all(|&count| count > 0));
    assert!(depths.iter().all(|&count| count > 0));
    println!("pressure checks accepted/rejected/cancelled={counts:?} depth={depths:?}");
}

// Include both sides of the former 512-pair staging boundary and a
// complete BVH page plus one. Disconnected triangles make every expected
// contact independent of broad-phase traversal order.
fn trim_cases(bytes: &mut Vec<u8>) {
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let mut accepted = 0;
    for count in [1, 511, 512, 513, 2049] {
        let mut mesh = grid(2, 1., |_, _| 0.);
        mesh.faces.clear();
        mesh.positions.clear();
        let mut folded = Vec::new();
        for i in 0..count {
            let origin = DVec3::X * (i as f64 * 4.);
            let base = mesh.positions.len() as u32;
            let flat = [origin, origin + DVec3::X, origin + DVec3::Y];
            let pivot = origin + DVec3::X * 0.25;
            let edge = [pivot - DVec3::Z, pivot + DVec3::Z, pivot + DVec3::Y];
            mesh.positions.extend(flat);
            mesh.positions.extend(edge.map(|p| p + 2. * DVec3::Z));
            folded.extend(flat);
            folded.extend(edge);
            for j in [base, base + 3] {
                mesh.faces.push(Face {
                    vertices: [j, j + 1, j + 2].map(VertexId),
                    slot: 0,
                });
            }
        }
        mesh.corners
            .resize(mesh.faces.len() * 3, mesh.corners[0].clone());
        mesh.skin.offsets.resize(mesh.positions.len() + 1, 0);
        let mut locked = vec![false; folded.len()];
        for i in (0..locked.len()).step_by(6) {
            locked[i] = true;
        }
        for removed in [false, true] {
            if removed {
                std::mem::swap(&mut mesh.positions, &mut folded);
            }
            for fixed in [None, Some(&[][..]), Some(&locked[..])] {
                let mut trial = folded.clone();
                assert!(checked_trim(&mesh, &mut trial, fixed, &cancel).is_err());
                assert_eq!(trial, folded);
                let result = checked_trim(&mesh, &mut trial, fixed, &stop).unwrap();
                if let Some(guard) = result.as_ref() {
                    assert_eq!(guard.initial(), if removed { count } else { 0 });
                    accepted += 1;
                }
                if removed && fixed.is_some() {
                    assert!(result.is_some());
                    assert_eq!(trial, folded);
                } else if fixed == Some(&locked[..]) {
                    assert!(result.is_some());
                    assert_eq!(trial, mesh.positions);
                }
                bytes.push(result.is_some().into());
                for p in trial {
                    assert!(p.is_finite());
                    for v in p.to_array() {
                        bytes.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
    }
    assert_eq!(accepted, 30);

    // Every pass still leaves a fold in the reversed half. Compare the
    // last attempted pose even when the caller must discard its guard.
    let mesh = grid(64, 0.008, |_, _| 0.);
    let mut trial = mesh.positions.clone();
    for p in &mut trial {
        if p.x > 0. {
            p.x = -p.x + 0.001;
            p.z = 0.1 * (p.x + 0.2);
        }
    }
    assert!(
        checked_trim(&mesh, &mut trial, None, &stop)
            .unwrap()
            .is_none()
    );
    for p in trial {
        assert!(p.is_finite());
        for v in p.to_array() {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    println!("trim accepted={accepted}/31, 30 cancellations");
}

fn repair_cases(bytes: &mut Vec<u8>) {
    let body = grid(5, 0.1, |_, _| 0.);
    let mut selected = [0; 4];
    let mut cancelled = 0;
    for n in [5, 9, 33, 65] {
        let mesh = grid(n, 0.005, |_, _| 0.003);
        let locked = vec![false; n * n];
        let target = Target {
            cut: Some(pattern::Cut::Exact),
            torso: None,
            locked: &locked,
            gap: 0.002,
            pull: 0.5,
        };
        for depth in [0.002, -0.0002, -0.0008, -0.005] {
            let mut full = mesh.positions.clone();
            for p in &mut full {
                if p.x > 0.0 {
                    p.z = depth;
                }
            }
            let mut trial = full.clone();
            let clean = repair_case(
                &body,
                &mesh,
                &full,
                &mut trial,
                &target,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(clean);
            let factor = [1., 0.88, 0.7, 0.]
                .iter()
                .position(|&k| {
                    let tip = trial.last().unwrap().z;
                    (tip - (0.003 + (depth - 0.003) * k)).abs() < 1e-14
                })
                .expect("unexpected repair");
            selected[factor] += 1;
            for p in trial {
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            let mut interrupted = full.clone();
            let error = repair_case(
                &body,
                &mesh,
                &full,
                &mut interrupted,
                &target,
                &AtomicBool::new(true),
            );
            assert!(matches!(error, Err(ad_geometry::Failure::Cancelled)));
            assert_eq!(interrupted, full);
            cancelled += 1;
        }
    }
    assert!(selected.iter().all(|&count| count > 0));
    println!("repair full/88%/70%/original={selected:?} cancelled={cancelled}");
}

// Compare the actual serial crossing pass on either side of a 128-face
// boundary. Only fully sampled triangles contribute, but the field is
// shared between faces and consecutive batches.
fn span_cases(bytes: &mut Vec<u8>, profile: &mut Profile) {
    let stop = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let body = std::mem::replace(&mut profile.body, grid(7, 0.11, |_, _| 0.));
    let skin = Surface::build(&profile.body, &stop).unwrap();
    let mut accepted = 0;
    let mut resolved = 0;
    for limit in [1, 127, 128, 129, 255, 256, 257, 511] {
        let mut mesh = grid(
            17,
            0.008,
            |x, y| {
                if (x + y) % 2 == 0 { -0.003 } else { 0.001 }
            },
        );
        mesh.faces.truncate(limit);
        mesh.corners.truncate(3 * limit);
        for p in &mut mesh.positions {
            p.x += 0.0007;
            p.y -= 0.0004;
        }
        let (rows, _) = grid_case(&mesh.positions, 0.023);
        let count = rows.iter().flatten().map(|r| r.0).max().unwrap() + 1;
        let mut samples = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            let mut s = Sample {
                index,
                strength: 1.,
                nodes: Default::default(),
            };
            for (dst, (id, w)) in s.nodes.iter_mut().zip(row) {
                dst.0 = id;
                dst.1 = w;
            }
            samples.push(s);
        }
        let mut points = mesh.positions.clone();
        let initial = skin.crossed_faces_at(&mesh, &points, &stop).unwrap().len();
        assert_eq!(initial, limit);
        for scale in [0.008, 0.009, 0.013, 0.015, 0.018] {
            let mut trial = mesh.positions.clone();
            assert!(refine_accessory(profile, &mesh, &mut trial, scale, &cancel).is_err());
            assert_eq!(trial, mesh.positions);
            refine_accessory(profile, &mesh, &mut trial, scale, &stop).unwrap();
            let after = skin.crossed_faces_at(&mesh, &trial, &stop).unwrap().len();
            if trial != mesh.positions {
                assert!(after < initial);
                accepted += 1;
            }
            for (p, start) in trial.iter().zip(&mesh.positions) {
                assert!(p.distance(*start) <= scale * 0.68 + 1e-14);
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        if limit == 1 {
            // The fit can improve before clipping and still fail the strict
            // post-clamp scan. In that case the caller retains its pose.
            let mut deep = mesh.positions.clone();
            for p in &mut deep {
                if p.z < 0. {
                    p.z = -0.02;
                }
            }
            let original = deep.clone();
            refine_accessory(profile, &mesh, &mut deep, 0.008, &stop).unwrap();
            assert_eq!(deep, original);
        }
        let mut field = vec![DVec3::ZERO; count];
        if limit == 511 {
            // Enough long faces to use the parallel sampler. The last window
            // may be empty after selection, even with one more input face.
            let mut pages = mesh.clone();
            let (long, short) = (0, 4);
            for (n, tail) in [(32767, short), (32768, long), (32769, short), (32769, long)] {
                pages.faces.resize(n, mesh.faces[short].clone());
                pages.faces[..2048].fill(mesh.faces[long].clone());
                pages.faces[n - 1] = mesh.faces[tail].clone();
                pages.corners.resize(3 * n, pages.corners[0].clone());
                let mut trial = mesh.positions.clone();
                trial[1].x += 0.02;
                field.fill(DVec3::ZERO);
                assert!(
                    guard_spans(&pages, &mut trial, &skin, &samples, &mut field, &cancel).is_err()
                );
                guard_spans(&pages, &mut trial, &skin, &samples, &mut field, &stop).unwrap();
                assert!(field.iter().any(|d| *d != DVec3::ZERO));
                for p in trial.iter().chain(&field) {
                    for v in p.to_array() {
                        bytes.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
        assert!(crossing_case(&mesh, &mut points, &skin, &samples, &mut field, &cancel).is_err());
        assert_eq!(points, mesh.positions);
        for pass in 0..3 {
            if pass == 1 {
                samples.retain(|s| s.index % 11 != 0);
            }
            if pass == 2 {
                samples.clear();
            }
            points.copy_from_slice(&mesh.positions);
            crossing_case(&mesh, &mut points, &skin, &samples, &mut field, &stop).unwrap();
            let after = skin.crossed_faces_at(&mesh, &points, &stop).unwrap().len();
            assert!(after <= initial);
            if pass == 2 {
                assert_eq!(points, mesh.positions);
            }
            resolved += initial - after;
            bytes.extend_from_slice(&after.to_le_bytes());
            for p in points.iter().chain(&field) {
                for v in p.to_array() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    profile.body = body;
    assert!(resolved > 0 && accepted > 0);
    println!(
        "crossing cases=24 resolved={resolved} cancelled=8 accessories=40 accepted={accepted} pages=4"
    );
}

pub(super) fn contours(mut profile: Profile) -> Vec<u8> {
    use pattern::Cut;
    let stop = AtomicBool::new(false);
    profile.body = grid(13, 0.1, |x, y| {
        -0.0007 * ((x as f64 - 6.).powi(2) + (y as f64 - 6.).powi(2))
    });
    for (name, x, y) in [
        ("upperarm_l", -0.21, 0.26),
        ("upperarm_r", 0.21, 0.26),
        ("calf_l", -0.12, -0.19),
        ("calf_r", 0.12, -0.18),
        ("thigh_l", -0.1, 0.12),
    ] {
        let bind = glam::DMat4::from_translation(DVec3::new(x, y, 0.));
        profile.rig.0.push(ad_domain::Bone {
            name: name.into(),
            parent: None,
            bind,
            inverse_bind: bind.inverse(),
        });
    }
    let mut bytes = vec![];
    let mut smoothed = 0;
    let torso: Vec<_> = profile
        .body
        .positions
        .iter()
        .map(|p| p.x.abs() < 0.45)
        .collect();
    // Cross both the 512-query and 1,024-vertex cancellation boundaries
    // for every cut, including held and resampled grids.
    for seed in 0..49 {
        let n = if seed < 42 { 6 + seed % 9 } else { 33 };
        let mut mesh = grid(n, 0.016, |x, y| 0.0008 * ((x + 2 * y) % 4) as f64);
        for p in &mut mesh.positions {
            p.x += if seed % 2 == 0 { 0.25 } else { -0.25 };
            p.y += if seed % 7 == 1 { -0.18 } else { 0.18 };
        }
        let mut points = mesh.positions.clone();
        for (i, p) in points.iter_mut().enumerate() {
            if i % 11 == seed % 11 {
                p.z += 0.048;
            }
            p.z -= 0.008;
        }
        let mut sleeve = points.clone();
        regularize_sleeves(0., 1.2, &mesh, &mut sleeve, &stop).unwrap();
        smoothed += usize::from(sleeve != points);
        let locked: Vec<_> = (0..points.len()).map(|i| i % 13 == 0).collect();
        let target = Target {
            cut: Some(
                [
                    Cut::Sleeves,
                    Cut::Legs,
                    Cut::Upper,
                    Cut::Placed,
                    Cut::Skirt,
                    Cut::Exact,
                    Cut::Outfit,
                ][seed % 7],
            ),
            gap: 0.002 + 0.001 * (seed % 5) as f64,
            pull: (seed % 4) as f64 / 3.,
            locked: if seed % 7 == 5 { &locked } else { &[] },
            torso: (seed % 7 == 6).then_some(torso.as_slice()),
        };
        conform(&profile, &mesh, &mut points, target, &stop).unwrap();
        for p in sleeve.iter().chain(&points) {
            assert!(p.is_finite());
            for v in p.to_array() {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    assert!(smoothed > 0);
    println!(
        "contours=49 smoothed={smoothed} coordinates={}",
        bytes.len() / 8
    );
    span_cases(&mut bytes, &mut profile);
    pressure_cases(&mut bytes);
    pressure_projection(&mut bytes);
    repair_cases(&mut bytes);
    trim_cases(&mut bytes);
    bytes.extend(bind_arms(&mut profile));
    bytes.extend(grading_cases::compare(&mut profile));
    bytes
}

fn bind_arms(profile: &mut Profile) -> Vec<u8> {
    use ad_domain::{Bone, BoneId, Influence};
    use glam::{DMat4, DQuat};
    profile.rig.0.clear();
    for (name, x, parent) in [
        ("root", 0., None),
        ("upperarm_l", -0.15, Some(0)),
        ("lowerarm_l", -0.3, Some(1)),
        ("hand_l", -0.42, Some(2)),
        ("upperarm_r", 0.15, Some(0)),
        ("lowerarm_r", 0.3, Some(4)),
        ("hand_r", 0.42, Some(5)),
    ] {
        let bind = DMat4::from_translation(DVec3::new(x, 0., 0.));
        profile.rig.0.push(Bone {
            name: name.into(),
            parent: parent.map(BoneId),
            bind,
            inverse_bind: bind.inverse(),
        });
    }
    let stop = AtomicBool::new(false);
    let mut bytes = vec![];
    for seed in 0..16 {
        let n = 13 + seed * 2;
        let pitch = 0.95 / (n - 1) as f64;
        let mut mesh = grid(n, pitch, |x, y| 0.0007 * ((x + y) % 4) as f64);
        mesh.skin.bones = 7;
        mesh.skin.offsets = (0..=mesh.positions.len() as u32).map(|i| i * 2).collect();
        for p in &mesh.positions {
            let bone = 1
                + u32::from(p.x > 0.) * 3
                + u32::from(p.x.abs() > 0.25)
                + u32::from(p.x.abs() > 0.4);
            mesh.skin.influences.extend([
                Influence {
                    bone: BoneId(0),
                    weight: 0.25,
                },
                Influence {
                    bone: BoneId(bone),
                    weight: 0.75,
                },
            ]);
        }
        profile.body = mesh;
        let angle = (seed as f64 + 1.) * 0.01;
        let rotations = [
            DQuat::from_rotation_z(angle),
            DQuat::from_rotation_y(angle),
            DQuat::from_rotation_z(-angle),
            DQuat::from_rotation_x(-angle),
        ]
        .map(|q| q.to_array());
        let initial: Vec<_> = profile
            .body
            .positions
            .iter()
            .map(|p| *p + DVec3::Z * 0.008)
            .collect();
        let mut points = initial.clone();
        assert!(
            bind_pose::restore(profile, &mut points, rotations, &AtomicBool::new(true)).is_err()
        );
        assert!(bind_pose::restore(profile, &mut points, [[0.; 4]; 4], &stop).is_err());
        bind_pose::restore(profile, &mut points, [DQuat::IDENTITY.to_array(); 4], &stop).unwrap();
        assert_eq!(points, initial);
        bind_pose::restore(profile, &mut points, rotations, &stop).unwrap();
        assert_ne!(points, initial);
        for p in points {
            assert!(p.is_finite());
            for v in p.to_array() {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    println!(
        "arm poses=16 cancelled=16 invalid=16 coordinates={}",
        bytes.len() / 8
    );
    bytes
}

// Compare the actual sampled IDs, including candidates that have no
// effect on the final panel shape or are lost in a rejected correction.
fn support_cases(out: &mut Vec<u8>) {
    let stop = AtomicBool::new(false);
    let skin = grid(7, 0.05, |_, _| 0.);
    let surface = Surface::build(&skin, &stop).unwrap();
    let mut total = 0;
    for (support, pitch) in [(panel::Support::Hand, 0.006), (panel::Support::Foot, 0.025)] {
        let w: f64 = pitch * 0.17;
        for seed in 0..32 {
            let n = [127, 128, 129, 256, 511, 1024, 1025, 2049][seed % 8];
            let mut points = Vec::with_capacity(n);
            for i in 0..n {
                let x = w * ((i * 19 + seed) % 97) as f64 - 47. * w;
                let y = w * ((i * 11 + seed) % 79) as f64 - 38. * w;
                let z = w * ((i + seed) % 25) as f64 - 12. * w;
                let point = match i % 16 {
                    0 => DVec3::new(-0., 0., 0.),
                    1 => DVec3::ZERO,
                    2 if i >= 128 => points[i - 128],
                    3 => DVec3::new(x.next_down(), y, z),
                    4 => DVec3::new(x.next_up(), y, z),
                    _ => DVec3::new(x, y, z),
                };
                points.push(point);
            }
            let ids = panel::check_support(&surface, &points, support, &stop).unwrap();
            assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(ids.len() > 1 && ids.len() < n);
            total += ids.len();
            out.extend_from_slice(&ids.len().to_le_bytes());
            for id in ids {
                out.extend_from_slice(&id.to_le_bytes());
            }
        }
    }
    println!("panel support cases=64 ordered ids={total}");
}
