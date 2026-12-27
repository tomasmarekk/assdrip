//! Borrowed OBJ/MTL records. Offsets refer to the unmodified UTF-8 input or
//! the current batch of corner triples. No pointers survive a kernel call.
use super::basis::{MAX_FACES, WORKING_LIMIT};
use super::basis::{extend, extend_faces};
use super::{DVec3, invoke, mesh_io::combine::Provenance};
use crate::{Corner, Face, Mesh};

#[repr(C)]
#[derive(Default)]
struct Cursor {
    offset: u64,
    line: u64,
    vertices: u64,
    uv: u64,
    normals: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Record {
    pub kind: u32,
    error: u32,
    pub line: u64,
    start: u64,
    end: u64,
    pub xyz: [f64; 3],
}

blood_layout!(ObjSpan: 36, 4, written: 12, base: 20, marked: 32);
blood_layout!(Cursor: 40, 8, line: 8, normals: 32);
blood_layout!(Record: 56, 8, start: 16, end: 24);
const _: () = assert!(std::mem::offset_of!(Record, xyz) == 32);

blood_api! {
    fn ad_obj_records(
        data: &[u8], mode: u32, cursor: &mut Cursor, records: &mut [Record], corners: &mut [u32],
    ) -> u32;
    fn ad_obj_faces(
        positions: &[DVec3], uv: &[f32], normals: &[f32], rows: &[Record], indices: &[u32],
        span: &mut ObjSpan, faces: &mut [Face], corners: &mut [Corner], source: &mut [Provenance],
        marks: &mut [u32],
    ) -> u32 as ObjFaces;
}

impl Record {
    pub const VERTEX: u32 = 1;
    pub const UV: u32 = 2;
    pub const NORMAL: u32 = 3;
    pub const GROUP: u32 = 4;
    pub const SMOOTH: u32 = 5;
    pub const LIBRARY: u32 = 6;
    pub const MATERIAL: u32 = 7;
    pub const FACE: u32 = 8;
    pub const NEW: u32 = 9;
    pub const COLOR: u32 = 10;
    pub const BASE: u32 = 11;
    pub const BUMP: u32 = 12;
    pub const OPACITY: u32 = 13;

    pub fn text<'a>(&self, source: &'a str) -> Option<&'a str> {
        source.get(self.start as usize..self.end as usize)
    }

    pub fn same_run(&self, next: &Self) -> bool {
        // Short polygons stand alone. Their diagnostic still follows material lookup.
        let face =
            |r: &Self| r.kind == Self::FACE && r.error == 0 && r.end.saturating_sub(r.start) >= 3;
        face(self) && face(next)
    }

    pub fn error(&self) -> Option<(bool, &'static str)> {
        let reason = match self.error & !16 {
            0 => return None,
            1 => "Missing number",
            2 => "invalid float literal",
            3 => "Invalid number",
            4 => "invalid digit found in string",
            5 => "cannot parse integer from empty string",
            6 => "number too large to fit in target type",
            7 => "number too small to fit in target type",
            8 => "Invalid OBJ index",
            9 => "Invalid corner",
            10 => "Polygon too large",
            11 => "cannot parse float from empty string",
            _ => "Invalid OBJ record",
        };
        Some((self.error & 16 != 0, reason))
    }
}

pub struct Parser<'a> {
    text: &'a str,
    mtl: bool,
    cursor: Cursor,
    records: Vec<Record>,
    corners: Vec<[u32; 3]>,
}

pub struct Batch<'a> {
    pub records: &'a [Record],
    pub corners: &'a [[u32; 3]],
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a str, mtl: bool) -> Self {
        Self {
            text,
            mtl,
            cursor: Cursor::default(),
            records: vec![Record::default(); 256],
            corners: vec![[0; 3]; if mtl { 0 } else { 2048 }],
        }
    }

    pub fn read(&mut self) -> Result<Option<Batch<'_>>, &'static str> {
        let start = self.cursor.offset;
        if start == self.text.len() as u64 {
            return Ok(None);
        }
        // SAFETY: disjoint, initialized host allocations. Each output is
        // scalar-only repr(C) or contiguous u32 triples, counted as words.
        let status = ad_obj_records(
            self.text.as_bytes(),
            self.mtl.into(),
            &mut self.cursor,
            &mut self.records,
            self.corners.as_flattened_mut(),
        );
        let Some(n) = status.and_then(|n| n.checked_sub(1)) else {
            return Err("OBJ record decoder failed");
        };
        if self.cursor.offset <= start || self.cursor.offset > self.text.len() as u64 {
            return Err("Invalid OBJ cursor");
        }
        Ok(Some(Batch {
            records: self.records.get(..n as usize).ok_or("Invalid OBJ batch")?,
            corners: &self.corners,
        }))
    }
}

/// A face run ends at the next material, group, attribute or error.
/// The private draft is never published on failure.
#[derive(Default)]
#[repr(C)]
struct ObjSpan {
    polygon: u32,
    corner: u32,
    slot: u32,
    written: u32,
    missing_uv: u32,
    base: u32,
    part: u32,
    label: u32,
    marked: u32,
}

/// Reuse attribute buffers and the provenance cursor across parser pages.
#[derive(Default)]
pub struct Geometry {
    pub uv: Vec<[f32; 2]>,
    pub normals: Vec<[f32; 3]>,
    pub slot: Option<u32>,
    pub part: usize,
    pub marks: Vec<[u32; 3]>,
    span: ObjSpan,
}

const ALLOCATION: &str = "OBJ allocation failed";

impl Geometry {
    /// Append one run and report missing UVs. On failure discard the draft.
    pub fn append(
        &mut self,
        records: &[Record],
        indices: &[[u32; 3]],
        label: Option<u32>,
        mesh: &mut Mesh,
        source: &mut Vec<Provenance>,
    ) -> Result<bool, std::borrow::Cow<'static, str>> {
        const INVALID: &str = "Invalid OBJ batch";
        let base = mesh.faces.len();
        let slot = self.slot.ok_or(INVALID)?;
        if records.len() > 256
            || indices.len() > 2048
            || self.part > base
            || self.marks.len() > mesh.corners.len()
            || base > MAX_FACES
            || source.len() != base
            || mesh.corners.len() != 3 * base
        {
            return Err(INVALID.into());
        }
        // Each n-gon contributes n-2 triangles. Blood checks *every* record
        // for contiguity and bounds before using its indices.
        let start = records.first().ok_or(INVALID)?.start as usize;
        let stop = records.last().ok_or(INVALID)?.end as usize;
        let count = indices.get(start..stop).ok_or(INVALID)?.len();
        let capacity = count.saturating_sub(2 * records.len());
        let end = base + capacity.min(MAX_FACES - base);
        let first = self.marks.len();
        if label.is_some() {
            let last = first + 3 * (end - base);
            extend(&mut self.marks, last, 3 * MAX_FACES, [0; 3], ALLOCATION)?;
        }
        extend_faces(mesh, source, end, MAX_FACES, ALLOCATION)?;
        let span = &mut self.span;
        span.base = base as u32;
        span.part = self.part as u32;
        span.label = label.unwrap_or(u32::MAX);
        span.slot = slot;
        let result = ObjFaces {
            positions: &mesh.positions,
            uv: self.uv.as_flattened(),
            normals: self.normals.as_flattened(),
            rows: records,
            indices: indices.as_flattened(),
            span,
            faces: &mut mesh.faces[base..],
            corners: &mut mesh.corners[3 * base..],
            source: &mut source[base..],
            marks: self.marks[first..].as_flattened_mut(),
        }
        .invoke();
        // Any failure discards the entire private draft. No partial run
        // has to be handed off to a separate normalizer.
        let written = span.written as usize;
        let marked = span.marked as usize;
        if written > end - base || marked > self.marks.len() - first {
            return Err(INVALID.into());
        }
        self.marks.truncate(first + marked);
        let reason = match result {
            Some(1) if written == capacity && marked <= 3 * written && span.missing_uv <= 1 => {
                return Ok(span.missing_uv != 0);
            }
            Some(2) => "Invalid polygon",
            Some(3) => "Non-planar polygon",
            Some(4) => "Self-intersecting polygon",
            Some(5) => "Cannot triangulate polygon",
            Some(6) => "Polygon needs 3 to 1024 corners",
            Some(7) if base + written == MAX_FACES => WORKING_LIMIT,
            Some(8) => "Invalid OBJ index",
            Some(9) => {
                return Err(format!("Degenerate triangle in polygon {}", span.polygon).into());
            }
            Some(10) => "Invalid triangle attributes",
            _ => "OBJ polygon decoder failed",
        };
        Err(reason.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_partial_obj_page_respects_the_face_limit() {
        let mut rows = Vec::new();
        const LIMIT: usize = 250_000;
        for page in 1..=LIMIT.div_ceil(244) {
            let end = (244 * page).min(LIMIT);
            extend(&mut rows, end, LIMIT, 0u32, ALLOCATION).unwrap();
            assert!(rows.capacity() <= LIMIT);
        }
        assert_eq!(rows.len(), LIMIT);
    }
}
