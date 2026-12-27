//! Manual influence corrections in topological vertex space.
use super::Weights;
use ad_domain::Skin;
use ad_geometry::{Failure, Result};
use std::collections::BTreeMap;

pub type Locks = BTreeMap<usize, Weights>;

pub fn lock_table(records: &[(usize, u32, f32)], vertices: usize, bones: u32) -> Result<Locks> {
    ad_domain::kernel::weights::lock_table(records, vertices, bones).ok_or(Failure::InvalidInput)
}

/// Apply locks after transfer, or apply a manual stroke without touching other rows.
/// A correction map contains exact requested weights, after brush falloff.
pub fn correct(skin: &Skin, locked: &Locks, changes: &Locks, limit: usize) -> Result<Skin> {
    ad_domain::kernel::weights::correct(skin, locked, changes, limit).ok_or(Failure::InvalidInput)
}

/// Blend whole weight rows toward the mean of their topological neighbors.
/// All reads come from the same stroke-start skin, never a row updated earlier.
#[cfg(any(test, feature = "inspection"))]
pub fn smooth(
    skin: &Skin,
    patch: &ad_geometry::brush::Patch,
    locked: &Locks,
    factors: &BTreeMap<usize, f64>,
    limit: usize,
) -> Result<Skin> {
    ad_domain::kernel::weights::smooth(skin, patch.adjacency(), locked, factors, limit)
        .ok_or(Failure::InvalidInput)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{
        BoneId, Influence, VertexId,
        kernel::weights::{self, PreparedLocks},
    };
    #[test]
    fn smoothing_reads_original_neighbors_preserves_locks_and_ignores_disconnected_points() {
        use ad_domain::Face;
        let patch = ad_geometry::brush::Patch::new(
            &[Face {
                vertices: [VertexId(0), VertexId(1), VertexId(2)],
                slot: 0,
            }],
            &[
                glam::DVec3::ZERO,
                glam::DVec3::X,
                glam::DVec3::Y,
                glam::DVec3::ZERO,
            ],
        );
        let skin = Skin {
            bones: 3,
            offsets: vec![0, 2, 3, 4, 5],
            influences: [(0, 0.75), (1, 0.25), (1, 1.), (2, 1.), (0, 1.)]
                .map(|(i, weight)| Influence {
                    bone: BoneId(i),
                    weight,
                })
                .to_vec(),
        };
        let locks = lock_table(&[(0, 0, 0.75)], 4, 3).unwrap();
        let factors = [(0, 1.), (1, 1.), (3, 0.5)].into();
        let out = smooth(&skin, &patch, &locks, &factors, 3).unwrap();
        let prepared = PreparedLocks::new(&[(0, 0, 0.75)], 4, 3).unwrap();
        assert_eq!(
            weights::smooth(&skin, patch.adjacency(), prepared, &factors, 3).unwrap(),
            out
        );
        let values = |i| {
            out.at(VertexId(i))
                .unwrap()
                .iter()
                .map(|w| (w.bone.0, w.weight))
                .collect::<Vec<_>>()
        };
        assert_eq!(values(0), vec![(0, 0.75), (1, 0.125), (2, 0.125)]);
        assert_eq!(values(1), vec![(0, 0.375), (1, 0.125), (2, 0.5)]);
        assert_eq!(values(2), vec![(2, 1.)]);
        assert_eq!(values(3), vec![(0, 1.)]);
        // An invalid face prevents stamping but must not remove the emergency
        // neighbour rows still supported by the infallible Patch constructor.
        let faces = [[0, 1, 2], [0, 3, u32::MAX]].map(|ids| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        });
        let backup = ad_geometry::brush::Patch::new(&faces, &[glam::DVec3::ZERO; 4]);
        assert!(backup.graph().is_err());
        assert_eq!(smooth(&skin, &backup, &locks, &factors, 3).unwrap(), out);
        let short = ad_geometry::brush::Patch::new(&faces[..1], &[glam::DVec3::ZERO; 3]);
        assert!(smooth(&skin, &short, &locks, &BTreeMap::new(), 3).is_err());
        let larger = ad_geometry::brush::Patch::new(&faces[..1], &[glam::DVec3::ZERO; 5]);
        assert_eq!(smooth(&skin, &larger, &locks, &factors, 3).unwrap(), out);
        let capped = smooth(&skin, &patch, &locks, &factors, 2).unwrap();
        assert_eq!(capped.at(VertexId(0)), skin.at(VertexId(0)));
        assert!(smooth(&skin, &patch, &locks, &[(0, f64::NAN)].into(), 3).is_err());
    }
    #[test]
    fn exact_paint_respects_locks_and_neighbors() {
        let skin = Skin {
            bones: 3,
            offsets: vec![0, 2, 3],
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 0.5,
                },
                Influence {
                    bone: BoneId(1),
                    weight: 0.5,
                },
                Influence {
                    bone: BoneId(0),
                    weight: 1.,
                },
            ],
        };
        let set = |i, k, x| [(i, [(BoneId(k), x)].into())].into();
        let painted = correct(&skin, &Locks::new(), &set(0, 0, 0.75), 3).unwrap();
        assert_eq!(painted.influences[0].weight, 0.75);
        let prepared = PreparedLocks::new(&[], 2, 3).unwrap();
        assert_eq!(
            weights::correct(&skin, prepared, &set(0, 0, 0.75), 3).unwrap(),
            painted
        );
        assert!(PreparedLocks::new(&[(0, 0, 0.5), (0, 0, 0.5)], 2, 3).is_none());
        assert!(PreparedLocks::new(&[(0, 3, 0.5)], 2, 3).is_none());
        let lock = lock_table(&[(0, 0, 0.75)], 2, 3).unwrap();
        let with_third = correct(&painted, &lock, &set(0, 2, 0.1), 3).unwrap();
        assert_eq!(with_third.influences[0].weight, 0.75);
        assert_eq!(with_third.influences[1].weight, 0.15);
        assert_eq!(with_third.influences[2].weight, 0.1);
        assert_eq!(with_third.at(VertexId(1)), skin.at(VertexId(1)));
        assert_eq!(correct(&skin, &lock, &Locks::new(), 2).unwrap(), painted);
        assert!(correct(&skin, &lock, &set(1, 0, 0.), 2).is_err());
        assert!(lock_table(&[(0, 0, 0.5), (0, 0, 0.5)], 2, 3).is_err());
        assert!(lock_table(&[(0, 3, 0.5)], 2, 3).is_err());
    }
}
