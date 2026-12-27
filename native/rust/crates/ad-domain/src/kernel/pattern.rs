//! The host supplies pattern points, skeleton landmarks and
//! connectivity masks. All output is private to the pending fit until success.
use super::invoke;
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;

pub mod cuff;
pub mod dropped;
pub mod ensemble;
pub mod fastening;
pub mod frames;
pub mod grading;
pub mod ground;
pub mod hanging;
pub mod hem;
pub mod hosiery;
pub mod loose;
pub mod oblique;
pub mod orientation;
pub mod outfit;
pub mod retention;
pub mod rise;
pub mod shape;
pub mod skirt;

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Cancelled,
    Kernel,
}

impl From<std::collections::TryReserveError> for Fault {
    fn from(_: std::collections::TryReserveError) -> Self {
        Self::Kernel
    }
}

impl From<super::seams::Error> for Fault {
    fn from(error: super::seams::Error) -> Self {
        match error {
            super::seams::Error::Cancelled => Self::Cancelled,
            super::seams::Error::Invalid => Self::Kernel,
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Arm {
    shoulder: DVec3,
    direction: DVec3,
    length: f64,
    root: DVec3,
    span: DVec3,
    rotation: DMat3,
    curve: DVec3,
    tip: f64,
    horizontal: u32,
}

#[repr(u32)]
#[derive(Clone, Copy, PartialEq)]
pub enum Grade {
    Standard,
    Extended,
    Shoulders,
}

#[repr(C)]
pub struct ShirtSource {
    pub lo: DVec3,
    pub hi: DVec3,
    pub high: f64,
    pub low: f64,
    pub cuff: f64,
    pub slope: f64,
    pub grade: Grade,
    pub low_neck: u32,
}

#[repr(C)]
#[derive(Default)]
struct ShirtFit {
    pivot: DVec3,
    scale: f64,
    pull: f64,
    extend: f64,
    hem: f64,
    bottom: f64,
    height: f64,
}

#[repr(C)]
#[derive(Default)]
pub struct CostumeSource {
    pub scale: f64,
    pub high: f64,
    pub ground: f64,
    pub height: f64,
    pub cuff: f64,
    pub head: u32,
    pub brim: u32,
    pub narrow: u32,
    pub grounded: u32,
    pub off_center: u32,
}

#[repr(C)]
#[derive(Default)]
struct CostumeFit {
    shoulder: DVec3,
    pivot: DVec3,
    collar: f64,
    pair: u32,
    hanging: u32,
    panels: u32,
}

#[repr(C)]
struct Hand {
    origin: DVec3,
    rotation: DMat3,
    target: DVec3,
}

#[repr(C)]
#[derive(Default)]
struct DrapedFit {
    pivot: DVec3,
    floor: f64,
    scale: f64,
}

blood_layout!(Arm: 216, 8, rotation: 104, direction: 24, horizontal: 208);
blood_layout!(ShirtSource: 88, 8, grade: 80, hi: 24, low_neck: 84);
blood_layout!(ShirtFit: 72, 8, hem: 48, scale: 24, height: 64);
blood_layout!(CostumeSource: 64, 8, high: 8, off_center: 56);
blood_layout!(CostumeFit: 72, 8, pivot: 24, panels: 64);
blood_layout!(Hand: 120, 8, rotation: 24, target: 96);
blood_layout!(DrapedFit: 40, 8, floor: 24, scale: 32);

blood_api! {
    fn ad_shirt_plan(
        source: &ShirtSource, points: &mut [DVec3], body: &[DVec3], joints: &[DVec3], arms: &mut [Arm],
        fit: &mut ShirtFit, page: &mut PatternPage,
    ) -> u32;
    fn ad_costume_fit(
        s: &CostumeSource, body: &[DVec3], joints: &[DVec3], hands: &[Hand],
        fixed: &[u8], points: &mut [DVec3], state: &mut CostumeState,
    ) -> u32;
    fn ad_draped_plan(
        points: &[DVec3], mask: &mut [usize], body: &[DVec3], joints: &[DVec3], floor: f64, ground: f64,
        height: f64, local: &mut [DVec3], arms: &mut [Arm], lower: &mut [DVec3],
        fit: &mut DrapedFit, page: &mut PatternPage,
    ) -> u32 as DrapedPlanCall;
}

#[repr(C)]
#[derive(Default)]
struct PatternPage {
    next: usize,
    end: usize,
}

blood_layout!(PatternPage: 16, 8, end: 8);

/// The caller checks cancellation before the first page. Between pages,
/// only strictly advancing work on the same private mesh may resume.
fn sleeve_steps(
    end: usize,
    stop: &AtomicBool,
    mut step: impl FnMut(&mut usize) -> Option<u32>,
) -> Result<bool, Fault> {
    let mut next = 0;
    loop {
        let before = next;
        match step(&mut next) {
            Some(1) if next > before && next == end => return Ok(true),
            Some(2) if next == before => return Ok(false),
            Some(3) if next > before && next < end => check(stop)?,
            _ => return Err(Fault::Kernel),
        }
    }
}

/// Measurement can need the whole workspace, or request it only after
/// accepting both sleeves. Blood owns the range and the point correspondence.
fn fit_pages(
    count: usize,
    mut output: Vec<DVec3>,
    stop: &AtomicBool,
    mut step: impl FnMut(&mut [DVec3], &mut PatternPage) -> Result<Option<u32>, Fault>,
) -> Result<Option<Vec<DVec3>>, Fault> {
    let mut page = PatternPage::default();
    loop {
        let expected = page.end;
        let status = step(&mut output, &mut page)?;
        if page.next != expected {
            return Err(Fault::Kernel);
        }
        match status {
            Some(1) if expected == count && page.end == count && output.len() == count => {
                return Ok(Some(output));
            }
            Some(2) if expected == 0 && page.end == 0 => return Ok(None),
            Some(4) if (expected + 1..=count).contains(&page.end) => (),
            _ => return Err(Fault::Kernel),
        }
        check(stop)?;
        if output.is_empty() {
            output.try_reserve_exact(count)?;
        }
        if output.len() < page.end {
            output.resize(page.end, DVec3::ZERO);
        }
    }
}

fn check(stop: &AtomicBool) -> Result<(), Fault> {
    crate::kernel::check_stop(stop, Fault::Cancelled)
}

/// Candidate scans return 1 to continue and 2 to reject the whole fit.
/// Stop before any later page can mask the first rejection or trap.
fn all_batches<I: IntoIterator>(
    stop: &AtomicBool,
    input: I,
    mut run: impl FnMut(I::Item) -> Option<u32>,
) -> Result<bool, Fault> {
    for batch in input {
        check(stop)?;
        if !candidate(run(batch))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A mandatory projection has no rejection path. Only 1 is admissible.
fn batches<I: IntoIterator>(
    stop: &AtomicBool,
    input: I,
    run: impl FnMut(I::Item) -> Option<u32>,
) -> Result<(), Fault> {
    all_batches(stop, input, run)?
        .then_some(())
        .ok_or(Fault::Kernel)
}

/// Borrow each source range and its private output together. Reserve once,
/// initialize only the current page and never expose a partial projection.
fn map_points(
    points: &[DVec3],
    batch: usize,
    stop: &AtomicBool,
    mut project: impl FnMut(std::ops::Range<usize>, &[DVec3], &mut [DVec3]) -> Option<u32>,
) -> Result<Vec<DVec3>, Fault> {
    let mut output = Vec::new();
    output.try_reserve_exact(points.len())?;
    batches(stop, points.chunks(batch), |input| {
        let start = output.len();
        let end = start + input.len();
        output.resize(end, DVec3::ZERO);
        project(start..end, input, &mut output[start..])
    })?;
    Ok(output)
}

fn candidate(result: Option<u32>) -> Result<bool, Fault> {
    match result {
        Some(1) => Ok(true),
        Some(2) => Ok(false),
        _ => Err(Fault::Kernel),
    }
}

pub fn shirt(
    source: &ShirtSource,
    input: &[DVec3],
    body: &[DVec3],
    joints: Option<[[DVec3; 3]; 2]>,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>, Fault> {
    let mut arms = [Arm::default(); 2];
    let mut fit = ShirtFit::default();
    let pending = input.to_vec();
    // A cancelled request still needs the early grade decision. An empty
    // rig stops the kernel before fitting either tube in that case.
    let start = check(stop);
    let rig = joints.filter(|_| start.is_ok());
    let rig = rig.as_slice().as_flattened().as_flattened();
    let out = fit_pages(
        input.len(),
        pending,
        stop,
        |points, page| match ad_shirt_plan(source, points, body, rig, &mut arms, &mut fit, page) {
            Some(3) if start.is_err() => Err(Fault::Cancelled),
            Some(3) => check(stop).map(|_| Some(2)),
            status => Ok(status),
        },
    )?;
    Ok(out.map(|points| (points, fit.pull)))
}

#[repr(C)]
#[derive(Default)]
struct CostumeState {
    fit: CostumeFit,
    arms: [Arm; 2],
    offsets: [DVec3; 13],
    next: usize,
}

blood_layout!(CostumeState: 824, 8, arms: 72, offsets: 504, next: 816);

/// A single unpublished outfit. Only a successful fit with protected
/// lower panels can request the separate body-surface trim pass.
pub fn costume(
    source: CostumeSource,
    points: &mut [DVec3],
    body: &[DVec3],
    joints: Option<[[DVec3; 4]; 2]>,
    hands: Option<[(DVec3, DMat3, DVec3); 2]>,
    panels: &ground::Islands,
    stop: &AtomicBool,
) -> Result<bool, Fault> {
    let joints = joints.as_slice().as_flattened().as_flattened();
    let hands = hands.map(|pair| {
        pair.map(|(origin, rotation, target)| Hand {
            origin,
            rotation,
            target,
        })
    });
    let hands = hands.as_slice().as_flattened();
    let mut fixed = Vec::new();
    let mut state = CostumeState::default();
    loop {
        check(stop)?;
        let before = state.next;
        let mask = crate::kernel::flag_bytes(&fixed);
        match ad_costume_fit(&source, body, joints, hands, mask, points, &mut state) {
            Some(1) if state.next == points.len() + 1 && fixed.is_empty() => return Ok(false),
            Some(2) if state.next == points.len() + 1 && !fixed.is_empty() => return Ok(true),
            Some(3) if before == 0 && state.next == 1 => {
                fixed = panels.panels(points, source.narrow != 0)?;
            }
            Some(4) if state.next > before && state.next <= points.len() => (),
            _ => return Err(Fault::Kernel),
        }
    }
}

pub fn draped(
    points: &[DVec3],
    mut labels: Vec<usize>,
    body: &[DVec3],
    joints: [[DVec3; 3]; 2],
    (floor, ground, height): (f64, f64, f64),
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>, Fault> {
    if points.len() != labels.len() {
        return Err(Fault::Kernel);
    }
    check(stop)?;
    let mut arms = [Arm::default(); 2];
    let out = super::seams::buffer(points.len())?;
    let mut fit = DrapedFit::default();
    let mut lower = [DVec3::ZERO; 16];
    let joints = joints.as_flattened();
    // Reuse the connectivity labels as sleeve flags until the last batch.
    fit_pages(points.len(), out, stop, |local, page| {
        Ok(DrapedPlanCall {
            points,
            mask: &mut labels,
            body,
            joints,
            floor,
            ground,
            height,
            local,
            arms: &mut arms,
            lower: &mut lower,
            fit: &mut fit,
            page,
        }
        .invoke())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeve_steps_require_progress_and_stop_before_the_next_call() {
        let stop = AtomicBool::new(false);
        for (cursor, code) in [
            (0, None),
            (0, Some(0)),
            (1, Some(1)),
            (2, Some(2)),
            (0, Some(3)),
            (2, Some(3)),
            (usize::MAX, Some(3)),
        ] {
            assert_eq!(
                sleeve_steps(2, &stop, |next| {
                    *next = cursor;
                    code
                }),
                Err(Fault::Kernel)
            );
        }
        let mut calls = 0;
        let result = sleeve_steps(2, &stop, |next| {
            calls += 1;
            *next += 1;
            stop.store(true, Ordering::Relaxed);
            Some(3)
        });
        assert_eq!(result, Err(Fault::Cancelled));
        assert_eq!(calls, 1);
    }

    #[test]
    fn pending_sleeves_require_contiguous_progress_and_never_publish_an_incomplete_page() {
        let stop = AtomicBool::new(false);
        for (next, end, status) in [
            (0, 0, None),
            (0, 0, Some(0)),
            (0, 0, Some(1)),
            (0, 0, Some(4)),
            (0, 3, Some(4)),
            (1, 1, Some(4)),
            (0, 1, Some(2)),
            (0, 1, Some(3)),
        ] {
            let result = fit_pages(2, Vec::new(), &stop, |_, page| {
                *page = PatternPage { next, end };
                Ok(status)
            });
            assert_eq!(result, Err(Fault::Kernel));
        }
        for status in [None, Some(1), Some(2), Some(4)] {
            let result = fit_pages(2, Vec::new(), &stop, |out, page| {
                if out.is_empty() {
                    page.end = 1;
                    return Ok(Some(4));
                }
                assert_eq!(out, &[DVec3::ZERO]);
                out[0] = DVec3::X;
                page.next = 1;
                Ok(status)
            });
            assert_eq!(result, Err(Fault::Kernel));
        }
        let mut calls = 0;
        let interrupted = fit_pages(2, Vec::new(), &stop, |out, page| {
            calls += 1;
            if !out.is_empty() {
                out[0] = DVec3::X;
                stop.store(true, Ordering::Relaxed);
            }
            page.next = page.end;
            page.end += 1;
            Ok(Some(4))
        });
        assert_eq!(interrupted, Err(Fault::Cancelled));
        assert_eq!(calls, 2);
    }

    #[test]
    fn projections_keep_exact_tail_and_abort_between_batches() {
        let stop = AtomicBool::new(false);
        let points: Vec<_> = (0..2049).map(|i| DVec3::splat(i as f64)).collect();
        let mut pages = Vec::new();
        let out = map_points(&points, 1024, &stop, |rows, input, output| {
            assert_eq!(input, &points[rows.clone()]);
            assert!(output.iter().all(|p| *p == DVec3::ZERO));
            output.copy_from_slice(input);
            pages.push(rows);
            Some(1)
        })
        .unwrap();
        assert_eq!(out, points);
        assert_eq!(pages, [0..1024, 1024..2048, 2048..2049]);

        let mut calls = 0;
        let interrupted = map_points(&points, 1024, &stop, |_, _, _| {
            calls += 1;
            stop.store(true, Ordering::Relaxed);
            Some(1)
        });
        assert_eq!(interrupted, Err(Fault::Cancelled));
        assert_eq!(calls, 1);
        assert_eq!(
            batches(&stop, std::iter::empty::<()>(), |_| unreachable!()),
            Ok(())
        );
    }

    #[test]
    fn candidate_batches_stop_at_the_first_decision() {
        for (status, expected) in [
            (Some(1), Err(Fault::Cancelled)),
            (Some(2), Ok(false)),
            (Some(0), Err(Fault::Kernel)),
            (Some(3), Err(Fault::Kernel)),
            (None, Err(Fault::Kernel)),
        ] {
            let stop = AtomicBool::new(false);
            let mut visits = Vec::new();
            let result = all_batches(&stop, 0..4, |i| {
                visits.push(i);
                if i == 0 {
                    return Some(1);
                }
                stop.store(true, Ordering::Relaxed);
                status
            });
            assert_eq!(result, expected);
            assert_eq!(visits, [0, 1]);
            assert_eq!(all_batches(&stop, 0..0, |_| unreachable!()), Ok(true));
        }
    }

    #[test]
    fn required_batches_never_treat_a_decline_or_trap_as_success() {
        for failure in [None, Some(0), Some(2), Some(u32::MAX)] {
            let stop = AtomicBool::new(false);
            let mut steps = 0;
            let result = batches(&stop, 0..3, |i| {
                steps += 1;
                if i == 0 {
                    return Some(1);
                }
                stop.store(true, Ordering::Relaxed);
                failure
            });
            assert_eq!(result, Err(Fault::Kernel));
            assert_eq!(steps, 2);
        }
        assert_eq!(candidate(Some(2)), Ok(false));
        assert_eq!(
            Fault::from(crate::kernel::seams::Error::Cancelled),
            Fault::Cancelled
        );
        let error = Vec::<u32>::new().try_reserve_exact(usize::MAX).unwrap_err();
        assert_eq!(Fault::from(error), Fault::Kernel);
    }

    #[test]
    fn shirt_seams_cross_batches_and_cancel_before_writing() {
        let source = ShirtSource {
            lo: DVec3::new(-1., -1.4, -0.225),
            hi: DVec3::new(1., 0., 0.225),
            high: 0.852,
            low: 0.44,
            cuff: 0.58,
            slope: 0.,
            grade: Grade::Standard,
            low_neck: 1,
        };
        let body = [DVec3::ZERO, DVec3::Y * 1.75];
        let rig = [[
            DVec3::new(0.15, 1.40, 0.),
            DVec3::new(0.37, 1.12, -0.03),
            DVec3::new(0.50, 0.95, 0.01),
        ]; 2];
        let seam = DVec3::new(1., -0.18, 0.);
        let mut points = vec![seam; 1025];
        for (i, sign) in [-1., 1.].into_iter().enumerate() {
            points[i * 3] = DVec3::new(0.38 * sign, -0.18, 0.);
            points[i * 3 + 1] = DVec3::new(0.69 * sign, -0.18, 0.02);
            points[i * 3 + 2] = DVec3::new(sign, -0.18, 0.);
        }
        points[6..12].fill(DVec3::new(0.38, 0., 0.));
        points[12] = DVec3::new(0., -1.4, -0.225);
        points[13] = DVec3::new(0., -1.4, 0.225);
        let original = points.clone();
        let stop = AtomicBool::new(true);
        assert_eq!(
            shirt(&source, &points, &body, Some(rig), &stop),
            Err(Fault::Cancelled)
        );
        assert_eq!(points, original);
        stop.store(false, Ordering::Relaxed);
        let (points, pull) = shirt(&source, &points, &body, Some(rig), &stop)
            .unwrap()
            .unwrap();
        assert_eq!(pull, 0.21);
        assert_ne!(points[1023], seam);
        assert_eq!(points[1023], points[1024]);
        assert_eq!(
            draped(&original, vec![0; 1024], &[], rig, (0.1, 0., 1.75), &stop),
            Err(Fault::Kernel)
        );
    }
}
