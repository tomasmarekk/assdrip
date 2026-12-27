//! Seat the pack by its back panel. Separate folded strap islands need
//! room over the shoulders before the final surface contact pass.
use super::*;

use ad_domain::kernel::straps::Failure;

fn failure(error: Failure) -> Error {
    author::failure(match error {
        Failure::Invalid => ad_geometry::Failure::InvalidInput,
        Failure::Cancelled => ad_geometry::Failure::Cancelled,
    })
}

pub(super) fn place(
    profile: &Profile,
    mesh: &Mesh,
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let (points, frame) = Plan {
        kind: Plan::BACKPACK,
        turns: spec.turns,
        keep: spec.keep.into(),
        ..Default::default()
    }
    .align(&profile.rig, &profile.body.positions, &mesh.positions, stop)
    .map_err(placement_error)?;
    if !frame.needs_islands() {
        return Ok(points);
    }
    let ids = super::super::openings::vertex_islands(mesh, stop)?;
    frame.place(points, &ids, stop).map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn measure(points: &[DVec3]) -> ad_domain::kernel::straps::PackFrame {
        let rig = ad_domain::Skeleton(
            ["spine_05", "neck_01"]
                .map(|name| ad_domain::Bone {
                    name: name.into(),
                    parent: None,
                    bind: glam::DMat4::IDENTITY,
                    inverse_bind: glam::DMat4::IDENTITY,
                })
                .into(),
        );
        Plan {
            kind: Plan::BACKPACK,
            ..Default::default()
        }
        .align(
            &rig,
            &[DVec3::ZERO, DVec3::Y * 1.74],
            points,
            &AtomicBool::new(false),
        )
        .unwrap()
        .1
    }

    #[test]
    fn both_straps_face_the_body_independent_of_source_rotation_or_units() {
        let points = [
            DVec3::new(0., 0.35, -0.35),
            DVec3::new(0., 0.4, 0.),
            DVec3::new(0.35, 0., -0.1),
            DVec3::new(-0.35, 1., -0.1),
            DVec3::new(-0.2, 0.65, 0.4),
            DVec3::new(0.2, 0.65, 0.4),
        ];
        for turn in 0..4 {
            let rot = yaw(turn);
            for size in [0.3, 1000.] {
                let p = points.map(|v| rot * v * size + DVec3::new(-2., 5., 8.));
                assert!((measure(&p).turn * rot * DVec3::Z).distance(DVec3::Z) < 1e-10);
            }
        }
    }

    #[test]
    fn folded_straps_reject_stale_islands_and_cancelled_requests() {
        let run = AtomicBool::new(false);
        let mut points = vec![DVec3::ZERO; 2049];
        points[2048] = DVec3::new(0.20, 0.1, 0.1);
        points[0] = DVec3::new(-0.25, -0.5, -0.1);
        points[1] = -points[0];
        let frame = measure(&points);
        assert!(frame.needs_islands());
        let mut ids = vec![0; points.len()];
        assert_eq!(
            frame.place(points.clone(), &ids, &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        );
        assert!(frame.place(points.clone(), &ids, &run).is_ok());
        ids[2048] = points.len();
        assert_eq!(
            frame.place(points.clone(), &ids, &run),
            Err(Failure::Invalid)
        );
        assert_eq!(
            frame.place(points.clone(), &ids[..2048], &run),
            Err(Failure::Invalid)
        );
    }
}
