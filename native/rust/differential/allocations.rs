//! Standalone single-threaded release comparison for Measure-Allocations.ps1.
//! Neither counter covers the process heap. Keep the two columns separate.
mod meter;
use meter::{calibrate, paired};
use std::hint::black_box;

fn main() {
    calibrate();
    let folder = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    let source =
        old_interchange::read_mesh(&std::fs::read(folder.join("body.admesh")).unwrap()).unwrap();
    // Keep the fixtures and packet dimensions of the binary timing comparison.
    let mut mesh = source.clone();
    for _ in 1..512 {
        let base = mesh.positions.len() as u32;
        let offset = mesh.skin.influences.len() as u32;
        mesh.positions.extend_from_slice(&source.positions);
        mesh.corners.extend_from_slice(&source.corners);
        for mut face in source.faces.iter().cloned() {
            for id in &mut face.vertices {
                id.0 += base;
            }
            mesh.faces.push(face);
        }
        mesh.skin
            .offsets
            .extend(source.skin.offsets[1..].iter().map(|n| n + offset));
        mesh.skin
            .influences
            .extend_from_slice(&source.skin.influences);
    }
    let mut clip =
        old_interchange::read_clip(&std::fs::read(folder.join("hinge.adclip")).unwrap()).unwrap();
    clip.globals = clip.globals.repeat(1024);
    println!(
        "vertices={} faces={} uv_sets={} transforms={}",
        mesh.positions.len(),
        mesh.faces.len(),
        mesh.uv_sets,
        clip.globals.len()
    );
    println!("3 warm-ups then 11 samples per variant, alternating order");
    println!(
        "operation,old_alloc,old_realloc,old_bytes,host_alloc,host_realloc,host_bytes,blood_heap"
    );

    // Use the reference packet as the input for both readers. Re-encoding
    // and all byte comparisons occur outside the measurement windows.
    macro_rules! packet {
        ($label:literal, $value:expr, $read:ident, $write:ident) => {{
            let mut input = Vec::new();
            old_interchange::$write(&mut input, &$value).unwrap();
            let candidate = new_interchange::$read(&input).unwrap();
            paired(
                concat!($label, " read"),
                || old_interchange::$read(black_box(&input)).unwrap(),
                || new_interchange::$read(black_box(&input)).unwrap(),
                |a, b| {
                    let mut out = Vec::with_capacity(input.len());
                    old_interchange::$write(&mut out, a).unwrap();
                    assert!(out == input);
                    out.clear();
                    new_interchange::$write(&mut out, b).unwrap();
                    assert!(out == input);
                },
            );
            paired(
                concat!($label, " write"),
                || {
                    let mut out = Vec::with_capacity(input.len());
                    old_interchange::$write(&mut out, black_box(&$value)).unwrap();
                    out
                },
                || {
                    let mut out = Vec::with_capacity(input.len());
                    new_interchange::$write(&mut out, black_box(&candidate)).unwrap();
                    out
                },
                |a, b| assert!(*a == input && *b == input),
            );
            candidate
        }};
    }
    let candidate = packet!("ADM1", mesh, read_mesh, write_mesh);
    packet!("ADC1", clip, read_clip, write_clip);
    // The public infallible API can use a fallback. Also exercise the
    // checked entry point and fail the run on any fallback diagnostic.
    new_domain::kernel::topology::adjacency(&candidate.positions, &candidate.faces).unwrap();
    paired(
        "Topology",
        || old_geometry::Topology::build(black_box(&mesh)),
        || new_geometry::Topology::build(black_box(&candidate)),
        |a, b| {
            assert_eq!(a.adjacent, b.adjacent);
            assert_eq!(a.components, b.components);
            assert_eq!(a.open_edges, b.open_edges);
            assert_eq!(a.non_manifold_edges, b.non_manifold_edges);
            assert_eq!(a.inconsistent_edges, b.inconsistent_edges);
            assert!(
                a.degenerate
                    .iter()
                    .map(|f| f.0)
                    .eq(b.degenerate.iter().map(|f| f.0))
            );
        },
    );

    placement(&mesh, &candidate);
    studio_stroke();
    resize();
}

// The press has already opened one undo entry. Measure updates inside the
// same drag, including document validation and the transformed vertices.
// The reference follows the original gizmo's clone-and-replace transaction.
fn placement(mesh: &old_domain::Mesh, candidate: &new_domain::Mesh) {
    use std::cell::RefCell;
    let ranges: Vec<_> = (0..64)
        .map(|p| p * mesh.faces.len() / 64..(p + 1) * mesh.faces.len() / 64)
        .collect();
    for frozen in [false, true] {
        let n = ranges.len();
        let mut old = old_edit::History::new(old_edit::Layout::new(n), old_domain::Revision(3));
        let mut new = new_edit::History::new(new_edit::Layout::new(n), new_domain::Revision(3));
        if frozen {
            old.current
                .frozen
                .extend((0..mesh.positions.len()).step_by(2));
            new.current
                .frozen
                .extend((0..mesh.positions.len()).step_by(2));
        }
        old.begin();
        new.begin();
        let old = RefCell::new(old);
        let new = RefCell::new(new);
        paired(
            if frozen {
                "Drag half frozen"
            } else {
                "Drag unlocked"
            },
            || {
                let mut h = old.borrow_mut();
                let mut next = h.current.clone();
                next.parts[5].degrees[1] += 1.25;
                next.solved = None;
                assert!(next.valid(n));
                h.current = next;
                h.current.apply(black_box(mesh), &ranges)
            },
            || {
                let mut h = new.borrow_mut();
                let mut next = h.current.parts[5];
                next.degrees[1] += 1.25;
                let gap = h.current.gap_mm;
                assert!(
                    h.place(n, Some(5), next, gap, new_edit::PlacementMode::Handle)
                        .unwrap()
                );
                h.current.try_apply(black_box(candidate), &ranges).unwrap()
            },
            |a, b| {
                assert_eq!(a.len(), b.len());
                for (p, q) in a.iter().zip(b) {
                    assert_eq!(
                        p.to_array().map(f64::to_bits),
                        q.to_array().map(f64::to_bits)
                    );
                }
            },
        );
        let mut old = old.into_inner();
        let mut new = new.into_inner();
        old.commit();
        new.commit();
        old.undo();
        new.undo();
        assert_eq!(old.revision.0, new.revision.0);
        assert_eq!(old.current.parts[5].degrees, [0.; 3]);
        assert_eq!(new.current.parts[5].degrees, [0.; 3]);
        assert_eq!(old.current.frozen, new.current.frozen);
    }
}

// Compare the Studio path from source hit IDs and seam roots to tentative
// positions, including lookup and any graph required by the tool.
// One connected, uncut panel has no seam duplicates. History, basis
// recomputation and the graphics upload are outside both measurement windows.
fn studio_stroke() {
    use glam::DVec3;
    use new_domain::kernel::brush::stroke;
    use old_geometry::brush::{Patch, Shape};
    use std::collections::{BTreeMap, BTreeSet};

    const WIDTH: u32 = 129;
    let points: Vec<_> = (0..WIDTH * WIDTH)
        .map(|i| DVec3::new(f64::from(i % WIDTH), f64::from(i / WIDTH), f64::from(i % 7)) * 0.002)
        .collect();
    let mut faces = Vec::new();
    for y in 0..WIDTH - 1 {
        for x in 0..WIDTH - 1 {
            let i = y * WIDTH + x;
            faces.extend([[i, i + 1, i + WIDTH], [i + WIDTH, i + 1, i + WIDTH + 1]]);
        }
    }
    let old: Vec<_> = faces
        .iter()
        .map(|ids| old_domain::Face {
            vertices: ids.map(old_domain::VertexId),
            slot: 0,
        })
        .collect();
    let new: Vec<_> = faces
        .iter()
        .map(|ids| new_domain::Face {
            vertices: ids.map(new_domain::VertexId),
            slot: 0,
        })
        .collect();
    let roots: Vec<_> = (0..points.len()).collect();
    let hits = [stroke::Hit {
        vertices: faces[0],
        bary: [1., 0., 0.],
    }];
    let source = || {
        let lookup: std::collections::HashMap<_, _> = old
            .iter()
            .enumerate()
            .map(|(i, f)| (f.vertices.map(|v| v.0), i))
            .collect();
        old[lookup[&hits[0].vertices]].vertices[0].0 as usize
    };
    let delta = DVec3::new(0.007, -0.003, 0.001);
    let through = stroke::plan(
        "move",
        stroke::Input {
            delta,
            radius: 125.,
            amount: 1.,
            weight: 1.,
            bone: 0,
            bones: 0,
            hits: 1,
            through: 1,
            island: 0,
            ..Default::default()
        },
    )
    .unwrap();
    let empty = BTreeSet::new();
    paired(
        "Studio move through",
        || {
            let patch = Patch::new(&old, &points);
            let mut samples = BTreeMap::new();
            let center = points[source()];
            for (i, p) in points.iter().enumerate() {
                let d = p.distance_squared(center);
                if d < 0.125 * 0.125 {
                    let t = d.sqrt() / 0.125;
                    samples.insert(i, ((1. - t).powi(2) * (1. + 2. * t), false));
                }
            }
            patch.sculpt(&points, &samples, &empty, Shape::Move(delta))
        },
        || {
            let result = through
                .apply((&points, &new), &hits, &[], &empty)
                .unwrap();
            assert!(result.graph.is_none());
            result.points
        },
        |a, b| {
            assert_ne!(a, &points);
            assert_eq!(a.len(), b.len());
            for (p, q) in a.iter().zip(b) {
                assert_eq!(
                    p.to_array().map(f64::to_bits),
                    q.to_array().map(f64::to_bits)
                );
            }
        },
    );
    let path = stroke::plan(
        "smooth",
        stroke::Input {
            delta: DVec3::ZERO,
            radius: 25.,
            amount: 1.,
            weight: 0.61,
            bone: 0,
            bones: 0,
            hits: 1,
            through: 0,
            island: 1,
            ..Default::default()
        },
    )
    .unwrap();
    for step in [0, 5] {
        let frozen: BTreeSet<usize> = (0..points.len())
            .filter(|&i| step != 0 && i % step == 0)
            .collect();
        paired(
            if step == 0 {
                "Studio smooth connected"
            } else {
                "Studio smooth pinned"
            },
            || {
                // Same ordered map and connected selection as Studio in b6033de.
                let patch = Patch::new(&old, &points);
                let mut queue = vec![source()];
                let mut samples = BTreeMap::new();
                while let Some(i) = queue.pop() {
                    if samples.insert(i, (1., false)).is_none() {
                        queue.extend_from_slice(patch.neighbors(i).unwrap());
                    }
                }
                assert_eq!(samples.len(), points.len());
                let locked = frozen.iter().map(|&i| roots[i]).collect();
                patch.sculpt(&points, &samples, &locked, Shape::Smooth(0.61))
            },
            || {
                path.apply((&points, &new), &hits, &[], &frozen)
                    .unwrap()
                    .points
            },
            |a, b| {
                assert_ne!(a, &points);
                assert_eq!(a.len(), b.len());
                for (p, q) in a.iter().zip(b) {
                    assert_eq!(
                        p.to_array().map(f64::to_bits),
                        q.to_array().map(f64::to_bits)
                    );
                }
            },
        );
    }
}

// Public resize includes topology, nearest queries, smoothing, protection
// and the returned reports. Both variants start with a prepared body BVH.
// Keep the triangle count fixed when splitting the cloth into 64 islands.
fn resize() {
    use glam::{DVec3, Vec2, Vec3};
    use old_domain::{BoneId, Corner, Face, Influence, Mesh, Skin, VertexId};
    use std::sync::atomic::AtomicBool;

    fn grid(width: u32, tiles: u32, rigid: u32, span: f64, lift: f64) -> Mesh {
        let mut positions = Vec::new();
        let mut faces = Vec::new();
        let mut skin = Skin {
            bones: 2,
            offsets: vec![0],
            influences: Vec::new(),
        };
        let axis = |tile, i| {
            let at = tile * (width - 1) + i;
            span * (f64::from(at) / f64::from(tiles * (width - 1)) - 0.5)
        };
        for tile in 0..tiles * tiles {
            let start = positions.len() as u32;
            for row in 0..width {
                for col in 0..width {
                    let x = axis(tile % tiles, col);
                    let y = axis(tile / tiles, row);
                    positions.push(DVec3::new(x, y, lift - 0.4 * x * x + 0.1 * y * y));
                    if tile < rigid {
                        skin.influences.push(Influence {
                            bone: BoneId(tile % 2),
                            weight: 1.,
                        });
                    } else {
                        skin.influences.extend([
                            Influence {
                                bone: BoneId(0),
                                weight: 0.75,
                            },
                            Influence {
                                bone: BoneId(1),
                                weight: 0.25,
                            },
                        ]);
                    }
                    skin.offsets.push(skin.influences.len() as u32);
                    if row + 1 < width && col + 1 < width {
                        let i = start + row * width + col;
                        for ids in [[i, i + 1, i + width], [i + width, i + 1, i + width + 1]] {
                            faces.push(Face {
                                vertices: ids.map(VertexId),
                                slot: 0,
                            });
                        }
                    }
                }
            }
        }
        let corners = faces
            .iter()
            .flat_map(|f| f.vertices)
            .map(|id| {
                let p = positions[id.0 as usize];
                let mut uv = [Vec2::ZERO; 4];
                uv[0] = (p.truncate() / span).as_vec2() + Vec2::splat(0.5);
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv,
                }
            })
            .collect();
        Mesh {
            positions,
            faces,
            corners,
            skin,
            uv_sets: 1,
            slots: 1,
        }
    }

    fn candidate(mesh: &Mesh) -> new_domain::Mesh {
        let mut bytes = vec![];
        old_interchange::write_mesh(&mut bytes, mesh).unwrap();
        new_interchange::read_mesh(&bytes).unwrap()
    }

    let stop = AtomicBool::new(false);
    let source = grid(33, 1, 0, 0.6, 0.);
    let mut target = source.clone();
    for p in &mut target.positions {
        p.x *= 1.06;
        p.y *= 0.985;
        p.z += 0.012 + 0.05 * p.x * p.y;
    }
    let body = candidate(&source);
    let resized = candidate(&target);
    let a = old_geometry::Surface::build(&source, &stop).unwrap();
    let b = new_geometry::Surface::build(&body, &stop).unwrap();
    for (name, tiles, rigid) in [
        ("Resize connected", 1, 0),
        ("Resize mixed islands", 8, 32),
        ("Resize rigid islands", 8, 64),
    ] {
        let old = grid(128 / tiles + 1, tiles, rigid, 0.5, 0.008);
        let new = candidate(&old);
        assert_eq!(
            old_geometry::Topology::build(&old).components.len(),
            (tiles * tiles) as usize
        );
        paired(
            name,
            || old_geometry::resize::resize(&a, &target, black_box(&old), &stop).unwrap(),
            || new_geometry::resize::resize(&b, &resized, black_box(&new), &stop).unwrap(),
            |x, y| {
                assert_ne!(x.points, old.positions);
                assert_eq!(x.points.len(), old.positions.len());
                assert_eq!(x.points.len(), y.points.len());
                for (p, q) in x.points.iter().zip(&y.points) {
                    assert_eq!(
                        p.to_array().map(f64::to_bits),
                        q.to_array().map(f64::to_bits)
                    );
                }
                assert_eq!(x.adjusted, y.adjusted);
                assert_eq!(
                    x.largest_adjustment_mm.to_bits(),
                    y.largest_adjustment_mm.to_bits()
                );
                assert_eq!(x.rigid.len(), rigid as usize);
                assert_eq!(x.rigid.len(), y.rigid.len());
                for ((bone, ids), (other, vertices)) in x.rigid.iter().zip(&y.rigid) {
                    assert_eq!(bone.0, other.0);
                    assert_eq!(ids, vertices);
                }
            },
        );
    }
}
