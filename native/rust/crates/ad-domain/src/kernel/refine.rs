//! Borrowed clip-scan and bind-space correction batches. Posed vectors use
//! metres, report depths use millimetres. No host buffers escape a call.
pub use super::joints::PoseError as ContactError;
use super::{invoke, nearest::Index, refit::Node};
#[cfg(test)]
use crate::VertexId;
use crate::{Face, FaceId, Influence, Mesh, Skin};
use glam::{DMat4, DVec3};

pub mod patch;

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct Score {
    pub crossings: usize,
    pub affected: usize,
    pub cloth_pairs: usize,
    pub unknown: usize,
    pub depth: f64,
    pub stretch: f64,
    pub bind_crossings: usize,
    pub bind_depth: f64,
    /// One-based sample, with zero reserved for the bind pose.
    pub peak_sample: usize,
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct MotionContact {
    pub gradient: DVec3,
    pub deficit: f64,
}

const _: () = {
    assert!(size_of::<MotionContact>() == 32 && std::mem::offset_of!(MotionContact, deficit) == 24);
    assert!(size_of::<Score>() == 72 && std::mem::offset_of!(Score, depth) == 32);
    assert!(size_of::<DMat4>() == 16 * size_of::<f64>() && size_of::<bool>() == 1);
};

blood_api! {
    fn ad_refine_decision(
        plan: &mut RefinePlan, now: &Score,
        previous: &[DVec3], peak: &[f64], candidate: &mut [DVec3],
        faces: &[Face], crossings: &[FaceId], fixed: &mut [u8],
    ) -> u32 as ReviewCall;
    fn ad_refine_merge(
        sample: u32, crossings: &[FaceId],
        score: &Score, first: &[u16], peak: &[f64], offsets: &[DVec3], contacts: &[MotionContact],
        total: &mut Score, full_first: &mut [u16], full_peak: &mut [f64],
        full_offsets: &mut [DVec3], full_contacts: &mut [MotionContact],
    ) -> u32 as MergeReview;

    fn ad_refine_project(
        points: &Index, plan: &RefinePlan, current: &[DVec3], contacts: &[MotionContact],
        fixed: &[u8], offsets: &mut [DVec3], candidate: &mut [DVec3], at: &mut usize,
    ) -> u32 as RefineProjectCall;
    fn ad_refine_contacts(
        original: &[DVec3], before: &[DVec3], skin: &Skin, palette: &[f64],
        requested: &[DVec3], fixed: &[u8], deficit: &mut [f64], edits: &mut [DVec3],
        contacts: &mut [MotionContact], singular: &mut [u64], stop: &AtomicBool,
    ) -> u64 as RefineContactsCall;
}

blood_api! {
    fn ad_refine_backtrack(
        points: &Index,
        base: &[DVec3], cloth: &[Face], current: &[DVec3], gap: f64, candidate: &mut [DVec3],
        bounds: &mut [f64], rejected: &mut [u8], cursor: &mut BacktrackCursor,
    ) -> u32 as BacktrackCall;
}

#[repr(C)]
#[derive(Default)]
pub struct RefinePlan {
    gap: f64,
    phase: u32,
    steps: u16,
    retried: u8,
    contacts: u8,
    initial: Score,
    accepted: Score,
}

blood_layout!(RefinePlan: 160, 8, gap: 0, phase: 8, steps: 12, retried: 14, contacts: 15,
    initial: 16, accepted: 88);
blood_enum! {
    #[derive(PartialEq, Debug)]
    pub enum Pass(u32) { Local => 1, Smooth => 2, Slide => 3, Done => 4, Weights => 5, Smaller => 6 }
}
blood_enum! {
    #[derive(PartialEq, Debug)]
    pub enum Decision(u32) { Reject => 1, Accept => 2, Reduce => 3, Protect => 4, Ready => 5, Blocked => 7 }
}

impl RefinePlan {
    pub fn start(
        first: &Review,
        gap: f64,
        weights: bool,
        locks: (&[Face], &mut [bool]),
    ) -> Option<Self> {
        let mut plan = Self {
            gap,
            phase: if weights { 8 } else { 0 },
            ..Self::default()
        };
        (plan.review(first, &[], &mut [], locks)? == Decision::Ready).then_some(plan)
    }

    pub fn pass(&self) -> Option<Pass> {
        Pass::decode(self.phase)
    }

    pub fn steps(&self) -> u16 {
        self.steps
    }

    /// The candidate is borrowed only while scoring. A reduction reuses it
    /// in place. Discard the whole trial and the plan if this call fails.
    pub fn review(
        &mut self,
        result: &Review,
        previous: &[DVec3],
        candidate: &mut [DVec3],
        (faces, fixed): (&[Face], &mut [bool]),
    ) -> Option<Decision> {
        self.contacts = u8::from(!result.contacts.is_empty());
        let mut submit = |mask: &mut [u8]| {
            ReviewCall {
                plan: self,
                now: &result.score,
                previous,
                peak: &result.peak_deficit,
                candidate,
                faces,
                crossings: &result.bind_crossing_faces,
                fixed: mask,
            }
            .invoke()
        };
        let reply = submit(&mut [])?;
        if reply != 6 {
            return Decision::decode(reply);
        }
        // A late bad face or trap cannot partially publish new locks.
        let mut mask = super::flag_bytes(fixed).to_vec();
        let decision = Decision::decode(submit(&mut mask)?)?;
        if !matches!(decision, Decision::Ready | Decision::Protect) || mask.iter().any(|&v| v > 1) {
            return None;
        }
        for (dst, flag) in fixed.iter_mut().zip(mask) {
            *dst = flag != 0;
        }
        Some(decision)
    }
}

impl Score {
    pub fn improves(&self, old: &Self) -> bool {
        self.accepted(old, false) == Some(true)
    }

    pub fn accepted(&self, old: &Self, weights: bool) -> Option<bool> {
        let mut plan = RefinePlan {
            phase: if weights { 5 } else { 7 },
            initial: *old,
            accepted: *old,
            ..RefinePlan::default()
        };
        let report = Review {
            score: *self,
            ..Review::default()
        };
        match plan.review(&report, &[], &mut [], (&[], &mut []))? {
            Decision::Accept => Some(true),
            Decision::Reject => Some(false),
            _ => None,
        }
    }

    pub fn peak_frame(&self) -> Option<usize> {
        self.peak_sample.checked_sub(1)
    }
}

#[test]
fn rejected_preservation_keeps_every_prior_lock() {
    let faces = [Face {
        vertices: [crate::VertexId(0), crate::VertexId(1), crate::VertexId(2)],
        slot: 0,
    }];
    let mut fixed = [false, true, false];
    let mut review = Review {
        score: Score {
            affected: 1,
            ..Score::default()
        },
        bind_crossing_faces: vec![FaceId(0), FaceId(1)],
        ..Review::default()
    };
    assert!(RefinePlan::start(&review, 0., false, (&faces, &mut fixed)).is_none());
    assert_eq!(fixed, [false, true, false]);
    review.bind_crossing_faces.pop();
    assert!(RefinePlan::start(&review, 0., false, (&faces, &mut fixed)).is_some());
    assert_eq!(fixed, [true; 3]);
}

/// Private to one clip scan. Discard the whole review after any failed call.
/// A clean worker never allocates the per-face first-cut table.
#[derive(Default)]
pub struct Review {
    pub score: Score,
    pub contacts: Vec<u16>,
    pub bind_crossing_faces: Vec<FaceId>,
    pub offsets: Vec<DVec3>,
    pub constraints: Vec<MotionContact>,
    pub peak_deficit: Vec<f64>,
}

impl Review {
    pub fn add(&mut self, next: &Score, crossings: &[FaceId], faces: &[Face]) -> Option<()> {
        if next.peak_sample == 0 {
            self.bind_crossing_faces = crossings.to_vec();
        } else if !crossings.is_empty() && self.contacts.is_empty() {
            self.contacts.try_reserve_exact(faces.len()).ok()?;
            self.contacts.resize(faces.len(), 0);
        }
        self.accumulate(
            &Self {
                score: *next,
                ..Self::default()
            },
            Some(crossings),
        )
    }

    pub fn merge(&mut self, mut other: Self) -> Option<()> {
        if self.contacts.is_empty() {
            std::mem::swap(&mut self.contacts, &mut other.contacts);
        }
        self.accumulate(&other, None)
    }

    fn accumulate(&mut self, other: &Self, hits: Option<&[FaceId]>) -> Option<()> {
        let status = MergeReview {
            sample: u32::from(hits.is_some()),
            crossings: hits.unwrap_or_default(),
            score: &other.score,
            first: &other.contacts,
            peak: &other.peak_deficit,
            offsets: &other.offsets,
            contacts: &other.constraints,
            total: &mut self.score,
            full_first: &mut self.contacts,
            full_peak: &mut self.peak_deficit,
            full_offsets: &mut self.offsets,
            full_contacts: &mut self.constraints,
        }
        .invoke()?;
        (status == 1).then_some(())
    }
}

#[test]
fn moving_cuts_transfer_the_first_nonempty_table_without_copying() {
    let faces = vec![
        Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        4097
    ];
    let mut full = Review::default();
    full.add(&Score::default(), &[FaceId(3)], &faces).unwrap();
    let mut frame = Score {
        peak_sample: 1,
        depth: 2.,
        ..Score::default()
    };
    full.add(&frame, &[], &faces).unwrap();
    assert_eq!(full.contacts.capacity(), 0);

    let mut part = Review::default();
    frame.peak_sample = 4;
    part.add(&frame, &[FaceId(4096), FaceId(4096)], &faces)
        .unwrap();
    let storage = part.contacts.as_ptr();
    full.merge(part).unwrap();
    assert_eq!(full.contacts.as_ptr(), storage);
    assert_eq!(full.score.peak_frame(), Some(0));

    let mut last = Review::default();
    frame.peak_sample = 65535;
    frame.depth = 2.5;
    last.add(&frame, &[FaceId(3), FaceId(4096)], &faces)
        .unwrap();
    full.merge(last).unwrap();
    assert_eq!(full.contacts[4096], 4);
    assert_eq!(full.contacts[3], 65535);
    assert_eq!(full.bind_crossing_faces, [FaceId(3)]);
    assert_eq!(full.score.peak_frame(), Some(65534));
    frame.peak_sample += 1;
    assert!(full.add(&frame, &[FaceId(1)], &faces).is_none());
    assert_eq!(full.contacts[1], 0);
}

pub struct ContactPass<'a> {
    pub fixed: &'a [bool],
    pub requested: &'a [DVec3],
    pub deficit: &'a mut [f64],
    pub edits: &'a mut [DVec3],
    pub contacts: &'a mut [MotionContact],
}

impl ContactPass<'_> {
    /// The caller discards the entire private review on any failure.
    pub fn record(
        self,
        mesh: &Mesh,
        before: &[DVec3],
        palette: &[DMat4],
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<(), ContactError> {
        super::joints::inverse_result(mesh.positions.len(), |singular| {
            RefineContactsCall {
                original: &mesh.positions,
                before,
                skin: &mesh.skin,
                palette: super::matrix_scalars(palette),
                requested: self.requested,
                fixed: super::flag_bytes(self.fixed),
                deficit: self.deficit,
                edits: self.edits,
                contacts: self.contacts,
                singular,
                stop,
            }
            .invoke()
        })
    }
}

#[test]
fn frame_contacts_apply_absolute_indices_and_reject_bad_inputs_before_polling() {
    use ContactError::*;
    use std::sync::atomic::AtomicBool;

    let n = 513;
    let mut mesh = Mesh {
        positions: vec![DVec3::ZERO; n],
        faces: vec![],
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: Skin {
            bones: 1,
            offsets: (0..=n as u32).collect(),
            influences: vec![
                Influence {
                    bone: crate::BoneId(0),
                    weight: 1.
                };
                n
            ],
        },
    };
    let check = |m: &Mesh, before: &[DVec3], stop| {
        let mut contacts = vec![MotionContact::default(); n];
        ContactPass {
            requested: &vec![DVec3::Y * 0.002; n],
            fixed: &vec![false; n],
            edits: &mut vec![DVec3::ZERO; n],
            deficit: &mut vec![0.; n],
            contacts: &mut contacts,
        }
        .record(m, before, &[DMat4::IDENTITY], &AtomicBool::new(stop))?;
        Ok(contacts[n - 1].gradient)
    };
    let mut before = mesh.positions.clone();
    assert_eq!(check(&mesh, &before, true), Err(Cancelled));
    assert_eq!(check(&mesh, &before[..n - 1], true), Err(InvalidPose));
    assert_eq!(check(&mesh, &before, false), Ok(DVec3::Y));
    for i in [0, 63, 255, 256, 512] {
        mesh.skin.influences[i].weight = 0.;
    }
    assert_eq!(
        check(&mesh, &before, false),
        Err(IllConditioned(vec![
            VertexId(0),
            VertexId(63),
            VertexId(255),
            VertexId(256),
            VertexId(512)
        ]))
    );
    before[257].x = 0.1;
    mesh.skin.influences[258].bone = crate::BoneId(99);
    assert_eq!(
        check(&mesh, &before, false),
        Err(ReplayMismatch(VertexId(257)))
    );
    before[257].x = 0.;
    assert_eq!(check(&mesh, &before, false), Err(InvalidSkin));
}

blood_enum! {
    #[derive(PartialEq, Debug)]
    pub enum Projection(u32) { Idle => 1, Relax => 2, Slide => 3, Continue => 4, Complete => 5 }
}

impl Review {
    /// A zero cursor prepares the offsets. Later calls update only the private candidate.
    pub fn project(
        &mut self,
        points: &Index<'_>,
        plan: &RefinePlan,
        current: &[DVec3],
        fixed: &[bool],
        candidate: &mut [DVec3],
        at: &mut usize,
    ) -> Option<Projection> {
        let start = *at;
        let reply = RefineProjectCall {
            points,
            plan,
            current,
            contacts: &self.constraints,
            fixed: super::flag_bytes(fixed),
            offsets: &mut self.offsets,
            candidate,
            at,
        }
        .invoke()?;
        let step = Projection::decode(reply)?;
        match step {
            Projection::Idle if start == 0 => Some(step),
            Projection::Relax | Projection::Slide if start == 0 && *at == 1 => Some(step),
            Projection::Continue if start > 0 && *at > start && *at <= current.len() => Some(step),
            Projection::Complete if start > 0 => Some(step),
            _ => None,
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct BacktrackCursor {
    at: usize,
    pass: usize,
}

const _: () = assert!(size_of::<BacktrackCursor>() == 16);

pub enum Stage {
    Continue,
    CheckPairs,
    Restored,
}

pub struct Backtrack {
    cursor: BacktrackCursor,
    bounds: Vec<f64>,
    pub rejected: Vec<u8>,
}

impl Backtrack {
    pub fn new(n: usize) -> Self {
        Self {
            cursor: BacktrackCursor::default(),
            bounds: vec![0.; n],
            rejected: vec![0; n],
        }
    }

    pub fn advance(
        &mut self,
        index: &Index<'_>,
        base: &Mesh,
        current: &[DVec3],
        gap: f64,
        candidate: &mut [DVec3],
    ) -> Option<Stage> {
        let step = BacktrackCall {
            points: index,
            base: &base.positions,
            cloth: &base.faces,
            current,
            gap,
            candidate,
            bounds: &mut self.bounds,
            rejected: &mut self.rejected,
            cursor: &mut self.cursor,
        };
        match step.invoke()? {
            1 => Some(Stage::Continue),
            2 => Some(Stage::CheckPairs),
            3 => Some(Stage::Restored),
            _ => None,
        }
    }
}
