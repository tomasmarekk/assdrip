//! A projected handle and its pointer transaction share one decision.
use super::{invoke, layout::Placement, topology::KernelError};
use crate::Face;
use glam::{DMat4, DQuat, DVec3};

#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Mode {
    #[default]
    Select,
    Move,
    Rotate,
    Scale,
}

impl Mode {
    pub fn path_len(self) -> usize {
        if self == Self::Rotate { 81 } else { 3 }
    }
}

#[repr(C)]
#[derive(Default)]
pub struct HandleView {
    pub matrix: [f32; 16],
    pub mid: [f32; 2],
    pub size: [f32; 2],
    pub cursor: [f32; 2],
    pub mode: Mode,
    pub position: [f32; 2],
    pub local: u8,
    pub hover: u8,
    pub preview: u8,
    pub alt: u8,
    pub started: u8,
    pub down: u8,
    pub present: u8,
    pub blocked: u8,
    pub escape: u8,
    pub unfocused: u8,
}

type Pixel = [f32; 2];

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Drag {
    inverse: DMat4,
    parent: DQuat,
    pub center: DVec3,
    pub anchor: DVec3,
    pub axes: [DVec3; 3],
    part: u64,
    pub original: Placement,
}

#[repr(C)]
#[derive(Default)]
pub struct Gesture {
    pub target: Drag,
    pub axis: DVec3,
    pub start: Pixel,
    pub rate: Pixel,
    pub mode: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct HandleResult {
    pub next: Placement,
    pub amount: f64,
    pub position: Pixel,
    pub origin: Pixel,
    pub visible: u32,
    pub draw: u8,
    pub begin: u8,
}

blood_enum! {
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Action(u32) {
        Idle => 1, Hover => 2, Restart => 3, Restore => 4, Stage => 5, Commit => 6,
        Failed => 7, Cancel => 8, Select => 9,
    }
}

blood_layout!(HandleView: 112, 4, mode: 88, local: 100, blocked: 107, unfocused: 109);
blood_layout!(Pixel: 8, 4);
blood_layout!(HandleResult: 112, 8, visible: 104);
blood_layout!(Gesture: 416, 8, mode: 408, axis: 368, start: 392, rate: 400);
blood_layout!(Drag: 368, 8, center: 160, axes: 208, original: 288);

blood_api! {
    fn ad_gizmo_handles(
        view: &HandleView, global: &[Placement], panel: &[Placement], points: &[DVec3],
        faces: &[Face], target: &mut Drag, press: &mut Gesture, paths: &mut [Pixel], result: &mut HandleResult,
    ) -> u32 as HandleCall;
}

/// The visible frame follows the current mesh. The press keeps its own
/// original transform while the displayed panel moves.
#[derive(Default)]
pub struct Target<'a> {
    pub world: Option<Placement>,
    pub panel: Option<Placement>,
    pub points: &'a [DVec3],
    pub faces: &'a [Face],
    pub frame: Drag,
}

impl Target<'_> {
    pub fn interact(
        &mut self,
        view: &HandleView,
        press: &mut Gesture,
        paths: &mut [Pixel],
    ) -> Result<(Action, HandleResult), KernelError> {
        let mut frame = HandleResult::default();
        let reply = HandleCall {
            view,
            global: self.world.as_slice(),
            panel: self.panel.as_slice(),
            points: self.points,
            faces: self.faces,
            target: &mut self.frame,
            press,
            paths,
            result: &mut frame,
        }
        .invoke();
        let action = match reply {
            Some(0) => return Err(KernelError::Rejected),
            Some(code) => Action::decode(code).ok_or(KernelError::MalformedOutput)?,
            None => return Err(KernelError::RuntimeFailure),
        };
        let t = &self.frame;
        if (self.world.is_some()
            && (frame.draw != 0 || frame.begin != 0)
            && t.part != u64::from(self.panel.is_some()))
            || !t.center.is_finite()
            || !t.anchor.is_finite()
            || !t.inverse.is_finite()
            || !t.parent.is_finite()
            || !t.axes.iter().all(|v| v.is_finite())
            || frame.visible > 7
            || frame.draw > 1
            || frame.begin > 1
            || press.mode > 3
            || !frame.amount.is_finite()
            || action != Action::Failed && !press.rate.iter().all(|n| n.is_finite())
        {
            return Err(KernelError::MalformedOutput);
        }
        Ok((action, frame))
    }
}
