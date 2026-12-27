//! Partial row measurements are local to a single fit. Every scan checks
//! cancellation between chunks, and distinguishes no passage from a trap.
use super::super::dress::Body;
use super::{Fault, check, grading::Rows, invoke};
use glam::{DVec2, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
struct Hole {
    low: DVec2,
    high: DVec2,
    pivot: DVec2,
    radius: f64,
    sectors: u64,
}

#[repr(C)]
#[derive(Default)]
struct SkirtPlan {
    hole: Hole,
    grid: [f64; 25],
    line: [DVec2; 15],
    previous: DVec2,
    waist: f64,
    low: f64,
    high: f64,
    cursor: usize,
    row: u32,
    pass: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Oval {
    pub mid: DVec2,
    pub radius: DVec2,
}

#[repr(C)]
pub struct Range {
    pub source: Body,
    pub body: Body,
    pub low: f64,
    pub high: f64,
}

blood_layout!(Hole: 64, 8, high: 16, pivot: 32, radius: 48, sectors: 56);
blood_layout!(SkirtPlan: 560, 8, cursor: 544, grid: 64, pass: 556);
blood_layout!(Body: 32, 8);
blood_layout!(Range: 80, 8, body: 32, low: 64, high: 72);
blood_layout!(Oval: 32, 8, radius: 16);

blood_api! {
    fn ad_skirt_plan(
        source: &Body, points: &[DVec2], offsets: &[usize], split: u32, plan: &mut SkirtPlan,
    ) -> u32;
    fn ad_skirt_map(
        range: &Range, line: &[DVec2], waist: f64, trunk: &[Oval], points: &mut [DVec3],
    ) -> u32;
}

impl SkirtPlan {
    fn scan(
        &mut self,
        source: &Body,
        rows: &Rows,
        split: bool,
        stop: &AtomicBool,
    ) -> Result<bool, Fault> {
        loop {
            check(stop)?;
            match ad_skirt_plan(source, &rows.values, &rows.offsets, split.into(), self) {
                Some(status @ (1 | 2)) => {
                    check(stop)?;
                    return Ok(status == 1);
                }
                Some(3) => (),
                _ => return Err(Fault::Kernel),
            }
        }
    }
}

/// Decide this before sampling the body. An outfit bypasses skirt registration.
pub fn outfit(source: Body, rows: &Rows, stop: &AtomicBool) -> Result<Option<(f64, f64)>, Fault> {
    let mut plan = SkirtPlan::default();
    Ok(plan
        .scan(&source, rows, true, stop)?
        .then_some((plan.low, plan.high)))
}

impl Range {
    /// Consume the private upright coordinates. No partial fit escapes if
    /// either the waist search or a later projection is cancelled.
    pub fn fit(
        &self,
        rows: &Rows,
        trunk: &[Oval],
        mut points: Vec<DVec3>,
        stop: &AtomicBool,
    ) -> Result<Option<Vec<DVec3>>, Fault> {
        let mut plan = SkirtPlan::default();
        if !plan.scan(&self.source, rows, false, stop)? {
            return Ok(None);
        }
        super::batches(stop, points.chunks_mut(2048), |batch| {
            ad_skirt_map(self, &plan.line, plan.waist, trunk, batch)
        })?;
        check(stop)?;
        Ok(Some(points))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn centre(
        row: &[DVec2],
        previous: DVec2,
        stop: &AtomicBool,
    ) -> Result<Option<(DVec2, f64)>, Fault> {
        let rows = (0..121).map(|_| row.to_vec()).collect();
        let body = Body {
            origin: DVec3::ZERO,
            height: 1.,
        };
        let mut plan = SkirtPlan {
            previous,
            ..Default::default()
        };
        Ok(plan
            .scan(&body, &rows, false, stop)?
            .then_some((plan.line[14], plan.waist)))
    }

    #[test]
    fn a_deep_pleat_does_not_determine_the_walking_channel() {
        let shift = DVec2::new(0.02, -0.04);
        let mut row = (0..128)
            .map(|i| {
                let p = DVec2::from_angle(f64::from(i) * std::f64::consts::TAU / 128.);
                shift + DVec2::new(0.15, 0.10) * p
            })
            .collect::<Vec<_>>();
        let mut open = row[..50].to_vec();
        row.push(shift + DVec2::Y * 0.29);
        let stop = AtomicBool::new(false);
        let (axis, radius) = centre(&row, shift, &stop).unwrap().unwrap();
        assert!(axis.distance(shift) < 0.02);
        assert!(radius > 0.08);
        open.push(shift + DVec2::Y * 0.29);
        assert!(centre(&open, shift, &stop).unwrap().is_none());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(centre(&row, shift, &stop), Err(Fault::Cancelled));
    }

    #[test]
    fn registration_reuses_the_private_draft_and_discards_a_failed_late_page() {
        let body = Body {
            origin: DVec3::ZERO,
            height: 1.,
        };
        let range = Range {
            source: body,
            body,
            low: 0.226,
            high: 0.57,
        };
        let stop = AtomicBool::new(false);
        let row: Vec<_> = (0..32)
            .map(|i| DVec2::from_angle(f64::from(i) * std::f64::consts::TAU / 32.) * 0.15)
            .collect();
        let rows = std::iter::repeat_n(row, 121).collect();
        let table = [Oval {
            mid: DVec2::ZERO,
            radius: DVec2::ONE,
        }; 121];
        let points = vec![DVec3::Y; 4097];
        let address = points.as_ptr();
        let mut fitted = range.fit(&rows, &table, points, &stop).unwrap().unwrap();
        assert_eq!(fitted.as_ptr(), address);
        assert!(fitted.iter().all(|p| p.y == 0.57));
        fitted[4096].z = f64::NAN;
        assert_eq!(range.fit(&rows, &table, fitted, &stop), Err(Fault::Kernel));
        assert_eq!(outfit(body, &Rows::default(), &stop), Err(Fault::Kernel));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(outfit(body, &rows, &stop), Err(Fault::Cancelled));
        assert_eq!(
            range.fit(&rows, &table, vec![], &stop),
            Err(Fault::Cancelled)
        );
    }
}
