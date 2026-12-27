use super::*;
mod crown;
mod visor;
pub(super) use crown::seat as seat_hat;
pub(super) use visor::seat_frame;

use ad_domain::kernel::headwear as kernel;

pub(super) fn rejected(error: kernel::Rejected) -> Error {
    match error {
        kernel::Rejected::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        kernel::Rejected::Invalid => invalid("Cannot resolve the headwear geometry."),
    }
}

#[cfg(test)]
pub(super) fn orient(
    points: &[DVec3],
    mid: DVec3,
    size: DVec3,
    kind: Kind,
    fallback: DMat3,
) -> Result<DMat3> {
    kernel::orient(points, mid, size, kind == Kind::Hat, fallback).map_err(invalid)
}

#[cfg(test)]
pub(super) fn band(
    points: &[DVec3],
    size: DVec3,
    a: DVec3,
    b: DVec3,
    eye: f64,
) -> Result<Option<(f64, DVec3)>> {
    kernel::strap(points, size, a, b, eye).map_err(rejected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_goggles_fit_around_the_skull_and_open_arms_use_the_standard_fit() {
        let a = DVec3::new(-0.09, 1.60, -0.07);
        let b = DVec3::new(0.09, 1.63, 0.13);
        let size = DVec3::new(1., 0.3, 1.3);
        let points = [
            DVec3::new(0., 0., 0.63),
            DVec3::new(0., 0., 0.53),
            DVec3::new(0.48, 0., -0.65),
            DVec3::new(0., 0., -0.63),
        ];
        assert!(band(&points[..3], size, a, b, 1.62).unwrap().is_none());
        let (scale, offset) = band(&points, size, a, b, 1.62).unwrap().unwrap();
        assert!(offset.z + scale * points[1].z > b.z);
        assert!(offset.z + scale * points[3].z < a.z);
        assert_eq!(offset.y, 1.62);
    }

    #[test]
    fn upside_down_and_sideways_crowns_point_up() {
        for up in [DVec3::X, -DVec3::Y, DVec3::Z, -DVec3::Z] {
            let points = [up, up * 0.98, DVec3::ONE, -DVec3::ONE];
            let rotation = orient(
                &points,
                DVec3::ZERO,
                DVec3::splat(2.),
                Kind::Hat,
                DMat3::IDENTITY,
            )
            .unwrap();
            assert!((rotation * up - DVec3::Y).length() < 1e-9);
            assert!((rotation.determinant() - 1.).abs() < 1e-9);
        }
    }

    #[test]
    fn glasses_exported_on_a_table_use_the_bridge_to_face_forward() {
        let points = [
            DVec3::new(0., -0.5, 0.),
            DVec3::new(0.5, -0.5, 0.2),
            DVec3::new(-0.5, -0.5, -0.2),
            DVec3::new(0.5, 0.5, 0.),
            DVec3::new(-0.5, 0.5, 0.),
        ];
        let rotation = orient(
            &points,
            DVec3::ZERO,
            DVec3::new(1., 1., 0.4),
            Kind::Glasses,
            DMat3::IDENTITY,
        )
        .unwrap();
        assert_eq!(rotation * -DVec3::Y, DVec3::Z);
        assert_eq!(rotation * DVec3::Z, DVec3::Y);
        assert_eq!(rotation.determinant(), 1.);
    }
}
