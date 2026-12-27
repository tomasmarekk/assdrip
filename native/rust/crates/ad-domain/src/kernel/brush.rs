//! Borrow the active panel's compact adjacency for every brush stamp. No
//! pointers to host positions, samples or scratch storage survive a call.
pub mod fabric;
pub mod stroke;

use super::{invoke, topology::KernelError};
use crate::{Face, FaceId};
use glam::DVec3;
use std::collections::BTreeSet;
use std::sync::Mutex;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Contact {
    pub face: usize,
    pub point: DVec3,
    pub normal: DVec3,
    pub depth: f64,
}

/// Screen geometry shared by brush picking and paired anchors.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Pointer {
    pub matrix: [f32; 16],
    pub mid: [f32; 2],
    pub size: [f32; 2],
    pub cursor: [f32; 2],
}

#[repr(C)]
#[derive(Default)]
struct PickView {
    pointer: Pointer,
    plane: [f32; 4],
    radius: f64,
    mode: u32,
}

#[repr(C)]
#[derive(Default)]
struct PickHit {
    bary: DVec3,
    vertex: usize,
    pixels: f64,
}

// Both PickView and Area embed the same flattened f32 camera prefix.
const _: () = {
    assert!(size_of::<Pointer>() == 88 && align_of::<Pointer>() == 4);
    assert!(std::mem::offset_of!(Pointer, mid) == 64);
    assert!(std::mem::offset_of!(Pointer, size) == 72);
    assert!(std::mem::offset_of!(Pointer, cursor) == 80);
};
blood_layout!(PickView: 120, 8, plane: 88, radius: 104, mode: 112);
blood_layout!(PickHit: 40, 8, bary: 0, vertex: 24, pixels: 32);

blood_api! {
    fn ad_view_pick(
        view: &PickView, cloth: &[DVec3], faces: &[Face], body: &[DVec3],
        blockers: &[Face], hidden: &[u8], displayed: &[DVec3], hits: &mut [Contact], result: &mut PickHit,
    ) -> u32 as PickCall;
}

impl PickView {
    // All ray sources share one ordered contact buffer. Only filtered rays
    // can return more than one candidate for the caller's visibility test.
    fn trace(
        &self,
        cloth: (&[DVec3], &[Face]),
        body: (&[DVec3], &[Face], &[bool]),
        displayed: &[DVec3],
        hits: &mut [Contact],
    ) -> Option<(usize, PickHit)> {
        let mut result = PickHit::default();
        let n = PickCall {
            view: self,
            cloth: cloth.0,
            faces: cloth.1,
            body: body.0,
            blockers: body.1,
            hidden: super::flag_bytes(body.2),
            displayed,
            hits,
            result: &mut result,
        }
        .invoke()?
        .checked_sub(1)? as usize;
        let out = hits.get(..n)?;
        if (self.mode != 2 && n > 1)
            || out.windows(2).any(|p| p[0].face >= p[1].face)
            || out.iter().any(|h| {
                h.face >= cloth.1.len()
                    || !h.normal.is_finite()
                    || !h.point.is_finite()
                    || (self.mode < 2 && !(h.depth >= 0. && h.depth.is_finite()))
                    || (self.mode == 2 && !(h.depth >= 0. && h.depth < self.radius))
            })
        {
            return None;
        }
        Some((n, result))
    }

    fn anchor(&self, points: &[DVec3], faces: &[Face], ray: Contact) -> Option<(FaceId, DVec3)> {
        let mut hits = [ray];
        let (1, hit) = self.trace((points, faces), (&[], &[], &[]), &[], &mut hits)? else {
            return None;
        };
        let face = u32::try_from(hits[0].face).ok()?;
        Some((FaceId(face), hit.bary))
    }
}

impl Pointer {
    pub fn pick(
        &self,
        cloth: (&[DVec3], &[Face]),
        body: (&[DVec3], &[Face], &[bool]),
        range: std::ops::Range<usize>,
        plane: [f32; 4],
        radius: f64,
        displayed: &[DVec3],
    ) -> Option<(Contact, f32, usize)> {
        let start = range.start;
        let view = PickView {
            pointer: *self,
            plane,
            radius,
            mode: 0,
        };
        let mut hits = [Contact::default()];
        let (1, hit) = view.trace((cloth.0, cloth.1.get(range)?), body, displayed, &mut hits)?
        else {
            return None;
        };
        hits[0].face += start;
        ((2.0..=2000.0).contains(&hit.pixels) && hit.vertex < displayed.len()).then_some((
            hits[0],
            hit.pixels as f32,
            hit.vertex,
        ))
    }

    pub fn anchor(&self, points: &[DVec3], faces: &[Face]) -> Option<(FaceId, DVec3)> {
        PickView {
            pointer: *self,
            mode: 1,
            ..Default::default()
        }
        .anchor(points, faces, Contact::default())
        // Only a finite interactive anchor may enter the document. The
        // raw ray API preserves the reference result on extreme geometry.
        .filter(|(_, bary)| bary.is_finite())
    }
}

#[repr(u32)]
pub enum Query {
    Filtered,
    Nearest,
    Mirror,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sample {
    pub vertex: u32,
    pub reflected: u8,
    pub frozen: u8,
    pub falloff: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Tool {
    Orbit,
    Move,
    Inflate,
    Deflate,
    Smooth,
    Freeze = 5,
    Thaw = 6,
    Paint = 7,
}

#[derive(Default)]
#[repr(C)]
pub struct Area {
    radius: f64,
    plane: [f32; 4],
    hits: [Contact; 2],
    active: [u8; 2],
    mirror: u8,
    tool: u8,
    gesture: u8,
    paused: u8,
    amount: DVec3,
    pointer: Pointer,
    start: [f32; 2],
    amount_mm: f64,
    strength: f64,
}

impl Area {
    pub fn gesture(mut self, tool: Tool, paused: bool, amount_mm: f64, strength: f64) -> Self {
        self.gesture = tool as u8;
        self.paused = paused.into();
        self.amount_mm = amount_mm;
        self.strength = strength;
        self
    }

    pub fn new(hits: [Option<Contact>; 2], radius: f64, plane: [f32; 4], mirror: bool) -> Self {
        Self {
            radius,
            plane,
            hits: hits.map(Option::unwrap_or_default),
            active: hits.map(|hit| hit.is_some().into()),
            mirror: mirror.into(),
            ..Default::default()
        }
    }
}

blood_layout!(Contact: 64, 8, point: 8, normal: 32, depth: 56);
blood_layout!(Sample: 16, 8, reflected: 4, frozen: 5, falloff: 8);
blood_layout!(Area: 296, 8, plane: 8, hits: 24, active: 152, mirror: 154, tool: 155, gesture: 156,
    paused: 157, amount: 160, start: 272, amount_mm: 280, strength: 288);
const _: () = assert!(std::mem::offset_of!(Area, pointer) == 184);

blood_api! {
    fn ad_brush_frame(
        points: &[DVec3], normals: &[DVec3], offsets: &[usize], links: &[usize], faces: &[Face],
        area: &Area, prior: &[Sample], frozen: &[u8],
        best: &mut [f64], order: &mut [u32], output: &mut [DVec3],
    ) -> u64 as BrushFrameCall;
}

pub use super::seams::stitch;

pub fn contacts(
    faces: &[Face],
    points: &[DVec3],
    query: Query,
    limit: f64,
    hits: &mut [Contact],
) -> Option<usize> {
    let view = PickView {
        mode: 2 + query as u32,
        radius: limit,
        ..Default::default()
    };
    Some(view.trace((points, faces), (&[], &[], &[]), &[], hits)?.0)
}

pub fn anchor(faces: &[Face], points: &[DVec3], ray: Contact) -> Option<(FaceId, DVec3)> {
    PickView {
        mode: 5,
        radius: f64::INFINITY,
        ..Default::default()
    }
    .anchor(points, faces, ray)
}

pub enum Stamp<'a> {
    Move(DVec3),
    Offset(f64),
    Smooth(f64),
    Relax(&'a [Face], f64),
    Mark,
    Paint,
    Drag(Pointer, [f32; 2], DVec3, bool),
    /// The caller has an independent rollback frame. A successful sculpt
    /// fills this display buffer instead of returning an owned replacement.
    Preview(Pointer, [f32; 2], DVec3, bool, &'a mut [DVec3]),
}

#[derive(Default)]
struct Scratch {
    best: Vec<f64>,
    order: Vec<u32>,
}

pub struct Graph {
    offsets: Vec<usize>,
    links: Vec<usize>,
    scratch: Mutex<Scratch>,
}

fn count(status: Option<u64>, capacity: usize) -> Result<usize, KernelError> {
    match status {
        Some(0) => Err(KernelError::Rejected),
        Some(n) if n as usize <= capacity + 1 => Ok(n as usize - 1),
        Some(_) => Err(KernelError::MalformedOutput),
        None => Err(KernelError::RuntimeFailure),
    }
}

fn buffer<T: Clone>(size: usize, value: T) -> Result<Vec<T>, KernelError> {
    super::filled(size, value).ok_or(KernelError::Capacity)
}

impl Graph {
    fn check_size(faces: &[Face], vertices: usize) -> Result<(), KernelError> {
        if vertices > 5_000_000 || faces.len() > 5_000_000 {
            return Err(KernelError::Capacity);
        }
        Ok(())
    }

    fn allocate(faces: &[Face], vertices: usize) -> Result<Self, KernelError> {
        Self::check_size(faces, vertices)?;
        Ok(Self {
            offsets: buffer(vertices + 1, 0)?,
            links: buffer(faces.len() * 6, 0)?,
            scratch: Mutex::default(),
        })
    }

    fn checked(mut self) -> Result<Self, KernelError> {
        let vertices = self.offsets.len() - 1;
        let size = self.offsets[vertices];
        if self.offsets[0] != 0
            || !self.offsets.is_sorted()
            || size > self.links.len()
            || self.links[..size].iter().any(|&v| v >= vertices)
        {
            return Err(KernelError::MalformedOutput);
        }
        self.links.truncate(size);
        self.links.shrink_to_fit();
        Ok(self)
    }

    /// Borrow the checked vertex stars without repacking a stroke's neighbours.
    pub fn adjacency(&self) -> (&[usize], &[usize]) {
        (&self.offsets, &self.links)
    }

    pub fn neighbors(&self, index: usize) -> Option<&[usize]> {
        let &[start, end] = self.offsets.get(index..)?.first_chunk()?;
        self.links.get(start..end)
    }

    /// One frame of a direct gesture, or a replay of a map's sorted rows.
    /// No-hit frames preserve the marks and can still move the same selection.
    pub fn frame(
        &self,
        surface: (&[DVec3], &[Face]),
        normals: &[DVec3],
        mut area: Area,
        tool: Stamp<'_>,
        frozen: &[bool],
        rows: &mut Vec<Sample>,
    ) -> Result<Option<Vec<DVec3>>, KernelError> {
        let (points, mut faces) = surface;
        let n = points.len();
        if n + 1 != self.offsets.len() {
            return Err(KernelError::Rejected);
        }
        if matches!(tool, Stamp::Preview(..)) != (area.gesture != 0) {
            return Err(KernelError::Rejected);
        }
        (area.tool, area.amount) = match tool {
            Stamp::Move(d) => (0, d),
            Stamp::Offset(x) => (1, DVec3::splat(x)),
            Stamp::Smooth(x) => (2, DVec3::splat(x)),
            Stamp::Relax(panel, x) => {
                faces = panel;
                (3, DVec3::splat(x))
            }
            Stamp::Mark => (4, DVec3::ZERO),
            Stamp::Paint => (5, DVec3::ZERO),
            Stamp::Drag(view, start, point, first)
            | Stamp::Preview(view, start, point, first, _) => {
                area.pointer = view;
                area.start = start;
                (if first { 6 } else { 7 }, point)
            }
        };
        let mut output = None;
        let display = match tool {
            Stamp::Mark | Stamp::Paint => &mut [][..],
            Stamp::Preview(.., shown) => shown,
            _ => {
                let fresh = output.insert(super::reserved(n).map_err(|_| KernelError::Capacity)?);
                fresh.extend_from_slice(points);
                fresh.as_mut_slice()
            }
        };
        let mut scratch = self
            .scratch
            .lock()
            .map_err(|_| KernelError::RuntimeFailure)?;
        let Scratch { best, order } = &mut *scratch;
        if area.active != [0, 0] && best.len() != n {
            *order = buffer(n, 0)?;
            *best = buffer(n, f64::INFINITY)?;
        }
        let status = (BrushFrameCall {
            points,
            normals,
            faces,
            offsets: &self.offsets,
            links: &self.links,
            area: &area,
            prior: rows,
            frozen: super::flag_bytes(frozen),
            best,
            order,
            output: display,
        })
        .invoke();
        if status == Some(1) {
            return Ok(output);
        }
        let result = count(status.map(|v| v.saturating_sub(1)), order.len()).and_then(|n| {
            rows.clear();
            rows.try_reserve(n).map_err(|_| KernelError::Capacity)?;
            for &vertex in &order[..n] {
                let slot = best
                    .get_mut(vertex as usize)
                    .ok_or(KernelError::MalformedOutput)?;
                let signed = std::mem::replace(slot, f64::INFINITY);
                let falloff = signed.abs();
                if !(0.0..=1.0 + 4.0 * f64::EPSILON).contains(&falloff) {
                    return Err(KernelError::MalformedOutput);
                }
                rows.push(Sample {
                    vertex,
                    frozen: frozen.get(vertex as usize).copied().unwrap_or(false).into(),
                    reflected: signed.is_sign_negative().into(),
                    falloff,
                });
            }
            Ok(output)
        });
        if result.is_err() {
            // A trap or rejected row may have left unreported distances.
            best.fill(f64::INFINITY);
            rows.clear();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;

    #[test]
    fn rejected_second_dab_or_sculpt_cannot_poison_the_next_frame() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let graph = Graph::new(&faces, points.len()).unwrap();
        let normals = [DVec3::Z; 3];
        let mut rows = Vec::new();
        let frame = |other, ns: &[DVec3], pins: &[bool], rows: &mut Vec<Sample>| {
            graph.frame(
                (&points, &faces),
                ns,
                Area::new([Some(Contact::default()), other], 2., [0.; 4], false),
                Stamp::Offset(1.),
                pins,
                rows,
            )
        };
        let pins = [true, false, false];
        for (other, ns, flags) in [
            (
                Some(Contact {
                    face: 1,
                    ..Default::default()
                }),
                &normals[..],
                &pins[..],
            ),
            (None, &normals[..2], &pins[..]),
            (None, &normals[..], &pins[..2]),
        ] {
            assert!(matches!(
                frame(other, ns, flags, &mut rows),
                Err(KernelError::Rejected)
            ));
            assert!(rows.is_empty());
            let preview = frame(None, &normals, &pins, &mut rows).unwrap().unwrap();
            assert_eq!(
                preview,
                [
                    DVec3::ZERO,
                    DVec3::X + DVec3::Z * 0.5,
                    DVec3::Y + DVec3::Z * 0.5
                ]
            );
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].frozen, 1);
        }
    }
}
