//! Test-Arms.ps1 compiles the original and new private Studio solvers
//! in separate modules. Both receive identical geometry and bind poses.
use glam::DVec3;

macro_rules! solver_source {
    ($variant:ident, $file:literal) => {
        include!(concat!(
            env!("AD_ARMS_TEST_DIR"),
            "/",
            stringify!($variant),
            "/",
            $file,
            ".rs"
        ));
    };
}

#[derive(Default)]
struct Fixture {
    points: Vec<DVec3>,
    faces: Vec<[u32; 3]>,
}

macro_rules! ensemble_source {
    (original, $mesh:expr) => {
        source($mesh)
    };
    (candidate, $mesh:expr) => {
        ensemble::source($mesh, &AtomicBool::new(false))
            .unwrap()
            .map(|s| (s.points, s.gloves))
    };
}

macro_rules! hanging_hems {
    (original, $mesh:ident, $stop:expr) => {
        hems(&$mesh, &$mesh.positions, $stop)
    };
    (candidate, $mesh:ident, $stop:expr) => {
        hems(&$mesh, &$mesh.positions, &$mesh.positions, $stop)
    };
}

macro_rules! hanging_decision {
    (original) => {};
    (candidate) => {
        #[test]
        fn a_failed_long_sleeve_projection_does_not_retry_the_other_side() {
            let stop = AtomicBool::new(false);
            let mut profile = super::super::profile(-0.02, 1.82, 0.);
            profile.rig.0.clear();
            let input = crate::cases::shirt(0, 1., 0);
            let mesh = super::super::mesh(&input);
            let sections = Sections::new(&mesh, &stop).unwrap();
            let (space, rows) =
                kernel::grading::sections_at(&mesh.positions, &mesh.faces, &stop).unwrap();
            assert_eq!(space.origin, sections.origin);
            assert_eq!(space.height, sections.height);
            assert_eq!(rows, sections.rows);
            assert!(Sleeves::measure(&rows, true).unwrap().long());
            let trial = |cuff| {
                let pattern = Pattern {
                    low: 0.44,
                    high: 0.82,
                    cuff,
                    ..Default::default()
                };
                attempt(&profile, &mesh, &mesh.positions, pattern, &stop, true).unwrap()
            };
            assert!(matches!(trial(0.45), Attempt::Done(None)));
            assert!(matches!(trial(0.80), Attempt::TurnOver));
        }
    };
}

macro_rules! glove_fit {
    (original, $($arg:expr),*) => {
        fingerless::place($($arg),*)
    };
    (candidate, $($arg:expr),*) => {
        fingerless::place($($arg),*, &AtomicBool::new(false)).unwrap()
    };
}

macro_rules! apply_fastening {
    (original, $repair:ident, $mesh:ident, $stop:ident) => {
        $repair.apply(&$mesh)
    };
    (candidate, $repair:ident, $mesh:ident, $stop:ident) => {
        $repair.apply(&$mesh, &$stop).map_err(arms::pattern_error)?
    };
}

macro_rules! axis_result {
    (original, $call:expr) => {
        $call
    };
    (candidate, $call:expr) => {
        $call.unwrap()
    };
}

macro_rules! pose_api {
    (original) => {
        use self::orient as selected_axis;
        pub fn vest(lo: DVec3, hi: DVec3, points: &[DVec3]) -> Option<DMat3> {
            vest_frame(lo, hi, points)
        }
        pub fn ground(lo: DVec3, hi: DVec3) -> Option<DMat3> {
            ground_origin(lo, hi).then(|| DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y))
        }
        pub fn apply(f: &Fixture, up: Option<DMat3>, yaw: u8) -> Vec<DVec3> {
            f.points
                .iter()
                .map(|&p| turn(up.map_or(p, |m| m * p), yaw))
                .collect()
        }
    };
    (candidate) => {
        fn selected_axis(cut: Cut, lo: DVec3, hi: DVec3, points: &[DVec3]) -> DMat3 {
            if cut == Cut::Skirt {
                skirt::orient(lo, hi, points, &AtomicBool::new(false)).unwrap()
            } else {
                orient(cut, lo, hi, points).unwrap()
            }
        }
        pub fn ground(lo: DVec3, hi: DVec3) -> Option<DMat3> {
            ground_origin(lo, hi).unwrap()
        }
        pub fn vest(lo: DVec3, hi: DVec3, points: &[DVec3]) -> Option<DMat3> {
            kernel::vest([lo, hi], points, &AtomicBool::new(false)).unwrap()
        }
        pub fn apply(f: &Fixture, up: Option<DMat3>, yaw: u8) -> Vec<DVec3> {
            let m = mesh(f);
            assert!(matches!(
                orientation::transformed(&m, up, yaw, &AtomicBool::new(true)),
                Err(ad_domain::kernel::pattern::Fault::Cancelled)
            ));
            let out = orientation::transformed(&m, up, yaw, &AtomicBool::new(false)).unwrap();
            assert_eq!(m.positions, f.points);
            assert_eq!(m.faces, out.faces);
            let stop = AtomicBool::new(false);
            let upright = orientation::transformed(&m, up, 0, &stop).unwrap();
            let position_buffer = upright.positions.as_ptr();
            let face_buffer = upright.faces.as_ptr();
            let turned = orientation::transform_owned(upright, None, yaw, &stop).unwrap();
            assert_eq!(turned.positions.as_ptr(), position_buffer);
            assert_eq!(turned.faces.as_ptr(), face_buffer);
            assert_eq!(turned.positions.len(), out.positions.len());
            for (a, b) in turned.positions.iter().zip(&out.positions) {
                assert_eq!(
                    a.to_array().map(f64::to_bits),
                    b.to_array().map(f64::to_bits)
                );
            }
            out.positions
        }
    };
}

macro_rules! seam_api {
    (original) => {
        pub(crate) fn connected(input: &Fixture) -> ad_geometry::Topology {
            ad_geometry::Topology::build(&super::mesh(input))
        }
        pub(crate) fn seam_rows(points: &[DVec3], parts: &[Vec<usize>]) -> Vec<Vec<usize>> {
            ground::islands(points, parts)
        }
        pub(crate) fn seams(input: &Fixture) -> Vec<Vec<usize>> {
            let mesh = super::mesh(input);
            let graph = ad_geometry::Topology::build(&mesh);
            ground::islands(&mesh.positions, &graph.components)
        }
    };
    (candidate) => {
        pub(crate) fn connected(input: &Fixture) -> kernel::ground::Islands {
            let mesh = super::mesh(input);
            kernel::ground::Islands::connected(&mesh, &AtomicBool::new(false)).unwrap()
        }
        pub(crate) fn seam_rows(
            points: &[DVec3],
            parts: &[Vec<usize>],
        ) -> ad_domain::kernel::pattern::ground::Islands {
            ad_domain::kernel::pattern::ground::Islands::parts(
                points,
                parts,
                &AtomicBool::new(false),
            )
            .unwrap()
        }
        pub(crate) fn seams(
            input: &Fixture,
            existing: bool,
            cancel: bool,
        ) -> Result<ad_domain::kernel::pattern::ground::Islands> {
            let mesh = super::mesh(input);
            let stop = AtomicBool::new(cancel);
            if existing {
                let graph = ad_geometry::Topology::build(&mesh);
                ad_domain::kernel::pattern::ground::Islands::parts(
                    &mesh.positions,
                    &graph.components,
                    &stop,
                )
                .map_err(pattern_error)
            } else {
                ground::islands(&mesh, &stop)
            }
        }
    };
}

macro_rules! solver {
    ($variant:ident,$domain:ident,$geometry:ident) => {
        mod $variant {
            use super::Fixture;
            use ad_domain::{Bone, Face, Mesh, Skeleton, Skin, VertexId};
            use glam::{DMat3, DMat4, DVec2, DVec3};
            use std::{
                io::{Error, Result},
                sync::atomic::AtomicBool,
            };
            use $domain as ad_domain;
            use $geometry as ad_geometry;

            struct Profile {
                body: Mesh,
                rig: Skeleton,
            }
            #[derive(Clone, Copy, PartialEq, Default)]
            enum Cut {
                Placed = 0,
                Exact = 1,
                Outfit = 2,
                Upper = 3,
                Sleeves = 4,
                #[default]
                Legs = 5,
                Skirt = 6,
            }
            #[derive(Clone, Copy, Default)]
            struct Pattern {
                low: f64,
                high: f64,
                cuff: f64,
                cut: Cut,
                turns: u8,
                skip_correction: bool,
                sleeve_weights: bool,
                pose: Option<()>,
                straighten: f64,
            }
            fn invalid(message: &str) -> Error {
                Error::other(message)
            }
            mod author {
                pub(super) fn failure(reason: super::ad_geometry::Failure) -> std::io::Error {
                    std::io::Error::other(format!("{reason:?}"))
                }
            }
            mod contour {
                use super::*;
                solver_source!($variant, "contour");
            }
            solver_source!($variant, "sections");
            solver_source!($variant, "axes");
            mod skirt {
                solver_source!($variant, "skirt");
            }
            pose_api!($variant);
            pub fn chest(
                points: &[DVec3],
                source: (DVec3, f64),
                target: (DVec3, f64),
                rows: &[(DVec2, DVec2)],
                close: bool,
                cancel: bool,
            ) -> Result<Vec<DVec3>> {
                let section = |(origin, height)| Sections {
                    origin,
                    height,
                    rows: Default::default(),
                };
                let input = Fixture {
                    points: points.to_vec(),
                    ..Default::default()
                };
                project(
                    Pattern {
                        low: 0.56,
                        high: 0.88,
                        ..Default::default()
                    },
                    &mesh(&input),
                    section(source),
                    section(target),
                    rows.iter()
                        .map(|&(mid, radius)| Oval { mid, radius })
                        .collect(),
                    close,
                    &AtomicBool::new(cancel),
                )
            }
            pub fn axes(lo: DVec3, hi: DVec3, points: &[DVec3]) -> [Option<DMat3>; 10] {
                let [upper, skirt, legs, sleeves, outfit, placed, exact] = [
                    Cut::Upper,
                    Cut::Skirt,
                    Cut::Legs,
                    Cut::Sleeves,
                    Cut::Outfit,
                    Cut::Placed,
                    Cut::Exact,
                ]
                .map(|cut| Some(selected_axis(cut, lo, hi, points)));
                [
                    upper,
                    skirt,
                    legs,
                    sleeves,
                    outfit,
                    placed,
                    exact,
                    ground(lo, hi),
                    axis_result!($variant, raised_top(lo, hi)),
                    axis_result!($variant, raised_sleeves(lo, hi)),
                ]
            }
            pub fn yaw(rows: Vec<Vec<glam::DVec2>>, requested: u8) -> Result<u8> {
                let sections = Sections {
                    origin: DVec3::ZERO,
                    height: 1.,
                    rows: rows.into_iter().collect(),
                };
                let sideways = axis_result!($variant, sideways_legs(&sections));
                source_turns(requested, u8::from(sideways))
            }
            mod fastening {
                solver_source!($variant, "fastening");
            }
            pub(crate) mod recovery {
                solver_source!($variant, "recovery");
                include!("recovery.rs");
                include!(concat!("quality_", stringify!($variant), ".rs"));
            }
            mod arms {
                use super::*;
                pub(super) enum Grade {
                    Extended,
                    Shoulders,
                }
                solver_source!($variant, "helpers");
                seam_api!($variant);
                mod ground {
                    use super::*;
                    solver_source!($variant, "ground");
                }
                pub(super) mod frames {
                    solver_source!($variant, "frames");
                }
                mod dropped {
                    solver_source!($variant, "dropped");
                }
                pub(super) fn coat(
                    input: &Fixture,
                    height: f64,
                    cancel: bool,
                ) -> Result<Option<(Vec<DVec3>, f64)>> {
                    let (lo, hi) = bounds(input.points.iter().copied()).unwrap();
                    assert!(dropped::tall(hi - lo));
                    dropped::fit(
                        &profile(-0.02, height, 0.),
                        &mesh(input),
                        lo,
                        hi,
                        Pattern {
                            low: 0.41,
                            high: 0.852,
                            cuff: 0.48,
                            ..Default::default()
                        },
                        &AtomicBool::new(cancel),
                    )
                }
                pub(super) mod hanging {
                    solver_source!($variant, "hanging");
                    hanging_decision!($variant);
                    pub(crate) fn rims(
                        input: &crate::Fixture,
                        cancel: bool,
                    ) -> Result<Option<([DVec3; 2], Vec<f64>)>> {
                        let mesh = super::super::mesh(input);
                        hanging_hems!($variant, mesh, &AtomicBool::new(cancel))
                    }
                }
                pub(super) mod ensemble {
                    use super::ad_domain;
                    mod fingerless {
                        use super::ad_domain;
                        solver_source!($variant, "fingerless");
                    }
                    solver_source!($variant, "ensemble");
                    pub(in super::super) fn normalized(
                        mesh: &Mesh,
                    ) -> Option<(Vec<DVec3>, Vec<usize>)> {
                        ensemble_source!($variant, mesh)
                    }
                    pub(in super::super) fn gloves(
                        mesh: &Mesh,
                        ids: &[usize],
                        profile: &Profile,
                        height: f64,
                    ) -> Option<Vec<(usize, DVec3)>> {
                        glove_fit!($variant, mesh, &mesh.positions, ids, profile, height)
                    }
                }
            }

            pub(crate) use arms::{connected, hanging::rims, seam_rows, seams};
            pub(crate) fn mesh(input: &Fixture) -> Mesh {
                Mesh {
                    positions: input.points.clone(),
                    faces: input
                        .faces
                        .iter()
                        .map(|&v| Face {
                            vertices: v.map(VertexId),
                            slot: 0,
                        })
                        .collect(),
                    corners: vec![
                        ad_domain::Corner {
                            normal: glam::Vec3::Y,
                            tangent: glam::Vec3::X,
                            sign: 1.,
                            uv: [glam::Vec2::ZERO; 4]
                        };
                        input.faces.len() * 3
                    ],
                    slots: 1,
                    uv_sets: 0,
                    skin: Skin {
                        bones: 0,
                        offsets: vec![0; input.points.len() + 1],
                        influences: vec![],
                    },
                }
            }

            fn profile(floor: f64, height: f64, depth: f64) -> Profile {
                let mut rig = vec![];
                let mut body = Fixture::default();
                let pos = |x, y, z| DVec3::new(x, y, z) * height + DVec3::Y * floor;
                body.points.extend([pos(0., 0., 0.), pos(0., 1., 0.)]);
                for (sign, side) in [(-1., "r"), (1., "l")] {
                    for (name, x, y, z) in [
                        ("upperarm", 0.125, 0.8, -0.01),
                        ("lowerarm", 0.18, 0.675, -0.005),
                        ("hand", 0.255, 0.585, 0.087),
                    ] {
                        let bind = DMat4::from_translation(pos(x * sign, y, z));
                        rig.push(Bone {
                            name: format!("{name}_{side}"),
                            parent: None,
                            bind,
                            inverse_bind: bind.inverse(),
                        });
                    }
                    for h in [0.62, 0.76] {
                        body.points.push(pos(0., h, depth + sign * 0.07))
                    }
                    body.points.push(pos(0.055 * sign, 0.94, 0.));
                    body.points.push(pos(0.115 * sign, 0.82, 0.));
                    for x in [0.06, 0.12] {
                        for z in [-0.025, 0.115] {
                            body.points.push(pos(sign * x, 0., z))
                        }
                    }
                }
                Profile {
                    body: mesh(&body),
                    rig: Skeleton(rig),
                }
            }

            mod slivers {
                solver_source!($variant, "cuff");
            }
            pub fn cut(f: &Fixture, slots: &[u32], mask: &mut [bool], cancel: bool) -> Result<()> {
                let mut m = mesh(f);
                assert_eq!(slots.len(), m.faces.len());
                for (face, &slot) in m.faces.iter_mut().zip(slots) {
                    face.slot = slot;
                }
                slivers::include_slivers(&m.faces, &m.positions, mask, &AtomicBool::new(cancel))
            }
            pub fn gloves(
                f: &Fixture,
                bones: &[(String, DVec3)],
                height: f64,
            ) -> Option<Vec<(usize, DVec3)>> {
                let mut p = profile(-0.02, height, 0.);
                p.rig.0.clear();
                for (name, pos) in bones {
                    let bind = DMat4::from_translation(*pos);
                    p.rig.0.push(Bone {
                        name: name.clone(),
                        bind,
                        parent: None,
                        inverse_bind: bind.inverse(),
                    });
                }
                let ids = (0..f.points.len()).collect::<Vec<_>>();
                arms::ensemble::gloves(&mesh(f), &ids, &p, height)
            }
            pub fn assembly(input: &Fixture, cancel: bool) -> Result<Option<Vec<DVec3>>> {
                let mesh = mesh(input);
                let lo = input.points.iter().copied().reduce(DVec3::min).unwrap();
                let hi = input.points.iter().copied().reduce(DVec3::max).unwrap();
                Ok(
                    arms::frames::assemble(&mesh, lo, hi, &AtomicBool::new(cancel))?
                        .map(|m| m.positions),
                )
            }
            pub fn clasp(input: &Fixture, mode: usize, cancel: bool) -> Result<Option<Vec<DVec3>>> {
                let source = mesh(input);
                let stop = AtomicBool::new(cancel);
                let pattern = Pattern {
                    cut: [Cut::Legs, Cut::Skirt, Cut::Upper, Cut::Upper][mode],
                    ..Default::default()
                };
                let Some(repair) = pattern.fastening(&source, &stop)? else {
                    return Ok(None);
                };
                let result = apply_fastening!($variant, repair, source, stop);
                assert_eq!(source.positions, input.points);
                assert_eq!(source.faces.len(), result.faces.len());
                Ok(Some(result.positions))
            }
            pub fn coat(
                input: &Fixture,
                height: f64,
                cancel: bool,
            ) -> Result<Option<(Vec<DVec3>, f64)>> {
                arms::coat(input, height, cancel)
            }
            pub fn loose(input: &Fixture, height: f64, cancel: bool) -> Result<Option<Vec<DVec3>>> {
                let topology = connected(input);
                arms::hanging(
                    &profile(-0.02, height, 0.),
                    &topology,
                    &input.points,
                    Pattern {
                        high: 0.852,
                        ..Default::default()
                    },
                    height,
                    &AtomicBool::new(cancel),
                )
            }
            pub fn shirt(
                input: &Fixture,
                short: bool,
                depth: f64,
                cancel: bool,
            ) -> Result<Option<(Vec<DVec3>, f64)>> {
                let p = profile(-0.02, 1.82, depth);
                let pat = Pattern {
                    low: 0.44,
                    high: 0.82,
                    cuff: if short { 0.8 } else { 0.45 },
                    ..Default::default()
                };
                arms::hanging::fit(&p, &mesh(input), pat, &AtomicBool::new(cancel))
            }
            pub fn normalized(input: &Fixture) -> Option<(Vec<DVec3>, Vec<usize>)> {
                arms::ensemble::normalized(&mesh(input))
            }
            pub fn suit(
                input: &Fixture,
                floor: f64,
                height: f64,
                cancel: bool,
            ) -> Result<Option<Vec<DVec3>>> {
                arms::ensemble::register(
                    &profile(floor, height, 0.),
                    &mesh(input),
                    &AtomicBool::new(cancel),
                )
            }
        }
    };
}

solver!(original, original_domain, original_geometry);
solver!(candidate, new_domain, new_geometry);

mod axes;
mod cases;
mod cuff;
mod recovery_cases;
mod retention;
mod seams;
