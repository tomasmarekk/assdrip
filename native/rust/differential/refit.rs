//! Compare nearest points after repeated changes to the same BVH.
use glam::DVec3;
use std::{hint::black_box, sync::atomic::AtomicBool};

// A fan exercises multiple chunks of one incident list. Repeated,
// degenerate and reversed faces exercise all boundary classifications.
fn compare_surfaces() {
    use std::sync::atomic::AtomicBool;
    let stop = AtomicBool::new(false);
    let mut matched = 0;
    for n in [3u32, 7, 17, 256, 1023, 1024, 1025, 4097, 8193, 16385] {
        let mut points = vec![DVec3::ZERO];
        let mut faces = Vec::new();
        for i in 0..n {
            let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            points.push(DVec3::new(
                angle.cos(),
                angle.sin(),
                0.02 * (3.0 * angle).cos(),
            ));
            faces.push([0, i + 1, (i + 1) % n + 1]);
        }
        let (plain, current) = super::meshes(points.clone(), faces.clone());
        let index = new_geometry::Surface::build(&current, &stop).unwrap();
        assert_eq!(index.query_index().flags, vec![17; plain.faces.len()]);
        for i in (0..n as usize).step_by(9) {
            faces[i].swap(1, 2);
        }
        for i in (0..n as usize).step_by(7) {
            faces.extend([faces[i], [0, 0, i as u32 + 1]]);
        }
        let (mut old, mut new) = super::meshes(points, faces);
        for (i, (a, b)) in old.faces.iter_mut().zip(&mut new.faces).enumerate() {
            a.slot = (i % 5) as u32;
            b.slot = a.slot;
        }
        old.slots = 5;
        new.slots = 5;
        for i in 0..old.faces.len() * 3 - 1 {
            let normal = if (i / 3) % 7 == 1 {
                glam::Vec3::NEG_Z
            } else {
                glam::Vec3::Z
            };
            old.corners.push(ad_domain::Corner {
                normal,
                tangent: glam::Vec3::X,
                sign: 1.,
                uv: [glam::Vec2::ZERO; 4],
            });
            new.corners.push(new_domain::Corner {
                normal,
                tangent: glam::Vec3::X,
                sign: 1.,
                uv: [glam::Vec2::ZERO; 4],
            });
        }
        let mut queries = vec![DVec3::ZERO];
        for i in 0..128 {
            let k = 1 + i * (n as usize) / 128;
            let p = old.positions[k];
            queries.extend([
                p,
                p * 0.5,
                (p + old.positions[k % (n as usize) + 1]) * 0.5,
                p * 0.95 + DVec3::Z * 0.005,
            ]);
        }
        for mode in 0..3 {
            let a = match mode {
                0 => ad_geometry::Surface::build(&old, &stop),
                1 => ad_geometry::Surface::filtered(&old, &stop, |f| f.slot != 2),
                _ => ad_geometry::Surface::unsigned(&old, &stop),
            }
            .unwrap();
            let b = match mode {
                0 => new_geometry::Surface::build(&new, &stop),
                1 => new_geometry::Surface::filtered(&new, &stop, |f| f.slot != 2),
                _ => new_geometry::Surface::unsigned(&new, &stop),
            }
            .unwrap();
            let bits = |v: DVec3| v.to_array().map(f64::to_bits);
            for chunk in queries.chunks(256) {
                let mut hits =
                    vec![new_domain::kernel::nearest::SurfaceHit::default(); chunk.len()];
                assert!(b.query_index().query(chunk, true, &mut hits));
                for (&point, h) in chunk.iter().zip(hits) {
                    let before = a.nearest(point);
                    let after = new_geometry::Hit::from(h);
                    assert_eq!(
                        (before.face.0, before.ambiguous),
                        (after.face.0, after.ambiguous),
                        "fan {n}, mode {mode}, point {point:?}"
                    );
                    assert_eq!(bits(before.point), bits(after.point));
                    assert_eq!(bits(before.normal), bits(after.normal));
                    assert_eq!(bits(before.bary), bits(after.bary));
                    assert_eq!(before.distance.to_bits(), after.distance.to_bits());
                    matched += 1;
                }
            }
        }
    }
    println!("PASS {matched} signed surface queries on filtered, unsigned and conflicting fans");
    let (a, b) = super::grid(257);
    super::measure(
        "Surface::build 131072 faces",
        1,
        || ad_geometry::Surface::build(black_box(&a), &stop).unwrap(),
        || new_geometry::Surface::build(black_box(&b), &stop).unwrap(),
    );
}

// The original private tree cannot be inspected from outside the crate.
// Replay its recursive median walk on the original mesh. Check every
// published node, including exact bound bits and the order inside leaves.
fn check_tree(
    mesh: &ad_domain::Mesh,
    order: &mut [usize],
    tree: &new_domain::kernel::nearest::Index<'_>,
) {
    fn visit(
        mesh: &ad_domain::Mesh,
        order: &mut [usize],
        first: usize,
        nodes: &[new_domain::kernel::refit::Node],
        index: usize,
    ) -> usize {
        let node = &nodes[index];
        assert_eq!(node.range(), first..first + order.len());
        let points = |id: usize| ad_geometry::triangle(&mesh.faces[id], &mesh.positions);
        let mut low = DVec3::splat(f64::INFINITY);
        let mut high = -low;
        for &face in order.iter() {
            for p in points(face) {
                low = low.min(p);
                high = high.max(p);
            }
        }
        let bits = |p: DVec3| p.to_array().map(f64::to_bits);
        assert_eq!(bits(low), bits(node.low));
        assert_eq!(bits(high), bits(node.high));
        if order.len() <= 8 {
            assert_eq!(node.children(), None);
            return index + 1;
        }
        let axis = (high - low).max_position();
        let key = |i| {
            let [a, b, c] = points(i);
            a[axis] + b[axis] + c[axis]
        };
        let mid = order.len() / 2;
        order.select_nth_unstable_by(mid, |&a, &b| key(a).total_cmp(&key(b)).then(a.cmp(&b)));
        let (left, right) = order.split_at_mut(mid);
        let second = visit(mesh, left, first, nodes, index + 1);
        assert_eq!(node.children(), Some((index + 1, second)));
        visit(mesh, right, first + mid, nodes, second)
    }
    assert_eq!(visit(mesh, order, 0, tree.nodes, 0), tree.nodes.len());
    assert_eq!(order, tree.order);
}

fn compare_partitions() {
    let run = AtomicBool::new(false);
    let mut total = 0;
    let mut cases = 0;
    for n in (1..=130usize).chain([
        255, 256, 257, 511, 512, 513, 1023, 1024, 1025, 2047, 2048, 2049, 4095, 4096, 4097, 8191,
        8192, 8193, 16384, 16385, 65539,
    ]) {
        let mut ids = Vec::new();
        let mut points = Vec::new();
        for i in 0..n {
            let at = points.len() as u32;
            // Deliberate centroid ties, equal axis extents and signed zeros.
            let p = DVec3::new(
                (i % 7) as f64,
                ((i * 3) % 7) as f64,
                if i % 2 == 0 { -0. } else { 0. },
            );
            points.extend([p, p.with_x(p.x + 1.), p.with_y(p.y + 1.)]);
            ids.push([at, at + 1, at + 2]);
        }
        let (old, mut new) = super::meshes(points, ids);
        for (i, face) in new.faces.iter_mut().enumerate() {
            face.slot = (i % 91) as u32;
        }
        new.slots = 91;
        // Full and filtered cache, followed by sparse direct comparison.
        for stride in [1, 7, 13] {
            let mut selected = (0..n).step_by(stride).collect::<Vec<_>>();
            let surface = if stride == 1 {
                new_geometry::Surface::unsigned(&new, &run)
            } else {
                new_geometry::Surface::filtered(&new, &run, |face| {
                    face.slot.is_multiple_of(stride as u32)
                })
            }
            .unwrap();
            let tree = surface.query_index();
            check_tree(&old, &mut selected, &tree);
            total += tree.nodes.len();
            cases += 1;
        }
    }
    println!("PASS {cases} partitions, {total} exact preorder nodes and all leaf permutations");
}

pub fn compare() {
    compare_partitions();
    compare_surfaces();
    let stop = AtomicBool::new(false);
    let mut next = super::coordinates();
    for n in [32, 160] {
        let (old, new) = super::grid(n);
        let mut a = ad_geometry::Surface::unsigned(&old, &stop).unwrap();
        let mut b = new_geometry::Surface::unsigned(&new, &stop).unwrap();
        for step in 0..4 {
            let pose: Vec<_> = old
                .positions
                .iter()
                .map(|p| DVec3::new(p.x, p.y, p.z * (step as f64 - 2.) + 0.01 * next()))
                .collect();
            a.set_pose(pose.clone(), &stop).unwrap();
            b.set_pose(pose, &stop).unwrap();
            for _ in 0..256 {
                let p = DVec3::new(next(), next(), next());
                assert_eq!(
                    a.nearest_point(p).to_array().map(f64::to_bits),
                    b.nearest_point(p).to_array().map(f64::to_bits),
                    "BVH grid={n} pose={step} query={p:?}",
                );
            }
        }
        println!(
            "refit: {} faces, four poses, 1024 identical nearest points",
            old.faces.len()
        );
        super::measure(
            "set_pose with input clone",
            if n == 32 { 16 } else { 1 },
            || a.set_pose(black_box(old.positions.clone()), &stop).unwrap(),
            || b.set_pose(black_box(new.positions.clone()), &stop).unwrap(),
        );
    }
}
