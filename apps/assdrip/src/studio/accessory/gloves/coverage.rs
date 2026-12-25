//! A tilted work glove can have no straight cut through four fingertips.
//! Match its overall outline against the actual hand in both directions.
//! Merely moving a shell away from the fingers cannot improve coverage.
use super::*;
use std::collections::HashSet;

fn alignment(
    samples: &[DVec3],
    current: &[DVec3],
    skin: &[DVec3],
    sign: f64,
    detailed: bool,
    stop: &AtomicBool,
) -> Result<Option<(DMat3, DVec3)>> {
    let Some(axis) = landmarks::principal(samples) else {
        return Ok(None);
    };
    let across = samples
        .iter()
        .map(|&v| v.reject_from_normalized(axis))
        .collect::<Vec<_>>();
    let Some(across) =
        landmarks::principal(&across).and_then(|v| v.reject_from_normalized(axis).try_normalize())
    else {
        return Ok(None);
    };
    let (a, b) = bounds(samples.iter().copied());
    let vertical = DVec3::AXES[(b - a).max_position()];
    let mut surface = vec![0.; skin.len()];
    let mut cost = |samples: &[DVec3], turn: DMat3, origin: DVec3| {
        surface.fill(1f64);
        let mut inside = 0.;
        let mut count = 0;
        for &p in samples {
            let q = turn * p + origin;
            // Do not match the forearm cuff against the fingers.
            if q.y > 0.20 {
                continue;
            }
            let mut gap = 1f64;
            for (s, m) in skin.iter().zip(surface.iter_mut()) {
                let dist = s.distance_squared(q);
                gap = gap.min(dist);
                *m = m.min(dist);
            }
            inside += gap.min(0.16);
            count += 1;
        }
        let score = surface
            .iter()
            .zip(skin)
            .map(|(d, p)| d.min(0.16) * if p.x + p.z * sign > 0.42 { 4. } else { 1. })
            .sum::<f64>()
            / skin.len() as f64;
        1.5 * score + inside / count.max(1) as f64
    };
    let old = cost(current, DMat3::IDENTITY, DVec3::ZERO);
    if old < 0.04 {
        return Ok(None);
    }
    let mut best = f64::INFINITY;
    let mut result = None;
    // A broad thumb can bias the principal axis. Check both the measured
    // and authored directions, always forming a right-handed frame.
    for axis in [axis, vertical] {
        let Some(across) = across.reject_from_normalized(axis).try_normalize() else {
            continue;
        };
        for up in [axis, -axis] {
            let orientation = DMat3::from_cols(across, up, across.cross(up)).transpose();
            let (lo, hi) = bounds(samples.iter().map(|p| orientation * *p));
            let size = hi - lo;
            if size.min_element() <= 1e-8 {
                continue;
            }
            let nominal = (0.95 / size.x).clamp(1.50 / size.y, 2.50 / size.y);
            for factor in [1., 1.16] {
                ad_geometry::check(stop).map_err(author::failure)?;
                let width = nominal * factor;
                let tip = 1.23;
                let palm = samples.iter().map(|p| orientation * *p).filter(|p| {
                    let d = (p.y - lo.y) * width - tip;
                    (-0.4..=0.).contains(&d)
                });
                let mid = center(palm);
                if !mid.is_finite() {
                    continue;
                }
                let pivot = orientation.transpose() * mid.with_y(lo.y + tip / width);
                for flip in [false, true] {
                    let rotation = if flip {
                        DMat3::from_diagonal(DVec3::new(-1., 1., -1.)) * orientation
                    } else {
                        orientation
                    };
                    let turn = rotation * width;
                    let shift = -(turn * pivot);
                    let loss = cost(samples, turn, shift);
                    if loss < best {
                        best = loss;
                        result = Some((turn, shift));
                    }
                }
            }
        }
    }
    let Some((mut turn, mut shift)) = result else {
        return Ok(None);
    };
    // Refine in smaller increments before accepting either end as
    // the cuff. A tilted row can be missed by a single broad rotation.
    let steps: &[f64] = if detailed {
        &[0.09, 0.06, 0.045, 0.0225, 0.015, 0.0075]
    } else {
        &[0.09, 0.045, 0.0225]
    };
    for &step in steps {
        ad_geometry::check(stop).map_err(author::failure)?;
        for axis in DVec3::AXES {
            let (base, t) = (turn, shift);
            for amount in [-step, step] {
                let rot = DMat3::from_axis_angle(axis, amount);
                for (u, s) in [(rot * base, rot * t), (base, t + axis * amount)] {
                    let loss = cost(samples, u, s);
                    if loss < best {
                        best = loss;
                        (turn, shift) = (u, s);
                    }
                }
            }
        }
    }
    // Require a large improvement before spending time on the full mesh.
    if best >= 0.033 || best >= old * 0.60 {
        return Ok(None);
    }
    // A lateral lobe on the little-finger side indicates a half-turn.
    // Keep the user's selected hand and preserve the original winding.
    let (lo, hi) = bounds(
        samples
            .iter()
            .map(|&v| turn * v + shift)
            .filter(|v| (-0.88..-0.25).contains(&v.y)),
    );
    if !lo.is_finite() {
        return Ok(None);
    }
    if hi.x + lo.x < -0.035 {
        let half_turn = DMat3::from_diagonal(DVec3::new(-1., 1., -1.));
        turn = half_turn * turn;
        shift = half_turn * shift;
    }
    // The fit matches the skin itself. Reserve space across the palm
    // and over the knuckles, then verify the actual proposed transform.
    let allowance = DMat3::from_diagonal(DVec3::new(1.15, 1., 1.36));
    turn = allowance * turn;
    shift = allowance * shift - DVec3::Y * 0.04;
    Ok((cost(samples, turn, shift) < old).then_some((turn, shift)))
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    left: bool,
    current: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(hand) = HandFrame::new(profile, left) else {
        return Ok(None);
    };
    let frame = landmarks::proper(&hand);
    let local = |v: DVec3| frame.transpose() * (v - hand.root) / hand.length;
    let points = &mesh.positions;
    let (a, b) = bounds(points.iter().copied());
    let scale = (b - a).max_element();
    let middle = (a + b) * 0.5;
    if scale < 1e-8 {
        return Ok(None);
    }
    let source = |v: DVec3| (v - middle) / scale;
    let mut occupied = HashSet::new();
    let mut indices = vec![];
    for (i, &p) in points.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if occupied.insert((source(p) * 17.).floor().as_i64vec3()) {
            indices.push(i);
        }
    }
    if indices.len() < 64 {
        return Ok(None);
    }
    let samples = || indices.iter().copied().step_by(indices.len().div_ceil(480));
    let coarse = samples().map(|i| source(points[i])).collect::<Vec<_>>();
    let old = samples().map(|i| local(current[i])).collect::<Vec<_>>();
    let mut skin = vec![];
    occupied.clear();
    for (i, &p) in profile.body.positions.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let q = local(p);
        if (-1.35..0.1).contains(&q.y)
            && q.x.hypot(q.z) < 0.6
            && occupied.insert((q * 10.).floor().as_i64vec3())
        {
            skin.push(q);
        }
    }
    if skin.len() < 32 {
        return Ok(None);
    }
    // Preserve a successful coarse registration. Retry a rejected one
    // with an intermediate turn and finer adjustments at the cuff.
    for detailed in [false, true] {
        let Some((turn, shift)) = alignment(
            &coarse,
            &old,
            &skin,
            if left { 1. } else { -1. },
            detailed,
            stop,
        )?
        else {
            continue;
        };
        let mut seated = Vec::with_capacity(points.len());
        for (i, &p) in points.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            seated.push(hand.root + frame * (turn * source(p) + shift) * hand.length);
        }
        let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
        let mut scan = surface.track_crossings(mesh);
        let before = scan(current, stop).map_err(author::failure)?.len();
        if before == 0 {
            continue;
        }
        let Some(Pressure { mut trial, samples }) =
            hand_pressure(&surface, &seated, Projection::Lift, false, stop)?
        else {
            continue;
        };
        bound_correction(&seated, &mesh.faces, &mut trial, stop)?;
        if !detailed && scan(&trial, stop).map_err(author::failure)?.len() >= before {
            continue;
        }
        // Compare completed candidates after the same contact pass that
        // produced the existing fit, including triangle interiors.
        release::finish(&profile.body, mesh, &seated, &mut trial, stop)?;
        if scan(&trial, stop).map_err(author::failure)?.len() >= before {
            continue;
        }
        let (n, d) = depth(&surface, current, &samples, stop)?;
        let (m, e) = depth(&surface, &trial, &samples, stop)?;
        if m <= n && e <= d {
            return Ok(Some(trial));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_requires_a_better_landmark_match_without_reflecting_the_shell() -> Result<()> {
        let mut cloud = Vec::new();
        for j in 0..13 {
            for i in -2..=2 {
                for z in [-0.08, 0.08] {
                    cloud.push(DVec3::new(i as f64 * 0.16, -1.2 + j as f64 * 0.12, z));
                }
            }
        }
        let stop = AtomicBool::new(false);
        let tilted = cloud
            .iter()
            .map(|p| DMat3::from_rotation_x(0.6) * *p * 0.6)
            .collect::<Vec<_>>();
        for detailed in [false, true] {
            let (turn, _) = alignment(&tilted, &tilted, &cloud, 1., detailed, &stop)?.unwrap();
            assert!(turn.determinant() > 0.);
            assert!(alignment(&tilted, &cloud, &cloud, 1., detailed, &stop)?.is_none());
            assert!(
                alignment(
                    &tilted,
                    &tilted,
                    &cloud,
                    1.,
                    detailed,
                    &AtomicBool::new(true)
                )
                .is_err()
            );
        }
        Ok(())
    }
}
