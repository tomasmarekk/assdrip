//! A tall boot's longest dimension is often the leg. Its sole should
//! protrude at one end of the shaft, leaving the ankle above the heel.
use super::*;

pub(super) fn frame(points: &[DVec3]) -> Option<DMat3> {
    let (a, b) = bounds(points.iter().copied());
    let size = b - a;
    let i = size.max_position();
    let h = size[i];
    if h <= 0. || h < 1.06 * size[(i + 1) % 3].max(size[(i + 2) % 3]) {
        return None;
    }
    let center = (a + b) * 0.5;
    for sign in [1., -1.] {
        let up = DVec3::AXES[i] * sign;
        let level = |p: &DVec3| (*p - center).dot(up) / h + 0.5;
        let sole = || points.iter().copied().filter(|p| level(p) < 0.15);
        let (lo, hi) = bounds(sole());
        let (ankle, shin) = bounds(
            points
                .iter()
                .copied()
                .filter(|p| (0.32..0.48).contains(&level(p))),
        );
        let front = (lo + hi - ankle - shin).reject_from_normalized(up);
        if !front.is_finite() || front.length() < h * 0.09 {
            continue;
        }
        // A wide stance tilts the shaft sideways. The narrowest footprint
        // gives a better heading than the direction of the shin alone.
        let front = front.normalize();
        let side = up.cross(front);
        let (_, front) = (-28..=28)
            .map(|step| {
                let (s, c) = (step as f64 * 2.).to_radians().sin_cos();
                let across = side * c - front * s;
                let (lo, hi) = sole()
                    .map(|p| p.dot(across))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                        (lo.min(x), hi.max(x))
                    });
                (hi - lo, front * c + side * s)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let basis = DMat3::from_cols(up.cross(front), up, front).transpose();
        let local = |p: DVec3| basis * (p - center) / h;
        let (a, b) = bounds(sole().map(local));
        let (c, d) = bounds(
            points
                .iter()
                .copied()
                .filter(|p| (0.32..0.48).contains(&level(p)))
                .map(local),
        );
        let (e, f) = bounds(
            points
                .iter()
                .copied()
                .filter(|p| level(p) > 0.80)
                .map(local),
        );
        let length = b.z - a.z;
        if (0.21..0.91).contains(&length)
            && (0.24..0.68).contains(&((b.x - a.x) / length))
            && (0.25..0.74).contains(&((d.z - c.z) / length))
            // A pump standing on its heel has a wide, shallow arch
            // here, whereas a boot must have room for the lower leg.
            && d.x - c.x < 1.15 * (d.z - c.z)
            && b.z - d.z > length * 0.24
            && (a.z - c.z).abs() < length * 0.22
            && (f.z - e.z) < length * 0.94
            && (f.x - e.x) > length * 0.32
            && (f.x - e.x) < 1.24 * (f.z - e.z)
        {
            return Some(basis);
        }
    }
    None
}

// Keep tall shafts aligned with the leg even if the boots were scanned
// in a much wider stance. Guide the centre of each ring, preserving all
// creases and attached details within it. Blend at the ankle and knee.
pub(in crate::studio::accessory) fn seat(
    profile: &Profile,
    kind: Kind,
    ankle: DVec3,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let (lo, hi) = bounds(points.iter().copied());
    let height = hi.y - lo.y;
    if !(0.29..=1.6).contains(&height) || height < (hi.z - lo.z) * 1.08 {
        return Ok(());
    }
    let left = kind == Kind::Left;
    let (Ok((_, knee)), Ok((_, hip))) = (
        bone(profile, if left { "calf_l" } else { "calf_r" }),
        bone(profile, if left { "thigh_l" } else { "thigh_r" }),
    ) else {
        return Ok(());
    };
    if knee.y <= ankle.y || hip.y <= knee.y {
        return Ok(());
    }
    let rise = (knee.y - ankle.y) * 0.25;
    let mut shift = [DVec3::ZERO; 17];
    // End the cuff below the fold where the two thighs meet. In a
    // seated pose a ring at the hip joint spans the opposite leg.
    let cuff = knee.y + (hip.y - knee.y) * 0.68;
    let y_scale = ((cuff - lo.y) / height).clamp(0.65, 1.);
    for (i, offset) in shift.iter_mut().enumerate() {
        let y = lo.y + height * i as f64 / 16.;
        let t = lo.y + (y - lo.y) * y_scale;
        if t <= ankle.y + 0.4 * rise {
            continue;
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        let (a, b) = bounds(
            points
                .iter()
                .copied()
                .filter(|p| (p.y - y).abs() <= height * 0.055),
        );
        if !a.is_finite() {
            continue;
        }
        let target = if t < knee.y {
            ankle.lerp(knee, (t - ankle.y) / (knee.y - ankle.y))
        } else {
            knee.lerp(hip, (t - knee.y) / (hip.y - knee.y))
        };
        *offset = (target - (a + b) * 0.5).with_y(0.).clamp_length_max(0.15);
    }
    for _ in 0..3 {
        let old = shift;
        for i in 1..16 {
            shift[i] = old[i] * 0.5 + (old[i - 1] + old[i + 1]) * 0.25;
        }
    }
    for p in points {
        let t = 16. * (p.y - lo.y) / height;
        let i = (t as usize).min(15);
        p.y = lo.y + (p.y - lo.y) * y_scale;
        *p += shift[i].lerp(shift[i + 1], t - i as f64) * smooth((p.y - ankle.y) / rise);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slanted_thigh_boot_still_faces_the_toe() {
        let mut boot = vec![];
        for (height, offset, start, end, width) in [
            (0., 0., -0.06, 0.21, 0.06),
            (0.4, -0.05, -0.06, 0.07, 0.065),
            (1., -0.12, -0.10, 0.11, 0.085),
        ] {
            for x in [-width, width] {
                for z in [start, end] {
                    boot.push(DVec3::new(x + offset, height, z));
                }
            }
        }
        for roll in [0., std::f64::consts::PI, std::f64::consts::FRAC_PI_2] {
            let turn = DMat3::from_rotation_x(roll) * DMat3::from_rotation_y(0.46);
            let scan: Vec<_> = boot.iter().map(|p| turn * *p).collect();
            let rotation = frame(&scan).expect("shaft and a distinct sole");
            assert!((rotation.determinant() - 1.).abs() < 1e-8);
            assert!((rotation * turn * DVec3::Z).z > 0.999);
            assert!((rotation * turn * DVec3::Y).y > 0.999);
        }
        assert!(frame(&boot[..4]).is_none());
    }
}
