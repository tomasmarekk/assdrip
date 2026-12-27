//! Temporary source pose for manual garment setup. Move the body in the
//! viewport, then return the garment to the original reference skeleton.
use super::{AtomicBool, Profile, Result, author, contour, invalid};
use ad_domain::{Skeleton, kernel::bind_pose as kernel};
use glam::DVec3;

pub(crate) type Rotations = [[f64; 4]; 4];
#[derive(serde::Serialize)]
pub(super) struct Arms {
    // Character left first. Group 0 is fixed, then upper and lower arm per side.
    joints: [[[f64; 3]; 3]; 2],
    groups: Vec<usize>,
}

pub(super) fn arms(rig: &Skeleton) -> Option<Arms> {
    let arms = kernel::Arms::from_rig(rig, &[]).ok()?;
    Some(Arms {
        joints: arms.frame.joints,
        groups: arms.groups,
    })
}

pub(super) fn restore(
    profile: &Profile,
    points: &mut [DVec3],
    pose: Rotations,
    stop: &AtomicBool,
) -> Result<()> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let mut arms = kernel::Arms::from_rig(&profile.rig, &pose).map_err(invalid)?;
    if !arms.moved {
        return Ok(());
    }
    let inverse = arms.frame.palette.map(|m| m.inverse());
    let mut body = profile.body.clone();
    let mut weights = vec![[0.; 5]; body.positions.len()];
    if !arms.pose(&body.skin, &mut body.positions, &mut weights, stop) {
        ad_geometry::check(stop).map_err(author::failure)?;
        return Err(invalid("Invalid arm weights."));
    }
    // Sample a continuous field of influences. Interpolating weights
    // rather than displacements preserves the rigid rotation of a cuff.
    // The two sides of an open seam see the same field.
    let skin = ad_geometry::Surface::build(&body, stop).map_err(author::failure)?;
    let mut nodes = ad_domain::kernel::contour::Nodes::new(points.len());
    let pitch = arms.frame.pitch;
    let stencils = contour::stencil(points, pitch, &mut nodes, stop)?;
    let mut samples = vec![[0.; 5]; nodes.len()];
    let index = skin.query_index();
    contour::sample_batches(&mut samples, stop, |offset, batch| {
        kernel::sample(&index, &weights, &nodes, pitch, offset, batch)
            .then_some(())
            .ok_or_else(|| invalid("Invalid arm weights."))
    })?;
    if !kernel::restore(&inverse, &samples, &stencils, points, stop) {
        ad_geometry::check(stop).map_err(author::failure)?;
        return Err(invalid("Invalid arm weights."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DMat4, DQuat};

    fn test_rig(joints: [[f64; 3]; 3]) -> Skeleton {
        let names = [
            "UPPERARM_L",
            "lowerarm_l",
            "hand_l",
            "upperarm_r",
            "lowerarm_r",
            "hand_r",
        ];
        Skeleton(
            names
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let bind = DMat4::from_translation(joints[i % 3].into());
                    ad_domain::Bone {
                        name: name.to_owned(),
                        parent: (i % 3 != 0).then(|| ad_domain::BoneId((i - 1) as u32)),
                        bind,
                        inverse_bind: bind.inverse(),
                    }
                })
                .collect(),
        )
    }

    #[test]
    fn test_inherited_group_and_first_duplicate_precede_pose_errors() {
        let mut rig = test_rig([[1., 2., 3.]; 3]);
        let mut extra = rig.0[0].clone();
        extra.parent = Some(ad_domain::BoneId(5));
        extra.bind = DMat4::IDENTITY;
        rig.0.push(extra);
        let description = arms(&rig).unwrap();
        assert_eq!(description.groups, [1, 2, 2, 3, 4, 4, 4]);
        assert_eq!(description.joints, [[[1., 2., 3.]; 3]; 2]);
        rig.0[6].parent = Some(ad_domain::BoneId(6));
        assert!(arms(&rig).is_none());
        assert_eq!(
            kernel::Arms::from_rig(&rig, &[[0.; 4]; 4]).err(),
            Some("This body has no compatible arm joints.")
        );
    }

    #[test]
    fn shoulder_moves_the_elbow_but_forearm_turns_at_the_new_joint() -> Result<()> {
        let joints = [[0.16, 1.3, 0.], [0.20, 1.04, 0.], [0.29, 0.84, 0.06]];
        let rig = test_rig(joints);
        let [root, elbow, wrist] = joints.map(DVec3::from_array);
        let mut q = [DQuat::IDENTITY.to_array(); 4];
        q[0] = DQuat::from_rotation_z(0.9).to_array();
        q[1] = DQuat::from_rotation_x(-0.4).to_array();
        let m = kernel::Arms::from_rig(&rig, &q)
            .map_err(invalid)?
            .frame
            .palette;
        assert!(m[1].transform_point3(root).distance(root) < 1e-9);
        let pivot = m[1].transform_point3(elbow);
        assert!(m[2].transform_point3(elbow).distance(pivot) < 1e-9);
        let hand = m[2].transform_point3(wrist);
        assert!((pivot.distance(hand) - elbow.distance(wrist)).abs() < 1e-9);
        assert!(m[2].inverse().transform_point3(hand).distance(wrist) < 1e-9);
        assert_eq!(m[3], DMat4::IDENTITY);
        q[1] = [0.; 4];
        assert!(kernel::Arms::from_rig(&rig, &q).is_err());
        Ok(())
    }
}
