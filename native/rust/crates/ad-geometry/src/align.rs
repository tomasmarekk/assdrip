//! Weighted absolute orientation. Points are already in the current world space.
pub use ad_domain::kernel::align::{Error, Pair};
use glam::{DQuat, DVec3};

#[derive(Debug)]
pub struct Alignment {
    pub rotation: DQuat,
    pub translation: DVec3,
    pub scale: f64,
}
impl Alignment {
    pub fn apply(&self, p: DVec3) -> DVec3 {
        self.rotation * p * self.scale + self.translation
    }
}

pub fn align(pairs: &[Pair]) -> Result<Alignment, Error> {
    let [x, y, z, w, tx, ty, tz, scale] = ad_domain::kernel::align::fit(pairs)?;
    Ok(Alignment {
        rotation: DQuat::from_xyzw(x, y, z, w),
        translation: DVec3::new(tx, ty, tz),
        scale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DMat3;
    fn pair(garment: DVec3, body: DVec3) -> Pair {
        Pair {
            garment,
            body,
            weight: 1.,
        }
    }
    #[test]
    fn three_shoulders_and_hem_anchors_recover_proper_similarity() {
        let src = [
            DVec3::new(-0.2, 0.3, 0.),
            DVec3::new(0.2, 0.3, 0.),
            DVec3::new(0., -0.4, 0.08),
        ];
        for angle in [0., std::f64::consts::FRAC_PI_2, std::f64::consts::PI, -2.91] {
            let rot = DQuat::from_axis_angle(DVec3::new(1., -2., 3.).normalize(), angle);
            let f = |p: DVec3| rot * p * 1.72 + DVec3::new(0.17, 1.35, -0.41);
            let pairs = src.map(|p| pair(p, f(p)));
            let result = align(&pairs).unwrap();
            assert!((result.scale - 1.72).abs() < 1e-12);
            for p in src.into_iter().chain([DVec3::Z]) {
                assert!(result.apply(p).distance(f(p)) < 1e-10);
            }
        }
    }
    #[test]
    fn reject_degenerate_pairs_and_observe_weights() {
        let p = pair(DVec3::ZERO, DVec3::ZERO);
        let x = pair(DVec3::X, DVec3::X);
        let y = pair(DVec3::Y, DVec3::Y);
        let z = pair(DVec3::Z, -DVec3::Z);
        for bad in [
            vec![x, x, x],
            vec![p, x, pair(DVec3::X * 2., DVec3::Y)],
            vec![p, x, pair(DVec3::Y, DVec3::ZERO)],
        ] {
            assert_eq!(align(&bad).unwrap_err(), Error::Collinear);
        }
        assert_eq!(align(&[x, y]).unwrap_err(), Error::TooFewPoints);
        assert_eq!(
            align(&[p, x, y, Pair { weight: -1., ..z }]).unwrap_err(),
            Error::InvalidPair
        );
        let result = align(&[p, x, y, Pair { weight: 0., ..z }]).unwrap();
        assert!(result.apply(DVec3::Z).distance(DVec3::Z) < 1e-12);
        let result = align(&[p, x, y, Pair { weight: 0.01, ..z }]).unwrap();
        assert!((DMat3::from_quat(result.rotation).determinant() - 1.).abs() < 1e-12);
        assert!(result.apply(z.garment).distance(z.body) > 1.);
        assert!(result.apply(x.garment).distance(x.body) < 0.05);
    }
}
