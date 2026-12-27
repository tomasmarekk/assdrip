//! Candidate-only changes to glove clearance. Do not publish a partial
//! proposal when a landmark is absent or a projection is interrupted.
use super::{DVec3, Edge, Face, OutlineError, invoke};
use crate::kernel::{flag_bytes, seams};
use glam::DMat3;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Default)]
pub struct PalmRoom {
    pub frame: DMat3,
    pub root: DVec3,
    pub arm: DVec3,
    pub middle: DVec3,
    pub length: f64,
}

#[repr(C)]
#[derive(Default)]
struct RoomPass {
    step: u64,
    cursor: u64,
    gain: f64,
    count: usize,
    right: usize,
    left: usize,
    scales: [f64; 2],
}

blood_layout!(Edge: 24, 8, rest: 16);
blood_layout!(PalmRoom: 152, 8, length: 144, root: 72, arm: 96, middle: 120);
blood_layout!(RoomPass: 64, 8, scales: 48, cursor: 8);

blood_api! {
    fn ad_glove_room(
        palms: &[PalmRoom], sides: &[u8], points: &[DVec3], faces: &[Face], spread: u32,
        cursor: u64, trial: &mut [DVec3],
    ) -> u32;
    fn ad_glove_restore(
        source: &[DVec3], faces: &[Face], current: &[DVec3], sides: &[u8], seams: &[usize],
        trial: &mut [DVec3], edges: &mut [Edge], ratios: &mut [f64], pass: &mut RoomPass,
    ) -> u32 as Restore;
}

/// A spread registration must satisfy the strain bound directly. The
/// continuous shell has its own later correction and projection passes.
pub fn relief(
    palms: &[PalmRoom; 2],
    sides: &[bool],
    points: &[DVec3],
    spread: Option<&[Face]>,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>, OutlineError> {
    if sides.len() != points.len() {
        return Err(OutlineError::Invalid);
    }
    let faces = spread.unwrap_or_default();
    let mut trial = vec![DVec3::ZERO; points.len()];
    for cursor in (0..points.len() + faces.len()).step_by(2048) {
        OutlineError::check(stop)?;
        match ad_glove_room(
            palms,
            flag_bytes(sides),
            points,
            faces,
            u32::from(spread.is_some()),
            cursor as u64,
            &mut trial,
        ) {
            Some(1) => (),
            Some(2) => return Ok(None),
            _ => return Err(OutlineError::Invalid),
        }
    }
    Ok(Some(trial))
}

pub fn restore(
    mesh: &crate::Mesh,
    current: &[DVec3],
    sides: &[bool],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<(), OutlineError> {
    // With no faces the original pass restores the input without a
    // cancellation point. Every nonempty pass can stop during welding.
    let seams = if mesh.faces.is_empty() {
        seams::index(current, &[], &AtomicBool::new(false))?
    } else {
        seams::index(current, &[], stop)?
    };
    let mut edges = Vec::new();
    let mut ratios = vec![0.; 3 * mesh.faces.len().min(8192)];
    let mut pass = RoomPass {
        gain: 1.,
        ..Default::default()
    };
    loop {
        if (pass.step != 0 || !mesh.faces.is_empty()) && stop.load(Ordering::Relaxed) {
            return Err(OutlineError::Cancelled);
        }
        // Grow only for the next batch, even for mostly collapsed triangles.
        if pass.step == 0 {
            let batch = (mesh.faces.len() - pass.cursor as usize).min(4096);
            edges.truncate(pass.count);
            edges
                .try_reserve(3 * batch)
                .map_err(|_| OutlineError::Invalid)?;
            edges.resize(pass.count + 3 * batch, Edge::default());
        }
        let before = (pass.step, pass.cursor);
        let result = Restore {
            source: &mesh.positions,
            faces: &mesh.faces,
            current,
            sides: flag_bytes(sides),
            seams: &seams,
            trial,
            edges: &mut edges,
            ratios: &mut ratios,
            pass: &mut pass,
        }
        .invoke();
        match result {
            Some(1) if pass.step == 16 => return Ok(()),
            Some(2)
                if pass.step <= 15
                    && pass.count <= edges.len()
                    && (pass.step, pass.cursor) > before
                    && (pass.step != 0 || pass.cursor < mesh.faces.len() as u64) =>
            {
                continue;
            }
            // Keep the host's exact unstable tie order for in-place projection.
            Some(3) if before.0 == 0 && pass.step == 1 && pass.count <= edges.len() => {
                OutlineError::check(stop)?;
                edges[..pass.count].sort_unstable_by(|a, b| b.rest.total_cmp(&a.rest));
            }
            Some(4) if before.0 == 0 && current.len() == trial.len() => {
                trial.copy_from_slice(current);
                return Ok(());
            }
            _ => return Err(OutlineError::Invalid),
        }
    }
}
