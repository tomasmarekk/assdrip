//! Borrowed anchor records for the weighted similarity fit.
use super::{invoke, layout::Placement};
use crate::{Face, FaceId};
use glam::DVec3;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Pair {
    pub garment: DVec3,
    pub body: DVec3,
    pub weight: f64,
}

#[derive(PartialEq, Debug)]
pub enum Error {
    InvalidPair,
    TooFewPoints,
    Collinear,
    Ambiguous,
}

blood_layout!(Pair: 56, 8, body: 24, weight: 48);

/// A surface pick, or a requested vertex before its first incident face is resolved.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SurfaceAnchor {
    pub face: FaceId,
    pub vertex: u32,
    pub bary: DVec3,
}

impl SurfaceAnchor {
    pub fn vertex(id: usize) -> Self {
        Self {
            face: FaceId(u32::MAX),
            vertex: id.try_into().unwrap_or(u32::MAX),
            ..Default::default()
        }
    }
}

blood_layout!(SurfaceAnchor: 32, 8, face: 0, vertex: 4, bary: 8);

blood_api! {
    fn ad_align(
        pairs: &[Pair], garment: &[DVec3], cloth: &[Face], body: &[DVec3], skin: &[Face],
        anchors: &mut [SurfaceAnchor], base: &mut [Placement], output: &mut [f64],
    ) -> u32 as FitAnchors;
}

/// Interleaved picks are resolved in place. The caller owns unpublished
/// vertex requests, and discards them if any requested corner is missing.
pub fn place(
    garment: (&[DVec3], &[Face]),
    body: (&[DVec3], &[Face]),
    anchors: &mut [[SurfaceAnchor; 2]],
    mut base: Placement,
) -> Result<Placement, &'static str> {
    let status = FitAnchors {
        garment: garment.0,
        cloth: garment.1,
        body: body.0,
        skin: body.1,
        anchors: anchors.as_flattened_mut(),
        base: std::slice::from_mut(&mut base),
        pairs: &[],
        output: &mut [],
    }
    .invoke();
    match status {
        Some(1) => Ok(base),
        Some(3) => Err("Pick three or more pairs."),
        Some(4) => Err("The points lie on one line. Add a pair away from the line."),
        Some(6) => Err("Unknown garment vertex"),
        Some(7) => Err("Unknown body vertex"),
        _ => Err("The pairs do not define a unique placement. Check left and right."),
    }
}

pub fn fit(pairs: &[Pair]) -> Result<[f64; 8], Error> {
    let mut output = [0.; 8];
    let status = FitAnchors {
        pairs,
        garment: &[],
        cloth: &[],
        body: &[],
        skin: &[],
        anchors: &mut [],
        base: &mut [],
        output: &mut output,
    }
    .invoke();
    match status {
        Some(1) => Ok(output),
        Some(3) => Err(Error::TooFewPoints),
        Some(4) => Err(Error::Collinear),
        Some(5) => Err(Error::Ambiguous),
        _ => Err(Error::InvalidPair),
    }
}
