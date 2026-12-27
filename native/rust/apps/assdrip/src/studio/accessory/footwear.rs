//! A shoe is often scanned on its side. Find the sole and toe in source
//! coordinates before measuring the target foot or transferring weights.
use super::*;
mod detail;
pub(super) use detail::restore;
#[cfg(test)]
mod shaft;
mod sole;
pub(super) use sole::settle;

use ad_domain::kernel::footwear as kernel;

pub(super) fn rejected(error: kernel::Rejected) -> Error {
    match error {
        kernel::Rejected::Invalid => invalid("Cannot resolve the footwear geometry."),
        kernel::Rejected::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
    }
}

#[cfg(test)]
pub(super) fn separation(mesh: &Mesh) -> Result<Option<(DVec3, f64)>> {
    kernel::separation(mesh).map_err(rejected)
}

#[cfg(test)]
pub(super) fn orientation(points: &[DVec3]) -> Result<DMat3> {
    Ok(heading(points)?.0)
}

#[cfg(test)]
pub(super) fn heading(points: &[DVec3]) -> Result<(DMat3, bool)> {
    let plan = ad_domain::kernel::accessory::placement::Plan::default()
        .measure(points, DVec3::ZERO, DVec3::ZERO)
        .map_err(|_| rejected(kernel::Rejected::Invalid))?;
    if plan.evidence == 0 {
        return Err(rejected(kernel::Rejected::Invalid));
    }
    Ok((plan.basis, plan.shaft != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_leg_keeps_the_placed_shaft_untouched() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data");
        let mut profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        profile.rig.0.clear();
        let mut points = [DVec3::X, DVec3::Y];
        shaft::seat(
            &profile,
            Kind::Left,
            DVec3::ZERO,
            &mut points,
            &AtomicBool::new(true),
        )?;
        assert_eq!(points, [DVec3::X, DVec3::Y]);
        Ok(())
    }

    #[test]
    fn a_narrow_or_offset_gap_never_splits_a_triangle() -> Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let original = ad_import::read(&path)?.mesh;
        let (a, b) = bounds(original.positions.iter().copied());
        for width in [1., 1.35] {
            let mut mesh = original.clone();
            let first = mesh.positions.len() as u32;
            mesh.positions.extend(
                original
                    .positions
                    .iter()
                    .map(|p| p.with_x(b.x + (p.x - a.x) * width + (b.x - a.x) * 0.002)),
            );
            mesh.faces
                .extend(original.faces.iter().cloned().map(|mut f| {
                    for id in &mut f.vertices {
                        id.0 += first;
                    }
                    f
                }));
            let (axis, cut) = separation(&mesh)?.unwrap();
            assert_eq!(axis, DVec3::X);
            assert!(mesh.positions[..first as usize].iter().all(|p| p.x < cut));
            assert!(mesh.positions[first as usize..].iter().all(|p| p.x > cut));
            mesh.faces[0].vertices[0].0 += first;
            assert!(separation(&mesh)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn a_rotated_shoe_has_the_toe_in_front_and_heel_under_the_shaft() {
        assert!(heading(&[]).is_err());
        assert!(heading(&[DVec3::NAN]).is_err());
        let mut shoe = Vec::new();
        for side in [-1., 1.] {
            for [x, y, z] in [
                [0.14, 0., 0.],
                [0.20, 0., 0.66],
                [0.12, 0.035, 1.],
                [0.16, 0.16, 0.93],
                [0.20, 0.20, 0.67],
                [0.16, 0.46, 0.41],
                [0.16, 0.46, 0.04],
                [0.20, 0.075, 0.22],
            ] {
                shoe.push(DVec3::new(side * x, y, z));
            }
        }
        for axis in DVec3::AXES {
            for sign in [-1., 1.] {
                let turn = DMat3::from_axis_angle(axis, sign * std::f64::consts::FRAC_PI_2)
                    * DMat3::from_rotation_y(0.39);
                let points = shoe
                    .iter()
                    .map(|p| turn * *p * 120. + DVec3::X)
                    .collect::<Vec<_>>();
                let r = orientation(&points).unwrap() * turn;
                assert!(r.y_axis.y > 0.96 && r.z_axis.z > 0.96, "{r:?}");
                assert!((r.determinant() - 1.).abs() < 1e-10);
            }
        }
    }
}
