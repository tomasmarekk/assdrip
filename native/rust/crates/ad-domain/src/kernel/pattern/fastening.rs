//! A positive detection is usable only after checking every triangle.
//! Apply the transform to a private registration copy.
use super::{Fault, candidate, check, invoke};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
#[repr(C)]
pub struct Fastening {
    split: f64,
    origin: DVec3,
    anchor: DVec3,
    scale: f64,
}

blood_layout!(Fastening: 64, 8, scale: 56, origin: 8, anchor: 32);

blood_api! {
    fn ad_fastening_plan(
        points: &[DVec3], upper: u32, item: &mut Fastening,
    ) -> u32;
    fn ad_fastening_faces(
        item: &Fastening, points: &[DVec3], faces: &[Face], total: usize, count: &mut usize,
    ) -> u32;
    fn ad_fastening_apply(
        item: &Fastening, points: &mut [DVec3],
    ) -> u32;
}

impl Fastening {
    pub fn detect(mesh: &Mesh, upper: bool, stop: &AtomicBool) -> Result<Option<Self>, Fault> {
        check(stop)?;
        let points = &mesh.positions;
        let mut item = Self::default();
        // SAFETY: the pending transform is disjoint from the borrowed input.
        if !candidate(ad_fastening_plan(points, upper.into(), &mut item))? {
            return Ok(None);
        }
        let mut count = 0;
        let accepted = super::all_batches(stop, mesh.faces.chunks(2048), |faces| {
            ad_fastening_faces(&item, points, faces, mesh.faces.len(), &mut count)
        })?;
        Ok((accepted && count > 0).then_some(item))
    }

    pub fn apply(&self, mesh: &Mesh, stop: &AtomicBool) -> Result<Mesh, Fault> {
        check(stop)?;
        let mut copy = mesh.clone();
        super::batches(stop, copy.positions.chunks_mut(4096), |points| {
            ad_fastening_apply(self, points)
        })?;
        Ok(copy)
    }
}
