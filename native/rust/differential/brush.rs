//! Repeatable brush parity and paired timing for Test-Topology.ps1.
//! Panels include cutouts, isolated vertices, duplicate and collapsed faces,
//! separate UV islands, varied units and deliberately incomplete stencils.
use super::measure;
use ad_domain::{Face as Original, VertexId as O};
use ad_geometry::brush::{Patch as Old, Shape as A};
use glam::DVec3 as P;
use new_domain::{
    Face as Candidate, VertexId as N,
    kernel::brush::{Area, Contact, Pointer, Stamp, Tool},
};
use new_geometry::brush::{Patch as New, Shape as B};
use std::collections::{BTreeMap, BTreeSet};

fn random(state: &mut u64) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state as usize
}
fn grid(w: u32, seed: usize) -> (Vec<P>, Vec<Original>, Vec<Candidate>) {
    let mut x = (seed as u64 + 1) * 107;
    let mut ps = Vec::new();
    let mut faces = Vec::<[u32; 3]>::new();
    let scale = [1., 0.015, 0.001, 1.0e-8, 130000., 1.4][seed % 6];
    for y in 0..w {
        for z in 0..w {
            let jitter = |x: &mut u64| (random(x) % 1000) as f64 / 5000. - 0.1;
            let p = P::new(
                z as f64 + jitter(&mut x),
                y as f64 + jitter(&mut x),
                (y as f64 / 5.).sin() * 1.7 + jitter(&mut x),
            ) * scale;
            if seed.is_multiple_of(3) && !ps.is_empty() && random(&mut x).is_multiple_of(19) {
                ps.push(ps[ps.len() - 1])
            } else {
                ps.push(p)
            }
            let i = y * w + z;
            if z + 1 < w && y + 1 < w {
                if seed.is_multiple_of(4) && random(&mut x).is_multiple_of(5) {
                    continue;
                }
                faces.extend([[i, i + 1, i + w], [i + w, i + 1, i + w + 1]]);
                if seed.is_multiple_of(5) && random(&mut x).is_multiple_of(9) {
                    faces.extend([[i, i + 1, i + w], [i, i, i + w]])
                }
            }
        }
    }
    if seed.is_multiple_of(7) {
        for _ in 0..w * 2 {
            faces.push([0; 3].map(|_| (random(&mut x) % ps.len()) as u32));
        }
    }
    if faces.is_empty() {
        faces.push([0, 1, 2])
    }
    let old = faces
        .iter()
        .map(|f| Original {
            vertices: f.map(O),
            slot: seed as u32,
        })
        .collect();
    let new = faces
        .iter()
        .map(|f| Candidate {
            vertices: f.map(N),
            slot: seed as u32,
        })
        .collect();
    (ps, old, new)
}
fn coords(a: &[P], b: &[P], label: &str, seed: usize) -> usize {
    assert_eq!(a.len(), b.len());
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert_eq!(
            a.to_array().map(f64::to_bits),
            b.to_array().map(f64::to_bits),
            "{label} {seed} {i} {a:?} {b:?}"
        );
    }
    a.len() * 3
}
fn seams() {
    let mut total = 0;
    let mut joined = 0;
    for seed in 0..96 {
        let (points, fa, _) = grid(3 + seed as u32 % 28, seed);
        // Give every face its own vertices, including boundaries with more
        // than two incident faces. Mix signed zero, duplicate and isolated IDs.
        let mut split = vec![P::ZERO, P::new(-0.0, 0.0, 0.0)];
        let mut left = Vec::new();
        let mut right = Vec::new();
        for face in fa {
            let first = split.len() as u32;
            split.extend(face.vertices.map(|id| points[id.0 as usize]));
            let ids = [first, first + 1, first + 2];
            left.push(Original {
                vertices: ids.map(O),
                slot: face.slot,
            });
            right.push(Candidate {
                vertices: ids.map(N),
                slot: face.slot,
            });
        }
        let expected = ad_geometry::brush::sculpt_points(&left, &split);
        let mut table = BTreeMap::new();
        let ids: Vec<_> = split
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let key = v.to_array().map(|x| if x == 0. { 0 } else { x.to_bits() });
                *table.entry(key).or_insert(i)
            })
            .collect();
        let mut roots = vec![usize::MAX; ids.len()];
        new_domain::kernel::brush::stitch(&right, &ids, &mut roots).unwrap();
        assert_eq!(roots, expected, "seam roots {seed}");
        let (actual_ids, actual) = new_geometry::brush::point_groups(&right, &split, true);
        assert_eq!(actual_ids, ids);
        assert_eq!(actual, expected);
        total += ids.len();
        joined += actual.iter().enumerate().filter(|(i, v)| *i != **v).count();
    }
    // Source groups alone are also streamed for non-sculptable body meshes.
    let points = [P::ZERO, P::X, P::Y, P::X, P::new(-0.0, 0.0, 0.0)];
    let bad = Candidate {
        vertices: [0, 1, u32::MAX].map(N),
        slot: 0,
    };
    let (ids, groups) =
        new_geometry::brush::point_groups(std::slice::from_ref(&bad), &points, false);
    assert_eq!(ids, [0, 1, 2, 1, 0]);
    assert!(groups.is_empty());
    let mut roots = [usize::MAX; 5];
    use new_domain::kernel::brush::stitch;
    use new_domain::kernel::topology::KernelError::Rejected;
    assert!(matches!(stitch(&[bad], &ids, &mut roots), Err(Rejected)));
    assert!(matches!(
        stitch(&[], &[0, 0, 1, 3, 4], &mut roots),
        Err(Rejected)
    ));
    assert!(matches!(
        stitch(&[], &[1, 1, 2, 3, 4], &mut roots),
        Err(Rejected)
    ));
    assert!(matches!(stitch(&[], &ids, &mut roots[..4]), Err(Rejected)));
    stitch(&[], &ids, &mut roots).unwrap();
    assert_eq!(roots, [0, 1, 2, 3, 4]);
    assert!(joined > 30000);
    println!("PASS {total} separate seam corners, {joined} welded points in 96 meshes");
}

fn check_anchor(points: &[P], fa: &[Original], fb: &[Candidate], origin: P, dir: P) {
    let old = ad_geometry::brush::pick(fa, points, origin, dir).map(|h| {
        let t = ad_geometry::triangle(&fa[h.face], points);
        let w = ad_geometry::project(t, h.point);
        (h.face as u32, w.to_array().map(f64::to_bits))
    });
    let new = new_geometry::brush::pick_anchor(fb, points, origin, dir)
        .map(|(face, w)| (face.0, w.to_array().map(f64::to_bits)));
    assert_eq!(old, new, "anchor {origin:?} along {dir:?}");
}

fn pointer() {
    use ad_geometry::brush as old;
    use new_geometry::brush as new;
    use std::cell::RefCell;

    let bits = |v: P| v.to_array().map(f64::to_bits);
    let a = |h: old::Contact| (h.face, bits(h.point), bits(h.normal), h.depth.to_bits());
    let b = |h: new::Contact| (h.face, bits(h.point), bits(h.normal), h.depth.to_bits());
    let mut hits = 0;
    let mut reflections = 0;
    let mut queries = 0;
    let mut state = 0x53bdde41;
    for seed in 0..96 {
        let (mut points, fa, fb) = grid(3 + (seed % 24) as u32, seed);
        let mid = points.iter().map(|p| p.x).fold(0., f64::max) * 0.5;
        for p in &mut points {
            p.x -= mid;
        }
        for i in 0..36 {
            let id = random(&mut state) % fa.len();
            let [x, y, z] = fa[id].vertices.map(|v| points[v.0 as usize]);
            let center = if i % 4 == 0 { x } else { (x + y + z) / 3. };
            let dir = match i % 7 {
                0 => P::ZERO,
                1 => P::X,
                2 => -P::Y,
                3 => P::new(-0.2, 0.4, -0.7),
                _ => -P::Z,
            };
            let origin = center - dir * (0.25 + 2. * mid);
            let original = old::pick(&fa, &points, origin, dir);
            let candidate = new::pick(&fb, &points, origin, dir);
            assert_eq!(original.map(a), candidate.map(b), "pick {seed}/{i}");
            check_anchor(&points, &fa, &fb, origin, dir);
            let left = RefCell::new(Vec::new());
            let right = RefCell::new(Vec::new());
            let p = old::pick_where(&fa, &points, origin, dir, |face, point| {
                left.borrow_mut().push((face, bits(point)));
                (face + i) % 3 != 0 && point.x <= mid * 0.75
            });
            let q = new::pick_where(&fb, &points, origin, dir, |face, point| {
                right.borrow_mut().push((face, bits(point)));
                (face + i) % 3 != 0 && point.x <= mid * 0.75
            });
            assert_eq!(p.map(a), q.map(b), "visibility {seed}/{i}");
            assert_eq!(left, right, "callback sequence {seed}/{i}");
            queries += 1;
            if let Some(h) = original {
                hits += 1;
                let limit = if i % 2 == 0 { 0.002 } else { mid * 2. };
                let lhs = old::mirror(&fa, &points, h, limit);
                let rhs = new::mirror(&fb, &points, candidate.unwrap(), limit);
                assert_eq!(lhs.map(a), rhs.map(b), "mirror {seed}/{i}");
                reflections += usize::from(lhs.is_some());
            }
        }
    }
    // Test a visibility cutoff on both sides of each 64-contact boundary.
    // The host must suppress accepted ties even within an incomplete batch.
    let points = [P::ZERO, P::X * 1.0e78, P::Y * 1.0e78];
    let origin = P::new(2.5e77, 2.5e77, 1.);
    let fa = vec![
        Original {
            vertices: [O(0), O(1), O(2)],
            slot: 0
        };
        4097
    ];
    let fb = vec![
        Candidate {
            vertices: [N(0), N(1), N(2)],
            slot: 0
        };
        4097
    ];
    let expected = old::pick(&fa, &points, origin, -P::Z).unwrap();
    assert_eq!(expected.normal, P::ZERO);
    check_anchor(&points, &fa, &fb, origin, -P::Z);
    assert_eq!(
        a(expected),
        b(new::pick(&fb, &points, origin, -P::Z).unwrap())
    );
    for stop in [0, 62, 63, 64, 65, 127, 128, 129, 4095, 4096, 4097] {
        let left = RefCell::new(Vec::new());
        let right = RefCell::new(Vec::new());
        let p = old::pick_where(&fa, &points, origin, -P::Z, |i, _| {
            left.borrow_mut().push(i);
            i >= stop
        });
        let q = new::pick_where(&fb, &points, origin, -P::Z, |i, _| {
            right.borrow_mut().push(i);
            i >= stop
        });
        assert_eq!(p.map(a), q.map(b), "batched ray at {stop}");
        assert_eq!(left, right, "batched callback sequence at {stop}");
        assert_eq!(right.borrow().len(), (stop + 1).min(fb.len()));
    }
    // Collinear and repeated vertices are skipped. In the equal-depth pair
    // vertex order differs, so a tie that picked the later face would change
    // the anchor even with the same world-space hit.
    let points = [P::ZERO, P::X, P::Y, P::X * 0.125];
    let ids = [[0, 0, 2], [0, 1, 3], [0, 1, 2], [0, 2, 1]];
    let fa = ids.map(|v| Original {
        vertices: v.map(O),
        slot: 0,
    });
    let fb = ids.map(|v| Candidate {
        vertices: v.map(N),
        slot: 0,
    });
    for p in [
        P::ZERO,
        P::X,
        P::Y,
        P::new(0.25, 0.75, 0.),
        P::new(-5e-11, 0.25, 0.),
        P::new(0.75, -5e-11, 0.),
        P::new(0.75, 0.25000000005, 0.),
        P::new(1.0, 1.0, 0.),
    ] {
        check_anchor(&points, &fa, &fb, p + P::Z, -P::Z);
        check_anchor(&points, &fa[..2], &fb[..2], p + P::Z, -P::Z);
    }
    assert!(hits > 1000 && reflections > 250);
    println!(
        "PASS {queries} rays with anchor coordinates and visibility callback order, {hits} direct and {reflections} reflected contacts"
    );
}

// Independent map accumulation from the original desktop. The plane
// changes between frames and clips only the new dab, never a prior mark.
fn legacy_stamp(
    patch: &Old,
    points: &[P],
    faces: &[Original],
    hits: [Option<Contact>; 2],
    radius: f64,
    section: Option<(usize, f32, bool)>,
    marks: &mut BTreeMap<usize, (f64, bool)>,
) {
    for (reverse, hit) in [false, true].into_iter().zip(hits) {
        let Some(h) = hit else { continue };
        for (i, w) in patch.footprint(&faces[h.face], h.point, points, radius) {
            if let Some((axis, d, flip)) = section {
                let diff = points[i][axis] as f32 - d;
                if if flip { diff > 0. } else { diff < 0. } {
                    continue;
                }
            }
            let old = marks.entry(i).or_insert((0., reverse));
            if w > old.0 {
                *old = (w, reverse);
            }
        }
    }
}

// The original editor picks a new source only once for a Move. Subsequent
// pointer positions (even over the opposite panel) change only its delta.
fn mouse_drags() {
    use ad_geometry::brush as original;
    use glam::{Mat4, Quat, Vec3, camera::rh::proj::directx};
    let pts = [
        P::new(-0.2, 0., 0.1),
        P::new(-0.16, 0., 0.1),
        P::new(-0.2, 0.04, 0.1),
        P::new(0.2, 0., 0.1),
        P::new(0.16, 0., 0.1),
        P::new(0.2, 0.04, 0.1),
    ];
    let ids = [[0, 1, 2], [3, 5, 4]];
    let fa = ids.map(|vertices| Original {
        vertices: vertices.map(O),
        slot: 0,
    });
    let fb = ids.map(|vertices| Candidate {
        vertices: vertices.map(N),
        slot: 0,
    });
    let old = Old::new(&fa, &pts);
    let new = New::new(&fb, &pts);
    let graph = new.graph().unwrap();
    let locks = BTreeSet::from([1, 5]);
    let mask = [false, true, false, false, false, true];
    let h = Contact {
        point: pts[0],
        normal: P::Z,
        ..Default::default()
    };
    let raw = original::Contact {
        face: 0,
        point: h.point,
        normal: h.normal,
        depth: 0.,
    };
    let radius = 0.078;
    let other = original::mirror(&fa, &pts, raw, 0.03).unwrap();
    let reflected = Contact {
        face: other.face,
        point: other.point,
        normal: other.normal,
        depth: other.depth,
    };
    let start = [122.67f32, 113.17];
    let mut xyz = 0;
    for seed in 0..96 {
        let eye = Vec3::new(1.1 + 0.017 * seed as f32, 0.81, 3.2);
        let projection = if seed % 2 == 0 {
            directx::perspective(0.57, 1.77, 0.025, 18.)
        } else {
            directx::orthographic(-1.3, 1.3, -1.7, 1.7, 0.001, 16.)
        };
        let rotation = Quat::from_rotation_y(seed as f32 * 0.0123) * Quat::from_rotation_x(-0.2);
        let m = projection * Mat4::from_rotation_translation(rotation, eye).inverse();
        let z = m.project_point3(h.point.as_vec3()).z;
        let mirror = seed % 3 != 0;
        let mut rows = Vec::new();
        let mut live = Vec::new();
        let mut marks = BTreeMap::new();
        legacy_stamp(
            &old,
            &pts,
            &fa,
            [Some(h), mirror.then_some(reflected)],
            radius,
            None,
            &mut marks,
        );
        for at in 0..9 {
            let cursor = [start[0] + 12.31 * at as f32, start[1] - 7.409 * at as f32];
            let view = Pointer {
                matrix: m.to_cols_array(),
                mid: [412.3, 210.9],
                size: [802.6, 378.4],
                cursor,
            };
            let world = |p: [f32; 2]| {
                m.as_dmat4().inverse().project_point3(P::new(
                    (2. * (p[0] - view.mid[0]) / view.size[0]) as f64,
                    (-2. * (p[1] - view.mid[1]) / view.size[1]) as f64,
                    z as f64,
                ))
            };
            let expected = old.sculpt(&pts, &marks, &locks, A::Move(world(cursor) - world(start)));
            let hit = match at {
                0 => Some(h),
                1..=4 => None,
                _ => Some(Contact { point: pts[1], ..h }),
            };
            let result = graph
                .frame(
                    (&pts, &fb),
                    &new.normals,
                    Area::new([hit, None], radius, [0.; 4], mirror),
                    Stamp::Drag(view, start, h.point, at == 0),
                    &mask,
                    &mut rows,
                )
                .unwrap()
                .unwrap();
            assert_eq!(marks.len(), rows.len());
            xyz += coords(&expected, &result, "drag", seed);
            let mut fresh = vec![P::NAN; pts.len()];
            let result = graph
                .frame(
                    (&pts, &fb),
                    &[],
                    Area::new([hit, None], radius, [0.; 4], mirror).gesture(
                        Tool::Move,
                        false,
                        1.,
                        0.5,
                    ),
                    Stamp::Preview(view, start, h.point, at == 0, &mut fresh),
                    &mask,
                    &mut live,
                )
                .unwrap();
            assert!(result.is_none());
            assert_eq!(live.len(), marks.len());
            coords(&expected, &fresh, "live drag", seed);
        }
    }
    for (tool, paused, count) in [
        (Tool::Freeze, false, 6),
        (Tool::Freeze, true, 3),
        (Tool::Thaw, false, 6),
        (Tool::Thaw, true, 3),
        (Tool::Paint, false, 3),
        (Tool::Paint, true, 3),
    ] {
        let mut live = Vec::new();
        let mut display = [P::ONE; 6];
        let frame = graph
            .frame(
                (&pts, &fb),
                &[],
                Area::new([Some(h), None], radius, [0.; 4], true).gesture(tool, paused, 1., 0.5),
                Stamp::Preview(Pointer::default(), start, h.point, false, &mut display),
                &mask,
                &mut live,
            )
            .unwrap();
        assert!(frame.is_none());
        assert_eq!(display, [P::ONE; 6]);
        assert_eq!(live.len(), count);
    }
    for (tool, count) in [(Stamp::Paint, 3), (Stamp::Mark, 6)] {
        let mut rows = Vec::new();
        let result = graph
            .frame(
                (&pts, &fb),
                &[],
                Area::new([Some(h), None], radius, [0.; 4], true),
                tool,
                &mask,
                &mut rows,
            )
            .unwrap();
        assert!(result.is_none());
        assert_eq!(rows.len(), count);
    }
    println!(
        "864 perspective and orthographic drags, {xyz} coordinates exact, paint and freeze mirroring"
    );
}

fn direct_strokes() {
    let mut total = 0;
    for seed in 0..96 {
        let (points, fa, fb) = grid(7 + seed as u32 % 21, seed);
        let old = Old::new(&fa, &points);
        let new = New::new(&fb, &points);
        let graph = new.graph().unwrap();
        let frozen: BTreeSet<_> = (0..points.len()).step_by(9).chain([usize::MAX]).collect();
        let mask: Vec<_> = (0..points.len()).map(|i| frozen.contains(&i)).collect();
        let mut expected = BTreeMap::new();
        let mut actual = Vec::new();
        let mut live = Vec::new();
        let mut rng = 777 + seed as u64;
        for frame in 0..16 {
            let face = random(&mut rng) % fa.len();
            let [a, b, _] = fa[face].vertices.map(|id| points[id.0 as usize]);
            let h = Contact {
                face,
                point: a,
                ..Default::default()
            };
            let other = Contact { point: b, ..h };
            let hits = match frame % 5 {
                0 => [None, Some(h)],
                1 => [Some(h), Some(h)],
                2 => [Some(h), None],
                3 => [None, None],
                _ => [Some(h), Some(other)],
            };
            let radius = if frame == 14 {
                f64::MAX
            } else {
                a.distance(b) * 2.5
            };
            let axis = frame % 3;
            let offset = a[axis] as f32;
            let flip = frame % 2 == 0;
            let clip = (frame % 4 != 0).then_some((axis, offset, flip));
            let mut plane = [0.; 4];
            if clip.is_some() {
                plane[axis] = if flip { -1. } else { 1. };
                plane[3] = -plane[axis] * offset;
            }
            legacy_stamp(&old, &points, &fa, hits, radius, clip, &mut expected);
            let delta = P::new(0.13, -0.23, 0.07);
            let (left, right) = match frame % 3 {
                0 => (A::Move(delta), Stamp::Move(delta)),
                1 => (A::Offset(-0.2), Stamp::Offset(-0.2)),
                _ => (A::Smooth(0.51), Stamp::Smooth(0.51)),
            };
            let result = graph
                .frame(
                    (&points, &fb),
                    &new.normals,
                    Area::new(hits, radius, plane, false),
                    right,
                    &mask,
                    &mut actual,
                )
                .unwrap()
                .unwrap();
            assert_eq!(actual.len(), expected.len());
            for ((&i, &(w, rev)), s) in expected.iter().zip(&actual) {
                assert_eq!(
                    (i, w.to_bits(), rev as u8, frozen.contains(&i) as u8),
                    (
                        s.vertex as usize,
                        s.falloff.to_bits(),
                        s.reflected,
                        s.frozen
                    )
                );
            }
            let original = old.sculpt(&points, &expected, &frozen, left);
            total += coords(&original, &result, "direct", seed);
            let (tool, intent) = match frame % 3 {
                0 => (Tool::Inflate, A::Offset(2.51 * 0.001)),
                1 => (Tool::Deflate, A::Offset(-2.51 * 0.001)),
                _ => (Tool::Smooth, A::Smooth(0.51)),
            };
            let reference = old.sculpt(&points, &expected, &frozen, intent);
            let mut display = vec![P::NAN; points.len()];
            let replay = graph
                .frame(
                    (&points, &fb),
                    if tool == Tool::Smooth {
                        &[]
                    } else {
                        &new.normals
                    },
                    Area::new(hits, radius, plane, false).gesture(tool, false, 2.51, 0.51),
                    Stamp::Preview(
                        Pointer::default(),
                        [0.; 2],
                        P::ZERO,
                        frame == 0,
                        &mut display,
                    ),
                    &mask,
                    &mut live,
                )
                .unwrap();
            assert!(replay.is_none());
            coords(&reference, &display, "live tool change", seed);
            // The original finish() checked empty samples and equality
            // before face orientation, then pose identity before the frame.
            use new_domain::kernel::brush::stroke::{Release, StrokeFinish};
            let inverted = fa.iter().any(|f| {
                let area = |p: &[P]| ad_geometry::area_vector(ad_geometry::triangle(f, p));
                let normal = area(&points);
                normal.length_squared() > 1e-28 && normal.dot(area(&original)) <= 0.
            });
            for tool in 1..=7 {
                let bits = seed * 16 + frame;
                let q = StrokeFinish {
                    hits: if bits % 19 == 0 { 0 } else { expected.len() },
                    tool,
                    animated: (bits & 1 != 0).into(),
                    paused: (bits & 2 != 0).into(),
                    profile: (bits & 4 != 0).into(),
                    matched: (bits & 8 != 0).into(),
                    frame: (bits & 16 != 0).into(),
                    weighted: (bits & 32 != 0).into(),
                    reference: 0,
                };
                let draft = if bits & 64 != 0 {
                    &fb[..fb.len() - 1]
                } else {
                    &fb
                };
                let baseline = if q.hits == 0 {
                    (Release::Keep, "No vertices in range. Increase the radius.")
                } else if tool == 7 {
                    (Release::Paint, "")
                } else if tool == 5 {
                    (Release::Freeze, "")
                } else if tool == 6 {
                    (Release::Thaw, "")
                } else if original == points {
                    (Release::Keep, "No displacement")
                } else if inverted {
                    (
                        Release::Reject,
                        "Stroke would invert a triangle. Reduce the displacement.",
                    )
                } else if q.animated == 0 {
                    (
                        Release::Shape,
                        if q.weighted == 0 {
                            "Shape updated."
                        } else {
                            "Shape changed. Recheck weights and motion."
                        },
                    )
                } else if q.profile == 0 {
                    (Release::Reject, "Missing body")
                } else if q.paused == 0 || q.matched == 0 || draft != fb {
                    (
                        Release::Reject,
                        "Changed body, topology or pose. Start a new stroke.",
                    )
                } else if q.frame == 0 {
                    (Release::Reject, "Missing frame")
                } else {
                    (Release::Pose, "")
                };
                let (action, note) = q.review(&points, &result, &fb, draft).unwrap();
                assert_eq!(
                    (action, note.as_str()),
                    baseline,
                    "seed={seed} frame={frame} tool={tool}"
                );
                if action == Release::Pose {
                    let rest = StrokeFinish { reference: 1, ..q };
                    let (action, note) = rest.review(&points, &result, &fb, draft).unwrap();
                    assert_eq!(
                        (action, note.as_str()),
                        (
                            Release::Shape,
                            "Updated the reference shape. Scan motion again."
                        )
                    );
                }
            }
        }
    }
    println!(
        "1536 direct brush frames, 10752 release decisions and {total} sculpt coordinates exact"
    );
}

fn differential() {
    let (mut checked, mut weights, mut ids, mut xyz) = (0, 0, 0, 0);
    for seed in 0..144 {
        let w = 3 + (seed * 13 % 25) as u32;
        let (points, fa, fb) = grid(w, seed);
        let end = if seed % 19 == 0 {
            0
        } else if seed % 3 == 0 {
            fa.len() * 2 / 3
        } else {
            fa.len()
        };
        // A fallback must not turn a rejected adjacency into a passing comparison.
        new_domain::kernel::brush::Graph::new(&fb[..end], points.len()).unwrap();
        let a = Old::new(&fa[..end], &points);
        let b = New::new(&fb[..end], &points);
        for id in (0..=points.len()).chain([usize::MAX]) {
            assert_eq!(a.neighbors(id), b.neighbors(id), "{seed} {id}");
            ids += a.neighbors(id).unwrap_or_default().len();
        }
        xyz += coords(&a.normals, &b.normals, "normals", seed);
        let mut state = 57398325 + seed as u64;
        for r in 0..40 {
            let i = random(&mut state) % fa.len();
            let [x, y, z] = fa[i].vertices.map(|v| points[v.0 as usize]);
            let p = if r % 2 == 0 {
                x
            } else {
                x * 0.155 + y * 0.345 + z * 0.5
            };
            let d = p.distance(y);
            let radius = match r {
                0 => 0.,
                1 => -1.,
                2 => f64::INFINITY,
                3 => f64::NAN,
                4 => d,
                5 => d.next_up(),
                6 => d.next_down(),
                7 => f64::MAX,
                8 => f64::MIN_POSITIVE,
                _ => d * (random(&mut state) % 50) as f64 * 0.2,
            };
            let left = a.footprint(&fa[i], p, &points, radius);
            let right = b.footprint(&fb[i], p, &points, radius);
            assert_eq!(left.len(), right.len(), "seed {seed} r {r}");
            for (&i, &weight) in &left {
                assert_eq!(
                    weight.to_bits(),
                    right[&i].to_bits(),
                    "seed {seed} r {r} i {i}"
                );
            }
            checked += 1;
            weights += left.len();
        }
        let sample: BTreeMap<_, _> = (0..points.len())
            .filter(|i| i % 3 != 0)
            .map(|i| (i, (((i % 31) as f64 - 4.) / 19., i % 5 == 0)))
            .collect();
        let frozen: BTreeSet<_> = (0..points.len()).filter(|i| i % 11 == 0).collect();
        let v = P::new(-0.002, 0.005, 0.007);
        for (u, t, label) in [
            (A::Move(v), B::Move(v), "move"),
            (A::Offset(-0.0007), B::Offset(-0.0007), "offset"),
            (A::Smooth(0.61), B::Smooth(0.61), "smooth"),
        ] {
            xyz += coords(
                &a.sculpt(&points, &sample, &frozen, u),
                &b.sculpt(&points, &sample, &frozen, t),
                label,
                seed,
            );
        }
        for (count, k) in [
            (end, 0.72),
            (fa.len(), 2.34),
            (fa.len() / 2, -1.2),
            (0, 0.6),
        ] {
            xyz += coords(
                &a.relax(&fa[..count], &points, &sample, &frozen, k),
                &b.relax(&fb[..count], &points, &sample, &frozen, k),
                "relax",
                seed,
            );
        }
    }
    println!(
        "144 patch sets, {ids} links, {checked} footprints, {weights} weights, {xyz} coordinates exact"
    );
}
// Compare the entire source lookup and connected paint falloff. The
// original ordered key is independent of slot. Duplicates select its last
// occurrence. Unordered triples fail in place, before later valid hits.
fn source_hits(points: &[P], fa: &[Original], fb: &[Candidate]) {
    use new_domain::kernel::brush::stroke;
    for count in [1, 1024] {
        let request: Vec<_> = (0..count)
            .map(|i| {
                let vertices = fa[(i * 677 + 29) % fa.len()].vertices.map(|v| v.0);
                let t = i as f64 / count as f64;
                stroke::Hit {
                    vertices,
                    bary: [1. - t, -0., t],
                }
            })
            .collect();
        let path = stroke::plan(
            "target",
            stroke::Input {
                delta: P::ZERO,
                radius: 25.,
                amount: 1.,
                weight: 1.,
                bone: 0,
                bones: 1,
                hits: count,
                through: 0,
                island: 0,
                ..Default::default()
            },
        )
        .unwrap();
        let old = || {
            let patch = Old::new(fa, points);
            let lookup: std::collections::HashMap<_, _> = fa
                .iter()
                .enumerate()
                .map(|(i, f)| (f.vertices.map(|v| v.0), i))
                .collect();
            let mut selected = BTreeMap::new();
            for hit in &request {
                let f = &fa[lookup[&hit.vertices]];
                let [a, b, c] = ad_geometry::triangle(f, points);
                let [u, v, w] = hit.bary;
                let center = a * u + b * v + c * w;
                for (i, weight) in patch.footprint(f, center, points, 0.025) {
                    let s = selected.entry(i).or_insert(0.0_f64);
                    *s = s.max(weight);
                }
            }
            selected
        };
        let run = |hits: &[stroke::Hit]| path.apply((points, fb), hits, &[], &BTreeSet::new());
        let new = || run(&request).unwrap();
        let expected = old();
        assert!(!expected.is_empty());
        let result = new();
        assert_eq!(result.weights.len(), points.len());
        for (i, w) in result.weights.iter().enumerate() {
            assert_eq!(
                expected.get(&i).copied().unwrap_or(-1.).to_bits(),
                w.to_bits()
            );
        }
        let mut missing = request.clone();
        let mut reversed = missing[count / 2].vertices;
        reversed.swap(0, 1);
        assert!(fa.iter().all(|f| f.vertices.map(|v| v.0) != reversed));
        missing[count / 2].vertices = reversed;
        assert!(
            matches!(run(&missing), Err(stroke::Failure::Detail(msg)) if msg == "The surface changed. Start a new stroke.")
        );
        measure(&format!("paint falloff {count} hits"), 1, old, new);
    }
}

// Compare the single-call Studio transaction to the old public operations,
// including the original leader lookup and freeze semantics. Model one dab
// at the first corner so its centre is independent of barycentric rounding.
fn studio_strokes() {
    use new_domain::kernel::brush::stroke;
    let mut xyz = 0;
    let mut selected = 0;
    let mut welded = 0;
    for (seed, through) in (0..144).flat_map(|i| [(i, false), (i, true)]) {
        let (mut points, mut old, mut new) = grid(3 + (seed * 13 % 25) as u32, seed);
        // Detach one triangle into its own set of source IDs as at a UV cut.
        let face = seed * 13 % old.len();
        if seed % 2 == 0 {
            for j in 0..3 {
                let p = points[old[face].vertices[j].0 as usize];
                old[face].vertices[j] = O(points.len() as u32);
                new[face].vertices[j] = N(points.len() as u32);
                points.push(p);
            }
        }
        let roots = ad_geometry::brush::sculpt_points(&old, &points);
        let leaders = new_geometry::brush::sculpt_points(&new, &points);
        assert_eq!(roots, leaders);
        welded += roots.iter().enumerate().filter(|(i, r)| *i != **r).count();
        let panel = old
            .iter()
            .map(|f| Original {
                vertices: f.vertices.map(|i| O(roots[i.0 as usize] as u32)),
                slot: f.slot,
            })
            .collect::<Vec<_>>();
        let source = new[face].vertices.map(|v| v.0);
        let center = points[source[0] as usize];
        let hit = stroke::Hit {
            vertices: source,
            bary: [1., 0., 0.],
        };
        let patch = Old::new(&panel, &points);
        let frozen = (0..points.len())
            .filter(|&i| (i + seed) % 11 == 0)
            .collect::<BTreeSet<_>>();
        let pinned = frozen.iter().map(|&i| roots[i]).collect();
        let island = !through && seed % 4 < 2;
        let mut sample = BTreeMap::new();
        if through {
            // Studio's through-cloth path in the reference editor deliberately
            // sees disconnected panels. Each welded group contributes once.
            let radius = 0.125;
            for (i, point) in points.iter().enumerate() {
                let d = point.distance_squared(center);
                if roots[i] == i && d < radius * radius {
                    let t = d.sqrt() / radius;
                    sample.insert(i, ((1. - t).powi(2) * (1. + 2. * t), false));
                }
            }
        } else if island {
            let mut queue = vec![roots[source[0] as usize]];
            while let Some(i) = queue.pop() {
                if sample.insert(i, (1., false)).is_none() {
                    queue.extend_from_slice(patch.neighbors(i).unwrap_or_default());
                }
            }
        } else {
            for (i, w) in patch.footprint(&panel[face], center, &points, 0.125) {
                sample.insert(i, (w, false));
            }
        }
        assert!(!sample.is_empty());
        selected += sample.len();
        let delta = P::new(-0.02, 0.008, 0.001);
        for tool in ["move", "deflate", "smooth", "relax", "freeze", "thaw"] {
            let path = stroke::plan(
                tool,
                stroke::Input {
                    delta,
                    radius: 125.,
                    amount: 2.,
                    weight: 0.71,
                    bone: 1,
                    bones: 2,
                    hits: 1,
                    through: through.into(),
                    island: island.into(),
                    ..Default::default()
                },
            )
            .unwrap();
            let result = path
                .apply(
                    (&points, &new),
                    std::slice::from_ref(&hit),
                    &[],
                    &frozen,
                )
                .unwrap();
            assert_eq!(result.leaders, leaders);
            assert_eq!(
                result.graph.is_some(),
                !through || matches!(tool, "smooth" | "relax")
            );
            if let Some(graph) = &result.graph {
                for i in 0..points.len() {
                    assert_eq!(graph.neighbors(i), patch.neighbors(i));
                }
            }
            let selection = matches!(tool, "freeze" | "thaw");
            for (i, &weight) in result.weights.iter().enumerate() {
                let id = if selection { roots[i] } else { i };
                let expected = sample.get(&id).map_or(-1., |&(w, _)| w);
                assert_eq!(
                    weight.to_bits(),
                    expected.to_bits(),
                    "falloff {seed} {i} {tool}"
                );
            }
            if selection {
                assert!(result.points.is_empty());
                assert!(matches!(
                    (tool, result.edit),
                    ("freeze", stroke::Edit::Freeze) | ("thaw", stroke::Edit::Thaw)
                ));
                continue;
            }
            let mut expected = match tool {
                "move" => patch.sculpt(&points, &sample, &pinned, A::Move(delta)),
                "deflate" => patch.sculpt(&points, &sample, &pinned, A::Offset(-0.002)),
                "smooth" => patch.sculpt(&points, &sample, &pinned, A::Smooth(0.71)),
                "relax" => patch.relax(&panel, &points, &sample, &pinned, 0.71),
                _ => unreachable!(),
            };
            for (i, &root) in roots.iter().enumerate() {
                expected[i] = expected[root];
            }
            xyz += coords(&expected, &result.points, tool, seed);
            // The original Studio checked equality before looking for a
            // reversed face. Compare admission as well as the raw trial.
            let inverted = || {
                old.iter().any(|f| {
                    let area = |p: &[P]| ad_geometry::area_vector(ad_geometry::triangle(f, p));
                    let normal = area(&points);
                    normal.length_squared() > 1e-28 && normal.dot(area(&expected)) <= 0.
                })
            };
            if expected == points {
                if tool == "relax" {
                    assert!(matches!(result.edit, stroke::Edit::Border));
                } else {
                    assert!(matches!(result.edit, stroke::Edit::Still));
                }
            } else if inverted() {
                assert!(matches!(result.edit, stroke::Edit::Inverted));
            } else {
                assert!(matches!(result.edit, stroke::Edit::Sculpt));
            }
        }
    }
    assert!(welded > 0);
    println!(
        "1728 Studio strokes, {welded} welded copies, {selected} sampled points, {xyz} coordinates exact"
    );
}

// Cut a single vertical seam or split all corners. Both timings include
// exact-position indexing, not just the union of the qualified edges.
fn benchmark_seams(w: u32, split_all: bool) {
    let (grid, mut fa, mut fb) = grid(w, 1);
    let mut points = if split_all { Vec::new() } else { grid.clone() };
    if !split_all {
        points.extend((0..w).map(|row| grid[(row * w + w / 2) as usize]));
    }
    for (a, b) in fa.iter_mut().zip(&mut fb) {
        let right = a.vertices.iter().any(|id| id.0 % w > w / 2);
        for (u, v) in a.vertices.iter_mut().zip(&mut b.vertices) {
            if split_all {
                points.push(grid[u.0 as usize]);
                u.0 = points.len() as u32 - 1;
            } else if right && u.0 % w == w / 2 {
                u.0 = w * w + u.0 / w;
            }
            v.0 = u.0;
        }
    }
    let old = || ad_geometry::brush::sculpt_points(&fa, &points);
    let new = || new_geometry::brush::sculpt_points(&fb, &points);
    let (ids, actual) = new_geometry::brush::point_groups(&fb, &points, true);
    let mut direct = vec![usize::MAX; ids.len()];
    new_domain::kernel::brush::stitch(&fb, &ids, &mut direct).unwrap();
    assert_eq!(direct, actual);
    assert_eq!(actual, old());
    assert_eq!(
        actual.iter().enumerate().filter(|(i, v)| *i == **v).count(),
        grid.len()
    );
    measure(
        &format!("sculpt_points {} to {}", points.len(), grid.len()),
        1,
        old,
        new,
    );
}

fn benchmark(w: u32) {
    let (points, fa, fb) = grid(w, 1);
    let i = (fa.len() / 2) + (w as usize / 2);
    let p = points[fa[i].vertices[0].0 as usize];
    let a = Old::new(&fa, &points);
    let b = New::new(&fb, &points);
    println!("{} vertices {} triangles", points.len(), fa.len());
    source_hits(&points, &fa, &fb);
    measure(
        "Patch::new",
        1,
        || Old::new(&fa, &points),
        || New::new(&fb, &points),
    );
    for (r, n) in [(0.040, 500), (0.150, 50), (0.450, 5), (1.2, 1)] {
        let expected = a.footprint(&fa[i], p, &points, r);
        assert_eq!(expected, b.footprint(&fb[i], p, &points, r));
        measure(
            &format!("stamp {}", expected.len()),
            n,
            || a.footprint(&fa[i], p, &points, r),
            || b.footprint(&fb[i], p, &points, r),
        );
    }
    let hit = Contact {
        face: i,
        point: p,
        ..Default::default()
    };
    let hits = [
        Some(hit),
        Some(Contact {
            face: i + 1,
            point: points[fa[i + 1].vertices[1].0 as usize],
            ..hit
        }),
    ];
    let mut old = BTreeMap::new();
    let mut marks = Vec::new();
    let graph = b.graph().unwrap();
    let mask = BTreeSet::new();
    measure(
        "direct paired dabs + smooth",
        3,
        || {
            legacy_stamp(&a, &points, &fa, hits, 0.45, None, &mut old);
            a.sculpt(&points, &old, &mask, A::Smooth(0.41))
        },
        || {
            graph
                .frame(
                    (&points, &fb),
                    &b.normals,
                    Area::new(hits, 0.45, [0.; 4], false),
                    Stamp::Smooth(0.41),
                    &[],
                    &mut marks,
                )
                .unwrap()
                .unwrap()
        },
    );
    let samples = a
        .footprint(&fa[i], p, &points, 0.15)
        .into_iter()
        .map(|(i, f)| (i, (f, false)))
        .collect();
    let frozen = BTreeSet::new();
    measure(
        "smooth",
        10,
        || a.sculpt(&points, &samples, &frozen, A::Smooth(0.41)),
        || b.sculpt(&points, &samples, &frozen, B::Smooth(0.41)),
    );
    measure(
        "relax",
        1,
        || a.relax(&fa, &points, &samples, &frozen, 0.7),
        || b.relax(&fb, &points, &samples, &frozen, 0.7),
    );
}
pub fn compare() {
    seams();
    pointer();
    differential();
    direct_strokes();
    mouse_drags();
    studio_strokes();
    println!("Brush timing, three warm-ups, 31 alternating paired samples, nearest-rank p95");
    benchmark_seams(256, false);
    benchmark_seams(96, true);
    benchmark(256);
}
