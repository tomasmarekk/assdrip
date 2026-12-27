//! An open jacket or a rolled cuff may have no continuous horizontal
//! underarm section. Map the source tube directly to the reference arm.
//! A single continuous field carries the sleeve, its lining and its trim.
use super::{AtomicBool, DVec3, Mesh, Pattern, Profile, Result, author};
use ad_domain::kernel::pattern::{self as kernel, ShirtSource, outfit};
use glam::DMat3;

mod draped;
pub(super) mod dropped;
pub(super) mod ensemble;
pub(super) mod frames;
pub(super) mod ground;
pub(super) mod hanging;
mod mixed;

pub(super) fn bounds(mut points: impl Iterator<Item = DVec3>) -> Option<(DVec3, DVec3)> {
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

fn middle(points: impl Iterator<Item = DVec3>) -> Option<DVec3> {
    bounds(points).map(|(a, b)| (a + b) * 0.5)
}

pub(super) fn pattern_error(fault: kernel::Fault) -> ad_interchange::Error {
    author::failure(match fault {
        kernel::Fault::Cancelled => ad_geometry::Failure::Cancelled,
        kernel::Fault::Kernel => ad_geometry::Failure::InvalidInput,
    })
}

pub(super) fn paired(profile: &Profile) -> Option<[[DVec3; 3]; 2]> {
    Some([joints(profile, -1.)?, joints(profile, 1.)?])
}

pub(super) fn joints(profile: &Profile, sign: f64) -> Option<[DVec3; 3]> {
    let suffix = if sign > 0. { "_l" } else { "_r" };
    let joint = |name: &str| {
        let bone = profile
            .rig
            .0
            .iter()
            .find(|b| b.name.strip_suffix(suffix) == Some(name))?;
        Some(bone.bind.w_axis.truncate() * DVec3::new(sign, 1., 1.))
    };
    Some([joint("upperarm")?, joint("lowerarm")?, joint("hand")?])
}

pub(super) use self::kernel::Grade;

pub(super) fn register(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    grade: Grade,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let Some((lo, hi)) = bounds(mesh.positions.iter().copied()) else {
        return Ok(None);
    };
    if grade == Grade::Shoulders
        && dropped::tall(hi - lo)
        && let Some(result) = dropped::fit(profile, mesh, lo, hi, pattern, stop)?
    {
        return Ok(Some(result));
    }
    let source = ShirtSource {
        lo,
        hi,
        high: pattern.high,
        low: pattern.low,
        cuff: pattern.cuff,
        slope: pattern.straighten.to_radians().tan(),
        grade,
        low_neck: (pattern.turns == 0 && pattern.pose.is_none() && !pattern.skip_correction).into(),
    };
    let rig = paired(profile);
    kernel::shirt(&source, &mesh.positions, &profile.body.positions, rig, stop)
        .map_err(pattern_error)
}

// The full-body preset spans the ankles by default. A knee-length skirt
// with long sleeves can have a similar silhouette, but scaling it to the
// ankles takes both cuffs far beyond the hands. Never infer a different
// length from a custom zone range, pose, or direction.
pub(super) fn default_length(pattern: Pattern) -> Result<bool> {
    Ok(pattern.route(0)?.outfit != 0)
}

// A custom direction, a recovered assembly, and a reliable ground axis
// each take precedence over a better score for a different orientation.
pub(super) fn register_outfit(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let automatic = default_length(pattern)?;
    if mesh.positions.is_empty() {
        return Err(super::invalid("Check outfit dimensions."));
    }
    let mut extent = kernel::retention::bounds(&mesh.positions, stop).map_err(pattern_error)?;
    let restored = if automatic {
        mixed::restore(mesh, extent, stop)?
    } else {
        None
    };
    let mut source = mesh.positions.as_slice();
    let mut raised = None;
    let mut oriented;
    let mut fixed_axis = pattern.turns != 0;
    if let Some(recovered) = &restored {
        source = &recovered.positions;
        extent = kernel::retention::bounds(source, stop).map_err(pattern_error)?;
    } else if automatic && let Some((rotation, low)) = ground::orientation(extent[0], extent[1])? {
        oriented = mesh.positions.clone();
        kernel::orientation::apply(&mut oriented, Some(rotation), 0, stop)
            .map_err(pattern_error)?;
        source = &oriented;
        raised = low;
        fixed_axis = true;
        extent = kernel::retention::bounds(source, stop).map_err(pattern_error)?;
    }
    if profile.body.positions.is_empty() {
        return Err(super::invalid("Check the character."));
    }
    let [base, top] =
        kernel::retention::bounds(&profile.body.positions, stop).map_err(pattern_error)?;
    let body = [base.y, top.y - base.y];
    let [ground, height] = body;
    // Rotations preserve face connectivity. Cache only the unjoined rows
    // and leave coincident seams to the fitted pose of each trim pass.
    let mut graph = None;
    let mut solve = |trial: &outfit::Search| -> Result<_> {
        let pattern = Pattern {
            low: trial.low,
            high: trial.high,
            ..pattern
        };
        let (mut frame, mut points) = outfit::prepare(source, extent, trial, stop)
            .map_err(pattern_error)?
            .ok_or_else(|| super::invalid("Rotate the outfit upright in Self-position."))?;
        if trial.automatic != 0
            && let Some(draped) = draped::fit(
                profile,
                mesh,
                source,
                &points,
                (frame.floor, ground, height),
                stop,
            )?
        {
            return Ok((draped, frame));
        }
        let panels = match &graph {
            Some(rows) => rows,
            None => graph.insert(ground::connected(mesh, stop)?),
        };
        if let Some(aligned) = hanging(profile, panels, &points, pattern, height, stop)? {
            return Ok((aligned, frame));
        }
        let (source, landmarks) = frame
            .source(
                &points,
                panels,
                [pattern.low, pattern.high, pattern.cuff],
                raised,
                body,
            )
            .map_err(pattern_error)?;
        let paired = frame.pair != 0;
        // Long cuffs can reach the fingertip. Fall back to the wrist on
        // skeletons without a matching finger joint.
        let target = |sign| {
            let [root, elbow, wrist] = joints(profile, sign)?;
            let name = if sign > 0. {
                "middle_03_l"
            } else {
                "middle_03_r"
            };
            let tip = profile
                .rig
                .0
                .iter()
                .find(|bone| bone.name == name)
                .map_or(wrist, |bone| {
                    bone.bind.w_axis.truncate() * DVec3::new(sign, 1., 1.)
                });
            Some([root, elbow, wrist, tip])
        };
        let rig = target(-1.).zip(target(1.)).map(|(a, b)| [a, b]);

        ad_geometry::check(stop).map_err(author::failure)?;
        let gauntlets = if paired {
            ground::hand_frames(&landmarks, profile)
        } else {
            None
        };
        let protected = kernel::costume(
            source,
            &mut points,
            &profile.body.positions,
            rig,
            gauntlets,
            panels,
            stop,
        )
        .map_err(pattern_error)?;
        if protected && frame.trim != 0 {
            ground::trim(profile, panels, &mut points, height, ground, stop)?;
        }
        Ok((points, frame))
    };
    let mut search = outfit::Search::new(pattern.low, pattern.high, automatic);
    let (mut best, frame) = solve(&search)?;
    if let Some(source) = &restored {
        source.hands(profile, &mut best)?;
        return Ok(best);
    }
    if fixed_axis {
        return Ok(best);
    }
    let skin = ad_geometry::Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
    search
        .score(skin.query_index(), &best, body, &frame, stop)
        .map_err(pattern_error)?;
    while search.next != 0 {
        let (other, frame) = solve(&search)?;
        if search
            .score(skin.query_index(), &other, body, &frame, stop)
            .map_err(pattern_error)?
        {
            best = other;
        }
    }
    Ok(best)
}

// Some sets are exported in an unposed stance, with loose sleeves lying
// next to the skirt. A side view can overlap the two completely. Use the
// actual panel connectivity and only accept a left/right pair.
fn hanging(
    profile: &Profile,
    panels: &kernel::ground::Islands,
    points: &[DVec3],
    pattern: Pattern,
    height: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let (Some(left), Some(right)) = (joints(profile, -1.), joints(profile, 1.)) else {
        return Ok(None);
    };
    kernel::loose::fit_panels(points, panels, [left, right], height, pattern.high, stop)
        .map_err(pattern_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_isolated_trim_or_a_single_arm_cannot_trigger_sleeve_weights() {
        let joints = [[DVec3::ZERO, DVec3::X * 0.3, DVec3::X * 0.55]; 2];
        let covers_forearms = |points: &[DVec3], arms: &[DVec3]| {
            kernel::orientation::PatternRoute {
                cut: super::super::Cut::Upper as u8,
                ..Default::default()
            }
            .plan(0, points, arms)
            .unwrap()
            .armholes
                != 0
        };
        let mut points = vec![DVec3::new(-0.4, 0., 0.); 10];
        points.push(DVec3::new(0.4, 0., 0.));
        assert!(!covers_forearms(&points, joints.as_flattened()));
        points.extend((1..=5).map(|i| DVec3::new(0.4, 0.01 * f64::from(i), 0.)));
        assert!(covers_forearms(&points, joints.as_flattened()));
        assert!(!covers_forearms(&points, &[]));
    }

    #[test]
    fn only_a_default_full_body_fit_can_choose_a_shorter_hem() {
        let automatic = Pattern {
            cut: super::super::Cut::Outfit,
            low: 0.052,
            high: 0.879,
            cuff: 0.58,
            match_rise: false,
            turns: 0,
            straighten: 0.,
            pose: None,
            sleeve_weights: false,
            skip_correction: false,
        };
        assert!(default_length(automatic).unwrap());
        for manual in [
            Pattern {
                low: 0.07,
                ..automatic
            },
            Pattern {
                high: 0.87,
                ..automatic
            },
            Pattern {
                cuff: 0.677,
                ..automatic
            },
            Pattern {
                turns: 4,
                ..automatic
            },
            Pattern {
                straighten: 1.,
                ..automatic
            },
            Pattern {
                skip_correction: true,
                ..automatic
            },
        ] {
            assert!(!default_length(manual).unwrap());
        }
    }
}
