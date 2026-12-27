//! Candidate registration. Every measurement is local to one pending fit.
//! Rust owns the reusable BVH and scratch memory. Blood chooses each trial.
use super::{invoke, nearest::Index, pattern::Fault};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
struct DrapeMeasure {
    squared: f64,
    farthest: f64,
    inside: usize,
    count: usize,
    face: usize,
    used: usize,
    stretch: f64,
    rms: f64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Drape {
    pub stretch: f64,
    pub rms: f64,
    pub farthest: f64,
    pub inside: usize,
    pub crossings: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct QualityCheck {
    page: DrapeMeasure,
    pub current: Drape,
    pub trial: Drape,
    round: u32,
    keep: u32,
}

impl QualityCheck {
    pub fn accepted(&self) -> bool {
        self.keep == 1
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Plan {
    pub current: Drape,
    faces: usize,
    stage: u32,
    sleeves: u32,
    raised: u32,
    pub vest: u32,
    pub unsupported: u32,
    close: u32,
    keep: u32,
    pub recount: u8,
    pub precise: u8,
    comparison: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Request {
    ProbeVest,
    Chest(bool),
    Recover,
    Support,
    Extended,
    Remeasure,
    Vest,
    Shoulders(bool),
    Cuffs,
    Done,
}

#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Trial {
    Registration = 0,
    Gown = 1,
    Cuffs = 2,
    Collar = 3,
    Sole = 4,
    Sleeves = 5,
    Shoulders = 6,
}

blood_layout!(DrapeMeasure: 64, 8, face: 32);
blood_layout!(QualityCheck: 152, 8, current: 64, trial: 104, round: 144, keep: 148);
blood_layout!(Drape: 40, 8, rms: 8, farthest: 16, inside: 24, crossings: 32);
blood_layout!(Plan: 80, 8, keep: 72, faces: 40, recount: 76, precise: 77, comparison: 78);

blood_api! {
    fn ad_quality_plan(
        plan: &mut Plan, candidate: &[Drape],
    ) -> u32;
    fn ad_quality_measure(
        points: &Index, original: &[DVec3], cloth: &[Face], placed: &[DVec3], prior: &[DVec3],
        rule: u32, ratios: &mut [f64], check: &mut QualityCheck,
    ) -> u32 as QualityMeasureCall;
}

pub enum MeasureError {
    Stretch,
    Coverage,
    Cancelled,
    Surface,
}

pub fn measure(
    skin: Index<'_>,
    mesh: &Mesh,
    points: &[DVec3],
    prior: &[DVec3],
    rule: Trial,
    stop: &AtomicBool,
) -> Result<QualityCheck, MeasureError> {
    use MeasureError::*;
    crate::kernel::check_stop(stop, Cancelled)?;
    let mut state = QualityCheck::default();
    let mut ratios =
        super::allocate(mesh.faces.len().checked_mul(3).ok_or(Stretch)?).ok_or(Stretch)?;
    loop {
        crate::kernel::check_stop(stop, Cancelled)?;
        let previous = (state.round, state.page.face, state.page.count);
        match (QualityMeasureCall {
            points: &skin,
            original: &mesh.positions,
            cloth: &mesh.faces,
            placed: points,
            prior,
            rule: rule as u32,
            ratios: &mut ratios,
            check: &mut state,
        })
        .invoke()
        {
            Some(1) if state.round == 2 && state.keep <= 1 => return Ok(state),
            Some(2)
                if state.round <= 1
                    && (state.round, state.page.face, state.page.count) > previous => {}
            Some(3) => return Err(Stretch),
            Some(4) => return Err(Coverage),
            _ => return Err(Surface),
        }
    }
}

impl Plan {
    pub fn new(current: Drape, faces: usize, sleeves: bool, raised: bool) -> Self {
        Self {
            current,
            faces,
            sleeves: sleeves.into(),
            raised: raised.into(),
            ..Self::default()
        }
    }

    pub fn advance(&mut self, candidate: Option<Drape>) -> Result<Request, Fault> {
        use Request::*;
        let q = candidate.as_slice();
        // SAFETY: the initialized plan owns its current score. The optional
        // candidate is a separate immutable C record and never retained.
        if ad_quality_plan(self, q) != Some(1) || self.recount > 1 || self.precise > self.recount {
            return Err(Fault::Kernel);
        }
        Ok(match self.stage {
            1 => ProbeVest,
            2 => Chest(self.close != 0),
            3 => Recover,
            4 => Support,
            5 => Extended,
            6 => Remeasure,
            7 => Vest,
            8 => Shoulders(self.close != 0),
            9 => Cuffs,
            10 => Done,
            _ => return Err(Fault::Kernel),
        })
    }

    pub fn accepted(&self) -> bool {
        self.keep != 0
    }
}

pub fn accepts(rule: Trial, old: Drape, trial: Drape) -> bool {
    let mut plan = Plan {
        current: old,
        comparison: 1 + rule as u8,
        ..Default::default()
    };
    match plan.advance(Some(trial)) {
        Ok(Request::Done) => plan.accepted(),
        _ => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "Cannot compare drapes, preserving original fit"
            );
            false
        }
    }
}
