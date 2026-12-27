//! Borrow-only adapters for belts, ties and backpack straps. All tentative
//! positions remain private until the last batch succeeds.
use super::invoke;
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

#[cfg(test)]
const BATCH: usize = 2048;

#[derive(Default)]
#[repr(C)]
pub struct BandFrame {
    pub turn: DMat3,
    pub origin: DVec3,
    pub width: f64,
    pub depth: f64,
    seat: DVec3,
    fit: DVec3,
}

#[derive(Default)]
#[repr(C)]
pub struct PackFrame {
    pub turn: DMat3,
    mid: DVec3,
    offset: DVec3,
    origin: DVec3,
    height: f64,
    depth: f64,
    scale: f64,
    mode: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StrapSpan {
    lo: DVec3,
    hi: DVec3,
}

blood_layout!(BandFrame: 160, 8, seat: 112, origin: 72, fit: 136);
blood_layout!(PackFrame: 176, 8, mode: 168, mid: 72);
blood_layout!(StrapSpan: 48, 8, hi: 24);

blood_api! {
    fn ad_pack_apply(
        frame: &PackFrame, ids: &[usize], spans: &mut [StrapSpan],
        points: &mut [DVec3], stop: &AtomicBool,
    ) -> usize;
    fn ad_band_scan(
        source: &[DVec3], lo: &DVec3, hi: &DVec3, tie: u32, frame: &mut BandFrame,
        body: &[DVec3], joint: &DVec3, height: f64, points: &mut [DVec3], stop: &AtomicBool,
    ) -> u32 as BandScanCall;
}

pub use crate::kernel::GeometryError as Failure;

type Result<T> = std::result::Result<T, Failure>;

/// Do not publish a partially written draft, including a complete first
/// pass if the second pass never finished.
fn project(
    mut points: Vec<DVec3>,
    slots: usize,
    apply: impl FnOnce(&mut [DVec3]) -> Option<usize>,
) -> Result<Vec<DVec3>> {
    let end = points.len().checked_add(slots).ok_or(Failure::Invalid)?;
    if end == 0 {
        return Ok(points);
    }
    match apply(&mut points) {
        Some(usize::MAX) => Err(Failure::Cancelled),
        Some(done) if done == end => Ok(points),
        _ => Err(Failure::Invalid),
    }
}

fn recognized(code: Option<u32>) -> Result<bool> {
    match code {
        Some(1) => Ok(true),
        Some(2) => Ok(false),
        Some(3) => Err(Failure::Cancelled),
        _ => Err(Failure::Invalid),
    }
}

impl BandFrame {
    pub fn measure(
        points: &[DVec3],
        tie: bool,
        lo: DVec3,
        hi: DVec3,
        stop: &AtomicBool,
    ) -> Result<Option<Self>> {
        let mut frame = Self::default();
        let reply = BandScanCall {
            source: points,
            lo: &lo,
            hi: &hi,
            tie: tie.into(),
            frame: &mut frame,
            body: &[],
            joint: &DVec3::ZERO,
            height: 0.,
            points: &mut [],
            stop,
        }
        .invoke();
        Ok(recognized(reply)?.then_some(frame))
    }

    pub fn place(
        mut self,
        points: &[DVec3],
        body: &[DVec3],
        joint: DVec3,
        height: f64,
        tie: bool,
        stop: &AtomicBool,
    ) -> Result<Option<Vec<DVec3>>> {
        if height <= 0. {
            return Err(Failure::Invalid);
        }
        let mut out = super::reserved(points.len()).map_err(|_| Failure::Invalid)?;
        out.extend_from_slice(points);
        let reply = BandScanCall {
            source: &[],
            lo: &DVec3::ZERO,
            hi: &DVec3::ZERO,
            tie: tie.into(),
            frame: &mut self,
            body,
            joint: &joint,
            height,
            points: &mut out,
            stop,
        }
        .invoke();
        Ok(recognized(reply)?.then_some(out))
    }
}

impl PackFrame {
    pub(super) fn valid(&self) -> bool {
        (1..=3).contains(&self.mode)
            && self.turn.is_finite()
            && (self.turn.determinant() - 1.).abs() <= 1e-8
            && self.mid.is_finite()
            && self.offset.is_finite()
            && self.origin.is_finite()
            && self.height.is_finite()
            && self.height > 0.
            && self.scale.is_finite()
            && self.scale > 0.
            && self.depth.is_finite()
    }

    pub fn needs_islands(&self) -> bool {
        self.mode == 3
    }

    pub fn place(
        &self,
        points: Vec<DVec3>,
        ids: &[usize],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        if !self.needs_islands() || ids.len() != points.len() {
            return Err(Failure::Invalid);
        }
        let empty = StrapSpan {
            lo: DVec3::INFINITY,
            hi: DVec3::NEG_INFINITY,
        };
        let mut spans = super::filled(points.len(), empty).ok_or(Failure::Invalid)?;
        project(points, spans.len(), |draft| {
            ad_pack_apply(self, ids, &mut spans, draft, stop)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn only_a_complete_projection_can_publish() {
        let source = [DVec3::X; BATCH + 1];
        for reply in [
            None,
            Some(0),
            Some(BATCH),
            Some(BATCH + 2),
            Some(usize::MAX - 1),
        ] {
            let result = project(source.to_vec(), 0, |draft| {
                draft[0] = DVec3::Y;
                reply
            });
            assert_eq!(result, Err(Failure::Invalid));
            assert_eq!(source[0], DVec3::X);
        }
        let result = project(source.to_vec(), source.len(), |draft| {
            draft[0] = DVec3::Y;
            Some(usize::MAX)
        });
        assert_eq!(result, Err(Failure::Cancelled));
        assert_eq!(source[0], DVec3::X);
        assert_eq!(
            project(source.to_vec(), source.len(), |_| Some(source.len())),
            Err(Failure::Invalid)
        );
        assert_eq!(project(Vec::new(), 0, |_| unreachable!()), Ok(Vec::new()));
    }

    #[test]
    fn folded_straps_check_identity_before_stop_and_validate_the_last_page() {
        let frame = PackFrame {
            mode: 3,
            height: 1.0,
            scale: 1.0,
            ..Default::default()
        };
        let points = [DVec3::X; BATCH + 1];
        let mut ids = [0; BATCH + 1];
        ids[BATCH] = points.len();
        let stop = AtomicBool::new(true);
        assert_eq!(
            frame.place(points.to_vec(), &[], &stop),
            Err(Failure::Invalid)
        );
        assert_eq!(
            frame.place(points.to_vec(), &ids, &stop),
            Err(Failure::Cancelled)
        );
        stop.store(false, Ordering::Relaxed);
        assert_eq!(
            frame.place(points.to_vec(), &ids, &stop),
            Err(Failure::Invalid)
        );
        assert_eq!(points[0], DVec3::X);
        ids[BATCH] = BATCH;
        assert_eq!(frame.place(points.to_vec(), &ids, &stop).unwrap(), points);
    }
}
