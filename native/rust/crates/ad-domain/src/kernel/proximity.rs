//! Scratch distance texture for Studio. Only initialized, owned memory is
//! passed to the kernel and no output is exposed after a failed pass.
use super::invoke;
use crate::{Corner, Face};
use glam::DVec3;

#[repr(C)]
#[derive(Default)]
struct Spec {
    origin: DVec3,
    pitch: f64,
    size: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Voxel {
    point: [f32; 3],
    normal: [f32; 3],
    distance2: f32,
}

#[repr(C)]
#[derive(Default)]
struct Work {
    grid: Spec,
    remaining: u64,
    cursor: u64,
}

const _: () = {
    assert!(size_of::<Work>() == 64 && std::mem::offset_of!(Work, cursor) == 56);
    assert!(size_of::<Spec>() == 48 && std::mem::offset_of!(Spec, size) == 32);
    assert!(size_of::<Voxel>() == 28 && std::mem::offset_of!(Voxel, distance2) == 24);
    assert!(size_of::<Corner>() == 60 && std::mem::offset_of!(Corner, uv) == 28);
};

blood_api! {
    fn ad_distance_texture(
        points: &[DVec3], faces: &[Face], corners: &[Corner],
        state: &mut Work, data: &mut [Voxel], out: &mut [u8],
    ) -> u32;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Bounds,
    Corners,
    Invalid,
    Budget,
    Sweep,
    Encode,
    Cancelled,
}

/// Cancellation is checked between synchronous calls, including the first
/// slice of each sweep. No callback crosses the DLL boundary.
/// The pending step also determines the error if that invocation traps.
/// Scratch storage is initialized once and never leaves this request.
pub fn texture(
    points: &[DVec3],
    faces: &[Face],
    corners: &[Corner],
    mut cancelled: impl FnMut() -> bool,
) -> Result<Vec<u8>, Failure> {
    let mut state = Work::default();
    let mut data = Vec::new();
    let mut out = Vec::new();
    let mut step = Failure::Bounds;
    loop {
        if step != Failure::Encode && cancelled() {
            return Err(Failure::Cancelled);
        }
        let before = state.cursor;
        let status = ad_distance_texture(points, faces, corners, &mut state, &mut data, &mut out);
        step = match status {
            Some(1) if step == Failure::Encode => return Ok(out),
            Some(5) => return Err(Failure::Corners),
            Some(6) => return Err(Failure::Budget),
            Some(2) => Failure::Invalid,
            Some(3) => Failure::Sweep,
            Some(4) if !data.is_empty() && out.is_empty() => {
                let bytes = 28 + data.len();
                out = super::allocate(bytes).ok_or(Failure::Encode)?;
                Failure::Encode
            }
            _ => return Err(step),
        };
        if state.cursor <= before {
            return Err(step);
        }
        if before == 0 {
            let n = state
                .grid
                .size
                .into_iter()
                .try_fold(1usize, |n, d| n.checked_mul(d as usize))
                .filter(|n| (1..=1_800_000).contains(n))
                .ok_or(Failure::Bounds)?;
            data = super::filled(
                n,
                Voxel {
                    point: [0.; 3],
                    normal: [0.; 3],
                    distance2: f32::INFINITY,
                },
            )
            .ok_or(Failure::Bounds)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;
    use glam::{Vec2, Vec3};

    #[test]
    fn rejects_the_same_seed_before_consuming_its_budget() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::splat(2.5)];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let corners: [Corner; 3] = std::array::from_fn(|_| Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv: [Vec2::ZERO; 4],
        });
        let mut state = Work::default();
        assert_eq!(
            ad_distance_texture(&points, &faces, &corners, &mut state, &mut [], &mut []),
            Some(2)
        );
        let n = state.grid.size.into_iter().product::<u32>() as usize;
        assert!(n <= 1_800_000);
        let mut data = vec![
            Voxel {
                point: [0.; 3],
                normal: [0.; 3],
                distance2: f32::INFINITY,
            };
            n
        ];
        state.remaining = 10;
        assert_eq!(
            ad_distance_texture(&points, &faces, &corners, &mut state, &mut data, &mut []),
            Some(6)
        );
        assert_eq!((state.cursor, state.remaining), (1, 10));
        assert!(data.iter().all(|v| v.distance2 == f32::INFINITY));
        state.remaining = 100;
        assert_eq!(
            ad_distance_texture(
                &points[..1],
                &faces,
                &corners,
                &mut state,
                &mut data,
                &mut []
            ),
            Some(0)
        );
    }
}
