//! A continuous envelope for open, sleeveless dresses. Separate UV islands
//! receive the same displacement at a shared position without welding seams.
use super::*;
#[cfg(test)]
use ad_domain::VertexId;
use ad_domain::kernel::dress::{self as kernel, Binding, Body, Fault, Lattice};
use ad_domain::{Mesh, Skin};
use ad_geometry::{Surface, contact::Scanner};
use glam::{DVec2, DVec3};

pub(super) mod gown;
mod neckline;
use super::contour::relief;
mod sleeves;
pub(crate) use neckline::{move_hardware, refit as refit_neckline};

pub(crate) fn flared(points: &[DVec3]) -> bool {
    check_flare(points).unwrap_or(false)
}

pub(crate) fn check_flare(points: &[DVec3]) -> Result<bool> {
    kernel::outline(points, Body::default())
        .map(|o| o.flared != 0)
        .ok_or_else(|| dress_error(Fault::Kernel))
}

fn dress_error(fault: Fault) -> Error {
    match fault {
        Fault::Scale => invalid("Check body scale before fitting a dress."),
        Fault::Bodice => invalid("No bodice found. Use manual placement."),
        Fault::Axis => {
            invalid("Cannot locate an open dress around the torso. Use manual placement.")
        }
        Fault::Outline => invalid("No suitable body outline at this height."),
        Fault::Height => invalid("Move the dress to shoulder height first."),
        Fault::Neckline => {
            invalid("Line up the neckline with the shoulders or enable auto-placement.")
        }
        Fault::Unchanged => invalid("The neckline already matches this spacing."),
        Fault::Pinned => invalid(
            "The neckline contains frozen points or a fabric mask. Use the sculpt brush to keep them in place.",
        ),
        Fault::Locked => invalid(
            "The neckline has locked weights or linked lining. Use the sculpt brush to preserve the binding.",
        ),
        Fault::Weights => invalid("Invalid dress weights."),
        Fault::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        Fault::Kernel => author::failure(ad_geometry::Failure::InvalidInput),
    }
}

struct Envelope {
    lattice: Lattice,
    floor: f64,
    height: f64,
    centre: DVec2,
    torso: Vec<bool>,
}

impl Envelope {
    fn new(profile: &Profile, stop: &AtomicBool) -> Result<Self> {
        let limit = profile
            .meta
            .get("max_garment_influences")
            .and_then(|v| v.as_u64())
            .unwrap_or(u64::MAX);
        let (lattice, torso) =
            Lattice::build(&profile.body, &profile.rig, limit, stop).map_err(dress_error)?;
        let Body { origin, height } = lattice.body;
        Ok(Self {
            lattice,
            floor: origin.y,
            height,
            centre: DVec2::new(origin.x, origin.z),
            torso,
        })
    }

    fn guide(&self, z: f64) -> Body {
        Body {
            origin: DVec3::new(self.centre.x, self.floor, z),
            height: self.height,
        }
    }
}

fn shape(
    env: &Envelope,
    mesh: &Mesh,
    gap: f64,
    align: bool,
    hem: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    env.lattice
        .shape(
            &mesh.positions,
            gap,
            kernel::Cut::Dress { align, hem },
            stop,
        )
        .map_err(dress_error)
}

fn sample_weights(
    profile: &Profile,
    env: &Envelope,
    samples: &[DVec3],
    stop: &AtomicBool,
) -> Result<Skin> {
    let limbs = gown::Limbs::detect(samples, env.lattice.body, false)?;
    panel_weights(profile, env, samples, limbs, stop)
}

fn panel_weights(
    profile: &Profile,
    env: &Envelope,
    samples: &[DVec3],
    limbs: gown::Limbs,
    stop: &AtomicBool,
) -> Result<Skin> {
    let direct = limbs
        .any()
        .then(|| Surface::build(&profile.body, stop))
        .transpose()
        .map_err(author::failure)?;
    let rig = env
        .lattice
        .panel_rig()
        .ok_or_else(|| invalid("Dress weights need a pelvis bone."))?;
    let surface = Surface::filtered(&profile.body, stop, |f| {
        f.vertices.iter().all(|v| env.torso[v.0 as usize])
    })
    .map_err(author::failure)?;
    let bind = Binding {
        body: env.lattice.body,
        rig,
        limbs: limbs.flags,
        flare: limbs.flare,
        bones: profile.body.skin.bones,
    };
    bind.skin(
        &profile.body,
        surface.query_index(),
        direct.as_ref().map(Surface::query_index),
        samples,
        stop,
    )
    .map_err(dress_error)
}
pub(crate) fn skirt_weights(profile: &Profile, mesh: &Mesh, stop: &AtomicBool) -> Result<Skin> {
    let env = Envelope::new(profile, stop)?;
    sample_weights(profile, &env, &mesh.positions, stop)
}

pub(super) fn skirt(
    profile: &Profile,
    mesh: &Mesh,
    points: Vec<DVec3>,
    gap: f64,
    full_length: bool,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let env = Envelope::new(profile, stop)?;
    let mut fitted = env
        .lattice
        .shape(&points, gap, kernel::Cut::Skirt { full_length }, stop)
        .map_err(dress_error)?;
    contour::conform(profile, mesh, &mut fitted, env.target(&[], gap), stop)?;
    Ok(fitted)
}

pub(crate) fn tighten(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    locked: &[bool],
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let env = Envelope::new(profile, stop)?;
    contour::conform(profile, mesh, points, env.target(locked, gap), stop)
}

impl Envelope {
    fn target<'a>(&'a self, locked: &'a [bool], gap: f64) -> contour::Target<'a> {
        contour::Target {
            cut: None,
            torso: Some(&self.torso),
            locked,
            gap,
            pull: 1.,
        }
    }
}

pub(super) fn preview(
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    hem: f64,
    placement: &Placement,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    if !(0.02..=0.46).contains(&hem) {
        return Err(invalid("Choose a hem between the ankles and upper thighs."));
    }
    let env = Envelope::new(profile, stop)?;
    solve(&env, profile, mesh, true, gap, Some((hem, placement)), stop)
}

pub(crate) fn fit(
    profile: &Profile,
    mesh: &mut Mesh,
    align: bool,
    gap: f64,
    stop: &AtomicBool,
) -> Result<String> {
    finish(profile, mesh, align, gap, None, stop)
}

pub(crate) fn finish(
    profile: &Profile,
    mesh: &mut Mesh,
    align: bool,
    gap: f64,
    draft: Option<(f64, &Placement)>,
    stop: &AtomicBool,
) -> Result<String> {
    let env = Envelope::new(profile, stop)?;
    let points = solve(&env, profile, mesh, align, gap, draft, stop)?;
    bind_with_envelope(profile, mesh, gap, points, align, &env, stop)
}

fn solve(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    align: bool,
    gap: f64,
    draft: Option<(f64, &Placement)>,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let mut points = base_fit(
        env,
        profile,
        mesh,
        align,
        gap,
        draft.map_or(0.226, |v| v.0),
        stop,
    )?;
    if align {
        let guides = neckline::Guides::find(mesh)?;
        if let Some(guides) = &guides {
            guides.apply(env, mesh, &mut points, profile, 0., stop)?;
        }
        contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
        if guides.is_none() && draft.is_some_and(|(hem, _)| hem == 0.226) {
            gown::fit(env, profile, mesh, &mut points, gap, stop)?;
        }
    }
    if let Some((_, delta)) = draft {
        contour::reposition(profile, mesh, &mut points, delta, stop)?;
    }
    Ok(points)
}

#[cfg(test)]
pub(super) fn check_dress_contour(
    profile: &Profile,
    mesh: &Mesh,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let env = Envelope::new(profile, stop)?;
    let surface = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let guides = neckline::Guides::find(mesh)?.unwrap();
    guides.check_details(&mesh.positions, points, &surface);
    base_fit(&env, profile, mesh, true, 0.003, 0.226, stop)
}

fn base_fit(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    align: bool,
    gap: f64,
    hem: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let mut points = shape(env, mesh, gap, align, hem, stop)?;
    if align {
        contour::strain::limit(mesh, &mut points, stop)?;
    }
    contour::conform(profile, mesh, &mut points, env.target(&[], gap), stop)?;
    Ok(points)
}

pub(crate) fn bind(
    profile: &Profile,
    mesh: &mut Mesh,
    gap: f64,
    points: Vec<DVec3>,
    stop: &AtomicBool,
) -> Result<String> {
    let env = Envelope::new(profile, stop)?;
    bind_with_envelope(profile, mesh, gap, points, true, &env, stop)
}

fn bind_with_envelope(
    profile: &Profile,
    mesh: &mut Mesh,
    gap: f64,
    points: Vec<DVec3>,
    align: bool,
    env: &Envelope,
    stop: &AtomicBool,
) -> Result<String> {
    let comparison = kernel::compare(&mesh.positions, &points, env.height, align)
        .ok_or_else(|| dress_error(Fault::Kernel))?;
    let inspect = || -> std::result::Result<_, ad_geometry::Failure> {
        let mut scan = Scanner::new(&profile.body, mesh, gap, stop)?;
        let before = match scan.measure_borrowed(&comparison, stop) {
            Ok(report) => Some(report),
            // Scaling the *comparison* can put microscopic bevels below
            // the normal tolerance. Still measure their intersections.
            // Keep full validation of the source and final mesh.
            Err(ad_geometry::Failure::CollapsedFace(_))
                if align && comparison != mesh.positions =>
            {
                None
            }
            Err(e) => return Err(e),
        };
        let after = scan.measure_borrowed(&points, stop)?;
        Ok((before, after))
    };
    use ad_domain::kernel::contact::audit::Frame;
    use ad_domain::kernel::studio::author::{Decision, FitReview, Route};
    let crossings = |surface: &Surface<'_>, positions: &[DVec3]| -> Result<Frame> {
        let hits = surface
            .crossed_faces_at(mesh, positions, stop)
            .map_err(author::failure)?;
        Ok(Frame {
            crossings: hits.len(),
            ..Default::default()
        })
    };
    let (before, after, comparison) = match inspect() {
        Ok((Some(a), b)) => (a.frame(), b.frame(), 0),
        Ok((None, b)) => {
            let surface = Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
            (crossings(&surface, &comparison)?, b.frame(), 1)
        }
        Err(ad_geometry::Failure::PairLimit) if align => {
            let surface = Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
            (
                crossings(&surface, &comparison)?,
                crossings(&surface, &points)?,
                2,
            )
        }
        Err(e) => return Err(author::failure(e)),
    };
    let reviewed = FitReview {
        aligned: align.into(),
        comparison,
        ..FitReview::new(Route::Dress)
    }
    .assess(&before, &after, &[], &[], &[], String::new())
    .ok_or_else(|| dress_error(Fault::Kernel))?;
    match reviewed.decision {
        Decision::Checked => (),
        Decision::Reject => return Err(invalid(reviewed.message)),
        _ => return Err(dress_error(Fault::Kernel)),
    }
    mesh.skin = if align && let Some(guides) = neckline::Guides::find(mesh)? {
        sample_weights(
            profile,
            env,
            &guides.samples(&mesh.positions, &points, stop)?,
            stop,
        )?
    } else {
        let limbs = gown::Limbs::detect(&points, env.lattice.body, align)?;
        // A separate trouser leg and boot need ankle weights as well.
        // Use the ordinary sleeved garment transfer for the whole suit.
        if limbs.separate() {
            let mut attached = mesh.clone();
            attached.positions.clone_from(&points);
            let options = ad_motion::Options {
                distance_m: 0.085,
                limit: env.lattice.rig.limit as usize,
                lining: &[],
                pinned: &Default::default(),
            };
            match ad_motion::transfer_automatic(
                &profile.body,
                &attached,
                options,
                ad_motion::Registration::Sleeves(&profile.rig),
                stop,
            ) {
                Ok(transfer) => transfer.skin,
                Err(ad_geometry::Failure::Unassigned(_)) => {
                    panel_weights(profile, env, &points, limbs, stop)?
                }
                Err(e) => return Err(author::failure(e)),
            }
        } else {
            panel_weights(profile, env, &points, limbs, stop)?
        }
    };
    mesh.positions = points;
    Ok(reviewed.message)
}

/// Transfer an already fitted skirt as a continuous surface. A closest-point
/// anchor can jump from one thigh to the other, or even attach a fold to a
/// wrist. Use the same normalized cross section of both bodies instead.
/// The caller checks exact topology and bone correspondence first.
pub(super) fn resize(
    from: &Profile,
    to: &Profile,
    mesh: &mut Mesh,
    source: &Mesh,
    stop: &AtomicBool,
) -> Result<()> {
    let a = Envelope::new(from, stop)?;
    let b = Envelope::new(to, stop)?;
    let next = a
        .lattice
        .resize(&b.lattice, &mesh.positions)
        .ok_or_else(|| invalid("Cannot locate the dress on both bodies."))?;
    let mut scan = Scanner::new(&to.body, mesh, 0.002, stop).map_err(author::failure)?;
    use kernel::{Decision, Trials};
    let mut trials = Trials::mapped(b.lattice.body);
    let mut crossings = scan
        .measure_reference(next, stop)
        .map_err(author::failure)?
        .crossings;
    // The scanner retains the measured candidate. Keep a second affine
    // buffer only if the projection can displace the first one.
    let mut affine = Vec::new();
    mesh.positions = loop {
        match trials
            .decide(crossings, &mut affine)
            .ok_or_else(|| dress_error(Fault::Kernel))?
        {
            Decision::Accept => break scan.into_garment_points(),
            Decision::Reject => {
                return Err(invalid(format!(
                    "{crossings} body crossings after resizing. Kept the original wardrobe."
                )));
            }
            Decision::Measure => {
                crossings = scan
                    .measure_reference(affine.clone(), stop)
                    .map_err(author::failure)?
                    .crossings;
            }
            Decision::Project => {
                affine = scan.garment_points().to_vec();
                let mut projected = affine.clone();
                let target = contour::Target {
                    cut: None,
                    torso: Some(&b.torso),
                    locked: &[],
                    gap: 0.003,
                    pull: 0.,
                };
                contour::conform(to, mesh, &mut projected, target, stop)?;
                if contour::preserve_trim(mesh, &mut projected, stop)? {
                    crossings = scan
                        .measure_reference(projected, stop)
                        .map_err(author::failure)?
                        .crossings;
                }
            }
        }
    };
    ad_import::refresh_basis(source, mesh)?;
    ad_interchange::validate_mesh(mesh)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dress_contact_baseline_is_uniform_and_respects_manual_placement() {
        let source = [DVec3::new(-20., 0., 0.), DVec3::new(20., 100., 0.)];
        let fitted = [DVec3::new(-0.3, 0.5, 0.), DVec3::new(0.3, 1.5, 0.)];
        let before = kernel::compare(&source, &fitted, 1.7, true).unwrap();
        assert_eq!(
            before,
            [DVec3::new(-0.2, 0.5, 0.), DVec3::new(0.2, 1.5, 0.)]
        );
        assert_eq!(
            kernel::compare(&source, &fitted, 1.7, false).unwrap(),
            source
        );
        assert_eq!(
            kernel::compare(&before, &fitted, 1.7, true).unwrap(),
            before
        );
    }

    fn hem_flare(samples: &[DVec3], center: f64, floor: f64, height: f64) -> f64 {
        kernel::outline(
            samples,
            Body {
                origin: DVec3::new(center, floor, 0.),
                height,
            },
        )
        .unwrap()
        .flare
    }
    #[test]
    fn narrow_skirts_and_one_sided_trim_keep_the_original_leg_binding() {
        let mut cloth = vec![DVec3::new(0.1, 0.4, 0.); 100];
        cloth.extend([DVec3::new(0.3, 0.3, 0.); 12]);
        cloth.push(DVec3::new(-0.4, 0.3, 0.));
        cloth.extend([DVec3::new(-0.3, 0.65, 0.); 12]);
        assert_eq!(hem_flare(&cloth, 0., 0., 1.), 0.);
        cloth.extend([DVec3::new(-0.3, 0.3, 0.); 4]);
        let partial = hem_flare(&cloth, 0., 0., 1.);
        assert!(partial > 0. && partial < 1.);
        cloth.extend([DVec3::new(-0.3, 0.3, 0.); 8]);
        assert_eq!(hem_flare(&cloth, 0., 0., 1.), 1.);
        for p in &mut cloth {
            *p = *p * 1.8 + DVec3::new(0.25, 0.2, 0.);
        }
        assert_eq!(hem_flare(&cloth, 0.25, 0.2, 1.8), 1.);
    }

    #[test]
    fn flared_silhouette_does_not_depend_on_the_filename_or_origin() {
        let mut points = vec![
            DVec3::new(-0.2, 1., -0.1),
            DVec3::new(0.2, 1., 0.1),
            DVec3::new(-0.2, 0., -0.1),
            DVec3::new(0.2, 0., 0.1),
        ];
        assert!(!flared(&points));
        points.push(DVec3::new(-0.6, 0., -0.5));
        assert!(flared(&points));
        for p in &mut points {
            *p = *p * 100. + DVec3::splat(75.);
        }
        assert!(flared(&points));
    }
}
