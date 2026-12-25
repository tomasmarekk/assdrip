//! Bound registration outliers against the garment's own pattern. Source
//! coordinates may be in any units, so a uniform rescale is strain-free.
use super::*;
use ad_geometry::{area_vector, contact::crosses, triangle};
mod contact;

struct Links {
    seam: Vec<usize>,
    edges: Vec<(usize, usize, f64)>,
}

impl Links {
    fn new(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        Self::build(mesh, points, 0.00035, stop)
    }

    fn build(mesh: &Mesh, points: &[DVec3], slack: f64, stop: &AtomicBool) -> Result<Self> {
        let seam = seam_parents(&mesh.positions);
        let mut edges = Vec::with_capacity(mesh.faces.len() * 3);
        let mut ratios = Vec::new();
        let mut by_axis: [Vec<f64>; 3] = Default::default();
        for (i, f) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = f.vertices.map(|v| seam[v.0 as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let edge = mesh.positions[u] - mesh.positions[v];
                let rest = edge.length();
                if rest > 1e-12 {
                    let ratio = points[u].distance(points[v]) / rest;
                    by_axis[edge.abs().max_position()].push(ratio);
                    ratios.push(ratio);
                    edges.push((u, v, rest));
                }
            }
        }
        // Use the lower median so a single spike touching half the edges
        // of a small patch cannot define that patch's reference scale.
        let mid = ratios.len().saturating_sub(1) / 2;
        if !ratios.is_empty() {
            let scale = *ratios.select_nth_unstable_by(mid, f64::total_cmp).1;
            if scale.is_finite() && scale > 0. {
                // Grading a short torso and a wide chest changes height and
                // circumference independently. In a coarse cylindrical strip,
                // two thirds of edges may measure height. Don't squeeze its
                // entire circumference to that scale.
                let scales = by_axis.map(|mut group| {
                    if group.len() < 16 {
                        return scale;
                    }
                    let mid = (group.len() - 1) / 2;
                    scale.max(*group.select_nth_unstable_by(mid, f64::total_cmp).1)
                });
                for (u, v, length) in &mut edges {
                    let edge = mesh.positions[*u] - mesh.positions[*v];
                    *length = *length * scales[edge.abs().max_position()] * 1.65 + slack;
                }
            } else {
                edges.clear();
            }
        }
        Ok(Self { seam, edges })
    }

    fn relax(&self, points: &mut [DVec3], passes: usize, stop: &AtomicBool) -> Result<()> {
        // Use the same degree of freedom on opposite sides of an exact UV
        // seam. Never merge vertices or alter the saved indices or corners.
        for _ in 0..passes {
            let mut max = 0.0_f64;
            for (index, &(a, b, cap)) in self.edges.iter().enumerate() {
                if index % 8192 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let edge = points[b] - points[a];
                if edge.length_squared() > cap * cap {
                    let len = edge.length();
                    max = max.max(len - cap);
                    let d = edge * ((len - cap) * 0.5 / len);
                    points[a] += d;
                    points[b] -= d;
                }
            }
            if max < 0.00005 {
                break;
            }
        }
        for (i, &j) in self.seam.iter().enumerate() {
            points[i] = points[j];
        }
        Ok(())
    }
}

// Contact can pull a stitching detail many times its own length even if
// the surface moved less than a millimetre. Relax the final drape as well
// as the initial registration. Freeze only the neighbourhood of any new
// crossing, keeping useful changes on independent parts of the garment.
fn finish(skin: &Surface, mesh: &Mesh, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
    let links = Links::build(mesh, points, 0.00001, stop)?;
    let excessive = |p: &[DVec3]| {
        links
            .edges
            .iter()
            .any(|&(a, b, d)| p[a].distance_squared(p[b]) > (1.2 * d).powi(2))
    };
    if !excessive(points) {
        return Ok(());
    }
    let mut trial = points.to_vec();
    // Re-apply unilateral skin constraints on every pass so tension also
    // moves the free endpoint of an edge when its neighbour cannot follow.
    let mut support = vec![None; points.len()];
    for _ in 0..12 {
        links.relax(&mut trial, 2, stop)?;
        for (i, (&start, p)) in points.iter().zip(&mut trial).enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if *p == start {
                continue;
            }
            let (n, allowed) = *support[i].get_or_insert_with(|| {
                let hit = skin.nearest(start);
                (
                    hit.normal,
                    (hit.gap(start).unwrap_or(0.001) - 0.001).max(0.),
                )
            });
            let delta = (*p - start).clamp_length_max(0.012);
            *p = start + delta + n * (-delta.dot(n) - allowed).max(0.);
        }
    }
    drop(support);
    let mut scan = skin.track_crossings(mesh);
    let mut existing = vec![false; mesh.faces.len()];
    for id in scan(points, stop).map_err(author::failure)? {
        existing[id.0 as usize] = true;
    }
    let mut locked = vec![false; points.len()];
    for _ in 0..6 {
        keep_area(mesh, &mut trial, stop)?;
        let mut blocked = false;
        for id in scan(&trial, stop).map_err(author::failure)? {
            if !existing[id.0 as usize] {
                blocked = true;
                for v in mesh.faces[id.0 as usize].vertices {
                    locked[links.seam[v.0 as usize]] = true;
                }
            }
        }
        if !blocked {
            let energy = |p: &[DVec3]| -> f64 {
                links
                    .edges
                    .iter()
                    .map(|&(a, b, d)| (p[a].distance(p[b]) / d - 1.).max(0.).powi(2))
                    .sum()
            };
            if energy(&trial) < energy(points) {
                points.copy_from_slice(&trial);
            }
            break;
        }
        for (i, &parent) in links.seam.iter().enumerate() {
            if locked[parent] {
                trial[i] = points[i];
            }
        }
    }
    Ok(())
}

pub(in crate::studio) fn limit(mesh: &Mesh, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
    Links::new(mesh, points, stop)?.relax(points, 16, stop)?;
    keep_area(mesh, points, stop)
}

// Some panels have sub-micrometre bevels after unit conversion. If a
// projection flattened one, recover its source altitude, preserving the
// fitted base edge and its seam copies. Do not repair invalid source data.
fn keep_area(mesh: &Mesh, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
    let mut shared = None;
    for _ in 0..3 {
        let mut changed = false;
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let tri = triangle(face, points);
            if area_vector(tri).length_squared() >= 1e-28 {
                continue;
            }
            let source = triangle(face, &mesh.positions);
            if area_vector(source).length_squared() < 1e-28 {
                continue;
            }
            let seam = shared.get_or_insert_with(|| seam_parents(&mesh.positions));
            let [a, b, c] = face.vertices.map(|id| seam[id.0 as usize]);
            let mut ids = [a, b, c];
            let lengths = DVec3::new(
                points[a].distance_squared(points[b]),
                points[b].distance_squared(points[c]),
                points[c].distance_squared(points[a]),
            );
            ids.rotate_left(lengths.max_position());
            let [a, b, c] = ids;
            let rest_edge = mesh.positions[b] - mesh.positions[a];
            if points[a].distance_squared(points[b]) < 1e-12 {
                points[b] = points[a] + rest_edge.normalize() * 1e-6;
            }
            let base = points[b] - points[a];
            let dir = base.normalize();
            let turn = glam::DQuat::from_rotation_arc(rest_edge.normalize(), dir);
            let height =
                (turn * (mesh.positions[c] - mesh.positions[a])).reject_from_normalized(dir);
            if let Some(n) = height.try_normalize() {
                points[c] += n * (2e-14 / base.length()).clamp(0.5e-6, 1e-6);
                changed = true;
            }
        }
        if !changed {
            break;
        }
        if let Some(seam) = &shared {
            for (i, &j) in seam.iter().enumerate() {
                points[i] = points[j];
            }
        }
    }
    Ok(())
}

// A triangle can cut through a knee with all three corners outside. Constrain
// the actual intersecting planes, including small contacts missed by samples.
// Preserve the best complete mesh across passes. Deeply blocked openings
// remain reportable instead of being forced apart.
pub(in crate::studio) fn resolve(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    resolve_stage(body, mesh, points, Stage::Final, stop)
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::studio) enum Stage {
    BeforeRefinement,
    Final,
}

pub(in crate::studio) fn resolve_stage(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut [DVec3],
    stage: Stage,
    stop: &AtomicBool,
) -> Result<()> {
    keep_area(mesh, points, stop)?;
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    let mut scan = skin.track_crossings(mesh);
    let mut crossed = scan(points, stop).map_err(author::failure)?;
    if crossed.is_empty() {
        drop(scan);
        return finish(&skin, mesh, points, stop);
    }
    let links = Links::new(mesh, points, stop)?;
    let mut best = crossed.len();
    let start = points.to_vec();
    let mut work = start.clone();
    let mut delta = vec![DVec3::ZERO; points.len()];
    let mut support = vec![None; points.len()];
    super::sample_into(&mut support, stop, |i| {
        let hit = skin.nearest(start[i]);
        let gap = hit.gap(start[i])?;
        (gap < 0.020).then_some((hit.point, hit.normal))
    })?;
    for pass in 0..12 {
        delta.fill(DVec3::ZERO);
        for id in &crossed {
            let face = &mesh.faces[id.0 as usize];
            let tri = triangle(face, &work);
            let ids = face.vertices.map(|v| links.seam[v.0 as usize]);
            for other in skin.nearby_faces(tri, 0., stop).map_err(author::failure)? {
                let f = other.0 as usize;
                let plane = triangle(&body.faces[f], &body.positions);
                if !crosses(tri, plane) {
                    continue;
                }
                let mut n = area_vector(plane).normalize();
                let normals = &body.corners[f * 3..f * 3 + 3];
                if n.dot(normals.iter().map(|c| c.normal.as_dvec3()).sum()) < 0. {
                    n = -n;
                }
                for &i in &ids {
                    let need = 0.0015 - n.dot(work[i] + delta[i] - plane[0]);
                    if need > 0. {
                        delta[i] += n * need;
                    }
                }
            }
        }
        for (i, p) in work.iter_mut().enumerate() {
            *p += delta[links.seam[i]].clamp_length_max(0.008);
        }
        // A cloth edge shortened across a curved surface tends to cut a
        // chord through it. Re-project the nearby patch after each sweep,
        // including points inside the body far from the intersection ring.
        if pass < 9 {
            links.relax(&mut work, 3, stop)?;
        }
        for (i, (p, &prior)) in work.iter_mut().zip(&start).enumerate() {
            if let Some((at, n)) = support[i] {
                let gap = n.dot(*p - at);
                if gap < 0.002 {
                    *p += n * (0.002 - gap).min(0.010);
                }
            }
            *p = prior + (*p - prior).clamp_length_max(0.035);
        }
        keep_area(mesh, &mut work, stop)?;
        crossed = scan(&work, stop).map_err(author::failure)?;
        if crossed.len() < best {
            points.copy_from_slice(&work);
            best = crossed.len();
            if best == 0 {
                break;
            }
        }
    }
    drop(scan);
    drop(links);
    finish(&skin, mesh, points, stop)?;
    if best > 0 {
        contact::relieve(body, &skin, mesh, points, stage, stop)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Face, Skin, VertexId};
    use glam::{Vec2, Vec3};
    fn panel(points: &[[f64; 3]], faces: &[[u32; 3]]) -> Mesh {
        Mesh {
            positions: points.iter().copied().map(DVec3::from_array).collect(),
            faces: faces
                .iter()
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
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
                faces.len() * 3
            ],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; points.len() + 1],
                influences: vec![],
            },
        }
    }
    #[test]
    fn patch_pressure_carries_seam_copies_and_stops_at_the_clear_surface() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[
                [-0.008, -0.008, -0.001],
                [0.008, -0.008, 0.001],
                [0., 0.008, 0.001],
                [0., 0.008, 0.001],
                [0.016, 0.008, 0.001],
            ],
            &[[0, 1, 2], [1, 4, 3]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        assert_eq!(skin.crossed_faces(&cloth, &stop).unwrap().len(), 1);
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert!(p.iter().all(|q| q.z > 0.));
        assert_eq!(p[2], p[3]);
        assert!(skin.crossed_faces_at(&cloth, &p, &stop).unwrap().is_empty());
        let clear = p.clone();
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert_eq!(p, clear);
        Ok(())
    }

    #[test]
    fn a_thin_bevel_does_not_veto_the_clearance_of_the_entire_panel() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        // The middle of the long trim sits just below its end points.
        // Moving it with the pressure at the crossing would flip it.
        let cloth = panel(
            &[
                [-0.008, -0.008, -0.001],
                [0.008, -0.008, 0.001],
                [0., 0.008, 0.001],
                [-0.049, 0., 0.0061],
                [0.049, 0., 0.0061],
                [0., 0., 0.006],
                [0., 0., 0.006],
            ],
            &[[0, 1, 2], [3, 4, 5]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::BeforeRefinement, &stop)?;
        assert_eq!(p, cloth.positions);
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert!(skin.crossed_faces_at(&cloth, &p, &stop).unwrap().is_empty());
        assert!(p[5].z < (p[3].z + p[4].z) * 0.5);
        assert_eq!(p[5], p[6]);
        Ok(())
    }

    #[test]
    fn patch_pressure_respects_cancellation_and_does_not_inflate_a_closed_cuff() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[
                [-0.05, -0.01, -0.001],
                [0.05, -0.01, 0.001],
                [0., 0.02, 0.001],
            ],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        assert_eq!(skin.crossed_faces(&cloth, &stop).unwrap().len(), 1);
        contact::relieve(&body, &skin, &cloth, &mut p, Stage::Final, &stop)?;
        assert_eq!(p, cloth.positions);
        assert!(
            contact::relieve(
                &body,
                &skin,
                &cloth,
                &mut p,
                Stage::Final,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(p, cloth.positions);
        Ok(())
    }

    #[test]
    fn registration_preserves_uniform_scale_but_limits_a_torn_seam() -> Result<()> {
        let m = panel(
            &[
                [0., 0., 0.],
                [1., 0., 0.],
                [1., 1., 0.],
                [0., 1., 0.],
                [1., 1., 0.],
                [2., 1., 0.],
                [2., 0., 0.],
            ],
            &[[0, 1, 2], [0, 2, 3], [1, 6, 5], [1, 5, 4]],
        );
        let mut p: Vec<_> = m.positions.iter().map(|q| *q * 0.02 + DVec3::Y).collect();
        let original = p.clone();
        let stop = AtomicBool::new(false);
        limit(&m, &mut p, &stop)?;
        assert_eq!(p, original);
        p[2].z = 0.22;
        p[4].z = 0.22;
        limit(&m, &mut p, &stop)?;
        assert_eq!(p[4], p[2]);
        assert!(p[2].distance(p[1]) < 0.035);
        assert!(limit(&m, &mut p, &AtomicBool::new(true)).is_err());
        Ok(())
    }
    #[test]
    fn final_contact_relaxes_stretched_trim_even_on_an_already_clear_panel() -> Result<()> {
        let body = panel(
            &[[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[
                [0., 0., 0.003],
                [0.01, 0., 0.003],
                [0.01, 0.01, 0.003],
                [0., 0.01, 0.003],
                [0.0105, 0., 0.003],
                [0.0105, 0.01, 0.003],
            ],
            &[[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]],
        );
        let stop = AtomicBool::new(false);
        let mut p = cloth.positions.clone();
        p[4].z += 0.006;
        p[5].z += 0.006;
        resolve(&body, &cloth, &mut p, &stop)?;
        assert!(p[4].distance(p[1]) < 0.001);
        assert!(p[5].distance(p[2]) < 0.001);
        assert!(p.iter().all(|v| v.z >= 0.001));
        assert_eq!(p[0], cloth.positions[0]);
        Ok(())
    }

    #[test]
    fn collapsed_bevel_recovers_source_side_and_exact_seam() -> Result<()> {
        let cloth = panel(
            &[
                [0., 0., 0.],
                [1., 0., 0.],
                [0.2, 0.01, 0.],
                [0.2, 0.01, 0.],
                [0.2, 1., 0.],
            ],
            &[[0, 1, 2], [0, 3, 4]],
        );
        let mut p = cloth.positions.clone();
        p[2].y = 0.;
        p[3].y = 0.;
        keep_area(&cloth, &mut p, &AtomicBool::new(false))?;
        assert_eq!(p[2], p[3]);
        assert!(p[2].y > 0. && p[2].y <= 1e-6);
        assert_eq!(p[0], cloth.positions[0]);
        assert_eq!(p[1], cloth.positions[1]);
        Ok(())
    }
    #[test]
    fn resolves_an_interior_cut_on_a_small_obstacle_with_clear_endpoints() -> Result<()> {
        let body = panel(
            &[[-0.001, -0.001, 0.], [0.001, -0.001, 0.], [0., 0.001, 0.]],
            &[[0, 1, 2]],
        );
        let cloth = panel(
            &[[-0.1, -0.1, -0.003], [0.1, -0.1, 0.003], [0., 0.1, 0.]],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::unsigned(&body, &stop).unwrap();
        let mut p = cloth.positions.clone();
        assert_eq!(skin.crossed_faces(&cloth, &stop).unwrap().len(), 1);
        resolve(&body, &cloth, &mut p, &stop)?;
        assert!(skin.crossed_faces_at(&cloth, &p, &stop).unwrap().is_empty());
        assert!(p.iter().all(|q| q.z > 0.));
        assert_eq!(cloth.positions[0].z, -0.003);
        Ok(())
    }
}
