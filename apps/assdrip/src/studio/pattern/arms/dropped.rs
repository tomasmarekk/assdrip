//! A jacket stored with both sleeves hanging down has a narrow channel
//! separating each cuff from the hip. Rotate about the shoulder, keeping
//! the waist below the chest instead of spreading it towards the hands.
use super::*;

pub(in crate::studio::pattern) fn tall(span: DVec3) -> bool {
    span.x > 1e-9
        && (1.04..1.58).contains(&(span.y / span.x))
        && (0.37..0.73).contains(&(span.z / span.x))
}

// With a tall silhouette, two low cuffs or a narrower collar below
// the hem can identify a reversed up axis. Require both sides to agree.
pub(in crate::studio::pattern) fn upright(
    up: DMat3,
    mid: DVec3,
    span: DVec3,
    points: &[DVec3],
) -> DMat3 {
    let mut tips = [0_f64; 2];
    let mut cuffs = [(1_f64, -1_f64); 2];
    for &p in points {
        let q = (up * (p - mid)) / span;
        if q.y.abs() > 0.455 {
            let tip = &mut tips[usize::from(q.y > 0.)];
            *tip = tip.max(q.x.abs());
        }
        if q.x.abs() > 0.425 {
            let cuff = &mut cuffs[usize::from(q.x > 0.)];
            cuff.0 = cuff.0.min(q.y);
            cuff.1 = cuff.1.max(q.y);
        }
    }
    if cuffs
        .iter()
        .all(|&(a, b)| b > a && (a + b < -0.18 || (a + b < 0.20 && tips[0] + 0.024 < tips[1])))
    {
        DMat3::from_diagonal(DVec3::new(1., -1., -1.)) * up
    } else {
        up
    }
}

struct Sleeve {
    rib: f64,
    end: f64,
    shoulder: DVec3,
    root: DVec3,
    axis: DVec3,
    span: DVec3,
    rotation: DMat3,
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    lo: DVec3,
    hi: DVec3,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let half = (hi.x - lo.x) * 0.5;
    let length = (hi.y - lo.y) / half;
    let center = ((hi + lo) * 0.5).with_y(hi.y);
    let mut points = mesh
        .positions
        .iter()
        .map(|&p| (p - center) / half)
        .collect::<Vec<_>>();
    let Some((bottom, top)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = top.y - bottom.y;
    if height < 1e-8 {
        return Ok(None);
    }
    let mut sleeves = Vec::new();
    for sign in [-1., 1.] {
        let side = || {
            points
                .iter()
                .filter(|p| p.x * sign > 0.)
                .map(|p| p.with_x(p.x.abs()))
        };
        let Some((min, max)) = bounds(side().filter(|p| p.x > 0.85)) else {
            return Ok(None);
        };
        let end = -min.y;
        if !(0.58..0.96).contains(&(end / length)) || max.y - min.y < length * 0.32 {
            return Ok(None);
        }
        let Some([root, elbow, wrist]) = joints(profile, sign) else {
            return Ok(None);
        };
        let hem = side()
            .filter(|p| p.y < -end - 0.06 * length)
            .map(|p| p.x)
            .fold(0., f64::max);
        if !(0.42..0.83).contains(&hem) {
            return Ok(None);
        }
        // Measure the side seam in the open part of the channel. On
        // padded coats it can be considerably narrower than the hem.
        // A gap in vertex samples may span a large triangle. Count
        // actual faces across each possible cut beside the waist.
        let mut count = [0i64; 202];
        for (i, f) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let tri = f.vertices.map(|v| points[v.0 as usize]);
            if tri
                .iter()
                .any(|q| q.x * sign <= 0. || !(-end - 0.01..-end * 0.76).contains(&q.y))
            {
                continue;
            }
            let x = tri.map(|q| q.x.abs().min(1.) * 200.);
            let first = x.into_iter().fold(f64::INFINITY, f64::min).ceil() as usize;
            let last = x.into_iter().fold(0., f64::max).floor() as usize;
            count[first] += 1;
            count[last + 1] -= 1;
        }
        let Some(rib) = channel(count, hem) else {
            return Ok(None);
        };
        let Some(tip) =
            middle(side().filter(|p| {
                p.x > rib + 0.01 && (-end - 0.01..-end + 0.06 * length).contains(&p.y)
            }))
        else {
            return Ok(None);
        };
        let shoulder = DVec3::new(0.61, -length * 0.23, tip.z * 0.42);
        let Some(axis) = (tip - shoulder).try_normalize() else {
            return Ok(None);
        };
        let target = elbow.lerp(wrist, ((end / length - 0.60) * 2.0).clamp(0., 1.));
        let span = target - root;
        let (Some(a), Some(b)) = (frame(axis), span.try_normalize().and_then(frame)) else {
            return Ok(None);
        };
        let rotation = b * a.transpose();
        sleeves.push(Sleeve {
            rib,
            end,
            shoulder,
            root,
            axis,
            span: span / (tip - shoulder).length(),
            rotation,
        });
    }
    let scale = height * (pattern.high - pattern.low) / (length * 0.88);
    let pivot = DVec3::new(
        0.,
        bottom.y + height * (pattern.high + 0.04),
        0.5 * (sleeves[0].root.z + sleeves[1].root.z),
    );
    for (i, p) in points.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let Sleeve {
            rib,
            end,
            shoulder,
            root,
            axis,
            span,
            rotation,
        } = sleeves[usize::from(p.x > 0.)];
        let q = p.with_x(p.x.abs());
        let delta = q - shoulder;
        let radial = delta - axis * delta.dot(axis);
        let sleeve = root + rotation * radial * scale + span * delta.dot(axis);
        let band = 0.004 + 0.19 * ramp(0.77, 0.47, -p.y / end);
        let fade = ramp(rib - band, rib + band, q.x)
            * ramp(0.04, 0.36, -p.y / length)
            * ramp(1.05, 1.005, -p.y / end);
        *p = (pivot + q * scale).lerp(sleeve, fade) * DVec3::new(p.x.signum(), 1., 1.);
    }
    Ok(Some((points, 0.42)))
}

// Check that material is present on both sides of the inferred channel.
// This also disqualifies a gap in an empty or very sparse section.
fn channel(mut count: [i64; 202], hem: f64) -> Option<f64> {
    for i in 1..count.len() {
        count[i] += count[i - 1];
    }
    let start = (hem * 0.78 * 200.).round() as usize;
    let finish = ((hem + 0.07).min(0.78) * 200.).round() as usize;
    let j = (start..finish).min_by_key(|&j| count[j] * 2 + count[j - 1] + count[j + 1])?;
    if !count[..j].iter().any(|&v| v > count[j]) || !count[j + 1..].iter().any(|&v| v > count[j]) {
        return None;
    }
    Some(j as f64 / 200.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_bilateral_low_cuff_reverses_the_axis() {
        let span = DVec3::new(0.6, 0.74, 0.32);
        assert!(tall(span));
        assert!(!tall(span.with_y(0.3)));
        let points = [
            DVec3::new(0.30, -0.23, 0.),
            DVec3::new(0.29, -0.06, 0.),
            DVec3::new(-0.3, -0.22, 0.),
            DVec3::new(-0.28, -0.05, 0.),
        ];
        for factor in [0.01, 1., 100.] {
            let points = points.map(|p| p * factor);
            let u = upright(DMat3::IDENTITY, DVec3::ZERO, span * factor, &points);
            assert_eq!(u.determinant(), 1.);
            assert_eq!(u * DVec3::Y, -DVec3::Y);
            assert_eq!(
                upright(DMat3::IDENTITY, DVec3::ZERO, span * factor, &points[..3]),
                DMat3::IDENTITY
            );
            assert_eq!(upright(u, DVec3::ZERO, span * factor, &points), u);
        }
    }

    #[test]
    fn cuff_gap_needs_two_panels_and_cannot_cut_across_a_broad_face() {
        let mut crossings = [0i64; 202];
        assert_eq!(channel(crossings, 0.68), None);
        crossings[75] += 1;
        crossings[122] -= 1;
        assert_eq!(channel(crossings, 0.68), None);
        crossings[125] += 1;
        crossings[187] -= 1;
        assert_eq!(channel(crossings, 0.68), Some(0.615));
        crossings[122] += 1;
        crossings[125] -= 1;
        assert_eq!(channel(crossings, 0.68), None);
    }
}
