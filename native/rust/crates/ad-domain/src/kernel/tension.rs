//! The panel, obstacle masks and pending coordinates stay on the host.
//! Blood requests each scan and resumes it until all evidence is consumed.
use super::{flag_bytes, invoke};
use crate::{Face, FaceId};
use glam::DVec3;

#[repr(C)]
#[derive(Default)]
pub struct Pass {
    cursor: usize,
    gain: f64,
    phase: u32,
    round: u32,
    changed: u32,
    blocked: u32,
    obstacle: usize,
    surfaces: usize,
    hits: usize,
}

blood_layout!(Pass: 56, 8, phase: 16, obstacle: 32, surfaces: 40, hits: 48, cursor: 0, gain: 8, round: 20, changed: 24, blocked: 28);

blood_api! {
    fn ad_tension_step(
        rest: &[DVec3], start: &[DVec3], seam: &[usize], faces: &[Face],
        outward: u8, obstacles: usize, obstacle: usize, existing: &[u8], crossings: &[FaceId],
        locked: &mut [u8], trial: &mut [DVec3], pass: &mut Pass,
    ) -> u32 as TensionStep;
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Discard,
    Accept,
    Continue,
    Inspect(usize),
    Resume,
}

pub struct Panel<'a> {
    pub rest: &'a [DVec3],
    pub start: &'a [DVec3],
    pub seam: &'a [usize],
    pub faces: &'a [Face],
    pub locked: Vec<u8>,
    pub pass: Pass,
    pub trial: Vec<DVec3>,
    pub outward: u8,
    pub obstacles: usize,
}

impl Panel<'_> {
    pub fn advance(&mut self, scan: Option<(usize, &[bool], &[FaceId])>) -> Option<Step> {
        let (obstacle, existing, crossings) = scan.unwrap_or((usize::MAX, &[], &[]));
        let step = TensionStep {
            rest: self.rest,
            start: self.start,
            seam: self.seam,
            faces: self.faces,
            outward: self.outward,
            obstacles: self.obstacles,
            obstacle,
            existing: flag_bytes(existing),
            crossings,
            locked: &mut self.locked,
            trial: &mut self.trial,
            pass: &mut self.pass,
        };
        match step.invoke()? {
            1 => Some(Step::Discard),
            2 => Some(Step::Accept),
            3 => Some(Step::Continue),
            4 if self.pass.obstacle < self.obstacles => Some(Step::Inspect(self.pass.obstacle)),
            5 if self.pass.obstacle == obstacle && self.pass.cursor < crossings.len() => {
                Some(Step::Resume)
            }
            _ => None,
        }
    }
}
