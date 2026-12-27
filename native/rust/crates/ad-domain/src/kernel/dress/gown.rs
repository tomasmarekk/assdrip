//! Shoulder registration for an open gown. Keep the optional source axis
//! distinct from an invalid kernel result and discard incomplete scans.
use super::{Body, Fault, check, invoke};
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
pub struct Source {
    lo: DVec3,
    hi: DVec3,
    axis: [DVec3; 3],
    pub low: f64,
    pub upright: f64,
    pub high: f64,
    pub cuff: f64,
    cursor: usize,
    sections: u32,
    rotated: u32,
}

blood_layout!(Source: 168, 8, cursor: 152, hi: 24, rotated: 164);

blood_api! {
    fn ad_gown_source(points: &[DVec3], fit: &mut Source,) -> u32;
    fn ad_gown_cover(body: &Body, points: &[DVec3], bands: &mut u32,) -> u32;
}

impl Source {
    pub fn scan(points: &[DVec3], stop: &AtomicBool) -> Result<Self, Fault> {
        let mut fit = Self::default();
        loop {
            check(stop)?;
            let previous = fit.cursor;
            match ad_gown_source(points, &mut fit) {
                Some(1)
                    if fit.rotated <= 1
                        && fit.low.is_finite()
                        && fit.upright.is_finite()
                        && fit.high.is_finite()
                        && fit.cuff.is_finite()
                        && fit.axis.iter().all(|p| p.is_finite()) =>
                {
                    return Ok(fit);
                }
                Some(2) if fit.cursor > previous && fit.cursor < 2 * points.len() => {}
                _ => return Err(Fault::Kernel),
            }
        }
    }

    pub fn rotation(&self) -> Option<DMat3> {
        let [x, y, z] = self.axis;
        (self.rotated == 1).then(|| DMat3::from_cols(x, y, z))
    }
}

pub fn surrounds(points: &[DVec3], body: Body, stop: &AtomicBool) -> Result<bool, Fault> {
    let mut bands = 0;
    for batch in points.chunks(8192) {
        check(stop)?;
        match ad_gown_cover(&body, batch, &mut bands) {
            Some(1) => return Ok(true),
            Some(2) => {}
            _ => return Err(Fault::Kernel),
        }
    }
    Ok(false)
}
