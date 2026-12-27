//! Blood selects the named joints and resolves the basis. One call maps
//! the whole accessory in a private buffer that the caller can discard.
use super::invoke;
use crate::kernel::straps::PackFrame;
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

pub const SHOE: u32 = 1;
pub const TIE: u32 = 6;
pub const HAND: u32 = 7;

/// Studio chooses the input. Blood selects the registration, correction,
/// weight transfer and pressure settings, then orients each actual piece.
#[repr(C)]
#[derive(Default)]
pub struct Plan {
    pub basis: DMat3,
    pub shape: u32,
    pub kind: u8,
    pub turns: u8,
    pub keep: u8,
    pub under: u8,
    pub mount: u8,
    pub layout: u8,
    pub contact: u8,
    pub transfer: u8,
    pub head: u8,
    pub separate: u8,
    pub collar: u8,
    pub outward: u8,
    pub evidence: u8,
    pub direction: u8,
    pub shaft: u8,
    pub invalid_mount: u8,
    pub peer: u8,
    pub shell: u8,
    pub shell_only: u8,
    pub badge: [u8; 12],
    pub hands: u8,
    pub radius: f64,
    pub limit: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct AccessoryResult {
    pub crossings: usize,
    pub mirrored: u8,
    pub articulated: u8,
    pub shell: u8,
    pub opposite: u8,
    pub rigid: u8,
}

#[derive(Debug)]
pub enum Failure {
    Invalid,
    Cancelled,
    Joint(String),
    Direction,
    Harness,
    Single,
    Heading,
    Headwear,
    Geometry,
    PackDimensions,
    Foot,
    Attachment,
    Temples,
    Hand,
}

#[repr(C)]
#[derive(Default)]
pub struct Pose {
    pub turn: DMat3,
    pub center: DVec3,
    pub joint: DVec3,
    pub anchor: DVec3,
    pub height: f64,
    pub top: f64,
    pub waist: f64,
    pub shape: u32,
    pub keep: bool,
    pub turns: u8,
    pub shaft: bool,
    pub collar: u8,
}

const _: () = {
    assert!(size_of::<DVec3>() == 24 && size_of::<DMat3>() == 72);
    assert!(size_of::<Pose>() == 176 && align_of::<Pose>() == 8);
    assert!(std::mem::offset_of!(Pose, height) == 144);
    assert!(std::mem::offset_of!(Pose, shape) == 168);
    assert!(std::mem::offset_of!(Pose, collar) == 175);
};

blood_layout!(Plan: 128, 8, shape: 72, invalid_mount: 91, peer: 92, shell_only: 94, badge: 95, hands: 107, radius: 112, limit: 120);
blood_layout!(AccessoryResult: 16, 8, mirrored: 8, rigid: 12);

blood_api! {
    fn ad_accessory_plan(
        plan: &mut Plan, points: &[DVec3], mid: &DVec3, size: &DVec3,
        result: &AccessoryResult, text: &mut [u8],
    ) -> u32;
    fn ad_accessory_align(
        plan: &mut Plan, names: &[u8], ends: &[u32], origins: &[DVec3],
        body: &[DVec3], points: &mut [DVec3], pack: &mut PackFrame, issue: &mut [u8], stop: &AtomicBool,
    ) -> u32 as AlignCall;
    fn ad_accessory_place(
        pose: &Pose, body: &[DVec3], points: &mut [DVec3],
        prior: &[u32], reverse: &mut [u32],
    ) -> u32;
}

impl Plan {
    pub const BACKPACK: u8 = 8;
    pub const HOOD: u8 = 1;
    pub const PACK: u8 = 2;
    pub const SHOES: u8 = 3;
    pub const HANDS: u8 = 4;
    pub const ARTICULATE: u8 = 5;

    pub const BOTH_HANDS: u8 = 1;
    pub const LEFT_HAND: u8 = 2;
    pub const RIGHT_HAND: u8 = 3;

    pub const CLEAR: u8 = 1;
    pub const DRAPE: u8 = 2;
    pub const SETTLE: u8 = 3;
    pub const SHELL: u8 = 4;
    pub const REFINE: u8 = 5;

    pub const SLEEVES: u8 = 1;
    pub const ISLANDS: u8 = 2;

    pub fn measure(mut self, points: &[DVec3], mid: DVec3, size: DVec3) -> Result<Self, Failure> {
        let reply = ad_accessory_plan(
            &mut self,
            points,
            &mid,
            &size,
            &AccessoryResult::default(),
            &mut [],
        );
        self.checked(reply)
    }

    /// The candidate and every named attachment stay private until the
    /// entire piece passes placement, including any optional boot shaft.
    /// Only a folded backpack needs another pass, once its island IDs exist.
    pub fn align(
        mut self,
        rig: &crate::Skeleton,
        body: &[DVec3],
        source: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<(Vec<DVec3>, PackFrame), Failure> {
        let harness = self.kind == Self::BACKPACK;
        if !harness {
            super::super::check_stop(stop, Failure::Cancelled)?;
        }
        let mut pack = PackFrame::default();
        let palette = super::Palette::pack(rig).ok_or(Failure::Invalid)?;
        let mut points = super::super::reserved(source.len()).map_err(|_| Failure::Invalid)?;
        points.extend_from_slice(source);
        let mut issue = [0; 96];
        let reply = AlignCall {
            plan: &mut self,
            names: &palette.names,
            ends: &palette.ends,
            origins: &palette.origins,
            body,
            points: &mut points,
            pack: &mut pack,
            issue: &mut issue,
            stop,
        }
        .invoke();
        if reply == Some(13) {
            let name = super::super::label(&issue)
                .filter(|s| !s.is_empty())
                .ok_or(Failure::Invalid)?;
            return Err(Failure::Joint(name.to_owned()));
        }
        self.checked(reply)?;
        if harness && !pack.valid() {
            return Err(Failure::Geometry);
        }
        Ok((points, pack))
    }

    fn checked(self, reply: Option<u32>) -> Result<Self, Failure> {
        match reply {
            Some(1) => (),
            Some(2) => return Err(Failure::Direction),
            Some(3) => return Err(Failure::Harness),
            Some(4) => return Err(Failure::Single),
            Some(5) => return Err(Failure::Heading),
            Some(6 | 14) => return Err(Failure::Geometry),
            Some(7) => return Err(Failure::Headwear),
            Some(8) => return Err(Failure::Foot),
            Some(9) => return Err(Failure::Attachment),
            Some(10) => return Err(Failure::Temples),
            Some(11) => return Err(Failure::PackDimensions),
            Some(12) => return Err(Failure::Cancelled),
            _ => return Err(Failure::Invalid),
        }
        if self.evidence > 4
            || self.evidence != 0
                && (!self.basis.is_finite() || (self.basis.determinant() - 1.).abs() > 1e-8)
        {
            return Err(Failure::Heading);
        }
        if self.shell > 2
            || self.shell != 0 && (!self.basis.is_finite() || self.basis.determinant() != 1.)
        {
            return Err(Failure::Geometry);
        }
        if !self.basis.is_finite()
            || self.direction > 3
            || self.layout > 5
            || self.contact > 5
            || self.transfer > 3
            || self.hands > Self::RIGHT_HAND
            || self.limit > 8
            || !self.radius.is_finite()
            || self.radius < 0.
            || self.shape > 6
        {
            return Err(Failure::Invalid);
        }
        Ok(self)
    }

    pub fn notice(&mut self, result: AccessoryResult) -> Option<String> {
        let mut text = [0; 256];
        if ad_accessory_plan(self, &[], &DVec3::ZERO, &DVec3::ZERO, &result, &mut text)? != 1 {
            return None;
        }
        Some(crate::kernel::label(&text)?.to_owned())
    }
    pub fn badge(&self) -> Option<&str> {
        crate::kernel::label(&self.badge)
    }
}

impl Pose {
    pub fn mirror(
        joint: DVec3,
        anchor: DVec3,
        points: &mut [DVec3],
        prior: &[u32],
        faces: usize,
    ) -> Option<Vec<u32>> {
        let pose = Self {
            joint,
            anchor,
            shape: 8,
            ..Default::default()
        };
        let mut reverse = crate::kernel::filled(faces, 0)?;
        let n =
            ad_accessory_place(&pose, &[], points, prior, &mut reverse)?.checked_sub(1)? as usize;
        if n != faces.checked_sub(prior.len())? {
            return None;
        }
        reverse.truncate(n);
        Some(reverse)
    }

    /// Discard the candidate on error. Collar mode 2 adjusts only the knot
    /// after the independent band solver has already fitted the tie.
    pub fn apply(&self, body: &[DVec3], points: &mut [DVec3]) -> Result<(), Failure> {
        // SAFETY: glam stores consecutive columns. The frame uses a u32
        // discriminant and one-byte flags. Only the disjoint output can be
        // modified and all three borrows remain live through the synchronous call.
        match ad_accessory_place(self, body, points, &[], &mut []) {
            Some(1) => Ok(()),
            Some(2) => Err(Failure::Foot),
            Some(3) => Err(Failure::Attachment),
            Some(4) => Err(Failure::Temples),
            Some(5) => Err(Failure::Hand),
            Some(6) => Err(Failure::Direction),
            _ => Err(Failure::Invalid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bone, Skeleton};

    #[test]
    fn backpack_checks_dimensions_then_stop_then_direction_then_joints() {
        let mesh = [DVec3::ZERO, DVec3::Y];
        let align = |points: &[DVec3], turns, cancelled, rig: &Skeleton| {
            Plan {
                kind: Plan::BACKPACK,
                turns,
                ..Default::default()
            }
            .align(rig, &mesh, points, &AtomicBool::new(cancelled))
        };
        let mut rig = Skeleton(Vec::new());
        assert!(matches!(
            align(&[], 8, true, &rig),
            Err(Failure::PackDimensions)
        ));
        assert!(matches!(
            align(&mesh, 8, true, &rig),
            Err(Failure::Cancelled)
        ));
        assert!(matches!(
            align(&mesh, 8, false, &rig),
            Err(Failure::Direction)
        ));
        assert!(
            matches!(align(&mesh,0,false,&rig),Err(Failure::Joint(name)) if name.contains("spine_05"))
        );
        rig.0.push(Bone {
            name: "SpINe_05".into(),
            parent: None,
            bind: glam::DMat4::IDENTITY,
            inverse_bind: glam::DMat4::IDENTITY,
        });
        assert!(
            matches!(align(&mesh,0,false,&rig),Err(Failure::Joint(name)) if name.contains("neck_01"))
        );
        assert!(matches!(
            align(&[DVec3::ZERO, DVec3::Y, DVec3::NAN], 8, false, &rig),
            Err(Failure::Geometry)
        ));
    }
}
