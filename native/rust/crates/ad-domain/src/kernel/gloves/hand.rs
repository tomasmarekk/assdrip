//! Resolve only the requested side of a skeleton. An absent optional
//! landmark is distinct from an invalid response or a kernel failure.
use super::{Rejected, Shell, digits::Rig, invoke, room::PalmRoom};
use crate::{BoneId, Skeleton};
use glam::{DMat3, DVec3};

#[repr(C)]
#[derive(Default)]
pub struct HandFrame {
    pub root: DVec3,
    pub frame: DMat3,
    pub length: f64,
    pub proper: DMat3,
    pub seat: DMat3,
    pub hand: BoneId,
    fingers: u16,
    cuff: u16,
    joints: [DVec3; 15],
    gauntlet: [DVec3; 10],
    pub digits: Rig,
    pub shell: Shell,
    pub room: PalmRoom,
}

blood_layout!(HandFrame: 2088, 8, proper: 104, seat: 176, fingers: 252, joints: 256, gauntlet: 616, digits: 856, shell: 1720, room: 1936);

blood_api! {
    fn ad_glove_hand(
        ids: &[u32], pose: &[DVec3], left: u32, matched: u32, h: &mut HandFrame,
    ) -> u32;
}

impl HandFrame {
    /// Use the full hinge only for a matched row. Missing distal joints
    /// may still produce a frame for the shell, palm or long cuff.
    pub fn read(rig: &Skeleton, left: bool, matched: bool) -> Result<Option<Self>, Rejected> {
        const NAMES: [&str; 19] = [
            "hand",
            "lowerarm",
            "lowerarm_twist_01",
            "lowerarm_twist_02",
            "pinky_01",
            "pinky_02",
            "pinky_03",
            "ring_01",
            "ring_02",
            "ring_03",
            "middle_01",
            "middle_02",
            "middle_03",
            "index_01",
            "index_02",
            "index_03",
            "thumb_01",
            "thumb_02",
            "thumb_03",
        ];
        let mut ids = [u32::MAX; 19];
        let mut pose = [DVec3::ZERO; 19];
        let side = if left { "l" } else { "r" };
        // Preserve the first ASCII-insensitive match, even on duplicate names.
        for (i, b) in rig.0.iter().enumerate() {
            if let Some((name, suffix)) = b.name.rsplit_once('_')
                && suffix.eq_ignore_ascii_case(side)
                && let Some(j) = NAMES.iter().position(|key| key.eq_ignore_ascii_case(name))
                && ids[j] == u32::MAX
            {
                ids[j] = u32::try_from(i).map_err(|_| Rejected)?;
                pose[j] = b.bind.w_axis.truncate();
            }
        }
        let mut h = Self::default();
        let status = ad_glove_hand(&ids, &pose, left.into(), matched.into(), &mut h);
        let Some(h) = super::detection(status, h)? else {
            return Ok(None);
        };
        let valid = |id: &BoneId| (id.0 as usize) < rig.0.len();
        if !matches!(h.fingers, 0 | 12 | 15)
            || h.cuff > 1
            || h.hand.0 != ids[0]
            || !valid(&h.hand)
            || !(h.length.is_finite() && h.length > 0.)
            || !h.frame.is_finite()
            || !h.proper.is_finite()
            || !h.seat.is_finite()
            || (h.digits.length != 0.
                && (h.digits.length != h.length || !h.digits.bones.iter().all(valid)))
            || (h.shell.mode != 0
                && (h.shell.mode != 1 + u32::from(matched) || !h.shell.joints.iter().all(valid)))
            || (h.room.length != 0. && h.room.length != h.length)
        {
            return Err(Rejected);
        }
        Ok(Some(h))
    }

    pub fn fingers(&self) -> Option<[DVec3; 12]> {
        (self.fingers >= 12).then(|| *self.joints.first_chunk().unwrap())
    }

    pub fn spread(&self) -> Option<&[DVec3; 15]> {
        (self.fingers == 15).then_some(&self.joints)
    }

    pub fn gauntlet(&self) -> Option<[DVec3; 10]> {
        (self.cuff == 1).then_some(self.gauntlet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bone;
    use glam::DMat4;

    fn skeleton() -> Skeleton {
        let mut bones = vec![];
        let mut add = |name: &str, position| {
            let bind = DMat4::from_translation(position);
            bones.push(Bone {
                name: format!("{name}_L"),
                parent: None,
                bind,
                inverse_bind: bind.inverse(),
            });
        };
        add("HAND", DVec3::ZERO);
        add("lowerarm", DVec3::Y);
        for (i, key) in ["pinky", "ring", "middle", "index", "thumb"]
            .iter()
            .enumerate()
        {
            for j in 1..=3 {
                add(
                    &format!("{key}_0{j}"),
                    DVec3::new(i as f64 * 0.1 - 0.2, -(j as f64) / 3., 0.),
                );
            }
        }
        add("hand", DVec3::splat(22.));
        Skeleton(bones)
    }

    #[test]
    fn each_fit_requires_only_its_own_landmarks() {
        let rig = skeleton();
        let hand = HandFrame::read(&rig, true, true).unwrap().unwrap();
        assert_eq!(hand.hand, BoneId(0));
        assert_eq!(hand.root, DVec3::ZERO);
        assert_eq!(hand.shell.mode, 2);
        assert_eq!(hand.shell.forearm, -DVec3::Y);
        assert_eq!(hand.digits.forearm, DVec3::Y);
        assert_eq!(
            &hand.digits.bones[..4],
            &[BoneId(0), BoneId(1), BoneId(1), BoneId(14)]
        );
        assert_eq!(
            &hand.shell.joints[..7],
            &[
                BoneId(0),
                BoneId(1),
                BoneId(1),
                BoneId(14),
                BoneId(15),
                BoneId(2),
                BoneId(3)
            ]
        );
        assert!(HandFrame::read(&rig, false, false).unwrap().is_none());
        for omitted in [
            "thumb_03",
            "thumb_01",
            "index_03",
            "ring_01",
            "lowerarm",
            "middle_03",
            "index_01",
            "pinky_01",
        ] {
            let mut partial = rig.clone();
            partial.0.retain(|b| b.name != format!("{omitted}_L"));
            let hand = HandFrame::read(&partial, true, false).unwrap();
            if matches!(omitted, "middle_03" | "index_01" | "pinky_01") {
                assert!(hand.is_none());
                continue;
            }
            let h = hand.unwrap();
            assert_eq!(h.digits.length, 0.);
            assert_eq!(
                h.shell.mode == 1,
                matches!(omitted, "thumb_03" | "index_03")
            );
            assert_eq!(h.room.length > 0., omitted != "lowerarm");
            assert_eq!(
                h.fingers().is_some(),
                !matches!(omitted, "ring_01" | "index_03")
            );
            assert_eq!(h.spread().is_some(), omitted == "lowerarm");
            assert_eq!(
                h.gauntlet().is_some(),
                !matches!(omitted, "lowerarm" | "index_03")
            );
        }
    }

    #[test]
    fn degenerate_frame_and_malformed_requests_have_distinct_status() {
        for p in [DVec3::ZERO, DVec3::NAN, DVec3::INFINITY] {
            let mut rig = skeleton();
            rig.0[10].bind = DMat4::from_translation(p);
            assert!(HandFrame::read(&rig, true, false).unwrap().is_none());
        }
        let mut hand = HandFrame::default();
        let pose = [DVec3::ZERO; 19];
        let ids = [u32::MAX; 19];
        assert_eq!(ad_glove_hand(&ids, &pose, 0, 0, &mut hand), Some(1));
        assert_eq!(ad_glove_hand(&ids, &pose[..18], 0, 0, &mut hand), Some(0));
        assert_eq!(ad_glove_hand(&ids[..18], &pose, 0, 0, &mut hand), Some(0));
        assert_eq!(ad_glove_hand(&ids, &pose, 2, 0, &mut hand), Some(0));
        assert_eq!(ad_glove_hand(&ids, &pose, 1, 2, &mut hand), Some(0));
    }
}
