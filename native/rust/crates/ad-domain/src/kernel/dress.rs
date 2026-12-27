//! Cancellable batches over the same envelope, compact surface queries and
//! sparse skin buffers. Each invocation returns before another kernel runs.
use super::{invoke, nearest::Index, refit::Node};
use crate::{BoneId, Face, Influence, Mesh, Skeleton, Skin};
use glam::{DVec2, DVec3};
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;

pub mod gown;
pub mod sleeves;

pub const SIDES: usize = 48;
pub const RINGS: usize = 160;
const CELLS: usize = (RINGS + 1) * SIDES;
#[cfg(test)]
const BATCH: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Kernel,
    Scale,
    Bodice,
    Axis,
    Outline,
    Height,
    Neckline,
    Unchanged,
    Pinned,
    Locked,
    Weights,
    Cancelled,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Body {
    pub origin: DVec3,
    pub height: f64,
}

#[repr(C)]
#[derive(Default)]
struct Plan {
    body: Body,
    center: DVec2,
    collar: DVec2,
    bottom: f64,
    highest: f64,
    height: f64,
    top: f64,
    scale: f64,
    length: f64,
    gap: f64,
    hem: f64,
    align: u32,
    narrow: u32,
    halter: u32,
}

#[repr(C)]
#[derive(Default)]
struct Shape {
    plan: Plan,
    next: usize,
    phase: u32,
    cut: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Vertex {
    row: f64,
    col: f64,
    depth: f64,
    offset: DVec2,
    y: f64,
    fraction: f64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Outline {
    pub flare: f64,
    pub flared: u32,
    pub limbs: u32,
    pub movement: u32,
    pub separable: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rig {
    side: f64,
    pelvis: u32,
    left: u32,
    right: u32,
    pub limit: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Guides {
    pub waist_z: f64,
    pub chest_z: f64,
    pub calf: f64,
    pub arms: [DVec3; 6],
    pub paired: u32,
}

#[repr(C)]
#[derive(Default)]
struct Envelope {
    body: Body,
    rig: Rig,
    guides: Guides,
    next: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct Binding {
    pub body: Body,
    pub rig: Rig,
    pub flare: f64,
    pub limbs: u32,
    pub bones: u32,
}

blood_layout!(Body: 32, 8, height: 24);
blood_layout!(Outline: 24, 8, movement: 16, flared: 8, limbs: 12, separable: 20);
blood_layout!(Plan: 144, 8, align: 128, center: 32, halter: 136);
blood_layout!(Shape: 160, 8, next: 144, phase: 152, cut: 156);
blood_layout!(Vertex: 56, 8, offset: 24, col: 8, fraction: 48);
blood_layout!(Rig: 24, 8, side: 0, pelvis: 8, left: 12, right: 16, limit: 20);
blood_layout!(Guides: 176, 8, waist_z: 0, chest_z: 8, calf: 16, arms: 24, paired: 168);
blood_layout!(Envelope: 240, 8, body: 0, rig: 32, guides: 56, next: 232);
blood_layout!(Binding: 72, 8, body: 0, rig: 32, flare: 56, limbs: 64, bones: 68);

blood_api! {
    fn ad_dress_envelope(
        points: &[DVec3], skin: &Skin, names: &[u8], fields: &[u32], joints: &[DVec3],
        limit: u64, faces: &[Face], scan: &mut Envelope, torso: &mut [u8],
        axes: &mut [DVec2], support: &mut [f64],
    ) -> u32 as EnvelopeCall;
    fn ad_dress_shape(
        task: &mut Shape, axes: &[DVec2], support: &[f64], points: &[DVec3],
        staged: &mut [Vertex], required: &mut [f64], output: &mut [DVec3],
    ) -> u32;
    fn ad_dress_compare(
        source: &[DVec3], fitted: &[DVec3], height: f64, align: u32, output: &mut [DVec3],
    ) -> u32;
    fn ad_dress_resize(
        bodies: &[Body], a: &[f64], b: &[f64], points: &[DVec3], trial: u32, crossings: usize,
        output: &mut [DVec3],
    ) -> u32;
    fn ad_layer_surface(
        points: &[DVec3], body: &Body, movement: &[u8], name: &[u8], placed: u32, out: &mut Outline,
    ) -> u32;
    fn ad_dress_bind(
        bind: &Binding, samples: &[DVec3], points: &Index, full_order: &[usize], full_nodes: &[Node],
        skin: &Skin, output: &mut [Influence], ends: &mut [u32],
    ) -> u32 as DressBindCall;
}

fn buffer<T: Clone>(len: usize, init: T) -> Result<Vec<T>, Fault> {
    super::filled(len, init).ok_or(Fault::Kernel)
}

fn check(stop: &AtomicBool) -> Result<(), Fault> {
    crate::kernel::check_stop(stop, Fault::Cancelled)
}

pub enum Cut {
    Skirt { full_length: bool },
    Dress { align: bool, hem: f64 },
}

pub struct Lattice {
    pub body: Body,
    pub rig: Rig,
    pub guides: Guides,
    axes: [DVec2; SIDES],
    support: Vec<f64>,
}

impl Lattice {
    pub fn build(
        mesh: &Mesh,
        skeleton: &Skeleton,
        limit: u64,
        stop: &AtomicBool,
    ) -> Result<(Self, Vec<bool>), Fault> {
        let mut joints = super::reserved(skeleton.0.len()).map_err(|_| Fault::Kernel)?;
        let (names, fields) = super::paths::assets::pack(skeleton.0.iter().map(|b| {
            joints.push(b.bind.w_axis.truncate());
            &b.name
        }))
        .ok_or(Fault::Kernel)?;
        let mut scan = Envelope::default();
        let mut torso = buffer(mesh.positions.len(), 0)?;
        let mut axes = [DVec2::ZERO; SIDES];
        let mut support = buffer(CELLS, 0.)?;
        loop {
            let previous = scan.next;
            // Each resume borrows the same mesh. Scan owns only scalars and
            // all three output slices stay disjoint until the grid is complete.
            let status = EnvelopeCall {
                points: &mesh.positions,
                skin: &mesh.skin,
                names: &names,
                fields: &fields,
                joints: &joints,
                limit,
                faces: &mesh.faces,
                scan: &mut scan,
                torso: &mut torso,
                axes: &mut axes,
                support: &mut support,
            }
            .invoke();
            match status {
                Some(1)
                    if scan.next == mesh.faces.len() + 1
                        && scan.rig.limit <= 8
                        && scan.guides.paired <= 1 =>
                {
                    break;
                }
                Some(2) if previous == 0 => return Err(Fault::Scale),
                Some(3) if scan.next > previous && scan.next <= mesh.faces.len() => check(stop)?,
                _ => return Err(Fault::Kernel),
            }
        }
        Ok((
            Self {
                body: scan.body,
                rig: scan.rig,
                guides: scan.guides,
                axes,
                support,
            },
            torso.into_iter().map(|v| v != 0).collect(),
        ))
    }

    pub fn panel_rig(&self) -> Option<Rig> {
        (self.rig.pelvis != u32::MAX).then_some(self.rig)
    }

    /// Uninterpolated radial support for comparing the complete lattice.
    pub fn support(&self) -> &[f64] {
        &self.support
    }

    pub fn shape(
        &self,
        points: &[DVec3],
        gap: f64,
        cut: Cut,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>, Fault> {
        let (cut, align, hem) = match cut {
            Cut::Skirt { full_length } => (u32::from(!full_length), false, 0.),
            Cut::Dress { align, hem } => (2, align, hem),
        };
        let mut task = Shape {
            plan: Plan {
                body: self.body,
                align: align.into(),
                hem,
                gap,
                ..Plan::default()
            },
            cut,
            ..Shape::default()
        };
        let (mut staged, mut required, mut output) = (Vec::new(), Vec::new(), Vec::new());
        loop {
            match ad_dress_shape(
                &mut task,
                &self.axes,
                &self.support,
                points,
                &mut staged,
                &mut required,
                &mut output,
            ) {
                Some(1) => return Ok(output),
                Some(2) => return Err(Fault::Bodice),
                Some(3) => return Err(Fault::Axis),
                Some(4) => return Err(Fault::Outline),
                Some(5) => return Err(Fault::Height),
                Some(9) => return Err(Fault::Neckline),
                // Keep planning errors ahead of cancellation, but never
                // allocate the next batch's buffers for a cancelled fit.
                Some(6) => {
                    check(stop)?;
                    staged = buffer(points.len(), Vertex::default())?;
                    required = buffer(CELLS, 0.)?;
                }
                Some(7) => {
                    check(stop)?;
                    output = buffer(points.len(), DVec3::ZERO)?;
                }
                Some(8) => check(stop)?,
                _ => return Err(Fault::Kernel),
            }
        }
    }

    pub fn resize(&self, target: &Self, points: &[DVec3]) -> Option<Vec<DVec3>> {
        let mut out = buffer(points.len(), DVec3::ZERO).ok()?;
        let mapping = [self.body, target.body];
        let status = ad_dress_resize(
            &mapping,
            &self.support,
            &target.support,
            points,
            0,
            0,
            &mut out,
        )?;
        (status == 1).then_some(out)
    }
}

/// A scan may continue without retaining either support grid.
pub struct Trials {
    target: Body,
    trial: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Project,
    Measure,
    Accept,
    Reject,
}

impl Trials {
    pub fn mapped(target: Body) -> Self {
        Self { target, trial: 1 }
    }

    /// The scanner owns the measured points. Only the unpublished affine
    /// copy is widened between scans, even after a rejected projection.
    pub fn decide(&mut self, crossings: usize, affine: &mut [DVec3]) -> Option<Decision> {
        self.trial = ad_dress_resize(
            std::slice::from_ref(&self.target),
            &[],
            &[],
            &[],
            self.trial,
            crossings,
            affine,
        )?;
        Some(match self.trial {
            2 => Decision::Project,
            3..=5 => Decision::Measure,
            6 => Decision::Accept,
            7 => Decision::Reject,
            _ => return None,
        })
    }
}

pub fn compare(source: &[DVec3], fitted: &[DVec3], height: f64, align: bool) -> Option<Vec<DVec3>> {
    let mut out = buffer(source.len(), DVec3::ZERO).ok()?;
    // SAFETY: three live vector slices with element lengths and disjoint output.
    let status = ad_dress_compare(source, fitted, height, align.into(), &mut out)?;
    (status == 1).then_some(out)
}

pub fn outline(points: &[DVec3], body: Body) -> Option<Outline> {
    surface(points, body, &[], "", false)
}

pub fn surface(
    points: &[DVec3],
    body: Body,
    movement: &[u8],
    name: &str,
    placed: bool,
) -> Option<Outline> {
    let mut outline = Outline::default();
    let ok = ad_layer_surface(
        points,
        &body,
        movement,
        name.as_bytes(),
        placed.into(),
        &mut outline,
    )?;
    (ok == 1
        && outline.movement as usize <= movement.len()
        && outline.separable <= u32::from(!placed)
        && outline.flared <= u32::from(!points.is_empty()))
    .then_some(outline)
}

/// Append one batch to a private, disposable skin. Both producers write
/// row ends relative to the batch. Fresh binding requires nonempty bounded
/// rows, while a hem repair can copy unchanged rows of any previous width.
pub(super) fn append_rows(
    skin: &mut Skin,
    count: usize,
    capacity: usize,
    width: std::ops::RangeInclusive<usize>,
    write: impl FnOnce(&mut [Influence], &mut [u32]) -> Option<u32>,
) -> Option<()> {
    let base = skin.influences.len();
    let start = skin.offsets.len();
    skin.influences.try_reserve(capacity).ok()?;
    skin.offsets.try_reserve(count).ok()?;
    skin.influences.resize(
        base + capacity,
        Influence {
            bone: BoneId(0),
            weight: 0.,
        },
    );
    skin.offsets.resize(start + count, 0);
    let ends = &mut skin.offsets[start..];
    if write(&mut skin.influences[base..], ends)? != 1 {
        return None;
    }
    let mut previous = 0;
    for end in ends {
        let next = *end as usize;
        let size = next.checked_sub(previous)?;
        if next > capacity || !width.contains(&size) {
            return None;
        }
        *end = u32::try_from(base + next).ok()?;
        previous = next;
    }
    skin.influences.truncate(base + previous);
    Some(())
}

impl Binding {
    /// Both indices must address this unposed body. Keep the new skin
    /// private until all batches and their relative offsets are valid.
    pub fn skin(
        &self,
        body: &Mesh,
        torso: Index<'_>,
        full: Option<Index<'_>>,
        samples: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Skin, Fault> {
        let matches = |index: &Index<'_>| {
            std::ptr::eq(index.points, body.positions.as_slice())
                && std::ptr::eq(index.faces, body.faces.as_slice())
                && index.flags.len() == body.faces.len()
        };
        if !matches(&torso)
            || full.as_ref().is_some_and(|index| !matches(index))
            || full.is_some() != (self.limbs != 0)
            || self.bones != body.skin.bones
            || self.rig.limit > 8
        {
            return Err(Fault::Kernel);
        }
        let (full_order, full_nodes) = full.map(|q| (q.order, q.nodes)).unwrap_or_default();
        let mut skin = Skin {
            bones: self.bones,
            offsets: vec![0],
            influences: vec![],
        };
        for samples in samples.chunks(512) {
            check(stop)?;
            let limit = self.rig.limit as usize;
            append_rows(
                &mut skin,
                samples.len(),
                samples.len() * limit,
                1..=limit,
                |output, ends| {
                    DressBindCall {
                        bind: self,
                        samples,
                        points: &torso,
                        full_order,
                        full_nodes,
                        skin: &body.skin,
                        output,
                        ends,
                    }
                    .invoke()
                },
            )
            .ok_or(Fault::Kernel)?;
        }
        Ok(skin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lattice() -> Lattice {
        Lattice {
            rig: Rig::default(),
            guides: Guides::default(),
            body: Body {
                origin: DVec3::ZERO,
                height: 1.75,
            },
            axes: std::array::from_fn(|i| {
                DVec2::from_angle(std::f64::consts::TAU * i as f64 / SIDES as f64)
            }),
            support: vec![0.14; CELLS],
        }
    }

    #[test]
    fn sparse_rows_rebase_and_keep_each_producers_width_rules() {
        let apply = |ends: &[u32], width, status| {
            let mut skin = Skin {
                bones: 1,
                offsets: vec![0, 1],
                influences: vec![Influence {
                    bone: BoneId(0),
                    weight: 1.,
                }],
            };
            append_rows(&mut skin, ends.len(), 4, width, |out, rows| {
                assert_eq!(out.len(), 4);
                rows.copy_from_slice(ends);
                status
            })?;
            Some((skin.offsets, skin.influences.len()))
        };
        assert_eq!(apply(&[1, 3], 1..=2, Some(1)), Some((vec![0, 1, 2, 4], 4)));
        assert_eq!(
            apply(&[0, 3, 3], 0..=4, Some(1)),
            Some((vec![0, 1, 1, 4, 4], 4))
        );
        for ends in [[0, 2], [1, 1], [1, 4], [2, 1], [2, 5]] {
            assert!(apply(&ends, 1..=2, Some(1)).is_none());
        }
        for ends in [[2, 1], [2, 5], [0, u32::MAX]] {
            assert!(apply(&ends, 0..=4, Some(1)).is_none());
        }
        for status in [None, Some(0), Some(2)] {
            assert!(apply(&[1, 2], 1..=2, status).is_none());
        }
    }

    #[test]
    fn panel_batches_skip_unused_trees_and_abort_on_late_failure() {
        let body = Mesh {
            positions: vec![DVec3::ZERO],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 0,
            skin: Skin {
                bones: 1,
                offsets: vec![],
                influences: vec![],
            },
        };
        let index = || Index {
            points: &body.positions,
            faces: &body.faces,
            flags: &[],
            order: &[],
            nodes: &[],
        };
        let bind = Binding {
            body: Body {
                origin: DVec3::ZERO,
                height: 1.,
            },
            bones: 1,
            rig: Rig {
                limit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let mut points = [DVec3::ZERO; 513];
        let run = |points: &[DVec3]| bind.skin(&body, index(), None, points, &stop);
        let skin = run(&points).unwrap();
        assert_eq!(skin.offsets, (0..=513).collect::<Vec<_>>());
        assert_eq!(skin.influences.len(), 513);
        points[512] = DVec3::Y;
        assert_eq!(run(&points), Err(Fault::Kernel));
        let other = [DVec3::ZERO];
        let foreign = Index {
            points: &other,
            ..index()
        };
        assert_eq!(
            bind.skin(&body, foreign, None, &points[..1], &stop),
            Err(Fault::Kernel)
        );
        stop.store(true, Ordering::Relaxed);
        assert_eq!(run(&points), Err(Fault::Cancelled));
    }

    #[test]
    fn plan_errors_precede_cancellation_and_each_projection_error_survives() {
        let env = lattice();
        let stop = AtomicBool::new(true);
        let p = DVec3::new(0.11, 0.4, 0.);
        let mut points = vec![p; BATCH + 1];
        let fit =
            |points: &[DVec3], gap| env.shape(points, gap, Cut::Skirt { full_length: true }, &stop);
        assert_eq!(fit(&points, 0.008), Err(Fault::Bodice));
        points[1].y = 0.9;
        points[BATCH].x = 0.;
        assert_eq!(fit(&points, 0.008), Err(Fault::Cancelled));
        stop.store(false, Ordering::Relaxed);
        assert_eq!(fit(&points, 0.008), Err(Fault::Axis));
        assert_eq!(fit(&points, 1.), Err(Fault::Outline));
        points[BATCH] = p.with_y(env.body.height);
        assert_eq!(fit(&points, 0.008), Err(Fault::Height));
        assert_eq!(fit(&points, f64::NAN), Err(Fault::Kernel));
    }

    #[test]
    fn short_skirt_uses_the_matching_raw_batch_across_seams() {
        let env = lattice();
        let stop = AtomicBool::new(false);
        let seam = DVec3::new(0.11, 0.4, 0.);
        let mut points = vec![seam; BATCH * 2 + 1];
        points[0].y = 0.9;
        points[BATCH + 1].x = -0.10;
        let fit = |short: bool| {
            env.shape(
                &points,
                0.008,
                Cut::Skirt {
                    full_length: !short,
                },
                &stop,
            )
            .unwrap()
        };
        let full = fit(false);
        let short = fit(true);
        assert!(full[BATCH].x > seam.x);
        assert_eq!(full[BATCH - 1], full[BATCH]);
        assert_eq!(full[BATCH], full[BATCH * 2]);
        assert_eq!(short[0], full[0]);
        assert_eq!(short[1..], points[1..]);
    }
}
