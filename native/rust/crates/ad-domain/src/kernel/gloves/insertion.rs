//! Bounded finger insertion using the existing seam index and surface.
//! The live crossing cache and the unstable sort stay on the host.
use super::{DVec3, Edge, Face, Index, Probe, invoke};
use crate::{
    FaceId,
    kernel::{allocate, flag_bytes},
};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Sweep {
    pub steps: usize,
    pub travel: f64,
    pub slope: f64,
    pub motion: f64,
    pub contact: f64,
}

#[derive(Default, Copy, Clone)]
#[repr(C)]
struct Link {
    vertex: usize,
    length: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Envelope {
    low: DVec3,
    high: DVec3,
    queued: u64,
}

#[derive(Default)]
#[repr(C)]
struct Pass {
    sweep: Sweep,
    phase: usize,
    step: usize,
    finish: usize,
}

blood_layout!(Probe: 32, 8, radius: 24);
blood_layout!(Sweep: 40, 8, travel: 8, slope: 16, motion: 24, contact: 32);
blood_layout!(Pass: 64, 8, phase: 40, step: 48, finish: 56);
blood_layout!(Link: 16, 8, length: 8);
blood_layout!(Envelope: 56, 8, queued: 48, high: 24);
blood_layout!(Edge: 24, 8, rest: 16);

blood_api! {
    fn ad_glove_graph(
        points: &[DVec3], faces: &[Face], seam: &[usize], triangles: &mut [[usize; 3]],
        offsets: &mut [usize], links: &mut [Link], sweeps: &mut [Sweep], stop: &AtomicBool,
    ) -> u32 as Connect;
    fn ad_glove_relax(
        rest: &[DVec3], sides: &[u8], seam: &[usize], triangles: &[[usize; 3]], p: &mut [DVec3],
        edges: &mut [Edge], ratios: &mut [f64], sorted: &mut usize, stop: &AtomicBool,
    ) -> u32 as Settle;
    fn ad_glove_insert(
        skin: &Index,
        triangles: &[[usize; 3]], seam: &[usize], offsets: &[usize], links: &[Link], tracks: &[Probe], ends: &[usize],
        hits: &[FaceId], target: &[DVec3], trial: &mut [DVec3], shift: &mut [DVec3],
        push: &mut [DVec3], active: &mut [u8], bounds: &mut [Envelope], queue: &mut [u32], pass: &mut Pass, stop: &AtomicBool,
    ) -> u32 as Advance;
}

#[derive(Debug)]
pub enum Failure {
    Invalid,
    Query,
    Cancelled,
}

fn buffer<T: Clone + Default>(n: usize) -> Result<Vec<T>, Failure> {
    allocate(n).ok_or(Failure::Invalid)
}

pub struct Graph {
    triangles: Vec<[usize; 3]>,
    offsets: Vec<usize>,
    links: Vec<Link>,
    pub sweeps: [Sweep; 3],
}

impl Graph {
    pub fn new(
        faces: &[Face],
        points: &[DVec3],
        seam: &[usize],
        stop: &AtomicBool,
    ) -> Result<Self, Failure> {
        if points.len() > 350_000 || faces.len() > 250_000 {
            return Err(Failure::Invalid);
        }
        let mut offsets = buffer(points.len() + 1)?;
        let mut links = buffer(6 * faces.len())?;
        let mut triangles = buffer(faces.len())?;
        let mut sweeps = [Sweep::default(); 3];
        let status = Connect {
            points,
            faces,
            seam,
            triangles: &mut triangles,
            offsets: &mut offsets,
            links: &mut links,
            sweeps: &mut sweeps,
            stop,
        }
        .invoke();
        let n = offsets[points.len()];
        match status {
            Some(u32::MAX) => Err(Failure::Cancelled),
            Some(count) if n <= links.len() && count as usize == n + 1 => {
                links.truncate(n);
                Ok(Self {
                    triangles,
                    offsets,
                    links,
                    sweeps,
                })
            }
            _ => Err(Failure::Invalid),
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = impl Iterator<Item = (usize, f64)> + '_> + '_ {
        self.offsets
            .windows(2)
            .map(|p| self.links[p[0]..p[1]].iter().map(|v| (v.vertex, v.length)))
    }

    pub fn relax(
        &self,
        rest: &[DVec3],
        sides: &[bool],
        seam: &[usize],
        p: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<bool, Failure> {
        let mut edges = buffer(3 * self.triangles.len())?;
        let mut ratios = buffer(edges.len())?;
        let mut sorted = usize::MAX;
        loop {
            let preparing = sorted == usize::MAX;
            let result = Settle {
                rest,
                sides: flag_bytes(sides),
                seam,
                triangles: &self.triangles,
                p,
                edges: &mut edges,
                ratios: &mut ratios,
                sorted: &mut sorted,
                stop,
            }
            .invoke();
            match result {
                Some(1) if !preparing => return Ok(true),
                // Ties affect the following projections. Keep the pinned
                // sort and never permit a second request or oversized prefix.
                Some(3) if preparing && sorted <= edges.len() => {
                    edges[..sorted].sort_unstable_by(|a, b| b.rest.total_cmp(&a.rest))
                }
                Some(4) if !preparing => return Ok(false),
                Some(5) => return Err(Failure::Cancelled),
                _ => return Err(Failure::Invalid),
            }
        }
    }
}

/// The ring, propagation envelopes and provisional offsets live for an
/// entire sweep. No pointer crosses a cancellation or cache callback.
pub struct Insertion {
    tracks: Vec<Probe>,
    ends: Vec<usize>,
    shift: Vec<DVec3>,
    push: Vec<DVec3>,
    active: Vec<u8>,
    projection: Projection,
    state: Pass,
}

pub enum Action {
    Scan,
    Relax,
    Done,
    Stalled,
}

impl Insertion {
    pub fn new(n: usize, sweep: Sweep, rows: &[Vec<Probe>]) -> Result<Self, Failure> {
        if n > 350_000 || rows.len() > 10 || rows.iter().any(|r| r.is_empty() || r.len() > 192) {
            return Err(Failure::Invalid);
        }
        let mut tracks = Vec::with_capacity(rows.iter().map(Vec::len).sum());
        let ends = rows
            .iter()
            .map(|r| {
                tracks.extend_from_slice(r);
                tracks.len()
            })
            .collect();
        Ok(Self {
            tracks,
            ends,
            shift: buffer(n)?,
            push: buffer(n)?,
            active: buffer(n)?,
            projection: Projection::new(n)?,
            state: Pass {
                sweep,
                ..Default::default()
            },
        })
    }

    pub fn advance(
        &mut self,
        panel: (&Graph, &[usize]),
        body: Index<'_>,
        hits: &[FaceId],
        seed: &[DVec3],
        trial: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<Action, Failure> {
        let (graph, seam) = panel;
        let status = Advance {
            skin: &body,
            triangles: &graph.triangles,
            seam,
            offsets: &graph.offsets,
            links: &graph.links,
            tracks: &self.tracks,
            ends: &self.ends,
            hits,
            target: seed,
            trial,
            shift: &mut self.shift,
            push: &mut self.push,
            active: &mut self.active,
            bounds: &mut self.projection.bounds,
            queue: &mut self.projection.queue,
            pass: &mut self.state,
            stop,
        }
        .invoke();
        match status {
            Some(1) => Ok(Action::Done),
            Some(2) => Ok(Action::Stalled),
            Some(4) => Ok(Action::Scan),
            Some(5) => Ok(Action::Relax),
            Some(6) => Err(Failure::Query),
            Some(7) => Err(Failure::Cancelled),
            _ => Err(Failure::Invalid),
        }
    }
}

pub struct Projection {
    bounds: Vec<Envelope>,
    queue: Vec<u32>,
}

impl Projection {
    pub fn new(n: usize) -> Result<Self, Failure> {
        if n > 350_000 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            bounds: buffer(n)?,
            queue: buffer(n)?,
        })
    }

    pub fn extend(
        &mut self,
        graph: &Graph,
        current: &mut [DVec3],
        push: &[DVec3],
        (slack, slope, limit): (f64, f64, f64),
        stop: &AtomicBool,
    ) -> Result<bool, Failure> {
        // An already computed target starts at the projection phase.
        // No mutable contact buffers or body traversal are required.
        let mut state = Pass {
            phase: 3,
            sweep: Sweep {
                contact: slack,
                slope,
                travel: limit,
                ..Default::default()
            },
            ..Default::default()
        };
        let status = Advance {
            skin: &Index::default(),
            triangles: &[],
            seam: &[],
            offsets: &graph.offsets,
            links: &graph.links,
            tracks: &[],
            ends: &[],
            hits: &[],
            target: push,
            trial: &mut [],
            shift: current,
            push: &mut [],
            active: &mut [],
            bounds: &mut self.bounds,
            queue: &mut self.queue,
            pass: &mut state,
            stop,
        }
        .invoke();
        match status {
            Some(1) => Ok(true),
            Some(2) => Ok(false),
            Some(7) => Err(Failure::Cancelled),
            _ => Err(Failure::Invalid),
        }
    }
}
