//! Resolve remaining triangle crossings after sleeve, collar and lining edits.
//! A candidate must improve the whole stack without trading a cleared
//! contact for another obstacle. Keep the underlying pieces immutable.
use super::*;
use ad_geometry::{area_vector, contact::crosses, triangle};

pub(super) fn lift(
    body: &Support,
    surface: &Surface,
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    stop: &AtomicBool,
) -> Result<()> {
    let locked = &layer.frozen;
    let power = f64::from(layer.settings.outward) / 100.;
    // A waistband may pass through a large triangle without hitting
    // any of its vertices. Check the faces after lifting the panels.
    // Topology is fixed. Keep the best positions, not an Arc to
    // every corner and skin weight which would force a deep copy
    // on the next correction. Recheck only triangles that moved.
    let mut crossings = surface.track_crossings(&layer.source);
    let mut best = Vec::new();
    let mut fewest = usize::MAX;
    const PASSES: usize = 8;
    for pass in 0..=PASSES {
        let crossed = crossings(&mesh.positions, stop).map_err(author::failure)?;
        if crossed.len() < fewest {
            fewest = crossed.len();
            if fewest == 0 || pass == PASSES {
                best.clear();
                break;
            }
            best.clone_from(&mesh.positions);
        }
        if pass == PASSES {
            break;
        }
        let mut field = Field::default();
        let mut affected = vec![false; mesh.positions.len()];
        for face in crossed {
            for id in mesh.faces[face.0 as usize].vertices {
                affected[id.0 as usize] = true;
            }
        }
        for (i, &p) in mesh.positions.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if affected[i] && !locked.contains(&i) {
                field.push(p, body.direction(p), 0.004 * power);
            }
        }
        if field.0.is_empty() {
            break;
        }
        field.apply(mesh, locked, stop)?;
    }
    if !best.is_empty() {
        Arc::make_mut(mesh).positions = best;
    }
    Ok(())
}

pub(super) fn separate(
    body: &Support,
    below: &[(usize, Obstacle)],
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    collar: Option<DVec3>,
    stop: &AtomicBool,
) -> Result<()> {
    let (lo, hi) = mesh.positions.iter().fold(
        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
        |(lo, hi), &p| (lo.min(p), hi.max(p)),
    );
    let obstacles = std::iter::once((&body.skin, None))
        .chain(below.iter().filter_map(|(_, other)| {
            (lo.cmple(other.hi).all() && hi.cmpge(other.lo).all())
                .then_some((&other.surface, Some(other.mesh)))
        }))
        .collect::<Vec<_>>();
    if obstacles.len() == 1 {
        return Ok(());
    }

    // Track changed triangles for local edits. Cap the cache independently
    // of the number of layers. Additional surfaces use full BVH traversal.
    let per_surface = mesh.faces.len() * 12 + std::mem::size_of_val(mesh.positions.as_slice());
    let cached = (64 * 1024 * 1024 / per_surface.max(1)).min(obstacles.len());
    let mut scans = obstacles[..cached]
        .iter()
        .map(|(s, _)| s.track_crossings(&layer.source))
        .collect::<Vec<_>>();
    let power = f64::from(layer.settings.outward) / 100.;
    let mut best = Vec::new();
    let mut best_counts = Vec::new();
    let mut original = Vec::new();
    let mut seam = Vec::new();
    let mut affected = vec![0u8; mesh.positions.len()];
    let mut impulses = vec![DVec3::ZERO; mesh.positions.len()];
    const PASSES: usize = 12;
    for pass in 0..=PASSES {
        affected.fill(0);
        impulses.fill(DVec3::ZERO);
        let mut counts = Vec::with_capacity(obstacles.len());
        let mut budget = 100_000usize;
        for (index, &(surface, source)) in obstacles.iter().enumerate() {
            let crossed = match scans.get_mut(index) {
                Some(scan) => scan(&mesh.positions, stop),
                None => surface.crossed_faces(mesh, stop),
            }
            .map_err(author::failure)?;
            counts.push(crossed.len());
            for face in crossed {
                let f = &mesh.faces[face.0 as usize];
                for id in f.vertices {
                    affected[id.0 as usize] |= if index == 0 { 1 } else { 2 };
                }
                // Where the arm meets the ribs, neighbouring body normals
                // point in opposite directions. Resolve the actual crossed
                // panel, orienting its plane by the wearer's outside.
                if (6..PASSES).contains(&pass)
                    && budget > 0
                    && let Some(lower) = source
                {
                    let tri = triangle(f, &mesh.positions);
                    let out = body.direction((tri[0] + tri[1] + tri[2]) / 3.);
                    let nearby = surface
                        .nearby_faces(tri, 0., stop)
                        .map_err(author::failure)?;
                    budget = budget.saturating_sub(nearby.len());
                    for other in nearby {
                        let plane = triangle(&lower.faces[other.0 as usize], &lower.positions);
                        if !crosses(tri, plane) {
                            continue;
                        }
                        let mut n = area_vector(plane).normalize();
                        if n.dot(out) < 0. {
                            n = -n;
                        }
                        for id in f.vertices {
                            let i = id.0 as usize;
                            let distance = n.dot(mesh.positions[i] + impulses[i] - plane[0]);
                            if distance < 0.0015 {
                                impulses[i] += n * (0.0015 - distance);
                            }
                        }
                    }
                }
            }
        }
        if counts.iter().all(|&n| n == 0) {
            return Ok(());
        }
        if pass == 0 {
            original.clone_from(&mesh.positions);
            seam = contour::seam_parents(&original);
            best_counts = counts;
            best.clone_from(&mesh.positions);
        } else if counts != best_counts
            && counts.iter().zip(&best_counts).all(|(n, last)| n <= last)
        {
            best_counts = counts;
            best.clone_from(&mesh.positions);
        }
        if pass == PASSES {
            break;
        }
        // Restart the plane projection from the best common result if
        // the first few whole-panel lifts reached a worse configuration.
        if pass == 6 && best != mesh.positions {
            Arc::make_mut(mesh).positions.clone_from(&best);
            continue;
        }
        let mut field = Field::default();
        for (i, &p) in mesh.positions.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if affected[i] == 0 || layer.frozen.contains(&i) {
                continue;
            }
            let (out, step) = if affected[i] & 1 != 0 {
                let hit = body.skin.nearest(p);
                let signed = (p - hit.point).dot(hit.normal);
                (hit.normal, (0.002 - signed).clamp(0.002, 0.006))
            } else if impulses[i].length_squared() > 1e-10 {
                let d = impulses[i];
                (d.normalize(), d.length().clamp(0.002, 0.006))
            } else {
                (body.direction(p), 0.003)
            };
            field.push(p, out, step * power);
        }
        if field.0.is_empty() {
            break;
        }
        field.diffuse(stop)?;
        field.apply(mesh, &layer.frozen, stop)?;
        let next = &mut Arc::make_mut(mesh).positions;
        for (p, &q) in next.iter_mut().zip(&original) {
            let amount = collar.map_or(1., |neck| blade_share(q - neck));
            *p = q + (*p - q).clamp_length_max(0.018 * power * amount);
        }
        protect_shape(&layer.source, &original, &seam, next, stop)?;
    }
    if best != mesh.positions {
        Arc::make_mut(mesh).positions = best;
    }
    Ok(())
}

// A frozen corner or a very narrow strip can concentrate pressure into a
// single edge. Back out unsafe triangles and recheck adjacent faces before
// measuring the proposed crossing count.
fn protect_shape(
    mesh: &Mesh,
    original: &[DVec3],
    seam: &[usize],
    next: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut rejected = Vec::new();
    for _ in 0..6 {
        let mut clear = true;
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let before = triangle(face, original);
            let after = triangle(face, next);
            if before == after {
                continue;
            }
            let n = area_vector(before);
            if n.dot(area_vector(after)) < n.length_squared() * 0.18
                || (0..3).any(|k| {
                    let j = (k + 1) % 3;
                    let rest = before[k].distance(before[j]);
                    let length = after[k].distance(after[j]);
                    length > 1.6 * rest + 0.0002 || length + 0.0002 < 0.55 * rest
                })
            {
                rejected.resize(original.len(), false);
                for id in face.vertices {
                    rejected[seam[id.0 as usize]] = true;
                }
                clear = false;
            }
        }
        if clear {
            return Ok(());
        }
        // UVs and hard normals can split the same stitch across several
        // triangles. Roll the whole stitch back to avoid opening a crack.
        for (i, &parent) in seam.iter().enumerate() {
            if rejected[parent] {
                next[i] = original[i];
            }
        }
    }
    next.copy_from_slice(original);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    fn panel(points: [DVec3; 3]) -> Mesh {
        Mesh {
            positions: points.to_vec(),
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                ad_domain::Corner {
                    normal: area_vector(points).normalize().as_vec3(),
                    tangent: (points[1] - points[0]).normalize().as_vec3(),
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4],
                };
                3
            ],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                influences: vec![],
                offsets: vec![],
            },
        }
    }

    fn sheet(z: f64) -> Mesh {
        panel([
            DVec3::new(-0.15, -0.15, z),
            DVec3::new(0.15, -0.15, z),
            DVec3::new(0., 0.15, z),
        ])
    }

    #[test]
    fn easing_a_stretched_edge_keeps_a_locked_stitch_and_checks_lower_panels() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.01);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        let source = Arc::new(panel([DVec3::ZERO, DVec3::X * 0.008, DVec3::Y * 0.008]));
        let mut mesh = source.clone();
        Arc::make_mut(&mut mesh).positions[0].z = 0.014;
        let layer = Layer {
            source,
            settings: Layering::default(),
            frozen: BTreeSet::from([0]),
        };
        let initial = mesh.clone();
        let lower = sheet(-0.003);
        let below = [(0, Obstacle::new(&lower, &stop)?)];
        tension::relax(&body, &below, &layer, &mut mesh, &stop)?;
        assert_eq!(mesh.positions[0], initial.positions[0]);
        assert!(mesh.positions[0].distance(mesh.positions[1]) < 0.010);
        assert_eq!(layer.source.positions[0], DVec3::ZERO);
        // A turned-back strip sits just above the two unpinned
        // corners. Moving them up to meet the stitch would cut it.
        let strip = panel([
            DVec3::new(0.005, -0.004, 0.007),
            DVec3::new(0.005, 0.008, 0.007),
            DVec3::new(0.005, 0.001, 0.020),
        ]);
        let below = [(0, Obstacle::new(&strip, &stop)?)];
        let blocked = |m: &Mesh| {
            !below[0]
                .1
                .surface
                .crossed_faces(m, &stop)
                .unwrap()
                .is_empty()
        };
        assert!(!blocked(&initial));
        assert!(blocked(&mesh));
        let mut checked = initial.clone();
        tension::relax(&body, &below, &layer, &mut checked, &stop)?;
        assert!(!blocked(&checked));
        assert!(
            tension::relax(&body, &below, &layer, &mut checked, &AtomicBool::new(true)).is_err()
        );
        Ok(())
    }

    #[test]
    fn crossing_a_second_seam_cannot_reopen_the_first() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.010);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        // The first seam is initially above the whole triangle. Lifting
        // over the second seam alone would cut it through the middle.
        let seam = |x, bottom, top| {
            panel([
                DVec3::new(x, -0.01, bottom),
                DVec3::new(x, 0.01, bottom),
                DVec3::new(x, 0., top),
            ])
        };
        let a = seam(-0.02, 0.002, 0.0125);
        let b = seam(0.02, -0.001, 0.006);
        let below = [
            (0, Obstacle::new(&a, &stop)?),
            (1, Obstacle::new(&b, &stop)?),
        ];
        let mut mesh = Arc::new(sheet(0.));
        let layer = Layer {
            source: mesh.clone(),
            settings: Layering::default(),
            frozen: BTreeSet::new(),
        };
        let hits = |mesh: &Mesh| {
            below
                .each_ref()
                .map(|(_, item)| item.surface.crossed_faces(mesh, &stop).unwrap().len())
        };
        assert_eq!(hits(&mesh), [0, 1]);
        separate(&body, &below, &layer, &mut mesh, None, &stop)?;
        assert_eq!(hits(&mesh), [0, 0]);
        for (&q, &p) in mesh.positions.iter().zip(&layer.source.positions) {
            assert!(q.z > 0.0125 && q.z < 0.018);
            assert!(q.truncate().distance(p.truncate()) < 1e-8);
            assert_eq!(p.z, 0.);
        }
        let mut pinned = layer.source.clone();
        let mut locked = layer;
        locked.frozen.extend(0..3);
        separate(&body, &below, &locked, &mut pinned, None, &stop)?;
        assert_eq!(pinned.positions, locked.source.positions);
        assert!(
            separate(
                &body,
                &below,
                &locked,
                &mut pinned,
                None,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn a_reversed_or_stretched_face_rejects_the_local_correction() -> Result<()> {
        let mut mesh = sheet(0.);
        mesh.positions.push(mesh.positions[2]);
        let seam = contour::seam_parents(&mesh.positions);
        for y in [-0.2, 0.9] {
            let mut candidate = mesh.positions.clone();
            candidate[2].y = y;
            candidate[3].y = y;
            protect_shape(
                &mesh,
                &mesh.positions,
                &seam,
                &mut candidate,
                &AtomicBool::new(false),
            )?;
            assert_eq!(candidate, mesh.positions);
        }
        Ok(())
    }
}
