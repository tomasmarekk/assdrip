//! Full outfits exported with the origin between the feet. A flared
//! skirt or hood can invalidate the usual width comparison at the ends.
use super::{DMat3, DVec3, bounds};

// Only trust a centred source standing on its origin. For a shorter
// skirt set the same origin can lie below the hem. A previous yaw
// correction may have moved the vertical axis onto X for short sets.
// Return the fraction of height below the hem in that case.
pub(super) fn orientation(lo: DVec3, hi: DVec3) -> Option<(DMat3, Option<f64>)> {
    let size = hi - lo;
    let mid = (lo + hi) * 0.5;
    let y_down = DMat3::from_diagonal(DVec3::new(1., -1., -1.));
    if size.y > 1e-8
        && (0.16..0.84).contains(&(size.x / size.y))
        && size.z < size.y * 0.60
        && mid.x.abs() < size.x * 0.12
        && mid.z.abs() < size.y * 0.18
    {
        if hi.y.abs() < size.y * 0.075 {
            return Some((y_down, None));
        }
        if (0.48..0.9).contains(&(-hi.y / size.y)) {
            return Some((y_down, Some(hi.y / lo.y)));
        }
    }
    if size.x > 1e-8
        && (0.6..1.1).contains(&(size.y / size.x))
        && size.z < size.x * 0.4
        && mid.y.abs() < size.y * 0.08
        && mid.z.abs() < size.x * 0.16
        && (0.48..0.9).contains(&(lo.x / size.x))
    {
        return Some((
            DMat3::from_cols(DVec3::Y, -DVec3::X, DVec3::Z),
            Some(lo.x / hi.x),
        ));
    }
    None
}

// A short sleeveless set can retain a ground plane a full garment height
// below its hem. Treating the widest end as shoulders then turns the skirt
// upside down. Require a flared lower edge and an enclosed waist and chest.
pub(in crate::studio::pattern) fn short_set(
    lo: DVec3,
    hi: DVec3,
    points: &[DVec3],
) -> Option<(DMat3, f64)> {
    let size = hi - lo;
    let axis = if lo.y > 0. && size.y > size.x.max(size.z) {
        DMat3::IDENTITY
    } else if hi.z < 0. && size.z > size.x.max(size.y) {
        if size.y > size.x {
            DMat3::from_cols(DVec3::Z, -DVec3::X, -DVec3::Y)
        } else {
            DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)
        }
    } else {
        return None;
    };
    let d = (axis * size).abs();
    let mid = axis * ((hi + lo) * 0.5);
    if d.y < 1e-8
        || !(0.9..1.35).contains(&(mid.y / d.y - 0.5))
        || !(0.42..0.82).contains(&(d.x / d.y))
        || !(0.24..0.58).contains(&(d.z / d.y))
        || mid.x.abs() > 0.05 * d.y
        || mid.z.abs() > 0.09 * d.y
    {
        return None;
    }
    let floor = mid.y - 0.5 * d.y;
    let row = |h: f64| {
        bounds(
            points
                .iter()
                .map(|p| axis * *p / d.y)
                .filter(|p| (p.y - floor / d.y - h).abs() < 0.055),
        )
    };
    let (a, b) = row(0.13)?;
    let (c, d1) = row(0.56)?;
    let (e, f) = row(0.78)?;
    if b.x - a.x < 1.22 * (d1.x - c.x)
        || b.x - a.x < 1.13 * (f.x - e.x)
        || [a, c, e].iter().any(|v| v.x > -0.12 || v.z > -0.05)
        || [b, d1, f].iter().any(|v| v.x < 0.12 || v.z < 0.05)
    {
        return None;
    }
    Some((axis, floor + d.y))
}

// A narrow cap needs material over the midline, a narrower neck than
// the shoulders and a pair of shoulders below it. A halter top or the
// shoulders of a plain jacket can otherwise look like a hood.
pub(super) fn crown(points: &[DVec3]) -> bool {
    let cap = bounds(points.iter().copied().filter(|p| p.y > -0.08));
    let neck = bounds(
        points
            .iter()
            .copied()
            .filter(|p| (-0.14..-0.09).contains(&p.y)),
    );
    let torso = bounds(
        points
            .iter()
            .copied()
            .filter(|p| (-0.28..-0.09).contains(&p.y)),
    );
    cap.zip(torso).is_some_and(|((l, h), (a, b))| {
        (0.07..0.20).contains(&(h.x - l.x))
            && (b.x - a.x) > 0.30
            && l.x > -0.15
            && h.x < 0.15
            && neck.is_none_or(|(l, h)| h.x - l.x < 0.24)
            && points.iter().any(|p| p.y > -0.045 && p.x.abs() < 0.014)
    })
}

// A broad hat can be as wide as the shoulders. Require a clear gap
// above the neckline, including across triangles, and a crown with
// substantial depth. The brim is separate from the sleeve field.
pub(super) fn brim(points: &[DVec3], components: &[Vec<usize>]) -> bool {
    let short = points.iter().any(|p| (-0.14..-0.10).contains(&p.y));
    let cut = if short { -0.094 } else { -0.10 };
    if short && points.iter().any(|p| (-0.119..cut).contains(&p.y)) {
        return false;
    }
    let hat = bounds(points.iter().copied().filter(|p| p.y >= cut));
    let neck = bounds(points.iter().copied().filter(|p| {
        if short {
            (-0.23..-0.13).contains(&p.y) && p.x.abs() < 0.08
        } else {
            (-0.18..-0.14).contains(&p.y)
        }
    }));
    hat.zip(neck).is_some_and(|((l, h), (a, b))| {
        (0.20..0.42).contains(&(h.x - l.x))
            && (0.2..0.45).contains(&(h.z - l.z))
            && (l.x + h.x).abs() < 0.075
            && h.y - l.y > 0.042
            && (b.x - a.x) < 0.24
            && a.x < -0.02
            && b.x > 0.02
            && !components.iter().any(|ids| {
                ids.iter().any(|&i| points[i].y >= cut) && ids.iter().any(|&i| points[i].y < cut)
            })
    })
}

// A small disconnected fastener can sit at the source origin. Do not
// scale both trouser legs to that point. Require an empty interval and
// two substantial cuffs above it. The fastener stays in the garment.
pub(super) fn ankles(points: &[DVec3], components: &[Vec<usize>]) -> Option<f64> {
    let (a, b) = bounds(points.iter().copied().filter(|p| p.y < -0.95))?;
    if (b - a).length() > 0.025 || a.x.abs().max(b.x.abs()) > 0.02 {
        return None;
    }
    let mut cuffs = [0_f64; 2];
    for ids in components {
        let panel = || ids.iter().map(|&i| points[i]);
        let (lo, hi) = bounds(panel())?;
        if lo.y < -0.95 && hi.y >= -0.95 {
            return None;
        }
        // Straps can extend below the fabric. Measure the continuous
        // panels which reach from the lower leg towards the waist.
        if !(-0.95..-0.8).contains(&lo.y) || hi.y < -0.4 {
            continue;
        }
        let (l, h) = bounds(panel().filter(|p| p.y < -0.8))?;
        if l.x * h.x <= 0.
            || !((0.035..0.2).contains(&(h.x - l.x)) && (0.035..0.2).contains(&(h.z - l.z)))
        {
            continue;
        }
        let slot = &mut cuffs[usize::from(l.x > 0.)];
        *slot = slot.max(-lo.y);
    }
    let [l, r] = cuffs;
    (l > 0. && (l - r).abs() < 0.025).then_some(l.max(r))
}

pub(super) fn paired_boots(points: &[DVec3]) -> bool {
    let boots = || points.iter().copied().filter(|p| p.y < -0.86);
    if boots().any(|p| p.x.abs() < 0.021 || p.x.abs() > 0.18) {
        return false;
    }
    [-1., 1.].into_iter().all(|side| {
        bounds(boots().filter(|p| p.x * side > 0.)).is_some_and(|(lo, hi)| {
            lo.y < -0.97
                && (0.1..0.24).contains(&(hi.z - lo.z))
                && (0.035..0.13).contains(&(hi.x - lo.x))
        })
    })
}

// A narrow outfit can be exported with both sleeves hanging alongside
// the hips. Move the entire sleeve (and cuff trim), not a strip of the
// trousers or skirt that shares its X coordinate. Require a mirrored
// pair of long, separate panels before overriding the blended field.
pub(super) fn lower_panels(points: &[DVec3], components: &[Vec<usize>], narrow: bool) -> Vec<bool> {
    let flared = !narrow && points.iter().any(|p| p.y < -0.65 && p.x.abs() > 0.25);
    let mut active = [false; 2];
    let mut fixed = vec![false; points.len()];
    let (xmin, reach, low) = if narrow {
        (0.182, 0.242, -0.75)
    } else {
        (0.126, 0.175, -0.5)
    };
    for ids in components {
        let Some((a, b)) = bounds(ids.iter().map(|&i| points[i])) else {
            continue;
        };
        let m = (a + b) * 0.5;
        let size = b - a;
        if size.y > if narrow { 0.35 } else { 0.20 }
            && a.y > low
            && b.y > -0.22
            && m.x.abs() > xmin
            && size.x < 0.20
            && a.x.abs().max(b.x.abs()) > reach
        {
            active[usize::from(m.x > 0.)] = true;
        }
        let fixed_panel = if flared {
            a.y < -0.39 || m.x.abs() < 0.102 || size.x > 0.15 || size.z > 0.17
        } else {
            a.y < low || m.x.abs() < xmin || size.x > 0.20
        };
        if fixed_panel {
            for &i in ids {
                fixed[i] = true;
            }
        }
    }
    if active == [true, true] {
        fixed
    } else {
        Vec::new()
    }
}

// Only translate whole, isolated pieces of small trim buried in the
// torso. Join coincident seam vertices for this decision, so a separate
// UV chart cannot be pulled away from a larger panel.
pub(super) fn islands(points: &[DVec3], parts: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut keys = std::collections::HashMap::new();
    let mut graph = vec![Vec::new(); parts.len()];
    for (j, ids) in parts.iter().enumerate() {
        for &i in ids {
            let key = points[i].to_array().map(f64::to_bits);
            if let Some(k) = keys.insert(key, j)
                && k != j
            {
                graph[j].push(k);
                graph[k].push(j);
            }
        }
    }
    ad_geometry::components(&graph)
        .into_iter()
        .map(|group| {
            group
                .iter()
                .flat_map(|&j| parts[j].iter().copied())
                .collect()
        })
        .collect()
}

pub(super) fn trim(
    profile: &super::Profile,
    topology: &ad_geometry::Topology,
    points: &mut [DVec3],
    height: f64,
    base: f64,
    stop: &super::AtomicBool,
) -> super::Result<()> {
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(super::author::failure)?;
    let groups = islands(points, &topology.components);
    for (j, ids) in groups.iter().enumerate() {
        if j % 1024 == 0 {
            ad_geometry::check(stop).map_err(super::author::failure)?;
        }
        let Some((a, b)) = bounds(ids.iter().map(|&i| points[i])) else {
            continue;
        };
        let m = (a + b) * 0.5;
        if (b - a).length() > height * 0.034
            || !(0.52..0.77).contains(&((m.y - base) / height))
            || m.x.abs() > 0.048 * height
        {
            continue;
        }
        let hit = skin.nearest(m);
        if hit.gap(m).is_none_or(|gap| gap >= -0.004) {
            continue;
        }
        let Some(dir) = (hit.point - m).try_normalize() else {
            continue;
        };
        let extent = ids
            .iter()
            .map(|&i| (m - points[i]).dot(dir))
            .fold(0., f64::max);
        let shift = hit.point - m + dir * (extent + 0.006);
        if shift.length() > 0.076 * height {
            continue;
        }
        for &i in ids {
            points[i] += shift;
        }
    }
    Ok(())
}

// Some outfits include detached hand coverings and no sleeves. Require
// a clear gap, including across triangles, and a counterpart on both
// sides. Use a single rotation per hand to retain the authored shape.
pub(super) fn gauntlets(
    points: &[DVec3],
    components: &[Vec<usize>],
    profile: &super::Profile,
) -> Option<[(DVec3, DMat3, DVec3); 2]> {
    if points.iter().any(|p| (0.18..0.22).contains(&p.x.abs())) {
        return None;
    }
    for ids in components {
        let (a, b) = bounds(ids.iter().map(|&i| points[i]))?;
        if (a.x < -0.21 && b.x > -0.21) || (a.x < 0.21 && b.x > 0.21) {
            return None;
        }
    }
    let pose = |sign: f64, suffix: &str| {
        let side = || points.iter().copied().filter(|p| p.x * sign > 0.22);
        let (a, b) = bounds(side())?;
        if a.y < -0.49
            || b.y > -0.18
            || !(0.08..0.17).contains(&(b.x - a.x))
            || !(0.045..0.145).contains(&(b.z - a.z))
        {
            return None;
        }
        let c = (a + b) * 0.5;
        if !(0.24..0.42).contains(&c.x.abs()) || !(0.07..0.18).contains(&(b.y - a.y)) {
            return None;
        }
        let wrist = super::middle(side().filter(|p| (p.x - c.x) * sign < -0.032))?;
        let tips = super::middle(side().filter(|p| (p.x - c.x) * sign > 0.036))?;
        let direction = (tips - wrist).try_normalize()?;
        let get = |name: &str| {
            let key = format!("{name}_{suffix}");
            profile
                .rig
                .0
                .iter()
                .find(|b| b.name == key)
                .map(|b| b.bind.w_axis.truncate())
        };
        let goal = get("hand")?;
        let tip = get("middle_03")?;
        let align = glam::DQuat::from_rotation_arc(direction, (tip - goal).try_normalize()?);
        Some((c, DMat3::from_quat(align), goal.lerp(tip, 0.28)))
    };
    Some([pose(-1., "r")?, pose(1., "l")?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flared_short_set_preserves_the_original_distance_above_ground() {
        let mut points = vec![DVec3::Y, 2. * DVec3::Y];
        for (h, x) in [(0.13, 0.31), (0.56, 0.17), (0.78, 0.2)] {
            points.push(DVec3::new(-x, 1. + h, -0.15));
            points.push(DVec3::new(x, 1. + h, 0.15));
        }
        let check = |p: &[DVec3]| {
            let (a, b) = bounds(p.iter().copied()).unwrap();
            short_set(a, b, p)
        };
        assert_eq!(check(&points), Some((DMat3::IDENTITY, 2.)));
        let sideways = points
            .iter()
            .map(|v| 100. * DVec3::new(v.z, -v.x, -v.y))
            .collect::<Vec<_>>();
        let (axis, top) = check(&sideways).unwrap();
        assert_eq!(axis * -DVec3::Z, DVec3::Y);
        assert_eq!(axis.determinant(), 1.);
        assert_eq!(top, 200.);
        assert!(check(&points.iter().map(|p| *p - DVec3::Y).collect::<Vec<_>>()).is_none());
        points[4].x = -0.28;
        points[5].x = 0.28;
        assert!(check(&points).is_none());
    }

    #[test]
    fn ground_origin_survives_unit_changes_but_not_centered_or_off_axis_geometry() {
        let lo = DVec3::new(-0.2, -1.6, -0.13);
        let hi = DVec3::new(0.2, 0.02, 0.14);
        for scale in [0.01, 1., 1000.] {
            let (axis, low) = orientation(lo * scale, hi * scale).unwrap();
            assert_eq!(axis * -DVec3::Y, DVec3::Y);
            assert_eq!(axis.determinant(), 1.);
            assert_eq!(low, None);
        }
        let offset = DVec3::Y * 0.79;
        assert!(orientation(lo + offset, hi + offset).is_none());
        assert!(orientation(lo + DVec3::X, hi + DVec3::X).is_none());
        assert!(orientation(lo, hi.with_z(1.6)).is_none());
        assert!(orientation(lo, lo).is_none());
    }

    #[test]
    fn raised_hem_preserves_its_fraction_of_the_height_above_ground() {
        for (lo, hi, up) in [
            (
                DVec3::new(-0.3, -1.6, -0.14),
                DVec3::new(0.3, -0.64, 0.12),
                -DVec3::Y,
            ),
            (
                DVec3::new(0.64, -0.4, -0.14),
                DVec3::new(1.6, 0.4, 0.12),
                DVec3::X,
            ),
        ] {
            let (axis, fraction) = orientation(lo, hi).unwrap();
            assert_eq!(axis * up, DVec3::Y);
            assert_eq!(axis.determinant(), 1.);
            assert!((fraction.unwrap() - 0.40).abs() < 1e-8);
        }
    }

    #[test]
    fn straps_and_upper_sleeves_do_not_read_as_a_covered_head() {
        let mut points = vec![];
        for side in [-1., 1.] {
            for (x, y) in [(0.064, 0.), (0.059, -0.10), (0.22, -0.23)] {
                points.push(DVec3::new(x * side, y, 0.));
            }
        }
        assert!(!crown(&points));
        points.push(DVec3::new(0., -0.01, 0.07));
        assert!(crown(&points));
        points.push(DVec3::new(-0.29, -0.11, 0.));
        assert!(!crown(&points));
    }

    #[test]
    fn detached_shoes_require_two_separate_volumes() {
        let mut points = vec![];
        for side in [-1., 1.] {
            points.push(DVec3::new(0.04 * side, -1., 0.11));
            points.push(DVec3::new(0.12 * side, -0.9, -0.046));
        }
        assert!(paired_boots(&points));
        assert!(!paired_boots(&points[..2]));
        points.push(DVec3::new(0., -0.98, 0.));
        assert!(!paired_boots(&points));
    }

    #[test]
    fn side_panels_keep_the_hips_clear_of_a_matching_sleeve_pair() {
        let points = [
            DVec3::new(-0.15, -0.10, 0.),
            DVec3::new(-0.27, -0.66, 0.),
            DVec3::new(0.15, -0.10, 0.),
            DVec3::new(0.27, -0.66, 0.),
            DVec3::new(0.18, -0.65, 0.),
            DVec3::new(0., -0.8, 0.),
        ];
        let parts = [vec![0, 1], vec![2, 3], vec![4, 5]];
        assert_eq!(
            lower_panels(&points, &parts, true),
            [false, false, false, false, true, true]
        );
        assert!(lower_panels(&points, &parts[1..], true).is_empty());
    }

    #[test]
    fn small_parts_on_the_ground_do_not_define_the_end_of_both_trouser_legs() {
        let mut points = vec![DVec3::NEG_Y];
        for side in [-1., 1.] {
            points.push(DVec3::new(0.03 * side, -0.87, 0.04));
            points.push(DVec3::new(0.12 * side, -0.82, -0.05));
            points.push(DVec3::new(0.08 * side, -0.36, -0.03));
        }
        points.push(DVec3::new(0.05, -0.925, -0.01));
        let parts = [vec![0], vec![1, 2, 3], vec![4, 5, 6], vec![7]];
        assert_eq!(ankles(&points, &parts), Some(0.87));
        assert_eq!(
            ankles(&points, &[vec![0, 1, 2, 3], vec![4, 5, 6], vec![7]]),
            None
        );
        assert_eq!(ankles(&points, &parts[..2]), None);
        points[0].x = 0.07;
        assert_eq!(ankles(&points, &parts), None);
    }

    #[test]
    fn a_split_uv_seam_cannot_turn_a_panel_into_separate_trim() {
        let points = [DVec3::X, DVec3::ZERO, DVec3::ZERO, DVec3::Y, DVec3::Z];
        let parts = [vec![0, 1], vec![2, 3], vec![4]];
        assert_eq!(islands(&points, &parts), [vec![0, 1, 2, 3], vec![4]]);
    }

    #[test]
    fn only_a_detached_brim_can_extend_a_broad_outfit_above_the_head() {
        let points = [
            DVec3::new(-0.16, -0.09, -0.12),
            DVec3::new(0.16, 0., 0.15),
            DVec3::new(-0.06, -0.16, -0.02),
            DVec3::new(0.06, -0.16, -0.02),
        ];
        assert!(brim(&points, &[vec![0, 1], vec![2, 3]]));
        assert!(!brim(&points, &[vec![0, 1, 2, 3]]));
        assert!(!brim(&points[..2], &[vec![0, 1]]));
        let mut compact = points;
        compact[2].y = -0.135;
        compact[3].y = -0.135;
        assert!(brim(&compact, &[vec![0, 1], vec![2, 3]]));
        assert!(!brim(&compact, &[vec![0, 1, 2], vec![3]]));
        compact[2].y = -0.105;
        assert!(!brim(&compact, &[vec![0, 1], vec![2, 3]]));
    }
}
