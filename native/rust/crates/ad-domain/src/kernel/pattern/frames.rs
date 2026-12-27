//! Two exported coordinate frames. One byte per vertex keeps a whole
//! panel on its chosen side.
use super::{Fault, candidate, ground::Islands, invoke};
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
pub struct Assembly {
    rotation: DMat3,
    center: DVec3,
    height: f64,
    bottom: f64,
    lift: f64,
    mode: u64,
}

blood_layout!(Assembly: 128, 8, mode: 120, center: 72);

blood_api! {
    fn ad_assembly_plan(
        lo: &DVec3, hi: &DVec3, fit: &mut Assembly,
    ) -> u32;
    fn ad_assembly_scan(
        points: &[DVec3], ids: &[usize], ends: &[usize], fit: &mut Assembly, labels: &mut [u8],
    ) -> u32;
    fn ad_assembly_apply(
        fit: &Assembly, labels: &[u8], points: &mut [DVec3],
    ) -> u32;
}

impl Assembly {
    pub fn plan(low: DVec3, high: DVec3) -> Result<Option<Self>, Fault> {
        let mut fit = Self::default();
        // SAFETY: all three repr(C) records are live and distinct.
        let status = ad_assembly_plan(&low, &high, &mut fit);
        Ok(candidate(status)?.then_some(fit))
    }

    pub fn scan(&mut self, points: &[DVec3], groups: &Islands) -> Result<Option<Vec<u8>>, Fault> {
        let mut labels = vec![0u8; points.len()];
        // SAFETY: all inputs have their actual slice bounds and the outputs
        // are independent. IDs and group ends are checked before indexing.
        let status = ad_assembly_scan(points, &groups.ids, &groups.ends, self, &mut labels);
        Ok(candidate(status)?.then_some(labels))
    }

    pub fn apply(
        &self,
        points: &mut [DVec3],
        labels: &[u8],
        stop: &AtomicBool,
    ) -> Result<(), Fault> {
        if labels.len() != points.len() {
            return Err(Fault::Kernel);
        }
        super::batches(
            stop,
            points.chunks_mut(4096).zip(labels.chunks(4096)),
            |(chunk, mask)| ad_assembly_apply(self, mask, chunk),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_and_invalid_assemblies_are_distinct() {
        assert_eq!(
            Assembly::plan(DVec3::NAN, DVec3::ONE).err(),
            Some(Fault::Kernel)
        );
        assert!(Assembly::plan(-DVec3::ONE, DVec3::ONE).unwrap().is_none());
        let mut fit = Assembly::plan(DVec3::new(-0.3, -0.3, -0.1), DVec3::new(0.3, 1., 0.1))
            .unwrap()
            .unwrap();
        let mut groups = Islands {
            ids: vec![1],
            ends: vec![1],
        };
        assert_eq!(fit.scan(&[DVec3::ZERO], &groups), Err(Fault::Kernel));
        groups.ids[0] = 0;
        assert_eq!(fit.scan(&[DVec3::ZERO], &groups), Ok(None));
        let mut points = [DVec3::ZERO];
        assert_eq!(
            fit.apply(&mut points, &[1], &AtomicBool::new(true)),
            Err(Fault::Cancelled)
        );
        assert_eq!(
            fit.apply(&mut points, &[0], &AtomicBool::new(false)),
            Err(Fault::Kernel)
        );
    }
}
