//! One local relief search. Candidate storage and poses are private until
//! the final cancellation check. Only crossing scans call back into the host.
use super::{GeometryError, allocate, invoke, nearest::Index, resize_buffer};
use crate::{Face, FaceId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Default, Copy, Clone)]
#[repr(C)]
struct ReliefPatch {
    centre: DVec3,
    delta: DVec3,
    core: f64,
    radius: f64,
}

#[derive(Default, Copy, Clone)]
#[repr(C)]
struct ReliefSeed {
    patch: ReliefPatch,
    rank: f64,
    face: u32,
    ordinal: u32,
}

#[derive(Default)]
#[repr(C)]
struct ReliefRun {
    count: usize,
    cursor: usize,
    needed: usize,
    used: usize,
    stage: u32,
    variant: u32,
    centres: [DVec3; 24],
}

#[derive(Default)]
#[repr(C)]
struct ReliefChange {
    uncertain: i64,
    improved: u64,
    stage: usize,
    cursor: usize,
}

blood_layout!(ReliefPatch: 64, 8, core: 48, radius: 56);
blood_layout!(ReliefSeed: 80, 8, rank: 64, face: 72, ordinal: 76);
blood_layout!(ReliefRun: 616, 8, cursor: 8, needed: 16, used: 24, stage: 32, variant: 36, centres: 40);
blood_layout!(ReliefChange: 32, 8, improved: 8, stage: 16, cursor: 24);

blood_api! {
    fn ad_relief_search(
        body: &Index, panels: &[Face], initial: &[DVec3], current: &[DVec3], start: &[DVec3],
        hits: &[FaceId], next: &[FaceId], trial: &mut [DVec3], mask: &mut [u8],
        seeds: &mut [ReliefSeed], run: &mut ReliefRun, stop: &AtomicBool,
    ) -> u32 as ReliefSearchCall;
    fn ad_relief_check(
        points: &Index,
        before: &[DVec3], after: &[DVec3], panels: &[Face],
        prior: &[FaceId], next: &[FaceId], mode: u32, change: &mut ReliefChange,
    ) -> u32 as ReliefCheckCall;
}

/// A successful scan may replace only the exact trial that produced it.
/// The fold anchor is the last accepted vertex pose. Until the first
/// accepted fold, current itself is that immutable anchor.
pub fn ease<E>(
    body: &Index<'_>,
    panels: &[Face],
    points: &mut [DVec3],
    stop: &AtomicBool,
    mut scan: impl FnMut(&[DVec3]) -> Result<Vec<FaceId>, E>,
    failure: impl Fn(GeometryError) -> E,
) -> Result<(), E> {
    let invalid = || failure(GeometryError::Invalid);
    let mut hits = scan(points)?;
    if hits.is_empty() {
        return Ok(());
    }
    let n = points.len();
    let mut current = super::reserved(n).map_err(|_| invalid())?;
    current.extend_from_slice(points);
    let mut trial = allocate(n).ok_or_else(invalid)?;
    let mut mask = allocate(n).ok_or_else(invalid)?;
    let mut seeds = allocate(n.min(512)).ok_or_else(invalid)?;
    let mut anchor = Vec::new();
    let mut next = Vec::new();
    let mut run = ReliefRun::default();
    loop {
        let prior = (run.stage, run.cursor, run.variant);
        let start = match run.stage {
            0 | 1 => &[][..],
            2 | 3 if anchor.is_empty() => &current[..],
            2 | 3 => &anchor[..],
            _ => return Err(invalid()),
        };
        let status = ReliefSearchCall {
            body,
            panels,
            initial: points,
            current: &current,
            start,
            hits: &hits,
            next: &next,
            trial: &mut trial,
            mask: &mut mask,
            seeds: &mut seeds,
            run: &mut run,
            stop,
        }
        .invoke();
        match status {
            Some(1) if run.variant == 0 => {
                super::check_stop(stop, GeometryError::Cancelled).map_err(&failure)?;
                points.copy_from_slice(&current);
                return Ok(());
            }
            Some(2) if run.needed > seeds.len() && run.stage == 0 && run.needed <= n => {
                resize_buffer(&mut seeds, run.needed).map_err(|_| invalid())?;
            }
            Some(3) if (run.stage, run.cursor, run.variant) > prior && run.variant != 0 => {
                // The one-ring lookup is dead before the first crossing scan.
                mask = Vec::new();
                next = scan(&trial)?;
            }
            Some(4) if prior.2 != 0 && run.variant == 0 => {
                if run.stage == 3 && anchor.is_empty() {
                    anchor.try_reserve_exact(n).map_err(|_| invalid())?;
                    anchor.extend_from_slice(&current);
                }
                std::mem::swap(&mut current, &mut trial);
                hits = std::mem::take(&mut next);
            }
            Some(5) if prior.0 < 2 && run.stage == 2 && hits.len() <= panels.len() => {
                mask = Vec::new();
                seeds = allocate(hits.len()).ok_or_else(invalid)?;
                next.clear();
            }
            Some(6) => return Err(failure(GeometryError::Cancelled)),
            _ => return Err(invalid()),
        }
    }
}

pub enum Check<'a> {
    Hem,
    Crossing {
        prior: &'a [FaceId],
        next: &'a [FaceId],
        fold: bool,
    },
    Pressure,
}

impl Check<'_> {
    pub fn accepts<E>(
        self,
        index: &Index<'_>,
        panels: &[Face],
        before: &[DVec3],
        after: &[DVec3],
        mut ready: impl FnMut() -> Result<(), E>,
        invalid: fn() -> E,
    ) -> Result<bool, E> {
        let (mode, prior, next): (u32, &[FaceId], &[FaceId]) = match self {
            Self::Hem => (0, &[], &[]),
            Self::Crossing { prior, next, fold } => (if fold { 2 } else { 1 }, prior, next),
            Self::Pressure => (3, &[], &[]),
        };
        let mut change = ReliefChange::default();
        loop {
            let at = (change.stage, change.cursor);
            let result = ReliefCheckCall {
                points: index,
                before,
                after,
                panels,
                prior,
                next,
                mode,
                change: &mut change,
            }
            .invoke();
            match result {
                Some(1) => return Ok(false),
                Some(2) => return Ok(true),
                Some(3) if (change.stage, change.cursor) > at => ready()?,
                _ => return Err(invalid()),
            }
        }
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Buried {
    count: usize,
    peak: f64,
    energy: f64,
}

blood_layout!(Buried: 24, 8, energy: 16, peak: 8);

#[test]
fn pressure_cancels_before_each_page_and_eligibility_can_finish_without_one() {
    let index = Index {
        points: &[],
        faces: &[],
        flags: &[],
        order: &[],
        nodes: &[],
    };
    let faces = vec![
        Face {
            vertices: [crate::VertexId(0); 3],
            slot: 0
        };
        2049
    ];
    let points = vec![DVec3::ZERO; 1025];
    let mut calls = 0;
    let review = Check::Pressure.accepts(
        &index,
        &faces,
        &points,
        &points,
        || {
            calls += 1;
            if calls == 4 { Err("cancelled") } else { Ok(()) }
        },
        || "invalid",
    );
    assert_eq!(review, Err("cancelled"));
    assert_eq!(calls, 4);
    let review = Check::Crossing {
        prior: &[FaceId(0)],
        next: &[FaceId(0)],
        fold: true,
    };
    assert_eq!(
        review.accepts(
            &index,
            &faces,
            &points,
            &points,
            || Err("cancelled"),
            || "invalid"
        ),
        Ok(false)
    );
}

#[test]
fn later_scan_failure_or_cancellation_discards_already_accepted_supports() {
    use crate::{VertexId, kernel::refit::Node};
    use std::sync::atomic::Ordering;

    let surface = [DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y];
    let face = |first| Face {
        vertices: [first, first + 1, first + 2].map(VertexId),
        slot: 0,
    };
    let body = Index {
        points: &surface,
        faces: &[face(0)],
        flags: &[0],
        order: &[0],
        nodes: &[Node::leaf(surface[0], DVec3::new(1., 1., 0.), &(0..1))],
    };
    let panels = [face(0), face(3)];
    let initial = [-0.08, 0.08]
        .map(|x| {
            [
                DVec3::new(x - 0.02, -0.02, 0.005),
                DVec3::new(x, 0., -0.007),
                DVec3::new(x - 0.02, 0.02, 0.005),
            ]
        })
        .as_flattened()
        .to_vec();
    for fault in ["scan", "cancelled", "invalid", "none"] {
        let stop = AtomicBool::new(false);
        let mut points = initial.clone();
        let mut scans = 0;
        let result = ease(
            &body,
            &panels,
            &mut points,
            &stop,
            |pose| {
                scans += 1;
                match scans {
                    1 => Ok(vec![FaceId(0), FaceId(1)]),
                    2 => {
                        // Equal ranks must preserve source order.
                        assert!(pose[1].z > 0. && pose[4] == initial[4]);
                        Ok(vec![FaceId(1)])
                    }
                    3 => {
                        assert!(pose[1].z > 0. && pose[4].z > 0.);
                        match fault {
                            "scan" => Err("scan"),
                            "invalid" => Ok(vec![FaceId(2)]),
                            _ => {
                                stop.store(fault == "cancelled", Ordering::Relaxed);
                                Ok(Vec::new())
                            }
                        }
                    }
                    _ => panic!("unexpected extra scan"),
                }
            },
            |why| match why {
                GeometryError::Cancelled => "cancelled",
                GeometryError::Invalid => "invalid",
            },
        );
        assert_eq!(scans, 3);
        if fault == "none" {
            result.unwrap();
            assert!(points[1].z > 0. && points[4].z > 0.);
        } else {
            assert_eq!(result, Err(fault));
            assert_eq!(points, initial);
        }
    }
}
