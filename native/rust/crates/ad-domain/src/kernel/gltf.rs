//! Borrow glTF chunks from the input file, then decode accessors from
//! validated views. Container offsets are bytes relative to the file.
use super::{
    DMat4, DVec3,
    basis::{extend, extend_faces},
    invoke,
    mesh_io::combine::Provenance,
};
use crate::{Corner, Face, Mesh};

pub mod copy;
pub mod scene;
pub mod stream;

#[repr(C)]
#[derive(Default)]
pub struct Layout {
    pub count: u64,
    pub offset: u64,
    pub stride: u64,
    pub sparse: u64,
    pub ids_offset: u64,
    pub values_offset: u64,
    pub component: u32,
    pub dimensions: u32,
    pub normalized: u32,
    pub id_size: u32,
    pub sparse_stride: u32,
    flags: u32,
}

const _: () = {
    // ad_core_GltfAccessor in the generated ad_core.h.
    assert!(size_of::<Layout>() == 72 && align_of::<Layout>() == 8);
    assert!(std::mem::offset_of!(Layout, component) == 48);
    assert!(align_of::<f32>() == align_of::<u32>());
    assert!(size_of::<DVec3>() == 24 && align_of::<DVec3>() == 8);
};

blood_api! {
    fn ad_gltf_container(data: &[u8], ranges: &mut [u64]) -> u32;
    fn ad_gltf_write(json: &[u8], bin: &[u8], dest: &mut [u8]) -> u64;
    fn ad_gltf_gloss(
        factor: f32, rgba: &[u8], orm: &mut [u8],
    ) -> f32;
    fn ad_gltf_accessor(
        a: &Layout, base: &[u8], ids: &[u8], values: &[u8], width: u32, limit: u64,
        out: &mut [u32],
    ) -> u32;
    fn ad_gltf_primitive(
        world: &[f64], local: &[f32], normals: &mut [f32], tangents: &mut [f32],
        uv0: &[f32], uv1: &[f32], uv2: &[f32], uv3: &[f32], indices: &[u32],
        first: u32, slot: u32, points: &mut [DVec3], faces: &mut [Face],
        corners: &mut [Corner], source: &mut [Provenance],
    ) -> u32 as PrimitiveCall;
}

/// Assemble the two GLB chunks directly in the final, privately owned Arc.
/// Only the kernel calculates padding. Bound the allocation independently.
pub fn working_glb(json: &[u8], bin: &[u8]) -> Result<std::sync::Arc<[u8]>, &'static str> {
    use std::sync::Arc;
    const INVALID: &str = "Could not assemble the working GLB";
    let size = match ad_gltf_write(json, bin, &mut []) {
        Some(0) => return Err("Working copy exceeds 512 MiB"),
        Some(n @ 28..=536_870_912) => n as usize,
        _ => return Err(INVALID),
    };
    let mut bytes: Arc<[u8]> = std::iter::repeat_n(0, size).collect();
    let dest = Arc::get_mut(&mut bytes).ok_or(INVALID)?;
    if ad_gltf_write(json, bin, dest) != Some(size as u64) {
        return Err(INVALID);
    }
    Ok(bytes)
}

pub struct Container<'a> {
    pub json: &'a [u8],
    pub binary: Option<&'a [u8]>,
}

/// Keep an empty BIN distinct from an absent one. Bounds are rechecked
/// before borrowing the input even when the kernel returned success.
pub fn container(input: &[u8]) -> Result<Container<'_>, &'static str> {
    let mut ranges = [0; 4];
    let invalid = "Invalid glTF container";
    match ad_gltf_container(input, &mut ranges) {
        Some(1) => {
            let [start, end, bin, limit] = ranges.map(|v| v as usize);
            let json = input.get(start..end).ok_or(invalid)?;
            let binary = match (bin, limit) {
                (0, 0) => None,
                _ if bin > end => Some(input.get(bin..limit).ok_or(invalid)?),
                _ => return Err(invalid),
            };
            Ok(Container { json, binary })
        }
        Some(2) => Err("failed to fill whole buffer"),
        Some(3) => Err("could not completely read the object"),
        Some(4) => Err("unsupported version"),
        Some(5) => Err(r"was not expecting BIN\0 chunk"),
        Some(6) => Err("unknown chunk type"),
        Some(7) => Err("JSON chunk length exceeds that of slice"),
        Some(8) => Err("was not expecting JSON chunk"),
        Some(9) => Err(r"BIN\0 chunk length exceeds that of slice"),
        _ => Err(invalid),
    }
}

/// Decoded accessor buffers, consumed once. Only initialized, disjoint
/// tails of the private draft are borrowed. Discard the draft on failure.
pub struct Primitive {
    pub world: DMat4,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
    pub uv: [Vec<[f32; 2]>; 4],
    pub indices: Vec<u32>,
    pub slot: u32,
}

impl Primitive {
    pub fn append(
        mut self,
        mesh: &mut Mesh,
        source: &mut Vec<Provenance>,
    ) -> Result<(), std::borrow::Cow<'static, str>> {
        const LIMIT: usize = 2_000_000;
        const INVALID: &str = "Invalid triangle attributes";
        const FAILED: &str = "Triangle construction failed";
        let first = mesh.positions.len();
        let base = mesh.faces.len();
        let count = self.indices.len() / 3;
        let end = first + self.positions.len();
        if end > LIMIT
            || base + count > LIMIT
            || source.len() != base
            || mesh.corners.len() != 3 * base
        {
            return Err(INVALID.into());
        }
        extend(&mut mesh.positions, end, LIMIT, DVec3::ZERO, FAILED)?;
        extend_faces(mesh, source, base + count, LIMIT, FAILED)?;
        let [uv0, uv1, uv2, uv3] = self.uv.each_ref().map(|u| u.as_flattened());
        let reply = PrimitiveCall {
            world: self.world.as_ref(),
            local: self.positions.as_flattened(),
            normals: self.normals.as_flattened_mut(),
            tangents: self.tangents.as_flattened_mut(),
            uv0,
            uv1,
            uv2,
            uv3,
            indices: &self.indices,
            first: first as u32,
            slot: self.slot,
            points: &mut mesh.positions[first..],
            faces: &mut mesh.faces[base..],
            corners: &mut mesh.corners[3 * base..],
            source: &mut source[base..],
        }
        .invoke();
        // The native tangent generator indexes positions before final ADM1
        // validation. Only allow indices into this primitive's reserved tail.
        let point = |id: crate::VertexId| (first..end).contains(&(id.0 as usize));
        let valid = |f: &Face| f.slot == self.slot && f.vertices.into_iter().all(point);
        match reply {
            Some(1) if mesh.faces[base..].iter().all(valid) => Ok(()),
            Some(0) => Err(INVALID.into()),
            Some(u32::MAX) => Err("Invalid glTF vertex transform".into()),
            Some(i) if (2..2 + count as u32).contains(&i) => {
                Err(format!("Degenerate triangle in polygon {}", i - 2).into())
            }
            _ => Err(FAILED.into()),
        }
    }
}

pub fn gloss(factor: f32, rgba: &[u8], orm: &mut [u8]) -> Result<f32, &'static str> {
    // SAFETY: disjoint RGBA byte slices stay live for the complete call.
    ad_gltf_gloss(factor, rgba, orm)
        .filter(|v| (0.0..=1.0).contains(v))
        .ok_or("Invalid glossiness map")
}

#[derive(Default)]
pub struct Accessor<'a> {
    pub layout: Layout,
    pub base: &'a [u8],
    pub ids: &'a [u8],
    pub values: &'a [u8],
}

impl Accessor<'_> {
    fn decode(&self, width: u32, limit: u64, out: &mut [u32]) -> Result<(), &'static str> {
        // SAFETY: the three borrowed views may overlap each other. The
        // initialized output is separate and exclusively borrowed. No
        // pointer is retained by Blood or used after return.
        let status = ad_gltf_accessor(
            &self.layout,
            self.base,
            self.ids,
            self.values,
            width,
            limit,
            out,
        );
        Err(match status {
            Some(1) => return Ok(()),
            Some(2) => "Accessor exceeds working limit",
            Some(3) => "Invalid accessor range",
            Some(4) => "Invalid sparse record",
            Some(5) => "Invalid sparse indices",
            Some(6) => "Invalid vertex attribute format",
            Some(7) => "Unsupported vertex attribute type",
            Some(8) => "Missing attribute data",
            Some(9) => "Invalid vertex attribute value",
            Some(10) => "Invalid index type",
            Some(11) => "Missing index data",
            Some(12) => "Invalid triangle indices",
            Some(13) => "Invalid triangle count",
            _ => "glTF accessor decoder failed",
        })
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        self.decode(0, 0, &mut [])
    }

    pub fn vectors<const N: usize>(
        mut self,
        quantized: bool,
        direction: bool,
    ) -> Result<Vec<[f32; N]>, &'static str> {
        // Bound host allocation even for calls outside the document preflight.
        if !(2..=4).contains(&N) || self.layout.count > 2_000_000 {
            return Err("Invalid vertex attribute format");
        }
        self.layout.flags = u32::from(quantized) | (u32::from(direction) << 1);
        let mut vectors = vec![[0.0; N]; self.layout.count as usize];
        let flat = vectors.as_flattened_mut();
        // SAFETY: f32 and u32 have equal size and alignment. Every f32 bit
        // pattern is valid. Only the word slice is used during decoding.
        let words = unsafe { std::slice::from_raw_parts_mut(flat.as_mut_ptr().cast(), flat.len()) };
        self.decode(N as u32, 0, words)?;
        Ok(vectors)
    }

    /// One buffer for the decoded indices and any strip/fan expansion.
    /// Invalid strip lengths still go through index validation first.
    pub fn triangles(
        source: Option<Self>,
        vertices: usize,
        mode: u32,
    ) -> Result<Vec<u32>, &'static str> {
        if !(4..=6).contains(&mode) {
            return Err("Invalid triangle count");
        }
        let mut stream = source.unwrap_or_else(|| {
            let mut implicit = Self::default();
            implicit.layout.count = vertices as u64;
            implicit.layout.flags = 8;
            implicit
        });
        stream.layout.flags |= mode;
        let count = stream.layout.count as usize;
        if count > 6_000_000 {
            return Err("Accessor exceeds working limit");
        }
        let words = if mode != 4 && (3..=2_000_002).contains(&count) {
            (count - 2) * 3
        } else {
            count
        };
        let mut out = vec![0; words];
        stream.decode(1, vertices as u64, &mut out)?;
        Ok(out)
    }
}
