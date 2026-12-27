//! Source-order seam indices for cloth panels, body coverage and brushes.
use super::{flag_bytes, invoke, topology::KernelError};
use crate::Face;
use glam::DVec3;
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;

blood_api! {
    fn ad_seam_index(
        points: &[DVec3], sides: &[u8], stop: &AtomicBool, table: &mut [u32], links: &mut [usize],
        faces: &[Face], supplied: &[usize], parents: &mut [usize], roots: &mut [u32],
    ) -> u32 as GroupCall;
}

pub use crate::kernel::GeometryError as Error;

pub(super) fn buffer<T: Default + Clone>(len: usize) -> Result<Vec<T>, Error> {
    super::allocate(len).ok_or(Error::Invalid)
}

/// Without sides, map to the first occurrence. With sides, chain to the
/// preceding point on the same hand. Roots point to themselves in both cases.
pub fn index(points: &[DVec3], sides: &[bool], stop: &AtomicBool) -> Result<Vec<usize>, Error> {
    Error::check(stop)?;
    let n = points.len();
    if (!sides.is_empty() && sides.len() != n) || n > u32::MAX as usize {
        return Err(Error::Invalid);
    }
    let mut links = buffer(n)?;
    // Occupancy at most one half, including the last batch. Slots hold
    // one-based u32 vertex IDs, never pointers into a growable vector.
    let mut table = buffer((2 * n).next_power_of_two())?;
    // Only a probe-budget reply permits a restart. Supply the empty tree
    // roots once and retain them across pages, overwriting every old link.
    let mut roots = Vec::new();
    loop {
        let reply = GroupCall {
            points,
            sides: flag_bytes(sides),
            stop,
            table: &mut table,
            links: &mut links,
            faces: &[],
            supplied: &[],
            parents: &mut [],
            roots: &mut roots,
        }
        .invoke();
        match reply {
            Some(1) if links.iter().enumerate().all(|(i, &v)| v <= i) => return Ok(links),
            Some(2) if roots.is_empty() => {
                Error::check(stop)?;
                // At most one extra MiB, allocated only for a collision restart.
                roots = buffer((table.len() / 4).clamp(2, 1 << 18))?;
            }
            Some(4) => return Err(Error::Cancelled),
            _ => return Err(Error::Invalid),
        }
    }
}

fn valid_ids(ids: &[usize]) -> bool {
    ids.iter()
        .enumerate()
        .all(|(i, &id)| id <= i && ids[id] == id)
}

pub fn stitch(
    faces: &[Face],
    supplied: &[usize],
    parents: &mut [usize],
) -> Result<(), KernelError> {
    let reply = GroupCall {
        points: &[],
        sides: &[],
        stop: &AtomicBool::new(false),
        table: &mut [],
        links: &mut [],
        faces,
        supplied,
        parents,
        roots: &mut [],
    }
    .invoke();
    match reply {
        Some(1) if valid_ids(parents) => Ok(()),
        Some(1) => Err(KernelError::MalformedOutput),
        Some(_) => Err(KernelError::Rejected),
        None => Err(KernelError::RuntimeFailure),
    }
}

/// Editing callers require an intact traversal, never a partial map.
pub fn sculpt(faces: &[Face], points: &[DVec3]) -> Result<Vec<usize>, KernelError> {
    panel(faces, points).map(|(_, roots)| roots)
}

pub(super) fn panel_fits(points: usize, faces: usize) -> bool {
    points <= 5_000_000 && faces <= 5_000_000
}

/// Keep both maps unpublished until the whole seam pass succeeds.
pub fn panel(faces: &[Face], points: &[DVec3]) -> Result<(Vec<usize>, Vec<usize>), KernelError> {
    inspect(faces, points, false)
}

pub fn inspect(
    faces: &[Face],
    points: &[DVec3],
    diagnostic: bool,
) -> Result<(Vec<usize>, Vec<usize>), KernelError> {
    if !panel_fits(points.len(), faces.len()) {
        return Err(KernelError::Capacity);
    }
    let mut links = super::allocate(points.len()).ok_or(KernelError::Capacity)?;
    let mut parents = super::allocate(points.len()).ok_or(KernelError::Capacity)?;
    let reply = GroupCall {
        points,
        sides: &[],
        stop: &AtomicBool::new(false),
        table: &mut [],
        links: &mut links,
        faces,
        supplied: &[],
        parents: &mut parents,
        roots: &mut [],
    }
    .invoke();
    match reply {
        Some(1) => (),
        Some(3) if diagnostic => (),
        Some(_) => return Err(KernelError::Rejected),
        None => return Err(KernelError::RuntimeFailure),
    }
    if !valid_ids(&links) || !valid_ids(&parents) {
        return Err(KernelError::MalformedOutput);
    }
    Ok((links, parents))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_index(points: &[DVec3], sides: &[bool]) -> Vec<usize> {
        let mut table = std::collections::HashMap::new();
        points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let bits = p.to_array().map(|x| if x == 0. { 0 } else { x.to_bits() });
                let key = (bits, sides.get(i).copied());
                if sides.is_empty() {
                    *table.entry(key).or_insert(i)
                } else {
                    table.insert(key, i).unwrap_or(i)
                }
            })
            .collect()
    }

    #[test]
    fn poisoned_collision_scratch_never_confuses_hands_or_nonfinite_positions() {
        let mut points = Vec::new();
        for i in 0..4101 {
            let x = match i % 1027 {
                0 => -0.,
                1 => 0.,
                2 => f64::from_bits(1),
                3 | 4 => f64::from_bits(0x7ff8000000000000 + (i % 1027)),
                j => j as f64,
            };
            points.push(DVec3::new(x, 0., 1.));
        }
        let sides: Vec<_> = (0..points.len()).map(|i| i % 3 == 0).collect();
        for grouping in [&[][..], &sides[..]] {
            let mut roots = [0; 2];
            let mut table = vec![u32::MAX; points.len() * 2];
            let mut actual = vec![usize::MAX; points.len()];

            let response = GroupCall {
                points: &points,
                sides: flag_bytes(grouping),
                stop: &AtomicBool::new(false),
                table: &mut table,
                links: &mut actual,
                faces: &[],
                supplied: &[],
                parents: &mut [],
                roots: &mut roots,
            }
            .invoke();
            assert_eq!(response, Some(1));
            assert_eq!(actual, reference_index(&points, grouping));
        }
    }

    #[test]
    fn cancellation_and_probe_overrun_never_report_a_complete_index() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::ZERO];
        let stop = AtomicBool::new(true);
        let mut table = [0; 1];
        let mut links = [usize::MAX; 3];
        let mut run = || {
            GroupCall {
                points: &points,
                sides: &[],
                stop: &stop,
                table: &mut table,
                links: &mut links,
                faces: &[],
                supplied: &[],
                parents: &mut [],
                roots: &mut [],
            }
            .invoke()
        };
        assert_eq!(run(), Some(4));
        stop.store(false, Ordering::Relaxed);
        assert_eq!(run(), Some(2));
        assert_eq!(links, [0, usize::MAX, usize::MAX]);
    }

    #[test]
    fn exact_position_ids_and_hand_chains_span_batches() {
        let stop = AtomicBool::new(false);
        let points: Vec<_> = (0..4099)
            .map(|i| DVec3::new((i % 1021) as f64, if i % 2 == 0 { 0. } else { -0. }, 1.))
            .collect();
        let sides: Vec<_> = (0..points.len()).map(|i| i % 2 == 0).collect();
        for grouping in [&[][..], &sides[..]] {
            let actual = index(&points, grouping, &stop).unwrap();
            let reference = reference_index(&points, grouping);
            assert_eq!(actual, reference);
        }
        assert_eq!(index(&points, &sides[1..], &stop), Err(Error::Invalid));
        stop.store(true, Ordering::Relaxed);
        assert_eq!(index(&points, &[], &stop), Err(Error::Cancelled));
    }
}
