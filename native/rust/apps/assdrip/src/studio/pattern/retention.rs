//! A row through a strap or an open back can be much narrower than the
//! chest. If grading it like a closed torso tears the pattern, compare the
//! complete drape with one registered at the shoulders instead. Keep the
//! same coverage, clearance, original topology and weight transfer policy.
use super::*;
use ad_domain::kernel::{
    pattern::retention as kernel,
    quality::{self, MeasureError, Plan, QualityCheck, Request, Trial},
};
use ad_geometry::Surface;

#[cfg(test)]
pub(super) fn automatic(p: Pattern) -> bool {
    p.route(0).unwrap().compare != 0
}

pub(in crate::studio) fn drape(
    skin: &Surface,
    mesh: &Mesh,
    proposal: &[DVec3],
    prior: &[DVec3],
    rule: Trial,
    stop: &AtomicBool,
) -> Result<QualityCheck> {
    quality::measure(skin.query_index(), mesh, proposal, prior, rule, stop).map_err(|e| match e {
        MeasureError::Stretch => invalid("Cannot measure garment stretch."),
        MeasureError::Coverage => invalid("Cannot measure garment coverage."),
        MeasureError::Surface => author::failure(ad_geometry::Failure::InvalidInput),
        MeasureError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
    })
}

// A loose end may be far from the skin and still be perfectly supported
// along its seams. Only consider replacing a lower-crossing drape when the
// real transfer cannot assign the original even at its maximum radius.
fn unsupported(
    profile: &Profile,
    mesh: &Mesh,
    positions: &[DVec3],
    cut: Cut,
    stop: &AtomicBool,
) -> Result<bool> {
    let mut fitted = mesh.clone();
    fitted.positions.clone_from_slice(positions);
    let mode = if cut == Cut::Sleeves {
        ad_motion::Registration::Sleeves(&profile.rig)
    } else {
        ad_motion::Registration::Aligned
    };
    let options = ad_motion::Options {
        distance_m: 0.30,
        limit: 8,
        lining: &[],
        pinned: &Default::default(),
    };
    let transfer = ad_motion::transfer_automatic(&profile.body, &fitted, options, mode, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    Ok(matches!(transfer, Err(ad_geometry::Failure::Unassigned(_))))
}

#[cfg(test)]
fn raised_sleeves(lo: DVec3, hi: DVec3) -> Result<Option<DMat3>> {
    origin(orientation::Axis::Shoulders, lo, hi)
}

// Keep the torso independent of the distance from shoulder to cuff.
// For close cuts, a small contact field can separate the two sides of
// an underarm fold that the broader torso field moved together.
fn sleeve_trial(
    grade: arms::Grade,
    ease_fold: bool,
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let source = kernel::bounds(&mesh.positions, stop).map_err(arms::pattern_error)?;
    let axis = if grade == arms::Grade::Shoulders {
        orientation::Axis::Trial
    } else {
        orientation::Axis::Sleeves
    };
    let (up, turn_count) = orientation::frame(axis, 0, source, &mesh.positions, stop)
        .and_then(|frame| frame.ok_or(ad_domain::kernel::pattern::Fault::Kernel))
        .map_err(arms::pattern_error)?;
    let oriented = (up != DMat3::IDENTITY || turn_count != 0)
        .then(|| orientation::transformed(mesh, Some(up), turn_count, stop))
        .transpose()
        .map_err(arms::pattern_error)?;
    let source = oriented.as_ref().unwrap_or(mesh);
    let Some(fit) = arms::register(profile, source, pattern, grade, stop)? else {
        return Ok(None);
    };
    finish_trial(profile, mesh, fit, gap, Pass::Sleeve(ease_fold), stop).map(Some)
}

// The bottom of a cropped top can consist solely of a bow on the
// back. Treating its two tails as a complete torso section maps one
// end through the stomach. Keep a single source frame through the
// chest, letting the wearer's actual sections determine the taper.
fn chest_trial(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    close: bool,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let src = Sections::new(mesh, stop)?;
    let body = Sections::new(&profile.body, stop)?;
    let target = shape(&body, Cut::Upper, true)?;
    let trial = kernel::chest(
        skirt::ranges(&src, &body, pattern.low, pattern.high),
        target.trunk(),
        close,
        &mesh.positions,
        stop,
    )
    .map_err(arms::pattern_error)?;
    let pull = if close { 1. } else { 0.4 };
    finish_trial(profile, mesh, (trial, pull), gap, Pass::Chest, stop)
}

pub(super) fn compare(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
) -> Result<()> {
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let sample = |source: &Mesh, p: &[DVec3]| {
        drape(&skin, source, p, &[], Trial::Registration, stop).map(|q| q.trial)
    };
    let current = sample(mesh, points)?;
    let rotated =
        |axis| orientation::transformed(mesh, Some(axis), 0, stop).map_err(arms::pattern_error);
    let extent = if pattern.cut == Cut::Upper {
        Some(kernel::bounds(&mesh.positions, stop).map_err(arms::pattern_error)?)
    } else {
        None
    };
    let oriented = if let Some([lo, hi]) = extent {
        raised_top(lo, hi)?.map(rotated).transpose()?
    } else {
        None
    };
    let mut vest = None;
    let mut plan = Plan::new(
        current,
        mesh.faces.len(),
        pattern.cut == Cut::Sleeves,
        oriented.is_some(),
    );
    if oriented.is_some() {
        plan.current.crossings = skin.track_crossings(mesh)(points, stop)
            .map_err(author::failure)?
            .len();
    }
    let chest = |source: &Mesh, close| chest_trial(pattern, profile, source, gap, close, stop).ok();
    let sleeve = |grade, snug| {
        sleeve_trial(grade, snug, pattern, profile, mesh, gap, stop)
            .ok()
            .flatten()
    };
    let rejected = || invalid("Invalid recovery request.");
    let mut step = plan.advance(None).map_err(arms::pattern_error)?;
    // An unavailable solver is an optional branch. Measurement failures,
    // a rejected plan and cancellation abort the pending operation.
    while step != Request::Done {
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut source = mesh;
        let attempt = match step {
            Request::ProbeVest => {
                vest = kernel::vest(extent.ok_or_else(rejected)?, &mesh.positions, stop)
                    .map_err(arms::pattern_error)?;
                plan.vest = vest.is_some().into();
                None
            }
            Request::Chest(close) => chest(oriented.as_ref().ok_or_else(rejected)?, close),
            Request::Recover => {
                source = oriented.as_ref().unwrap_or(mesh);
                let mut other = pattern;
                other.cut = Cut::Outfit;
                if oriented.is_some() {
                    other.turns = 4;
                }
                other
                    .preview(profile, source, gap, &Default::default(), stop)
                    .ok()
            }
            Request::Extended => sleeve(arms::Grade::Extended, false),
            Request::Remeasure => {
                plan.current = sample(mesh, points)?;
                None
            }
            Request::Vest => chest(&rotated(vest.ok_or_else(rejected)?)?, false),
            Request::Shoulders(snug) => sleeve(arms::Grade::Shoulders, snug),
            Request::Cuffs => cuff_trial(pattern, profile, mesh, gap, stop).ok().flatten(),
            Request::Support | Request::Done => return Err(rejected()),
        };
        ad_geometry::check(stop).map_err(author::failure)?;
        let Some(trial) = attempt else {
            step = plan.advance(None).map_err(arms::pattern_error)?;
            continue;
        };
        let mut candidate = if plan.precise != 0 {
            let pair = drape(&skin, source, &trial, points, Trial::Cuffs, stop)?;
            plan.current = pair.current;
            pair.trial
        } else {
            sample(source, &trial)?
        };
        let mut scan = skin.track_crossings(source);
        if plan.recount != 0 {
            plan.current.crossings = scan(points, stop).map_err(author::failure)?.len();
        }
        candidate.crossings = scan(&trial, stop).map_err(author::failure)?.len();
        drop(scan);
        let score = Some(candidate);
        step = plan.advance(score).map_err(arms::pattern_error)?;
        if step == Request::Support {
            plan.unsupported = unsupported(profile, source, points, pattern.cut, stop)?.into();
            step = plan.advance(score).map_err(arms::pattern_error)?;
        }
        if plan.accepted() {
            *points = trial;
        }
    }
    Ok(())
}

fn cuff_trial(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let alternative = if pattern.cut == Cut::Upper {
        extended_top(profile, mesh, pattern, stop)?.map(|p| (p, 0.37))
    } else {
        arms::hanging::fit(profile, mesh, pattern, stop)?
    };
    alternative
        .map(|fit| finish_trial(profile, mesh, fit, gap, Pass::Cuffs, stop))
        .transpose()
}

enum Pass {
    Chest,
    Sleeve(bool),
    Cuffs,
}

// Keep the same limit, contact and final resolution in every solver.
// Fold allowance is reserved for tight shoulders and cuffs.
fn finish_trial(
    profile: &Profile,
    mesh: &Mesh,
    (mut points, pull): (Vec<DVec3>, f64),
    gap: f64,
    pass: Pass,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let ease = matches!(pass, Pass::Sleeve(true) | Pass::Cuffs);
    let cut = if matches!(pass, Pass::Chest) {
        Cut::Upper
    } else {
        Cut::Placed
    };
    contour::strain::limit(mesh, &mut points, stop)?;
    contour::conform(
        profile,
        mesh,
        &mut points,
        contour::Target {
            cut: Some(cut),
            torso: None,
            locked: &[],
            gap: if ease { gap.max(0.007) } else { gap },
            pull,
        },
        stop,
    )?;
    if ease {
        let [lo, hi] =
            kernel::bounds(&profile.body.positions, stop).map_err(arms::pattern_error)?;
        contour::ease_sleeves(profile, &mut points, hi.y - lo.y, 0.016, stop)?;
    }
    if matches!(pass, Pass::Sleeve(_)) {
        // Moving the trim before refinement changes which side of a folded
        // cuff the next pass follows.
        contour::strain::resolve_stage(
            &profile.body,
            mesh,
            &mut points,
            contour::strain::Stage::BeforeRefinement,
            stop,
        )?;
        contour::refine_accessory(profile, mesh, &mut points, 0.018, stop)?;
    }
    contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
    Ok(points)
}

// A top can carry an entire pair of long sleeves even when its label
// describes only the bodice. Look for an outer band running downwards
// from each shoulder. A flared hem or a broad neckline is insufficient.
fn extended_axis(points: &[DVec3], stop: &AtomicBool) -> Result<Option<DMat3>> {
    let source = kernel::bounds(points, stop).map_err(arms::pattern_error)?;
    orientation::frame(orientation::Axis::Extended, 0, source, points, stop)
        .map(|v| v.map(|p| p.0))
        .map_err(arms::pattern_error)
}

fn extended_top(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(axis) = extended_axis(&mesh.positions, stop)? else {
        return Ok(None);
    };
    let work = orientation::transformed(mesh, Some(axis), 0, stop).map_err(arms::pattern_error)?;
    // A bodice has no arm zones. Use the long sleeve target only in
    // this candidate. An explicit short sleeve uses Cut::Sleeves.
    let sleeved = Pattern {
        cut: Cut::Sleeves,
        high: pattern.high.max(0.852),
        cuff: 0.58,
        ..pattern
    };
    let mut candidate = arms::register(profile, &work, sleeved, arms::Grade::Standard, stop)?;
    if candidate.is_none() {
        candidate = arms::register(profile, &work, sleeved, arms::Grade::Shoulders, stop)?;
    }
    Ok(candidate.map(|(p, _)| p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use quality::Drape;

    fn compare_scores(rule: Trial, old: Drape, trial: Drape, before: usize, after: usize) -> bool {
        quality::accepts(
            rule,
            Drape {
                crossings: before,
                ..old
            },
            Drape {
                crossings: after,
                ..trial
            },
        )
    }

    fn needs_alternative(score: Drape) -> bool {
        Plan::new(score, 0, true, false).advance(None).unwrap() == Request::Recover
    }

    #[test]
    fn both_outer_bands_must_descend_beyond_the_upper_arm() -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut points = vec![DVec3::new(0., -0.42, 0.12), DVec3::new(0., 0.07, -0.12)];
        for side in [-1., 1.] {
            for (x, y) in [(0.29, -0.1), (0.29, 0.06), (0.47, -0.18), (0.5, -0.3)] {
                points.push(DVec3::new(x * side, y, 0.));
            }
        }
        assert_eq!(extended_axis(&points, &stop)?, Some(DMat3::IDENTITY));
        for v in &mut points {
            *v = (*v + DVec3::Y * 0.15) * 100.;
        }
        assert_eq!(extended_axis(&points, &stop)?, Some(DMat3::IDENTITY));
        // A broad flat panel, or just one real sleeve, is insufficient.
        for sign in [1., -1.] {
            for v in &mut points {
                if v.x * sign > 40. {
                    v.y += 24.;
                }
            }
            assert!(extended_axis(&points, &stop)?.is_none());
        }
        assert!(extended_axis(&points, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn a_cleaner_cuff_cannot_trade_shape_for_new_contacts_or_a_floating_panel() {
        let original = Drape {
            stretch: 5.,
            rms: 0.02,
            farthest: 0.08,
            inside: 0,
            crossings: 0,
        };
        let mut trial = Drape {
            stretch: 1.5,
            ..original
        };
        assert!(compare_scores(Trial::Cuffs, original, trial, 20, 0));
        assert!(!compare_scores(Trial::Cuffs, original, trial, 0, 1));
        trial.inside = 1;
        assert!(!compare_scores(Trial::Cuffs, original, trial, 20, 0));
        trial.inside = 0;
        trial.farthest = 0.25;
        assert!(!compare_scores(Trial::Cuffs, original, trial, 20, 0));
        trial.farthest = 0.08;
        trial.stretch = 3.8;
        assert!(!compare_scores(Trial::Cuffs, original, trial, 20, 0));
    }

    #[test]
    fn a_thick_vest_needs_two_armholes_and_a_clear_torso() {
        for front in [-1., 1.] {
            let hi = DVec3::new(0.20, 0.16, 0.30);
            let mut rim = vec![];
            for i in 0..12 {
                let z = ((i as f64 + 0.5) / 12. - 0.5) * 0.60;
                let open = (2..=4).contains(&i);
                for side in [-1., 1.] {
                    let y = if open { 0.06 } else { 0. };
                    rim.push(DVec3::new(side * 0.2, y, z));
                    if side != front || i >= 3 {
                        rim.push(DVec3::new(0., side * 0.16, z));
                    }
                }
            }
            let test = |points: &[DVec3]| {
                kernel::vest([-hi, hi], points, &AtomicBool::new(false)).unwrap()
            };
            let frame = test(&rim).unwrap();
            assert_eq!(frame * -DVec3::Z, DVec3::Y);
            assert_eq!(frame * (front * DVec3::Y), DVec3::Z);
            assert_eq!(frame.determinant(), 1.);
            rim.push(DVec3::ZERO);
            assert!(test(&rim).is_none());
            rim.pop();
            rim.push(DVec3::new(-0.2, 0., -0.125));
            assert!(test(&rim).is_none());
        }
    }

    #[test]
    fn a_raised_x_up_shirt_uses_the_cuff_span_as_width() -> Result<()> {
        let lo = DVec3::new(1.02, -0.13, -0.42);
        let hi = DVec3::new(1.64, 0.15, 0.42);
        for scale in [0.01, 1., 100.] {
            let up = raised_sleeves(lo * scale, hi * scale)?.unwrap();
            assert_eq!(up * DVec3::X, DVec3::Y);
            assert_eq!(up * DVec3::Z, DVec3::X);
            assert_eq!(up.determinant(), 1.);
        }
        let shift = DVec3::X * 1.33;
        assert!(raised_sleeves(lo - shift, hi - shift)?.is_none());
        assert!(raised_sleeves(lo + DVec3::Z, hi + DVec3::Z)?.is_none());
        Ok(())
    }

    #[test]
    fn collar_correction_must_clear_the_lining_without_stretching_or_floating() {
        let original = Drape {
            inside: 5,
            stretch: 2.,
            rms: 0.04,
            farthest: 0.13,
            crossings: 0,
        };
        let mut next = Drape {
            inside: 0,
            stretch: 1.7,
            ..original
        };
        assert!(original.inside > 0);
        assert!(next.inside == 0);
        assert!(quality::accepts(Trial::Collar, original, next));
        next.inside = 5;
        assert!(!quality::accepts(Trial::Collar, original, next));
        next.inside = 0;
        next.stretch = 2.01;
        assert!(!quality::accepts(Trial::Collar, original, next));
        next.stretch = 1.7;
        next.farthest += 0.03;
        assert!(!quality::accepts(Trial::Collar, original, next));
    }

    #[test]
    fn shoulder_fit_must_retain_clearance_and_improve_the_accepted_drape() {
        let current = Drape {
            stretch: 1.45,
            rms: 0.023,
            farthest: 0.094,
            inside: 0,
            crossings: 0,
        };
        let candidate = Drape {
            stretch: 1.74,
            rms: 0.009,
            farthest: 0.041,
            inside: 0,
            crossings: 0,
        };
        assert!(compare_scores(Trial::Shoulders, current, candidate, 0, 0));
        assert!(!compare_scores(
            Trial::Shoulders,
            current,
            candidate,
            28,
            29
        ));
        assert!(!compare_scores(
            Trial::Shoulders,
            current,
            Drape {
                inside: 1,
                ..candidate
            },
            4,
            0
        ));
        assert!(!compare_scores(
            Trial::Shoulders,
            current,
            Drape {
                stretch: 2.6,
                ..candidate
            },
            0,
            0
        ));
        assert!(!compare_scores(
            Trial::Shoulders,
            current,
            Drape {
                rms: 0.021,
                ..candidate
            },
            0,
            0
        ));
    }

    #[test]
    fn narrow_ties_below_a_crop_top_stay_behind_the_torso() {
        let section = Oval {
            mid: DVec2::new(0., 0.015),
            radius: DVec2::new(0.085, 0.055),
        };
        let unit = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows: Default::default(),
        };
        let points = [
            DVec3::new(-0.02, 0., -0.26),
            DVec3::new(0.02, 0., -0.28),
            DVec3::new(0., 0., 0.29),
            DVec3::new(0.35, 1., 0.),
        ];
        for close in [true, false] {
            let trial = kernel::chest(
                skirt::ranges(&unit, &unit, 0.62, 0.88),
                &[section; STEPS + 1],
                close,
                &points,
                &AtomicBool::new(false),
            )
            .unwrap();
            let (left, right) = (trial[0], trial[1]);
            assert!(left.z < section.mid.y - section.radius.y);
            assert!(right.z < section.mid.y - section.radius.y);
            assert!(left.x < right.x && right.x - left.x < 0.012);
            assert!(trial[2].z > section.mid.y + section.radius.y);
        }
    }

    #[test]
    fn sleeve_projection_requires_less_stretch_and_fewer_intersections() {
        let current = Drape {
            stretch: 3.4,
            rms: 0.035,
            farthest: 0.15,
            inside: 3,
            crossings: 0,
        };
        let mut candidate = Drape {
            stretch: 1.75,
            ..current
        };
        assert!(compare_scores(Trial::Sleeves, current, candidate, 37, 30));
        assert!(!compare_scores(Trial::Sleeves, current, candidate, 0, 0));
        assert!(!compare_scores(Trial::Sleeves, current, candidate, 37, 61));
        candidate.farthest = 0.22;
        assert!(!compare_scores(Trial::Sleeves, current, candidate, 37, 30));
        candidate.farthest = 0.15;
        candidate.stretch = 3.2;
        assert!(!compare_scores(Trial::Sleeves, current, candidate, 37, 30));
    }

    #[test]
    fn a_smoother_cut_must_still_cover_the_body_without_more_crossings() {
        let current = Drape {
            stretch: 4.1,
            rms: 0.024,
            farthest: 0.14,
            inside: 5,
            crossings: 0,
        };
        assert!(needs_alternative(current));
        let mut candidate = Drape {
            stretch: 1.8,
            ..current
        };
        assert!(!needs_alternative(candidate));
        assert!(compare_scores(
            Trial::Registration,
            current,
            candidate,
            2,
            0
        ));
        assert!(!compare_scores(
            Trial::Registration,
            current,
            candidate,
            2,
            3
        ));
        candidate.inside = 12;
        assert!(!compare_scores(
            Trial::Registration,
            current,
            candidate,
            2,
            0
        ));
        candidate.inside = 0;
        candidate.rms = 0.06;
        assert!(!compare_scores(
            Trial::Registration,
            current,
            candidate,
            2,
            0
        ));
        candidate.rms = 0.022;
        candidate.farthest = 0.29;
        assert!(!compare_scores(
            Trial::Registration,
            current,
            candidate,
            2,
            0
        ));
    }

    #[test]
    fn preserve_explicit_source_direction_manual_placement_and_alternate_cut() {
        let p: Pattern =
            serde_json::from_str(r#"{"cut":"upper","low":0.57,"high":0.837,"cuff":0.58}"#).unwrap();
        assert!(automatic(p));
        assert!(automatic(Pattern {
            cut: Cut::Sleeves,
            ..p
        }));
        for cut in [Cut::Placed, Cut::Exact, Cut::Legs, Cut::Skirt, Cut::Outfit] {
            assert!(!automatic(Pattern { cut, ..p }));
        }
        assert!(!automatic(Pattern { turns: 4, ..p }));
        assert!(!automatic(Pattern {
            straighten: -1.,
            ..p
        }));
        assert!(!automatic(Pattern {
            skip_correction: true,
            ..p
        }));
    }
}
