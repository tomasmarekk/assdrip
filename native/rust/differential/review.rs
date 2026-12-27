//! Compile each checkout's real inspection routines, including concurrent
//! point queries and stack iteration. Capture JSON payloads as typed rows
//! so even the exact floating-point representation can be compared.
use glam::DVec3;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn invalid(s: &str) -> Box<dyn std::error::Error + Send + Sync> {
    s.into()
}

#[derive(Default)]
struct Task {
    count: AtomicUsize,
}
impl Task {
    fn begin(&self, _: &str) {}
}

#[derive(PartialEq)]
struct Output {
    counts: [usize; 4],
    depth: u64,
    triangles: Vec<[u64; 3]>,
}
#[derive(PartialEq)]
struct Row {
    outer: usize,
    inner: Option<usize>,
    count: usize,
    marks: Vec<[[u64; 3]; 3]>,
}

macro_rules! json {
    ({"outer":$outer:expr,"inner":$inner:expr,"count":$count:expr,"marks":$marks:expr,}) => {
        Row {
            outer: $outer,
            inner: $inner,
            count: $count,
            marks: $marks
                .iter()
                .map(|t| t.map(|p| p.map(f64::to_bits)))
                .collect(),
        }
    };
    ({"profile":$profile:expr,"pieces":$pieces:expr,"checks":$checks:expr,"contacts":$contacts:expr,}) => {
        ($checks, $contacts)
    };
}

#[derive(Default, Debug)]
struct Query {
    faces: Option<std::ops::Range<usize>>,
    seed: Option<usize>,
    branch: Option<u32>,
    frozen: Vec<usize>,
    cancelled: bool,
}

#[derive(Debug, PartialEq)]
struct RegionError(String);
impl RegionError {
    fn new(code: &str, text: &str) -> Self {
        Self(format!("{code} {text}"))
    }
}

macro_rules! variant {
    ($module:ident,$domain:ident,$geometry:ident,$file:literal,$region:literal) => {
        mod $module {
            use super::*;
            use ad_domain::Mesh;
            use ad_geometry::Surface;
            use $domain as ad_domain;
            use $geometry as ad_geometry;
            struct Body {
                body: Mesh,
            }
            mod author {
                pub fn failure(
                    e: super::ad_geometry::Failure,
                ) -> Box<dyn std::error::Error + Send + Sync> {
                    format!("{e:?}").into()
                }
            }
            include!($file);
            pub mod local {
                use super::{
                    AtomicBool, Mesh, Query, RegionError as Error, Surface, ad_domain, ad_geometry,
                };
                use ad_domain::{Bone, BoneId, Influence, Skeleton, VertexId};
                use std::{collections::BTreeSet, ops::Range};
                type Result<T> = std::result::Result<T, Error>;
                mod author {
                    use super::{Error, ad_geometry};
                    pub fn failure(e: ad_geometry::Failure) -> Error {
                        Error(format!("{e:?}"))
                    }
                }
                pub struct Profile {
                    body: Mesh,
                    rig: Skeleton,
                }
                include!($region);

                pub fn select(
                    points: &[glam::DVec3],
                    query: &Query,
                ) -> Result<(Vec<bool>, String)> {
                    let mut cloth = super::mesh(points);
                    // Two chains plus isolated points at shared positions.
                    for (i, face) in cloth.faces.iter_mut().enumerate() {
                        if i != 0 && i != 2049 {
                            face.vertices[0] = VertexId(3 * i as u32 - 1);
                        }
                    }
                    let mut body = super::plane(0.);
                    body.skin.bones = 3;
                    body.skin.offsets = vec![0, 1, 2, 3];
                    body.skin.influences = [0, 1, 2]
                        .map(|id| Influence {
                            bone: BoneId(id),
                            weight: 1.,
                        })
                        .into();
                    let rig = Skeleton(
                        (0..3u32)
                            .map(|id| Bone {
                                name: format!("Bone {id}"),
                                parent: id.checked_sub(1).map(BoneId),
                                bind: glam::DMat4::IDENTITY,
                                inverse_bind: glam::DMat4::IDENTITY,
                            })
                            .collect(),
                    );
                    let profile = Profile { body, rig };
                    let surface = Surface::build(&profile.body, &AtomicBool::new(false)).unwrap();
                    let region = Region {
                        faces: query.faces.clone(),
                        seed: query.seed,
                        branch: query.branch.map(BoneId),
                    };
                    let selected = region.select(
                        &cloth,
                        &profile,
                        &surface,
                        &query.frozen.iter().copied().collect(),
                        &AtomicBool::new(query.cancelled),
                    )?;
                    Ok((selected.locked, selected.label))
                }
            }
            fn mesh(p: &[DVec3]) -> Mesh {
                use ad_domain::{Corner, Face, Skin, VertexId};
                use glam::{Vec2, Vec3};
                Mesh {
                    positions: p.to_vec(),
                    faces: (0..p.len() as u32 / 3)
                        .map(|i| Face {
                            vertices: [3 * i, 3 * i + 1, 3 * i + 2].map(VertexId),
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
                        p.len()
                    ],
                    slots: 1,
                    uv_sets: 1,
                    skin: Skin {
                        bones: 0,
                        offsets: vec![0; p.len() + 1],
                        influences: vec![],
                    },
                }
            }
            fn plane(z: f64) -> Mesh {
                mesh(&[
                    DVec3::new(-1., -1., z),
                    DVec3::new(1., -1., z),
                    DVec3::new(0., 1., z),
                ])
            }
            pub(super) fn fit(points: &[DVec3]) -> Output {
                let mut cloth = mesh(points);
                // Only the pending geometry can be used to populate the overlay.
                for p in &mut cloth.positions {
                    p.z += 0.1;
                }
                let r = inspect(&plane(0.), &cloth, points, &AtomicBool::new(false)).unwrap();
                Output {
                    counts: [r.crossings, r.inside, r.uncertain, r.marked],
                    depth: r.depth_mm.to_bits(),
                    triangles: r.triangles.iter().map(|p| p.map(f64::to_bits)).collect(),
                }
            }
            pub(super) fn stack(
                layers: usize,
                points: &[DVec3],
                cancelled: bool,
            ) -> Result<Vec<Row>> {
                let body = Body { body: plane(0.) };
                let mut meshes: Vec<_> = (1..layers)
                    .map(|i| Arc::new(plane(i as f64 * 1e-5)))
                    .collect();
                meshes.push(Arc::new(mesh(points)));
                let task = Task::default();
                let (checks, rows) = check(&body, &meshes, &AtomicBool::new(cancelled), &task)?;
                assert_eq!(checks, layers * (layers + 1) / 2);
                assert_eq!(task.count.load(Ordering::Relaxed), checks);
                Ok(rows)
            }
        }
    };
}
variant!(
    reference,
    ad_domain,
    ad_geometry,
    "review_old.rs",
    "region_old.rs"
);
variant!(
    candidate,
    new_domain,
    new_geometry,
    "review_new.rs",
    "region_new.rs"
);

fn panel(n: usize, pattern: usize) -> Vec<DVec3> {
    let mut points = Vec::with_capacity(n * 3);
    for i in 0..n {
        let mode = if pattern == 3 { i % 4 } else { pattern };
        let x = if mode == 3 {
            1.8
        } else {
            0.25 * i as f64 / n as f64
        };
        let depth = if mode == 0 { -0.004 } else { 0.008 };
        points.extend([
            DVec3::new(x - 0.01, -0.01, depth),
            DVec3::new(x + 0.01, -0.01, if mode == 1 { -0.007 } else { depth }),
            DVec3::new(x, 0.015, depth),
        ]);
    }
    points
}

#[test]
fn fit_totals_and_exact_stride_over_sparse_and_dense_faces() {
    let mut counts = [0usize; 4];
    for n in [
        1, 7, 128, 255, 256, 257, 2047, 2048, 2049, 4096, 4097, 8191, 8192, 8193,
    ] {
        for mode in 0..4 {
            let points = panel(n, mode);
            let a = reference::fit(&points);
            let b = candidate::fit(&points);
            assert_eq!(a.counts, b.counts, "counts {n}/{mode}");
            assert_eq!(a.depth, b.depth, "depth {n}/{mode}");
            assert!(a == b, "ordered triangle coordinates {n}/{mode}");
            if mode <= 1 {
                assert_eq!(b.counts[3], n);
                assert_eq!(b.triangles.len(), 3 * n.div_ceil(n.div_ceil(2048)));
            }
            assert!(b.triangles.len() <= 3 * 2048);
            counts[0] += n;
            counts[1] += b.counts[3];
            counts[2] += b.triangles.len() / 3;
            counts[3] += b.counts[2];
        }
    }
    assert!(counts[3] > 0);
    println!("56 inspections [faces, marked, drawn, uncertain] {counts:?}");
}

#[test]
fn layer_pairs_count_all_hits_and_sample_in_original_order() {
    let mut pairs = 0;
    let mut drawn = 0;
    for layers in [1, 2, 3, 7, 8, 64, 127, 128] {
        let points = panel(513, 1);
        let a = reference::stack(layers, &points, false).unwrap();
        let b = candidate::stack(layers, &points, false).unwrap();
        assert_eq!(a.len(), layers);
        assert!(a == b, "layer ordering or marks {layers}");
        let checks = layers * (layers + 1) / 2;
        let count = (8192 / checks).clamp(1, 256);
        for (i, row) in b.iter().enumerate() {
            assert_eq!((row.inner, row.outer), (i.checked_sub(1), layers - 1));
            assert_eq!(row.count, 513);
            assert_eq!(row.marks.len(), count);
            drawn += count;
        }
        pairs += checks;
    }
    let points = panel(7, 1);
    assert!(reference::stack(3, &points, true).is_err());
    assert!(candidate::stack(3, &points, true).is_err());
    println!("{pairs} ordered obstacle checks, {drawn} sampled triangles and cancellation matched");
}

#[test]
fn local_fit_masks_labels_and_error_order_match_the_original_editor() {
    let points = panel(4097, 3);
    let mut cases = 0;
    for faces in [None, Some(0..2048), Some(2048..2052), Some(2049..4097)] {
        for seed in [None, Some(0), Some(3), Some(6147), Some(points.len() - 1)] {
            for branch in [None, Some(0), Some(1), Some(2)] {
                let query = Query {
                    faces: faces.clone(),
                    seed,
                    branch,
                    frozen: vec![0, 6147, 8192],
                    cancelled: false,
                };
                let expected = reference::local::select(&points, &query);
                assert_eq!(
                    candidate::local::select(&points, &query),
                    expected,
                    "{query:?}"
                );
                cases += 1;
            }
        }
    }
    for query in [
        Query {
            faces: Some(0..0),
            seed: Some(usize::MAX),
            ..Default::default()
        },
        Query {
            faces: Some(0..4098),
            ..Default::default()
        },
        Query {
            seed: Some(points.len()),
            frozen: vec![usize::MAX],
            ..Default::default()
        },
        Query {
            frozen: vec![points.len()],
            branch: Some(3),
            ..Default::default()
        },
        Query {
            branch: Some(3),
            ..Default::default()
        },
        Query {
            seed: Some(3),
            frozen: vec![3],
            ..Default::default()
        },
        Query {
            branch: Some(1),
            cancelled: true,
            ..Default::default()
        },
    ] {
        let expected = reference::local::select(&points, &query).unwrap_err();
        assert_eq!(
            candidate::local::select(&points, &query).unwrap_err(),
            expected,
            "{query:?}"
        );
        cases += 1;
    }
    // Topology construction in the original editor was not cancellable.
    for query in [
        Query {
            seed: Some(6),
            cancelled: true,
            ..Default::default()
        },
        Query {
            faces: Some(0..2048),
            cancelled: true,
            ..Default::default()
        },
    ] {
        assert_eq!(
            candidate::local::select(&points, &query).unwrap_err(),
            RegionError("Cancelled".into())
        );
    }
    println!(
        "{cases} local fit comparisons, {} vertices and two cancellation checks",
        points.len()
    );
}
