//! Borrow-only byte views of the little-endian ADM1 records. Blood owns
//! the file layout, semantic checks and conversion of variable-width rows.
pub mod combine;
pub mod detail;

use super::invoke;
use crate::{Corner, Face, Influence, Mesh, VertexId};
use glam::{DVec3, Vec2, Vec3};
use std::mem::{offset_of, size_of_val};

/// Initialized scratch only, not a valid polygon or tangent basis.
/// ADM1, OBJ and detail reduction fill these rows before publication.
pub const EMPTY_FACE: Face = Face {
    vertices: [VertexId(0); 3],
    slot: 0,
};
pub const EMPTY_CORNER: Corner = Corner {
    normal: Vec3::ZERO,
    tangent: Vec3::ZERO,
    sign: 0.,
    uv: [Vec2::ZERO; 4],
};

#[derive(Default)]
#[repr(C)]
pub struct Layout {
    pub vertices: u32,
    pub faces: u32,
    pub sets: u32,
    pub slots: u32,
    pub bones: u32,
    pub influences: u32,
}

const _: () = {
    assert!(cfg!(target_endian = "little"));
    assert!(size_of::<Layout>() == 24 && align_of::<Layout>() == 4);
    assert!(size_of::<Vec3>() == 12 && align_of::<Vec3>() == 4);
    assert!(offset_of!(Vec3, x) == 0 && offset_of!(Vec3, y) == 4 && offset_of!(Vec3, z) == 8);
    assert!(size_of::<Vec2>() == 8 && align_of::<Vec2>() == 4);
    assert!(offset_of!(Vec2, x) == 0 && offset_of!(Vec2, y) == 4);
};

/// # Safety
/// Records have no padding or pointers. Every bit pattern must be valid.
unsafe trait Record {}
// SAFETY: kernel.rs verifies DVec3, Face, Corner and Influence layouts.
// The additional checks here cover the raw UV and tangent components.
// Only floats, u32s, transparent u32 IDs and fixed arrays occur.
unsafe impl Record for DVec3 {}
unsafe impl Record for Face {}
unsafe impl Record for Corner {}
unsafe impl Record for Influence {}
unsafe impl Record for u32 {}

fn bytes<T: Record>(rows: &[T]) -> &[u8] {
    // SAFETY: Record forbids padding. The view borrows the entire input.
    unsafe { std::slice::from_raw_parts(rows.as_ptr().cast(), size_of_val(rows)) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MeshHeader {
    pub bytes: [u8; 32],
    pub static_size: usize,
}

blood_layout!(MeshHeader: 40, 8, bytes: 0, static_size: 32);

blood_api! {
    fn ad_mesh_read(
        data: &[u8], body: &[u64], lod: &[u64], layout: &mut Layout,
        positions: &mut [u8], faces: &mut [u8], corners: &mut [u8],
        offsets: &mut [u8], influences: &mut [u8],
    ) -> u64 as MeshReadCall;
    fn ad_pack_corners(corners: &[u8], sets: u32, dst: &mut [u8]) -> u64;
    fn ad_mesh_output(
        positions: &[u8], faces: &[u8], corners: &[u8], offsets: &[u8], influences: &[u8],
        sets: u32, slots: u32, bones: u32, header: &mut MeshHeader, dst: &mut [u8],
    ) -> u64 as MeshOutputCall;
}

fn destination<T: Record>(rows: &mut [T]) -> &mut [u8] {
    // SAFETY: Record has no padding and permits all bit patterns.
    // The byte view keeps the exclusive borrow of the entire slice.
    unsafe { std::slice::from_raw_parts_mut(rows.as_mut_ptr().cast(), size_of_val(rows)) }
}

/// The first call validates the declaration and entire immutable packet
/// before allocating any rows. The second borrows the final destinations.
pub fn read(
    data: &[u8],
    body: &[u64],
    lod: &[u64],
    layout: &mut Layout,
    out: Option<&mut Mesh>,
) -> Option<u64> {
    if out.is_some() != (layout.vertices != 0) {
        return None;
    }
    let mut call = MeshReadCall {
        data,
        body,
        lod,
        layout,
        positions: &mut [],
        faces: &mut [],
        corners: &mut [],
        offsets: &mut [],
        influences: &mut [],
    };
    if let Some(mesh) = out {
        call.positions = destination(&mut mesh.positions);
        call.faces = destination(&mut mesh.faces);
        call.corners = destination(&mut mesh.corners);
        call.offsets = destination(&mut mesh.skin.offsets);
        call.influences = destination(&mut mesh.skin.influences);
    }
    call.invoke()
}

pub(super) fn corner_bytes(mesh: &Mesh) -> &[u8] {
    bytes(&mesh.corners)
}

/// ADM1 records in packet order, with all four native UV pairs.
pub fn records(mesh: &Mesh) -> [&[u8]; 5] {
    [
        bytes(&mesh.positions),
        bytes(&mesh.faces),
        corner_bytes(mesh),
        bytes(&mesh.skin.offsets),
        bytes(&mesh.skin.influences),
    ]
}

pub fn encode(mesh: &Mesh, header: &mut MeshHeader, dst: &mut [u8]) -> Option<u64> {
    let [positions, faces, corners, offsets, influences] = records(mesh);
    MeshOutputCall {
        positions,
        faces,
        corners,
        offsets,
        influences,
        sets: mesh.uv_sets,
        slots: mesh.slots,
        bones: mesh.skin.bones,
        header,
        dst,
    }
    .invoke()
}

pub fn pack<'a>(rows: &[u8], sets: u32, scratch: &'a mut [u8]) -> Option<&'a [u8]> {
    let count = ad_pack_corners(rows, sets, scratch)?;
    if count == 0 {
        return None;
    }
    scratch.get(..usize::try_from(count).ok()?)
}
