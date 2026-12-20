//! Temporary, profile-local joint rotations and inverse linear blend skinning.
use ad_domain::{BoneId, Mesh, Skeleton, VertexId};
use glam::{DMat3, DMat4, DQuat, DVec3, EulerRot};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

pub type Rotations = BTreeMap<u32, [f64; 3]>;
#[derive(Debug, PartialEq)]
pub enum Error {
    InvalidPose,
    InvalidSkin,
    Cancelled,
    IllConditioned(Vec<VertexId>),
    ReplayMismatch(VertexId),
}
type Result<T> = std::result::Result<T, Error>;
fn rotation(v: [f64; 3]) -> Result<DQuat> {
    if v.iter().any(|a| !a.is_finite() || a.abs() > 180.) {
        return Err(Error::InvalidPose);
    }
    let [x, y, z] = v.map(f64::to_radians);
    Ok(DQuat::from_euler(EulerRot::XYZ, x, y, z))
}

pub fn globals(rig: &Skeleton, edits: &Rotations) -> Result<Vec<DMat4>> {
    if edits.keys().any(|&i| i as usize >= rig.0.len()) {
        return Err(Error::InvalidPose);
    }
    let mut out: Vec<DMat4> = Vec::with_capacity(rig.0.len());
    for (i, bone) in rig.0.iter().enumerate() {
        let mut global = match bone.parent {
            None => bone.bind,
            Some(BoneId(p)) if (p as usize) < i => {
                out[p as usize] * rig.0[p as usize].inverse_bind * bone.bind
            }
            _ => return Err(Error::InvalidPose),
        };
        if let Some(&v) = edits.get(&(i as u32)) {
            global *= DMat4::from_quat(rotation(v)?);
        }
        if !global.is_finite() {
            return Err(Error::InvalidPose);
        }
        out.push(global);
    }
    Ok(out)
}

fn basis(m: DMat4) -> Result<DMat3> {
    let a = DMat3::from_mat4(m);
    let b = DMat3::from_cols(
        a.x_axis.normalize(),
        a.y_axis.normalize(),
        a.z_axis.normalize(),
    );
    if !b.is_finite() || !(b.transpose() * b).abs_diff_eq(DMat3::IDENTITY, 1e-5) {
        return Err(Error::InvalidPose);
    }
    Ok(b)
}
/// Conjugate the world-space rotation with reflection through the sagittal
/// plane, then express the result in the paired bone's local bind basis.
pub fn mirrored(rig: &Skeleton, src: u32, angles: [f64; 3]) -> Result<(u32, [f64; 3])> {
    let a = rig.0.get(src as usize).ok_or(Error::InvalidPose)?;
    let (base, side) = a.name.rsplit_once('_').ok_or(Error::InvalidPose)?;
    let other = match side {
        "l" => "r",
        "r" => "l",
        _ => return Err(Error::InvalidPose),
    };
    let name = format!("{base}_{other}");
    let (j, b) = rig
        .0
        .iter()
        .enumerate()
        .find(|(_, b)| b.name == name)
        .ok_or(Error::InvalidPose)?;
    if a.bind.w_axis.x * b.bind.w_axis.x >= 0. {
        return Err(Error::InvalidPose);
    }
    let flip = DMat3::from_diagonal(DVec3::new(-1., 1., 1.));
    let change = basis(b.bind)?.transpose() * flip * basis(a.bind)?;
    let q = DQuat::from_mat3(&(change * DMat3::from_quat(rotation(angles)?) * change.transpose()))
        .normalize();
    let (x, y, z) = q.to_euler(EulerRot::XYZ);
    Ok((
        j as u32,
        [x, y, z].map(|r| r.to_degrees().clamp(-180., 180.)),
    ))
}

// Extreme eigenvalues of the symmetric 3x3 Gram matrix, via its
// trace-centred characteristic polynomial. These are squared singular values.
fn stable(a: DMat3) -> bool {
    let g = a.transpose() * a;
    let q = (g.x_axis.x + g.y_axis.y + g.z_axis.z) / 3.;
    let c = g - DMat3::IDENTITY * q;
    let p = ((c.x_axis.length_squared() + c.y_axis.length_squared() + c.z_axis.length_squared())
        / 6.)
        .sqrt();
    let (min, max) = if p <= q * 1e-14 {
        (q, q)
    } else {
        let angle = ((c * (1. / p)).determinant() * 0.5).clamp(-1., 1.).acos() / 3.;
        (
            q + 2. * p * (angle + std::f64::consts::TAU / 3.).cos(),
            q + 2. * p * angle.cos(),
        )
    };
    min.is_finite() && max.is_finite() && min >= 0.05 * 0.05 && max <= 10000. * min
}
pub struct Rest {
    pub positions: Vec<DVec3>,
    pub max_error_mm: f64,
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
    if before.len() != mesh.positions.len() || edited.len() != before.len() {
        return Err(Error::InvalidPose);
    }
    invert(mesh, rig, pose, Some((before, edited)), stop)
}

fn invert(
    mesh: &Mesh,
    rig: &Skeleton,
    pose: &[DMat4],
    stroke: Option<(&[DVec3], &[DVec3])>,
    stop: &AtomicBool,
) -> Result<Rest> {
    if pose.len() != rig.0.len() || mesh.skin.bones as usize != rig.0.len() {
        return Err(Error::InvalidPose);
    }
    let transforms = rig
        .0
        .iter()
        .zip(pose)
        .map(|(b, m)| *m * b.inverse_bind)
        .collect::<Vec<_>>();
    let mut rest = Rest {
        positions: Vec::with_capacity(mesh.positions.len()),
        max_error_mm: 0.,
    };
    let mut bad = vec![];
    for (i, &x) in mesh.positions.iter().enumerate() {
        if i % 256 == 0 && stop.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let id = VertexId(i as u32);
        if let Some((before, after)) = stroke
            && before[i] == after[i]
        {
            rest.positions.push(x);
            continue;
        }
        let weights = mesh.skin.at(id).ok_or(Error::InvalidSkin)?;
        let mut m = DMat4::ZERO;
        for w in weights {
            m += *transforms
                .get(w.bone.0 as usize)
                .ok_or(Error::InvalidSkin)?
                * f64::from(w.weight);
        }
        let a = DMat3::from_mat4(m);
        if !stable(a) {
            bad.push(id);
            continue;
        }
        let (point, goal) = if let Some((before, after)) = stroke {
            (x + a.inverse() * (after[i] - before[i]), after[i])
        } else {
            (a.inverse() * (x - m.w_axis.truncate()), x)
        };
        let replay = weights
            .iter()
            .map(|w| transforms[w.bone.0 as usize].transform_point3(point) * f64::from(w.weight))
            .sum::<DVec3>();
        let err_mm = goal.distance(replay) * 1000.;
        if !err_mm.is_finite() || err_mm > 0.1 {
            return Err(Error::ReplayMismatch(id));
        }
        rest.max_error_mm = rest.max_error_mm.max(err_mm);
        rest.positions.push(point);
    }
    if !bad.is_empty() {
        return Err(Error::IllConditioned(bad));
    }
    Ok(rest)
}

/// For nearest-surface sampling on the posed body retain each triangle's
/// original outward direction independently of bind-space corner normals.
pub fn posed_body(body: &Mesh, rig: &Skeleton, pose: &[DMat4]) -> Result<Mesh> {
    let mut out = body.clone();
    out.positions = body.deform(rig, pose).ok_or(Error::InvalidSkin)?;
    for (i, face) in body.faces.iter().enumerate() {
        let normal =
            |positions: &[DVec3]| ad_geometry::area_vector(ad_geometry::triangle(face, positions));
        let corners = &mut out.corners[i * 3..i * 3 + 3];
        let reference = corners.iter().map(|c| c.normal.as_dvec3()).sum::<DVec3>();
        let flipped = normal(&body.positions).dot(reference) < 0.;
        let n = normal(&out.positions).normalize_or_zero().as_vec3();
        for corner in corners {
            corner.normal = if flipped { -n } else { n };
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Bone, Influence, Skin};
    fn bone(name: &str, parent: Option<BoneId>, bind: DMat4) -> Bone {
        Bone {
            name: name.into(),
            parent,
            bind,
            inverse_bind: bind.inverse(),
        }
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
        assert!(!stable(DMat3::from_diagonal(DVec3::new(1., 1., 0.04))));
        assert!(!stable(DMat3::from_diagonal(DVec3::new(6., 1., 0.055))));
    }
}
