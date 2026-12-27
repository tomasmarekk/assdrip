//! Fit local sleeve cells, repair connected folds and apply joint allowances.
//! All APIs receive exclusive scratch buffers or return a new allocation.
use super::{contact::FacePair, intersections::SelfHit, invoke, nearest::Index, seams::Error};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
#[repr(C)]
struct FoldPass {
    attempts: u32,
    phase: u32,
}
blood_layout!(FoldPass: 8, 4, phase: 4);

blood_api! {
    fn ad_shape_sleeve(
        source: &[DVec3], points: &mut [DVec3], faces: &[Face], center: f64, height: f64,
        stop: &AtomicBool, strain: &mut [f64],
    ) -> u32;
    fn ad_contour_allowance(
        skin: &Index, joints: &[DVec3], height: f64, gap: f64, cancelled: u8, points: &mut [DVec3],
    ) -> u32;
    fn ad_shape_folds(
        source: &[DVec3], faces: &[Face], locked: &[u8], ordered: &[FacePair], hits: &[SelfHit],
        present: &mut [u8], parent: &mut [usize], desired: &[DVec3], next: &mut [usize],
        points: &mut [DVec3], plan: &mut FoldPass,
    ) -> u32 as FoldCall;
}

/// The visitor streams nonempty pages from a complete, ordered BVH scan.
/// Any scan error takes precedence over a malformed page. Never lend mutable
/// positions to the kernel until the visitor has successfully returned.
pub fn fit_patches<E>(
    mesh: &Mesh,
    points: &mut [DVec3],
    desired: Option<&[DVec3]>,
    fixed: Option<&[bool]>,
    mut parent: Vec<usize>,
    ordered: &[FacePair],
    mut inspect: impl FnMut(&[DVec3], &mut dyn FnMut(&[SelfHit])) -> Result<(), E>,
) -> Result<Option<bool>, E> {
    let mut plan = FoldPass::default();
    let mut present = vec![0; if fixed.is_none() { ordered.len() } else { 0 }];
    let mut next = Vec::new();
    let mut goal = Vec::new();
    let mut advance =
        |hits: &[SelfHit], desired: &[DVec3], next: &mut [usize], points: &mut [DVec3]| {
            FoldCall {
                source: &mesh.positions,
                faces: &mesh.faces,
                locked: super::flag_bytes(fixed.unwrap_or_default()),
                ordered,
                hits,
                present: &mut present,
                parent: &mut parent,
                desired,
                next,
                points,
                plan: &mut plan,
            }
            .invoke()
        };
    loop {
        let mut valid = true;
        inspect(points, &mut |hits| {
            valid = valid && !hits.is_empty() && advance(hits, &[], &mut [], &mut []) == Some(1);
        })?;
        if !valid {
            return Ok(None);
        }
        loop {
            match advance(&[], desired.unwrap_or(&goal), &mut next, points) {
                Some(2) if next.is_empty() && !points.is_empty() => {
                    next.resize(points.len(), 0);
                    if desired.is_none() {
                        goal.extend_from_slice(points);
                    }
                }
                Some(3) => break,
                Some(4) => return Ok(Some(true)),
                Some(5) => return Ok(Some(false)),
                _ => return Ok(None),
            }
        }
    }
}

/// Report strain before and after the fit. Only a complete, accepted
/// candidate replaces the points.
pub fn regularize(
    source: &[DVec3],
    points: &mut [DVec3],
    faces: &[Face],
    center: f64,
    height: f64,
    stop: &AtomicBool,
) -> Result<(f64, f64), Error> {
    let mut strain = [0.0; 2];
    match ad_shape_sleeve(source, points, faces, center, height, stop, &mut strain) {
        Some(1 | 2) => Ok((strain[0], strain[1])),
        Some(3) => Err(Error::Cancelled),
        _ => Err(Error::Invalid),
    }
}

/// Borrow a shoulder pair or both knees and a hip. A skipped margin
/// needs no further calls, even when the editor has requested a stop.
pub fn allowance(
    skin: &Index<'_>,
    joints: &[DVec3],
    height: f64,
    gap: f64,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<(), Error> {
    for points in points.chunks_mut(if joints.len() == 2 { 1024 } else { 512 }) {
        let cancelled = stop.load(Ordering::Relaxed);
        match ad_contour_allowance(skin, joints, height, gap, cancelled.into(), points) {
            Some(1) if !cancelled => (),
            Some(2) => return Ok(()),
            Some(3) if cancelled => return Err(Error::Cancelled),
            _ => return Err(Error::Invalid),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;

    #[test]
    fn joints_skip_cancellation_only_when_there_is_no_margin_to_adjust() {
        let stop = AtomicBool::new(true);
        let mut points = vec![DVec3::Z; 1025];
        let skin = Index::default();
        let p = DVec3::ZERO;
        assert_eq!(
            allowance(&skin, &[p, p], 1., 0.016, &mut points, &stop),
            Ok(())
        );
        assert_eq!(
            allowance(&skin, &[p, DVec3::X], 1., 0.016, &mut points, &stop),
            Err(Error::Cancelled)
        );
        assert_eq!(
            allowance(&skin, &[p, p, p], 0., 0., &mut points, &stop),
            Ok(())
        );
        assert_eq!(
            allowance(&skin, &[p, p, DVec3::Y], 0., 0., &mut points, &stop),
            Err(Error::Cancelled)
        );
        assert!(points.iter().all(|&p| p == DVec3::Z));
    }

    #[test]
    fn sleeve_fit_skips_empty_work_and_only_publishes_an_accepted_result() {
        let source = [DVec3::X, DVec3::X + DVec3::Y, DVec3::X + DVec3::Y * 0.001];
        let mut points = source;
        points[2].z = 0.2;
        let original = points;
        let faces = [Face {
            vertices: [VertexId(0), VertexId(1), VertexId(2)],
            slot: 0,
        }];
        let stop = AtomicBool::new(true);
        assert_eq!(
            regularize(&source, &mut points, &[], 0., 1., &stop),
            Ok((1., 1.))
        );
        assert_eq!(
            regularize(&source, &mut points, &faces, 0., 1., &stop),
            Err(Error::Cancelled)
        );
        assert_eq!(points, original);
        stop.store(false, Ordering::Relaxed);
        let (before, after) = regularize(&source, &mut points, &faces, 0., 1., &stop).unwrap();
        assert!(after < before * 0.98);
        assert_ne!(points, original);
    }

    #[test]
    fn cancelled_or_malformed_sleeves_never_replace_the_points() {
        let source = [DVec3::X, DVec3::X + DVec3::Y];
        let mut points = source;
        let mut faces = vec![
            Face {
                vertices: [VertexId(0), VertexId(1), VertexId(1)],
                slot: 0,
            };
            1025
        ];
        faces[1024].vertices[2] = VertexId(2);
        for (cancel, expected) in [(true, Error::Cancelled), (false, Error::Invalid)] {
            let stop = AtomicBool::new(cancel);
            assert_eq!(
                regularize(&source, &mut points, &faces, 0., 1., &stop),
                Err(expected)
            );
            assert_eq!(points, source);
        }
    }
}
