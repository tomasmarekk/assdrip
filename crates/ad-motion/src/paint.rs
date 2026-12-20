//! Manual influence corrections in topological vertex space.
use super::{Weights, reduce};
use ad_domain::{BoneId, Skin, VertexId};
use ad_geometry::{Failure, Result};
use std::collections::BTreeMap;

pub type Locks = BTreeMap<usize, Weights>;

pub fn lock_table(records: &[(usize, u32, f32)], vertices: usize, bones: u32) -> Result<Locks> {
    let mut table = Locks::new();
    for &(i, bone, value) in records {
        if i >= vertices
            || bone >= bones
            || !(value > 0. && value <= 1.)
            || table
                .entry(i)
                .or_default()
                .insert(BoneId(bone), f64::from(value))
                .is_some()
        {
            return Err(Failure::InvalidInput);
        }
    }
    if table
        .values()
        .any(|row| row.values().sum::<f64>() > 1. + 1e-6)
    {
        return Err(Failure::InvalidInput);
    }
    Ok(table)
}

/// Apply locks after transfer, or apply a manual stroke without touching other rows.
/// A correction map contains exact requested weights, after brush falloff.
pub fn correct(skin: &Skin, locked: &Locks, changes: &Locks, limit: usize) -> Result<Skin> {
    let vertices = skin
        .offsets
        .len()
        .checked_sub(1)
        .ok_or(Failure::InvalidInput)?;
    if skin.bones == 0 || locked.keys().chain(changes.keys()).any(|&i| i >= vertices) {
        return Err(Failure::InvalidInput);
    }
    let mut result = Skin {
        bones: skin.bones,
        offsets: Vec::with_capacity(vertices + 1),
        influences: Vec::with_capacity(skin.influences.len()),
    };
    result.offsets.push(0);
    for i in 0..vertices {
        let row = skin.at(VertexId(i as u32)).ok_or(Failure::InvalidInput)?;
        if let Some(update) = changes.get(&i).or_else(|| {
            if changes.is_empty() {
                locked.get(&i)
            } else {
                None
            }
        }) {
            let mut fixed = locked.get(&i).cloned().unwrap_or_default();
            if fixed.keys().chain(update.keys()).any(|b| b.0 >= skin.bones) {
                return Err(Failure::InvalidInput);
            }
            let mut free = row
                .iter()
                .map(|w| (w.bone, f64::from(w.weight)))
                .collect::<Weights>();
            let remaining = (1. - fixed.values().sum::<f64>()).max(0.);
            for (&bone, &value) in update {
                if !value.is_finite() || !(0.0..=1.).contains(&value) {
                    return Err(Failure::InvalidInput);
                }
                if fixed.contains_key(&bone) {
                    continue;
                }
                free.remove(&bone);
                let x = value.min(remaining);
                if x > 0. {
                    fixed.insert(bone, x);
                }
            }
            // Permit f32 summation residue when locking an already complete row.
            let sum = fixed.values().sum::<f64>();
            if (sum - 1.).abs() <= 1e-7 && fixed.len() <= limit {
                result
                    .influences
                    .extend(fixed.into_iter().map(|(bone, w)| ad_domain::Influence {
                        bone,
                        weight: w as f32,
                    }));
            } else {
                result.influences.extend(reduce(&free, &fixed, limit)?.0);
            }
        } else {
            result.influences.extend_from_slice(row);
        }
        result.offsets.push(result.influences.len() as u32);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::Influence;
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
