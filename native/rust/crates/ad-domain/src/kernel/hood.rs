//! Hood, face mask and detached armour geometry. Status 2 is a valid
//! negative recognition. Invalid inputs and runtime traps are errors.
use super::{GeometryError, invoke, nearest::Index, topology::KernelError};
use crate::{Face, Mesh};
use glam::{DMat3, DVec3};
use std::{ops::Range, sync::atomic::AtomicBool};

type Result<T> = std::result::Result<T, KernelError>;

type Trial<T> = std::result::Result<T, GeometryError>;

#[repr(C)]
struct Part {
    first: usize,
    end: usize,
    label: usize,
}

#[derive(Default)]
#[repr(C)]
pub struct HoodClearance {
    head: DVec3,
    top: f64,
    height: f64,
    size: usize,
}

blood_layout!(Part: 24, 8, end: 8, label: 16);
blood_layout!(HoodClearance: 48, 8, top: 24, height: 32, size: 40);

blood_api! {
    fn ad_hood_groups(
        points: &[DVec3], faces: &[Face], parts: &[Part], names: &[u8], roles: &mut [u8],
    ) -> u32;
    fn ad_hood_frames(
        points: &mut [DVec3], roles: &[u8], body: &[DVec3], joints: &[DVec3], stop: &AtomicBool,
    ) -> u32;
    fn ad_hood_flare(
        low: &DVec3, high: &DVec3, height: f64, collar: u32, points: &mut [DVec3],
    ) -> u32;
    fn ad_hood_sweep(
        skin: &Index, body: &[DVec3], probe: &mut HoodClearance, points: &mut [DVec3], stop: &AtomicBool,
    ) -> u32;
}

fn status(code: Option<u32>) -> Result<bool> {
    match code {
        Some(1) => Ok(true),
        Some(2) => Ok(false),
        Some(_) => Err(KernelError::Rejected),
        None => Err(KernelError::RuntimeFailure),
    }
}

pub fn orient(
    points: &[DVec3],
    center: DVec3,
    size: DVec3,
    shell_only: bool,
) -> Result<(DMat3, bool)> {
    let plan = super::accessory::placement::Plan {
        kind: 7,
        shell_only: (shell_only || points.is_empty()).into(),
        ..Default::default()
    }
    .measure(points, center, size)
    .map_err(|_| KernelError::Rejected)?;
    Ok((plan.basis, plan.shell == 2))
}

pub fn groups<'a>(
    mesh: &Mesh,
    parts: impl ExactSizeIterator<Item = (&'a str, &'a Range<usize>)>,
) -> Result<Option<Vec<u8>>> {
    if parts.len() < 5 {
        return Ok(None);
    }
    let mut rows = super::reserved(parts.len()).map_err(|_| KernelError::Capacity)?;
    let mut names = Vec::new();
    for (name, faces) in parts {
        names
            .try_reserve(name.len())
            .map_err(|_| KernelError::Capacity)?;
        names.extend_from_slice(name.as_bytes());
        rows.push(Part {
            first: faces.start,
            end: faces.end,
            label: names.len(),
        });
    }
    let mut roles = super::allocate(mesh.positions.len()).ok_or(KernelError::Capacity)?;
    let matched = status(ad_hood_groups(
        &mesh.positions,
        &mesh.faces,
        &rows,
        &names,
        &mut roles,
    ))?;
    Ok(matched.then_some(roles))
}

pub fn assemble(
    points: &[DVec3],
    roles: &[u8],
    body: &[DVec3],
    joints: [DVec3; 3],
    stop: &AtomicBool,
) -> Trial<Option<Vec<DVec3>>> {
    GeometryError::check(stop)?;
    let mut out = super::reserved(points.len()).map_err(|_| GeometryError::Invalid)?;
    out.extend_from_slice(points);
    match ad_hood_frames(&mut out, roles, body, &joints, stop) {
        Some(1) => Ok(Some(out)),
        Some(2) => Ok(None),
        Some(3) => Err(GeometryError::Cancelled),
        _ => Err(GeometryError::Invalid),
    }
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Collar {
    Low,
    Raised,
    Neutral,
}

pub fn flare(
    points: &mut [DVec3],
    lo: DVec3,
    hi: DVec3,
    height: f64,
    collar: Collar,
) -> Result<bool> {
    // SAFETY: low and high are by-value inputs, disjoint from the trial.
    status(ad_hood_flare(&lo, &hi, height, collar as u32, points))
}

impl HoodClearance {
    pub fn new(head: DVec3) -> Self {
        Self {
            head,
            ..Self::default()
        }
    }

    /// False requests a body surface exactly once. A rejected or trapped
    /// second pass must never count as a successful placement.
    pub fn adjust(
        &mut self,
        skin: &Index<'_>,
        body: &[DVec3],
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Trial<bool> {
        match ad_hood_sweep(skin, body, self, points, stop) {
            Some(1) if self.size == 0 => Ok(true),
            Some(2) if !body.is_empty() && skin.nodes.is_empty() && self.size == points.len() => {
                Ok(false)
            }
            Some(3) => Err(GeometryError::Cancelled),
            _ => Err(GeometryError::Invalid),
        }
    }
}
