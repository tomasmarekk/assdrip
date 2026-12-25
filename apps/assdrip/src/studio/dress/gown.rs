//! An open dress may also include two sleeves or even matching boots.
//! Test the shoulder registration on the entire garment only after the
//! original drape fails, without touching a user's placement or custom hem.
use super::super::pattern::{Cut, Pattern, Quality};
use super::*;

fn register(profile: &Profile, mesh: &Mesh, gap: f64, stop: &AtomicBool) -> Result<Vec<DVec3>> {
    let (a, b) = bounds(mesh.positions.iter().copied());
    let h = b.y - a.y;
    // The hem above a retained ground plane is stronger evidence of a
    // floor-length gown than the width of a train or a single long cuff.
    let low = if a.y.abs() < 0.17 * h {
        (0.879 * a.y / b.y).clamp(0.052, 0.17)
    } else {
        0.226
    };
    let p = Pattern {
        // Source already upright. Never tip an asymmetric train onto its side.
        cut: Cut::Outfit,
        low,
        high: 0.879,
        cuff: 0.58,
        match_rise: true,
        turns: 4,
        straighten: 0.,
        pose: None,
        sleeve_weights: false,
        skip_correction: false,
    };
    p.preview(profile, mesh, gap, &Placement::default(), stop)
}

// Moving an entire bodice behind the back can clear all its triangles.
// Require fabric on both sides of the actual trunk, near the centre line.
fn surrounds(points: &[DVec3], origin: DVec3, height: f64) -> bool {
    let mut bands = [0u8; 2];
    for &p in points {
        let q = (p - origin) / height;
        if (0.58..0.69).contains(&q.y) && q.x.abs() < 0.05 && q.z.abs() > 0.02 {
            let band = (((q.y - 0.58) * 3. / 0.11) as usize).min(2);
            bands[usize::from(q.z > 0.)] |= 1 << band;
        }
    }
    // A single ribbon crossing the front once is not a bodice.
    (bands[0] & bands[1]).count_ones() >= 2
}

pub(in crate::studio) fn compare(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
    candidate: impl FnOnce() -> Result<Option<Vec<DVec3>>>,
) -> Result<()> {
    compare_candidates(body, mesh, points, stop, candidate, || Ok(None))
}

fn compare_candidates(
    body: &Mesh,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
    candidate: impl FnOnce() -> Result<Option<Vec<DVec3>>>,
    alternative: impl FnOnce() -> Result<Option<Vec<DVec3>>>,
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
    let mut consider = |before: usize, candidate: Result<Option<Vec<DVec3>>>| -> Result<usize> {
        let next = match candidate {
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
        let after = count(&next)?;
        if after < before {
            let measure = |p: &[DVec3]| Quality::precise(&skin, mesh, p, stop);
            if measure(points)?.accepts_gown(&measure(&next)?) {
                *points = next;
                return Ok(after);
            }
        }
        Ok(before)
    };
    let best = consider(initial, candidate())?;
    if best > 0 && consider(best, alternative())? > 0 {
        relief::ease(&skin, mesh, points, stop)?;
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
    let mid = env.centre + env.section(env.floor + env.height * 0.63).1;
    let origin = DVec3::new(mid.x, env.floor, mid.y);
    let covered = |p: Vec<DVec3>| surrounds(&p, origin, env.height).then_some(p);
    compare_candidates(
        &profile.body,
        mesh,
        points,
        stop,
        || Ok(covered(register(profile, mesh, gap, stop)?)),
        || Ok(sleeves::fit(env, profile, mesh, gap, stop)?.and_then(covered)),
    )
}

// Confirm bilateral coverage at several levels. A wide hem, trailing
// ribbon or single slit alone must not pick up a hand or an ankle.
#[derive(Default)]
pub(super) struct Limbs {
    arms: bool,
    legs: bool,
}
impl Limbs {
    pub(super) fn detect(points: &[DVec3], origin: DVec3, height: f64) -> Self {
        let mut arms = [[false; 3]; 2];
        let mut legs = [[false; 3]; 2];
        let mut split = true;
        for &p in points {
            let q = (p - origin) / height;
            let side = usize::from(q.x > 0.);
            let x = q.x.abs();
            if (0.60..0.72).contains(&q.y) && (0.17..0.27).contains(&x) && q.z.abs() < 0.09 {
                arms[side][(((q.y - 0.60) / 0.04) as usize).min(2)] = true;
            }
            if (0.09..0.24).contains(&q.y) {
                split &= x > 0.008;
                if x < 0.125 {
                    legs[side][(((q.y - 0.09) / 0.05) as usize).min(2)] = true;
                }
            }
        }
        Self {
            arms: arms.into_iter().flatten().all(|v| v),
            legs: split && legs.into_iter().flatten().all(|v| v),
        }
    }
    pub(super) fn separate(&self) -> bool {
        self.arms && self.legs
    }
    pub(super) fn any(&self) -> bool {
        self.arms || self.legs
    }
    pub(super) fn blend(&self, x: f64, y: f64) -> f64 {
        let ease = |v: f64| {
            let v = v.clamp(0., 1.);
            v * v * (3. - 2. * v)
        };
        if self.legs && y < 0.36 {
            ease((0.36 - y) / 0.10)
        } else if self.arms {
            ease((y - 0.52) / 0.055) * ease((x.abs() - 0.092) / 0.045)
        } else {
            0.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entire_bodice_behind_the_back_is_not_a_clean_solution() {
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
        let support = Limbs::detect(&points, DVec3::ZERO, 1.);
        assert!(support.separate());
        assert_eq!(support.blend(0.2, 0.61), 1.);
        assert_eq!(support.blend(0.07, 0.18), 1.);
        assert_eq!(support.blend(0.07, 0.63), 0.);
        assert_eq!(support.blend(0.2, 0.47), 0.);
        points.push(DVec3::new(0., 0.17, 0.1));
        points.remove(1);
        assert!(!Limbs::detect(&points, DVec3::ZERO, 1.).any());
    }
}
