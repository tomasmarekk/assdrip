//! Transfer a fitted garment between matching Full Body surfaces in bind space.
use super::*;
use ad_domain::{BoneId, VertexId};
use glam::DMat3;

struct Frame {
    axes: DMat3,
    lengths: DVec3,
}

fn frame(t: [DVec3; 3], i: usize, face: FaceId) -> Result<Frame> {
    let edge = t[(i + 1) % 3] - t[i];
    let other = t[(i + 2) % 3] - t[i];
    let length = edge.length();
    let area = edge.cross(other);
    let height = area.length() / length;
    if !(length > 1e-8 && height > 1e-8 && length.is_finite() && height.is_finite()) {
        return Err(Failure::CollapsedFace(face));
    }
    let x = edge / length;
    let z = area.normalize();
    Ok(Frame {
        axes: DMat3::from_cols(x, z.cross(x), z),
        lengths: DVec3::new(length, height, 1.),
    })
}

fn transport(hit: Hit, from: [DVec3; 3], to: [DVec3; 3], p: DVec3) -> Result<(DVec3, DMat3)> {
    // Use the same labelled edge in both bodies, even when their longest edges differ.
    let length = |i: usize| from[i].distance_squared(from[(i + 1) % 3]);
    let i = (0..3)
        .max_by(|&a, &b| length(a).total_cmp(&length(b)))
        .unwrap();
    let a = frame(from, i, hit.face)?;
    let b = frame(to, i, hit.face)?;
    if a.axes.z_axis.dot(b.axes.z_axis) <= 0. || a.axes.x_axis.dot(b.axes.x_axis) <= 0. {
        return Err(Failure::FlippedFrame(hit.face));
    }
    let base = DMat3::from_cols_array_2d(&to.map(|v| v.to_array())) * hit.bary;
    let local = a.axes.transpose() * (p - hit.point);
    Ok((
        base + b.axes * (local * (b.lengths / a.lengths)),
        b.axes * a.axes.transpose(),
    ))
}

pub struct Resized {
    pub points: Vec<DVec3>,
    pub adjusted: usize,
    pub largest_adjustment_mm: f64,
    /// Disconnected single-bone rigid islands retain both shape and bone.
    pub rigid: Vec<(BoneId, Vec<usize>)>,
}

pub fn island_bone(mesh: &Mesh, group: &[usize]) -> Option<BoneId> {
    let single = |i: usize| match mesh.skin.at(VertexId(i as u32))? {
        [one] if (one.weight - 1.).abs() < 1e-6 => Some(one.bone),
        _ => None,
    };
    let bone = single(group[0])?;
    group
        .iter()
        .all(|&i| single(i) == Some(bone))
        .then_some(bone)
}

pub fn matching_surface(a: &Mesh, b: &Mesh) -> bool {
    a.positions.len() == b.positions.len()
        && a.faces == b.faces
        && a.slots == b.slots
        && a.uv_sets > 0
        && a.uv_sets == b.uv_sets
        && a.corners.len() == a.faces.len() * 3
        && a.corners.len() == b.corners.len()
        && a.corners.iter().zip(&b.corners).all(|(x, y)| x.uv == y.uv)
}

/// Bind coordinates are immutable. Never assume that compatible rigs establish correspondence.
pub fn resize(
    surface: &Surface<'_>,
    target: &Mesh,
    garment: &Mesh,
    stop: &AtomicBool,
) -> Result<Resized> {
    check(stop)?;
    let source = surface.mesh;
    if !matching_surface(source, target) {
        return Err(Failure::SurfaceMismatch);
    }
    let map = |p: DVec3, index: usize| {
        let h = surface.nearest(p);
        if h.ambiguous {
            return Err(Failure::Unassigned(vec![index]));
        }
        let f = &source.faces[h.face.0 as usize];
        transport(
            h,
            triangle(f, &source.positions),
            triangle(f, &target.positions),
            p,
        )
    };
    let graph = Topology::build(garment);
    let rest = &garment.positions;
    let mut delta = vec![DVec3::ZERO; rest.len()];
    let mut rigid = vec![];
    let mut fixed = vec![false; rest.len()];
    let mut missing = vec![false; rest.len()];
    for group in graph.components {
        check(stop)?;
        if let Some(bone) = island_bone(garment, &group) {
            let center = group.iter().map(|&i| rest[i]).sum::<DVec3>() / group.len() as f64;
            let (new, rot) = map(center, group[0])?;
            for &i in &group {
                fixed[i] = true;
                delta[i] = new + rot * (rest[i] - center) - rest[i];
            }
            rigid.push((bone, group));
        } else {
            let mut anchors = 0;
            for (j, &i) in group.iter().enumerate() {
                if j % 256 == 0 {
                    check(stop)?;
                }
                match map(rest[i], i) {
                    Ok((mapped, _)) => {
                        delta[i] = mapped - rest[i];
                        anchors += 1;
                    }
                    Err(Failure::Unassigned(_)) => missing[i] = true,
                    Err(e) => return Err(e),
                }
            }
            if anchors == 0 {
                return Err(Failure::Unassigned(group));
            }
        }
    }
    // Reduce jumps across adjacent anchors while preserving each rigid island.
    let mut points = smooth_offsets(garment, &graph.adjacent, &delta, &fixed, &missing, stop)?;
    let before = points.clone();
    match protect_faces(garment, &mut points, &fixed, stop) {
        Err(Failure::NoConvergence) => {
            // Thin, overlapping folds can jump between two body surfaces.
            // Before attempting another local repair, spread the *motion*
            // of adjacent anchors in bind space. Never smooth the garment
            // positions themselves, which would erase stitching and pleats.
            let (lo, hi) = source
                .positions
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
                    (a.min(p.y), b.max(p.y))
                });
            for width in [0.014, 0.028, 0.056] {
                points = sample_motion(garment, &before, &fixed, width * (hi - lo), stop)?;
                match protect_faces(garment, &mut points, &fixed, stop) {
                    Ok(()) => break,
                    Err(Failure::NoConvergence) if width < 0.056 => continue,
                    Err(e) => return Err(e),
                }
            }
        }
        result => result?,
    }
    let corrections = points
        .iter()
        .zip(&before)
        .map(|(&a, &b)| a.distance(b) * 1000.);
    let adjusted = corrections.clone().filter(|&mm| mm > 1e-6).count();
    let largest_adjustment_mm = corrections.fold(0., f64::max);
    Ok(Resized {
        points,
        rigid,
        adjusted,
        largest_adjustment_mm,
    })
}

fn sample_motion(
    mesh: &Mesh,
    proposed: &[DVec3],
    rigid: &[bool],
    width: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    if !width.is_finite() || width < 1e-8 {
        return Err(Failure::InvalidInput);
    }
    let mut grid = HashMap::<glam::I64Vec3, (DVec3, f64)>::new();
    let corners = |point: DVec3| {
        let pos = point / width;
        let cell = pos.floor().as_i64vec3();
        let t = pos - pos.floor();
        (0..8).map(move |i| {
            let d = glam::I64Vec3::new(i & 1, (i >> 1) & 1, i >> 2);
            let w = DVec3::ONE - (t - d.as_dvec3()).abs();
            (cell + d, w.x * w.y * w.z)
        })
    };
    for (i, &p) in mesh.positions.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        if rigid[i] {
            continue;
        }
        for (key, w) in corners(p) {
            let (sum, total) = grid.entry(key).or_default();
            *sum += (proposed[i] - p) * w;
            *total += w;
        }
    }
    let mut moved = proposed.to_vec();
    for (i, &p) in mesh.positions.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        if rigid[i] {
            continue;
        }
        moved[i] = p + corners(p)
            .filter(|(_, w)| *w > 0.)
            .map(|(key, w)| {
                let (sum, total) = grid[&key];
                sum * (w / total)
            })
            .sum::<DVec3>();
    }
    Ok(moved)
}

/// Smooth neighbours' proposed offsets on each island. Pinned offsets stay exact.
pub fn relax_offsets(
    mesh: &Mesh,
    graph: &[Vec<usize>],
    delta: &[DVec3],
    fixed: &[bool],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    smooth_offsets(mesh, graph, delta, fixed, &[], stop)
}

fn smooth_offsets(
    mesh: &Mesh,
    graph: &[Vec<usize>],
    delta: &[DVec3],
    fixed: &[bool],
    missing: &[bool],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let n = mesh.positions.len();
    if graph.len() != n
        || fixed.len() != n
        || delta.len() != n
        || graph.iter().flatten().any(|&i| i >= n)
    {
        return Err(Failure::InvalidInput);
    }
    let diagonal = graph
        .iter()
        .enumerate()
        // Ambiguous hits have no positional target. Solve their displacements
        // harmonically from this cloth island, without pulling them toward
        // zero or choosing one of two equally close body surfaces.
        .map(|(i, row)| {
            if fixed[i] {
                0.
            } else if missing.get(i) == Some(&true) {
                row.len() as f64
            } else {
                row.len() as f64 + 1.
            }
        })
        .collect::<Vec<_>>();
    let mut points = mesh.positions.clone();
    for axis in 0..3 {
        let rhs = graph
            .iter()
            .enumerate()
            .map(|(i, row)| {
                if fixed[i] {
                    0.
                } else {
                    delta[i][axis]
                        + row
                            .iter()
                            .filter(|&&id| fixed[id])
                            .map(|&id| delta[id][axis])
                            .sum::<f64>()
                }
            })
            .collect::<Vec<_>>();
        let mut x = vec![0.; n];
        solve(graph, &diagonal, &rhs, &mut x, 300, stop)?;
        for (i, p) in points.iter_mut().enumerate() {
            p[axis] += if fixed[i] { delta[i][axis] } else { x[i] };
        }
    }
    Ok(points)
}

// Project the signed double area along its gradient. Edges shared by skinny
// triangles can need multiple sweeps, so recheck every face before returning.
fn protect_faces(
    mesh: &Mesh,
    points: &mut [DVec3],
    fixed: &[bool],
    stop: &AtomicBool,
) -> Result<()> {
    if points.len() != mesh.positions.len() || fixed.len() != points.len() {
        return Err(Failure::InvalidInput);
    }
    for _ in 0..80 {
        check(stop)?;
        let mut done = true;
        for (i, f) in mesh.faces.iter().enumerate() {
            let initial = area_vector(triangle(f, &mesh.positions));
            let size = initial.length();
            if size < 1e-14 {
                return Err(Failure::CollapsedFace(FaceId(i as u32)));
            }
            let n = initial / size;
            let [a, b, c] = triangle(f, points);
            let area = (b - a).cross(c - a).dot(n);
            if area >= size * 0.1 {
                continue;
            }
            if f.vertices.iter().all(|id| fixed[id.0 as usize]) {
                return Err(Failure::FlippedFrame(FaceId(i as u32)));
            }
            let mut gradient = [(b - c).cross(n), (c - a).cross(n), (a - b).cross(n)];
            for (g, id) in gradient.iter_mut().zip(f.vertices) {
                if fixed[id.0 as usize] {
                    *g = DVec3::ZERO;
                }
            }
            let norm = gradient.iter().map(|v| v.length_squared()).sum::<f64>();
            if norm < 1e-20 {
                return Err(Failure::CollapsedFace(FaceId(i as u32)));
            }
            let step = (size * 0.2 - area) / norm;
            for (id, g) in f.vertices.iter().zip(gradient) {
                points[id.0 as usize] += step * g;
            }
            done = false;
        }
        if done {
            return Ok(());
        }
    }
    Err(Failure::NoConvergence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Influence, Skin};
    use glam::{Vec2, Vec3};
    fn body() -> Mesh {
        Mesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            faces: vec![Face {
                vertices: [VertexId(0), VertexId(1), VertexId(2)],
                slot: 0,
            }],
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4]
                };
                3
            ],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; 4],
                influences: vec![],
            },
        }
    }
    #[test]
    fn ambiguous_edge_uses_nearby_cloth_anchors_but_not_an_unanchored_island() {
        let src = body();
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&src, &stop).unwrap();
        let mut dst = body();
        let offset = DVec3::new(0.1, 0.03, -0.02);
        for p in &mut dst.positions {
            *p += offset;
        }
        let mut cloth = body();
        cloth.positions = vec![
            DVec3::new(-0.02, 0.2, 0.01),
            DVec3::new(0.2, 0.2, 0.01),
            DVec3::new(0.1, 0.3, 0.01),
        ];
        assert!(surface.nearest(cloth.positions[0]).ambiguous);
        let resized = resize(&surface, &dst, &cloth, &stop).unwrap();
        for (i, p) in resized.points.iter().enumerate() {
            assert!(p.distance(cloth.positions[i] + offset) < 1e-8);
        }
        for p in &mut cloth.positions {
            p.x -= 0.5;
        }
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::Unassigned(_))
        ));
    }

    #[test]
    fn neighboring_panels_share_motion_without_moving_pinned_trim() {
        let stop = AtomicBool::new(false);
        let mut mesh = body();
        let p = DVec3::new(-0.02, 0.015, 0.);
        mesh.positions = vec![p, p, p, p + DVec3::X];
        let proposal = vec![
            p + DVec3::Y,
            p - DVec3::Y,
            p + DVec3::Z,
            p + DVec3::X + DVec3::Y,
        ];
        let rigid = [false, false, true, false];
        let next = sample_motion(&mesh, &proposal, &rigid, 0.03, &stop).unwrap();
        // Coincident seams must be bit-identical. The opposite input
        // offsets have rounded independently on either side of p.
        assert_eq!(next[0], next[1]);
        assert!(next[0].distance(p) <= f64::EPSILON);
        assert_eq!(next[2], proposal[2]);
        assert!(next[3].distance(proposal[3]) < 1e-10);
        assert!(sample_motion(&mesh, &proposal, &rigid, 0.03, &AtomicBool::new(true)).is_err());
    }
    #[test]
    fn frame_preserves_millimetres_and_scales_tangents() {
        let t = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let h = Hit {
            face: FaceId(7),
            bary: DVec3::new(0.5, 0.3, 0.2),
            point: DVec3::new(0.3, 0.2, 0.),
            normal: DVec3::Z,
            distance: 0.01,
            ambiguous: false,
        };
        let p = h.point + DVec3::new(0.01, -0.01, 0.003);
        let (q, _) = transport(h, t, t.map(|x| 2. * x + DVec3::Y), p).unwrap();
        assert!(q.distance(DVec3::new(0.62, 1.38, 0.003)) < 1e-12);
        assert!(matches!(
            transport(h, t, [t[0], t[2], t[1]], p),
            Err(Failure::FlippedFrame(_))
        ));
        assert!(matches!(
            transport(h, t, [t[0]; 3], p),
            Err(Failure::CollapsedFace(_))
        ));
    }
    #[test]
    fn narrow_triangle_recovers_without_touching_rigid_vertices() {
        let mut mesh = body();
        mesh.positions[2].y = 0.001;
        let mut moved = mesh.positions.clone();
        moved[2].y = -0.002;
        let stop = AtomicBool::new(false);
        assert!(protect_faces(&mesh, &mut moved, &[true; 3], &stop).is_err());
        assert_eq!(moved[2].y, -0.002);
        protect_faces(&mesh, &mut moved, &[false; 3], &stop).unwrap();
        assert!(area_vector(triangle(&mesh.faces[0], &moved)).z >= 0.0001);
    }
    #[test]
    fn size_keeps_rigid_island_and_rejects_changed_uv_or_winding() {
        let src = body();
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&src, &stop).unwrap();
        let mut dst = src.clone();
        dst.positions
            .iter_mut()
            .for_each(|p| *p = *p * 1.2 + DVec3::Z);
        let mut cloth = src.clone();
        cloth
            .positions
            .iter_mut()
            .for_each(|p| *p = *p * 0.15 + DVec3::new(0.2, 0.2, 0.004));
        let res = resize(&surface, &dst, &cloth, &stop).unwrap();
        assert!(res.points.iter().all(|v| (v.z - 1.004).abs() < 1e-10));
        assert!(res.points[0].distance(res.points[1]) > 0.15);
        cloth.skin = Skin {
            bones: 1,
            offsets: vec![0, 1, 2, 3],
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.
                };
                3
            ],
        };
        let res = resize(&surface, &dst, &cloth, &stop).unwrap();
        assert_eq!(res.rigid, vec![(BoneId(0), vec![0, 1, 2])]);
        assert!((res.points[0].distance(res.points[1]) - 0.15).abs() < 1e-12);
        dst.corners[1].uv[0] = Vec2::Y;
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::SurfaceMismatch)
        ));
        dst.corners[1].uv[0] = Vec2::ZERO;
        dst.faces[0].vertices.swap(1, 2);
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::SurfaceMismatch)
        ));
        stop.store(true, Ordering::Relaxed);
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::Cancelled)
        ));
    }
}
