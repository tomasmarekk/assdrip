//! Keep the pending seam forest and the ordered rise sweep private until
//! the first junction is known. Blood requests storage a page at a time.
use super::{Fault, check, invoke};
use crate::{
    Face, Mesh,
    kernel::{dress::Body, resize_buffer, seams::buffer},
};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
struct RiseScan {
    at: usize,
    used: usize,
    need: usize,
    pending: usize,
    height: f64,
    phase: u32,
    early: u32,
}

blood_layout!(RiseScan: 48, 8, used: 8, need: 16, pending: 24, height: 32, phase: 40, early: 44);
blood_layout!(Body: 32, 8);

blood_api! {
    fn ad_rise_join(
        space: &Body, body: u32, points: &[DVec3], faces: &[Face], scan: &mut RiseScan,
        roots: &mut [usize], levels: &mut [u64], sides: &mut [u8], links: &mut [u64],
    ) -> u32 as RiseCall;
}

pub fn locate(
    mesh: &Mesh,
    space: Body,
    body: bool,
    stop: &AtomicBool,
) -> Result<Option<f64>, Fault> {
    check(stop)?;
    let n = mesh.positions.len();
    if n > 5_000_000 || mesh.faces.len() > 5_000_000 {
        return Err(Fault::Kernel);
    }
    let mut roots = buffer(n)?;
    let mut levels = buffer(n)?;
    let mut sides = buffer(n)?;
    let mut links = Vec::new();
    let mut scan = RiseScan::default();
    loop {
        let before = (scan.phase, scan.at);
        let status = RiseCall {
            space: &space,
            body: body.into(),
            points: &mesh.positions,
            faces: &mesh.faces,
            scan: &mut scan,
            roots: &mut roots,
            levels: &mut levels,
            sides: &mut sides,
            links: &mut links,
        }
        .invoke();
        match status {
            Some(1)
                if before < (scan.phase, scan.at)
                    && scan.phase <= 5
                    && scan.at <= n.max(2 * mesh.faces.len())
                    && scan.need <= 2 * mesh.faces.len() =>
            {
                check(stop)?;
                if scan.need > links.len() {
                    resize_buffer(&mut links, scan.need)?;
                }
            }
            Some(2) if scan.phase == 6 => return Ok(None),
            Some(3) if scan.phase == 6 && scan.height.is_finite() => return Ok(Some(scan.height)),
            _ => return Err(Fault::Kernel),
        }
    }
}
