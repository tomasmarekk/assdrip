//! A thumb often merges with the palm before a slice crosses the pinky.
//! Four aligned fingertips still identify the cuff end and knuckle axis.
//! Use them to seat the shell without claiming an exact five-digit match.
use super::*;
use ad_domain::kernel::gloves::{LandmarkError, Registration, landmarks::Hand};

#[cfg(test)]
use ad_domain::kernel::gloves::{self as kernel, Finger, Row, Sections};

fn landmark_error(error: LandmarkError) -> Error {
    match error {
        LandmarkError::Direction => invalid("Cannot estimate the glove direction."),
        LandmarkError::Section => invalid("Cannot inspect the glove cross-section."),
        LandmarkError::Interpolation => invalid("Cannot interpolate the glove landmarks."),
        LandmarkError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
    }
}

#[cfg(test)]
fn principal(points: &[DVec3]) -> Result<Option<DVec3>> {
    kernel::principal(points).map_err(|_| landmark_error(LandmarkError::Direction))
}

#[cfg(test)]
fn row(digits: [Finger; 4], along: DVec3) -> Result<Option<Row>> {
    Sections::rank(digits, along).map_err(landmark_error)
}

#[cfg(test)]
fn section(
    p: &[DVec3],
    adjacent: &Sections,
    along: DVec3,
    cut: f64,
    span: f64,
) -> Result<Option<Row>> {
    adjacent
        .section(p, along, cut, span)
        .map_err(landmark_error)
}

#[cfg(test)]
fn best_row(
    samples: &[DVec3],
    adjacent: &[Vec<usize>],
    axis: DVec3,
    stop: &AtomicBool,
) -> Result<Option<Row>> {
    Sections::new(adjacent)
        .best(samples, axis, stop)
        .map_err(landmark_error)
}

#[cfg(test)]
pub(super) fn palm_depth(
    samples: &[DVec3],
    adjacent: &[Vec<usize>],
    axis: DVec3,
) -> Result<Option<f64>> {
    Sections::new(adjacent)
        .palm(samples, axis)
        .map_err(landmark_error)
}

fn orient(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    if sides.len() != points.len() {
        return Err(invalid("Invalid glove position count."));
    }
    let mut rigid = points.to_vec();
    for left in [false, true] {
        if !sides.contains(&left) {
            continue;
        }
        let Some(hand) = hand_frame(profile, left)? else {
            continue;
        };
        let mut fit = Registration {
            root: hand.root,
            length: hand.length,
            frame: hand.proper,
            ..Registration::default()
        };
        Hand {
            left,
            faces: &mesh.faces,
            sides,
            body: &profile.body.positions,
        }
        .orient(points, &mut rigid, &mut fit, || hand.fingers(), stop)
        .map_err(landmark_error)?;
    }
    bound_correction(&rigid, &mesh.faces, points, stop)
}

fn wrong_side(profile: &Profile, points: &[DVec3], kind: Kind) -> Result<bool> {
    if !matches!(kind, Kind::GloveLeft | Kind::GloveRight) {
        return Ok(false);
    }
    let Some(hand) = hand_frame(profile, kind == Kind::GloveLeft)? else {
        return Ok(false);
    };
    Ok(thumb_points_back(points.iter().map(|p| {
        hand.frame.transpose() * (*p - hand.root) / hand.length
    })))
}

fn thumb_points_back(local: impl Iterator<Item = DVec3>) -> bool {
    let mut outer = 0;
    let mut inner = 0;
    for q in local {
        if q.x > 0.30 && (-0.85..-0.28).contains(&q.y) {
            outer += usize::from(q.z < -0.15);
            inner += usize::from(q.z > 0.10);
        }
    }
    outer > 30 && outer > inner * 4
}

// Use the original hand placement as a control. Detached armour and
// overlapping meshes can form credible-looking finger rows. Compare the
// finished candidates against the same material points and every face.
pub(in crate::studio::accessory) fn settle_shell(
    profile: &Profile,
    mesh: &Mesh,
    kind: Kind,
    sides: &[bool],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<ShellFit> {
    let pair = if kind == Kind::Gloves {
        spread::place(profile, mesh, sides, stop)?
    } else {
        None
    };
    let registered_pair = pair.is_some();
    let mut trial = pair.unwrap_or_else(|| points.to_vec());
    if !registered_pair {
        orient(profile, mesh, sides, &mut trial, stop)?;
    }
    let changed = trial != points;
    let mut matched = if changed && wrong_side(profile, &trial, kind)? {
        ShellFit::OppositeHand
    } else {
        ShellFit::Unmatched
    };
    let settle = |p: &mut [DVec3]| -> Result<Vec<DVec3>> {
        let seated = p.to_vec();
        contour::refine_accessory(profile, mesh, p, 0.009, stop)?;
        bound_correction(&seated, &mesh.faces, p, stop)?;
        clear_hand(&profile.body, mesh, &seated, p, stop)?;
        Ok(seated)
    };
    let mut seated = settle(points)?;
    if changed {
        let reference = settle(&mut trial)?;
        // A registered thumb can still be pressed into the web until
        // the panel pass. Compare the finished spread candidate, keeping
        // the original limits on both crossings and penetration depth.
        if registered_pair {
            release::finish(&profile.body, mesh, &reference, &mut trial, stop)?;
        }
        let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
        let mut scan = surface.track_crossings(mesh);
        let before = scan(points, stop).map_err(author::failure)?.len();
        let after = scan(&trial, stop).map_err(author::failure)?.len();
        if after <= before {
            let index = surface.query_index();
            let depth = |vertices: &[DVec3]| {
                Samples::Landmarks
                    .measure(&index, vertices, None, stop)
                    .map(|d| d.squared)
                    .map_err(probe_failure)
            };
            let accepted = depth(&trial)?;
            if accepted <= depth(points)? {
                points.copy_from_slice(&trial);
                if registered_pair {
                    if let Some(padded) =
                        reserve::finger_clearance(profile, mesh, sides, points, stop)?
                        && scan(&padded, stop).map_err(author::failure)?.len() <= after
                        && depth(&padded)? <= accepted
                    {
                        points.copy_from_slice(&padded);
                    }
                    return Ok(ShellFit::FingerRow);
                }
                seated = reference;
                // The island detector may have matched only one hand.
                // A spread registration requires both rows and both thumbs.
                if matched == ShellFit::Unmatched && kind != Kind::Gloves {
                    matched = ShellFit::FingerRow;
                }
            }
        }
    }
    release::finish(&profile.body, mesh, &seated, points, stop)?;
    if matches!(kind, Kind::GloveLeft | Kind::GloveRight) {
        let left = kind == Kind::GloveLeft;
        if let Some(candidate) = gauntlet::fit(profile, mesh, left, points, stop)? {
            points.copy_from_slice(&candidate);
            // The gauntlet matches the cuff axis and palm, not the
            // individual fingers of the rejected registration.
            matched = ShellFit::Unmatched;
        } else if let Some(candidate) = coverage::fit(profile, mesh, left, points, stop)? {
            points.copy_from_slice(&candidate);
        }
        if wrong_side(profile, points, kind)? {
            matched = ShellFit::OppositeHand;
        }
    }
    reserve::finish(profile, mesh, sides, points, stop)?;
    insertion::finish(profile, mesh, sides, points, stop)?;
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingertip_row_finds_the_pinky_without_a_separate_thumb() -> Result<()> {
        let turn = DMat3::from_rotation_x(1.2) * DMat3::from_rotation_z(-0.74);
        let mut points = Vec::new();
        let mut adjacent = vec![vec![]; 32];
        for (finger, length) in [0.26, 0.30, 0.22, 0.14].into_iter().enumerate() {
            for i in 0..8 {
                let id = points.len();
                let x = 0.15 - finger as f64 * 0.1;
                let y = 0.01 + length * i as f64 / 7.;
                points.push(turn * DVec3::new(x, y, 0.));
                if i > 0 {
                    adjacent[id - 1].push(id);
                    adjacent[id].push(id - 1);
                }
            }
        }
        let along = turn * DVec3::Y;
        assert!(principal(&points)?.is_some());
        assert!(principal(&[DVec3::NAN]).is_err());
        assert!(best_row(&points, &adjacent, along, &AtomicBool::new(true)).is_err());
        let row = section(&points, &Sections::new(&adjacent), along, 0., 1.)?.unwrap();
        assert!(row.across.dot(turn * DVec3::X) > 0.99);
        assert!(row.digits[0].height < row.digits[3].height);
        assert!(section(&points, &Sections::new(&adjacent), -along, -0.3, 1.)?.is_none());
        // A web joining two tips invalidates correspondence.
        adjacent[7].push(15);
        adjacent[15].push(7);
        assert!(section(&points, &Sections::new(&adjacent), along, 0., 1.)?.is_none());
        adjacent.pop();
        assert!(palm_depth(&points, &adjacent, along).is_err());
        Ok(())
    }

    #[test]
    fn a_slotted_cuff_is_not_a_row_of_fingertips() {
        let fingers = std::array::from_fn(|i| {
            let base = DVec3::X * (i as f64 * 0.1);
            Finger {
                base,
                tip: base + DVec3::Y * 0.2,
                height: 0.2,
            }
        });
        assert!(row(fingers, DVec3::Y).unwrap().is_none());
    }

    #[test]
    fn a_thumb_warning_requires_a_consistent_protrusion_on_the_back_of_the_hand() {
        let thumb = (0..60).map(|i| DVec3::new(0.35, -0.5 - i as f64 * 0.003, -0.2));
        assert!(thumb_points_back(thumb.clone()));
        assert!(!thumb_points_back(thumb.clone().take(6)));
        assert!(!thumb_points_back(thumb.clone().map(|p| p.with_z(0.2))));
        assert!(!thumb_points_back(
            thumb.clone().chain(thumb.map(|p| p.with_z(0.2)))
        ));
    }
}
