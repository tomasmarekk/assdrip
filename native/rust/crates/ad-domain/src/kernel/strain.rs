//! Source-order cloth edges. The host owns the seam lookup and a private
//! edge list plus one ratio per edge. Blood partitions and grades in place.
use super::{GeometryError, invoke};
use crate::{Face, FaceId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Edge {
    a: u32,
    b: u32,
    limit: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Build {
    face: usize,
    count: usize,
    x: usize,
    xy: usize,
    stage: usize,
    graded: usize,
    scales: [f64; 3],
    excessive: u64,
}

blood_layout!(Edge: 16, 8, b: 4, limit: 8);
blood_layout!(Build: 80, 8, scales: 48, count: 8, excessive: 72);

blood_api! {
    fn ad_strain_build(
        source: &[DVec3], points: &[DVec3], seam: &[usize], faces: &[Face],
        slack: f64, edges: &mut [Edge], ratios: &mut [f64], state: &mut Build,
    ) -> u32 as BuildCall;
    fn ad_strain_sweep(
        edges: &[Edge], source: &[DVec3], faces: &[Face], seam: &[usize],
        trial: &mut [DVec3], passes: usize, share: u32, stop: &AtomicBool,
    ) -> u32 as StrainSweepCall;
    fn ad_strain_accept(
        edges: &[Edge], faces: &[Face], seam: &[usize], existing: &[u8], hits: &[FaceId],
        base: &mut [DVec3], trial: &mut [DVec3], locked: &mut [u8], attempt: u32,
    ) -> u32 as StrainAcceptCall;
}

pub struct Links<'a> {
    pub seam: &'a [usize],
    pub edges: Vec<Edge>,
    pub excessive: bool,
}

pub fn build<'a>(
    source: &[DVec3],
    points: &[DVec3],
    seam: &'a [usize],
    faces: &[Face],
    slack: f64,
    mut running: impl FnMut() -> bool,
) -> Option<Links<'a>> {
    let capacity = faces.len().checked_mul(3)?;
    let mut edges = super::reserved(capacity).ok()?;
    let mut ratios = Vec::new();
    let mut state = Build::default();
    while running() {
        // Initialize at most the next 2048 triangles. A collapsed panel
        // reuses the same scratch range instead of touching every page.
        let len = capacity.min(state.count.checked_add(2048 * 3)?);
        if len > ratios.capacity() {
            // Dense panels need almost all of the capacity. If fewer
            // than two edges per face survive, grow with actual usage.
            if state.face != 0 && state.count / 2 >= state.face {
                ratios.try_reserve_exact(capacity - ratios.len()).ok()?;
            } else {
                ratios.try_reserve(len - ratios.len()).ok()?;
            }
        }
        edges.resize(len, Edge::default());
        ratios.resize(len, 0.);
        let at = (state.face, state.stage, state.graded);
        let code = BuildCall {
            source,
            points,
            seam,
            faces,
            slack,
            edges: &mut edges,
            ratios: &mut ratios,
            state: &mut state,
        }
        .invoke()?;
        match code {
            1 if state.count <= edges.len()
                && state.graded == state.count
                && state.excessive <= 1 =>
            {
                edges.truncate(state.count);
                return Some(Links {
                    seam,
                    edges,
                    excessive: state.excessive == 1,
                });
            }
            2 if (state.face, state.stage, state.graded) > at && state.count <= len => {}
            _ => return None,
        }
    }
    None
}

pub enum Protection<'a> {
    Area(&'a crate::Mesh),
    Pressure(&'a [DVec3], &'a [Face]),
}

/// Request a complete constraint pass. Only the provisional pose is mutable.
pub fn sweep(
    seam: &[usize],
    trial: &mut [DVec3],
    edges: &[Edge],
    passes: usize,
    protection: Option<Protection<'_>>,
    stop: &AtomicBool,
) -> Result<(), GeometryError> {
    let (source, faces, share): (&[DVec3], &[Face], u32) = match protection {
        None => (&[], &[], 0),
        Some(Protection::Area(mesh)) => (&mesh.positions, &mesh.faces, 0),
        Some(Protection::Pressure(base, faces)) => (base, faces, 1),
    };
    let call = StrainSweepCall {
        edges,
        source,
        faces,
        seam,
        trial,
        passes,
        share,
        stop,
    };
    match call.invoke() {
        Some(1) => Ok(()),
        Some(6) => Err(GeometryError::Cancelled),
        _ => Err(GeometryError::Invalid),
    }
}

impl Links<'_> {
    /// Both crossing lists come from the same topology. Blood freezes
    /// affected seam handles and only publishes a strictly better result.
    pub fn finish<E>(
        &self,
        faces: &[Face],
        base: &mut [DVec3],
        trial: &mut [DVec3],
        mut scan: impl FnMut(&[DVec3]) -> Result<Vec<FaceId>, E>,
        mut repair: impl FnMut(&mut [DVec3]) -> Result<(), E>,
        failed: impl Fn() -> E,
    ) -> Result<(), E> {
        let mut existing = super::allocate(faces.len()).ok_or_else(&failed)?;
        for id in scan(base)? {
            *existing.get_mut(id.0 as usize).ok_or_else(&failed)? = 1;
        }
        let mut locked = super::allocate(base.len()).ok_or_else(&failed)?;
        let mut attempt = 0;
        loop {
            repair(trial)?;
            match (StrainAcceptCall {
                edges: &self.edges,
                faces,
                seam: self.seam,
                existing: &existing,
                hits: &scan(trial)?,
                base,
                trial,
                locked: &mut locked,
                attempt,
            })
            .invoke()
            {
                Some(1) => return Ok(()),
                Some(2) => attempt = attempt.checked_add(1).ok_or_else(&failed)?,
                _ => return Err(failed()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;

    #[test]
    fn interrupted_build_discards_partial_links() {
        let p = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let seam = [0, 1, 2];
        // Two collection batches, four medians and two grading batches.
        let faces = vec![
            Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0
            };
            3000
        ];
        let mut calls = 0;
        let done = build(&p, &p, &seam, &faces, 0.0, || {
            calls += 1;
            true
        })
        .unwrap();
        assert_eq!(done.edges.len(), 9000);
        assert!(calls >= 8);
        for at in 0..calls {
            let mut visits = 0;
            let links = build(&p, &p, &seam, &faces, 0.0, || {
                visits += 1;
                visits <= at
            });
            assert!(links.is_none());
            assert_eq!(visits, at + 1);
        }
        assert!(build(&p, &p, &seam[..2], &faces, 0.0, || true).is_none());
    }
}
