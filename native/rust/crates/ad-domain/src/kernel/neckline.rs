//! Synchronous collar fitting against an already built surface index.
//! All targets belong to the pending edit. Callers discard it on errors.
use super::{
    allocate,
    dress::{Body, Fault},
    invoke,
    nearest::Index,
    refit::Node,
};
use crate::{Face, Influence, Mesh, Skin};
use glam::DVec3;
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;

#[repr(C)]
#[derive(Default)]
pub struct Guide {
    pub bottom: f64,
    pub height: f64,
    pub center: f64,
    pub depth: f64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Part {
    pub low: f64,
    pub height: f64,
    pub garment: f64,
    pub central: u32,
}

#[repr(C)]
#[derive(Default)]
struct Band {
    low: DVec3,
    high: DVec3,
    scale: f64,
    center: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Sample {
    point: DVec3,
    shift: DVec3,
    influence: f64,
}

#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Step {
    piece: u64,
    pass: u64,
    next: u64,
}

#[repr(C)]
#[derive(Default)]
struct Straps {
    left: f64,
    right: f64,
    depth: f64,
    anchor: f64,
    low: DVec3,
    high: DVec3,
}

#[repr(C)]
#[derive(Default)]
struct Torque {
    sum: DVec3,
    norm: f64,
}

#[repr(C)]
#[derive(Default)]
pub struct Rigid {
    pub origin: DVec3,
    pub target: DVec3,
    pub axis: DVec3,
    pub w: f64,
    pub scale: f64,
    pub push: DVec3,
    low: DVec3,
    high: DVec3,
}

#[repr(C)]
#[derive(Default)]
pub struct NeckPlan {
    pub guide: Guide,
    pub parts: [Part; 3],
    pub ends: [usize; 6],
    pub upper: usize,
}

blood_layout!(Node: 80, 8);
blood_layout!(NeckPlan: 184, 8, parts: 32, ends: 128, upper: 176);
blood_layout!(Guide: 32, 8, height: 8, center: 16, depth: 24);
blood_layout!(Part: 32, 8, height: 8, garment: 16, central: 24);
blood_layout!(Band: 64, 8, high: 24, scale: 48, center: 56);
blood_layout!(Sample: 56, 8, shift: 24, influence: 48);
blood_layout!(Step: 24, 8, pass: 8, next: 16);
blood_layout!(Torque: 32, 8, norm: 24);
blood_layout!(Straps: 80, 8, right: 8, high: 56);
blood_layout!(Rigid: 160, 8, push: 88, target: 24, high: 136);

blood_api! {
    fn ad_neckline_groups(
        points: &[DVec3], faces: &[Face], editing: u32, plan: &mut NeckPlan,
        upper: &mut [usize], ids: &mut [usize], tags: &mut [u8],
    ) -> u32;
    fn ad_neckline_refit(
        plan: &NeckPlan, source: &[DVec3], old: &[DVec3], ids: &[usize],
        upper: &[usize], phase: u32, next: &mut [DVec3], edit: &mut [u8],
        prior: &[u32], saved: &[Influence], ends: &mut [u32], weights: &mut [Influence],
    ) -> u64 as NecklineRefitCall;
    fn ad_neckline_samples(
        plan: &NeckPlan, source: &[DVec3], fitted: &[DVec3], ids: &[usize], upper: &[usize],
        step: &mut Step, anchor: &mut DVec3, samples: &mut [DVec3],
    ) -> u32 as NecklineSamplesCall;
    fn ad_neckline_fit(
        skin: &Index, plan: &NeckPlan, body: &Body, source: &[DVec3], ids: &[usize], old: &[DVec3],
        offset: f64, crossing: u32, step: &mut Step, straps: &mut Straps, next: &mut [DVec3],
    ) -> u32 as NecklineFitCall;
    fn ad_neckline_trim(
        skin: &Index, plan: &NeckPlan, source: &[DVec3], ids: &[usize],
        height: f64, center: f64, mode: u32, step: &mut Step, shape: &mut Band,
        band: &mut [Sample], torque: &mut Torque, frame: &mut Rigid, grip: &mut [f64], target: &mut [DVec3],
    ) -> u32 as NecklineTrimCall;
}

fn check(stop: &AtomicBool) -> Result<(), Fault> {
    crate::kernel::check_stop(stop, Fault::Cancelled)
}

// A batch must either finish or advance to a later pass or vertex. The
// caller keeps every intermediate point private until the last pass succeeds.
fn batches(
    stop: &AtomicBool,
    mut advance: impl FnMut(&mut Step) -> Option<u32>,
) -> Result<(), Fault> {
    let mut step = Step::default();
    loop {
        check(stop)?;
        let before = step;
        match advance(&mut step) {
            Some(1) => return Ok(()),
            Some(2) if step > before => {}
            _ => return Err(Fault::Kernel),
        }
    }
}

#[test]
fn contact_iterations_observe_cancellation_and_reject_stalled_cursors() {
    let stop = AtomicBool::new(false);
    assert_eq!(batches(&stop, |_| Some(2)), Err(Fault::Kernel));
    let mut calls = 0;
    let result = batches(&stop, |step| {
        calls += 1;
        step.next += 256;
        stop.store(true, Ordering::Relaxed);
        Some(2)
    });
    assert_eq!(result, Err(Fault::Cancelled));
    assert_eq!(calls, 1);
}

pub struct Panels {
    pub plan: NeckPlan,
    pub ids: Vec<usize>,
    pub upper: Vec<usize>,
}

pub enum Phase<'a> {
    Select(&'a mut [DVec3]),
    Guarded(&'a mut [DVec3]),
    /// Pass a disposable candidate. Its buffers are usable only on success.
    Bind(&'a mut Skin),
}

impl Panels {
    pub fn classify(
        source: &[DVec3],
        faces: &[Face],
        editing: bool,
    ) -> Result<Option<Self>, Fault> {
        let mut plan = NeckPlan::default();
        let mut classify = |upper: &mut [usize], ids: &mut [usize], tags: &mut [u8]| {
            ad_neckline_groups(source, faces, editing.into(), &mut plan, upper, ids, tags)
        };
        match classify(&mut [], &mut [], &mut []) {
            Some(3) if super::seams::panel_fits(source.len(), faces.len()) => (),
            Some(2) => return Ok(None),
            _ => return Err(Fault::Kernel),
        }
        // Blood reuses the seam map for the ordered upper cloth and the
        // traversal queue for the six contiguous collar and hardware ranges.
        let mut upper = allocate(source.len()).ok_or(Fault::Kernel)?;
        let mut ids = allocate(source.len()).ok_or(Fault::Kernel)?;
        let mut tags = allocate(source.len()).ok_or(Fault::Kernel)?;
        match classify(&mut upper, &mut ids, &mut tags) {
            Some(1) => (),
            Some(2) => return Ok(None),
            _ => return Err(Fault::Kernel),
        }
        if !plan.ends.is_sorted()
            || plan.ends[5] > plan.upper
            || plan.upper > upper.len()
            || plan.ends[5] > ids.len()
        {
            return Err(Fault::Kernel);
        }
        upper.truncate(plan.upper);
        ids.truncate(plan.ends[5]);
        if upper.iter().chain(&ids).any(|&i| i >= source.len()) {
            return Err(Fault::Kernel);
        }
        upper.shrink_to_fit();
        ids.shrink_to_fit();
        Ok(Some(Self { plan, ids, upper }))
    }

    /// Geometry and weights remain private until the complete edit is accepted.
    pub fn refit(
        &self,
        source: &[DVec3],
        mesh: &Mesh,
        phase: Phase<'_>,
        edit: &mut [u8],
    ) -> Result<Option<usize>, Fault> {
        let (phase, next, mut fresh) = match phase {
            Phase::Select(points) => (0, points, None),
            Phase::Guarded(points) => (1, points, None),
            Phase::Bind(skin) => (2, &mut [][..], Some(skin)),
        };
        let (prior, saved, ends, weights) = if let Some(skin) = &mut fresh {
            let reserve = mesh.skin.influences.len();
            let rows = &mut skin.influences;
            rows.try_reserve_exact(reserve).map_err(|_| Fault::Kernel)?;
            rows.resize(
                rows.len() + reserve,
                Influence {
                    bone: crate::BoneId(0),
                    weight: 0.,
                },
            );
            (
                mesh.skin.offsets.as_slice(),
                mesh.skin.influences.as_slice(),
                skin.offsets.as_mut_slice(),
                rows.as_mut_slice(),
            )
        } else {
            Default::default()
        };
        let status = NecklineRefitCall {
            plan: &self.plan,
            source,
            old: &mesh.positions,
            ids: &self.ids,
            upper: &self.upper,
            phase,
            next,
            edit,
            prior,
            saved,
            ends,
            weights,
        }
        .invoke()
        .ok_or(Fault::Kernel)?;
        match status {
            1 if phase == 0 => return Ok(None),
            2 => return Err(Fault::Unchanged),
            3 => return Err(Fault::Pinned),
            4 => return Err(Fault::Locked),
            5 => return Err(Fault::Weights),
            n if (6..=5 + source.len() as u64).contains(&n) => {}
            _ => return Err(Fault::Kernel),
        }
        if let Some(skin) = fresh {
            let len = *skin.offsets.last().ok_or(Fault::Kernel)? as usize;
            if skin.offsets.len() != source.len() + 1
                || skin.offsets[0] != 0
                || !skin.offsets.is_sorted()
                || len > skin.influences.len()
            {
                return Err(Fault::Kernel);
            }
            skin.influences.truncate(len);
            // Undo keeps the accepted mesh alive, never retain the binding scratch.
            skin.influences.shrink_to_fit();
            skin.bones = mesh.skin.bones;
        }
        Ok(Some(status as usize - 5))
    }

    pub fn samples(
        &self,
        source: &[DVec3],
        fitted: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>, Fault> {
        let mut samples = fitted.to_vec();
        if self.plan.ends[2] < self.ids.len() {
            let mut anchor = DVec3::ZERO;
            batches(stop, |step| {
                NecklineSamplesCall {
                    plan: &self.plan,
                    source,
                    fitted,
                    ids: &self.ids,
                    upper: &self.upper,
                    step,
                    anchor: &mut anchor,
                    samples: &mut samples,
                }
                .invoke()
            })?;
        }
        Ok(samples)
    }
}

#[test]
fn malformed_groups_are_distinct_from_a_missing_strap() {
    assert!(super::seams::panel_fits(5_000_000, 5_000_000));
    assert!(!super::seams::panel_fits(5_000_001, 1));
    assert!(!super::seams::panel_fits(4, 5_000_001));
    let points = [
        DVec3::new(-0.06, 1., -0.06),
        DVec3::new(0.06, 0.87, 0.08),
        DVec3::new(0.12, 0.79, 0.10),
        DVec3::new(0.10, 0.93, 0.),
    ];
    assert!(matches!(Panels::classify(&points, &[], false), Ok(None)));
    let invalid = Face {
        vertices: [0, 1, 4].map(crate::VertexId),
        slot: 0,
    };
    assert!(matches!(
        Panels::classify(&points, &[invalid], false),
        Err(Fault::Kernel)
    ));
    let mut plan = NeckPlan::default();
    assert_eq!(
        ad_neckline_groups(&points, &[], 0, &mut plan, &mut [], &mut [], &mut []),
        Some(3)
    );
    for n in [0, 3, 5] {
        assert_eq!(
            ad_neckline_groups(
                &points,
                &[],
                0,
                &mut plan,
                &mut vec![0; n],
                &mut [0; 4],
                &mut [0; 4]
            ),
            Some(0)
        );
    }
}

pub struct Solver<'a> {
    pub skin: Index<'a>,
    pub stop: &'a AtomicBool,
}

pub struct Placement<'a> {
    body: &'a Body,
    source: &'a [DVec3],
    old: &'a [DVec3],
    offset: f64,
    step: Step,
    straps: Straps,
}

impl<'a> Placement<'a> {
    pub fn new(body: &'a Body, source: &'a [DVec3], old: &'a [DVec3], offset: f64) -> Self {
        Self {
            body,
            source,
            old,
            offset,
            step: Step::default(),
            straps: Straps::default(),
        }
    }
}

pub enum Action {
    Probe,
    Trim,
    Accept,
    Untrimmed,
    Retain,
    Blocked,
}

pub enum Setting {
    Fit { height: f64, center: f64 },
    Edit,
    Rigid(f64),
}

impl Solver<'_> {
    pub fn fit(
        &self,
        panels: &Panels,
        state: &mut Placement<'_>,
        crossing: bool,
        target: &mut [DVec3],
    ) -> Result<Action, Fault> {
        if state.step == Step::default() {
            check(self.stop)?;
        }
        loop {
            let before = state.step;
            let status = NecklineFitCall {
                skin: &self.skin,
                plan: &panels.plan,
                body: state.body,
                source: state.source,
                ids: &panels.ids,
                old: state.old,
                offset: state.offset,
                crossing: crossing.into(),
                step: &mut state.step,
                straps: &mut state.straps,
                next: target,
            }
            .invoke();
            if state.step <= before {
                return Err(Fault::Kernel);
            }
            match status {
                Some(1) => return Ok(Action::Accept),
                Some(2) => check(self.stop)?,
                Some(3) => return Ok(Action::Probe),
                Some(4) => return Ok(Action::Trim),
                Some(5) => return Ok(Action::Untrimmed),
                Some(6) => return Ok(Action::Retain),
                Some(7) => return Ok(Action::Blocked),
                _ => return Err(Fault::Kernel),
            }
        }
    }

    pub fn trim(
        &self,
        panels: &Panels,
        source: &[DVec3],
        setting: Setting,
        target: &mut [DVec3],
    ) -> Result<Rigid, Fault> {
        let (mode, height, center) = match setting {
            Setting::Fit { height, center } => (0, height, center),
            Setting::Edit => (1, 0., 0.),
            Setting::Rigid(scale) => (2, scale, 0.),
        };
        if mode == 1 && panels.plan.ends[2] == panels.ids.len() {
            return Ok(Rigid::default());
        }
        let mut frame = Rigid::default();
        let mut torque = Torque::default();
        let mut shape = Band::default();
        let mut band = allocate(if mode == 0 { 480 } else { 0 }).ok_or(Fault::Kernel)?;
        let mut grip = allocate(if mode == 1 { source.len() } else { 0 }).ok_or(Fault::Kernel)?;
        batches(self.stop, |step| {
            NecklineTrimCall {
                skin: &self.skin,
                plan: &panels.plan,
                source,
                ids: &panels.ids,
                height,
                center,
                mode,
                step,
                shape: &mut shape,
                band: &mut band,
                torque: &mut torque,
                frame: &mut frame,
                grip: &mut grip,
                target,
            }
            .invoke()
        })?;
        if mode != 0 || panels.plan.ends[2] < panels.ids.len() {
            check(self.stop)?;
        }
        Ok(frame)
    }
}
