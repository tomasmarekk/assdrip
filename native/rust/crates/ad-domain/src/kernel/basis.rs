//! Bulk construction, winding repair and frame rotation. The parser owns
//! all arrays and the tangent generator stays on the native side.
use super::invoke;
use super::mesh_io::{EMPTY_CORNER, EMPTY_FACE, combine::Provenance};
use crate::{Corner, Face, Mesh};
use glam::{DVec3, Vec3};

// Shared host allocation ceiling for a working garment, including OBJ pages.
pub const MAX_FACES: usize = 250_000;
pub const MAX_VERTICES: usize = 1_000_000;
pub const WORKING_LIMIT: &str = "Working limit is 250,000 triangles and 1,000,000 positions. Select fewer parts or prepare a lighter copy.";

// A 244-triangle run can bring capacity to 249,856 just before the
// last page. Cap geometric growth instead of doubling all three buffers
// to accommodate the final 144 triangles.
pub(super) fn extend<T: Clone>(
    rows: &mut Vec<T>,
    end: usize,
    limit: usize,
    value: T,
    failure: &'static str,
) -> Result<(), &'static str> {
    if end > limit {
        return Err(failure);
    }
    if rows.capacity() < end {
        let target = rows.capacity().saturating_mul(2).max(end).min(limit);
        rows.try_reserve_exact(target - rows.len())
            .map_err(|_| failure)?;
    }
    rows.resize(end, value);
    Ok(())
}

pub(super) fn extend_faces(
    mesh: &mut Mesh,
    source: &mut Vec<Provenance>,
    end: usize,
    limit: usize,
    failure: &'static str,
) -> Result<(), &'static str> {
    extend(&mut mesh.faces, end, limit, EMPTY_FACE, failure)?;
    extend(&mut mesh.corners, 3 * end, 3 * limit, EMPTY_CORNER, failure)?;
    extend(source, end, limit, Provenance::default(), failure)
}

blood_api! {
    fn ad_basis_smooth(
        vertices: usize, labels: usize, faces: &[Face], marks: &[u32], corners: &mut [Corner],
    ) -> u32;
    fn ad_basis_triangles(
        points: &[DVec3], faces: &[Face], corners: &mut [Corner], reference: u32,
    ) -> u64;
    fn ad_basis_winding(
        points: &[DVec3], faces: &mut [Face], corners: &mut [Corner], ids: &[u32],
        votes: u32,
    ) -> u32;
    fn ad_basis_refresh(
        source: &[DVec3], fitted: &[DVec3], faces: &[Face], corners: &[Corner],
        target: &[Corner], xyz: &mut [f32],
    ) -> u32;
}

/// Complete the next FBX page in the private draft. Keep the polygon
/// number chosen by ufbx, which need not equal the triangle index.
pub fn triangles(
    mesh: &mut Mesh,
    source: &[Provenance],
    start: usize,
    reference: bool,
) -> Result<u32, std::borrow::Cow<'static, str>> {
    const INVALID: &str = "Invalid triangle attributes";
    let faces = mesh.faces.get(start..).ok_or(INVALID)?;
    if faces.is_empty() {
        return Ok(0);
    }
    let corners = mesh.corners.get_mut(3 * start..).ok_or(INVALID)?;
    let status = ad_basis_triangles(&mesh.positions, faces, corners, reference.into())
        .ok_or("Triangle construction failed")?;
    let flipped = (status >> 32) as u32;
    match status as u32 as usize {
        1 if flipped as usize <= faces.len() && (reference || flipped == 0) => Ok(flipped),
        i if (2..2 + faces.len()).contains(&i) => {
            let polygon = source.get(start + i - 2).ok_or(INVALID)?.polygon;
            Err(format!("Degenerate triangle in polygon {polygon}").into())
        }
        _ => Err(INVALID.into()),
    }
}

pub fn smooth(labels: usize, marks: &[[u32; 3]], mesh: &mut Mesh) -> Result<(), &'static str> {
    if marks.is_empty() {
        return Ok(());
    }
    // SAFETY: immutable source indices and face IDs are disjoint from
    // the private corners. Blood validates every index before any write.
    match ad_basis_smooth(
        mesh.positions.len(),
        labels,
        &mesh.faces,
        marks.as_flattened(),
        &mut mesh.corners,
    ) {
        Some(1) => Ok(()),
        _ => Err("Invalid OBJ smoothing groups"),
    }
}

pub fn reverse(mesh: &mut Mesh, ids: &[u32], votes: u32) -> Result<(), &'static str> {
    // SAFETY: faces and corners are distinct exclusively borrowed arrays,
    // with no overlap with positions or ids. The kernel checks the entire
    // selection before changing either array.
    match ad_basis_winding(
        &mesh.positions,
        &mut mesh.faces,
        &mut mesh.corners,
        ids,
        votes,
    ) {
        Some(1) => Ok(()),
        Some(0) => Err("Invalid winding repair"),
        _ => Err("Winding repair failed"),
    }
}

pub fn refresh(source: &Mesh, target: &mut Mesh) -> Result<(), &'static str> {
    if source.faces != target.faces
        || source.corners.len() != 3 * source.faces.len()
        || target.corners.len() != source.corners.len()
    {
        return Err("Topology changed");
    }
    let mut normals =
        super::filled(source.corners.len(), [0f32; 3]).ok_or("Normal buffer limit")?;
    let xyz = normals.as_flattened_mut();
    // SAFETY: the source and fitted arrays are read-only. Only the disjoint
    // staging buffer can be written. Its capacity counts individual f32s.
    match ad_basis_refresh(
        &source.positions,
        &target.positions,
        &target.faces,
        &source.corners,
        &target.corners,
        xyz,
    ) {
        Some(1) => (),
        Some(0) => return Err("Topology changed"),
        Some(2) => return Err("Collapsed edge"),
        Some(3) => return Err("Collapsed triangle"),
        Some(4) => return Err("Invalid corner normal"),
        Some(5) => return Err("Invalid corner UV"),
        Some(6) => return Err("Fitted position exceeds tangent precision"),
        _ => return Err("Normal rotation failed"),
    }
    for (corner, n) in target.corners.iter_mut().zip(normals) {
        corner.normal = Vec3::from_array(n);
        corner.tangent = Vec3::ZERO;
    }
    Ok(())
}
