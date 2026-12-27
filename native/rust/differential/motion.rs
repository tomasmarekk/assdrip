//! Full transfer comparison for Test-Motion.ps1. Synthetic geometry only.
use glam::{DMat4, DVec3};
use std::{collections::BTreeMap, hint::black_box, sync::atomic::AtomicBool, time::Instant};

#[derive(Default)]
struct Mesh {
    points: Vec<DVec3>,
    faces: Vec<[u32; 3]>,
    influences: usize,
}

impl Mesh {
    fn grid(n: u32, mut point: impl FnMut(f64, f64) -> DVec3) -> Self {
        let mut mesh = Self::default();
        for y in 0..n {
            for x in 0..n {
                let t = |a| f64::from(a) / f64::from(n - 1);
                mesh.points.push(point(t(x), t(y)));
                if x > 0 && y > 0 {
                    let i = y * n + x;
                    mesh.faces
                        .extend([[i - n - 1, i - n, i], [i - n - 1, i, i - 1]]);
                }
            }
        }
        mesh
    }

    fn panel(&mut self, z: f64, scale: f64) {
        let i = self.points.len() as u32;
        self.points.extend([
            DVec3::new(-scale, -scale, z),
            DVec3::new(scale, -scale, z),
            DVec3::new(0.0, scale, z),
        ]);
        self.faces.push([i, i + 1, i + 2]);
    }
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Manual,
    Registered,
    Trousers,
    Automatic,
    AutomaticTrousers,
    Sleeves,
    AutomaticSleeves,
}

struct Case {
    body: Mesh,
    cloth: Mesh,
    limit: usize,
    distance: f64,
    mode: Mode,
    pins: Vec<(usize, u32)>,
    links: Vec<(usize, usize)>,
    cancelled: bool,
    hip: f64,
    arms: Option<(f64, f64)>,
    names: Option<Vec<&'static str>>,
}

fn fixture(n: u32, phase: f64, mode: Mode) -> Case {
    let curve = |x: f64, y: f64| 0.006 * (x * 5.0 + phase).sin() * (y * 17.0).cos();
    let mut body = Mesh::grid(9, |u, v| {
        let x = 0.52 * u - 0.26;
        let y = 0.52 * v - 0.26;
        DVec3::new(x, y, curve(x, y))
    });
    body.influences = 4;
    let cloth = Mesh::grid(n, |u, v| {
        let x = 0.14 * u - 0.07 + 0.004 * phase.cos();
        let y = 0.18 * v - 0.18 + 0.004 * phase.sin();
        DVec3::new(x, y, curve(x, y) + 0.006 + 0.012 * u)
    });
    Case {
        body,
        cloth,
        limit: 6,
        distance: 0.08,
        mode,
        pins: vec![],
        links: vec![],
        cancelled: false,
        hip: 0.1,
        arms: None,
        names: None,
    }
}

// Instantiate both versions from the same source data. The reference and
// candidate types intentionally belong to different Rust crates.
macro_rules! adapter {
    ($name:ident, $domain:ident, $geometry:ident, $motion:ident) => {
        mod $name {
            use super::*;
            use $domain::{Bone, BoneId, Face, Influence, Skeleton, Skin, VertexId};
            use $motion::{Options, Registration, Weights};

            pub(super) fn convert(mesh: &Mesh, arms: bool) -> $domain::Mesh {
                let mut skin = Skin {
                    bones: if arms { 8 } else { 128 },
                    offsets: vec![0],
                    influences: Vec::new(),
                };
                for i in 0..mesh.points.len() {
                    for j in 0..mesh.influences {
                        skin.influences.push(Influence {
                            bone: BoneId(if arms {
                                // The first four corners are ribs. Each half of
                                // the upper sheet has its own three arm joints.
                                if i < 4 {
                                    [0, 7][j]
                                } else {
                                    1 + 3 * ((i - 4) / 4) as u32 + ((i + j) % 3) as u32
                                }
                            } else {
                                ((i * 13 + j) % 128) as u32
                            }),
                            weight: 1.0 / mesh.influences as f32,
                        });
                    }
                    skin.offsets.push(skin.influences.len() as u32);
                }
                $domain::Mesh {
                    positions: mesh.points.clone(),
                    faces: mesh
                        .faces
                        .iter()
                        .map(|verts| Face {
                            vertices: verts.map(VertexId),
                            slot: 0,
                        })
                        .collect(),
                    corners: vec![
                        $domain::Corner {
                            normal: glam::Vec3::Z,
                            tangent: glam::Vec3::X,
                            sign: 1.0,
                            uv: [glam::Vec2::ZERO; 4],
                        };
                        mesh.faces.len() * 3
                    ],
                    uv_sets: 0,
                    slots: 1,
                    skin,
                }
            }

            pub fn prepare(case: &Case) -> impl Fn() -> $geometry::Result<$motion::Transfer> + '_ {
                let cloth = convert(&case.cloth, false);
                let body = convert(&case.body, case.arms.is_some());
                let pinned: BTreeMap<_, Weights> = case
                    .pins
                    .iter()
                    .map(|&(i, b)| (i, [(BoneId(b), 1.)].into()))
                    .collect();
                let stop = AtomicBool::new(case.cancelled);
                let joints = match case.arms {
                    Some((shoulder, elbow)) => vec![
                        ("spine_04", 0., 0.70, 0.),
                        ("UpperArm_L", shoulder, 0.825, 0.02),
                        ("lowerarm_l", elbow, 0.72, 0.02),
                        ("hand_l", 0.20, 0.52, 0.02),
                        ("upperarm_r", -shoulder, 0.825, 0.02),
                        ("lowerarm_r", -elbow, 0.72, 0.02),
                        ("hand_r", -0.20, 0.52, 0.02),
                        ("neck_01", 0., 0.86, 0.02),
                    ],
                    None => vec![
                        ("THIGH_L", -case.hip, 0., 0.),
                        ("thigh_r", case.hip, 0., 0.),
                        ("calf_l", -case.hip, -0.4, 0.),
                        ("calf_r", case.hip, -0.4, 0.),
                    ],
                };
                let mut rig = Skeleton(
                    joints
                        .into_iter()
                        .map(|(name, x, y, z)| {
                            let bind = DMat4::from_translation(DVec3::new(x, y, z));
                            Bone {
                                name: name.into(),
                                bind,
                                inverse_bind: bind.inverse(),
                                parent: None,
                            }
                        })
                        .collect(),
                );
                if let Some(names) = &case.names {
                    assert_eq!(names.len(), rig.0.len());
                    for (joint, name) in rig.0.iter_mut().zip(names) {
                        joint.name = (*name).to_owned();
                    }
                }
                move || {
                    let options = Options {
                        lining: &case.links,
                        limit: case.limit,
                        distance_m: case.distance,
                        pinned: &pinned,
                    };
                    match case.mode {
                        Mode::Manual => $motion::transfer(&body, &cloth, options, &stop),
                        Mode::Registered => {
                            $motion::transfer_registered(&body, &cloth, options, &stop)
                        }
                        Mode::Trousers => {
                            $motion::transfer_trousers(&body, &rig, &cloth, options, &stop)
                        }
                        Mode::Sleeves => {
                            $motion::transfer_sleeves(&body, &rig, &cloth, options, &stop)
                        }
                        Mode::AutomaticSleeves => $motion::transfer_automatic(
                            &body,
                            &cloth,
                            options,
                            Registration::Sleeves(&rig),
                            &stop,
                        ),
                        Mode::Automatic => $motion::transfer_automatic(
                            &body,
                            &cloth,
                            options,
                            Registration::Aligned,
                            &stop,
                        ),
                        Mode::AutomaticTrousers => $motion::transfer_automatic(
                            &body,
                            &cloth,
                            options,
                            Registration::Trousers(&rig),
                            &stop,
                        ),
                    }
                }
            }
        }
    };
}

adapter!(reference, ad_domain, ad_geometry, ad_motion);
adapter!(candidate, new_domain, new_geometry, new_motion);

fn compare(case: &Case) -> Result<new_motion::Transfer, String> {
    let a = reference::prepare(case)();
    let b = candidate::prepare(case)();
    let (a, b) = match (a, b) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(a), Err(b)) => {
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
            return Err(format!("{a:?}"));
        }
        (Err(e), _) => panic!("candidate accepted a rejected input {e:?}"),
        (_, Err(e)) => panic!("candidate rejected an accepted input {e:?}"),
    };
    check_transfer(&a, &b);
    Ok(b)
}

fn check_transfer(a: &ad_motion::Transfer, b: &new_motion::Transfer) {
    assert_eq!(a.skin.bones, b.skin.bones);
    assert_eq!(a.skin.offsets, b.skin.offsets);
    assert_eq!(a.skin.influences.len(), b.skin.influences.len());
    for (x, y) in a.skin.influences.iter().zip(&b.skin.influences) {
        assert_eq!(
            (x.bone.0, x.weight.to_bits()),
            (y.bone.0, y.weight.to_bits())
        );
    }
    assert_eq!(a.samples.len(), b.samples.len());
    let bits = |v: DVec3| v.to_array().map(f64::to_bits);
    for (x, y) in a.samples.iter().zip(&b.samples) {
        assert_eq!(x.face.0, y.face.0);
        assert_eq!(x.ambiguous, y.ambiguous);
        assert_eq!(x.distance.to_bits(), y.distance.to_bits());
        assert_eq!(bits(x.normal), bits(y.normal));
        assert_eq!(bits(x.point), bits(y.point));
        assert_eq!(bits(x.bary), bits(y.bary));
    }
    assert_eq!(a.extended, b.extended);
    assert_eq!(a.linked, b.linked);
    assert_eq!(a.interpolated, b.interpolated);
    assert_eq!(a.loss.len(), b.loss.len());
    for ((i, x), (j, y)) in a.loss.iter().zip(&b.loss) {
        assert_eq!((i, x.to_bits()), (j, y.to_bits()));
    }
}

// Move the entire garment out of the trusted sampling range. With a
// different fixed perimeter on each panel, every interior row exercises
// the same sparse matrix for multiple RHS vectors, including repeated
// contributions from the same bone.
fn harmonic_case(n: u32, panels: u32) -> Case {
    let mut c = fixture(n, 0.1, Mode::Manual);
    c.distance = 0.001;
    c.cloth = Mesh::default();
    for k in 0..panels {
        let panel = Mesh::grid(n, |x, y| {
            DVec3::new(x * 0.1, y * 0.1, 0.12 + 0.002 * f64::from(k))
        });
        let base = c.cloth.points.len() as u32;
        c.cloth.points.extend(panel.points);
        c.cloth
            .faces
            .extend(panel.faces.into_iter().map(|f| f.map(|v| base + v)));
        for i in 0..(n * n) {
            let (x, y) = (i % n, i / n);
            if x == 0 || y == 0 || x == n - 1 || y == n - 1 {
                c.pins.push(((base + i) as usize, (k + (x + y) / 3) % 4));
            }
        }
    }
    c
}

fn scenarios() {
    for k in 0..128 {
        let mode = [
            Mode::Manual,
            Mode::Registered,
            Mode::Trousers,
            Mode::AutomaticTrousers,
            Mode::Automatic,
            Mode::Sleeves,
            Mode::Trousers,
            Mode::AutomaticTrousers,
        ][k % 8];
        let mut c = fixture(4 + (k % 16) as u32, k as f64, mode);
        c.limit = 1 + (k * 7 % 12);
        c.distance = [0.08, 0.028, 0.011, 0.07, 0.05][k % 5];
        if k % 9 == 0 {
            c.pins.push((0, 3));
        }
        if k % 11 == 0 {
            c.hip = 0.001;
        }
        if k % 7 == 0 {
            c.body.influences = 16;
        }
        if k % 8 == 1 {
            for face in &mut c.cloth.faces {
                face.swap(1, 2);
            }
        }
        compare(&c).unwrap();
    }
    println!("PASS 128 weighted grids including order, normals, barycentrics, skin and loss bits");

    // Each face contributes at least 64 distinct influences. The ordinary
    // 24 terms per point must grow, including a tail after two full pages.
    let mut wide = fixture(23, 0.3, Mode::Registered);
    wide.body.influences = 64;
    wide.pins = vec![(255, 0), (256, 1), (512, 2), (528, 3)];
    let all = compare(&wide).unwrap();
    assert_eq!(all.samples.len(), 529);
    assert!(all.interpolated.is_empty());
    assert_eq!(all.loss.len(), 525);
    // A garment page can mix protected points, unsupported points and
    // both kinds of inseam probe. Retry wide skin rows without probing
    // the same grid again or moving the pinned diagnostics.
    for mode in [Mode::Trousers, Mode::AutomaticTrousers] {
        wide.mode = mode;
        let result = compare(&wide).unwrap();
        assert_eq!(result.samples.len(), 529);
        assert!(result.interpolated.is_empty());
        assert_eq!(result.loss.len(), 525);
        wide.pins.push((511, 128));
        assert_eq!(compare(&wide).unwrap_err(), "InvalidInput");
        wide.pins.pop();
    }
    wide.mode = Mode::Registered;
    wide.pins.push((511, 128));
    assert_eq!(compare(&wide).unwrap_err(), "InvalidInput");
    for mode in [Mode::Automatic, Mode::Manual] {
        let mut c = fixture(4, 0.0, mode);
        for distance in [0.0, -0.02, f64::NAN, f64::INFINITY, 0.30001] {
            c.distance = distance;
            for cancelled in [false, true] {
                c.cancelled = cancelled;
                let _ = compare(&c);
            }
        }
    }
    println!("PASS wide skin pages, boundary pins and range/cancellation precedence");

    let mut count = 0;
    for (n, panels) in [(3, 73), (4, 17), (9, 7), (25, 3), (64, 1)] {
        let c = harmonic_case(n, panels);
        let out = compare(&c).unwrap();
        let free = c.cloth.points.len() - c.pins.len();
        assert_eq!(out.interpolated.len(), free);
        count += free;
    }
    println!("PASS harmonic interpolation of {count} unpinned points in 101 separate panels");

    // Mix pins and free neighbours across every row. Include disconnected
    // panels with consecutive, widely separated and alternating fixed points.
    for (n, panels, stride) in [(7, 11, 2), (17, 5, 3), (32, 2, 11)] {
        let mut c = harmonic_case(n, panels);
        c.pins.clear();
        for i in 0..n * n * panels {
            let (panel, x, y) = (i / (n * n), i % n, i / n % n);
            if (x + 3 * y + panel) % stride == 0 || (panel % 2 == 0 && x < 2) {
                c.pins.push((i as usize, (x + 2 * y + panel) % 4));
            }
        }
        let out = compare(&c).unwrap();
        assert_eq!(out.interpolated.len() + c.pins.len(), c.cloth.points.len());
    }
    println!("PASS interleaved anchors in 18 panels");

    let mut c = fixture(7, 0.0, Mode::Automatic);
    for p in &mut c.cloth.points {
        p.z = 0.15 + p.x;
    }
    c.distance = 0.04;
    let result = compare(&c).unwrap();
    assert!(!result.extended.is_empty() && !result.interpolated.is_empty());
    c.mode = Mode::Registered;
    assert!(compare(&c).unwrap_err().starts_with("Unassigned"));

    c.cloth = Mesh::default();
    c.cloth.panel(0.01, 0.09);
    c.cloth.panel(0.02, 0.03);
    c.links = vec![(3, 0)];
    c.pins = vec![(4, 2)];
    assert_eq!(compare(&c).unwrap().linked, [3, 5]);
    c.links.push((0, 3));
    assert_eq!(compare(&c).unwrap_err(), "InvalidInput");
    for i in 2..6 {
        c.cloth.panel(0.01 + i as f64 * 0.002, 0.03);
    }
    let mut accepted = 0;
    for a in 0..6 {
        for b in 0..6 {
            for d in 0..6 {
                c.links = vec![(3 * a + 1, 3 * b), (3 * d, 2)];
                if compare(&c).is_ok() {
                    accepted += 1;
                }
            }
        }
    }
    assert!(accepted > 0 && accepted < 216);
    println!("PASS 216 lining assignments including {accepted} successful transfers");
    // Two 289-point lining panels cross the 256-row page. Supply the
    // higher target first. The solver must follow component order, omit
    // both pinned interior points and process the final partial pages.
    let mut layered = fixture(17, 0., Mode::Registered);
    layered.cloth = Mesh::default();
    for k in 0..4 {
        let width = if k % 2 == 0 { 0.10 } else { 0.08 };
        let center = if k < 2 { -0.07 } else { 0.07 };
        let panel = Mesh::grid(17, |u, v| {
            DVec3::new(
                center + width * (u - 0.5),
                width * (v - 0.5),
                0.010 + (k % 2) as f64 * 0.004,
            )
        });
        let base = layered.cloth.points.len() as u32;
        layered.cloth.points.extend(panel.points);
        layered
            .cloth
            .faces
            .extend(panel.faces.into_iter().map(|f| f.map(|i| base + i)));
    }
    layered.links = vec![(3 * 289, 2 * 289), (289, 0)];
    layered.pins = vec![(289 + 144, 2), (3 * 289 + 144, 1)];
    let linked = compare(&layered).unwrap().linked;
    assert_eq!(linked.len(), 576);
    assert!(linked[..288].iter().all(|i| (289..578).contains(i)));
    assert!(linked[288..].iter().all(|i| (867..1156).contains(i)));
    assert!(layered.pins.iter().all(|(i, _)| !linked.contains(i)));
    println!("PASS two paged linings, 576 linked points and two pins");
    for vertex in [18, usize::MAX] {
        c.links = vec![(3, vertex)];
        assert_eq!(compare(&c).unwrap_err(), "InvalidInput");
    }
    c.links.clear();
    c.pins = vec![(0, 128)];
    assert_eq!(compare(&c).unwrap_err(), "InvalidInput");
    c.pins.clear();
    c.cancelled = true;
    assert_eq!(compare(&c).unwrap_err(), "Cancelled");

    c.cancelled = false;
    c.body = Mesh::grid(2, |x, y| DVec3::new(x - 0.5, y - 0.5, 0.0));
    c.body.influences = 4;
    c.cloth = Mesh::default();
    c.cloth.panel(0.01, 0.0004);
    for point in &mut c.cloth.points {
        point.x -= 0.501;
    }
    let patch = compare(&c).unwrap();
    assert!(patch.samples.iter().all(|hit| !hit.ambiguous));
    assert_eq!(patch.interpolated, [0, 1, 2]);

    // More than two patch pages, each with a wide set of influences.
    // Re-probing adjusted hits would lose every edge anchor.
    c.body.influences = 64;
    c.cloth = Mesh::grid(23, |u, v| {
        DVec3::new(-0.501 - 0.0004 * u, 0.4 * (v - 0.5), 0.01)
    });
    let patch = compare(&c).unwrap();
    assert_eq!(patch.interpolated.len(), 529);
    assert!(patch.samples.iter().all(|hit| !hit.ambiguous));

    // The last vertex alone sets the threshold. In particular a 513-point
    // island must not choose an independent band for its first 512 points.
    c.mode = Mode::Automatic;
    for n in [511u32, 512, 513, 1025] {
        c.cloth = Mesh::default();
        for i in 0..n {
            let z = if i + 1 == n {
                0.125
            } else if i % 2 == 0 {
                0.15
            } else {
                0.151
            };
            let x = f64::from(i / 2) / f64::from(n) - 0.25;
            c.cloth
                .points
                .push(DVec3::new(x, if i % 2 == 0 { 0.1 } else { -0.1 }, z));
            if i >= 2 {
                c.cloth.faces.push(if i % 2 == 0 {
                    [i - 2, i - 1, i]
                } else {
                    [i - 1, i - 2, i]
                });
            }
        }
        let result = compare(&c).unwrap();
        assert_eq!(result.extended.len(), (n / 2 + 1) as usize);
        assert!(result.extended.contains(&(n as usize - 1)));
        assert_eq!(
            result.extended.len() + result.interpolated.len(),
            n as usize
        );
    }
    println!("PASS wide retries and nearest band across 511/512/513/1025 contacts");
    // A patch and two unsupported islands share the same hit buffer.
    // Interleaving the vertex IDs forces both retries to use the garment
    // index, not the page index. Each island needs its own cutoff.
    c.body.influences = 4;
    c.cloth = Mesh::default();
    let panel = Mesh::grid(23, |u, v| DVec3::new(0.2 * u, 0.2 * v, 0.125));
    for point in panel.points {
        c.cloth.points.extend([
            point,
            DVec3::new(-0.501, point.y, 0.01 + 0.01 * point.x),
            DVec3::new(-point.x, -point.y, 0.27),
        ]);
    }
    for face in panel.faces {
        for lane in 0..3 {
            c.cloth.faces.push(face.map(|i| 3 * i + lane));
        }
    }
    let result = compare(&c).unwrap();
    assert_eq!(result.extended.len(), 2 * 529);
    assert!(result.extended.iter().all(|i| i % 3 != 1));
    assert!(result.samples.iter().all(|hit| !hit.ambiguous));
    println!("PASS interleaved edge probes and two independent 529-point bands");
    c.cloth = Mesh::default();
    c.cloth.panel(0.299, 0.1);
    c.cloth.panel(0.301, 0.01);
    let trim = compare(&c).unwrap();
    assert_eq!(trim.interpolated, [3, 4, 5]);
    c.cloth.points[5].z = 0.319;
    assert!(compare(&c).unwrap_err().starts_with("Unassigned"));
    // Cross the BVH gather boundary and the whole-island cutoff. An
    // unsupported tail must reject every tentative contact on its panel.
    for count in [63u32, 64, 65, 2048, 2049] {
        c.cloth = Mesh::default();
        c.cloth.panel(0.299, 0.1);
        for i in 0..count {
            let x = 0.02 * (f64::from(i) / f64::from(count) - 0.5);
            let y = if i % 2 == 0 { -0.003 } else { 0.003 };
            let z = if i % 7 == 0 { 0.303 } else { 0.301 };
            c.cloth.points.push(DVec3::new(x, y, z));
            if i >= 2 {
                c.cloth.faces.push([i + 1, i + 2, i + 3]);
            }
        }
        let result = compare(&c);
        if count <= 2048 {
            assert_eq!(result.unwrap().interpolated.len(), count as usize);
            c.cloth.points.last_mut().unwrap().z = 0.319;
            assert!(compare(&c).unwrap_err().starts_with("Unassigned"));
        } else {
            assert!(result.unwrap_err().starts_with("Unassigned"));
        }
    }
    println!("PASS extension, lining, pins, cancellation, edge probes and detached trim");
}

// Two parallel sheets with separate skin rows force a discontinuity in a
// nearest-only transfer. Cover both elbows, including the collar and cuffs.
fn sleeve_case(n: u32) -> Case {
    let mut c = fixture(n, 0., Mode::Sleeves);
    c.arms = Some((0.10, 0.175));
    c.body = Mesh::default();
    c.body.influences = 2;
    for (a, b, z) in [(-0.3, 0.3, 0.), (0., 0.3, 0.04), (-0.3, 0., 0.04)] {
        let i = c.body.points.len() as u32;
        for (x, y) in [(a, 0.), (b, 0.), (b, 1.), (a, 1.)] {
            c.body.points.push(DVec3::new(x, y, z));
        }
        let mut faces = [[i, i + 1, i + 2], [i, i + 2, i + 3]];
        if z > 0. {
            for f in &mut faces {
                f.swap(1, 2);
            }
        }
        c.body.faces.extend(faces);
    }
    c.cloth = Mesh::grid(n, |u, v| {
        DVec3::new(
            0.38 * u - 0.19,
            0.64 + 0.24 * v,
            0.019 + 0.01 * (v * 8. + u).cos(),
        )
    });
    c
}

fn rig_landmarks() {
    // The first shoulder or hip wins. An unknown landmark only disables
    // the corresponding field. Helper names may still identify arm skin.
    for names in [
        [
            "hip",
            "UPPERARM_L",
            "upperarm_l",
            "LEFT_HAND",
            "upperarm_r",
            "lowerarm_r",
            "hand_r",
            "neck_01",
        ],
        [
            "trunk",
            "přeDloktí_ARM",
            "Elbow",
            "aux_handFK",
            "arm",
            "Arm",
            "wrist",
            "neck",
        ],
        ["ARM"; 8],
        ["spine"; 8],
        [
            "",
            "arm_L",
            "foreARm",
            "K",
            "upperarm_r",
            "lowerarm_r",
            "Hi",
            "",
        ],
    ] {
        for mode in [Mode::Sleeves, Mode::AutomaticSleeves] {
            let mut c = sleeve_case(13);
            c.mode = mode;
            c.names = Some(names.to_vec());
            compare(&c).unwrap();
        }
    }
    for names in [
        ["thigh_l", "thigh_l", "calf_l", "calf_r"],
        ["ThIgH_L", "tHiGh_R", "CalF_l", "CALF_R"],
        ["thigh_l", "thigh_r", "calf_l", "ankle_r"],
    ] {
        for mode in [Mode::Trousers, Mode::AutomaticTrousers] {
            let mut c = fixture(15, 0.1, mode);
            c.names = Some(names.to_vec());
            compare(&c).unwrap();
        }
    }
    println!("PASS 16 registrations with duplicate, mixed-case, missing and helper bones");
}

fn sleeve_scenarios() {
    let mut c = sleeve_case(23);
    let loose = compare(&c).unwrap();
    // The test must actually exercise both the elbow-gated 6-point sampler
    // and the independent torso/arm contacts, even if both versions regress.
    c.arms = Some((0.10, 0.35));
    let tight = compare(&c).unwrap();
    assert_ne!(tight.skin, loose.skin);
    c.arms = Some((0., 0.35));
    let contact = compare(&c).unwrap();
    assert_ne!(tight.skin, contact.skin);
    assert!((0..c.cloth.points.len() as u32).any(|i| {
        let weights = contact.skin.at(new_domain::VertexId(i)).unwrap();
        weights.iter().any(|w| w.bone.0 == 0) && weights.iter().any(|w| (1..=6).contains(&w.bone.0))
    }));
    for i in 0..24 {
        let mut c = sleeve_case(7 + i % 12);
        c.distance = [0.020, 0.024, 0.0385, 0.085][(i % 4) as usize];
        c.limit = (i % 6 + 1) as usize;
        if i % 3 != 0 {
            c.mode = Mode::AutomaticSleeves;
        }
        if i % 5 == 0 {
            c.pins.push((2, 3));
        }
        if i % 7 == 0 {
            for p in &mut c.cloth.points {
                p.x = 0.10 + 0.4 * p.x;
            }
        }
        let result = compare(&c).unwrap();
        for (pin, id) in c.pins {
            let row = result.skin.at(new_domain::VertexId(pin as u32)).unwrap();
            assert_eq!(row.len(), 1);
            assert_eq!((row[0].bone.0, row[0].weight), (id, 1.));
        }
    }
    // Exercise both the sixteen-probe window and successive cache batches.
    // Pin an entire leading batch and alternate the remaining live rows.
    let sizes = [15, 16, 17, 127, 128, 129, 255, 256, 257, 1023, 1024, 1025];
    for (i, n) in sizes.into_iter().enumerate() {
        let mut c = sleeve_case((n as f64).sqrt().ceil() as u32);
        c.cloth.points.truncate(n);
        c.cloth
            .faces
            .retain(|f| f.iter().all(|v| (*v as usize) < n));
        for (j, p) in c.cloth.points.iter_mut().enumerate() {
            p.z = if j % 3 == 0 { 0.015 } else { 0.025 };
            if n > 128 && j < 128 || j % 5 == 3 {
                c.pins.push((j, (j % 7) as u32));
            }
        }
        let cell = [0.019f64, 0.024, 0.0385][i % 3];
        c.distance = if i % 2 == 0 { cell.next_down() } else { cell };
        let result = compare(&c).unwrap();
        for (j, bone) in c.pins {
            let row = result.skin.at(new_domain::VertexId(j as u32)).unwrap();
            assert_eq!(row.len(), 1);
            assert_eq!((row[0].bone.0, row[0].weight), (bone, 1.));
        }
    }
    c.cancelled = true;
    assert_eq!(compare(&c).unwrap_err(), "Cancelled");
    println!(
        "PASS 39 sleeve transfers with live shoulder, rib and elbow paths, pins and cancellation"
    );
}

// Compare the local fit tools with the original scalar nearest and weight
// samples. The final partial batches must retain both locks and face marks.
fn fit_selection() {
    use new_domain::kernel::fit::selection;
    let c = sleeve_case(65);
    let original = reference::convert(&c.body, true);
    let body = candidate::convert(&c.body, true);
    let cloth = candidate::convert(&c.cloth, false);
    let stop = AtomicBool::new(false);
    let a = ad_geometry::Surface::build(&original, &stop).unwrap();
    let b = new_geometry::Surface::build(&body, &stop).unwrap();
    let index = b.query_index();
    let mut points = cloth.positions.clone();
    for (i, p) in points.iter_mut().enumerate() {
        match i % 11 {
            0 => p.x = 0.4,
            1 => p.z = -0.0001,
            2 => p.z = -0.015,
            3 => p.z = 0.020,
            _ => {}
        }
    }
    let hits: Vec<_> = points.iter().map(|&p| a.nearest(p)).collect();
    let mut samples = vec![0.; points.len()];
    for (batch, out) in points.chunks(128).zip(samples.chunks_mut(128)) {
        assert!(selection::review(&index, batch, out));
    }
    for ((&p, hit), s) in points.iter().zip(&hits).zip(&samples) {
        let d = hit.gap(p);
        assert_eq!(s.to_bits(), d.unwrap_or(f64::INFINITY).to_bits());
    }
    let crossed: Vec<_> = (0..cloth.faces.len())
        .step_by(7)
        .map(|i| new_domain::FaceId(i as u32))
        .collect();
    let mut marks = vec![0u8; cloth.faces.len().div_ceil(8)];
    let mut selected = Vec::new();
    let mut report = selection::Review::default();
    report
        .inspect(
            &points,
            &cloth.faces,
            &crossed,
            Some((&samples, &mut marks)),
            &mut selected,
            &stop,
        )
        .unwrap();
    let mut count = 0;
    let part = 1387..6185;
    let (flags, label) = selection::select(
        (&index, &body, &new_domain::Skeleton(vec![])),
        &cloth,
        Some(&part),
        None,
        None,
        &Default::default(),
        &stop,
    )
    .unwrap();
    let mut expected = vec![0u8; points.len()];
    for (i, face) in cloth.faces.iter().enumerate() {
        let mut marked = i % 7 == 0;
        for id in face.vertices {
            let j = id.0 as usize;
            expected[j] |= if part.contains(&i) { 1 } else { 2 };
            marked |= hits[j].gap(points[j]).is_some_and(|d| d < -0.0001);
        }
        assert_eq!(marks[i / 8] & (1 << (i % 8)) != 0, marked);
        count += usize::from(marked);
    }
    assert_eq!(count, report.marked);
    let selected_count = expected.iter().filter(|&&v| v == 1).count();
    assert_eq!(
        label,
        format!("Selected part · {selected_count} editable points\n")
    );
    assert_eq!(flags, expected.iter().map(|&v| v != 1).collect::<Vec<_>>());
    let mut rig = new_domain::Skeleton(
        [
            None,
            Some(0),
            Some(1),
            Some(2),
            Some(0),
            Some(4),
            Some(5),
            Some(0),
        ]
        .into_iter()
        .map(|parent| new_domain::Bone {
            name: String::new(),
            parent: parent.map(new_domain::BoneId),
            bind: DMat4::IDENTITY,
            inverse_bind: DMat4::IDENTITY,
        })
        .collect(),
    );
    rig.0[0].name = "Žluťoučký 🦴".repeat(90);
    let cancelled = AtomicBool::new(true);
    let mut cloth = cloth;
    cloth.positions.clone_from(&points);
    let select = |part, root, frozen: &_, stop: &_| {
        selection::select(
            (&index, &body, &rig),
            &cloth,
            part,
            None,
            Some(new_domain::BoneId(root)),
            frozen,
            stop,
        )
    };
    let untouched = flags
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| v.then_some(i))
        .collect();
    assert_eq!(
        select(None, 1, &untouched, &cancelled),
        Err(selection::Error::Cancelled)
    );
    assert_eq!(
        select(None, 8, &untouched, &cancelled),
        Err(selection::Error::Selection("Unknown body region".into()))
    );
    assert_eq!(
        untouched,
        flags
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| v.then_some(i))
            .collect()
    );
    let frozen = (0..points.len()).step_by(17).collect();
    for root in 0..8 {
        let mut reference = Vec::new();
        for (i, &h) in hits.iter().enumerate() {
            let in_branch = |bone: u32| {
                let mut current = Some(new_domain::BoneId(bone));
                while let Some(id) = current {
                    if id.0 as usize == root {
                        return true;
                    }
                    current = rig.0[id.0 as usize].parent;
                }
                false
            };
            let sum: f64 = ad_motion::sample(&original, h)
                .unwrap()
                .iter()
                .filter(|(bone, _)| in_branch(bone.0))
                .map(|(_, w)| w)
                .sum();
            reference.push(i % 17 == 0 || expected[i] != 1 || h.ambiguous || sum < 0.5);
        }
        let editable = reference.iter().filter(|&&x| !x).count();
        let actual = select(Some(&part), root as u32, &frozen, &stop);
        if editable == 0 {
            assert_eq!(
                actual,
                Err(selection::Error::Selection(
                    "No editable points here. Check the region, part and frozen areas.".into()
                ))
            );
        } else {
            let (locks, label) = actual.unwrap();
            assert_eq!(locks, reference);
            assert_eq!(
                label,
                format!(
                    "Selected part · {} · {editable} editable points\n",
                    rig.0[root].name
                )
            );
        }
    }
    println!(
        "PASS {} fit samples, {} face marks, {} branch decisions",
        points.len(),
        cloth.faces.len(),
        8 * points.len()
    );
}

#[cfg(allocation_counts)]
mod meter;

#[cfg(allocation_counts)]
fn measure_transfers() {
    meter::calibrate();
    // Eight full pages and a tail. This path has no interpolation or
    // automatic retries, so we can isolate the cost of dense skin output.
    let panel = fixture(129, 0.1, Mode::Registered);
    let expected = compare(&panel).unwrap();
    assert!(expected.interpolated.is_empty());
    assert_eq!(expected.samples.len(), 16_641);
    let old = reference::prepare(&panel);
    let new = candidate::prepare(&panel);
    meter::paired(
        "Registered panel",
        || old().unwrap(),
        || new().unwrap(),
        check_transfer,
    );

    // Both cases exercise nonempty batches followed by a short tail. They
    // use distinct islands even when separate pieces share coordinates.
    for (name, mode) in [
        ("Edge retries", Mode::Registered),
        ("Detached trim", Mode::Automatic),
    ] {
        let mut c = fixture(2, 0.0, mode);
        c.body = Mesh::grid(2, |x, y| DVec3::new(x - 0.5, y - 0.5, 0.0));
        c.body.influences = 4;
        c.distance = 0.04;
        c.cloth = Mesh::default();
        if matches!(mode, Mode::Registered) {
            for _ in 0..1025 {
                c.cloth.panel(0.01, 0.0004);
            }
            for p in &mut c.cloth.points {
                p.x -= 0.501;
            }
        } else {
            c.cloth.panel(0.299, 0.1);
            for _ in 0..1025 {
                c.cloth.panel(0.301, 0.01);
            }
        }
        let expected = compare(&c).unwrap();
        assert_eq!(expected.interpolated.len(), 3075);
        let old = reference::prepare(&c);
        let new = candidate::prepare(&c);
        meter::paired(name, || old().unwrap(), || new().unwrap(), check_transfer);
    }
}

fn main() {
    #[cfg(allocation_counts)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--allocations")) {
        return measure_transfers();
    }
    scenarios();
    rig_landmarks();
    sleeve_scenarios();
    fit_selection();
    for c in [
        harmonic_case(64, 1),
        fixture(64, 0.1, Mode::Registered),
        fixture(64, 0.1, Mode::AutomaticTrousers),
        sleeve_case(64),
    ] {
        let mode = c.mode;
        compare(&c).unwrap();
        let reference = reference::prepare(&c);
        let candidate = candidate::prepare(&c);
        let mut times = [Vec::new(), Vec::new()];
        for i in 0..34 {
            for j in 0..2 {
                let k = (i + j) % 2;
                let start = Instant::now();
                if k == 0 {
                    black_box(reference().unwrap());
                } else {
                    black_box(candidate().unwrap());
                }
                if i >= 3 {
                    times[k].push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
        }
        for (name, t) in ["Rust", "Blood with Rust adapter"].iter().zip(&mut times) {
            t.sort_by(f64::total_cmp);
            println!(
                "{mode:?} 4096 vertices, {name}, median {:.3} ms p95 {:.3} ms",
                t[15], t[29]
            );
        }
    }
}
