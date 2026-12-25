//! A flat bind pose can put the heel through a raised insole. Measure
//! the opening below the arch and lower the seat with a smooth transition
//! to the ball. Preserve the shaft above the ankle.
use super::*;

// Some exporters normalize every axis independently. A shoe confined
// to an exact cube has lost its aspect ratio, so the usual proportion
// priors cannot tell its side from its sole. Look for the broadest
// support under a narrower, off-centre opening.
pub(in crate::studio::accessory) fn normalized(size: DVec3) -> bool {
    size.max_element() > 0. && size.min_element() >= 0.9999 * size.max_element()
}

pub(super) fn cube(points: &[DVec3]) -> Option<DMat3> {
    let (a, b) = bounds(points.iter().copied());
    if !normalized(b - a) {
        return None;
    }
    let mut best = None;
    let mut area = 0.67;
    for i in 0..3 {
        for sign in [1., -1.] {
            let up = DVec3::AXES[i] * sign;
            let all = || points.iter().map(|p| (*p - a) / (b - a) - 0.5);
            let (lo, hi) = bounds(all().filter(|p| p.dot(up) < -0.38));
            let (c, d) = bounds(all().filter(|p| p.dot(up) > 0.36));
            let (x, z) = ((i + 1) % 3, (i + 2) % 3);
            let coverage = (hi[x] - lo[x]) * (hi[z] - lo[z]);
            let j = if d[x] - c[x] < d[z] - c[z] { x } else { z };
            if !lo.is_finite()
                || !c.is_finite()
                || coverage <= area
                || !(0.18..=0.75).contains(&(d[j] - c[j]))
                || (d[j] + c[j]).abs() < 0.12
            {
                continue;
            }
            let front = -DVec3::AXES[j] * (c[j] + d[j]).signum();
            best = Some(DMat3::from_cols(up.cross(front), up, front).transpose());
            area = coverage;
        }
    }
    best
}

// A large bow can look like a heel in the side silhouette. Check for
// a missing ground support, a broad, flat ceiling and a narrow opposite
// end before turning a low shoe back over.
pub(super) fn inverted(sample: &[DVec3], rotation: DMat3) -> bool {
    let points = || sample.iter().map(|p| rotation * *p);
    let (a, b) = bounds(points());
    let length = b.z - a.z;
    if length <= 0. || !(0.26..0.64).contains(&((b.y - a.y) / length)) {
        return false;
    }
    let section = |start: f64, end: f64| {
        bounds(
            points()
                .map(|p| (p - a) / length)
                .filter(|p| (start..end).contains(&p.z)),
        )
    };
    let (back, _) = section(-0.01, 0.12);
    let (low, high) = section(0.15, 0.40);
    let (toe, tip) = section(0.60, 0.85);
    back.y > 0.17
        && back.is_finite()
        && low.is_finite()
        && toe.is_finite()
        && high.x - low.x > 1.24 * (tip.x - toe.x)
        && high.y > (b.y - a.y) / length - 0.04
        && low.y < 0.08
        && high.y - tip.y > 0.07
}

// After turning a sandal over, the flat part of the upper does not
// necessarily have the same pitch as the ground. Balance the heel and
// the ball before taking the height of the arch.
pub(super) fn level(sample: &[DVec3], rotation: DMat3) -> DMat3 {
    let points = || sample.iter().map(|p| rotation * *p);
    let (a, b) = bounds(points());
    let support = |from: f64, to: f64| {
        points()
            .filter(|p| (from..to).contains(&((p.z - a.z) / (b.z - a.z))))
            .min_by(|p, q| p.y.total_cmp(&q.y))
    };
    if let (Some(heel), Some(toe)) = (support(0., 0.24), support(0.55, 0.92)) {
        let axis = toe - heel;
        DMat3::from_rotation_x(axis.y.atan2(axis.z).clamp(-0.3, 0.3)) * rotation
    } else {
        rotation
    }
}

fn arch(points: &[DVec3], lo: DVec3, length: f64) -> f64 {
    let mut profile = [f64::INFINITY; 20];
    for &p in points {
        let u = (p - lo) / length;
        let bin = ((20. * u.z) as usize).min(profile.len() - 1);
        profile[bin] = profile[bin].min(u.y);
    }
    let rear = profile[..5].iter().copied().fold(f64::INFINITY, f64::min);
    let toe = profile[11..17]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    if rear > 0.1 || toe > 0.1 {
        return 0.;
    }
    // Two neighbouring slices must both clear the ground. A seam or
    // a missing row of scan points isn't evidence of a heel.
    let rise = profile[3..10]
        .windows(2)
        .filter(|pair| pair[0].is_finite() && pair[1].is_finite())
        .map(|pair| pair[0].min(pair[1]))
        .fold(0., f64::max)
        - toe;
    if rise < 0.1 {
        0.
    } else {
        (rise + 0.04).min(0.39)
    }
}

fn support(profile: &Profile, kind: Kind, points: &mut [DVec3]) -> Result<bool> {
    let origin = bone(profile, kind.joint())?.1;
    let toe = bone(
        profile,
        if kind == Kind::Left {
            "ball_l"
        } else {
            "ball_r"
        },
    )?
    .1 - origin;
    let basis = DMat3::from_rotation_y(toe.x.atan2(toe.z));
    let local: Vec<_> = points
        .iter()
        .map(|p| basis.transpose() * (*p - origin))
        .collect();
    let (a, b) = bounds(local.iter().copied());
    let len = b.z - a.z;
    if len <= 0.01 || (b.x - a.x) > len * 1.25 {
        return Ok(false);
    }
    let rise = arch(&local, a, len);
    if rise <= 0. {
        // A turned-up toe and a thick protective sole may press into
        // the toe tips even though the heel is on the floor.
        let tip = local
            .iter()
            .filter(|p| p.z > a.z + len * 0.81)
            .map(|p| (p.y - a.y) / len)
            .fold(f64::INFINITY, f64::min);
        if !(0.048..0.17).contains(&tip) {
            return Ok(false);
        }
        for (p, q) in points.iter_mut().zip(local) {
            let u = (q - a) / len;
            p.y -= len
                * tip.min(0.066)
                * smooth((u.z - 0.4) / 0.42)
                * (1. - smooth((u.y - 0.1) / 0.27));
        }
        return Ok(true);
    }
    for (p, q) in points.iter_mut().zip(local) {
        let u = (q - a) / len;
        let shift = rise * (1. - smooth((u.z - 0.09) / 0.61));
        let lift = 1. - smooth((u.y - 0.48) / 0.80);
        let mut v = q;
        v.y -= len * (shift + 0.026) * lift;
        v.x += 0.1 * v.x * lift;
        *p = origin + basis * v;
    }
    Ok(true)
}

pub(in crate::studio::accessory) fn settle(
    profile: &Profile,
    source: &Mesh,
    kind: Kind,
    sides: Option<&[bool]>,
    out: &mut [DVec3],
    stop: &AtomicBool,
    fit: impl Fn(&mut [DVec3]) -> Result<()>,
) -> Result<()> {
    let mut alt = out.to_vec();
    let adjusted = if let Some(sides) = sides {
        let mut any = false;
        for (left, foot) in [(true, Kind::Left), (false, Kind::Right)] {
            ad_geometry::check(stop).map_err(author::failure)?;
            let indices: Vec<_> = sides
                .iter()
                .enumerate()
                .filter_map(|(i, &s)| (s == left).then_some(i))
                .collect();
            let mut half: Vec<_> = indices.iter().map(|&i| out[i]).collect();
            if support(profile, foot, &mut half)? {
                for (i, p) in indices.into_iter().zip(half) {
                    alt[i] = p;
                }
                any = true;
            }
        }
        any
    } else {
        support(profile, kind, &mut alt)?
    };
    fit(out)?;
    if source.positions.len() > 350_000 && !adjusted {
        return Ok(());
    }
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    if adjusted {
        let hits = |p: &[DVec3]| {
            skin.crossed_faces_at(source, p, stop)
                .map(|ids| ids.len())
                .map_err(author::failure)
        };
        let count = hits(out)?;
        if count == 0 {
            return Ok(());
        }
        fit(&mut alt)?;
        if hits(&alt)? < count {
            let quality = |p: &[DVec3]| pattern::Quality::precise(&skin, source, p, stop);
            if quality(out)?.accepts_sole(&quality(&alt)?) {
                out.copy_from_slice(&alt);
            }
        }
    }
    contour::panel::ease(
        source,
        &skin,
        out,
        sides,
        contour::panel::Support::Foot,
        stop,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_normalized_boot_uses_the_broad_sole_and_narrow_cuff() {
        let mut shoe = Vec::new();
        for (height, width, depth) in [(0., 1., 1.), (1., 0.8, 0.42)] {
            for x in [-width, width] {
                for z in [0., depth] {
                    shoe.push(DVec3::new(0.5 * x, height, z));
                }
            }
        }
        for roll in [0., std::f64::consts::FRAC_PI_2] {
            let rotation =
                DMat3::from_rotation_x(roll) * DMat3::from_rotation_y(std::f64::consts::FRAC_PI_2);
            let input: Vec<_> = shoe.iter().map(|p| rotation * *p).collect();
            let basis = cube(&input).expect("a broad horizontal sole");
            assert!((basis * rotation * DVec3::Y).y > 0.999);
            assert!((basis * rotation * DVec3::Z).z > 0.999);
        }
        shoe[0].x -= 0.02;
        assert!(cube(&shoe).is_none());
    }

    #[test]
    fn a_sandal_keeps_the_ball_and_heel_level() {
        let shoe = [
            DVec3::new(0., 0.12, 0.),
            DVec3::new(0., 0., 0.72),
            DVec3::new(0., 0.05, 1.),
        ];
        let basis = level(&shoe, DMat3::IDENTITY);
        assert!((basis * (shoe[0] - shoe[1])).y.abs() < 1e-10);
    }

    #[test]
    fn a_gap_in_a_flat_sole_does_not_raise_the_heel() {
        let sole = |arch: f64| {
            (0..20)
                .filter(|&i| i != 5)
                .map(|i| {
                    DVec3::new(
                        0.,
                        if (4..9).contains(&i) { arch } else { 0. },
                        (i as f64 + 0.5) / 20.,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(arch(&sole(0.), DVec3::ZERO, 1.), 0.);
        assert_eq!(arch(&sole(0.06), DVec3::ZERO, 1.), 0.);
        assert!((arch(&sole(0.21), DVec3::ZERO, 1.) - 0.25).abs() < 1e-8);
        assert_eq!(arch(&sole(0.98), DVec3::ZERO, 1.), 0.39);
    }

    #[test]
    fn a_bow_at_the_toe_is_distinct_from_a_grounded_heel() {
        let mut shoe = vec![];
        for (z, w, y, top) in [
            (0., 0.12, 0.28, 0.4),
            (0.3, 0.22, 0., 0.4),
            (0.75, 0.14, 0.08, 0.21),
            (1., 0.1, 0., 0.2),
        ] {
            for x in [-w, w] {
                shoe.push(DVec3::new(x, y, z));
                shoe.push(DVec3::new(x, top, z));
            }
        }
        assert!(inverted(&shoe, DMat3::IDENTITY));
        shoe.push(DVec3::ZERO);
        assert!(!inverted(&shoe, DMat3::IDENTITY));
    }
}
