//! The host owns the garment buffers and the self-contact index. Blood
//! drives sampling, displacement, backtracking and acceptance.
pub mod selection;
use super::{allocate, filled, invoke, nearest::Index, solver::Solver};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Row {
    displacement: DVec3,
    deficit: f64,
    state: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct Summary {
    pub unknown: usize,
    pub unresolved: usize,
    pub locked: usize,
    pub worst_mm: f64,
    pub worst_vertex: usize,
    next: usize,
}

#[repr(C)]
#[derive(Default)]
struct FitProgress {
    steps: u32,
    stalled: u32,
    attempt: u32,
}

#[repr(C)]
#[derive(Default)]
struct FitPlan {
    totals: Summary,
    progress: FitProgress,
    stage: u32,
    gap: f64,
    hold: f64,
    contact: f64,
    ssor_axes: usize,
}

blood_layout!(FitPlan: 96, 8, progress: 48, stage: 60, gap: 64, hold: 72, contact: 80, ssor_axes: 88);
blood_layout!(FitProgress: 12, 4, attempt: 8, stalled: 4);
blood_layout!(Summary: 48, 8, next: 40, unresolved: 8);
blood_layout!(Row: 40, 8, deficit: 24, state: 32);

blood_api! {
    fn ad_fit_start(
        skin: &Index, original: &[DVec3], locked: &[u8], gap: f64, retention: u32, smoothing: u32,
        rows: &mut [Row], plan: &mut FitPlan, stop: &AtomicBool,
    ) -> u32 as FitStart;
    fn ad_fit_run(
        skin: &Index, original: &[DVec3], garment: &[Face], locked: &[u8], points: &[DVec3],
        rows: &[Row], offsets: &[u64], cols: &[u64], system: &mut [f64], x: &mut [f64],
        rp: &mut [f64], z: &mut [f64], delta: &mut [DVec3], fraction: &mut [f64],
        candidate: &mut [DVec3], trial: &mut [Row], rejected: &mut [u8], plan: &mut FitPlan,
        stop: &AtomicBool,
    ) -> u32 as FitRun;
}

pub enum SolveError {
    Invalid,
    Cancelled,
    FailedAxis(usize),
}

pub struct Garment<'a> {
    pub skin: Index<'a>,
    pub mesh: &'a Mesh,
    pub locked: &'a [bool],
    pub stop: &'a AtomicBool,
}

pub struct Session<'a> {
    input: Garment<'a>,
    plan: FitPlan,
    rows: Vec<Row>,
    points: Vec<DVec3>,
    scratch: Option<Scratch>,
}

struct Scratch {
    delta: Vec<DVec3>,
    fraction: Vec<f64>,
    candidate: Vec<DVec3>,
    trial: Vec<Row>,
    rejected: Vec<u8>,
}

impl Scratch {
    fn new(n: usize) -> Option<Self> {
        Some(Self {
            delta: allocate(n)?,
            fraction: filled(n, 1.)?,
            candidate: allocate(n)?,
            trial: allocate(n)?,
            rejected: allocate(n)?,
        })
    }
}

pub enum Request<'a> {
    Scan(&'a [DVec3], &'a mut [u8]),
    Discard,
    Accepted { finished: bool },
}

impl FitPlan {
    fn valid(&self, n: usize) -> bool {
        let t = &self.totals;
        t.next == n
            && t.unknown <= n
            && t.unresolved <= n - t.unknown
            && t.locked <= t.unresolved
            && t.worst_mm.is_finite()
            && t.worst_mm >= 0.
            && (t.worst_mm == 0. || t.worst_vertex < n)
            && self.progress.steps <= 20
            && self.ssor_axes <= 60
    }
}

impl<'a> Garment<'a> {
    pub fn start(self, gap: f64, retention: u8, smoothing: u8) -> Result<Session<'a>, SolveError> {
        let original = &self.mesh.positions;
        let mut rows = Vec::new();
        let mut plan = FitPlan::default();
        let status = loop {
            let status = FitStart {
                skin: &self.skin,
                original,
                locked: super::flag_bytes(self.locked),
                gap,
                retention: retention.into(),
                smoothing: smoothing.into(),
                rows: &mut rows,
                plan: &mut plan,
                stop: self.stop,
            }
            .invoke();
            if status != Some(2) {
                break status;
            }
            if !rows.is_empty() || original.is_empty() {
                return Err(SolveError::Invalid);
            }
            rows = allocate(original.len()).ok_or(SolveError::Invalid)?;
        };
        match (status, plan.stage) {
            (Some(3), 1) | (Some(4), 3) if plan.valid(original.len()) => (),
            (Some(5), _) => return Err(SolveError::Cancelled),
            _ => return Err(SolveError::Invalid),
        }
        let mut points = super::reserved(original.len()).map_err(|_| SolveError::Invalid)?;
        points.extend_from_slice(original);
        Ok(Session {
            input: self,
            plan,
            rows,
            points,
            scratch: None,
        })
    }
}

impl Session<'_> {
    pub fn finished(&self) -> bool {
        self.plan.stage == 3
    }
    pub fn summary(&self) -> &Summary {
        &self.plan.totals
    }
    pub fn steps(&self) -> usize {
        self.plan.progress.steps as usize
    }
    pub fn ssor_axes(&self) -> usize {
        self.plan.ssor_axes
    }

    pub fn into_points(self) -> Vec<DVec3> {
        self.points
    }

    pub fn advance(&mut self, solver: &mut Solver) -> Result<Request<'_>, SolveError> {
        let (offsets, cols, [system, x, rp, z]) = solver.buffers().ok_or(SolveError::Invalid)?;
        let steps = self.steps();
        let (phase, attempt) = (self.plan.stage, self.plan.progress.attempt);
        // The scan and its acceptance must refer to the same trial.
        // Never allow another session's equally sized buffers here.
        if self.scratch.is_none() {
            self.scratch = Some(Scratch::new(self.points.len()).ok_or(SolveError::Invalid)?);
        }
        let scratch = self.scratch.as_mut().ok_or(SolveError::Invalid)?;
        let status = FitRun {
            skin: &self.input.skin,
            original: &self.input.mesh.positions,
            garment: &self.input.mesh.faces,
            locked: super::flag_bytes(self.input.locked),
            points: &self.points,
            rows: &self.rows,
            offsets,
            cols,
            system,
            x,
            rp,
            z,
            delta: &mut scratch.delta,
            fraction: &mut scratch.fraction,
            candidate: &mut scratch.candidate,
            trial: &mut scratch.trial,
            rejected: &mut scratch.rejected,
            plan: &mut self.plan,
            stop: self.input.stop,
        }
        .invoke();
        match status {
            Some(5) => return Err(SolveError::Cancelled),
            Some(code @ 6..=8) if phase == 1 => {
                return Err(SolveError::FailedAxis((code - 6) as usize));
            }
            _ if !self.plan.valid(self.points.len()) => return Err(SolveError::Invalid),
            _ => (),
        }
        match (status, self.plan.stage) {
            (Some(1), 2)
                if self.plan.progress.steps as usize == steps
                    && self.plan.progress.attempt <= 12
                    && (phase == 1 || self.plan.progress.attempt > attempt) =>
            {
                Ok(Request::Scan(&scratch.candidate, &mut scratch.rejected))
            }
            (Some(2), 3) if self.plan.progress.steps as usize == steps => Ok(Request::Discard),
            (Some(3), 1) | (Some(4), 3) if self.plan.progress.steps as usize == steps + 1 => {
                std::mem::swap(&mut self.rows, &mut scratch.trial);
                std::mem::swap(&mut self.points, &mut scratch.candidate);
                Ok(Request::Accepted {
                    finished: self.plan.stage == 3,
                })
            }
            _ => Err(SolveError::Invalid),
        }
    }
}
