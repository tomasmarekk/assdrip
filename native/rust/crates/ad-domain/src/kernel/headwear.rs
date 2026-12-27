//! Borrow the existing topology and signed surface index for rigid headwear.
//! Grids and ranked trials are private to each solve and discarded on error.
use super::{invoke, nearest::Index};
use crate::{Face, FaceId, Mesh};
use glam::{DMat3, DVec3};
use std::sync::atomic::{AtomicBool, Ordering};

pub use crate::kernel::GeometryError as Rejected;
use Rejected::{Cancelled, Invalid};

#[derive(Default, Debug, Copy, Clone)]
#[repr(C)]
pub struct Survey {
    pub turn: DMat3,
    pub center: DVec3,
    pub span: DVec3,
    pub score: f64,
    low: DVec3,
    high: DVec3,
    first: u64,
    view: u32,
    pub up: u32,
}

#[derive(Default)]
#[repr(C)]
pub struct CrownPlan {
    turn: DMat3,
    center: DVec3,
    span: DVec3,
    top: f64,
    height: f64,
    yaw: DMat3,
    goal: DVec3,
    scale: f64,
    extent: f64,
    trial: u64,
}

impl CrownPlan {
    pub fn new(turn: DMat3, center: DVec3, span: DVec3, top: f64, height: f64) -> Self {
        Self {
            turn,
            center,
            span,
            top,
            height,
            ..Self::default()
        }
    }

    /// Skip candidates that block the eyes. Each accepted trial still
    /// requires the caller's full-resolution triangle intersection check.
    pub fn propose(
        &mut self,
        body: &[DVec3],
        points: &[DVec3],
        candidate: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<bool, Rejected> {
        while self.trial < 10 {
            Rejected::check(stop)?;
            let next = self.trial + 1;
            match ad_head_crown(body, points, self, candidate) {
                Some(1) => return Ok(false),
                Some(2) if self.trial == next => return Ok(true),
                Some(3) if self.trial == next => continue,
                _ => return Err(Invalid),
            }
        }
        Ok(false)
    }
}

#[derive(Default)]
#[repr(C)]
pub struct Frame {
    pub turn: DMat3,
    pub bridge: DVec3,
    pub scale: f64,
    pub width: f64,
    pub depth: f64,
    pub dest: DVec3,
    pub pivot: DVec3,
}

#[derive(Default, Copy, Clone)]
#[repr(C)]
struct Trial {
    score: f64,
    at: DVec3,
    turn: DMat3,
}

#[derive(Default)]
#[repr(C)]
struct VisorSearch {
    low: DVec3,
    high: DVec3,
    dest: DVec3,
    first: usize,
    filled: usize,
    next: u32,
}

blood_layout!(Survey: 192, 8, center: 72, span: 96, score: 120, low: 128, high: 152, first: 176, view: 184, up: 188);
blood_layout!(CrownPlan: 256, 8, trial: 248, yaw: 136);
blood_layout!(Frame: 168, 8, bridge: 72, scale: 96, width: 104, depth: 112, dest: 120, pivot: 144);
blood_layout!(Trial: 104, 8, at: 8, turn: 32);
blood_layout!(VisorSearch: 96, 8, high: 24, dest: 48, first: 72, filled: 80, next: 88);

blood_api! {
    fn ad_head_crown(
        body: &[DVec3], points: &[DVec3], plan: &mut CrownPlan, candidate: &mut [DVec3],
    ) -> u32;
    fn ad_visor_inside(
        skin: &Index,
        points: &[DVec3],
    ) -> u32;
    fn ad_visor_pose(
        mode: u32, turn: &DMat3, center: &DVec3, scale: f64, points: &[DVec3], output: &mut [DVec3],
    ) -> u32;
    fn ad_head_orient(
        points: &[DVec3], mid: &DVec3, size: &DVec3, mode: u32, result: &mut DMat3,
    ) -> f64;
    fn ad_head_strap(
        points: &[DVec3], size: &DVec3, a: &DVec3, b: &DVec3, eye: f64, pivot: &mut [DVec3],
    ) -> f64;
    fn ad_visor_rank(
        skin: &Index, points: &[DVec3], frame: &[Face], occupied: &mut [u8],
        probes: &mut [DVec3], trials: &mut [Trial], search: &mut VisorSearch,
    ) -> u32;
    fn ad_head_scan(
        points: &[DVec3], faces: &[Face], body: &[DVec3], cancelled: u32,
        survey: &mut Survey, cells: &mut [f64], frame: &mut [Frame],
    ) -> u32 as HeadScanCall;
}

// All buffers remain host-owned, including the fixed reference shape for
// each family of trials. An incomplete projection is resumed in place.
#[repr(C)]
#[derive(Default)]
pub struct HeadSearch {
    stage: u64,
    trial: u64,
    cursor: u64,
    best: u64,
    height: f64,
    shift: DVec3,
    accepted: DVec3,
    delta: DVec3,
    pivot: DVec3,
    offsets: [DVec3; 5],
}

blood_layout!(HeadSearch: 256, 8, offsets: 136, trial: 8);

blood_api! {
    fn ad_head_adjust(
        skin: &Index,
        cloth: &[Face], crossed: &[FaceId], joints: &[DVec3], glasses: u32, points: &mut [DVec3],
        candidate: &mut [DVec3], saved: &mut [DVec3], fit: &mut HeadSearch,
    ) -> u32 as HeadAdjustCall;
}

pub struct Clearance<'a> {
    pub skin: Index<'a>,
    pub cloth: &'a [Face],
    pub joints: &'a [DVec3],
    pub glasses: bool,
}

pub enum Adjustment {
    Done,
    Score,
    Conform,
}

impl Clearance<'_> {
    pub fn propose(
        &self,
        state: &mut HeadSearch,
        crossed: &[FaceId],
        fitted: &mut [DVec3],
        candidate: &mut [DVec3],
        saved: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<Adjustment, Rejected> {
        loop {
            Rejected::check(stop)?;
            // SAFETY: immutable BVH and mesh, distinct pose arrays and
            // exclusive repr(C) search state live for the complete call.
            match (HeadAdjustCall {
                skin: &self.skin,
                cloth: self.cloth,
                crossed,
                joints: self.joints,
                glasses: self.glasses.into(),
                points: fitted,
                candidate,
                saved,
                fit: state,
            })
            .invoke()
            {
                Some(1) => return Ok(Adjustment::Done),
                Some(2) => return Ok(Adjustment::Score),
                Some(3) => return Ok(Adjustment::Conform),
                Some(4) => continue,
                _ => return Err(Invalid),
            }
        }
    }
}

pub enum Projection {
    Visor,
    Crown,
    Fixed(DMat3),
}

impl Survey {
    // All candidate directions reuse this one raster. No partial result
    // escapes if the solver stops during a view or rejects a later page.
    fn scan(
        &mut self,
        points: &[DVec3],
        faces: &[Face],
        body: &[DVec3],
        mut frame: Option<Frame>,
        stop: &AtomicBool,
    ) -> Result<Option<Frame>, Rejected> {
        if faces.is_empty() {
            return Ok(None);
        }
        let mut cells = vec![0.; if self.view == 0 { 72 * 72 } else { 96 * 96 }];
        loop {
            let previous = (self.view, self.first);
            match (HeadScanCall {
                points,
                faces,
                body,
                cancelled: stop.load(Ordering::Relaxed).into(),
                survey: self,
                cells: &mut cells,
                frame: frame.as_mut_slice(),
            })
            .invoke()
            {
                Some(1) => return Ok(None),
                Some(2) => {
                    return frame
                        .filter(|f| {
                            f.turn.is_finite() && f.scale.is_finite() && f.bridge.is_finite()
                        })
                        .map(Some)
                        .ok_or(Invalid);
                }
                Some(3) if (self.view, self.first) > previous => (),
                Some(4) => return Err(Cancelled),
                _ => return Err(Invalid),
            }
        }
    }
}

pub fn opening(
    points: &[DVec3],
    faces: &[Face],
    projection: Projection,
    stop: &AtomicBool,
) -> Result<Option<Survey>, Rejected> {
    let mut best = Survey::default();
    match projection {
        Projection::Visor => (),
        Projection::Crown => best.view = 3,
        Projection::Fixed(turn) => {
            best.view = u32::MAX;
            best.turn = turn;
        }
    }
    best.scan(points, faces, &[], None, stop)?;
    if best.score == 0. {
        return Ok(None);
    }
    if !best.center.is_finite()
        || !best.span.is_finite()
        || !best.score.is_finite()
        || !best.turn.is_finite()
    {
        return Err(Invalid);
    }
    Ok(Some(best))
}

pub fn orient(
    points: &[DVec3],
    mid: DVec3,
    size: DVec3,
    hat: bool,
    mut fallback: DMat3,
) -> Result<DMat3, &'static str> {
    match ad_head_orient(points, &mid, &size, hat.into(), &mut fallback) {
        Some(1.) if fallback.is_finite() => Ok(fallback),
        Some(-2.) => Err("Check the accessory dimensions."),
        _ => Err("Cannot resolve the headwear geometry."),
    }
}

pub fn symmetric(points: &[DVec3], up: usize) -> Result<(f64, DMat3), Rejected> {
    if up >= 3 {
        return Err(Invalid);
    }
    let mut turn = DMat3::IDENTITY;
    let score = ad_head_orient(points, &DVec3::ZERO, &DVec3::ZERO, 2 + up as u32, &mut turn)
        .ok_or(Invalid)?;
    (score.is_finite() && score >= 0. && turn.is_finite())
        .then_some((score, turn))
        .ok_or(Invalid)
}

pub fn frame(
    mesh: &Mesh,
    width: f64,
    depth: f64,
    stop: &AtomicBool,
) -> Result<Option<Frame>, Rejected> {
    let fixed = Frame {
        width,
        depth,
        ..Frame::default()
    };
    Survey::default().scan(&mesh.positions, &mesh.faces, &[], Some(fixed), stop)
}

pub fn worn_frame(
    mesh: &Mesh,
    body: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Frame>, Rejected> {
    // An empty eye band has the same negative-infinite extents as empty
    // bounds. It is rejected only if the scan reaches frame construction.
    let empty = Frame {
        width: f64::NEG_INFINITY,
        depth: f64::NEG_INFINITY,
        ..Frame::default()
    };
    Survey::default().scan(&mesh.positions, &mesh.faces, body, Some(empty), stop)
}

/// Resume the normal search at the last scale proposal. Ties keep the
/// supplied pose. Score all five rigid proposals against the same face.
#[cfg(any(test, garment_differential))]
pub fn offsets(
    body: &[DVec3],
    points: &[DVec3],
    head: DVec3,
    height: f64,
    visor: bool,
) -> Result<[DVec3; 5], Rejected> {
    let mut fit = HeadSearch {
        stage: 2, // HEAD_SCALE
        trial: 4,
        best: 1,
        height,
        ..Default::default()
    };
    let mut fitted = points.to_vec();
    let mut candidate = points.to_vec();
    let mut saved = points.to_vec();
    let search = Clearance {
        skin: Index {
            points: body,
            ..Default::default()
        },
        cloth: &[Face {
            vertices: [crate::VertexId(0); 3],
            slot: 0,
        }],
        joints: &[head],
        glasses: visor,
    };
    let stop = AtomicBool::new(false);
    for i in 0..fit.offsets.len() {
        let status = search.propose(
            &mut fit,
            &[FaceId(0)],
            &mut fitted,
            &mut candidate,
            &mut saved,
            &stop,
        )?;
        let delta = fit.offsets[i];
        if !matches!(status, Adjustment::Score)
            || !delta.is_finite()
            || fitted != points
            || saved != points
            || !candidate.iter().zip(points).all(|(&q, &p)| {
                q.to_array().map(f64::to_bits) == (p + delta).to_array().map(f64::to_bits)
            })
        {
            return Err(Invalid);
        }
    }
    Ok(fit.offsets)
}

pub fn strap(
    points: &[DVec3],
    size: DVec3,
    a: DVec3,
    b: DVec3,
    eye: f64,
) -> Result<Option<(f64, DVec3)>, Rejected> {
    let mut pivot = DVec3::ZERO;
    // SAFETY: immutable vectors and a separate output location.
    let scale = ad_head_strap(points, &size, &a, &b, eye, std::slice::from_mut(&mut pivot))
        .ok_or(Invalid)?;
    if !scale.is_finite() || scale < 0. || !pivot.is_finite() {
        return Err(Invalid);
    }
    Ok((scale > 0.).then_some((scale, pivot)))
}

pub fn flex(points: &mut [DVec3], width: f64) -> Result<bool, Rejected> {
    // SAFETY: the scratch slice is exclusively borrowed for the synchronous call.
    match ad_visor_pose(5, &DMat3::IDENTITY, &DVec3::ZERO, width, &[], points) {
        Some(1) => Ok(false),
        Some(2) => Ok(true),
        _ => Err(Invalid),
    }
}

/// Only complete candidates reach the host's exact crossing test.
pub enum VisorPose {
    Local(DMat3, DVec3, f64),
    Ranked(DVec3, DMat3),
    Expand(DVec3, u32),
}

impl VisorPose {
    pub fn apply(
        self,
        points: &[DVec3],
        output: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<(), Rejected> {
        if points.len() != output.len() {
            return Err(Invalid);
        }
        let (mode, turn, center, scale) = match self {
            Self::Local(turn, bridge, scale) => (0, turn, bridge, scale),
            Self::Ranked(at, turn) => (1, turn, at, 1.),
            Self::Expand(pivot, i @ 0..=2) => (i + 2, DMat3::IDENTITY, pivot, 1.),
            Self::Expand(..) => return Err(Invalid),
        };
        for (src, dst) in points.chunks(4096).zip(output.chunks_mut(4096)) {
            Rejected::check(stop)?;
            if ad_visor_pose(mode, &turn, &center, scale, src, dst) != Some(1) {
                return Err(Invalid);
            }
        }
        Ok(())
    }
}

/// The scheduler supplies up to 128 consecutive points per worker.
pub fn visor_inside(skin: &Index<'_>, points: &[DVec3]) -> Option<usize> {
    let count = ad_visor_inside(skin, points)?.checked_sub(1)? as usize;
    (count <= points.len()).then_some(count)
}

pub fn proposals(
    index: Index<'_>,
    faces: &[Face],
    points: &[DVec3],
    (low, high): (DVec3, DVec3),
    dest: DVec3,
    stop: &AtomicBool,
) -> Result<impl Iterator<Item = (DVec3, DMat3)> + use<>, Rejected> {
    if faces.is_empty() {
        return Err(Invalid);
    }
    let mut search = VisorSearch {
        low,
        high,
        dest,
        ..Default::default()
    };
    let mut occupied = [0u8; 4096];
    let mut probes = vec![DVec3::ZERO; 4096];
    let mut trials = vec![Trial::default(); 28];
    loop {
        Rejected::check(stop)?;
        let before = (search.first, search.next);
        match ad_visor_rank(
            &index,
            points,
            faces,
            &mut occupied,
            &mut probes,
            &mut trials,
            &mut search,
        ) {
            Some(1) if (search.first, search.next) > before => continue,
            Some(n @ 5..=28) if search.first == faces.len() => trials.truncate(n as usize),
            _ => return Err(Invalid),
        }
        if trials
            .iter()
            .any(|t| !t.score.is_finite() || !t.at.is_finite() || !t.turn.is_finite())
        {
            return Err(Invalid);
        }
        return Ok(trials.into_iter().map(|t| (t.at, t.turn)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projected_head_clearance_prefers_a_short_rigid_move() {
        let body = [DVec3::Y * 0.15];
        let hat = [DVec3::Y * 0.147];
        let shifts = offsets(&body, &hat, DVec3::ZERO, 0.15, false).unwrap();
        assert!(shifts[0].y > 0.003 && shifts[0].y < 0.006);
        assert_eq!(shifts[0].z, 0.);
        assert!(shifts.iter().all(|q| q.x == 0. && q.y < 0.05));
    }

    #[test]
    fn orient_preserves_yaw_and_rejects_invalid_original_or_leveled_frames() {
        let fallback = DMat3::from_rotation_y(0.137);
        let turn = |points: &[DVec3]| orient(points, DVec3::ZERO, DVec3::ONE, true, fallback);
        assert_eq!(turn(&[DVec3::Y]), Ok(fallback));
        assert_eq!(turn(&[]), Err("Cannot resolve the headwear geometry."));
        assert_eq!(turn(&[DVec3::Y, DVec3::NAN]), turn(&[]));
        let high = DVec3::splat(f64::MAX);
        assert_eq!(
            turn(&[DVec3::X, high, -high]),
            Err("Check the accessory dimensions.")
        );
        let mut points = vec![DVec3::X; 8193];
        points[8191] = DVec3::NAN; // Not visited by the principal-axis sample.
        assert_eq!(turn(&points), turn(&[]));
        assert_eq!(symmetric(&[DVec3::Y], usize::MAX), Err(Invalid));
        assert_eq!(symmetric(&[DVec3::Y; 4097], 1), Err(Invalid));
    }

    #[test]
    fn visor_poses_preserve_rounding_across_pages_and_reject_partial_buffers() {
        let src = (0..8193)
            .map(|i| DVec3::new(i as f64 / 51., (i as f64 - 359.) / 33., -0.))
            .collect::<Vec<_>>();
        let mut out = vec![DVec3::ZERO; src.len()];
        let turn = DMat3::from_rotation_x(-0.09) * DMat3::from_rotation_y(0.27);
        let pivot = DVec3::new(0.0092, -0.6, 0.0007);
        let stop = AtomicBool::new(false);
        let trial = || VisorPose::Ranked(pivot, turn);
        assert_eq!(
            trial().apply(&src, &mut out, &AtomicBool::new(true)),
            Err(Cancelled)
        );
        assert!(out.iter().all(|&p| p == DVec3::ZERO));
        assert_eq!(trial().apply(&src, &mut out[..4096], &stop), Err(Invalid));
        assert_eq!(
            VisorPose::Expand(pivot, 3).apply(&src, &mut out, &stop),
            Err(Invalid)
        );
        let check = |out: &[DVec3], f: &dyn Fn(DVec3) -> DVec3| {
            for (&p, &q) in src.iter().zip(out) {
                assert_eq!(
                    f(p).to_array().map(f64::to_bits),
                    q.to_array().map(f64::to_bits)
                );
            }
        };
        VisorPose::Local(turn, pivot, 0.796)
            .apply(&src, &mut out, &stop)
            .unwrap();
        check(&out, &|p| (turn * p - pivot) * 0.796);
        trial().apply(&src, &mut out, &stop).unwrap();
        check(&out, &|p| pivot + turn * p);
        for (i, (scale, shift)) in [(1.01, -0.003), (1.04, 0.), (1.08, 0.)]
            .into_iter()
            .enumerate()
        {
            VisorPose::Expand(pivot, i as u32)
                .apply(&src, &mut out, &stop)
                .unwrap();
            check(&out, &|p| pivot + (p - pivot) * scale + DVec3::Z * shift);
        }
    }

    #[test]
    fn visor_scan_rejects_a_broken_tail_before_ranking_and_honours_cancellation() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let mut faces = vec![
            Face {
                vertices: [0, 1, 2].map(crate::VertexId),
                slot: 0
            };
            4097
        ];
        faces[4096].vertices[2] = crate::VertexId(3);
        let run = |faces: &[Face], cancel| {
            proposals(
                Index::default(),
                faces,
                &points,
                (DVec3::ZERO, DVec3::ONE),
                DVec3::ZERO,
                &AtomicBool::new(cancel),
            )
            .err()
        };
        assert_eq!(run(&faces, false), Some(Invalid));
        assert_eq!(run(&faces, true), Some(Cancelled));
        assert_eq!(run(&[], true), Some(Invalid));
    }

    #[test]
    fn crown_views_preserve_the_original_arc_and_rotation_order() {
        let directions = [
            [0, 1, 0],
            [0, -1, 0],
            [1, 0, 0],
            [-1, 0, 0],
            [0, 0, 1],
            [0, 0, -1],
            [0, 2, 1],
            [0, 2, -1],
            [1, 2, 0],
            [-1, 2, 0],
            [0, 1, 1],
            [0, 1, -1],
            [1, 1, 0],
            [-1, 1, 0],
            [1, 0, 1],
            [1, 0, -1],
            [-1, 0, 1],
            [-1, 0, -1],
            [0, -1, 1],
            [0, -1, -1],
            [1, -1, 0],
            [-1, -1, 0],
        ];
        // A box with an open bottom. For each tested orientation its
        // opening wins on that page, even when more views would follow.
        let faces = [
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ]
        .map(|ids| Face {
            vertices: ids.map(crate::VertexId),
            slot: 0,
        });
        let mut cells = vec![0.; 96 * 96];
        for (i, d) in directions.into_iter().enumerate() {
            let up = DVec3::from_array(d.map(f64::from)).normalize();
            let turn = if i == 0 {
                DMat3::IDENTITY
            } else {
                DMat3::from_quat(glam::DQuat::from_rotation_arc(up, DVec3::Y))
            };
            let points = [
                [-1., 0., -1.],
                [1., 0., -1.],
                [1., 0., 1.],
                [-1., 0., 1.],
                [-1., 1., -1.],
                [1., 1., -1.],
                [1., 1., 1.],
                [-1., 1., 1.],
            ]
            .map(|xyz| turn.transpose() * DVec3::from_array(xyz));
            let mut survey = Survey {
                view: 3 + i as u32,
                ..Survey::default()
            };
            let status = (HeadScanCall {
                points: &points,
                faces: &faces,
                body: &[],
                cancelled: 0,
                survey: &mut survey,
                cells: &mut cells,
                frame: &mut [],
            })
            .invoke();
            assert!(
                matches!(status, Some(1 | 3)) && survey.score > 0.7,
                "view {i}"
            );
            assert_eq!(
                survey.turn.to_cols_array().map(f64::to_bits),
                turn.to_cols_array().map(f64::to_bits),
                "view {i}"
            );
        }
    }

    #[test]
    fn invalid_projection_and_flex_are_not_negative_matches() {
        let points = [DVec3::ZERO, DVec3::Y, DVec3::Z];
        let bad = Face {
            vertices: [0, 1, 3].map(crate::VertexId),
            slot: 0,
        };
        for cancelled in [false, true] {
            let err = opening(
                &points,
                std::slice::from_ref(&bad),
                Projection::Visor,
                &AtomicBool::new(cancelled),
            )
            .unwrap_err();
            assert_eq!(err, if cancelled { Cancelled } else { Invalid });
        }
        let mut arms = [DVec3::ZERO, DVec3::NEG_Z];
        assert_eq!(flex(&mut arms, 1.), Ok(false));
        assert_eq!(flex(&mut arms, 0.), Err(Invalid));
        assert!(
            strap(&points, DVec3::ONE, DVec3::ZERO, DVec3::ONE, 0.)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            strap(&points, DVec3::ZERO, DVec3::ZERO, DVec3::ONE, 0.),
            Err(Invalid)
        );
    }
}
