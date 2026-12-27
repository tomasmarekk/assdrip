//! Keep the same ADC1 packet or pose array borrowed for the whole transfer.
use super::{DMat4, invoke, matrix_scalars, matrix_scalars_mut};
use crate::{Samples, Skeleton};

#[repr(C)]
#[derive(Default)]
pub struct ClipStream {
    total: usize,
    cursor: usize,
    request: usize,
    pub bones: u32,
    pub rate_num: u32,
    pub rate_den: u32,
}

const _: () = {
    assert!(size_of::<DMat4>() == 16 * size_of::<f64>());
    assert!(align_of::<DMat4>() >= align_of::<f64>());
};
blood_layout!(ClipStream: 40, 8, cursor: 8, request: 16, bones: 24, rate_num: 28, rate_den: 32);

blood_api! {
    fn ad_clip_read(
        data: &[u8], declaration: &[u64], stream: &mut ClipStream, matrices: &mut [f64],
    ) -> u64;
    fn ad_clip_write(matrices: &[f64], inverse: &[f64], stream: &mut ClipStream, bytes: &mut [u8]) -> u64;
}

impl ClipStream {
    pub fn total(&self) -> usize {
        self.total
    }

    /// Length of the next destination in matrices (read) or bytes (write).
    pub fn request(&self) -> usize {
        self.request
    }

    pub fn read(&mut self, data: &[u8], declaration: &[u64], out: &mut [DMat4]) -> Option<u64> {
        ad_clip_read(data, declaration, self, matrix_scalars_mut(out))
    }

    pub fn write(&mut self, c: &Samples, bytes: &mut [u8]) -> Option<u64> {
        self.encode(c, &[], bytes)
    }

    fn encode(&mut self, c: &Samples, inverse: &[DMat4], bytes: &mut [u8]) -> Option<u64> {
        self.bones = c.bones;
        self.rate_num = c.rate_num;
        self.rate_den = c.rate_den;
        ad_clip_write(
            matrix_scalars(&c.globals),
            matrix_scalars(inverse),
            self,
            bytes,
        )
    }

    pub fn palette(c: &Samples, rig: &Skeleton) -> Result<Vec<u8>, &'static str> {
        // Only a nonempty rig can request GPU output. Check allocation
        // bounds before collecting binds or reserving any destination.
        if rig.0.is_empty() || c.bones as usize != rig.0.len() || c.globals.len() < rig.0.len() {
            return Err("Incompatible motion data.");
        }
        const INVALID: &str = "Invalid bone transform.";
        let inverse = super::preview::inverse_binds(rig).ok_or(INVALID)?;
        let mut bytes = c
            .globals
            .len()
            .checked_mul(64)
            .and_then(super::allocate)
            .ok_or(INVALID)?;
        (Self::default().encode(c, &inverse, &mut bytes) == Some(0))
            .then_some(bytes)
            .ok_or(INVALID)
    }
}
