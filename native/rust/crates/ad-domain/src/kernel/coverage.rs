//! Checked, synchronous batches for coverage over an existing garment BVH.
use super::{
    invoke,
    nearest::Index,
    refit::Node,
    seams::{self, Error, buffer},
};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

blood_layout!(Node: 80, 8);

blood_api! {
    fn ad_coverage_openings(
        points: &Index, cloth: &[DVec3], surface: &[Face], roots: &[usize],
        movement: &[u8], stop: &AtomicBool, ends: &mut [u32], links: &mut [u32],
        counts: &mut [u8], fixed: &mut [u8], keep: &mut [u8],
    ) -> u32 as OpeningPass;
    fn ad_coverage_ring(
        faces: &[Face], vertices: u64, keep: &mut [u8],
    ) -> u32;
    fn ad_coverage_narrow(
        cloth: &Index, points: &[DVec3], body: &[Face], normals: &mut [DVec3],
        cache: &mut [u8], keep: &mut [u8], stop: &AtomicBool,
    ) -> u32;
}

fn completed(code: Option<u32>) -> Result<(), Error> {
    match code {
        Some(1) => Ok(()),
        Some(4) => Err(Error::Cancelled),
        _ => Err(Error::Invalid),
    }
}

/// Both the boundary guard and the fixed-face list belong to the same scan.
pub fn protect(
    body: Index<'_>,
    mesh: &Mesh,
    movement: &[u8],
    keep: &mut [u8],
    stop: &AtomicBool,
) -> Result<Vec<u8>, Error> {
    if mesh.faces.len() > u32::MAX as usize / 3 {
        return Err(Error::Invalid);
    }
    let roots = seams::index(&mesh.positions, &[], stop)?;
    let mut fixed = buffer(mesh.faces.len())?;
    let mut ends = buffer(roots.len() + 1)?;
    let mut links = buffer(3 * mesh.faces.len())?;
    let mut counts = buffer(roots.len())?;
    completed(
        OpeningPass {
            points: &body,
            cloth: &mesh.positions,
            surface: &mesh.faces,
            roots: &roots,
            movement,
            stop,
            ends: &mut ends,
            links: &mut links,
            counts: &mut counts,
            fixed: &mut fixed,
            keep,
        }
        .invoke(),
    )?;
    if fixed.iter().any(|&v| v > 1) {
        return Err(Error::Invalid);
    }
    Ok(fixed)
}

pub fn narrow(
    cloth: Index<'_>,
    points: &[DVec3],
    body: &[Face],
    keep: &mut [u8],
    stop: &AtomicBool,
) -> Result<(), Error> {
    // Fresh, zeroed scratch for this pose only. Release it before the
    // next pair of deformed meshes is allocated by the pose iterator.
    let mut normals = buffer(points.len())?;
    let mut cache = buffer(points.len())?;
    completed(ad_coverage_narrow(
        &cloth,
        points,
        body,
        &mut normals,
        &mut cache,
        keep,
        stop,
    ))
}

pub fn ring(faces: &[Face], vertices: usize, keep: &mut [u8]) -> bool {
    // SAFETY: immutable Face records and exclusive byte flags have separate
    // owners. All lengths are element counts for the duration of this call.
    ad_coverage_ring(faces, vertices as u64, keep) == Some(1) && keep.iter().all(|&b| b <= 1)
}
