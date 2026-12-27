use super::{EditRow, Locks, PreparedLocks, Weight, buffer, invoke};

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct TransferPoint {
    pub loss: f64,
    pub rank: u32,
    pub source: u8,
    pub locked: u8,
    pub warning: u8,
    pub indirect: u8,
}

blood_layout!(TransferPoint: 16, 8, rank: 8, indirect: 15);

blood_api! {
    fn ad_weight_review(
        interpolated: &[usize], extended: &[usize], linked: &[usize],
        locks: &[EditRow], pins: &[Weight], points: &mut [TransferPoint],
        flagged: &mut [u32], modes: &mut u32, note: &mut [u8],
    ) -> usize as WeightReviewCall;
}

pub struct ReviewMap {
    pub rows: Vec<TransferPoint>,
    /// Ordered findings with one neighbor on each side for cyclic navigation.
    pub cycle: Vec<u32>,
    pub modes: u32,
}

impl ReviewMap {
    pub fn assess(
        count: usize,
        interpolated: &[usize],
        extended: &[usize],
        linked: &[usize],
        loss: &[(usize, f64)],
        pins: &Locks,
        locks: &PreparedLocks,
    ) -> Result<(Self, String), &'static str> {
        const BAD: &str = "Could not review the transferred weights.";
        u32::try_from(count).map_err(|_| BAD)?;
        let mut rows = buffer(count, TransferPoint::default()).ok_or(BAD)?;
        // The review consumes the assigned bone before it replaces rank
        // with the navigation index. Only the completed map escapes.
        for (&vertex, row) in pins {
            let (&bone, &weight) = row.first_key_value().ok_or(BAD)?;
            if row.len() != 1 || weight != 1.0 {
                return Err(BAD);
            }
            let point = rows.get_mut(vertex).ok_or(BAD)?;
            point.rank = bone.0;
            point.source = 4;
        }
        for &(i, value) in loss {
            rows.get_mut(i).ok_or(BAD)?.loss = value;
        }
        // Only vertices from these sparse lists can be flagged.
        let cap = interpolated.len() + extended.len() + linked.len() + loss.len();
        let mut cycle = buffer(count.min(cap) + 2, 0).ok_or(BAD)?;
        let mut modes = 0;
        let mut note = [0; 256];
        let n = WeightReviewCall {
            interpolated,
            extended,
            linked,
            locks: &locks.0,
            pins: &locks.1,
            points: &mut rows,
            flagged: &mut cycle,
            modes: &mut modes,
            note: &mut note,
        }
        .invoke()
        .ok_or(BAD)?;
        if n == usize::MAX {
            return Err("Unlock the pinned part before rigid transfer");
        }
        let n = n.checked_sub(1).ok_or(BAD)?;
        if n > cycle.len() - 2 || note[0] == 0 {
            return Err(BAD);
        }
        cycle.truncate(n + 2);
        let summary = crate::kernel::label(&note).ok_or(BAD)?.into();
        Ok((Self { rows, cycle, modes }, summary))
    }
}

#[test]
fn rigid_locks_precede_review_and_keep_the_original_budget() {
    use crate::{BoneId, Influence, Skin};
    let pins: Locks = [(1, [(BoneId(2), 1.)].into())].into();
    for records in [
        vec![(1, 1, 1.)],
        vec![(1, 2, 0.75)],
        vec![(1, 2, 1.), (1, 0, f32::EPSILON)],
    ] {
        let locks = PreparedLocks::new(&records, 2, 3).unwrap();
        let err = ReviewMap::assess(2, &[2], &[], &[], &[], &pins, &locks);
        assert!(matches!(
            err,
            Err("Unlock the pinned part before rigid transfer")
        ));
    }
    let locks = PreparedLocks::new(&[(1, 2, 1.), (0, 0, 0.75)], 2, 3).unwrap();
    let (review, _) = ReviewMap::assess(2, &[1], &[1], &[1], &[(1, 0.1)], &pins, &locks).unwrap();
    let row = review.rows[1];
    // Output rank is a navigation index, never a leaked bone ID.
    assert_eq!((row.source, row.locked, row.rank), (4, 1, 1));
    let skin = Skin {
        bones: 3,
        offsets: vec![0, 1, 2],
        influences: [1, 2]
            .map(|i| Influence {
                bone: BoneId(i),
                weight: 1.,
            })
            .to_vec(),
    };
    let updated = super::correct(&skin, locks, &Locks::new(), 2).unwrap();
    assert_eq!(updated.offsets, [0, 2, 3]);
    assert_eq!(updated.influences[0].weight, 0.75);
    assert_eq!(updated.influences[1].weight, 0.25);
    assert_eq!(updated.influences[2], skin.influences[1]);
    assert_eq!(skin.offsets, [0, 1, 2]);
}
