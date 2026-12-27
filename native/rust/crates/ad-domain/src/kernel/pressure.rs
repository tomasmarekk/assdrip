//! A solve borrows the same body index and workspace until it finishes.
//! Only a crossing scan or a separate repair can suspend the solve.
use super::strain::Edge;
use super::{
    GeometryError, allocate, invoke,
    nearest::Index,
    panel::{Stencil, Weight},
    strain::Links,
};
use crate::{Corner, Face, FaceId, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Support {
    point: DVec3,
    normal: DVec3,
    gap: f64,
    state: u64,
}

#[derive(Default)]
#[repr(C)]
struct PressureRun {
    best: usize,
    attempted: usize,
    softened: usize,
    pass: u32,
    mode: u32,
    final_stage: u32,
    retry: u32,
}

blood_layout!(Support: 64, 8, state: 56, normal: 24, gap: 48);
blood_layout!(PressureRun: 40, 8, attempted: 8, softened: 16, pass: 24, mode: 28, final_stage: 32, retry: 36);

blood_api! {
    fn ad_strain_pressure(
        body: &Index, corners: &[Corner], source: &[DVec3], garment: &[Face], start: &[DVec3],
        edges: &[Edge], seam: &[usize], stencils: &[Weight], hits: &[FaceId],
        softer: &[DVec3], accepted: &mut [DVec3], trial: &mut [DVec3],
        cache: &mut [Support], push: &mut [DVec3], mass: &mut [f64],
        run: &mut PressureRun, stop: &AtomicBool,
    ) -> u32 as StrainPressureCall;
}

pub enum Load<'a> {
    Relax(&'a Links<'a>),
    Direct(&'a Links<'a>),
    Patch {
        rows: &'a [Stencil],
        cells: usize,
        final_stage: bool,
    },
}

pub struct Pressure<'a> {
    pub body: Index<'a>,
    pub corners: &'a [Corner],
    pub mesh: &'a Mesh,
    pub start: &'a [DVec3],
    pub load: Load<'a>,
    pub stop: &'a AtomicBool,
}

pub enum Scan<'a> {
    Trial(&'a [DVec3]),
    Repair(&'a mut [DVec3]),
}

impl Pressure<'_> {
    /// Keep a second pose only when a folded patch needs repair. Its scan
    /// must never replace the hit list of the unconstrained search.
    pub fn solve<E>(
        self,
        trial: &mut [DVec3],
        accepted: &mut [DVec3],
        mut hits: Vec<FaceId>,
        mut scan: impl FnMut(Scan<'_>) -> Result<Vec<FaceId>, E>,
        error: impl Fn(GeometryError) -> E,
    ) -> Result<usize, E> {
        let invalid = || error(GeometryError::Invalid);
        let mut run = PressureRun::default();
        let mut edges = &[][..];
        let mut seam = &[][..];
        let mut stencils = &[][..];
        let mut push = Vec::new();
        let mut mass = Vec::new();
        match self.load {
            Load::Relax(links) | Load::Direct(links) => {
                edges = &links.edges;
                seam = links.seam;
                if matches!(self.load, Load::Direct(_)) {
                    run.mode = 1;
                    push = allocate(trial.len()).ok_or_else(invalid)?;
                }
            }
            Load::Patch {
                rows,
                cells,
                final_stage,
            } => {
                run.mode = 2;
                run.final_stage = final_stage.into();
                stencils = rows.as_flattened();
                push = allocate(cells).ok_or_else(invalid)?;
                mass = allocate(cells).ok_or_else(invalid)?;
            }
        }
        let mut cache = allocate(trial.len()).ok_or_else(invalid)?;
        let mut softer = Vec::new();
        loop {
            let prior = (run.mode, run.pass, run.retry);
            let status = StrainPressureCall {
                body: &self.body,
                corners: self.corners,
                source: &self.mesh.positions,
                garment: &self.mesh.faces,
                start: self.start,
                edges,
                seam,
                stencils,
                hits: &hits,
                softer: &softer,
                accepted,
                trial,
                cache: &mut cache,
                push: &mut push,
                mass: &mut mass,
                run: &mut run,
                stop: self.stop,
            }
            .invoke()
            .ok_or_else(invalid)?;
            if run.mode != prior.0 || run.best > self.mesh.faces.len() || run.pass > 12 {
                return Err(invalid());
            }
            match status {
                1 if run.retry == 0 => return Ok(run.best),
                2 if run.pass == prior.1 + 1 && run.retry == 0 => {
                    softer.clear();
                    hits = scan(Scan::Trial(trial))?;
                }
                3 if run.mode == 2 && prior.2 == 0 && run.retry == 1 && run.pass == prior.1 => {
                    softer
                        .try_reserve_exact(trial.len())
                        .map_err(|_| invalid())?;
                    softer.extend_from_slice(trial);
                    let repaired = scan(Scan::Repair(&mut softer))?;
                    if repaired
                        .iter()
                        .any(|id| id.0 as usize >= self.mesh.faces.len())
                    {
                        return Err(invalid());
                    }
                    run.softened = repaired.len();
                }
                6 => return Err(error(GeometryError::Cancelled)),
                _ => return Err(invalid()),
            }
        }
    }
}

#[test]
fn the_final_scan_cannot_publish_cancelled_or_invalid_pressure() {
    use crate::VertexId;
    let face = Face {
        vertices: [0, 1, 2].map(VertexId),
        slot: 0,
    };
    let base = [DVec3::ZERO, DVec3::X, DVec3::Y];
    for (cancel, hits, expected) in [
        (true, &[][..], 6),
        (false, &[FaceId(2)][..], 0),
        (false, &[][..], 1),
    ] {
        let mut accepted = base;
        let mut trial = base.map(|p| p + DVec3::Z * 0.001);
        let mut run = PressureRun {
            pass: 12,
            mode: 1,
            best: 2,
            attempted: 2,
            ..Default::default()
        };
        let status = StrainPressureCall {
            body: &Index::default(),
            corners: &[],
            source: &base,
            garment: &[face.clone(), face.clone()],
            start: &base,
            edges: &[],
            seam: &[0, 1, 2],
            stencils: &[],
            hits,
            softer: &[],
            accepted: &mut accepted,
            trial: &mut trial,
            cache: &mut [Support::default(); 3],
            push: &mut [DVec3::ZERO; 3],
            mass: &mut [],
            run: &mut run,
            stop: &AtomicBool::new(cancel),
        }
        .invoke();
        assert_eq!(status, Some(expected));
        assert_eq!(accepted, if expected == 1 { trial } else { base });
    }
}
