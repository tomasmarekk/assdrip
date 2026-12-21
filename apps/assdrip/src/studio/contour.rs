//! Pull cloth toward the body through a trilinear displacement field.
//! Samples on disconnected trim, UV seams and adjacent panels share the field.
//! Distances are in metres. The field never changes topology or skin weights.
use super::{AtomicBool, Profile, Result, author};
use ad_domain::Mesh;
use ad_geometry::{
    Surface,
    contact::{Scanner, SelfGuard},
};
use glam::{DMat3, DVec3};
use std::collections::HashMap;

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

pub(crate) struct Target<'a> {
    pub torso: Option<&'a [bool]>,
    pub locked: &'a [bool],
    pub gap: f64,
    pub pull: f64,
}

struct Sample {
    index: usize,
    strength: f64,
    nodes: [(usize, f64); 8],
}
impl Sample {
    fn delta(&self, field: &[DVec3]) -> DVec3 {
        self.nodes.iter().map(|&(i, w)| field[i] * w).sum()
    }
    fn distribute(&self, field: &mut [DVec3], push: DVec3) {
        for &(i, w) in &self.nodes {
            field[i] += push * w;
        }
    }
}

fn stencil(p: DVec3, scale: f64, indices: &mut HashMap<glam::I64Vec3, usize>) -> [(usize, f64); 8] {
    let pos = p / scale;
    let lo = pos.floor();
    let f = pos - lo;
    std::array::from_fn(|i| {
        let offset = glam::IVec3::new(i as i32 & 1, (i as i32 >> 1) & 1, (i as i32 >> 2) & 1);
        let key = lo.as_ivec3().as_i64vec3() + offset.as_i64vec3();
        let n = indices.len();
        let node = *indices.entry(key).or_insert(n);
        let w = DVec3::ONE - (offset.as_dvec3() - f).abs();
        (node, w.x * w.y * w.z)
    })
}

/// Slide a solved shape over the body. Rotating or scaling the raw sleeves
/// before registration can put the inner wall on the opposite side of the
/// arm, at which point nearest-surface attraction folds the cuff in half.
pub(super) fn reposition(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    placement: &ad_project::edit::Placement,
    stop: &AtomicBool,
) -> Result<()> {
    if *placement == ad_project::edit::Placement::default() {
        return Ok(());
    }
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let matrix = placement.matrix(DVec3::ZERO);
    let mut nodes = HashMap::new();
    let mut samples = Vec::with_capacity(points.len());
    for (index, &p) in points.iter().enumerate() {
        if index % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        samples.push(Sample {
            index,
            strength: 1.,
            nodes: stencil(p, 0.023, &mut nodes),
        });
    }
    let mut field = vec![DVec3::ZERO; nodes.len()];
    let mut weights = vec![0.; field.len()];
    for s in &samples {
        for &(i, w) in &s.nodes {
            weights[i] += w;
        }
    }
    let max = points
        .iter()
        .map(|&p| p.distance(matrix.transform_point3(p)))
        .fold(0., f64::max);
    let steps = ((max / 0.009).ceil() as usize).clamp(1, 12);
    let rest = points.to_vec();
    let mut anchor = Vec::with_capacity(points.len());
    for (i, &p) in rest.iter().enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let hit = skin.nearest(p);
        anchor.push((hit.distance, hit.normal));
    }
    for _ in 0..steps {
        field.fill(DVec3::ZERO);
        for s in &samples {
            let i = s.index;
            if i % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let delta = (matrix.transform_point3(rest[i]) - rest[i]) / steps as f64;
            let (goal, normal) = anchor[i];
            let pull = smooth((0.064 - goal) / 0.043);
            let mut shift = delta;
            if pull > 0. {
                let q = points[i] + delta;
                let hit = skin.nearest(q);
                let mut n = (q - hit.point).try_normalize().unwrap_or(hit.normal);
                if n.dot(hit.normal) < 0. {
                    n = -n;
                }
                let around = smooth((normal.dot(n) - 0.25) / 0.65);
                let needed = goal - n.dot(q - hit.point);
                let lift = n * needed.clamp(-0.012, 0.014);
                shift = delta.lerp((delta + lift) * around, pull);
            }
            s.distribute(&mut field, shift - delta);
        }
        for (f, w) in field.iter_mut().zip(&weights) {
            *f /= w.max(1e-6);
        }
        for s in &samples {
            let i = s.index;
            let delta = (matrix.transform_point3(rest[i]) - rest[i]) / steps as f64;
            points[i] += delta + s.delta(&field);
        }
    }
    field.fill(DVec3::ZERO);
    guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
    clear_faces(mesh, points, &skin, &samples, &mut field, stop)
}

pub(crate) fn conform(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    target: Target<'_>,
    stop: &AtomicBool,
) -> Result<()> {
    let body = &profile.body;
    let (floor, top) = body
        .positions
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p.y), b.max(p.y))
        });
    let height = top - floor;
    if height < 1e-8 || !height.is_finite() {
        return Err(super::invalid("Select a body with a valid height."));
    }
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    let torso = target
        .torso
        .map(|mask| {
            Surface::filtered(body, stop, |f| {
                f.vertices.iter().all(|v| mask[v.0 as usize])
            })
        })
        .transpose()
        .map_err(author::failure)?;
    let scale = height * 0.016;
    let start = points.to_vec();
    let mut indices = HashMap::new();
    let mut samples = Vec::new();
    for (index, &p) in points.iter().enumerate() {
        if index % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if target.locked.get(index) == Some(&true) {
            continue;
        }
        let strength = if torso.is_some() {
            let t = (p.y - floor) / height;
            if !(0.52..0.89).contains(&t) {
                continue;
            }
            smooth((t - 0.52) / 0.067)
        } else {
            1.
        };
        let nodes = stencil(p, scale, &mut indices);
        samples.push(Sample {
            index,
            strength,
            nodes,
        });
    }
    if samples.is_empty() {
        return Ok(());
    }
    let mut field = vec![DVec3::ZERO; indices.len()];
    let mut weights = vec![0.0f64; indices.len()];
    for s in &samples {
        for &(node, w) in &s.nodes {
            weights[node] += w;
        }
    }
    let mut constraints = Vec::with_capacity(samples.len());
    let desired = target
        .gap
        .max(if torso.is_some() { 0.0033 } else { 0.0045 });
    for pass in 0..if torso.is_none() { 13 } else { 5 } {
        if pass > 0 && torso.is_none() {
            indices.clear();
            // Re-sample the field in the current pose. Reusing the initial
            // stencil after a large move can fold a cuff onto itself.
            for (i, s) in samples.iter_mut().enumerate() {
                if i % 1024 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                s.nodes = stencil(points[s.index], scale, &mut indices);
            }
            field.resize(indices.len(), DVec3::ZERO);
            weights.resize(indices.len(), 0.);
            weights.fill(0.);
            for s in &samples {
                for &(node, w) in &s.nodes {
                    weights[node] += w;
                }
            }
        }
        constraints.clear();
        field.fill(DVec3::ZERO);
        for (i, s) in samples.iter().enumerate() {
            if i % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let p = points[s.index];
            let contact = skin.nearest(p);
            let hit = torso.as_ref().map_or(contact, |surface| surface.nearest(p));
            let outward = |h: ad_geometry::Hit| {
                let dir = (p - h.point).try_normalize().unwrap_or(h.normal);
                if h.gap(p).is_some_and(|d| d < 0.) {
                    (-dir, -h.distance)
                } else {
                    (dir, h.distance)
                }
            };
            let (n, d) = outward(contact);
            constraints.push((n, (desired - d).min(0.025)));
            let (dir, d) = outward(hit);
            // Keep distant free fabric (e.g. cuffs or decorative flaps) from
            // snapping onto an unrelated limb.
            let attraction = if torso.is_some() {
                1.
            } else {
                smooth((height * 0.085 - d) / (height * 0.04))
            };
            let amount = (d - desired).clamp(-0.005, 0.035);
            let pull = -dir * amount * s.strength * 0.52 * target.pull * attraction;
            s.distribute(&mut field, pull);
        }
        for (d, w) in field.iter_mut().zip(&weights) {
            *d /= w.max(0.001);
        }
        // Project clearance constraints onto the same nodes as the attraction.
        // A tight spot must carry its stitching and trim with it.
        for _ in 0..2 {
            for (s, &(dir, min)) in samples.iter().zip(&constraints) {
                let need = min - s.delta(&field).dot(dir);
                if need > 0. {
                    let correction =
                        dir * (need / s.nodes.iter().map(|&(_, w)| w * w).sum::<f64>());
                    s.distribute(&mut field, correction);
                }
            }
        }
        if torso.is_none() {
            let mut next = vec![DVec3::ZERO; field.len()];
            for _ in 0..3 {
                next.fill(DVec3::ZERO);
                for s in &samples {
                    let change = s.delta(&field);
                    s.distribute(&mut next, change);
                }
                for ((d, w), sum) in field.iter_mut().zip(&weights).zip(&next) {
                    *d = d.lerp(*sum / w.max(0.001), 0.80);
                }
            }
        }
        if torso.is_none() {
            for d in &mut field {
                *d = d.clamp_length_max(scale * 0.36);
            }
        }
        for s in &samples {
            points[s.index] += s.delta(&field) * s.strength;
        }
    }
    field.fill(DVec3::ZERO);
    guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
    if target.torso.is_none() && target.locked.is_empty() {
        return clear_faces(mesh, points, &skin, &samples, &mut field, stop);
    }
    let full = points.to_vec();
    if repair(body, mesh, &start, points, &target, stop)? || !target.locked.is_empty() {
        return Ok(());
    }
    points.clone_from_slice(&full);
    clear_faces(mesh, points, &skin, &samples, &mut field, stop)
}

// Long edges can cut through a convex body even if both endpoints are clear.
fn guard_spans(
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface,
    samples: &[Sample],
    displacements: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut selected = vec![None; points.len()];
    for sample in samples {
        selected[sample.index] = Some(sample);
    }
    for (idx, tri) in mesh.faces.iter().enumerate() {
        if idx % 256 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = tri.vertices.map(|v| v.0 as usize);
        let Some(sa) = selected[a] else { continue };
        let Some(sb) = selected[b] else { continue };
        let Some(sc) = selected[c] else { continue };
        let coords = [points[a], points[b], points[c]];
        let long = (0..3)
            .map(|i| coords[i].distance(coords[(i + 1) % 3]))
            .fold(0., f64::max);
        if long < 0.014 {
            continue;
        }
        for weights in [[0.5, 0.5, 0.], [0., 0.5, 0.5], [0.5, 0., 0.5], [1. / 3.; 3]] {
            let mut center = DVec3::ZERO;
            let mut delta = DVec3::ZERO;
            let mut norm = 0.;
            for (s, k) in [sa, sb, sc].iter().zip(weights) {
                center += points[s.index] * k;
                for &(node, w) in &s.nodes {
                    delta += displacements[node] * (k * w);
                    norm += (k * w).powi(2);
                }
            }
            let hit = skin.nearest(center);
            let n = hit.normal;
            let need = 0.0016 - (center + delta - hit.point).dot(n);
            if need > 0. && need < 0.015 {
                for (s, k) in [sa, sb, sc].iter().zip(weights) {
                    for &(node, w) in &s.nodes {
                        displacements[node] += n * (need * k * w / norm);
                    }
                }
            }
        }
    }
    for s in samples {
        points[s.index] += s.delta(displacements)
    }
    Ok(())
}

// A long triangle may span a shoulder or knee even with clear endpoints.
// Refine only intersecting triangles with a denser barycentric stencil.
fn clear_faces(
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface,
    samples: &[Sample],
    field: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    // Only the crossed triangles are needed here. Reuse the body BVH.
    // The full contact scan still runs when the user accepts a fit.
    let mut probe = mesh.clone();
    let mut lookup = vec![None; points.len()];
    for sample in samples {
        lookup[sample.index] = Some(sample);
    }
    let mut best = usize::MAX;
    let mut accepted = points.to_vec();
    for step in 0..=4 {
        probe.positions.clone_from_slice(points);
        let faces = skin.crossed_faces(&probe, stop).map_err(author::failure)?;
        if faces.is_empty() {
            return Ok(());
        }
        if faces.len() < best {
            best = faces.len();
            accepted.clone_from_slice(points);
        }
        if step == 4 {
            break;
        }
        field.fill(DVec3::ZERO);
        for (n, face) in faces.iter().enumerate() {
            if n % 128 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = mesh.faces[face.0 as usize].vertices.map(|i| i.0 as usize);
            let [Some(sa), Some(sb), Some(sc)] = [lookup[a], lookup[b], lookup[c]] else {
                continue;
            };
            let mut worst = 0.;
            let mut shift = DVec3::ZERO;
            let mut weights = [0.; 3];
            for i in 0..=6 {
                for j in 0..=6 - i {
                    let w = [i, j, 6 - i - j].map(|n| f64::from(n) / 6.);
                    let center = points[a] * w[0] + points[b] * w[1] + points[c] * w[2];
                    let hit = skin.nearest(center);
                    let gap = (center - hit.point).dot(hit.normal);
                    let need = 0.002
                        - gap
                        - (sa.delta(field) * w[0]
                            + sb.delta(field) * w[1]
                            + sc.delta(field) * w[2])
                            .dot(hit.normal);
                    if need > worst {
                        worst = need;
                        shift = hit.normal * need.min(0.012);
                        weights = w;
                    }
                }
            }
            if worst > 0. {
                let mut norm = 0.;
                for (s, k) in [sa, sb, sc].iter().zip(weights) {
                    for &(_, w) in &s.nodes {
                        norm += (k * w).powi(2);
                    }
                }
                for (s, k) in [sa, sb, sc].iter().zip(weights) {
                    s.distribute(field, shift * (k / norm));
                }
            }
        }
        for s in samples {
            points[s.index] += s.delta(field).clamp_length_max(0.018);
        }
    }
    points.clone_from_slice(&accepted);
    Ok(())
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

// Restore one common affine deformation on either side of an accidental
// fold. A tiny regularizer keeps the solve stable on almost planar patches.
fn patch(
    ids: &[usize],
    source: &[DVec3],
    desired: &[DVec3],
    points: &mut [DVec3],
    locked: &[bool],
) {
    if ids.iter().any(|&i| locked.get(i) == Some(&true)) {
        for &i in ids {
            points[i] = source[i];
        }
        return;
    }
    let center = ids.iter().map(|&i| source[i]).sum::<DVec3>() / ids.len() as f64;
    let shift = ids.iter().map(|&i| desired[i] - source[i]).sum::<DVec3>() / ids.len() as f64;
    let mut xx = DMat3::IDENTITY * 1e-6;
    let mut yx = DMat3::ZERO;
    for &i in ids {
        let x = source[i] - center;
        let y = desired[i] - source[i] - shift;
        xx += DMat3::from_cols(x * x.x, x * x.y, x * x.z);
        yx += DMat3::from_cols(y * x.x, y * x.y, y * x.z);
    }
    let transform = yx * xx.inverse();
    for &i in ids {
        points[i] = source[i] + shift + transform * (source[i] - center);
    }
}

fn repair(
    body: &Mesh,
    mesh: &Mesh,
    source: &[DVec3],
    points: &mut [DVec3],
    target: &Target,
    stop: &AtomicBool,
) -> Result<bool> {
    let mut work = mesh.clone();
    work.positions.clone_from_slice(source);
    let mut guard = SelfGuard::new(&work, stop).map_err(author::failure)?;
    let mut scanner = Scanner::new(body, &work, target.gap, stop).map_err(author::failure)?;
    let key = |p: DVec3| p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() });
    let mut duplicates = HashMap::<_, usize>::new();
    let mut shared = (0..points.len()).collect::<Vec<_>>();
    for (i, p) in source.iter().enumerate() {
        shared[i] = *duplicates.entry(key(*p)).or_insert(i);
    }
    let mut best = None;
    let full = points.to_vec();
    for factor in [1., 0.88, 0.7] {
        for ((p, &a), &b) in points.iter_mut().zip(source).zip(&full) {
            *p = if factor == 1. || a == b {
                b
            } else {
                a + (b - a) * factor
            };
        }
        let desired = points.to_vec();
        let mut parent = shared.clone();
        for _ in 0..12 {
            let mut collision = false;
            guard
                .visit_new_pairs(points, stop, |a, b| {
                    collision = true;
                    let mut ids = mesh.faces[a.0 as usize]
                        .vertices
                        .into_iter()
                        .chain(mesh.faces[b.0 as usize].vertices);
                    let r = root(&mut parent, ids.next().unwrap().0 as usize);
                    for id in ids {
                        let node = root(&mut parent, id.0 as usize);
                        parent[node] = r;
                    }
                })
                .map_err(author::failure)?;
            if !collision {
                break;
            }
            let mut groups = HashMap::<usize, Vec<usize>>::new();
            for i in 0..points.len() {
                let r = root(&mut parent, i);
                if r != i {
                    groups.entry(r).or_insert_with(|| vec![r]).push(i);
                }
            }
            for ids in groups.values() {
                patch(ids, source, &desired, points, target.locked);
            }
        }
        let result = scanner
            .measure(body.positions.clone(), points.to_vec(), stop)
            .map_err(author::failure)?;
        let score = (
            result.crossings,
            result.cloth_pairs.saturating_sub(guard.initial()),
        );
        if score == (0, 0) {
            return Ok(true);
        }
        if best.is_none() {
            let original = scanner
                .measure(body.positions.clone(), source.to_vec(), stop)
                .map_err(author::failure)?;
            best = Some(((original.crossings, 0), source.to_vec()));
        }
        if best.as_ref().is_some_and(|(prev, _)| score < *prev) {
            best = Some((score, points.to_vec()));
        }
    }
    if let Some((score, best)) = best {
        points.clone_from_slice(&best);
        return Ok(score.0 == 0);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adjacent_trim_keeps_translation_and_respects_locked_points() {
        let start = [DVec3::X, DVec3::Y, DVec3::ZERO, DVec3::ZERO];
        let goal = start.map(|p| p + DVec3::Z * 0.02);
        let mut work = start;
        patch(&[0, 1, 2, 3], &start, &goal, &mut work, &[]);
        assert_eq!(work, goal);
        patch(
            &[0, 1, 2, 3],
            &start,
            &goal,
            &mut work,
            &[false, true, false, false],
        );
        assert_eq!(work, start);
    }
}
