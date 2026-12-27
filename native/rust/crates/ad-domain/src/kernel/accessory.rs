//! Blood resolves both anchors and writes the final ordered sparse rows.
//! Only capacity growth requires returning to the buffer owner.
pub mod placement;

use super::invoke;
use crate::{BoneId, Influence, Skin};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
pub struct Joint {
    id: u64,
    position: DVec3,
}

impl Default for Joint {
    fn default() -> Self {
        Self {
            id: u64::MAX,
            position: DVec3::ZERO,
        }
    }
}

impl From<(BoneId, DVec3)> for Joint {
    fn from((id, position): (BoneId, DVec3)) -> Self {
        Self {
            id: id.0.into(),
            position,
        }
    }
}

blood_layout!(Joint: 32, 8, position: 8);

#[repr(C)]
struct SkinPalette {
    bones: u32,
    first: u32,
    kind: u8,
    supplied: u8,
    width: u8,
    issue: [u8; 96],
}

blood_layout!(SkinPalette: 108, 4, first: 4, kind: 8, supplied: 9, width: 10, issue: 11);

blood_api! {
    fn ad_accessory_skin(
        plan: &mut SkinPalette, names: &[u8], ends: &[u32], origins: &[DVec3],
        points: &[DVec3], sides: &[u8], anchors: &[u32], offsets: &mut [u32],
        output: &mut [Influence], stop: &AtomicBool,
    ) -> u32 as BindCall;
}

#[derive(Default)]
pub(super) struct Palette {
    pub(super) names: Vec<u8>,
    pub(super) ends: Vec<u32>,
    pub(super) origins: Vec<DVec3>,
}

impl Palette {
    pub(super) fn pack(rig: &crate::Skeleton) -> Option<Self> {
        let (names, ends) = super::paths::assets::pack(rig.0.iter().map(|b| &b.name))?;
        let mut origins = super::reserved(rig.0.len()).ok()?;
        origins.extend(rig.0.iter().map(|b| b.bind.w_axis.truncate()));
        Some(Self {
            names,
            ends,
            origins,
        })
    }
}

const FAILED: &str = "Could not bind the accessory to the skeleton.";

pub fn bind(
    rig: &crate::Skeleton,
    kind: u8,
    points: &[DVec3],
    sides: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<Option<Skin>, String> {
    let bones = u32::try_from(rig.0.len()).map_err(|_| FAILED)?;
    let palette = Palette::pack(rig).ok_or(FAILED)?;
    let mut plan = SkinPalette::new(bones, kind, sides.is_some());
    let result = plan.write(
        &palette,
        points.len(),
        points,
        sides.unwrap_or_default(),
        &[],
        stop,
    );
    if plan.issue[0] != 0 {
        return Err(super::label(&plan.issue)
            .filter(|s| !s.is_empty())
            .unwrap_or(FAILED)
            .to_owned());
    }
    Ok(result)
}

/// A rigid mount defers geometry checks until the basis refresh.
pub fn rigid(bones: u32, vertices: usize, anchors: &[u32], sides: &[bool]) -> Option<Skin> {
    if anchors.is_empty() || vertices > 5_000_000 {
        return None;
    }
    SkinPalette::new(bones, 0, false).write(
        &Palette::default(),
        vertices,
        &[],
        sides,
        anchors,
        &AtomicBool::new(false),
    )
}

impl SkinPalette {
    fn new(bones: u32, kind: u8, supplied: bool) -> Self {
        Self {
            bones,
            kind,
            supplied: supplied.into(),
            first: 0,
            width: 0,
            issue: [0; 96],
        }
    }

    fn write(
        &mut self,
        palette: &Palette,
        count: usize,
        points: &[DVec3],
        sides: &[bool],
        anchors: &[u32],
        stop: &AtomicBool,
    ) -> Option<Skin> {
        let mut offsets = Vec::new();
        let mut influences = Vec::new();
        // On stopped or oversized requests, resolve any missing joints first
        // without reserving the garment. A rigid pair may still need storage.
        let mut capacity = if count <= 5_000_000 && !stop.load(Ordering::Relaxed) {
            count
        } else {
            0
        };
        let empty = Influence {
            bone: BoneId(0),
            weight: 0.,
        };
        loop {
            if capacity != 0 || count == 0 {
                super::resize_buffer(&mut offsets, count + 1).ok()?;
                influences
                    .try_reserve_exact(capacity - influences.len())
                    .ok()?;
                influences.resize(capacity, empty);
            }
            let status = BindCall {
                plan: self,
                names: &palette.names,
                ends: &palette.ends,
                origins: &palette.origins,
                points,
                sides: super::flag_bytes(sides),
                anchors,
                offsets: &mut offsets,
                output: &mut influences,
                stop,
            }
            .invoke()?;
            if !matches!(self.width, 1 | 2 | 4) || count > 5_000_000 {
                return None;
            }
            let width = u32::from(self.width);
            match status {
                1 if offsets.first() == Some(&0)
                    && offsets
                        .windows(2)
                        .all(|p| p[1] > p[0] && p[1] - p[0] <= width)
                    && offsets[count] as usize <= capacity =>
                {
                    influences.truncate(offsets[count] as usize);
                    return Some(Skin {
                        bones: self.bones,
                        offsets,
                        influences,
                    });
                }
                2 if (self.first as usize) < count && capacity < count * width as usize => {
                    capacity = (capacity * 2).max(count).min(count * width as usize);
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bone, Skeleton};

    fn rig(names: &[&str]) -> Skeleton {
        Skeleton(
            names
                .iter()
                .map(|name| Bone {
                    name: (*name).into(),
                    parent: None,
                    bind: glam::DMat4::IDENTITY,
                    inverse_bind: glam::DMat4::IDENTITY,
                })
                .collect(),
        )
    }

    #[test]
    fn rejects_bad_joint_or_mask_and_cancellation_drops_the_trial() {
        let p = vec![DVec3::ZERO; 4097];
        let stop = AtomicBool::new(false);
        let belt = rig(&["spine_01"]);
        assert!(
            bind(&belt, 6, &p, None, &AtomicBool::new(true))
                .unwrap()
                .is_none()
        );
        assert!(rigid(1, p.len(), &[1], &[]).is_none());
        let pair = rig(&["foot_l", "ball_l", "foot_r", "ball_r"]);
        assert!(bind(&pair, 2, &p, Some(&[true]), &stop).unwrap().is_none());
        let mut points = p;
        points[4096].y = f64::NAN;
        assert!(bind(&belt, 6, &points, None, &stop).unwrap().is_none());
    }

    #[test]
    fn paired_gloves_ignore_positions_and_stop_but_not_invalid_masks() {
        let hands = rig(&["hand_r", "Hand_L"]);
        let p = [DVec3::NAN, DVec3::ZERO];
        let stop = AtomicBool::new(true);
        assert_eq!(
            bind(&hands, 3, &p, Some(&[true, false]), &stop).unwrap(),
            rigid(2, 2, &[1, 0], &[true, false])
        );
        assert_eq!(
            bind(&hands, 3, &p, Some(&[true]), &stop).unwrap_err(),
            FAILED
        );
        assert_eq!(
            bind(&hands, 3, &p, None, &stop).unwrap_err(),
            "Choose the hand for each glove."
        );
        assert_eq!(
            bind(&rig(&[]), 3, &p, Some(&[]), &stop).unwrap_err(),
            "This rig has no hand_l joint. Choose manual fitting."
        );
        assert!(
            bind(&hands, 3, &[], Some(&[]), &stop)
                .unwrap()
                .unwrap()
                .influences
                .is_empty()
        );
    }

    #[test]
    fn dense_shoes_resume_without_repeating_or_splitting_rows() {
        let mut feet = rig(&[
            "foot_l", "ball_l", "calf_l", "thigh_l", "foot_r", "ball_r", "calf_r", "thigh_r",
        ]);
        for group in feet.0.chunks_exact_mut(4) {
            group[1].bind.w_axis.z = 0.125;
            group[2].bind.w_axis.y = 0.4;
            group[3].bind.w_axis.y = 0.8;
        }
        let stop = AtomicBool::new(false);
        let row = DVec3::new(0., 0.055, 0.12);
        let p = vec![row; 8197];
        let sides: Vec<_> = (0..p.len()).map(|i| i % 2 == 0).collect();
        let skin = bind(&feet, 2, &p, Some(&sides), &stop).unwrap().unwrap();
        assert_eq!(skin.offsets.len(), p.len() + 1);
        assert_eq!(skin.influences.len(), p.len() * 3);
        for (i, w) in skin.influences.chunks_exact(3).enumerate() {
            assert_eq!(skin.offsets[i] as usize, i * 3);
            let first = if sides[i] { 0 } else { 4 };
            assert_eq!(
                [w[0].bone.0, w[1].bone.0, w[2].bone.0],
                [first, first + 1, first + 2]
            );
            assert_eq!(w[0].weight + w[1].weight + w[2].weight, 1.);
        }
        let mut bad = p;
        bad[8196] = DVec3::NAN;
        assert_eq!(bind(&feet, 2, &bad, Some(&sides), &stop), Ok(None));
    }
}
