//! Stable, borrowed record layout for an existing BVH and its proposed bounds.
use super::invoke;
use crate::Face;
use glam::DVec3;
use std::{ops::Range, sync::atomic::AtomicBool};

pub type Box3 = [DVec3; 2];

#[derive(Clone)]
#[repr(C)]
pub struct Node {
    pub low: DVec3,
    pub high: DVec3,
    left: usize,
    right: usize,
    start: usize,
    end: usize,
}

impl Node {
    pub fn leaf(low: DVec3, high: DVec3, range: &Range<usize>) -> Self {
        Self {
            low,
            high,
            left: 0,
            right: 0,
            start: range.start,
            end: range.end,
        }
    }

    pub fn children(&self) -> Option<(usize, usize)> {
        (self.left != 0).then_some((self.left, self.right))
    }

    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    pub fn distance_squared(&self, p: DVec3) -> f64 {
        p.distance_squared(p.clamp(self.low, self.high))
    }
}

const _: () = {
    assert!(size_of::<usize>() == size_of::<u64>());
    assert!(size_of::<Node>() == 80 && align_of::<Node>() == 8);
    assert!(std::mem::offset_of!(Node, left) == 48);
    assert!(std::mem::offset_of!(Node, start) == 64);
    assert!(size_of::<Box3>() == 48 && align_of::<Box3>() == 8);
};

blood_api! {
    fn ad_refit_surface(
        points: &[DVec3], faces: &[Face], nodes: &[Node], order: &[usize],
        boxes: &mut [Box3], output: &mut [Box3], stop: &AtomicBool,
    ) -> u64;
}

pub enum FaceError {
    InvalidInput,
    Collapsed(usize),
    Cancelled,
}

/// Only scratch may change before success. With no tree and no scratch,
/// validate a filtered surface and locate the first collapsed input face.
pub fn stage(
    points: &[DVec3],
    faces: &[Face],
    nodes: &[Node],
    order: &[usize],
    boxes: &mut [Box3],
    output: &mut [Box3],
    stop: &AtomicBool,
) -> Result<(), FaceError> {
    let status = ad_refit_surface(points, faces, nodes, order, boxes, output, stop)
        .ok_or(FaceError::InvalidInput)?;
    match status {
        1 => Ok(()),
        3 => Err(FaceError::Cancelled),
        value if value as u32 == 2 && (value >> 32) < faces.len() as u64 => {
            Err(FaceError::Collapsed((value >> 32) as usize))
        }
        _ => Err(FaceError::InvalidInput),
    }
}
