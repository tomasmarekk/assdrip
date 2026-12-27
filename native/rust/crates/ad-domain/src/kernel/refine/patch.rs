//! Flat neighbourhood for one ordered local search. Rings use triangle
//! counts, the C boundary borrows their underlying point and index arrays.
use super::{Face, Influence, Node, Skin, invoke};
use crate::kernel::{
    GeometryError, allocate, matrix_scalars, matrix_scalars_mut, nearest::Index, preview,
};
use crate::{Mesh, Samples, Skeleton};
use glam::{DMat4, DVec3};
use std::sync::atomic::AtomicBool;

#[derive(Default)]
#[repr(C)]
struct PatchExtent {
    active: usize,
    frames: usize,
    reach: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PatchVertex {
    x: DVec3,
    y: DVec3,
    z: DVec3,
    normal: DVec3,
    gap: f64,
    pub first: usize,
    pub end: usize,
}

#[repr(C)]
#[derive(Default)]
struct PatchWalk {
    key: usize,
    next: usize,
    pending: usize,
    side: usize,
    ring_base: usize,
    body_first: usize,
    cloth_first: usize,
    body: usize,
    cloth: usize,
    bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PatchRing {
    pub face: [usize; 3],
    pub body_first: usize,
    pub body_end: usize,
    pub cloth_first: usize,
    pub cloth_end: usize,
}

blood_layout!(PatchWalk: 80, 8, bytes: 72, next: 8);
blood_layout!(PatchExtent: 24, 8, reach: 16, frames: 8);
blood_layout!(PatchTrack: 224, 8, count: 216, bones: 24);
blood_layout!(PatchVertex: 120, 8, first: 104, y: 24, end: 112);
blood_layout!(PatchRing: 56, 8, body_first: 24);

blood_api! {
    fn ad_patch_plan(
        faces: &[Face], fixed: &[u8], first: &[u16], count: usize, peak: usize,
        ids: &mut [usize], poses: &mut [usize], starts: &mut [usize], adjacent: &mut [u32],
        extent: &mut PatchExtent,
    ) -> u32 as PatchPlanCall;
    fn ad_patch_verify(
        points: &[DVec3], globals: &[f64], inverse: &[f64], palette: &mut [f64],
        offsets: &[u32], base: &[Influence], row: &mut [Influence], active: &[usize],
        faces: &[Face], incident: &mut [u32], reach: f64, rejected: &mut [u8], stop: &AtomicBool,
    ) -> u32 as PatchReplayCall;
    fn ad_patch_frame(
        skin: &Skin, palette: &[f64], ids: &[usize], starts: &[usize],
        adjacent: &[u32], reach: f64, cloth: &[DVec3], faces: &[Face],
        order: &[usize], nodes: &[Node], target: &[DVec3], body: &[Face], flags: &[u8],
        body_order: &[usize], body_nodes: &[Node], task: &mut PatchWalk, stack: &mut [usize],
        vertices: &mut [PatchVertex], rings: &mut [PatchRing], shapes: &mut [DVec3], panels: &mut [u32],
        bind: &[DVec3], tracks: &mut [PatchTrack], initial: &mut [DVec3],
    ) -> u32 as PatchFrameCall;
    fn ad_patch_search(
        ids: &[usize], reach: f64, gap: f64, points: &Index,
        original: &[DVec3], offsets: &[DVec3], trial: &mut [DVec3],
        vertices: &[PatchVertex], rings: &[PatchRing], body: &[DVec3], cloth: &[u32],
        posed: &mut [DVec3], stop: &AtomicBool,
    ) -> u32 as PatchSearchCall;
    fn ad_patch_shift(
        ids: &[usize], reach: f64, gap: f64, offsets: &[u32],
        vertices: &[PatchVertex], rings: &[PatchRing], body: &[DVec3], cloth: &[u32],
        posed: &mut [DVec3], tracks: &[PatchTrack], initial: &[DVec3],
        base: &[Influence], row: &mut [Influence], stop: &AtomicBool,
    ) -> u32 as PatchShiftCall;
}

pub struct Plan {
    pub ids: Vec<usize>,
    pub frames: Vec<usize>,
    pub reach: f64,
    starts: Vec<usize>,
    adjacent: Vec<u32>,
}

impl Plan {
    /// Outer None is a failed calculation. An empty plan means this mesh
    /// has no editable patch within the search budget.
    pub fn build(
        faces: &[Face],
        fixed: &[bool],
        first: &[u16],
        count: usize,
        peak: Option<usize>,
    ) -> Option<Option<Self>> {
        let mut ids = vec![0; fixed.len().min(384)];
        let mut frames = vec![0; 27];
        let mut starts = vec![0; ids.len() + 1];
        let mut adjacent = vec![0; (ids.len() * 6).min(faces.len().checked_mul(3)?)];
        let mut extent = PatchExtent::default();
        for _ in 0..2 {
            let status = PatchPlanCall {
                faces,
                fixed: crate::kernel::flag_bytes(fixed),
                first,
                count,
                peak: peak.unwrap_or(count),
                ids: &mut ids,
                poses: &mut frames,
                starts: &mut starts,
                adjacent: &mut adjacent,
                extent: &mut extent,
            }
            .invoke()?;
            if status == 1 && extent.reach == 0. {
                return Some(None);
            }
            let required = *starts.get(extent.active)?;
            if status == 2 && required > adjacent.len() && required <= faces.len() * 3 {
                adjacent.try_reserve_exact(required - adjacent.len()).ok()?;
                adjacent.resize(required, 0);
                continue;
            }
            let bounds = &starts[..=extent.active];
            if status != 1
                || extent.active == 0
                || extent.frames == 0
                || extent.frames > frames.len()
                || required > adjacent.len()
                || !bounds.is_sorted()
                || bounds[0] != 0
            {
                return None;
            }
            ids.truncate(extent.active);
            frames.truncate(extent.frames);
            adjacent.truncate(required);
            if ids.iter().any(|&v| v >= fixed.len())
                || frames.iter().any(|&n| n >= count)
                || adjacent.iter().any(|&f| f as usize >= faces.len())
            {
                return None;
            }
            return Some(Some(Self {
                ids,
                frames,
                reach: extent.reach,
                starts,
                adjacent,
            }));
        }
        None
    }

    /// One inverse-bind table and one reusable palette for the entire clip.
    /// The clip reader counts only complete frames, just like Samples::frame.
    pub fn replay(
        mut self,
        mesh: &mut Mesh,
        base: &[Influence],
        samples: &Samples,
        rig: &Skeleton,
        stop: &AtomicBool,
    ) -> Option<usize> {
        let bones = samples.bones as usize;
        if samples.frames() == 0 || rig.0.len() != bones || samples.bones != mesh.skin.bones {
            return None;
        }
        let count = PatchReplayCall {
            points: &mesh.positions,
            globals: matrix_scalars(&samples.globals[..samples.frames() * bones]),
            inverse: matrix_scalars(&preview::inverse_binds(rig)?),
            palette: matrix_scalars_mut(&mut allocate(bones)?),
            offsets: &mesh.skin.offsets,
            base,
            row: &mut mesh.skin.influences,
            active: &self.ids,
            faces: &mesh.faces,
            incident: &mut self.adjacent,
            reach: self.reach,
            rejected: &mut allocate(mesh.positions.len())?,
            stop,
        }
        .invoke()?
        .checked_sub(1)? as usize;
        (count <= self.ids.len()).then_some(count)
    }
}

fn edit_result(status: Option<u32>) -> Result<(), GeometryError> {
    match status {
        Some(1) => Ok(()),
        Some(2) => Err(GeometryError::Cancelled),
        _ => Err(GeometryError::Invalid),
    }
}

#[derive(Default)]
pub struct Atlas {
    pub vertices: Vec<PatchVertex>,
    pub rings: Vec<PatchRing>,
    pub body: Vec<[DVec3; 3]>,
    pub cloth: Vec<[u32; 3]>,
    pub points: Vec<DVec3>,
    charged: usize,
    tracks: Vec<PatchTrack>,
    initial: Vec<DVec3>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PatchTrack {
    origin: DVec3,
    bones: [DVec3; 8],
    count: usize,
}

fn append<T: Copy>(out: &mut Vec<T>, page: &[T], end: usize) -> Option<()> {
    let rows = page.get(..end.checked_sub(out.len())?)?;
    out.try_reserve(rows.len()).ok()?;
    out.extend_from_slice(rows);
    Some(())
}

impl Atlas {
    /// The caller discards the whole atlas on cancellation, a rejected
    /// budget (Some(false)), a trap or an allocation failure. Include bind
    /// points only for reweighting, which needs the original per-bone tracks.
    pub fn frame(
        &mut self,
        (skin, bind): (&Skin, &[DVec3]),
        palette: &[DMat4],
        plan: &Plan,
        body: Index<'_>,
        cloth: Index<'_>,
        cancelled: impl Fn() -> bool,
    ) -> Option<bool> {
        let starts = plan.starts.get(..=plan.ids.len())?;
        if cancelled() || plan.frames.len() > 27 {
            return None;
        }
        let start = self.vertices.len();
        self.vertices.try_reserve(plan.ids.len()).ok()?;
        self.vertices
            .resize(start + plan.ids.len(), PatchVertex::default());
        let tracks = if bind.is_empty() {
            &mut [][..]
        } else {
            // The plan fixes both dimensions before the first sampled pose.
            let count = plan.ids.len().checked_mul(plan.frames.len())?;
            if self.tracks.len() != start || self.vertices.len() > count {
                return None;
            }
            self.tracks.try_reserve_exact(count - start).ok()?;
            self.tracks
                .resize(self.vertices.len(), PatchTrack::default());
            &mut self.tracks[start..]
        };
        let mut task = PatchWalk {
            ring_base: self.rings.len(),
            body: self.body.len(),
            cloth: self.cloth.len(),
            bytes: self.charged,
            ..Default::default()
        };
        let mut stack = [0; 64];
        let mut rings = [PatchRing::default(); 32];
        let mut areas = [DVec3::ZERO; 32];
        let mut shapes = [[DVec3::ZERO; 3]; 128];
        let mut panels = [[0; 3]; 256];
        loop {
            if cancelled() {
                return None;
            }
            // Only the new vertex rows and the bounded output pages are
            // writable. The stack survives until both trees are exhausted.
            let status = PatchFrameCall {
                skin,
                palette: matrix_scalars(palette),
                ids: &plan.ids,
                starts,
                adjacent: &plan.adjacent,
                reach: plan.reach,
                cloth: cloth.points,
                faces: cloth.faces,
                order: cloth.order,
                nodes: cloth.nodes,
                target: body.points,
                body: body.faces,
                flags: body.flags,
                body_order: body.order,
                body_nodes: body.nodes,
                task: &mut task,
                stack: &mut stack,
                vertices: &mut self.vertices[start..],
                rings: &mut rings,
                shapes: shapes.as_flattened_mut(),
                panels: panels.as_flattened_mut(),
                bind,
                tracks,
                initial: if bind.is_empty() { &mut [] } else { &mut areas },
            }
            .invoke()?;
            match status {
                1 | 2 => {
                    let end = task.ring_base.checked_add(task.next)?;
                    append(&mut self.rings, &rings, end)?;
                    if !bind.is_empty() {
                        append(&mut self.initial, &areas, end)?;
                    }
                    append(&mut self.body, &shapes, task.body)?;
                    append(&mut self.cloth, &panels, task.cloth)?;
                }
                3 => return Some(false),
                _ => return None,
            }
            if status == 1 {
                self.points.try_reserve(cloth.points.len()).ok()?;
                self.points.extend_from_slice(cloth.points);
                self.charged = task.bytes;
                // A fixed heap budget concerns retained neighbours. Predict
                // later pages from the first pose only when the estimate
                // plus one sixteenth of headroom is within that budget.
                let frames = plan.frames.len();
                if start == 0
                    && (2..=27).contains(&frames)
                    && task.bytes <= 120 * 1024 * 1024 / frames
                {
                    let extra = |n: usize| n * (frames - 1) + n * frames / 16;
                    let _ = self.body.try_reserve_exact(extra(self.body.len()));
                    let _ = self.cloth.try_reserve_exact(extra(self.cloth.len()));
                }
                return Some(true);
            }
        }
    }

    pub fn search(
        &mut self,
        plan: &Plan,
        index: &Index<'_>,
        gap: f64,
        (original, offsets): (&[DVec3], &[DVec3]),
        trial: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<(), GeometryError> {
        // Both point arrays are unpublished and disjoint from the shared BVH.
        let status = PatchSearchCall {
            ids: &plan.ids,
            reach: plan.reach,
            gap,
            points: index,
            original,
            offsets,
            trial,
            vertices: &self.vertices,
            rings: &self.rings,
            body: self.body.as_flattened(),
            cloth: self.cloth.as_flattened(),
            posed: &mut self.points,
            stop,
        }
        .invoke();
        edit_result(status)
    }

    pub fn shift(
        &mut self,
        plan: &Plan,
        gap: f64,
        base: &[Influence],
        skin: &mut Skin,
        stop: &AtomicBool,
    ) -> Result<(), GeometryError> {
        let status = PatchShiftCall {
            ids: &plan.ids,
            reach: plan.reach,
            gap,
            offsets: &skin.offsets,
            vertices: &self.vertices,
            rings: &self.rings,
            body: self.body.as_flattened(),
            cloth: self.cloth.as_flattened(),
            posed: &mut self.points,
            tracks: &self.tracks,
            initial: &self.initial,
            base,
            row: &mut skin.influences,
            stop,
        }
        .invoke();
        edit_result(status)
    }
}
