//! Full outfits exported with the origin between the feet. A flared
//! skirt or hood can invalidate the usual width comparison at the ends.
use super::{DMat3, DVec3};
use ad_domain::kernel::pattern::ground::{self as kernel, Hand, Scan};

pub(super) type HandFrames = [(DVec3, DMat3, DVec3); 2];

pub(super) fn orientation(lo: DVec3, hi: DVec3) -> super::Result<Option<(DMat3, Option<f64>)>> {
    let frame = kernel::frame(lo, hi, None).map_err(super::pattern_error)?;
    Ok(frame.map(|(axis, low)| (axis, (low != 0.).then_some(low))))
}

pub(in crate::studio::pattern) fn short_set(
    lo: DVec3,
    hi: DVec3,
    points: &[DVec3],
) -> super::Result<Option<(DMat3, f64)>> {
    kernel::frame(lo, hi, Some(points)).map_err(super::pattern_error)
}

pub(super) fn scan(points: &[DVec3], components: &[Vec<usize>]) -> super::Result<Scan> {
    kernel::scan(points, components).map_err(super::pattern_error)
}

// Only translate whole, isolated pieces of small trim buried in the
// torso. Join coincident seam vertices for this decision, so a separate
// UV chart cannot be pulled away from a larger panel.
pub(super) fn islands(
    mesh: &super::Mesh,
    stop: &super::AtomicBool,
) -> super::Result<kernel::Islands> {
    kernel::Islands::mesh(mesh, stop).map_err(super::pattern_error)
}

pub(super) fn connected(
    mesh: &super::Mesh,
    stop: &super::AtomicBool,
) -> super::Result<kernel::Islands> {
    kernel::Islands::connected(mesh, stop).map_err(super::pattern_error)
}

pub(super) fn trim(
    profile: &super::Profile,
    panels: &kernel::Islands,
    points: &mut [DVec3],
    height: f64,
    base: f64,
    stop: &super::AtomicBool,
) -> super::Result<()> {
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(super::author::failure)?;
    panels
        .trim(skin.query_index(), points, height, base, stop)
        .map_err(super::pattern_error)
}

// Some outfits include detached hand coverings and no sleeves. Require
// a clear gap, including across triangles, and a counterpart on both
// sides. Use a single rotation per hand to retain the authored shape.
pub(super) fn gauntlets(
    points: &[DVec3],
    components: &[Vec<usize>],
    profile: &super::Profile,
) -> super::Result<Option<HandFrames>> {
    Ok(hand_frames(&scan(points, components)?, profile))
}

pub(super) fn hand_frames(scan: &Scan, profile: &super::Profile) -> Option<HandFrames> {
    if scan.gloves == 0 {
        return None;
    }
    let pose = |hand: Hand, suffix: &str| {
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
        let align = glam::DQuat::from_rotation_arc(hand.direction, (tip - goal).try_normalize()?);
        Some((hand.center, DMat3::from_quat(align), goal.lerp(tip, 0.28)))
    };
    Some([pose(scan.left, "r")?, pose(scan.right, "l")?])
}

#[cfg(test)]
mod tests {
    use super::super::bounds;
    use super::*;

    fn crown(points: &[DVec3]) -> bool {
        scan(points, &[]).unwrap().crown != 0
    }
    fn brim(points: &[DVec3], parts: &[Vec<usize>]) -> bool {
        scan(points, parts).unwrap().brim != 0
    }
    fn ankles(points: &[DVec3], parts: &[Vec<usize>]) -> Option<f64> {
        let reach = scan(points, parts).unwrap().ankles;
        (reach > 0.).then_some(reach)
    }
    fn paired_boots(points: &[DVec3]) -> bool {
        scan(points, &[]).unwrap().paired != 0
    }

    #[test]
    fn a_flared_short_set_preserves_the_original_distance_above_ground() {
        let mut points = vec![DVec3::Y, 2. * DVec3::Y];
        for (h, x) in [(0.13, 0.31), (0.56, 0.17), (0.78, 0.2)] {
            points.push(DVec3::new(-x, 1. + h, -0.15));
            points.push(DVec3::new(x, 1. + h, 0.15));
        }
        let check = |p: &[DVec3]| {
            let (a, b) = bounds(p.iter().copied()).unwrap();
            short_set(a, b, p).unwrap()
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
            let (axis, low) = orientation(lo * scale, hi * scale).unwrap().unwrap();
            assert_eq!(axis * -DVec3::Y, DVec3::Y);
            assert_eq!(axis.determinant(), 1.);
            assert_eq!(low, None);
        }
        let offset = DVec3::Y * 0.79;
        assert!(orientation(lo + offset, hi + offset).unwrap().is_none());
        assert!(orientation(lo + DVec3::X, hi + DVec3::X).unwrap().is_none());
        assert!(orientation(lo, hi.with_z(1.6)).unwrap().is_none());
        assert!(orientation(lo, lo).unwrap().is_none());
        assert!(orientation(lo, DVec3::NAN).is_err());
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
            let (axis, fraction) = orientation(lo, hi).unwrap().unwrap();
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
            kernel::Islands::from_groups(&parts)
                .panels(&points, true)
                .unwrap(),
            [false, false, false, false, true, true]
        );
        assert!(
            kernel::Islands::from_groups(&parts[1..])
                .panels(&points, true)
                .unwrap()
                .is_empty()
        );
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
        let groups = kernel::Islands::parts(&points, &parts, &Default::default()).unwrap();
        assert_eq!(
            groups.iter().collect::<Vec<_>>(),
            [vec![0, 1, 2, 3], vec![4]]
        );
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
