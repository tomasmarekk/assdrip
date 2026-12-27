//! Keep a coarse outer panel in front of its lining after layer spacing.
//! The pressure field is smooth at the vertices, but interpolating across
//! a long triangle can cut straight through a finer, differently cut panel.
use ad_domain::{
    Mesh,
    kernel::layering::lining::{Failure, repair},
};
use ad_geometry::Result;
use glam::DVec3;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

pub(super) fn separate(
    base: &Mesh,
    positions: &mut Vec<DVec3>,
    frozen: &BTreeSet<usize>,
    stop: &AtomicBool,
) -> Result<()> {
    repair(base, positions, frozen, stop).map_err(|failure| match failure {
        Failure::Invalid => ad_geometry::Failure::InvalidInput,
        Failure::Cancelled => ad_geometry::Failure::Cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};
    use ad_geometry::{contact::crosses, triangle};

    fn panel() -> Mesh {
        // A broad outer triangle in front of three points on the lining.
        let positions = vec![
            DVec3::new(-0.027, -0.020, 0.),
            DVec3::new(0.027, -0.020, 0.),
            DVec3::new(0., 0.029, 0.),
            DVec3::new(-0.005, -0.006, -0.003),
            DVec3::new(0., 0.004, -0.003),
            DVec3::new(0.005, -0.006, -0.003),
        ];
        Mesh {
            positions,
            faces: [[0, 1, 2], [3, 4, 5]]
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .into(),
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                influences: vec![],
                offsets: vec![],
            },
        }
    }

    fn crossing(base: &Mesh, positions: &[DVec3]) -> bool {
        crosses(
            triangle(&base.faces[0], positions),
            triangle(&base.faces[1], positions),
        )
    }

    #[test]
    fn spacing_cannot_push_the_lining_out_through_a_coarse_panel() {
        let base = panel();
        let mut points = base
            .positions
            .iter()
            .map(|p| *p + DVec3::Z * 0.012)
            .collect::<Vec<_>>();
        points[4].z += 0.004;
        let before = points.clone();
        let stop = AtomicBool::new(false);
        assert!(crossing(&base, &points));
        separate(&base, &mut points, &BTreeSet::new(), &stop).unwrap();
        assert!(!crossing(&base, &points));
        assert_eq!(&points[3..], &before[3..]);
        assert!(points[..3].iter().all(|p| p.z > points[4].z));
        let solved = points.clone();
        separate(&base, &mut points, &BTreeSet::new(), &stop).unwrap();
        assert_eq!(points, solved);

        let mut frozen = before.clone();
        separate(&base, &mut frozen, &BTreeSet::from([0, 1, 2]), &stop).unwrap();
        assert_eq!(frozen, before);
        assert_eq!(
            separate(&base, &mut frozen, &BTreeSet::new(), &AtomicBool::new(true)),
            Err(ad_geometry::Failure::Cancelled)
        );
        assert_eq!(frozen, before);
    }

    #[test]
    fn close_trim_and_imported_crossings_are_left_alone() {
        let mut base = panel();
        for existing in [false, true] {
            let mut points = base
                .positions
                .iter()
                .map(|p| *p + DVec3::Z * 0.012)
                .collect::<Vec<_>>();
            points[4].z += if existing { 0.0032 } else { 0.0029 };
            if existing {
                base.positions[4].z = 0.0002;
            }
            let before = points.clone();
            assert_eq!(crossing(&base, &points), existing);
            separate(
                &base,
                &mut points,
                &BTreeSet::new(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(points, before);
        }
    }

    #[test]
    fn failed_and_skipped_proposals_do_not_replace_the_mesh() {
        let mut mesh = panel();
        let mut points = mesh.positions.clone();
        let initial = points.clone();
        let buffer = points.as_ptr();
        let stop = AtomicBool::new(false);
        separate(&mesh, &mut points, &BTreeSet::new(), &stop).unwrap();
        assert_eq!(points.as_ptr(), buffer);
        assert_eq!(points, initial);
        mesh.faces[1].vertices[2] = VertexId(6);
        for (cancelled, result) in [
            (false, ad_geometry::Failure::InvalidInput),
            (true, ad_geometry::Failure::Cancelled),
        ] {
            let stop = AtomicBool::new(cancelled);
            assert_eq!(
                separate(&mesh, &mut points, &BTreeSet::new(), &stop),
                Err(result)
            );
            assert_eq!(points.as_ptr(), buffer);
            assert_eq!(points, initial);
        }
    }
}
