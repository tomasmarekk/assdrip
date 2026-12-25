//! Spread a sharp change in spacing over nearby stitches. Work on
//! displacements from the individual fit so the original folds stay put.
use super::*;
use ad_geometry::{area_vector, triangle};

// Project a signed area constraint in the original panel's tangent
// plane. A very thin triangle can reverse without a large edge change.
fn area_step(before: [DVec3; 3], after: [DVec3; 3]) -> Option<[DVec3; 3]> {
    let n = area_vector(before);
    let deficit = 0.45 * n.length_squared() - n.dot(area_vector(after));
    if deficit <= 0. {
        return None;
    }
    let [a, b, c] = after;
    let gradient = [(b - c).cross(n), (c - a).cross(n), (a - b).cross(n)];
    let length = gradient.iter().map(|g| g.length_squared()).sum::<f64>();
    (length > 1e-32).then(|| gradient.map(|g| g * (deficit / length)))
}

pub(super) fn relax(
    body: &Support,
    below: &[(usize, Obstacle)],
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    stop: &AtomicBool,
) -> Result<()> {
    let source = &layer.source;
    let rest = &source.positions;
    let start = &mesh.positions;
    // Every obstacle needs its own crossing cache for the local rollbacks.
    // Don't attempt an optional relaxation if we can't validate all of it.
    let bytes = source.faces.len() * 13 + std::mem::size_of_val(rest.as_slice());
    if bytes.saturating_mul(1 + below.len()) > 64 * 1024 * 1024 {
        return Ok(());
    }
    let mut locked = vec![false; rest.len()];
    let seam = contour::seam_parents(start);
    for &i in &layer.frozen {
        let parent = seam
            .get(i)
            .ok_or_else(|| invalid("Invalid frozen point in layer."))?;
        locked[*parent] = true;
    }
    let limit = f64::from(layer.settings.outward) * 0.00018;
    // Don't let smoothing pull a crease through the panel that raised it.
    // At most two millimetres of the displacement may be reclaimed.
    let project = |j: usize, p: DVec3| {
        let delta = p - start[j];
        let out = (start[j] - rest[j]).normalize_or_zero();
        let allowed = delta - out * (delta.dot(out) + 0.002).min(0.);
        start[j] + allowed.clamp_length_max(limit)
    };
    let mut trial = start.clone();
    for _ in 0..10 {
        let mut changed = false;
        for (i, face) in source.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = face.vertices.map(|id| seam[id.0 as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if locked[u] && locked[v] {
                    continue;
                }
                let edge = rest[v] - rest[u];
                let shift = trial[v] - trial[u] - edge;
                let bound = 0.32 * edge.length() + 0.0001;
                if shift.length_squared() <= bound * bound {
                    continue;
                }
                let step = shift * (0.46 * (1. - bound / shift.length()));
                for (j, motion) in [(u, step), (v, -step)] {
                    if locked[j] {
                        continue;
                    }
                    trial[j] = project(j, trial[j] + motion);
                }
                changed = true;
            }
            if let Some(steps) = area_step(triangle(face, rest), [trial[a], trial[b], trial[c]]) {
                for (j, motion) in [a, b, c].into_iter().zip(steps) {
                    if !locked[j] {
                        trial[j] = project(j, trial[j] + motion);
                    }
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if start == &trial {
        return Ok(());
    }
    let mut scans = Vec::new();
    for skin in std::iter::once(&body.skin).chain(below.iter().map(|(_, x)| &x.surface)) {
        let mut scan = skin.track_crossings(source);
        let mut existing = vec![false; source.faces.len()];
        for f in scan(start, stop).map_err(author::failure)? {
            existing[f.0 as usize] = true;
        }
        scans.push((scan, existing));
    }
    // Keep an independent improvement even when a fold on the opposite
    // side fails. Reset its whole stitch and recheck adjacent triangles.
    for _ in 0..12 {
        for (i, &j) in seam.iter().enumerate() {
            trial[i] = if locked[j] { start[i] } else { trial[j] };
        }
        let mut blocked = false;
        for (scan, existing) in &mut scans {
            for f in scan(&trial, stop).map_err(author::failure)? {
                if !existing[f.0 as usize] {
                    blocked = true;
                    for v in source.faces[f.0 as usize].vertices {
                        locked[seam[v.0 as usize]] = true;
                    }
                }
            }
        }
        let mut gain = 0.;
        for (i, f) in source.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let n = area_vector(triangle(f, rest));
            let threshold = n
                .dot(area_vector(triangle(f, start)))
                .min(0.20 * n.length_squared());
            if n.dot(area_vector(triangle(f, &trial))) < threshold {
                blocked = true;
                for v in f.vertices {
                    locked[seam[v.0 as usize]] = true;
                }
            }
            let [a, b, c] = f.vertices.map(|id| id.0 as usize);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let length = rest[v].distance(rest[u]);
                let cost = |points: &[DVec3]| {
                    ((points[v].distance(points[u]) - length) / (length + 0.0002)).powi(2)
                };
                gain += cost(start) - cost(&trial);
            }
        }
        if !blocked {
            if gain > 0. {
                Arc::make_mut(mesh).positions = trial;
            }
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_area_recovers_a_flipped_sliver_without_translating_the_panel() {
        let a = DVec3::new(-0.02, 0., 0.);
        let b = DVec3::new(0.02, 0., 0.);
        let height = DVec3::Y * 0.0003;
        let before = [a, b, height];
        let after = [a, b, -height];
        let [u, v, w] = area_step(before, after).unwrap();
        assert!((u + v + w).length() < 1e-10);
        assert!(area_vector([a + u, b + v, -height + w]).z > 0.);
        assert!(area_step(before, before).is_none());
    }
}
