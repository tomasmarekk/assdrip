//! Rigid glove registration against a borrowed, oriented body surface.
use super::{DVec3, Index, OutlineError, invoke};
use glam::DMat3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
pub struct WristFrame {
    pub root: DVec3,
    pub frame: DMat3,
    pub mid: DVec3,
    pub size: DVec3,
    pub span: f64,
    pub length: f64,
}

#[derive(Default)]
#[repr(C)]
struct WristFit {
    turn: DMat3,
    pivot: DVec3,
    shift: DVec3,
    best: f64,
    step: usize,
}

blood_layout!(WristFrame: 160, 8, span: 144, frame: 24, length: 152);
blood_layout!(WristFit: 136, 8, step: 128, pivot: 72, shift: 96, best: 120);

blood_api! {
    fn ad_glove_seat(
        skin: &Index,
        points: &[DVec3], hand: &WristFrame, fit: &mut WristFit, output: &mut [DVec3],
    ) -> u32 as SeatCall;
}

impl WristFrame {
    pub fn seat(
        &self,
        s: Index<'_>,
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Option<Vec<DVec3>>, OutlineError> {
        let mut fit = WristFit::default();
        let mut out = Vec::new();
        let last = 7 + points.len().div_ceil(8192);
        for step in 1..=last {
            OutlineError::check(stop)?;
            if step == 8 {
                out = crate::kernel::seams::buffer(points.len())
                    .map_err(|_| OutlineError::Invalid)?;
            }
            let status = SeatCall {
                skin: &s,
                points,
                hand: self,
                fit: &mut fit,
                output: &mut out,
            }
            .invoke();
            match status {
                Some(1) if step == 5 => return Ok(None),
                Some(3) if step < last && fit.step == step => continue,
                Some(2) if step == last && fit.step == step && fit.best.is_finite() => {
                    OutlineError::check(stop)?;
                    return Ok(Some(out));
                }
                _ => return Err(OutlineError::Invalid),
            }
        }
        Err(OutlineError::Invalid)
    }
}
