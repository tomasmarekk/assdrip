//! Both the geometric branch and the full placement are tested through
//! the original private Studio functions, using synthetic meshes and rigs.
use super::{DVec3, Fixture, candidate, original};

type Bind = Vec<(String, DVec3)>;

fn pair(count: u32, height: f64) -> (Fixture, Bind) {
    let mut f = Fixture::default();
    let mut rig = Vec::new();
    let rotation = glam::DMat3::from_rotation_x(0.42) * glam::DMat3::from_rotation_y(-0.15);
    for (sign, side) in [(1., "l"), (-1., "r")] {
        let centers = [
            [0., 0., 0.],
            [-0.04, -0.05, 0.02],
            [-0.018, -0.08, 0.],
            [-0.006, -0.085, 0.],
            [0.006, -0.082, 0.],
            [0.018, -0.078, 0.],
        ]
        .map(|[x, y, z]| DVec3::new(sign * (0.30 + x), y, z));
        for i in [3, 0, 2, 5, 4, 1] {
            let radius = if i == 0 { 0.016 } else { 0.005 };
            let k = f.points.len() as u32;
            f.points.push(centers[i] + DVec3::Y * 0.001);
            for j in 0..count {
                let t = f64::from(j) * std::f64::consts::TAU / f64::from(count);
                f.points
                    .push(centers[i] + DVec3::new(t.cos(), 0., t.sin()) * radius);
                f.faces.push([k, k + 1 + j, k + 1 + (j + 1) % count]);
            }
        }
        let names = [
            ("hand", "lowerarm"),
            ("thumb_02", "thumb_03"),
            ("index_01", "index_02"),
            ("middle_01", "middle_02"),
            ("ring_01", "ring_02"),
            ("pinky_01", "pinky_02"),
        ];
        for (i, (a, b)) in names.into_iter().enumerate() {
            let p = rotation * centers[i] * height + DVec3::new(0.02 * sign, 0.8, 0.12);
            let d = DVec3::new(-0.001 * sign, 0.009, 0.0007 * i as f64);
            rig.push((format!("{a}_{side}"), p + d * 0.8));
            rig.push((format!("{b}_{side}"), p - d));
        }
    }
    (f, rig)
}

fn placement(f: &Fixture, bones: &Bind, height: f64) -> bool {
    let a = original::gloves(f, bones, height);
    let b = candidate::gloves(f, bones, height);
    assert_eq!(a.is_some(), b.is_some());
    if let Some(expected) = a {
        let actual = b.unwrap();
        assert_eq!(
            expected.len(),
            f.points.iter().filter(|p| p.x != 0.).count()
        );
        assert_eq!(expected.len(), actual.len());
        for ((i, p), (j, q)) in expected.into_iter().zip(actual) {
            assert_eq!(i, j);
            assert_eq!(
                p.to_array().map(f64::to_bits),
                q.to_array().map(f64::to_bits),
                "vertex {i}, {p} vs {q}"
            );
        }
        true
    } else {
        false
    }
}

#[test]
fn paired_hands_match_bit_for_bit_across_chunks_and_uv_seams() {
    assert!(placement(&Fixture::default(), &Bind::new(), 1.));
    for n in [5, 8, 17, 341, 400] {
        for h in [1.32, 1.8, 2.1] {
            let (mut f, bones) = pair(n, h);
            assert!(placement(&f, &bones, h));
            f.faces.reverse();
            let id = f.points.len() as u32;
            f.points.push(f.points[1]);
            f.faces.last_mut().unwrap()[1] = id;
            assert!(placement(&f, &bones, h));
            // A signed-zero split reroutes a single rim through the
            // fan centre. It is still closed, but has a different fit.
            let welded = original::gloves(&f, &bones, h).unwrap();
            f.points[id as usize].z = -0.;
            assert!(placement(&f, &bones, h));
            assert_ne!(welded, original::gloves(&f, &bones, h).unwrap());
        }
    }
}

#[test]
fn cuff_size_and_median_plane_are_exact() {
    // At 0.13 the component still fits. Move just the unconnected
    // vertex one ULP further to reject it, on either hand.
    for sign in [-1., 1.] {
        let (mut f, bones) = pair(8, 1.8);
        let y = f.points.iter().map(|p| p.y).max_by(f64::total_cmp).unwrap() - 0.13;
        f.points.extend([DVec3::ZERO, DVec3::new(-0., 0.7, 0.)]);
        f.points.push(DVec3::new(0.30 * sign, y, 0.));
        assert!(placement(&f, &bones, 1.8));
        f.points.last_mut().unwrap().y = y.next_down();
        assert!(!placement(&f, &bones, 1.8));
    }
}

#[test]
fn a_large_glove_keeps_its_order_across_empty_and_partial_face_batches() {
    let (mut f, bones) = pair(1025, 1.74);
    let at = f.points.len() as u32;
    f.points.extend([DVec3::ZERO, DVec3::Y, DVec3::Z]);
    f.faces
        .splice(0..0, std::iter::repeat_n([at, at + 1, at + 2], 4096));
    assert!(placement(&f, &bones, 1.74));
    f.faces.reverse();
    assert!(placement(&f, &bones, 1.74));
    let end = f.faces.len();
    f.faces[end - 1][0] = 0;
    assert!(!placement(&f, &bones, 1.74));
}

#[test]
fn a_failure_on_either_hand_declines_the_pair() {
    for case in 0..8 {
        let (mut f, mut bones) = pair(8, 1.8);
        match case {
            0 => {
                f.faces.pop();
                // Removing two nonadjacent sectors leaves a branch
                // at the fan centre, unlike one missing sector.
                assert!(placement(&f, &bones, 1.8));
                f.faces.remove(f.faces.len() - 3);
            }
            1 => f.faces.push(f.faces[0]),
            2 => {
                bones.remove(7);
            }
            3 => {
                bones[2].1.x += 0.12;
            }
            4 => f.faces.truncate(f.faces.len() - 8),
            5 => f.faces.push([0, 1, 55]),
            6 => f.points[5].z += 0.21,
            _ => f.faces.push([1, 1, 1]),
        }
        assert!(!placement(&f, &bones, 1.8), "case {case}");
    }
}

fn cut(f: &Fixture, slots: &[u32], mask: &[bool], cancel: bool) -> Vec<bool> {
    let mut a = mask.to_vec();
    let mut b = mask.to_vec();
    let old = original::cut(f, slots, &mut a, cancel);
    let new = candidate::cut(f, slots, &mut b, cancel);
    assert_eq!(
        old.err().map(|e| e.to_string()),
        new.err().map(|e| e.to_string())
    );
    assert_eq!(a, b);
    b
}

fn panel(f: &mut Fixture, x: f64, w: f64, h: f64) {
    let k = f.points.len() as u32;
    f.points.extend(
        [
            [0., 0.],
            [w, 0.],
            [0., h],
            [0., -h],
            [w, h],
            [-w, 0.],
            [0., 0.],
            [w, -0.],
            [0., h],
        ]
        .map(|[a, b]| DVec3::new(x + a, b, 0.)),
    );
    f.faces
        .extend([[1, 0, 3], [2, 1, 4], [0, 2, 5], [0, 7, 8]].map(|t| t.map(|i| i + k)));
}

#[test]
fn oriented_wrist_cut_compares_every_mask_material_and_edge_length() {
    for w in [0.001, 0.003, 0.003000000000001] {
        for case in 0..6 {
            let mut f = Fixture::default();
            panel(&mut f, 0., w, 0.004);
            match case {
                1 => f.faces[3][0] = 6,
                2 => f.faces.push(f.faces[3]),
                3 => f.faces.push([0, 3, 7]),
                4 => f.faces[3].swap(1, 2),
                5 => f.faces[1].swap(1, 2),
                _ => (),
            }
            for slot in 0..3 {
                let mut slots = vec![0; f.faces.len()];
                slots[if slot == 2 { 1 } else { 3 }] = slot;
                for flags in 0..1 << f.faces.len() {
                    let mask: Vec<_> = (0..f.faces.len()).map(|i| flags & (1 << i) != 0).collect();
                    let actual = cut(&f, &slots, &mask, false);
                    if case == 0 && slot == 0 && flags == 7 {
                        assert_eq!(actual[3], w <= 0.003);
                    }
                }
            }
        }
    }
}

#[test]
fn an_island_straddling_batches_is_decided_only_after_its_last_face() {
    for count in [1, 2, 8, 9, 16] {
        let mut f = Fixture::default();
        for j in 0..1023 {
            panel(&mut f, j as f64 * 0.02 + 1., 0.001, 0.001);
        }
        let mut mask = [true, true, true, false].repeat(1023);
        let start = mask.len();
        let k = f.points.len() as u32;
        // A triangular fan with one selected, reversed half-edge on its
        // outer boundary and a pair of kept faces across each internal edge.
        f.points.push(DVec3::ZERO);
        for i in 0..=count {
            let t = std::f64::consts::PI * f64::from(i) / f64::from(count);
            f.points.push(DVec3::new(t.cos(), t.sin(), 0.) * 0.002);
        }
        for i in 0..count {
            f.faces.push([k, k + 1 + i, k + 2 + i]);
            mask.push(false);
        }
        let end = mask.len();
        for i in 0..=count + 1 {
            let j = (i + 1) % (count + 2);
            f.faces.push([k + j, k + i, f.points.len() as u32]);
            f.points.push(DVec3::Z * f64::from(i + 1));
            mask.push(true);
        }
        let slots = vec![0; mask.len()];
        assert_eq!(cut(&f, &slots, &mask, true), mask);
        let out = cut(&f, &slots, &mask, false);
        assert!(out[..start].iter().all(|&b| b));
        assert!(out[start..end].iter().all(|&b| b == (count <= 8)));
    }
}

#[test]
fn coincident_materials_and_split_signed_zeros_remain_independent() {
    let mut f = Fixture::default();
    let mut slots = Vec::new();
    let mut mask = Vec::new();
    // Coincident panels force one position to be reused in many slots.
    // Halve the eligible set by changing only the original vertex identity.
    for i in 0..1031 {
        panel(&mut f, 0., 0.003, 0.004);
        if i % 2 == 1 {
            f.faces.last_mut().unwrap()[0] += 6;
        }
        let slot = if i == 0 { u32::MAX } else { i };
        slots.extend([slot; 4]);
        mask.extend([true, true, true, false]);
    }
    let out = cut(&f, &slots, &mask, false);
    for (i, face) in out.chunks_exact(4).enumerate() {
        assert_eq!(face, [true, true, true, i % 2 == 0]);
    }
    // Empty and sparse selections must not leak marks across material slots.
    mask.fill(false);
    assert_eq!(cut(&f, &slots, &mask, false), mask);
    mask[4096] = true;
    assert_eq!(cut(&f, &slots, &mask, false), mask);
    assert_eq!(cut(&f, &slots, &mask, true), mask);
}

#[test]
fn repeated_faces_and_many_slots_share_a_small_position_array() {
    let mut f = Fixture::default();
    panel(&mut f, 0., 0.003, 0.004);
    for triangle in [[0, 0, 0], [0, 1, 2]] {
        f.faces = vec![triangle; 8193];
        let uniform = vec![u32::MAX; f.faces.len()];
        let distinct = (0..f.faces.len() as u32).collect::<Vec<_>>();
        for slots in [&uniform, &distinct] {
            for count in [0, 1, 255, 256, 257, 4096, 8192, 8193] {
                let mut mask = vec![false; f.faces.len()];
                mask[..count].fill(true);
                assert_eq!(cut(&f, slots, &mask, false), mask);
                assert_eq!(cut(&f, slots, &mask, true), mask);
            }
        }
    }
}
