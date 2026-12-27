//! An open dress may also include two sleeves or even matching boots.
//! Test the shoulder registration on the entire garment only after the
//! original drape fails, without touching a user's placement or custom hem.
use super::super::pattern::{Cut, Pattern, drape};
use super::*;
use ad_domain::kernel::{
    dress::gown::{Source, surrounds},
    pattern::orientation,
    quality::Trial,
};

pub(in crate::studio) fn compare(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
    candidate: impl FnOnce() -> Result<Option<Vec<DVec3>>>,
) -> Result<()> {
    compare_candidates(body, mesh, points, stop, candidate, || Ok(None), false)
}

fn compare_candidates(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
    candidate: impl FnOnce() -> Result<Option<Vec<DVec3>>>,
    alternative: impl FnOnce() -> Result<Option<Vec<DVec3>>>,
    realigned: bool,
) -> Result<()> {
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    let count = |p: &[DVec3]| {
        skin.crossed_faces_at(mesh, p, stop)
            .map(|hits| hits.len())
            .map_err(author::failure)
    };
    let initial = count(points)?;
    if initial == 0 {
        return Ok(());
    }
    let mut consider = |before: usize,
                        candidate: Result<Option<Vec<DVec3>>>,
                        clear_folds: bool|
     -> Result<usize> {
        let mut next = match candidate {
            Ok(Some(next)) => next,
            // A second registration can have no valid opening of its own.
            // Keep the accepted geometry for the usual full validation.
            Ok(None)
            | Err(ad_interchange::Error {
                code: "AD_STUDIO", ..
            }) => {
                ad_geometry::check(stop).map_err(author::failure)?;
                return Ok(before);
            }
            Err(e) => return Err(e),
        };
        // A corrected vertical axis changes which edges sit at a fold.
        // Compare that candidate after the same local clearance pass.
        if clear_folds {
            relief::ease(&skin, mesh, &mut next, stop)?;
        }
        let after = count(&next)?;
        if after < before && drape(&skin, mesh, &next, points, Trial::Gown, stop)?.accepted() {
            *points = next;
            return Ok(after);
        }
        Ok(before)
    };
    let best = consider(initial, candidate(), false)?;
    if best > 0 {
        let after = consider(best, alternative(), realigned)?;
        // A winning Z-up registration already had its folds cleared.
        if after > 0 && (!realigned || after == best) {
            relief::ease(&skin, mesh, points, stop)?;
        }
    }
    Ok(())
}

pub(super) fn fit(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let body = env.guide(env.lattice.guides.waist_z);
    let covered = |p: Vec<DVec3>| -> Result<_> {
        Ok(surrounds(&p, body, stop).map_err(dress_error)?.then_some(p))
    };
    let source = Source::scan(&mesh.positions, stop).map_err(dress_error)?;
    let register = |mesh: &Mesh, low| {
        let p = Pattern {
            // The chosen axes must not be reinterpreted from an asymmetric train.
            cut: Cut::Outfit,
            low,
            high: source.high,
            cuff: source.cuff,
            match_rise: true,
            turns: 4,
            straighten: 0.,
            pose: None,
            sleeve_weights: false,
            skip_correction: false,
        };
        covered(p.preview(profile, mesh, gap, &Placement::default(), stop)?)
    };
    let axis = source.rotation();
    compare_candidates(
        &profile.body,
        mesh,
        points,
        stop,
        || register(mesh, source.low),
        || {
            if axis.is_some() {
                let upright = orientation::transformed(mesh, axis, 0, stop).map_err(|fault| {
                    use ad_domain::kernel::pattern::Fault;
                    dress_error(match fault {
                        Fault::Cancelled => kernel::Fault::Cancelled,
                        Fault::Kernel => kernel::Fault::Kernel,
                    })
                })?;
                register(&upright, source.upright)
            } else if let Some(sleeve) = sleeves::fit(env, profile, mesh, gap, stop)? {
                covered(sleeve)
            } else {
                Ok(None)
            }
        },
        axis.is_some(),
    )
}

// Confirm bilateral coverage at several levels. A wide hem, trailing
// ribbon or single slit alone must not pick up a hand or an ankle.
pub(super) struct Limbs {
    pub(super) flags: u32,
    pub(super) flare: f64,
}
impl Limbs {
    pub(super) fn detect(points: &[DVec3], body: Body, aligned: bool) -> Result<Self> {
        let outline = kernel::outline(points, body).ok_or_else(|| dress_error(Fault::Kernel))?;
        Ok(Self {
            flags: if aligned { outline.limbs } else { 0 },
            flare: outline.flare,
        })
    }
    pub(super) fn separate(&self) -> bool {
        self.flags == 3
    }
    pub(super) fn any(&self) -> bool {
        self.flags != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_raised_channel_can_turn_a_deep_dress_upright() {
        let vertical_channel = |points: &[DVec3]| {
            Source::scan(points, &AtomicBool::new(false))
                .unwrap()
                .rotation()
        };
        for up in [DVec3::Z, -DVec3::Z] {
            for height in [1.32, 132.] {
                let mut skirt = vec![];
                for i in 0..=50 {
                    for side in [-1., 1.] {
                        for front in [-1., 1.] {
                            skirt.push(
                                height
                                    * (up * (0.1 + f64::from(i) / 50.)
                                        + DVec3::new(0.15 * side, 0.10 * front, 0.)),
                            );
                        }
                    }
                }
                let rotation = vertical_channel(&skirt).unwrap();
                assert_eq!(rotation * up, DVec3::Y);
                assert_eq!(rotation.determinant(), 1.);
                let shifted: Vec<_> = skirt.iter().map(|p| *p - up * height * 0.5).collect();
                assert!(vertical_channel(&shifted).is_none());
                let upright: Vec<_> = skirt.iter().map(|p| rotation * *p).collect();
                assert!(vertical_channel(&upright).is_none());
                skirt.retain(|p| p.x < 0. || p.z.abs() < height * 0.34);
                assert!(vertical_channel(&skirt).is_none());
            }
        }
    }

    #[test]
    fn entire_bodice_behind_the_back_is_not_a_clean_solution() {
        let surrounds = |points: &[DVec3], origin, height| {
            surrounds(points, Body { origin, height }, &AtomicBool::new(false)).unwrap()
        };
        let origin = DVec3::new(0.5, -1., 0.35);
        let panel = [
            DVec3::new(0., 0.64, -0.05),
            DVec3::new(0., 0.62, 0.07),
            DVec3::new(0., 0.59, -0.05),
            DVec3::new(0., 0.59, 0.07),
        ];
        assert!(!surrounds(&panel[..3], DVec3::ZERO, 1.));
        for h in [1.22, 1.77] {
            assert!(surrounds(&panel.map(|p| origin + h * p), origin, h));
            assert!(!surrounds(
                &panel.map(|p| origin + h * (p - DVec3::Z * 0.1)),
                origin,
                h
            ));
        }
    }
    #[test]
    fn separate_legs_and_bilateral_sleeves_can_follow_their_own_bones() {
        let mut points = vec![];
        for sign in [-1., 1.] {
            for y in [0.61, 0.66, 0.71] {
                points.push(DVec3::new(sign * 0.21, y, 0.));
            }
            for y in [0.10, 0.16, 0.22] {
                points.push(DVec3::new(sign * 0.08, y, 0.));
            }
        }
        let body = Body {
            origin: DVec3::ZERO,
            height: 1.,
        };
        let support = Limbs::detect(&points, body, true).unwrap();
        assert!(support.separate());
        assert!(!Limbs::detect(&points, body, false).unwrap().any());
        assert_eq!(support.flags, 3);
        points.push(DVec3::new(0., 0.17, 0.1));
        points.remove(1);
        assert!(!Limbs::detect(&points, body, true).unwrap().any());
    }
}
