//! A shoe is often scanned on its side. Find the sole and toe in source
//! coordinates before measuring the target foot or transferring weights.
use super::*;
mod detail;
pub(super) use detail::restore;
mod shaft;
mod sole;
pub(super) use sole::normalized;
pub(super) use sole::settle;

// Some pairs were exported on their side, or diagonal to all three axes.
// Rank candidate gaps on a small sample. Verify the full triangles and
// comparable dimensions on both sides before enabling "Both".
pub(super) fn separation(mesh: &Mesh) -> Option<(DVec3, f64)> {
    let points = &mesh.positions;
    if points.len() < 12 {
        return None;
    }
    let sample: Vec<_> = points
        .iter()
        .step_by(points.len().div_ceil(512))
        .copied()
        .collect();
    let extent = |p: &[DVec3], axis: DVec3| {
        p.iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                let t = v.dot(axis);
                (a.min(t), b.max(t))
            })
    };
    let mut candidates = Vec::new();
    for i in 0..3 {
        for step in 0..45 {
            let (s, c) = (4. * step as f64).to_radians().sin_cos();
            let axis = DVec3::AXES[i] * c + DVec3::AXES[(i + 1) % 3] * s;
            let (a, b) = extent(&sample, axis);
            if b <= a {
                continue;
            }
            let gap = sample
                .iter()
                .map(|p| (p.dot(axis) - (a + b) * 0.5).abs())
                .fold(f64::INFINITY, f64::min)
                / (b - a);
            if gap > 0.008 {
                candidates.push((gap, axis));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let oblique = candidates.into_iter().take(6).find_map(|(_, axis)| {
        let (a, b) = extent(points, axis);
        let mid = (a + b) * 0.5;
        let gap = (b - a) * 0.003;
        let mut min = [DVec3::splat(f64::INFINITY); 2];
        let mut max = [DVec3::splat(f64::NEG_INFINITY); 2];
        for p in points {
            let t = p.dot(axis) - mid;
            if t.abs() <= gap {
                return None;
            }
            let side = usize::from(t > 0.);
            min[side] = min[side].min(*p);
            max[side] = max[side].max(*p);
        }
        let length = (max[0] - min[0]).length() / (max[1] - min[1]).length();
        if !(0.77..=1.30).contains(&length) {
            return None;
        }
        let mut count = [0usize; 2];
        for f in &mesh.faces {
            let [i, j, k] = f.vertices.map(|v| points[v.0 as usize].dot(axis) > mid);
            if i != j || i != k {
                return None;
            }
            count[usize::from(i)] += 1;
        }
        (count[0].min(count[1]) * 3 >= mesh.faces.len()).then_some((axis, mid))
    });
    oblique.or_else(|| close_pair(mesh))
}

// Two boots can stand almost sole to sole. A turned toe or a spur can
// also shift their separation away from the middle of the bounding box.
// Mark whole projected triangles, including their interiors. A vacant
// interval then separates complete pieces even on a very coarse scan.
fn close_pair(mesh: &Mesh) -> Option<(DVec3, f64)> {
    const BINS: usize = 1024;
    let (a, b) = bounds(mesh.positions.iter().copied());
    for axis in [0, 2, 1] {
        let length = b[axis] - a[axis];
        if length < 0.35 * (b - a).max_element() || length <= 0. {
            continue;
        }
        let step = 0.32 * length / BINS as f64;
        let origin = a[axis] + 0.34 * length;
        let bin = |x: f64| ((x - origin) / step).floor().clamp(-1., BINS as f64) as isize;
        let mut delta = [0i32; BINS + 1];
        for f in &mesh.faces {
            let [x, y, z] = f.vertices.map(|i| mesh.positions[i.0 as usize][axis]);
            let lo = bin(x.min(y).min(z));
            let hi = bin(x.max(y).max(z));
            if lo < BINS as isize && hi >= 0 {
                delta[lo.max(0) as usize] += 1;
                delta[(hi + 1).min(BINS as isize) as usize] -= 1;
            }
        }
        let (mut depth, mut run, mut longest, mut center) = (0, 0, 0, 0.);
        for (i, &change) in delta[..BINS].iter().enumerate() {
            depth += change;
            run = if depth == 0 { run + 1 } else { 0 };
            if run > longest {
                longest = run;
                center = origin + (i as f64 + 1. - 0.5 * run as f64) * step;
            }
        }
        if longest == 0 {
            continue;
        }
        let mut low = [DVec3::INFINITY; 2];
        let mut high = [DVec3::NEG_INFINITY; 2];
        let mut count = [0usize; 2];
        for f in &mesh.faces {
            let tri = f.vertices.map(|i| mesh.positions[i.0 as usize]);
            let side = usize::from(tri[0][axis] > center);
            for p in tri {
                low[side] = low[side].min(p);
                high[side] = high[side].max(p);
            }
            count[side] += 1;
        }
        let spans = [high[0] - low[0], high[1] - low[1]];
        let overlap = high[0].min(high[1]) - low[0].max(low[1]);
        if count[0].min(count[1]) * 3 >= mesh.faces.len()
            && high[0][axis] < center
            && low[1][axis] > center
            && (0.77..=1.30).contains(&(spans[0].length() / spans[1].length()))
            && (0..3).all(|i| i == axis || overlap[i] >= 0.60 * spans[0][i].max(spans[1][i]))
        {
            return Some((DVec3::AXES[axis], center));
        }
    }
    None
}

// Use the silhouette, not the vertex centroid. The number of vertices on
// a buckle or in a row of stitches should have little effect on placement.
fn score(points: &[DVec3], rotation: DMat3, work: &mut [DVec3]) -> f64 {
    for (q, p) in work.iter_mut().zip(points) {
        *q = rotation * *p;
    }
    let (a, b) = bounds(work.iter().copied());
    let size = b - a;
    if size.min_element() <= size.max_element() * 1e-6 {
        return f64::INFINITY;
    }
    let inv = size.recip();
    let mut profile = DVec3::splat(f64::NEG_INFINITY);
    let mut heel = f64::INFINITY;
    let mut sides = [glam::DVec4::splat(f64::NEG_INFINITY); 2];
    for p in work {
        let DVec3 { x, y, z } = (*p - a) * inv;
        // In the side view a flat sole reaches both ends, but the
        // shaft rises at the heel and not at the toe.
        profile = profile.max(DVec3::new(y + z, z - y, y - z));
        heel = heel.min(y + z);
        for (edge, s) in sides.iter_mut().zip([x, 1. - x]) {
            *edge = edge.max(glam::DVec4::new(s - y, s + y, s - z, s + z));
        }
    }
    let proportions = DVec3::new(
        (size.x / size.z / 0.416).ln() * 0.50,
        (size.y / size.z / 0.37).ln().min(0.) * 0.41,
        (size.y / size.z / 1.26).ln().max(0.) * 0.18,
    );
    // Soft priors in unit-box coordinates. A tall shaft or raised heel
    // should still be possible. Prefer the imported up axis in a tie.
    let edge = glam::DVec4::new(0.96, 1.86, 0.803, 1.89);
    proportions.length_squared()
        + profile.distance_squared(DVec3::new(1.42, 0.937, 0.92))
        + (heel - 0.04).powi(2)
        + 0.2 * (sides[0].distance_squared(edge) + sides[1].distance_squared(edge))
        + 0.006 * (1. - rotation.y_axis.y)
}

pub(super) fn orientation(points: &[DVec3]) -> DMat3 {
    heading(points).0
}

pub(super) fn heading(points: &[DVec3]) -> (DMat3, bool) {
    if let Some(frame) = sole::cube(points) {
        return (frame, false);
    }
    // Bound the search cost even for multi-million vertex scans. The full
    // cloud is used for final scaling and placement in align().
    let sample: Vec<_> = points
        .iter()
        .step_by(points.len().div_ceil(2048).max(1))
        .copied()
        .collect();
    let mut work = vec![DVec3::ZERO; sample.len()];
    let mut best = DMat3::IDENTITY;
    let mut cost = f64::INFINITY;
    let mut test = |candidate: DMat3, best: &mut DMat3| {
        let value = score(&sample, candidate, &mut work);
        if value < cost {
            *best = candidate;
            cost = value;
        }
    };
    for axis in 0..3 {
        for sign in [-1., 1.] {
            let up = DVec3::AXES[axis] * sign;
            let side = DVec3::AXES[(axis + 2) % 3];
            let frame = DMat3::from_cols(side, up, side.cross(up)).transpose();
            for step in 0..36 {
                test(
                    DMat3::from_rotation_y((step as f64 * 10.).to_radians()) * frame,
                    &mut best,
                );
            }
        }
    }
    for angle in [6_f64, 4., 2., 1.] {
        let start = best;
        for axis in DVec3::AXES {
            for sign in [-1., 1.] {
                test(
                    DMat3::from_axis_angle(axis, sign * angle.to_radians()) * start,
                    &mut best,
                );
            }
        }
    }
    // Keep the fine pitch and roll of an upright, low shoe. The shape
    // prior above becomes unreliable when the shaft dominates the shoe.
    if let Some(frame) = shaft::frame(&sample) {
        let (lo, hi) = bounds(sample.iter().map(|p| frame * *p));
        if (hi.y - lo.y) > 1.33 * (hi.z - lo.z) || best.row(1).dot(frame.row(1)) < 0.7 {
            return (frame, true);
        }
    }
    if sole::inverted(&sample, best) {
        best = DMat3::from_diagonal(DVec3::new(1., -1., -1.)) * best;
        best = sole::level(&sample, best);
    }
    (best, false)
}

pub(super) use shaft::seat;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_or_offset_gap_never_splits_a_triangle() -> Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/fixed/data/vest.obj");
        let original = ad_import::read(&path)?.mesh;
        let (a, b) = bounds(original.positions.iter().copied());
        for width in [1., 1.35] {
            let mut mesh = original.clone();
            let first = mesh.positions.len() as u32;
            mesh.positions.extend(
                original
                    .positions
                    .iter()
                    .map(|p| p.with_x(b.x + (p.x - a.x) * width + (b.x - a.x) * 0.002)),
            );
            mesh.faces
                .extend(original.faces.iter().cloned().map(|mut f| {
                    for id in &mut f.vertices {
                        id.0 += first;
                    }
                    f
                }));
            let (axis, cut) = close_pair(&mesh).unwrap();
            assert_eq!(axis, DVec3::X);
            assert!(mesh.positions[..first as usize].iter().all(|p| p.x < cut));
            assert!(mesh.positions[first as usize..].iter().all(|p| p.x > cut));
            mesh.faces[0].vertices[0].0 += first;
            assert!(close_pair(&mesh).is_none());
        }
        Ok(())
    }

    #[test]
    fn a_rotated_shoe_has_the_toe_in_front_and_heel_under_the_shaft() {
        let mut shoe = Vec::new();
        for side in [-1., 1.] {
            for [x, y, z] in [
                [0.14, 0., 0.],
                [0.20, 0., 0.66],
                [0.12, 0.035, 1.],
                [0.16, 0.16, 0.93],
                [0.20, 0.20, 0.67],
                [0.16, 0.46, 0.41],
                [0.16, 0.46, 0.04],
                [0.20, 0.075, 0.22],
            ] {
                shoe.push(DVec3::new(side * x, y, z));
            }
        }
        for axis in DVec3::AXES {
            for sign in [-1., 1.] {
                let turn = DMat3::from_axis_angle(axis, sign * std::f64::consts::FRAC_PI_2)
                    * DMat3::from_rotation_y(0.39);
                let points = shoe
                    .iter()
                    .map(|p| turn * *p * 120. + DVec3::X)
                    .collect::<Vec<_>>();
                let r = orientation(&points) * turn;
                assert!(r.y_axis.y > 0.96 && r.z_axis.z > 0.96, "{r:?}");
                assert!((r.determinant() - 1.).abs() < 1e-10);
            }
        }
    }
}
