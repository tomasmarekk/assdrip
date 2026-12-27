//! Both sleeves share one normalized frame. Keep the candidate positions
//! separate until the channel, rotation and mapping all succeed.
use super::{Arm, Fault, check, invoke};
use crate::Mesh;
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
#[repr(C)]
struct Fit {
    ends: [f64; 2],
    ribs: [f64; 2],
    length: f64,
    pivot: DVec3,
    scale: f64,
}

const _: () = {
    assert!(size_of::<Fit>() == 72 && std::mem::offset_of!(Fit, pivot) == 40);
    assert!(size_of::<Arm>() == 216 && size_of::<crate::Face>() == 16);
};

blood_api! {
    fn ad_dropped_fit(
        lo: &DVec3, hi: &DVec3, joints: &[DVec3], bottom: f64, height: f64, low: f64, high: f64,
        faces: &[crate::Face], points: &mut [DVec3], counts: &mut [i64], fit: &mut Fit,
        arms: &mut [Arm], next: &mut usize,
    ) -> u32 as DroppedFitCall;
}

pub fn fit(
    mesh: &Mesh,
    (lo, hi): (DVec3, DVec3),
    (bottom, height): (f64, f64),
    (low, high): (f64, f64),
    joints: [[DVec3; 3]; 2],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>, Fault> {
    check(stop)?;
    let mut points = mesh.positions.clone();
    let mut fit = Fit::default();
    let mut counts = [0i64; 404];
    let mut arms = [Arm::default(); 2];
    let end = 2 + mesh.faces.len() + points.len();
    let accepted = super::sleeve_steps(end, stop, |next| {
        DroppedFitCall {
            lo: &lo,
            hi: &hi,
            joints: joints.as_flattened(),
            bottom,
            height,
            low,
            high,
            faces: &mesh.faces,
            points: &mut points,
            counts: &mut counts,
            fit: &mut fit,
            arms: &mut arms,
            next,
        }
        .invoke()
    })?;
    Ok(accepted.then_some(points))
}

#[test]
fn dropped_coat_keeps_both_channels_across_face_and_point_pages() {
    use crate::{Face, Skin, VertexId};
    let stop = AtomicBool::new(false);
    let joints = [
        DVec3::new(0.21, 1.43, 0.),
        DVec3::new(0.4, 1.2, 0.),
        DVec3::new(0.5, 0.95, 0.),
    ];
    let solve = |mesh: &Mesh| {
        fit(
            mesh,
            (DVec3::new(-1., -2.5, -0.5), DVec3::new(1., 0., 0.5)),
            (0., 1.7),
            (0.25, 0.85),
            [joints; 2],
            &stop,
        )
    };
    let mut mesh = Mesh {
        positions: vec![],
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
    for side in [-1., 1.] {
        for (x, y) in [
            (0.68, -2.5),
            (0.98, -0.13),
            (0.17, -2.),
            (0.60, -1.88),
            (0.29, -1.82),
            (0.94, -2.),
            (0.74, -2.),
            (1., -1.88),
        ] {
            mesh.positions.push(DVec3::new(side * x, y, 0.));
        }
    }
    let faces = [[2, 3, 4], [5, 6, 7], [10, 11, 12], [13, 14, 15]].map(|ids| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    });
    mesh.faces = faces.to_vec();
    let expected = solve(&mesh).unwrap().unwrap();
    for count in [1023, 1024, 1025] {
        mesh.positions.resize(count, DVec3::ZERO);
        for length in [2047, 2048, 2049] {
            mesh.faces = faces.iter().cycle().take(length).cloned().collect();
            let original = mesh.positions.clone();
            let out = solve(&mesh).unwrap().unwrap();
            assert_eq!(out.len(), count);
            assert_eq!(out[..expected.len()], expected);
            assert_ne!(out[count - 1], DVec3::ZERO);
            mesh.faces[length - 1].vertices[2] = VertexId(count as u32);
            assert_eq!(solve(&mesh), Err(Fault::Kernel));
            assert_eq!(mesh.positions, original);
        }
    }
    mesh.positions.fill(DVec3::ZERO);
    assert_eq!(solve(&mesh), Ok(None));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(solve(&mesh), Err(Fault::Cancelled));
}
