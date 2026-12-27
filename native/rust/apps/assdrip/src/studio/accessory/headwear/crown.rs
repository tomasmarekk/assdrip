//! Find the opening of a hat, not the outer edge of the brim. Only the
//! automatic orientation passes through here. Closed or ambiguous geometry
//! continues to the existing headwear adjustment without any partial edit.
use super::*;
use ad_geometry::Surface;
use kernel::{Projection, Survey};

#[cfg(test)]
fn opening(
    mesh: &Mesh,
    points: &[DVec3],
    turn: DMat3,
    stop: &AtomicBool,
) -> Result<Option<Survey>> {
    kernel::opening(points, &mesh.faces, Projection::Fixed(turn), stop).map_err(rejected)
}

fn band(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Survey>> {
    kernel::opening(points, &mesh.faces, Projection::Crown, stop).map_err(rejected)
}

pub fn seat(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface<'_>,
    stop: &AtomicBool,
) -> Result<bool> {
    // Use the actual scalp above the hat band in the reference body.
    // Preview hair, ears and the head joint alone are poor sizing guides.
    let (_, head) = bone(profile, "head")?;
    let top = bounds(profile.body.positions.iter().copied()).1.y;
    let height = top - head.y;
    if !(0.04..0.40).contains(&height) {
        return Ok(false);
    }
    let Some(hole) = band(mesh, points, stop)? else {
        return Ok(false);
    };
    let mut plan = kernel::CrownPlan::new(hole.turn, hole.center, hole.span, top, height);
    let mut candidate = vec![DVec3::ZERO; points.len()];
    while plan
        .propose(&profile.body.positions, points, &mut candidate, stop)
        .map_err(rejected)?
    {
        let crossed = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?;
        if crossed.is_empty() {
            points.copy_from_slice(&candidate);
            return Ok(true);
        }
    }
    Ok(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    fn hat(sealed: bool) -> Mesh {
        // The brim is twice as wide as the opening, with an off-centre
        // overhang. Measuring only the outside fails on this shape.
        let mut mesh = Mesh {
            positions: vec![DVec3::Y * 0.14, DVec3::ZERO],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let n = 32;
        for i in 0..n {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            let d = DVec3::new(0.10 * a.cos(), 0., 0.12 * a.sin());
            mesh.positions
                .extend([d, d + DVec3::Y * 0.14, 2. * d + DVec3::Z * 0.03]);
            let u = 2 + 3 * i;
            let v = 2 + 3 * ((i + 1) % n);
            let mut face = |x: [u32; 3]| {
                mesh.faces.push(Face {
                    vertices: x.map(VertexId),
                    slot: 0,
                })
            };
            face([u, v, u + 1]);
            face([v, v + 1, u + 1]);
            face([0, u + 1, v + 1]);
            face([u + 2, v + 2, u]);
            face([v + 2, v, u]);
            if sealed {
                face([1, v, u]);
            }
        }
        mesh
    }

    #[test]
    fn opening_measures_the_inner_band_not_the_brim() -> Result<()> {
        let mesh = hat(false);
        let stop = AtomicBool::new(false);
        let tilt = DMat3::from_rotation_x(std::f64::consts::FRAC_PI_2);
        let points: Vec<_> = mesh.positions.iter().map(|&p| tilt * p).collect();
        let band = band(&mesh, &points, &stop)?.unwrap();
        assert!((band.turn * tilt * DVec3::Y - DVec3::Y).length() < 1e-8);
        assert!(band.center.x.abs() < 0.006 && band.center.z.abs() < 0.006);
        assert!(band.center.y < 0.015);
        assert!((0.18..0.21).contains(&band.span.x));
        assert!((0.22..0.25).contains(&band.span.z));
        assert!(
            opening(
                &mesh,
                &mesh.positions,
                DMat3::from_rotation_z(std::f64::consts::PI),
                &stop
            )?
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn capped_or_cancelled_openings_never_produce_a_band() -> Result<()> {
        let mesh = hat(true);
        assert!(
            opening(
                &mesh,
                &mesh.positions,
                DMat3::IDENTITY,
                &AtomicBool::new(false)
            )?
            .is_none()
        );
        assert!(
            opening(
                &mesh,
                &mesh.positions,
                DMat3::IDENTITY,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        Ok(())
    }
}
