//! A closed mitten and a decorative wrist band are not fingerless gloves.
//! Require a wrist and five distinct openings before rotating an entire
//! detached glove onto the corresponding hand. Keep each UV seam intact.
use super::{DVec3, Mesh, Profile};
use ad_domain::kernel::pattern::{Fault, cuff};
use std::sync::atomic::AtomicBool;

fn landmarks(profile: &Profile, side: &str) -> Option<[DVec3; 12]> {
    let pairs = [
        ["hand", "lowerarm"],
        ["thumb_02", "thumb_03"],
        ["index_01", "index_02"],
        ["middle_01", "middle_02"],
        ["ring_01", "ring_02"],
        ["pinky_01", "pinky_02"],
    ];
    let mut joints = [DVec3::ZERO; 12];
    for (joint, name) in joints.iter_mut().zip(pairs.into_iter().flatten()) {
        let key = format!("{name}_{side}");
        let bone = profile.rig.0.iter().find(|b| b.name == key)?;
        *joint = bone.bind.w_axis.truncate();
    }
    Some(joints)
}

type Placement = Vec<(usize, DVec3)>;

pub(super) fn place(
    mesh: &Mesh,
    points: &[DVec3],
    ids: &[usize],
    profile: &Profile,
    height: f64,
    stop: &AtomicBool,
) -> Result<Option<Placement>, Fault> {
    let rig = |side: &str| landmarks(profile, side);
    cuff::place(&mesh.faces, points, ids, rig, height, stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn cancellation_keeps_missing_and_invalid_ids_distinct() {
        let stop = AtomicBool::new(true);
        let points = [-DVec3::X, DVec3::X, DVec3::ZERO];
        let attempt = |ids: &[usize]| cuff::place(&[], &points, ids, |_| unreachable!(), 1., &stop);
        assert_eq!(attempt(&[]), Ok(Some(Vec::new())));
        assert_eq!(attempt(&[1, 2]), Ok(None));
        assert_eq!(attempt(&[0, 3]), Err(Fault::Kernel));
        assert_eq!(attempt(&[0, 1]), Err(Fault::Cancelled));
    }

    #[test]
    fn identify_distinct_openings_but_not_an_extra_torn_edge() {
        let wrist = DVec3::new(0.3, 0., 0.);
        let mut mesh = super::super::tests::suit();
        mesh.positions.clear();
        let centers = [
            wrist,
            wrist + DVec3::new(-0.04, -0.05, 0.02),
            wrist + DVec3::new(-0.018, -0.08, 0.),
            wrist + DVec3::new(-0.006, -0.085, 0.),
            wrist + DVec3::new(0.006, -0.082, 0.),
            wrist + DVec3::new(0.018, -0.078, 0.),
        ];
        for i in [3, 0, 2, 5, 4, 1] {
            let radius = if i == 0 { 0.016 } else { 0.005 };
            let k = mesh.positions.len() as u32;
            mesh.positions.push(centers[i] + DVec3::Y * 0.001);
            for j in 0..8 {
                let angle = f64::from(j) * std::f64::consts::TAU / 8.;
                mesh.positions
                    .push(centers[i] + DVec3::new(angle.cos(), 0., angle.sin()) * radius);
                mesh.faces.push(Face {
                    vertices: [k, k + 1 + j, k + 1 + (j + 1) % 8].map(VertexId),
                    slot: 0,
                });
            }
        }
        let ids = (0..mesh.positions.len()).collect::<Vec<_>>();
        let stop = AtomicBool::new(false);
        let (_, found) = cuff::openings(&mesh.faces, &mesh.positions, &ids, 1, &stop)
            .unwrap()
            .unwrap();
        for (center, p) in centers.into_iter().zip(found.holes) {
            assert!(center.distance(p) < 1e-10);
        }
        mesh.faces.truncate(mesh.faces.len() - 8);
        assert!(
            cuff::openings(&mesh.faces, &mesh.positions, &ids, 1, &stop)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            cuff::openings(
                &mesh.faces,
                &mesh.positions,
                &ids,
                1,
                &AtomicBool::new(true)
            ),
            Err(Fault::Cancelled)
        );
    }
}
