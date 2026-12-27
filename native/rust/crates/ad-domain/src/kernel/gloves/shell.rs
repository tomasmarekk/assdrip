//! Batch the shell skin, gauntlet registration and seam strain on the
//! pending glove. These calls retain no pointers or ownership.
use super::{Rejected, invoke};
use crate::kernel::seams;
use crate::{BoneId, Face, Influence, Skin};
use glam::{DMat3, DVec3};
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Default)]
pub struct Shell {
    pub root: DVec3,
    pub frame: DMat3,
    pub length: f64,
    pub forearm: DVec3,
    pub fingers: [f64; 4],
    pub joints: [BoneId; 13],
    pub mode: u32,
}

#[repr(C)]
#[derive(Default)]
struct GauntletPlan {
    root: DVec3,
    hand: DMat3,
    length: f64,
    centre: DVec3,
    frame: DMat3,
    scale: f64,
    rotation: [f64; 4],
    tips: DVec3,
    arch: f64,
    active: u64,
    mid: DVec3,
    size: DVec3,
    stage: usize,
    next: usize,
}

#[repr(C)]
#[derive(Default)]
struct Strain {
    pass: usize,
    cursor: usize,
    peak: f64,
    updates: usize,
}

blood_layout!(Strain: 32, 8, peak: 16, cursor: 8, updates: 24);
blood_layout!(Shell: 216, 8, mode: 212, frame: 24);
blood_layout!(GauntletPlan: 344, 8, active: 272, stage: 328);

blood_api! {
    fn ad_glove_limit(
        seated: &[DVec3], faces: &[Face], seams: &[usize], points: &[DVec3],
        shift: &mut [DVec3], changed: &mut [u8], state: &mut Strain,
    ) -> u32;
    fn ad_gauntlet_match(
        points: &[DVec3], current: &[DVec3], joints: &[DVec3], g: &mut GauntletPlan,
        rigid: &mut [DVec3], seated: &mut [DVec3],
    ) -> u32;
    fn ad_glove_shell(
        hands: &[Shell], bones: u32, points: &[DVec3], sides: &[u8], offsets: &mut [u32],
        output: &mut [Influence],
    ) -> u32;
}

impl Shell {
    /// Append one batch of influences only when every required hand is available.
    pub fn append(
        hands: &[Self; 2],
        points: &[DVec3],
        sides: &[bool],
        skin: &mut Skin,
    ) -> Result<bool, Rejected> {
        if points.len() != sides.len() || points.len() > 1024 {
            return Err(Rejected);
        }
        let bones = skin.bones;
        let mask = crate::kernel::flag_bytes(sides);
        crate::kernel::append_skin(
            skin,
            points.len(),
            8,
            |offsets, output| match ad_glove_shell(hands, bones, points, mask, offsets, output) {
                Some(1) => Some(false),
                Some(2) => Some(true),
                _ => None,
            },
        )
        .ok_or(Rejected)
    }
}

pub fn limit(
    seated: &[DVec3],
    faces: &[Face],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<(), seams::Error> {
    use seams::Error::{Cancelled, Invalid};
    if seated.len() != points.len() {
        return Err(Invalid);
    }
    if seated == points {
        return Ok(());
    }
    let links = seams::index(seated, &[], stop)?;
    let mut shift = seams::buffer(points.len())?;
    let mut changed = seams::buffer(points.len())?;
    let mut state = Strain::default();
    while !stop.load(Ordering::Relaxed) {
        let start = (state.pass, state.cursor);
        match ad_glove_limit(
            seated,
            faces,
            &links,
            points,
            &mut shift,
            &mut changed,
            &mut state,
        ) {
            Some(1) => {
                crate::kernel::check_stop(stop, Cancelled)?;
                points.copy_from_slice(&shift);
                return Ok(());
            }
            Some(2) if (state.pass, state.cursor) > start => {}
            _ => return Err(Invalid),
        }
    }
    Err(Cancelled)
}

pub struct Gauntlet {
    pub rigid: Vec<DVec3>,
    pub seated: Vec<DVec3>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GauntletError {
    PositionCount,
    Measurement,
    Seating,
    Cancelled,
}

impl Gauntlet {
    /// Resolve joints only after checking the aperture dimensions and
    /// position count. A missing joint is a non-match, not a bad mesh.
    pub fn propose(
        points: &[DVec3],
        current: &[DVec3],
        root: DVec3,
        hand: DMat3,
        length: f64,
        joints: impl FnOnce() -> Option<[DVec3; 10]>,
        stop: &AtomicBool,
    ) -> Result<Option<Self>, GauntletError> {
        use GauntletError::{Cancelled, Measurement, PositionCount, Seating};
        let mut g = GauntletPlan {
            root,
            hand,
            length,
            ..Default::default()
        };
        match ad_gauntlet_match(points, current, &[], &mut g, &mut [], &mut []) {
            Some(1) => return Ok(None),
            Some(3) if g.stage == 1 => (),
            _ => return Err(Measurement),
        }
        let n = points.len();
        if current.len() != n {
            return Err(PositionCount);
        }
        let Some(joints) = joints() else {
            return Ok(None);
        };
        crate::kernel::check_stop(stop, Cancelled)?;
        let mut rigid = seams::buffer(n).map_err(|_| Measurement)?;
        let mut seated = Vec::new();
        loop {
            crate::kernel::check_stop(stop, Cancelled)?;
            if g.stage >= 3 && seated.is_empty() {
                seated = seams::buffer(n).map_err(|_| Seating)?;
            }
            let start = (g.stage, g.next);
            let result =
                ad_gauntlet_match(points, current, &joints, &mut g, &mut rigid, &mut seated);
            match result {
                Some(1) => return Ok(None),
                Some(2) if g.stage == 4 && g.next == n => {
                    crate::kernel::check_stop(stop, Cancelled)?;
                    return Ok(Some(Self { rigid, seated }));
                }
                Some(3) if g.stage <= 4 && g.next < n && (g.stage, g.next) > start => (),
                _ => return Err(if start.0 == 4 { Seating } else { Measurement }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gauntlet_checks_dimensions_before_count_then_joints_then_cancellation() {
        let mut points = [DVec3::ZERO; 64];
        points[63] = DVec3::new(0.52, 1., 0.18);
        let stop = AtomicBool::new(true);
        let attempt = |source: &[DVec3], current: &[DVec3], missing: bool| {
            Gauntlet::propose(
                source,
                current,
                DVec3::ZERO,
                DMat3::IDENTITY,
                0.16,
                || {
                    assert_eq!(source.len(), current.len());
                    (!missing).then_some([DVec3::ZERO; 10])
                },
                &stop,
            )
            .map(|p| p.is_some())
        };
        assert_eq!(attempt(&points[..63], &[], false), Ok(false));
        assert_eq!(
            attempt(&points, &[], true),
            Err(GauntletError::PositionCount)
        );
        assert_eq!(attempt(&points, &points, true), Ok(false));
        assert_eq!(
            attempt(&points, &points, false),
            Err(GauntletError::Cancelled)
        );
        points[63].x = 0.52f64.next_up();
        assert_eq!(attempt(&points, &[], false), Ok(false));
        points[63] = DVec3::new(0.52, 1., 0.18f64.next_down());
        assert_eq!(attempt(&points, &[], false), Ok(false));
    }

    #[test]
    fn wrist_and_spreading_fingers_keep_fine_trim_continuous() {
        let hand = Shell {
            root: DVec3::ZERO,
            frame: DMat3::IDENTITY,
            length: 0.15,
            forearm: -DVec3::Y,
            fingers: [-0.35, -0.15, 0.05, 0.25],
            joints: std::array::from_fn(|i| BoneId(i as u32)),
            mode: 1,
        };
        let hands = [hand, Shell::default()];
        let pose = |p: DVec3| -> DVec3 {
            let mut skin = Skin {
                bones: 13,
                offsets: vec![0],
                influences: vec![],
            };
            assert!(Shell::append(&hands, &[p], &[false], &mut skin).unwrap());
            let row = &skin.influences;
            assert!(row.len() <= 8);
            assert!((row.iter().map(|w| w.weight).sum::<f32>() - 1.).abs() < 1e-6);
            row.iter()
                .map(|w| {
                    let wrist = DMat3::from_rotation_x(1.);
                    let knuckle = -DVec3::Y * 0.08;
                    let angle = match w.bone.0 {
                        5..=8 => -0.08,
                        9..=12 => 0.08,
                        _ => 0.,
                    };
                    let bent = DMat3::from_rotation_z(angle) * (p - knuckle) + knuckle;
                    let q = if matches!(w.bone.0, 1 | 2) {
                        p
                    } else {
                        wrist * bent
                    };
                    q * f64::from(w.weight)
                })
                .sum()
        };
        let bevel = 0.00003;
        for &p in &[
            DVec3::new(0., 0., 0.025),
            DVec3::new(-0.0225, -0.14, 0.),
            DVec3::new(0.0075, -0.14, 0.),
            DVec3::new(0.03, -0.09, 0.015),
        ] {
            for axis in DVec3::AXES {
                let span = pose(p - axis * bevel).distance(pose(p + axis * bevel));
                assert!((0.55..1.55).contains(&(span / (2. * bevel))));
            }
        }
    }

    #[test]
    fn unavailable_hand_and_invalid_input_preserve_previous_rows() {
        let mut hands: [Shell; 2] = Default::default();
        let mut skin = Skin {
            bones: 1,
            offsets: vec![0, 1],
            influences: vec![Influence {
                bone: BoneId(0),
                weight: 1.,
            }],
        };
        let original = skin.clone();
        assert!(!Shell::append(&hands, &[DVec3::ZERO], &[false], &mut skin).unwrap());
        assert_eq!(skin, original);
        hands[0].mode = 1;
        assert!(Shell::append(&hands, &[DVec3::ZERO], &[false], &mut skin).is_err());
        assert_eq!(skin, original);
        assert!(Shell::append(&hands, &[DVec3::ZERO], &[], &mut skin).is_err());
        assert_eq!(skin, original);
    }

    #[test]
    fn strain_keeps_first_seam_shift_across_batches_and_discards_failed_work() {
        use crate::VertexId;
        let mut rest = vec![DVec3::ZERO; 12_289];
        rest[1] = DVec3::X;
        rest[2] = DVec3::Y;
        let mut moved = rest.clone();
        moved[0] = DVec3::Z;
        let mut proposal = moved.clone();
        let face = Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        let mut faces = vec![face; 4097];
        let stop = AtomicBool::new(true);
        assert_eq!(
            limit(&rest, &faces, &mut proposal, &stop),
            Err(seams::Error::Cancelled)
        );
        assert_eq!(proposal, moved);
        stop.store(false, Ordering::Relaxed);
        faces[4096].vertices[1] = VertexId(u32::MAX);
        assert_eq!(
            limit(&rest, &faces, &mut proposal, &stop),
            Err(seams::Error::Invalid)
        );
        assert_eq!(proposal, moved);
        faces[4096].vertices[1] = VertexId(1);
        limit(&rest, &faces, &mut proposal, &stop).unwrap();
        assert_eq!(proposal[0], proposal[12_288]);
        assert!(proposal[0].z > 0. && proposal[0].z < 1.);
    }
}
