use super::*;
mod crown;
mod visor;
pub(super) use crown::seat as seat_hat;
pub(super) use visor::seat_frame;

// Scans can be baked with any up axis. A hat usually has a closed crown
// opposite a hollow brim. A pair of glasses has a bridge across the centre
// near the front, while the temples extend back at the sides. Measure these
// features in the source space to avoid sizing from a side or an edge.
pub(super) fn orient(
    points: &[DVec3],
    mid: DVec3,
    size: DVec3,
    kind: Kind,
    fallback: DMat3,
) -> DMat3 {
    let span = size.max_element();
    let mut centre = [DVec3::ZERO; 3];
    let mut edge = [(DVec3::ONE, -DVec3::ONE); 3];
    let mut n = [0usize; 3];
    for &p in points.iter().step_by(points.len().div_ceil(8192).max(1)) {
        let q = (p - mid) / size.max(DVec3::splat(span * 1e-6));
        for i in 0..3 {
            let inside = if kind == Kind::Hat {
                q.length_squared() - q[i] * q[i] < 0.17 * 0.17
            } else {
                q[i].abs() < 0.20
            };
            if inside {
                centre[i] += q;
                edge[i].0 = edge[i].0.min(q);
                edge[i].1 = edge[i].1.max(q);
                n[i] += 1;
            }
        }
    }
    for i in 0..3 {
        centre[i] /= n[i].max(1) as f64;
    }
    let axes = [DVec3::X, DVec3::Y, DVec3::Z];
    if kind == Kind::Hat {
        let mut best = 0.08;
        let mut up = DVec3::Y;
        for i in 0..3 {
            let score = centre[i][i].abs() - 0.09 * size[i] / span + if i == 1 { 0.05 } else { 0. };
            if score > best {
                best = score;
                up = axes[i] * centre[i][i].signum();
            }
        }
        if up == DVec3::Y {
            return fallback;
        }
        let level = DMat3::from_quat(glam::DQuat::from_rotation_arc(up, DVec3::Y));
        let upright: Vec<_> = points.iter().map(|p| level * (*p - mid)).collect();
        let (a, b) = bounds(upright.iter().copied());
        return yaw(forward(&upright, kind, DVec3::ZERO, b - a)) * level;
    }

    let mut turn = fallback;
    let mut best = f64::NEG_INFINITY;
    for width in 0..3 {
        if size[width] < span * 0.6 {
            continue;
        }
        for depth in 0..3 {
            if depth == width {
                continue;
            }
            let height = 3 - width - depth;
            let closed = edge[width].0[depth] < -0.35 && edge[width].1[depth] > 0.35;
            let score = centre[width][depth].abs() + 0.20 * size[width] / span
                - 0.35 * size[height] / span
                + if closed && size[depth] > 0.55 * span {
                    0.12
                } else {
                    0.
                }
                + if height == 1 { 0.03 } else { 0. };
            if score > best {
                let z = axes[depth] * centre[width][depth].signum();
                let y = axes[height];
                turn = DMat3::from_cols(y.cross(z), y, z).transpose();
                best = score;
            }
        }
    }
    turn
}

// A strap has to pass behind the skull. Use the inside faces of the strap
// and lenses as the front and back limits instead of treating it as two
// temple arms. Return one scale and offset for the whole rigid frame.
pub(super) fn band(
    points: &[DVec3],
    size: DVec3,
    a: DVec3,
    b: DVec3,
    eye: f64,
) -> Option<(f64, DVec3)> {
    let mut front = f64::INFINITY;
    let mut back = f64::NEG_INFINITY;
    let mut bridge = false;
    let mut strap = false;
    for p in points.iter().filter(|p| p.x.abs() < size.x * 0.17) {
        if p.z > size.z * 0.11 {
            front = front.min(p.z);
            bridge |= p.z > size.z * 0.3;
        } else if p.z < -size.z * 0.2 {
            back = back.max(p.z);
            strap |= p.z < -size.z * 0.35;
        }
    }
    if !bridge || !strap || size.z < size.x * 0.6 {
        return None;
    }
    let width = b.x - a.x;
    let scale =
        ((b.z - a.z + 0.008) / (front - back)).clamp(width * 0.92 / size.x, width * 1.18 / size.x);
    let pivot = DVec3::new((a.x + b.x) * 0.5, eye, b.z + 0.004 - front * scale);
    Some((scale, pivot))
}

// A support map along the seating direction proposes small rigid offsets.
// The map never decides whether the object is clear. Only a full triangle
// test on the original mesh can accept a proposal.
pub(super) fn offsets(
    body: &[DVec3],
    points: &[DVec3],
    head: DVec3,
    height: f64,
    kind: Kind,
) -> Vec<DVec3> {
    let glasses = kind == Kind::Glasses;
    let (lift, slide) = if glasses { (2, 1) } else { (1, 2) };
    let project = |p: DVec3| {
        let q = (p - head) * (64. / height);
        ((q.x + 64.).floor() as i32, (q[slide] + 64.).floor() as i32)
    };
    let mut support = vec![f64::NEG_INFINITY; 128 * 128];
    for &p in body {
        if p.y < head.y - 0.3 * height {
            continue;
        }
        let (x, y) = project(p);
        for u in (x - 1).max(0)..=(x + 1).min(127) {
            for v in (y - 1).max(0)..=(y + 1).min(127) {
                let cell = &mut support[(128 * u + v) as usize];
                *cell = cell.max(p[lift]);
            }
        }
    }
    let mut offsets = vec![];
    let step = height * if glasses { 0.015 } else { 0.055 };
    let max = height * if glasses { 0.10 } else { 0.29 };
    for i in [0., 1., -1., 2., -2.] {
        let mut shift = DVec3::ZERO;
        shift[slide] = i * step;
        let mut required = 0f64;
        for &p in points.iter().step_by(points.len().div_ceil(16384).max(1)) {
            let (x, y) = project(p + shift);
            if (0..128).contains(&x) && (0..128).contains(&y) {
                let delta = support[(128 * x + y) as usize] - p[lift];
                // Ignore ear pieces behind the ears. They cannot be moved
                // in front of the cheek without losing the nose bridge.
                if !glasses || delta < max * 1.5 {
                    required = required.max(delta);
                }
            }
        }
        shift[lift] = (required + height * 0.012).min(max);
        offsets.push(shift);
    }
    offsets.sort_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
    offsets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_goggles_fit_around_the_skull_and_open_arms_use_the_standard_fit() {
        let a = DVec3::new(-0.09, 1.60, -0.07);
        let b = DVec3::new(0.09, 1.63, 0.13);
        let size = DVec3::new(1., 0.3, 1.3);
        let points = [
            DVec3::new(0., 0., 0.63),
            DVec3::new(0., 0., 0.53),
            DVec3::new(0.48, 0., -0.65),
            DVec3::new(0., 0., -0.63),
        ];
        assert!(band(&points[..3], size, a, b, 1.62).is_none());
        let (scale, offset) = band(&points, size, a, b, 1.62).unwrap();
        assert!(offset.z + scale * points[1].z > b.z);
        assert!(offset.z + scale * points[3].z < a.z);
        assert_eq!(offset.y, 1.62);
    }

    #[test]
    fn projected_head_clearance_prefers_a_short_rigid_move() {
        let body = [DVec3::Y * 0.15];
        let hat = [DVec3::Y * 0.147];
        let shifts = offsets(&body, &hat, DVec3::ZERO, 0.15, Kind::Hat);
        assert!(shifts[0].y > 0.003 && shifts[0].y < 0.006);
        assert_eq!(shifts[0].z, 0.);
        assert!(shifts.iter().all(|q| q.x == 0. && q.y < 0.05));
    }

    #[test]
    fn upside_down_and_sideways_crowns_point_up() {
        for up in [DVec3::X, -DVec3::Y, DVec3::Z, -DVec3::Z] {
            let points = [up, up * 0.98, DVec3::ONE, -DVec3::ONE];
            let rotation = orient(
                &points,
                DVec3::ZERO,
                DVec3::splat(2.),
                Kind::Hat,
                DMat3::IDENTITY,
            );
            assert!((rotation * up - DVec3::Y).length() < 1e-9);
            assert!((rotation.determinant() - 1.).abs() < 1e-9);
        }
    }

    #[test]
    fn glasses_exported_on_a_table_use_the_bridge_to_face_forward() {
        let points = [
            DVec3::new(0., -0.5, 0.),
            DVec3::new(0.5, -0.5, 0.2),
            DVec3::new(-0.5, -0.5, -0.2),
            DVec3::new(0.5, 0.5, 0.),
            DVec3::new(-0.5, 0.5, 0.),
        ];
        let rotation = orient(
            &points,
            DVec3::ZERO,
            DVec3::new(1., 1., 0.4),
            Kind::Glasses,
            DMat3::IDENTITY,
        );
        assert_eq!(rotation * -DVec3::Y, DVec3::Z);
        assert_eq!(rotation * DVec3::Z, DVec3::Y);
        assert_eq!(rotation.determinant(), 1.);
    }
}
