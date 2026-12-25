//! A panel may bridge a crease with every vertex already outside.
//! Translate the patch along a separating direction of the intersecting
//! triangles, carrying its lining and trim on a shared displacement field.
use super::*;

// Evaluate the two face normals as separating axes. A tilted body triangle
// may require moving a distant cloth corner a large distance to clear its
// plane. In that case the cloth normal gives a shorter translation.
fn pressure(cloth: [DVec3; 3], obstacle: [DVec3; 3], normal: DVec3) -> DVec3 {
    let mut out = area_vector(cloth).normalize();
    if out.dot(normal) < 0. {
        out = -out;
    }
    let along = |axis: DVec3| {
        let edge = cloth
            .map(|p| p.dot(axis))
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        let tip = obstacle
            .map(|p| p.dot(axis))
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max);
        (tip - edge).max(0.) + 0.0008
    };
    let a = along(normal);
    let b = along(out);
    if b < a && out.dot(normal) > 0.2 {
        out * b
    } else {
        normal * a
    }
}

fn safe(
    skin: &Surface,
    mesh: &Mesh,
    base: &[DVec3],
    trial: &[DVec3],
    stop: &AtomicBool,
) -> Result<bool> {
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let a = triangle(f, base);
        let b = triangle(f, trial);
        if a == b {
            continue;
        }
        if area_vector(a).dot(area_vector(b)) <= 0. {
            return Ok(false);
        }
        for (u, v) in [(0, 1), (1, 2), (2, 0)] {
            let old = a[u] - a[v];
            if ((b[u] - b[v]) - old).length_squared() > 0.36_f64.powi(2) * old.length_squared() {
                return Ok(false);
            }
        }
    }
    for (i, (&p, &q)) in base.iter().zip(trial).enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if p != q
            && let Some(d) = skin.nearest(q).gap(q)
            && d < -0.0001
            && d < skin.nearest(p).gap(p).unwrap_or_default() - 0.00001
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn relieve(
    body: &Mesh,
    skin: &Surface,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut scan = skin.track_crossings(mesh);
    let mut hits = scan(points, stop).map_err(author::failure)?;
    if hits.is_empty() {
        return Ok(());
    }
    let start = points.to_vec();
    let mut trial = start.clone();
    let mut nodes = HashMap::new();
    let mut stencils = Vec::with_capacity(points.len());
    for (i, &p) in start.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        stencils.push(stencil(p, 0.026, &mut nodes));
    }
    let mut push = vec![DVec3::ZERO; nodes.len()];
    let mut weight = vec![0.; nodes.len()];
    let mut best = hits.len();
    let mut support = vec![None; points.len()];
    for pass in 0..10 {
        push.fill(DVec3::ZERO);
        weight.fill(0.);
        for id in &hits {
            let f = &mesh.faces[id.0 as usize];
            let tri = triangle(f, &trial);
            // A large polygon spanning a sealed cuff or neck can cut all
            // the way through a limb. Don't spread that pressure over the
            // surrounding seam. The full crossing check still includes it.
            if (0..3).any(|i| tri[i].distance_squared(tri[(i + 1) % 3]) > 0.085_f64.powi(2)) {
                continue;
            }
            for other in skin.nearby_faces(tri, 0., stop).map_err(author::failure)? {
                let i = other.0 as usize;
                let plane = triangle(&body.faces[i], &body.positions);
                if !crosses(tri, plane) {
                    continue;
                }
                let mut n = area_vector(plane).normalize();
                if n.dot(
                    body.corners[i * 3..i * 3 + 3]
                        .iter()
                        .map(|c| c.normal.as_dvec3())
                        .sum(),
                ) < 0.
                {
                    n = -n;
                }
                let delta = pressure(tri, plane, n).clamp_length_max(0.003);
                for v in f.vertices {
                    for &(node, w) in &stencils[v.0 as usize] {
                        push[node] += delta * w;
                        weight[node] += w;
                    }
                }
            }
        }
        if weight.iter().all(|&w| w == 0.) {
            break;
        }
        for (d, &w) in push.iter_mut().zip(&weight) {
            *d /= w.max(0.17);
        }
        for (i, p) in trial.iter_mut().enumerate() {
            let d: DVec3 = stencils[i].iter().map(|&(j, w)| push[j] * w).sum();
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if d == DVec3::ZERO {
                continue;
            }
            let hit = support[i].get_or_insert_with(|| skin.nearest(start[i]));
            let mut delta = (*p - start[i] + d).clamp_length_max(0.012);
            if let Some(gap) = hit.gap(start[i]) {
                let min = -(gap - 0.0007).max(0.);
                delta += hit.normal * (min - delta.dot(hit.normal)).max(0.);
            }
            *p = start[i] + delta;
        }
        hits = scan(&trial, stop).map_err(author::failure)?;
        if hits.len() < best && safe(skin, mesh, &start, &trial, stop)? {
            points.copy_from_slice(&trial);
            best = hits.len();
        }
        if hits.is_empty() || (pass >= 2 && hits.len() > best * 2) {
            break;
        }
    }
    Ok(())
}
