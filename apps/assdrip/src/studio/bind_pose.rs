//! Temporary source pose for manual garment setup. Move the body in the
//! viewport, then return the garment to the original reference skeleton.
use super::{AtomicBool, Profile, Result, author, contour, invalid};
use ad_domain::{Skeleton, VertexId};
use glam::{DMat4, DQuat, DVec3};
use std::collections::HashMap;

pub(crate) type Rotations = [[f64; 4]; 4];
#[derive(serde::Serialize)]
pub(super) struct Arms {
    // Character left first. Group 0 is fixed, then upper and lower arm per side.
    joints: [[[f64; 3]; 3]; 2],
    groups: Vec<usize>,
}

pub(super) fn arms(rig: &Skeleton) -> Option<Arms> {
    let joint = |name: &str| rig.0.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let indices = [
        [joint("upperarm_l")?, joint("lowerarm_l")?, joint("hand_l")?],
        [joint("upperarm_r")?, joint("lowerarm_r")?, joint("hand_r")?],
    ];
    let joints = indices.map(|arm| arm.map(|i| rig.0[i].bind.w_axis.truncate().to_array()));
    let mut groups = Vec::with_capacity(rig.0.len());
    for (i, bone) in rig.0.iter().enumerate() {
        let mut group = match bone.parent {
            None => 0,
            Some(p) => *groups.get(p.0 as usize)?,
        };
        for (side, joints) in indices.iter().enumerate() {
            if i == joints[0] {
                group = 1 + side * 2;
            }
            if i == joints[1] {
                group = 2 + side * 2;
            }
        }
        groups.push(group);
    }
    Some(Arms { joints, groups })
}

impl Arms {
    fn matrices(&self, pose: Rotations) -> Result<[DMat4; 5]> {
        let mut palette = [DMat4::IDENTITY; 5];
        for (index, xyzw) in pose.into_iter().enumerate() {
            let q = DQuat::from_array(xyzw);
            if !q.is_finite() || (q.length_squared() - 1.).abs() > 1e-5 || q.w.abs() < 0.5 {
                return Err(invalid(
                    "Reset the fitting pose and move the arms closer to the sleeves.",
                ));
            }
            let pivot = DVec3::from_array(self.joints[index / 2][index % 2]);
            let target = if index % 2 == 0 {
                pivot
            } else {
                palette[index].transform_point3(pivot)
            };
            let rotation = q.normalize();
            palette[index + 1] =
                DMat4::from_rotation_translation(rotation, target - rotation * pivot);
        }
        Ok(palette)
    }
}

pub(super) fn restore(
    profile: &Profile,
    points: &mut [DVec3],
    pose: Rotations,
    stop: &AtomicBool,
) -> Result<()> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let arms =
        arms(&profile.rig).ok_or_else(|| invalid("This body has no compatible arm joints."))?;
    let palette = arms.matrices(pose)?;
    if palette.iter().all(|m| *m == DMat4::IDENTITY) {
        return Ok(());
    }
    let inverse = palette.map(|m| m.inverse());
    let mut body = profile.body.clone();
    let mut weights = vec![[0.; 5]; body.positions.len()];
    for (i, p) in body.positions.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let skin = body
            .skin
            .at(VertexId(i as u32))
            .ok_or_else(|| invalid("Invalid arm weights."))?;
        for link in skin {
            weights[i][arms.groups[link.bone.0 as usize]] += f64::from(link.weight);
        }
        *p = palette
            .iter()
            .zip(weights[i])
            .map(|(m, w)| m.transform_point3(*p) * w)
            .sum();
    }
    // Sample a continuous field of influences. Interpolating weights
    // rather than displacements preserves the rigid rotation of a cuff.
    // The two sides of an open seam see the same field.
    let skin = ad_geometry::Surface::build(&body, stop).map_err(author::failure)?;
    let mut nodes = HashMap::new();
    let mut stencils = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        stencils.push(contour::stencil(p, 0.042, &mut nodes));
    }
    let mut sites = vec![DVec3::ZERO; nodes.len()];
    for (key, index) in nodes {
        sites[index] = key.as_dvec3() * 0.042;
    }
    let mut samples = vec![[0.; 5]; sites.len()];
    contour::sample_into(&mut samples, stop, |i| {
        let hit = skin.nearest(sites[i]);
        let tri = body.faces[hit.face.0 as usize].vertices;
        std::array::from_fn(|j| {
            tri.iter()
                .zip(hit.bary.to_array())
                .map(|(v, b)| weights[v.0 as usize][j] * b)
                .sum::<f64>()
        })
    })?;
    for (i, (p, stencil)) in points.iter_mut().zip(stencils).enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let mut delta = DVec3::ZERO;
        for (group, inv) in inverse.iter().enumerate().skip(1) {
            let weight = stencil
                .iter()
                .map(|(j, w)| samples[*j][group] * w)
                .sum::<f64>();
            if weight > 0. {
                delta += (inv.transform_point3(*p) - *p) * weight;
            }
        }
        *p += delta;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shoulder_moves_the_elbow_but_forearm_turns_at_the_new_joint() -> Result<()> {
        let joints = [[0.16, 1.3, 0.], [0.20, 1.04, 0.], [0.29, 0.84, 0.06]];
        let arms = Arms {
            groups: vec![],
            joints: [joints, joints],
        };
        let [root, elbow, wrist] = joints.map(DVec3::from_array);
        let mut q = [DQuat::IDENTITY.to_array(); 4];
        q[0] = DQuat::from_rotation_z(0.9).to_array();
        q[1] = DQuat::from_rotation_x(-0.4).to_array();
        let m = arms.matrices(q)?;
        assert!(m[1].transform_point3(root).distance(root) < 1e-9);
        let pivot = m[1].transform_point3(elbow);
        assert!(m[2].transform_point3(elbow).distance(pivot) < 1e-9);
        let hand = m[2].transform_point3(wrist);
        assert!((pivot.distance(hand) - elbow.distance(wrist)).abs() < 1e-9);
        assert!(m[2].inverse().transform_point3(hand).distance(wrist) < 1e-9);
        assert_eq!(m[3], DMat4::IDENTITY);
        q[1] = [0.; 4];
        assert!(arms.matrices(q).is_err());
        Ok(())
    }
}
