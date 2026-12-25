//! A long gauntlet has a broad open rim far above the wrist. The spikes
//! on a vambrace can be wider than the hand, so a bounding box alone can
//! seat it upside down. Require both the aperture and an offset thumb.
use super::*;

struct Sleeve {
    centre: DVec3,
    frame: DMat3,
    scale: f64,
    tip: DVec3,
}

fn profile_of(points: &[DVec3]) -> Option<Sleeve> {
    let rim = points
        .iter()
        .copied()
        .filter(|p| (p.y - 0.94).abs() < 0.035)
        .collect::<Vec<_>>();
    if rim.len() < 12 {
        return None;
    }
    let (a, b) = bounds(rim.iter().copied());
    let centre = ((a + b) * 0.5).with_y(0.94);
    let mut sectors = 0u32;
    let mut radii = Vec::with_capacity(rim.len());
    for p in rim {
        let q = (p - centre).with_y(0.);
        let sector = (q.z.atan2(q.x) / std::f64::consts::TAU * 12.).floor() as i32;
        sectors |= 1u32 << sector.rem_euclid(12);
        radii.push(q.length());
    }
    let low = radii.len() / 8;
    let radius = *radii.select_nth_unstable_by(low, f64::total_cmp).1;
    if sectors.count_ones() < 10 || !(0.065..0.19).contains(&radius) {
        return None;
    }
    let (a, b) = bounds(points.iter().copied().filter(|p| p.y < 0.145));
    let row = b - a;
    let width = row.x.max(row.z);
    if !(0.18..0.35).contains(&width) || row.x.min(row.z) > width * 0.68 {
        return None;
    }
    let across = if row.x > row.z { DVec3::X } else { DVec3::Z };
    let fingers = (a + b) * 0.5;
    let (a, b) = bounds(
        points
            .iter()
            .copied()
            .filter(|p| (0.15..0.30).contains(&p.y)),
    );
    let thumb = ((a + b) * 0.5 - fingers).dot(across);
    if !thumb.is_finite() || thumb.abs() < 0.026 {
        return None;
    }
    let x = across * thumb.signum();
    let frame = DMat3::from_cols(x, DVec3::Y, x.cross(DVec3::Y)).transpose();
    let scale = (0.72 / width).clamp(2.65, 3.10);
    if !(0.18..0.43).contains(&(radius * scale)) {
        return None;
    }
    Some(Sleeve {
        centre: centre.with_y(1.235 / scale),
        frame,
        scale,
        tip: fingers,
    })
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
    let (low, high) = bounds(mesh.positions.iter().copied());
    let size = high - low;
    let span = size.max_element();
    let mid = (high + low) * 0.5;
    if mesh.positions.len() < 64
        || span < 1e-8
        || size.min_element() / span < 0.18
        || (axes(size)[0] * size).x.abs() > 0.52 * span
    {
        return Ok(None);
    }
    let mut matched = None;
    for orient in axes(size) {
        let turn = orient / span;
        let mut points = Vec::with_capacity(mesh.positions.len());
        for (i, p) in mesh.positions.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            points.push(turn * (*p - mid) + DVec3::Y * 0.5);
        }
        if let Some(sleeve) = profile_of(&points) {
            if matched.is_some() {
                return Ok(None);
            }
            matched = Some((points, sleeve));
        }
    }
    let Some((points, sleeve)) = matched else {
        return Ok(None);
    };
    let side = if left { "l" } else { "r" };
    let joint = |name: &str| {
        bone(profile, &format!("{name}_{side}"))
            .ok()
            .map(|(_, p)| local(p))
    };
    let Some(arm) = joint("lowerarm").and_then(DVec3::try_normalize) else {
        return Ok(None);
    };
    if arm.y < 0.87 {
        return Ok(None);
    }
    // Only try to invert a bad assignment. A correctly seated cuff
    // is already on the elbow side of the wrist, even if it is short.
    let cuff = center(
        points
            .iter()
            .zip(current.iter())
            .filter(|(p, _)| (p.y - 0.94).abs() < 0.035)
            .map(|(_, p)| local(*p)),
    );
    if cuff.dot(arm) > -0.5 {
        return Ok(None);
    }
    let rotate = glam::DQuat::from_rotation_arc(DVec3::Y, arm);
    let Some(knuckle) = joint("middle_01") else {
        return Ok(None);
    };
    let mut goal = DVec3::ZERO;
    for name in ["index", "middle", "ring", "pinky"] {
        let (Some(a), Some(b)) = (joint(&format!("{name}_02")), joint(&format!("{name}_03")))
        else {
            return Ok(None);
        };
        goal += b + (b - a).normalize_or_zero() * 0.13;
    }
    let pose = |p: DVec3| sleeve.frame * (p - sleeve.centre) * sleeve.scale;
    let to_tips = (goal * 0.25 - pose(sleeve.tip)).clamp(DVec3::splat(-0.18), DVec3::splat(0.18));
    let arch = knuckle.z.clamp(-0.12, 0.12) * 0.25;
    let world = |p| hand.root + frame * p * hand.length;
    let mut seated = Vec::with_capacity(points.len());
    let mut rigid = Vec::with_capacity(points.len());
    for (i, p) in points.into_iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let q = pose(p);
        rigid.push(world(q));
        // Let the fingers follow the hand and the long sleeve the arm,
        // sharing the small angular change over the wrist.
        let mut fit = q.lerp(rotate * q, smooth((q.y + 0.38) / 0.82));
        // Keep the knuckle arch before bringing the distal phalanges
        // towards the measured tips. Reserve room around the finger
        // row while leaving the plated forearm at its original scale.
        let fingers = smooth((-q.y - 0.18) / 0.5);
        fit.x += q.x * (0.08 * fingers) + to_tips.x * smooth((-q.y - 0.30) / 0.70);
        fit.z += (q.z * 0.22 + arch) * fingers + to_tips.z * 0.85 * smooth((-q.y - 0.62) / 0.62);
        seated.push(world(fit));
    }
    bound_correction(&rigid, &mesh.faces, &mut seated, stop)?;
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let before = scan(current, stop).map_err(author::failure)?.len();
    if before == 0 {
        return Ok(None);
    }
    let mut trial = seated.clone();
    clear_hand(&profile.body, mesh, &seated, &mut trial, stop)?;
    release::finish(&profile.body, mesh, &seated, &mut trial, stop)?;
    if scan(&trial, stop).map_err(author::failure)?.len() >= before {
        return Ok(None);
    }
    let samples = (0..current.len())
        .step_by(current.len().div_ceil(48000))
        .collect::<Vec<_>>();
    let (n, d) = depth(&surface, current, &samples, stop)?;
    let (m, e) = depth(&surface, &trial, &samples, stop)?;
    Ok((m <= n && e <= d).then_some(trial))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_round_cuff_opposite_a_lateral_thumb_identifies_the_sleeve() {
        let mut points = (0..16)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / 16.;
                DVec3::new(0.10 * angle.cos(), 0.94, 0.10 * angle.sin())
            })
            .collect::<Vec<_>>();
        points.extend([
            DVec3::new(-0.12, 0., 0.04),
            DVec3::new(0.12, 0.13, -0.04),
            DVec3::new(-0.12, 0.23, 0.),
            DVec3::new(0.12, 0.25, 0.),
        ]);
        assert!(profile_of(&points).is_none());
        points.push(DVec3::new(0.21, 0.26, 0.03));
        let sleeve = profile_of(&points).unwrap();
        assert!(sleeve.frame.determinant() > 0.);
        assert!(sleeve.centre.y > sleeve.tip.y);
        assert!(profile_of(&points[8..]).is_none());
        // A cap with material across the centre is not an opening.
        points.extend([DVec3::Y * 0.94; 8]);
        assert!(profile_of(&points).is_none());
    }
}
