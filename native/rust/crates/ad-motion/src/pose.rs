//! Temporary, profile-local joint rotations and inverse linear blend skinning.
use ad_domain::kernel::joints::{self, invert};
use ad_domain::{Mesh, Skeleton};
use glam::{DMat4, DVec3};
pub use joints::{PoseError as Error, Rest};
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

pub type Rotations = BTreeMap<u32, [f64; 3]>;
type Result<T> = std::result::Result<T, Error>;

pub fn globals(rig: &Skeleton, edits: &Rotations) -> Result<Vec<DMat4>> {
    joints::globals(rig, edits).ok_or(Error::InvalidPose)
}

/// Conjugate the world-space rotation with reflection through the sagittal
/// plane, then express the result in the paired bone's local bind basis.
pub fn mirrored(rig: &Skeleton, src: u32, angles: [f64; 3]) -> Result<(u32, [f64; 3])> {
    joints::JointMenu::single(rig, src)
        .and_then(|menu| menu.mirrored(rig, angles))
        .ok_or(Error::InvalidPose)
}

/// Solve A p = x - b for the blend of transforms at EACH vertex. Inverting
/// the individual bone transforms and then blending would not undo LBS.
pub fn to_bind(mesh: &Mesh, rig: &Skeleton, pose: &[DMat4], stop: &AtomicBool) -> Result<Rest> {
    invert(mesh, rig, pose, None, stop)
}

/// Solve only the moved vertices. A singular joint elsewhere must not invalidate
/// a local edit. All untouched bind positions stay byte-identical.
pub fn correct_pose(
    mesh: &Mesh,
    rig: &Skeleton,
    pose: &[DMat4],
    before: &[DVec3],
    edited: &[DVec3],
    stop: &AtomicBool,
) -> Result<Rest> {
    invert(mesh, rig, pose, Some((before, edited)), stop)
}

/// For nearest-surface sampling on the posed body retain each triangle's
/// original outward direction independently of bind-space corner normals.
pub fn posed_body(body: &Mesh, rig: &Skeleton, pose: &[DMat4]) -> Result<Mesh> {
    let mut out = body.clone();
    out.positions = body.deform(rig, pose).ok_or(Error::InvalidSkin)?;
    if !joints::normals(
        &body.positions,
        &out.positions,
        &body.faces,
        &mut out.corners,
    ) {
        return Err(Error::InvalidSkin);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Bone, BoneId, Influence, Skin, VertexId};
    fn bone(name: &str, parent: Option<BoneId>, bind: DMat4) -> Bone {
        Bone {
            name: name.into(),
            parent,
            bind,
            inverse_bind: bind.inverse(),
        }
    }
    #[test]
    fn cached_and_direct_mirrors_use_the_first_exact_opposite_joint() {
        let l = DMat4::from_translation(DVec3::X);
        let r = DMat4::from_translation(-DVec3::X);
        let mut rig = Skeleton(vec![
            bone("root", None, DMat4::IDENTITY),
            bone("Ž_l", None, l),
            bone("Ž_r", None, l),
            bone("hand_R", None, r),
            bone("Ž_r", None, r),
            bone("hand_l", None, l),
            bone("_l", None, l),
            bone("_r", None, r),
        ]);
        let angle = [0., 90., -0.];
        assert_eq!(mirrored(&rig, 1, angle), Err(Error::InvalidPose));
        rig.0[2] = bone("Ž_r", None, r);
        let menu = joints::JointMenu::new(&rig, u32::MAX, false).unwrap();
        assert_eq!(menu.selected(), 5);
        for (i, peer) in [
            None,
            Some(2),
            Some(1),
            None,
            Some(1),
            None,
            Some(7),
            Some(6),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(menu.preferred(i), i == 5);
            let result = mirrored(&rig, i as u32, angle);
            assert_eq!(result.as_ref().ok().map(|x| x.0), peer);
            assert_eq!(
                result.ok(),
                joints::JointMenu::new(&rig, i as u32, true)
                    .unwrap()
                    .mirrored(&rig, angle)
            );
        }
        assert_eq!(mirrored(&rig, u32::MAX, angle), Err(Error::InvalidPose));
        assert_eq!(
            mirrored(&Skeleton(vec![]), 0, angle),
            Err(Error::InvalidPose)
        );
    }

    #[test]
    fn reflected_local_frames_and_chain_preserve_lengths() {
        let l = DMat4::from_translation(DVec3::X) * DMat4::from_rotation_x(0.35);
        let r = DMat4::from_translation(-DVec3::X) * DMat4::from_rotation_y(0.76);
        let rig = Skeleton(vec![
            bone("upperarm_l", None, l),
            bone("upperarm_r", None, r),
            bone(
                "hand_l",
                Some(BoneId(0)),
                DMat4::from_translation(DVec3::X * 2.),
            ),
            bone(
                "hand_r",
                Some(BoneId(1)),
                DMat4::from_translation(-DVec3::X * 2.),
            ),
        ]);
        let edit = [22., -3., 65.];
        let other = mirrored(&rig, 0, edit).unwrap();
        assert_eq!(other.0, 1);
        let pose = globals(&rig, &[(0, edit), other].into()).unwrap();
        let p = pose[2].w_axis.truncate();
        assert!((p.distance(DVec3::X) - 1.).abs() < 1e-12);
        assert!(
            pose[3]
                .w_axis
                .truncate()
                .abs_diff_eq(DVec3::new(-p.x, p.y, p.z), 1e-12)
        );
        assert_eq!(rig.0[0].bind, l);
        assert!(globals(&rig, &[(4, edit)].into()).is_err());
    }
    #[test]
    fn solve_blended_affine_and_reject_singular_or_ill_conditioned() {
        let rig = Skeleton(vec![
            bone("base", None, DMat4::IDENTITY),
            bone("joint", None, DMat4::IDENTITY),
        ]);
        let mut m = Mesh {
            positions: vec![DVec3::new(0.1, 0.2, 0.3)],
            faces: vec![],
            corners: vec![],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 2,
                offsets: vec![0, 2],
                influences: (0..2)
                    .map(|i| Influence {
                        bone: BoneId(i),
                        weight: 0.5,
                    })
                    .collect(),
            },
        };
        let original = m.positions[0];
        let mut pose = [
            DMat4::IDENTITY,
            DMat4::from_translation(DVec3::X) * DMat4::from_rotation_z(1.7),
        ];
        m.positions = m.deform(&rig, &pose).unwrap();
        let stop = AtomicBool::new(false);
        let rest = to_bind(&m, &rig, &pose, &stop).unwrap();
        assert!(rest.positions[0].abs_diff_eq(original, 1e-12));
        assert!(rest.max_error_mm < 1e-6);
        pose[1] = DMat4::from_rotation_z(std::f64::consts::PI);
        let p = m.deform(&rig, &pose).unwrap();
        assert!(
            matches!(correct_pose(&m,&rig,&pose,&p,&[p[0]+DVec3::Y*0.003],&stop),Err(Error::IllConditioned(ids)) if ids==[VertexId(0)])
        );
        assert_eq!(
            correct_pose(&m, &rig, &pose, &p, &p, &stop)
                .unwrap()
                .positions,
            m.positions
        );
        assert!(matches!(
            correct_pose(&m, &rig, &pose, &p, &[], &stop),
            Err(Error::InvalidPose)
        ));
        assert!(
            matches!(to_bind(&m,&rig,&pose,&stop),Err(Error::IllConditioned(ids)) if ids==[VertexId(0)])
        );
        for scale in [DVec3::new(1., 1., 0.04), DVec3::new(6., 1., 0.055)] {
            let pose = [DMat4::from_scale(scale); 2];
            assert!(
                matches!(to_bind(&m,&rig,&pose,&stop),Err(Error::IllConditioned(ids)) if ids == [VertexId(0)])
            );
        }
    }

    #[test]
    fn batch_boundaries_preserve_error_order_and_untouched_positions() {
        let n = 2 * joints::BATCH + 1;
        let rig = Skeleton(vec![bone("joint", None, DMat4::IDENTITY)]);
        let mut mesh = Mesh {
            positions: vec![DVec3::new(-0.0, 0.2, 0.3); n],
            faces: vec![],
            corners: vec![],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 1,
                offsets: (0..=n as u32).collect(),
                influences: vec![
                    Influence {
                        bone: BoneId(0),
                        weight: 1.
                    };
                    n
                ],
            },
        };
        let stop = AtomicBool::new(false);
        let pose = [DMat4::IDENTITY];
        assert!(matches!(
            to_bind(&mesh, &rig, &pose, &AtomicBool::new(true)),
            Err(Error::Cancelled)
        ));
        for i in [255, 256, 512] {
            mesh.skin.influences[i].weight = 0.;
        }
        assert!(matches!(to_bind(&mesh,&rig,&pose,&stop),
            Err(Error::IllConditioned(bad)) if bad == [VertexId(255), VertexId(256), VertexId(512)]));
        let mut before = mesh.positions.clone();
        let mut edited = before.clone();
        edited[257].z += 0.01;
        let rest = correct_pose(&mesh, &rig, &pose, &before, &edited, &stop).unwrap();
        assert_eq!(rest.positions[256].x.to_bits(), (-0.0f64).to_bits());
        assert_eq!(rest.positions[257], edited[257]);
        before[257].z += 0.001;
        mesh.skin.influences[258].bone = BoneId(1);
        assert!(matches!(
            correct_pose(&mesh, &rig, &pose, &before, &edited, &stop),
            Err(Error::ReplayMismatch(VertexId(257)))
        ));
        assert!(matches!(
            to_bind(&mesh, &rig, &pose, &stop),
            Err(Error::InvalidSkin)
        ));
    }
    #[test]
    fn unchanged_rows_need_no_skin_and_no_rows_need_no_poll() {
        let rig = Skeleton(vec![bone("joint", None, DMat4::from_translation(DVec3::X))]);
        let mut mesh = Mesh {
            positions: vec![DVec3::new(-0.0, 1.0, 2.0); 257],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 1,
                offsets: vec![],
                influences: vec![],
            },
        };
        let pose = [DMat4::IDENTITY];
        let stopped = AtomicBool::new(true);
        assert!(matches!(
            to_bind(&mesh, &rig, &[], &stopped),
            Err(Error::InvalidPose)
        ));
        let p = &mesh.positions;
        let rest = correct_pose(&mesh, &rig, &pose, p, p, &AtomicBool::new(false)).unwrap();
        assert_eq!(rest.positions[256].x.to_bits(), (-0.0f64).to_bits());
        assert_eq!(rest.max_error_mm, 0.);
        mesh.positions.clear();
        let empty = to_bind(&mesh, &rig, &pose, &stopped).unwrap();
        assert!(empty.positions.is_empty());
        assert_eq!(empty.max_error_mm, 0.);
    }
}
