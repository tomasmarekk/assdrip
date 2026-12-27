//! Borrow the two disjoint pending outputs while placing a single hand.
//! The caller discards the complete candidate if either hand fails.
use super::{Rejected, invoke};
use crate::{BoneId, Influence};
use glam::{DMat3, DVec3};
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Default)]
pub struct Rig {
    pub root: DVec3,
    pub frame: DMat3,
    pub length: f64,
    pub forearm: DVec3,
    pub cuff: DVec3,
    pub joints: [DVec3; 15],
    pub bones: [BoneId; 18],
    pub start: [DVec3; 5],
    pub end: [DVec3; 5],
    pub minimum: [f64; 5],
}

const _: () = {
    assert!(size_of::<Rig>() == 864 && align_of::<Rig>() == 8);
    assert!(std::mem::offset_of!(Rig, joints) == 152 && std::mem::offset_of!(Rig, bones) == 512);
    assert!(std::mem::offset_of!(Rig, start) == 584 && std::mem::offset_of!(Rig, minimum) == 824);
    assert!(size_of::<[Influence; 3]>() == 24);
};

#[repr(C)]
#[derive(Default)]
struct DigitPass {
    groups: [[usize; 2]; 5],
    reach: [f64; 5],
    step: usize,
    next: usize,
}

blood_layout!(DigitPass: 136, 8, reach: 80, step: 120, next: 128);

blood_api! {
    fn ad_digit_place(
        rig: &mut Rig, body: &[DVec3], ids: &[usize], local: &[DVec3], order: &[u32],
        tags: &mut [u8], out: &mut [DVec3], weights: &mut [Influence], pass: &mut DigitPass,
    ) -> u32 as DigitPlaceCall;
}

/// Five disjoint ranges into one DFS traversal. Reuse its visit markers
/// for the per-vertex digit classification once both hands are detected.
pub struct Groups {
    pub order: Vec<u32>,
    pub ranges: [[usize; 2]; 5],
    pub tags: Vec<u8>,
}

pub struct Placement<'a> {
    pub body: &'a [DVec3],
    pub ids: &'a [usize],
    pub local: &'a [DVec3],
    pub groups: Groups,
}

impl Rig {
    /// Ok(false) means the fingers could not be matched anatomically.
    pub fn place(
        mut self,
        data: Placement<'_>,
        out: &mut [DVec3],
        weights: &mut [[Influence; 3]],
        stop: &AtomicBool,
    ) -> Result<bool, Rejected> {
        let Groups {
            order,
            ranges,
            mut tags,
        } = data.groups;
        let mut pass = DigitPass {
            groups: ranges,
            ..Default::default()
        };
        let weights = weights.as_flattened_mut();
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(Rejected);
            }
            let before = (pass.step, pass.next);
            let result = DigitPlaceCall {
                rig: &mut self,
                body: data.body,
                ids: data.ids,
                local: data.local,
                order: &order,
                tags: &mut tags,
                out,
                weights,
                pass: &mut pass,
            }
            .invoke();
            match result {
                Some(1) => return Ok(false),
                Some(2) if pass.step == 7 && pass.next == data.ids.len() => return Ok(true),
                Some(3) if pass.step <= 7 && (pass.step, pass.next) > before => (),
                _ => return Err(Rejected),
            }
        }
    }
}

#[test]
fn invalid_finger_or_cancelled_fit_never_reaches_output() {
    let mut out = [DVec3::Y; 5];
    let row = [Influence {
        bone: BoneId(17),
        weight: 1.0,
    }; 3];
    let mut weights = [row; 5];
    for (id, stop) in [(0, true), (5, false), (u32::MAX, false)] {
        let data = Placement {
            body: &[DVec3::ZERO],
            ids: &[0, 1, 2, 3, 4],
            local: &[DVec3::ZERO; 5],
            groups: Groups {
                order: vec![1, 2, 3, 4, id],
                ranges: std::array::from_fn(|i| [i, i + 1]),
                tags: vec![16; 5],
            },
        };
        let rig = Rig {
            length: 1.,
            ..Default::default()
        };
        assert!(
            rig.place(data, &mut out, &mut weights, &AtomicBool::new(stop))
                .is_err()
        );
        assert_eq!(out, [DVec3::Y; 5]);
        assert_eq!(weights, [row; 5]);
    }
}
