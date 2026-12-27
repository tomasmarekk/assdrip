//! Leg sections and skin samples stay in source order. The temporary
//! connectivity forest is discarded after the leg and skirt mask is built.
use super::super::{nearest::Index, refit::Node};
use super::{
    Fault, check, hem, invoke,
    skirt::{Oval, Range},
};
use crate::{Face, Influence, Mesh, Skin};
use glam::{DMat3, DVec2, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Clone, Copy)]
struct Bounds {
    low: DVec2,
    high: DVec2,
}
#[repr(C)]
#[derive(Default)]
pub struct HosieryScan {
    pub low: f64,
    high: f64,
    bottom: f64,
    top: f64,
    pub hem: f64,
    seen: u64,
    next: u64,
    pass: u32,
    found: u32,
}
blood_layout!(HosieryScan: 64, 8, high: 8, bottom: 16, top: 24, hem: 32, seen: 40, next: 48, pass: 56, found: 60);
blood_layout!(Bounds: 32, 8, high: 16);
blood_layout!(Node: 80, 8);

blood_api! {
    fn ad_hosiery_map(
        range: &Range, span: &HosieryScan, gap: f64, source: &[Oval], body: &[Oval],
        points: &[DVec3], target: &mut [DVec3],
    ) -> u32;
    fn ad_hosiery_parts(
        points: &[DVec3], lo: &DVec3, hi: &DVec3, axis: &DMat3, faces: &[Face],
        seam: &[usize], scan: &mut HosieryScan, parent: &mut [usize], bands: &mut [Bounds], parts: &mut [u8],
    ) -> u32 as HosieryPartsCall;
    fn ad_hosiery_bind(
        skin: &Index, offsets: &[u32],
        body: &[Influence], points: &[DVec3], stocking: &[u8], existing: &[u32], rows: &[Influence],
        limit: usize, output: &mut [Influence], ends: &mut [u32],
    ) -> u32 as HosieryBindCall;
}

pub fn detect(
    mesh: &Mesh,
    lo: DVec3,
    hi: DVec3,
    up: DMat3,
    (low, high): (f64, f64),
    seams: impl FnOnce() -> Result<Vec<usize>, crate::kernel::GeometryError>,
    stop: &AtomicBool,
) -> Result<Option<(Vec<u8>, HosieryScan)>, Fault> {
    let n = mesh.positions.len();
    if n == 0 {
        return Ok(None);
    }
    let mut scan = HosieryScan {
        low,
        high,
        ..HosieryScan::default()
    };
    let mut pending = Some(seams);
    let (mut seam, mut parent, mut bands, mut parts) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    loop {
        check(stop)?;
        let before = (scan.pass, scan.next);
        let call = HosieryPartsCall {
            points: &mesh.positions,
            lo: &lo,
            hi: &hi,
            axis: &up,
            faces: &mesh.faces,
            seam: &seam,
            scan: &mut scan,
            parent: &mut parent,
            bands: &mut bands,
            parts: &mut parts,
        };
        match call.invoke() {
            Some(1) if scan.pass == 4 && parts.len() == n => return Ok(Some((parts, scan))),
            Some(2) => return Ok(None),
            Some(3) => {
                check(stop)?;
                seam = pending.take().ok_or(Fault::Kernel)?()?;
                check(stop)?;
                parent.try_reserve_exact(n)?;
                parent.extend(0..n);
                bands = crate::kernel::filled(
                    n,
                    Bounds {
                        low: DVec2::INFINITY,
                        high: DVec2::NEG_INFINITY,
                    },
                )
                .ok_or(Fault::Kernel)?;
                parts = crate::kernel::seams::buffer(n)?;
            }
            Some(4) if (scan.pass, scan.next) > before => (),
            _ => return Err(Fault::Kernel),
        }
    }
}

pub fn place(
    range: &Range,
    span: &HosieryScan,
    gap: f64,
    [source, body]: [&[Oval]; 2],
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>, Fault> {
    super::map_points(points, 2048, stop, |_, p, out| {
        ad_hosiery_map(range, span, gap, source, body, p, out)
    })
}

pub fn bind(
    s: Index<'_>,
    body: &Skin,
    mesh: &Mesh,
    stocking: &[u8],
    limit: usize,
    stop: &AtomicBool,
) -> Result<Skin, Fault> {
    if stocking.len() != mesh.positions.len() {
        return Err(Fault::Kernel);
    }
    hem::rebuild(
        &mesh.skin,
        stocking.len(),
        limit,
        256,
        stop,
        |rows, offsets, out, ends| {
            let p = &mesh.positions[rows.clone()];
            HosieryBindCall {
                skin: &s,
                offsets: &body.offsets,
                body: &body.influences,
                points: p,
                stocking: &stocking[rows],
                existing: offsets,
                rows: &mesh.skin.influences,
                limit,
                output: out,
                ends,
            }
            .invoke()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn only_a_complete_pair_requests_seams_and_cancellation_discards_that_request() {
        let stop = AtomicBool::new(false);
        let mut mesh = Mesh {
            positions: vec![DVec3::new(-0.1, 0., 0.); 4097],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        for i in 0..5 {
            mesh.positions[i] = DVec3::new(-0.1, i as f64 * 0.1 + 0.01, 0.);
            mesh.positions[i + 5] = DVec3::new(0.1, i as f64 * 0.1 + 0.01, 0.);
        }
        use crate::kernel::GeometryError;
        let classify = |mesh: &Mesh, seams: &dyn Fn() -> Result<Vec<usize>, GeometryError>| {
            detect(
                mesh,
                DVec3::new(-0.2, 0., -0.1),
                DVec3::new(0.2, 1., 0.1),
                DMat3::IDENTITY,
                (0.226, 0.57),
                seams,
                &stop,
            )
        };
        mesh.positions[4096].x = 0.;
        assert!(matches!(
            classify(&mesh, &|| panic!("early allocation")),
            Ok(None)
        ));
        mesh.positions[4096].x = -0.1;
        assert!(matches!(
            classify(&mesh, &|| Ok(Vec::new())),
            Err(Fault::Kernel)
        ));
        assert!(matches!(
            classify(&mesh, &|| Err(GeometryError::Invalid)),
            Err(Fault::Kernel)
        ));
        assert!(matches!(
            classify(&mesh, &|| Err(GeometryError::Cancelled)),
            Err(Fault::Cancelled)
        ));
        assert!(matches!(
            classify(&mesh, &|| {
                stop.store(true, Ordering::Relaxed);
                Ok(Vec::new())
            }),
            Err(Fault::Cancelled)
        ));
        assert!(matches!(
            classify(&mesh, &|| panic!("cancelled")),
            Err(Fault::Cancelled)
        ));
    }
}
