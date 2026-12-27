use super::*;
use crate::studio::PatternSelection;
use ad_domain::kernel::studio::{
    Binding, FitGap, Hit, Tailoring,
    author::{self as fit, Action, Decision, FitReview, Route},
};
use ad_domain::{BoneId, Mesh, Revision, kernel::pattern::orientation::PatternRoute};
use ad_geometry::{Failure, Surface, diagnosis};
use ad_interchange::{Profile, validate_mesh};
use ad_project::edit::{Layout, Solved};
use std::borrow::Cow;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub enum Operation {
    Inspect,
    Dress {
        align: bool,
    },
    Fit,
    Correct,
    Conform,
    Slide {
        ease: Option<f64>,
        placement: ad_project::edit::Placement,
        cached: Option<Vec<glam::DVec3>>,
        clip: Option<Arc<ad_interchange::Clip>>,
    },
    FitRegion(region::Region),
    Refine(Arc<ad_interchange::Clip>),
    AdaptWeights(Arc<ad_interchange::Clip>),
    Neckline {
        offset: f64,
        ease: Option<f64>,
    },
    Smooth {
        passes: u8,
        part: Option<usize>,
        folds: Option<Arc<ad_interchange::Clip>>,
    },
    Bind {
        distance_mm: f64,
    },
    Transfer {
        distance_mm: f64,
        pin: Vec<(BoneId, Vec<usize>)>,
    },
}
// Only the approved source layout may supply locks and lining to a chained
// transfer. Temporary changes to placement or a frozen mask stay local.
struct WeightTarget<'a> {
    layout: &'a Layout,
    distance_mm: f64,
    pin: Vec<(BoneId, Vec<usize>)>,
}

fn influence_limit(profile: &Profile) -> u64 {
    profile.meta["max_garment_influences"]
        .as_u64()
        .unwrap_or(u64::MAX)
}

// Keep the topology and binding independent when sizing an already
// fitted garment. The new positions are owned by this private draft.
fn fitted_mesh(topology: &Mesh, positions: Vec<glam::DVec3>, skin: &ad_domain::Skin) -> Mesh {
    Mesh {
        positions,
        faces: topology.faces.clone(),
        corners: topology.corners.clone(),
        uv_sets: topology.uv_sets,
        slots: topology.slots,
        skin: skin.clone(),
    }
}

impl WeightTarget<'_> {
    fn apply(
        self,
        profile: &Profile,
        mesh: &mut Mesh,
        limit: usize,
        registration: Option<(&PatternRoute, bool)>,
        stop: &AtomicBool,
    ) -> Result<(transfer_review::Review, String)> {
        use crate::studio::pattern::{self, Cut};
        use ad_motion::Registration;
        if !self.layout.gap_mm.is_finite() {
            return Err(Error::new("AD_FIT", "Invalid placement request."));
        }
        let (route, auto_range) = registration.unzip();
        let mut pinned = std::collections::BTreeMap::new();
        for (bone, points) in self.pin {
            for i in points {
                pinned.insert(i, [(bone, 1.)].into());
            }
        }
        let options = ad_motion::Options {
            lining: &self.layout.lining,
            limit,
            distance_m: self.distance_mm / 1000.,
            pinned: &pinned,
        };

        let registration = match route {
            Some(r) if r.armholes != 0 => Registration::Sleeves(&profile.rig),
            Some(r) if r.cut == Cut::Legs as u8 => Registration::Trousers(&profile.rig),
            Some(_) => Registration::Aligned,
            None => Registration::None,
        };
        let mut tx = ad_motion::transfer_with_registration(
            &profile.body,
            mesh,
            options,
            registration,
            auto_range.unwrap_or(false),
            stop,
        )
        .map_err(failure)?;
        if route.is_some_and(|r| r.balance != 0) {
            pattern::balance_hem(profile, mesh, &mut tx, limit, stop)?;
        }
        let invalid = || failure(Failure::InvalidInput);
        let locks = ad_domain::kernel::weights::PreparedLocks::new(
            &self.layout.weight_locks,
            mesh.positions.len(),
            tx.skin.bones,
        )
        .ok_or_else(invalid)?;
        let (report, summary) = transfer_review::Review::assess(&tx, &pinned, &locks)?;
        mesh.skin = if self.layout.weight_locks.is_empty() {
            tx.skin
        } else {
            ad_domain::kernel::weights::correct(&tx.skin, locks, &Default::default(), limit)
                .ok_or_else(invalid)?
        };

        Ok((report, summary))
    }
}

struct Request<'a> {
    source: Arc<ad_import::Draft>,
    profile: Option<Arc<Profile>>,
    layout: Layout,
    op: Operation,
    weights: Option<WeightTarget<'a>>,
}
struct Outcome {
    review: Option<transfer_review::Review>,
    findings: Option<diagnosis::Report>,
    mesh: Option<Arc<Mesh>>,
    summary: String,
    focus: Option<usize>,
}
pub(super) fn failure(f: Failure) -> Error {
    match f {
        Failure::Unassigned(ids) => Error::new(
            "AD_SKIN",
            format!(
                "{} points on islands without reliable samples. First V{}. Check placement, range or anchor those parts.",
                ids.len(),
                ids[0]
            ),
        ),
        Failure::FitConvergence { step, axis } => Error::new(
            "AD_FIT",
            format!(
                "Fit did not converge at step {step}, axis {}. Increase Shape retention or reduce Smoothing in Fit settings. The previous shape is unchanged.",
                ["X", "Y", "Z"][axis]
            ),
        ),
        other => Error::new("AD_FIT", format!("{other:?}")),
    }
}
impl Request<'_> {
    fn new(g: &scene::Garment, p: Option<Arc<Profile>>, op: Operation) -> Self {
        Self {
            source: g.draft.clone(),
            profile: p,
            layout: g.history.current.clone(),
            op,
            weights: None,
        }
    }
    fn run(self, stop: &AtomicBool) -> Result<Outcome> {
        self.run_tracked(stop, &|_| {})
    }
    fn run_tracked(self, stop: &AtomicBool, status: &dyn Fn(&str)) -> Result<Outcome> {
        ad_geometry::check(stop).map_err(failure)?;
        let mesh = if let Some(current) = &self.layout.solved {
            Cow::Borrowed(current.0.as_ref())
        } else {
            let source = &self.source.mesh;
            let positions = self
                .layout
                .try_apply_at(
                    source,
                    self.source.parts.iter().map(|p| p.faces.clone()),
                    &self.layout.placement,
                )
                .ok_or_else(|| failure(Failure::InvalidInput))?;
            Cow::Owned(fitted_mesh(source, positions, &source.skin))
        };
        // Inspection only reads the accepted mesh. Make a private copy
        // for writers after all read-only exits have been handled.
        if let Operation::Inspect = self.op {
            let report = diagnosis::inspect(&mesh, stop).map_err(failure)?;
            return Ok(Outcome {
                review: None,
                mesh: None,
                focus: None,
                summary: String::new(),
                findings: Some(report),
            });
        }
        let mesh = mesh.into_owned();
        self.run_with_mesh(mesh, stop, status)
    }

    fn run_with_mesh(
        mut self,
        mut mesh: Mesh,
        stop: &AtomicBool,
        status: &dyn Fn(&str),
    ) -> Result<Outcome> {
        let profile = self
            .profile
            .ok_or_else(|| Error::new("AD_PROFILE", "Select a body preset"))?;
        let prepare = |task, ease, cached: Option<usize>, motion: bool| {
            let layout = &self.layout;
            fit::AuthorJob {
                accepted_mm: layout.gap_mm,
                cached: cached.unwrap_or(usize::MAX),
                maximum: influence_limit(&profile),
                locks: (!layout.weight_locks.is_empty()).into(),
                posed: (!layout.pose.is_empty()).into(),
                weighted: (mesh.skin.bones > 0).into(),
                motion: motion.into(),
                ..Default::default()
            }
            .plan(
                task,
                FitGap::new(layout.solved.is_some(), !layout.frozen.is_empty()),
                ease,
                &mesh.positions,
            )
            .map_err(|(code, detail)| Error::new(code, detail))
        };
        let check_mesh = |mesh: &mut Mesh| {
            ad_geometry::check(stop).map_err(failure)?;
            ad_import::refresh_basis(&self.source.mesh, mesh)?;
            validate_mesh(mesh)
        };
        let assess = |q: FitReview,
                      before: ad_geometry::contact::Report,
                      after: ad_geometry::contact::Report,
                      points: &[glam::DVec3],
                      label| {
            let result = q
                .assess(
                    &before.frame(),
                    &after.frame(),
                    &mesh.positions,
                    points,
                    &[],
                    label,
                )
                .ok_or_else(|| failure(Failure::InvalidInput))?;
            if result.decision == Decision::Reject {
                return Err(Error::new("AD_FIT", result.message));
            }
            Ok(result)
        };
        let mut review = None;
        let mut transfer = None;
        let (mut summary, mut focus) = match self.op {
            Operation::Inspect => unreachable!(),
            op @ (Operation::Conform | Operation::Slide { .. } | Operation::Neckline { .. }) => {
                let (task, ease, neckline, slide) = match op {
                    Operation::Slide {
                        ease,
                        placement,
                        cached,
                        clip,
                    } => (fit::Task::Slide, ease, None, (placement, cached, clip)),
                    Operation::Neckline { offset, ease } => {
                        (fit::Task::Neckline, ease, Some(offset), Default::default())
                    }
                    _ => (fit::Task::Conform, None, None, Default::default()),
                };
                let (placement, cached, clip) = slide;
                let plan = prepare(task, ease, cached.as_ref().map(Vec::len), clip.is_some())?;
                let previous_gap = self.layout.gap_mm / 1000.;
                let summary = if let Some(first) = plan.passes[0] {
                    let sliding = matches!(first, Route::Slide | Route::Motion);
                    let gap = plan.gap;
                    let (points, checked, route) = if sliding {
                        let mut original = if let Some(preview) = cached {
                            preview
                        } else {
                            status("Moving the fitted garment");
                            let mut points = mesh.positions.clone();
                            crate::studio::contour::change_clearance(
                                &profile,
                                &mut points,
                                gap - previous_gap,
                                stop,
                            )?;
                            crate::studio::contour::reposition(
                                &profile,
                                &mesh,
                                &mut points,
                                &placement,
                                stop,
                            )?;
                            points
                        };
                        let mut accepted = None;
                        for route in plan.passes.into_iter().flatten() {
                            let mut points = if route == Route::Motion {
                                let clip = clip
                                    .as_ref()
                                    .ok_or_else(|| failure(Failure::InvalidInput))?;
                                status("Checking clearance in sample poses");
                                let mut corrected = original.clone();
                                crate::studio::contour::protect_motion(
                                    &profile,
                                    &mesh,
                                    &mut corrected,
                                    clip,
                                    stop,
                                )?;
                                corrected
                            } else {
                                std::mem::take(&mut original)
                            };
                            status("Keeping seams and trim together");
                            crate::studio::dress::move_hardware(
                                &self.source.mesh,
                                &mesh.positions,
                                &mut points,
                                &profile.body,
                                stop,
                            )?;
                            if let Some(guard) = crate::studio::contour::checked_trim(
                                &mesh,
                                &mut points,
                                None,
                                stop,
                            )? {
                                accepted = Some((points, Some(guard), route));
                                break;
                            }
                        }
                        accepted.ok_or_else(|| {
                            Error::new(
                                "AD_FIT",
                                "Could not keep overlapping trim together. Try a smaller move.",
                            )
                        })?
                    } else {
                        let locked = self.layout.frozen_mask(mesh.positions.len());
                        let mut points = mesh.positions.clone();
                        if first == Route::Tighten {
                            crate::studio::dress::tighten(
                                &profile,
                                &mesh,
                                &mut points,
                                &locked,
                                gap,
                                stop,
                            )?;
                        } else {
                            crate::studio::contour::conform(
                                &profile,
                                &mesh,
                                &mut points,
                                crate::studio::contour::Target {
                                    cut: None,
                                    torso: None,
                                    locked: &locked,
                                    gap,
                                    pull: 1.,
                                },
                                stop,
                            )?;
                        }
                        (points, None, first)
                    };
                    if sliding {
                        status("Checking the previous fit");
                    }
                    let mut scanner = match checked {
                        Some(guard) => guard.into_scanner(&profile.body, gap, stop),
                        None => ad_geometry::contact::Scanner::new(&profile.body, &mesh, gap, stop),
                    }
                    .map_err(failure)?;
                    let before = scanner
                        .measure_borrowed(&mesh.positions, stop)
                        .map_err(failure)?;
                    if sliding {
                        status("Checking the adjusted fit");
                    }
                    let after = scanner.measure_borrowed(&points, stop).map_err(failure)?;
                    let review =
                        assess(FitReview::new(route), before, after, &points, String::new())?;
                    if sliding {
                        status("Updating normals and validating the mesh");
                    }
                    match review.decision {
                        Decision::NoMove => return Err(Error::new("AD_FIT", review.message)),
                        Decision::ReferenceOnly
                        | Decision::Moved
                        | Decision::Conformed
                        | Decision::Unchanged => mesh.positions = points,
                        _ => return Err(failure(Failure::InvalidInput)),
                    }

                    if neckline.is_some() {
                        // A compound adjustment has the same validation and cancellation
                        // boundary as a standalone slide, without cloning another draft.
                        check_mesh(&mut mesh)?;
                        ad_geometry::check(stop).map_err(failure)?;
                        self.layout.gap_mm = ease.ok_or_else(|| failure(Failure::InvalidInput))?;
                    }
                    Some(review.message)
                } else {
                    None
                };
                let message = if let Some(offset) = neckline {
                    crate::studio::dress::refit_neckline(
                        &profile,
                        &self.source.mesh,
                        &mut mesh,
                        &self.layout,
                        offset,
                        stop,
                    )?
                } else {
                    summary.ok_or_else(|| failure(Failure::InvalidInput))?
                };
                (message, None)
            }
            Operation::Dress { align } => {
                let plan = prepare(fit::Task::Dress, None, None, false)?;
                let message = crate::studio::dress::fit(
                    &profile,
                    &mut mesh,
                    align,
                    self.layout.gap_mm / 1000.,
                    stop,
                )?;
                if self.weights.is_some() && mesh.skin.bones == 0 {
                    transfer = Some((plan.limit, false));
                }
                (message, None)
            }
            Operation::Smooth {
                passes,
                part,
                folds,
            } => {
                let faces = part
                    .map(|i| {
                        self.source
                            .parts
                            .get(i)
                            .map(|p| p.faces.clone())
                            .ok_or_else(|| Error::new("AD_SKIN", "Unknown garment part"))
                    })
                    .transpose()?;
                let limit = prepare(fit::Task::Smooth, None, None, false)?.limit;
                smooth::propose(
                    &mut mesh,
                    &self.layout,
                    faces,
                    passes,
                    limit,
                    folds.as_deref().map(|clip| (&*profile, clip)),
                    stop,
                )?
            }
            Operation::AdaptWeights(clip) => (
                refine::adapt_weights(&profile, &clip, &mut mesh, &self.layout, stop, status)?,
                None,
            ),
            Operation::Refine(clip) => (
                refine::propose(&profile, &clip, &mut mesh, &self.layout, stop, status)?,
                None,
            ),
            op @ (Operation::Fit | Operation::FitRegion(_) | Operation::Correct) => {
                let surface = Surface::build(&profile.body, stop).map_err(failure)?;
                let (route, locked, label) = match op {
                    Operation::FitRegion(region) => {
                        let selected =
                            region.select(&mesh, &profile, &surface, &self.layout.frozen, stop)?;
                        (Route::Region, selected.locked, selected.label)
                    }
                    _ => {
                        let route = if matches!(op, Operation::Correct) {
                            Route::Correct
                        } else {
                            Route::Global
                        };
                        let locked = self.layout.frozen_mask(mesh.positions.len());
                        (route, locked, String::new())
                    }
                };
                let (fit, before, after) = ad_geometry::fit_and_measure(
                    surface,
                    &mesh,
                    self.layout.gap_mm / 1000.,
                    &locked,
                    self.layout.retention,
                    self.layout.smoothing,
                    stop,
                )
                .map_err(failure)?;
                let r = fit.report;
                let worst = r.worst_vertex.unwrap_or(usize::MAX);
                let proposal = FitReview {
                    steps: r.steps,
                    unresolved: r.unresolved,
                    worst,
                    focus: after.focus.map_or(usize::MAX, |f| f.vertex.0 as usize),
                    frozen: self.layout.frozen.contains(&worst).into(),
                    locked: (locked.get(worst) == Some(&true)).into(),
                    weighted: (mesh.skin.bones > 0).into(),
                    followed: self.weights.is_some().into(),
                    maximum: influence_limit(&profile),
                    source_weighted: (self.source.mesh.skin.bones > 0).into(),
                    unknown: r.unknown,
                    fixed: r.locked,
                    worst_mm: r.worst_mm,
                    ssor_axes: r.ssor_axes,
                    initial_self_pairs: r.initial_self_pairs,
                    final_self_pairs: r.final_self_pairs,
                    ..FitReview::new(route)
                };
                let result = assess(proposal, before, after, &fit.points, label)?;
                match (route, result.decision) {
                    (Route::Global, Decision::RestoreSourceSkin) if self.weights.is_none() => {
                        mesh.skin = self.source.mesh.skin.clone();
                    }
                    // Sizing constructs its projected mesh with the source skin.
                    (Route::Global, Decision::RebindSize) => transfer = Some((result.limit, true)),
                    (Route::Correct, Decision::Transfer) if mesh.skin.bones == 0 => {
                        transfer = Some((result.limit, false))
                    }
                    (Route::Region, Decision::Region) => {}
                    (Route::Correct, Decision::Partial | Decision::Corrected)
                        if self.weights.is_none() || mesh.skin.bones > 0 => {}
                    _ => return Err(failure(Failure::InvalidInput)),
                }
                mesh.positions = fit.points;
                (result.message, result.focus)
            }
            Operation::Bind { distance_mm } => {
                let limit = prepare(fit::Task::Bind, None, None, false)?.limit;
                crate::matching::convert(
                    &profile,
                    &self.layout,
                    &mut mesh,
                    distance_mm,
                    limit,
                    stop,
                )?
            }
            Operation::Transfer { distance_mm, pin } => {
                let plan = prepare(fit::Task::Transfer, None, None, false)?;
                let target = WeightTarget {
                    layout: &self.layout,
                    distance_mm,
                    pin,
                };
                let (report, summary) =
                    target.apply(&profile, &mut mesh, plan.limit, None, stop)?;
                let focus = report.first();
                review = Some(report);
                (summary, focus)
            }
        };
        if let Some((limit, append)) = transfer {
            check_mesh(&mut mesh)?;
            let target = self.weights.ok_or_else(|| failure(Failure::InvalidInput))?;
            ad_geometry::check(stop).map_err(failure)?;
            let (report, detail) = target.apply(&profile, &mut mesh, limit, None, stop)?;
            focus = report.first();
            review = Some(report);
            if append {
                summary.push('\n');
                summary.push_str(&detail);
            }
        }
        check_mesh(&mut mesh)?;
        Ok(Outcome {
            review,
            findings: None,
            mesh: Some(Arc::new(mesh)),
            summary,
            focus,
        })
    }
}
pub(super) fn check_shape(
    mesh: &Mesh,
    points: &[glam::DVec3],
    mut q: FitReview,
    stop: &AtomicBool,
) -> Result<(String, Option<usize>)> {
    let mut guard = ad_geometry::contact::SelfGuard::new(mesh, stop).map_err(failure)?;
    let mut affected = vec![0u8; mesh.positions.len()];
    q.initial_self_pairs = guard.initial();
    q.final_self_pairs = guard
        .mark_positions(points, &mut affected, stop)
        .map_err(failure)?;
    let result = q
        .assess(
            &Default::default(),
            &Default::default(),
            &mesh.positions,
            points,
            &affected,
            String::new(),
        )
        .filter(|r| r.decision == Decision::Checked)
        .ok_or_else(|| failure(Failure::InvalidInput))?;
    Ok((result.message, result.focus))
}
/// Run the same proposal steps as a single size, without mutating the open scene.
pub(super) fn fit_size(
    source: Arc<ad_import::Draft>,
    base: &Surface<'_>,
    target: &mut ad_project::storage::Snapshot,
    distance_mm: f64,
    stop: &AtomicBool,
) -> Result<String> {
    let profile = target
        .profile
        .as_ref()
        .ok_or_else(|| Error::new("AD_PROFILE", "Missing size profile"))?;
    let layout = &mut target.layout;
    let accepted = layout
        .solved
        .as_ref()
        .ok_or_else(|| Error::new("AD_FIT", "Missing source fit"))?
        .0
        .as_ref();
    let mapped =
        ad_geometry::resize::resize(base, &profile.body, accepted, stop).map_err(|e| match e {
            Failure::Unassigned(ids) => Error::new(
                "AD_FIT",
                format!(
                    "V{} has an ambiguous body anchor. Fit this size by hand.",
                    ids[0]
                ),
            ),
            _ => failure(e),
        })?;
    let (projection, _) = check_shape(
        accepted,
        &mapped.points,
        FitReview {
            samples: mapped.adjusted,
            maximum_mm: mapped.largest_adjustment_mm,
            ..FitReview::new(Route::Resize)
        },
        stop,
    )?;
    let mut mesh = fitted_mesh(accepted, mapped.points, &source.mesh.skin);
    ad_import::refresh_basis(&source.mesh, &mut mesh)?;
    let mut fitting = layout.clone();
    fitting.pose.clear();
    for (_, group) in &mapped.rigid {
        fitting.frozen.extend(group);
    }
    ad_geometry::check(stop).map_err(failure)?;
    let weighted = Request {
        source,
        profile: Some(profile.clone()),
        layout: fitting,
        op: Operation::Fit,
        weights: Some(WeightTarget {
            layout,
            distance_mm,
            pin: mapped.rigid,
        }),
    }
    .run_with_mesh(mesh, stop, &|_| {})?;
    let solved = weighted
        .mesh
        .ok_or_else(|| failure(Failure::InvalidInput))?;
    // The target stays on the original size until both operations finish.
    ad_geometry::check(stop).map_err(failure)?;
    layout.pose.clear();
    layout.solved = Some(Solved(solved));
    Ok(format!("{projection}\n{}", weighted.summary))
}

struct Task {
    revision: Revision,
    rx: Receiver<Result<Outcome>>,
    result: Option<Result<Outcome>>,
    stop: Arc<AtomicBool>,
}
impl Task {
    // Keep ownership until the current revision admits this exact reply.
    fn poll(&mut self) -> u8 {
        if self.result.is_none() {
            self.result = match self.rx.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(Error::new("AD_FIT", "Worker stopped")))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
        }
        match &self.result {
            None => 1,
            Some(Ok(out)) if out.mesh.is_some() => 3,
            Some(_) => 2,
        }
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
pub struct Workbench {
    pub review: Option<transfer_review::Review>,
    pub pending_review: Option<transfer_review::Review>,
    region: region::Panel,
    pub inspection: Option<crate::diagnostics::Panel>,
    task: Option<Box<Task>>,
    preview: Option<(Revision, Arc<Mesh>)>,
    before: bool,
    pub status: String,
    pub distance_mm: f64,
    passes: u8,
    folds_only: bool,
    bone: usize,
    filter: String,
    lining: usize,
    outer: usize,
}
impl Workbench {
    pub fn ready(&self) -> bool {
        self.task.is_none() && self.preview.is_none()
    }
    pub fn proposed(&self) -> Option<&Mesh> {
        if self.before {
            None
        } else {
            self.preview.as_ref().map(|(_, m)| m.as_ref())
        }
    }
}
impl Default for Workbench {
    fn default() -> Self {
        Self {
            review: None,
            pending_review: None,
            region: Default::default(),
            inspection: None,
            task: None,
            preview: None,
            before: false,
            status: String::new(),
            distance_mm: 20.,
            passes: 4,
            folds_only: true,
            bone: 0,
            filter: String::new(),
            lining: 0,
            outer: 0,
        }
    }
}
fn accept(scene: &mut Scene, mesh: Arc<Mesh>) {
    accept_placed(scene, mesh, None, None);
}
fn accept_placed(
    scene: &mut Scene,
    mesh: Arc<Mesh>,
    placement: Option<ad_project::edit::Placement>,
    ease: Option<f64>,
) {
    let g = scene.edit.as_mut().unwrap();
    g.history.begin();
    if let Some(p) = placement {
        g.history.current.placement = p;
    }
    if let Some(mm) = ease {
        g.history.current.gap_mm = mm;
    }
    g.history.current.solved = Some(Solved(mesh.clone()));
    g.history.commit();
    scene.work.review = scene.work.pending_review.take().map(|mut review| {
        review.revision = g.history.revision;
        review
    });
    scene.garment_points = mesh.positions.clone();
    scene.dirty = true;
}
/// Keep every accepted layer intact when a later garment cannot be weighted.
pub(super) fn transfer_selected<'a>(
    pieces: impl ExactSizeIterator<Item = (&'a str, &'a mut Scene)>,
    selection: &[u8],
    distance_mm: f64,
    stop: &AtomicBool,
    progress: &std::sync::atomic::AtomicUsize,
) -> Result<String> {
    if selection.len() != pieces.len()
        || !selection.contains(&1)
        || selection.iter().any(|&v| v > 1)
    {
        return Err(Error::new("AD_FIT", "Invalid transfer selection."));
    }
    let mut prepared = Vec::new();
    let mut reports = Vec::new();
    for ((name, scene), &selected) in pieces.zip(selection) {
        if selected == 0 {
            continue;
        }
        let edit = scene
            .edit
            .as_ref()
            .ok_or_else(|| Error::new("AD_FIT", "Import a garment."))?;
        let op = Operation::Transfer {
            distance_mm,
            pin: vec![],
        };
        let result = Request::new(edit, scene.profile.clone(), op)
            .run(stop)
            .map_err(|e| {
                Error::new(
                    "AD_FIT",
                    format!("{name} · {} No layers changed.", e.detail),
                )
            })?;
        let mesh = result
            .mesh
            .ok_or_else(|| Error::new("AD_FIT", "No transfer result. No layers changed."))?;
        reports.push(format!("{name} · {}", result.summary));
        prepared.push((scene, mesh, result.review));
        progress.store(prepared.len(), std::sync::atomic::Ordering::Relaxed);
    }
    if stop.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(Error::new(
            "AD_FIT",
            "Transfer cancelled. No layers changed.",
        ));
    }
    for (scene, mesh, review) in prepared {
        scene.work.pending_review = review;
        accept(scene, mesh);
    }
    Ok(format!(
        "Transferred weights to {} garments. Review the motion before export.\n{}",
        reports.len(),
        reports.join("\n")
    ))
}

pub fn batch(scene: &mut Scene, op: Operation) -> Result<()> {
    let message = apply(scene, op, &AtomicBool::new(false), &|_| {})?;
    if !message.is_empty() {
        eprintln!("{message}");
    }
    Ok(())
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FitCheck {
    crossings: usize,
    // None means the self-intersection budget was exceeded.
    more_overlaps: Option<bool>,
}

/// All positioning gestures are a single draft. Do not change the accepted
/// mesh or undo stack until both the fit and weight transfer have succeeded.
pub(super) fn tailor(
    scene: &mut Scene,
    placement: ad_project::edit::Placement,
    request: Tailoring<PatternSelection>,
    cached: impl FnOnce(Hit, String) -> Option<Vec<glam::DVec3>>,
    stop: &AtomicBool,
) -> Result<(String, Option<FitCheck>)> {
    let Tailoring {
        distance,
        ease,
        hem,
        cut: PatternSelection(pattern),
        ..
    } = request;
    let edit = scene
        .edit
        .as_ref()
        .ok_or_else(|| Error::new("AD_FIT", "Import a garment"))?;
    let plan = edit
        .history
        .plan_tailoring(edit.draft.parts.len(), &placement, request)
        .map_err(|detail| Error::new("AD_FIT", detail))?;
    let gap = plan.gap;
    let cached = cached(plan.hit, plan.stage);
    let profile = scene
        .profile
        .clone()
        .ok_or_else(|| Error::new("AD_FIT", "Choose a character."))?;
    let binding = plan
        .binding
        .map_err(|detail| Error::new("AD_FIT", detail))?;
    let mut check = None;
    let (mesh, summary, review) = match (&binding, pattern, hem) {
        (Binding::Unweighted | Binding::Skirt | Binding::Transfer, Some(pattern), None) => {
            let source = &edit.draft.mesh;
            let points = match cached {
                Some(p) => p,
                None => pattern.preview(&profile, source, gap, &placement, stop)?,
            };
            // Diagnostics may exceed the self-pair budget on dense mail or
            // stacked lining. Preserve the limit, still check actual body faces,
            // and never turn an incomplete check into a clean report.
            let inspect = || -> std::result::Result<_, Failure> {
                let mut scanner =
                    ad_geometry::contact::Scanner::new(&profile.body, source, gap, stop)?;
                let initial = scanner.cloth_pairs(stop);
                let after = scanner.measure_borrowed(&points, stop)?;
                Ok((after, initial?))
            };
            let (after, initial) = match inspect() {
                Ok((after, initial)) => (after.frame(), Some(initial)),
                Err(Failure::PairLimit) => {
                    let crossed = Surface::build(&profile.body, stop)
                        .and_then(|surface| surface.crossed_faces_at(source, &points, stop))
                        .map_err(failure)?;
                    (
                        ad_domain::kernel::contact::audit::Frame {
                            crossings: crossed.len(),
                            ..Default::default()
                        },
                        None,
                    )
                }
                Err(e) => return Err(failure(e)),
            };
            let layout = &edit.history.current;
            let route = pattern.transfer_route(
                source.positions.len(),
                influence_limit(&profile),
                !layout.lining.is_empty(),
                (binding == Binding::Transfer).then_some((&profile, &points)),
            )?;
            let limit = route.maximum as usize;
            let fastening = pattern.detect_fastening(source, &route, stop)?.is_some();
            let mut mesh = fitted_mesh(source, points, &source.skin);
            let review = match binding {
                Binding::Unweighted => None,
                Binding::Skirt => {
                    mesh.skin = crate::studio::dress::skirt_weights(&profile, &mesh, stop)?;
                    if let Some(pair) = pattern.stockings(source, &route, stop)? {
                        pair.bind(&profile, &mut mesh, limit, stop)?;
                    }
                    None
                }
                Binding::Transfer => {
                    let target = WeightTarget {
                        layout,
                        distance_mm: distance,
                        pin: vec![],
                    };
                    let (report, _) = target.apply(
                        &profile,
                        &mut mesh,
                        limit,
                        Some((&route, plan.extend)),
                        stop,
                    )?;
                    ad_geometry::check(stop).map_err(failure)?;
                    Some(report)
                }
                _ => return Err(failure(Failure::InvalidInput)),
            };
            ad_import::refresh_basis(source, &mut mesh)?;
            validate_mesh(&mesh)?;
            let (extended, reach) = review.as_ref().and_then(|r| r.extended).unwrap_or_default();
            let result = FitReview {
                fastening: fastening.into(),
                placement_only: (binding == Binding::Unweighted).into(),
                measured: initial.is_some().into(),
                samples: extended,
                maximum_mm: reach * 1000.,
                ..FitReview::new(Route::Pattern)
            }
            .assess(
                &ad_domain::kernel::contact::audit::Frame {
                    folds: initial.unwrap_or_default(),
                    ..Default::default()
                },
                &after,
                &[],
                &[],
                &[],
                String::new(),
            )
            .ok_or_else(|| failure(Failure::InvalidInput))?;
            check = Some(FitCheck {
                crossings: after.crossings,
                more_overlaps: match result.decision {
                    Decision::Checked => Some(false),
                    Decision::Overlap => Some(true),
                    Decision::Incomplete => None,
                    _ => return Err(failure(Failure::InvalidInput)),
                },
            });
            (Arc::new(mesh), result.message, review)
        }
        (Binding::Dress, None, Some(hem)) => {
            let mut mesh = edit.draft.mesh.clone();
            let summary = if let Some(points) = cached {
                crate::studio::dress::bind(&profile, &mut mesh, gap, points, stop)?
            } else {
                crate::studio::dress::finish(
                    &profile,
                    &mut mesh,
                    true,
                    (gap * 1000.) / 1000.,
                    Some((hem, &placement)),
                    stop,
                )?
            };
            ad_import::refresh_basis(&edit.draft.mesh, &mut mesh)?;
            validate_mesh(&mesh)?;
            (Arc::new(mesh), summary, None)
        }
        (Binding::WholeDress | Binding::Fit, None, None) => {
            let op = if binding == Binding::WholeDress {
                Operation::Dress { align: false }
            } else {
                Operation::Correct
            };
            let mut request = Request::new(edit, Some(profile), op);
            request.weights = Some(WeightTarget {
                layout: &edit.history.current,
                distance_mm: distance,
                pin: vec![],
            });
            request.layout.gap_mm = gap * 1000.;
            request.layout.placement = placement;
            let fit = request.run(stop)?;
            let mesh = fit.mesh.ok_or_else(|| failure(Failure::InvalidInput))?;
            (mesh, fit.summary, fit.review)
        }
        _ => return Err(failure(Failure::InvalidInput)),
    };
    ad_geometry::check(stop).map_err(failure)?;
    scene.work.pending_review = review;
    // Self-position starts from the imported mesh. Keep its absolute
    // transform for Reset and reposition, even after correcting contact.
    // Auto fit offsets are relative to the registered mesh and cannot be
    // applied to the source again.
    accept_placed(scene, mesh, plan.from_source.then_some(placement), ease);
    Ok((summary, check))
}
pub fn apply(
    scene: &mut Scene,
    op: Operation,
    stop: &AtomicBool,
    status: &dyn Fn(&str),
) -> Result<String> {
    let edit = scene
        .edit
        .as_ref()
        .ok_or_else(|| Error::new("AD_FIT", "Import a garment"))?;
    let ease = match &op {
        Operation::Slide { ease, .. } | Operation::Neckline { ease, .. } => *ease,
        _ => None,
    };
    let result = Request::new(edit, scene.profile.clone(), op).run_tracked(stop, status)?;
    // Cancellation during the last normal update must not publish the mesh.
    ad_geometry::check(stop).map_err(failure)?;
    if let Some(report) = result.findings {
        scene.work.inspection = Some(crate::diagnostics::Panel::new(
            edit.history.revision,
            report,
        ));
    }
    if let Some(m) = result.mesh {
        scene.work.pending_review = result.review;
        accept_placed(scene, m, None, ease);
    }
    Ok(result.summary)
}
fn update_work(s: &mut Scene, action: Action) -> Option<fit::Tools> {
    let g = s.edit.as_mut()?;
    let rev = g.history.revision;
    let work = &mut s.work;
    let current = &g.history.current;
    let (tools, plan) = fit::AuthorFrame {
        revision: rev.0,
        worker: work.task.as_ref().map_or(rev.0, |t| t.revision.0),
        preview: work
            .preview
            .as_ref()
            .map_or(rev.0, |(revision, _)| revision.0),
        inspection: work.inspection.as_ref().map_or(rev.0, |p| p.revision.0),
        review: work.review.as_ref().map_or(rev.0, |r| r.revision.0),
        editing: g.history.preview().into(),
        playing: s.clip.is_some().into(),
        matching: s.matching.enabled.into(),
        profile: s.profile.is_some().into(),
        weighted: current
            .solved
            .as_ref()
            .is_some_and(|m| m.0.skin.bones > 0)
            .into(),
        posed: (!current.pose.is_empty()).into(),
        inbox: work.task.as_deref_mut().map_or(0, Task::poll),
        proposal: work.preview.is_some().into(),
        before: work.before.into(),
        action,
    }
    .controls()?;
    // Expire old reports before installing any new ones from the channel.
    if plan.expire_inspection == 1 {
        work.inspection = None;
    }
    if plan.expire_review == 1 {
        work.review = None;
    }
    if plan.cancel == 1 && work.task.take().is_some() {
        work.status = "Inputs changed. Calculation cancelled.".into();
    }
    if plan.receive == 1 {
        match work.task.take()?.result.take()? {
            Ok(out) => {
                work.status = out.summary;
                work.inspection = out.findings.map(|r| crate::diagnostics::Panel::new(rev, r));
                if let Some(i) = out.focus {
                    s.vertex = i;
                }
                if let Some(m) = out.mesh {
                    work.pending_review = out.review.map(|mut review| {
                        review.revision = rev;
                        review
                    });
                    work.preview = Some((rev, m));
                }
            }
            Err(e) => work.status = e.to_string(),
        }
    }
    if plan.show == 1 {
        s.garment_points = work.preview.as_ref()?.1.positions.clone();
    }
    let restored = (plan.restore == 1).then(|| g.try_positions());
    let branch = usize::from(matches!(restored, Some(Err(_))));
    if plan.discard[branch] == 1 {
        work.pending_review = None;
        work.preview = None;
        work.status.clear();
    }
    s.dirty |= plan.dirty[branch] == 1;
    work.before = plan.before[branch] == 1;
    match restored {
        Some(Ok(points)) => s.garment_points = points,
        Some(Err(error)) => work.status = error.to_string(),
        None => {}
    }
    if plan.accept == 1 {
        let (_, mesh) = work.preview.take()?;
        s.matching.enabled = false;
        accept(s, mesh);
        s.work.status.insert_str(0, "Applied  ·  ");
    }
    Some(tools)
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    use fit::Tools;
    let Some(tools) = update_work(s, Action::Poll) else {
        if s.edit.is_some() {
            ui.colored_label(AMBER, "Could not check the current fit revision.");
        }
        return;
    };
    if tools == Tools::Playback {
        return;
    }
    let Some(g) = s.edit.as_mut() else { return };
    let work = &mut s.work;
    caption(ui, "FIT & WEIGHTS");
    if !work.status.is_empty() {
        ui.colored_label(AMBER, &work.status);
    }
    if tools == Tools::Waiting {
        ui.horizontal(|ui| {
            ui.spinner();
            if ui.button("Cancel").clicked() {
                work.task = None;
            }
        });
        return;
    }
    if tools == Tools::Compare {
        let mut before = work.before;
        let (toggle, accept, discard) = ui
            .horizontal(|ui| {
                (
                    ui.checkbox(&mut before, "Before").changed(),
                    ui.button("Accept").clicked(),
                    ui.button("Discard").clicked(),
                )
            })
            .inner;
        if toggle {
            update_work(s, Action::Toggle);
        }
        if discard {
            update_work(s, Action::Discard);
        } else if accept {
            update_work(s, Action::Accept);
        }
        return;
    }
    let mut op = None;
    let can_fit = matches!(tools, Tools::Fit | Tools::Weighted);
    if can_fit {
        ui.collapsing("Fit settings", |ui| {
            let h = &mut g.history;
            let (mut retention, mut smoothing) = (h.current.retention, h.current.smoothing);
            ui.label("Shape retention");
            ui.add(egui::Slider::new(&mut retention, 0..=100).suffix("%"));
            ui.label("Smoothing");
            ui.add(egui::Slider::new(&mut smoothing, 0..=100).suffix("%"));
            if ui.small_button("Reset fit settings").clicked() {
                retention = 50;
                smoothing = 50;
            }
            if (retention, smoothing) != (h.current.retention, h.current.smoothing) {
                h.begin();
                h.current.retention = retention;
                h.current.smoothing = smoothing;
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        if (tools == Tools::Inspect || can_fit) && ui.button("Inspect mesh").clicked() {
            op = Some(Operation::Inspect);
        }
        if can_fit
            && ui
                .button("Fit")
                .on_hover_text("Move nearby points outward toward the target gap")
                .clicked()
        {
            op = Some(Operation::Fit);
        }
    });
    if let Some(profile) = &s.profile {
        if can_fit && let Some(region) = work.region.controls(ui, g, profile, s.vertex) {
            op = Some(Operation::FitRegion(region));
        }
        if tools == Tools::Weighted && let Some(clip)=&g.linked_clip
            && ui.button(format!("Refine from {}",clip.id.0)).on_hover_text("Propose reference shape edits using every LBS frame. Keeps fixed weights, frozen points and rigid islands.").clicked()
        {
            op=Some(Operation::Refine(clip.clone()));
        }
        ui.horizontal(|ui| {
            if !can_fit {
                if tools == Tools::WeightedPose {
                    ui.weak("Weighted preview. Exit Match pose to edit.");
                } else if ui
                    .add_enabled(
                        tools == Tools::Bind,
                        egui::Button::new("Return cloth to bind"),
                    )
                    .clicked()
                {
                    op = Some(Operation::Bind {
                        distance_mm: work.distance_mm,
                    });
                }
            } else if ui.button("Transfer weights").clicked() {
                op = Some(Operation::Transfer {
                    distance_mm: work.distance_mm,
                    pin: vec![],
                });
            }
            ui.add(
                egui::DragValue::new(&mut work.distance_mm)
                    .range(1.0..=300.0)
                    .speed(1.)
                    .suffix(" mm"),
            )
            .on_hover_text("Maximum distance for initial samples");
        });
        if tools == Tools::Weighted {
            ui.collapsing("Smooth skin weights", |ui| {
                ui.weak("Blends neighboring weights. Keeps locks and frozen points.");
                ui.add(egui::Slider::new(&mut work.passes, 1..=16).text("Passes"));
                if let Some(clip) = &g.linked_clip {
                    ui.checkbox(
                        &mut work.folds_only,
                        format!("Only motion issues in {}", clip.id.0),
                    )
                    .on_hover_text(format!("Limit to folds and edges over {:.1}× their original length. Check every frame before and after smoothing.",ad_geometry::contact::Scanner::STRETCH_ALERT));
                }
                let label = g
                    .selected
                    .map_or("Entire garment", |i| g.draft.parts[i].name.as_str());
                if ui.button(format!("Smooth  ·  {label}")).clicked() {
                    op = Some(Operation::Smooth {
                        passes: work.passes,
                        part: g.selected,
                        folds: g.linked_clip.clone().filter(|_| work.folds_only),
                    });
                }
            });
        }
        ui.collapsing("Link lining to outer panel",|ui|{
            ui.weak("Choose one vertex ID on each island. The lining will follow the outer panel on the next transfer.");
            let max=g.draft.mesh.positions.len()-1;
            ui.horizontal(|ui|{
                ui.add(egui::DragValue::new(&mut work.lining).range(0..=max).prefix("In V"));
                ui.add(egui::DragValue::new(&mut work.outer).range(0..=max).prefix("Out V"));
                if ui.button("Link").clicked()&&work.lining!=work.outer{
                    g.history.begin();
                    g.history.current.lining.push((work.lining,work.outer));
                    g.history.commit();
                }
            });
            let mut remove=None;
            for (i,(a,b)) in g.history.current.lining.iter().enumerate(){
                if ui.small_button(format!("V{a} to V{b}   ×")).clicked(){remove=Some(i);}
            }
            if let Some(i)=remove{g.history.begin();g.history.current.lining.remove(i);g.history.commit();}
        });
        ui.collapsing("Rigid part", |ui| {
            if !can_fit {
                ui.weak("Exit Match pose first.");
                return;
            }
            let Some(part) = g.selected else {
                ui.weak("Select a single part in Placement first.");
                return;
            };
            ui.text_edit_singleline(&mut work.filter);
            let name = &profile.rig.0[work.bone].name;
            egui::ComboBox::from_id_salt("bone")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (i, b) in profile.rig.0.iter().enumerate() {
                        if b.name.to_lowercase().contains(&work.filter.to_lowercase()) {
                            ui.selectable_value(&mut work.bone, i, &b.name);
                        }
                    }
                });
            if ui.button("Pin part and transfer").clicked() {
                let points = g.draft.mesh.faces[g.draft.parts[part].faces.clone()]
                    .iter()
                    .flat_map(|f| f.vertices.map(|id| id.0 as usize))
                    .collect();
                op = Some(Operation::Transfer {
                    distance_mm: work.distance_mm,
                    pin: vec![(BoneId(work.bone as u32), points)],
                });
            }
        });
    }
    if let Some(op) = op
        && !g.history.preview()
    {
        let req = Request::new(g, s.profile.clone(), op);
        let (tx, rx) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        work.task = Some(Box::new(Task {
            // A lining edit can have committed earlier in the same frame.
            revision: g.history.revision,
            rx,
            result: None,
            stop: stop.clone(),
        }));
        work.status.clear();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _ = tx.send(req.run(&stop));
            ctx.request_repaint();
        });
    }
    section(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_project::storage::Directory;
    #[test]
    fn a_completed_worker_cannot_replace_the_revision_on_screen() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        for (pending, committed) in [(false, false), (true, false), (false, true)] {
            let mut s = Scene::import(&path, None)?;
            let g = s.edit.as_mut().unwrap();
            let revision = g.history.revision;
            let result = Request::new(g, None, Operation::Inspect).run(&AtomicBool::new(false))?;
            assert!(result.findings.is_some());
            let (tx, rx) = mpsc::sync_channel(1);
            assert!(tx.send(Ok(result)).is_ok());
            let stop = Arc::new(AtomicBool::new(false));
            s.work.task = Some(Box::new(Task {
                revision,
                rx,
                result: None,
                stop: stop.clone(),
            }));
            if pending || committed {
                g.history.begin();
                g.history.current.gap_mm += 1.;
                if committed {
                    g.history.commit();
                }
            }
            assert_eq!(update_work(&mut s, Action::Poll), Some(fit::Tools::Inspect));
            assert!(s.work.task.is_none());
            assert!(stop.load(Ordering::Relaxed));
            assert_eq!(s.work.inspection.is_some(), !(pending || committed));
            if committed {
                assert_eq!(s.work.status, "Inputs changed. Calculation cancelled.");
            }
        }
        Ok(())
    }

    #[test]
    fn inspect_checks_the_solved_mesh_even_without_a_body() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut scene = Scene::import(&path, None)?;
        let mut mesh = scene.garment().unwrap().clone();
        mesh.positions.fill(glam::DVec3::ZERO);
        let mesh = Arc::new(mesh);
        let g = scene.edit.as_mut().unwrap();
        g.history.current.solved = Some(Solved(mesh.clone()));
        let request = || Request::new(g, None, Operation::Inspect);
        let report = request().run(&AtomicBool::new(false))?.findings.unwrap();
        assert_eq!(report.count(diagnosis::Kind::Collapsed), mesh.faces.len());
        assert!(request().run(&AtomicBool::new(true)).is_err());
        assert!(Arc::ptr_eq(
            &mesh,
            &g.history.current.solved.as_ref().unwrap().0
        ));
        assert!(!g.history.can_step(false));
        Ok(())
    }

    #[test]
    fn stale_fit_preview_restores_the_document_without_consuming_undo() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut s = Scene::import(&path, None)?;
        let mut proposal = s.garment().unwrap().clone();
        proposal.positions[0].x += 0.1;
        s.garment_points.clone_from(&proposal.positions);
        let g = s.edit.as_mut().unwrap();
        s.work.preview = Some((g.history.revision, Arc::new(proposal)));
        g.history.begin();
        g.history.current.gap_mm += 1.;
        g.history.commit();
        let rev = g.history.revision;
        let expected = g.try_positions()?;
        assert_ne!(s.garment_points, expected);
        assert_eq!(update_work(&mut s, Action::Poll), Some(fit::Tools::Inspect));
        assert!(s.work.ready() && s.dirty);
        assert_eq!(s.garment_points, expected);
        let h = &s.edit.as_ref().unwrap().history;
        assert_eq!(h.revision, rev);
        assert!(h.can_step(false));
        Ok(())
    }

    #[test]
    fn comparing_a_completed_fit_only_records_an_accepted_proposal() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        for (command, before) in [
            (Action::Discard, false),
            (Action::Discard, true),
            (Action::Accept, false),
            (Action::Accept, true),
        ] {
            let mut s = Scene::import(&path, None)?;
            let g = s.edit.as_ref().unwrap();
            let original = g.try_positions()?;
            let revision = g.history.revision;
            let mut proposal = s.garment().unwrap().clone();
            proposal.positions[0].x += 0.1;
            let proposal = Arc::new(proposal);
            let (tx, rx) = mpsc::sync_channel(1);
            let stop = Arc::new(AtomicBool::new(false));
            s.work.task = Some(Box::new(Task {
                revision,
                rx,
                result: None,
                stop: stop.clone(),
            }));
            assert_eq!(update_work(&mut s, Action::Poll), Some(fit::Tools::Waiting));
            assert!(
                tx.send(Ok(Outcome {
                    summary: "fit".into(),
                    mesh: Some(proposal.clone()),
                    review: None,
                    findings: None,
                    focus: Some(1),
                }))
                .is_ok()
            );
            assert_eq!(update_work(&mut s, Action::Poll), Some(fit::Tools::Compare));
            assert!(stop.load(Ordering::Relaxed));
            assert_eq!(s.vertex, 1);
            assert_eq!(s.garment_points, proposal.positions);
            assert!(update_work(&mut s, Action::Toggle).is_some());
            assert!(s.work.before);
            assert_eq!(s.garment_points, original);
            if !before {
                assert!(update_work(&mut s, Action::Toggle).is_some());
                assert_eq!(s.garment_points, proposal.positions);
            }
            assert_eq!(s.edit.as_ref().unwrap().history.revision, revision);
            assert!(update_work(&mut s, command).is_some());
            assert!(s.work.ready());
            let h = &s.edit.as_ref().unwrap().history;
            assert_eq!(h.can_step(false), command == Action::Accept);
            if command == Action::Accept {
                assert_eq!(s.work.status, "Applied  ·  fit");
                assert_eq!(s.garment_points, proposal.positions);
                assert!(Arc::ptr_eq(
                    &h.current.solved.as_ref().unwrap().0,
                    &proposal
                ));
            } else {
                assert!(s.work.status.is_empty());
                assert_eq!(s.garment_points, original);
                assert_eq!(h.revision, revision);
            }
        }
        Ok(())
    }

    #[test]
    fn only_a_current_proposal_survives_a_restore_error() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut s = Scene::import(&path, None)?;
        let proposal = Arc::new(s.garment().unwrap().clone());
        let g = s.edit.as_mut().unwrap();
        s.work.preview = Some((g.history.revision, proposal));
        g.history.current.placement.translation_mm[0] = f64::NAN;
        let error = g.try_positions().unwrap_err().to_string();
        for action in [Action::Toggle, Action::Discard] {
            s.dirty = false;
            assert_eq!(update_work(&mut s, action), Some(fit::Tools::Compare));
            assert!(s.work.proposed().is_some());
            assert_eq!(s.work.status, error);
            assert_eq!(s.dirty, action == Action::Toggle);
        }
        s.edit.as_mut().unwrap().history.begin();
        assert_eq!(update_work(&mut s, Action::Poll), Some(fit::Tools::Inspect));
        assert!(s.work.ready() && s.dirty);
        assert_eq!(s.work.status, error);
        Ok(())
    }

    #[test]
    fn placement_cannot_edit_the_history_behind_a_fit_proposal() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        for before in [false, true] {
            let mut s = Scene::import(&path, None)?;
            let h = &mut s.edit.as_mut().unwrap().history;
            h.begin();
            h.current.gap_mm += 1.;
            h.commit();
            let rev = h.revision;
            let mut proposal = s.garment().unwrap().clone();
            proposal.positions[0].x += 0.1;
            if !before {
                s.garment_points.clone_from(&proposal.positions);
            }
            s.work.before = before;
            s.work.preview = Some((rev, Arc::new(proposal)));
            let shown = s.garment_points.clone();
            let undo = || egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    egui::Event::Key {
                        key: Key::Z,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            };
            egui::Context::default()
                .run_ui(undo(), |ui| placement::controls(ui, &mut s))
                .textures_delta
                .clear();
            assert_eq!(s.edit.as_ref().unwrap().history.revision, rev);
            assert_eq!(s.garment_points, shown);
            s.work.preview = None;
            egui::Context::default()
                .run_ui(undo(), |ui| placement::controls(ui, &mut s))
                .textures_delta
                .clear();
            assert_eq!(s.edit.as_ref().unwrap().history.revision.0, rev.0 + 1);
        }
        Ok(())
    }

    #[test]
    fn keeping_placement_commits_geometry_and_clearance_in_one_step() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p))?;
        let original = scene.edit.as_ref().unwrap().draft.mesh.positions.clone();
        let pattern =
            serde_json::from_str(r#"{"cut":"exact","low":0,"high":0.9,"cuff":0.58}"#).unwrap();
        let placement = ad_project::edit::Placement {
            translation_mm: [0., 4., 0.],
            ..Default::default()
        };
        tailor(
            &mut scene,
            placement,
            Tailoring {
                requested: 0,
                candidates: Default::default(),
                auto_range: false,
                placement_only: true,
                cut: PatternSelection(Some(pattern)),
                hem: None,
                dress: false,
                distance: 85.,
                ease: Some(8.),
            },
            |_, _| None,
            &AtomicBool::new(false),
        )?;
        let mesh = scene.garment().unwrap();
        assert_eq!(mesh.skin.bones, 0);
        assert!((mesh.positions[0].y - original[0].y - 0.004).abs() < 1e-10);
        let edit = scene.edit.as_mut().unwrap();
        assert_eq!(edit.history.current.gap_mm, 8.);
        assert_eq!(edit.history.current.placement, placement);
        edit.history.undo();
        assert_eq!(edit.history.current.gap_mm, 3.);
        assert_eq!(edit.history.current.placement, Default::default());
        assert!(edit.history.current.solved.is_none());
        Ok(())
    }

    #[test]
    fn manual_fit_preserves_source_transform_through_undo_and_reopen() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let placement = ad_project::edit::Placement {
            translation_mm: [2., 4., -1.],
            degrees: [0., 8., 0.],
            factors: [0.98, 1., 1.01],
            scale: 1.005,
        };
        for cut in ["exact", "placed"] {
            let mut scene = Scene::import(&root.join("vest.obj"), Some(profile.clone()))?;
            let original = scene.garment_points.clone();
            let transform = placement.matrix(glam::DVec3::ZERO);
            let placed: Vec<_> = original
                .iter()
                .map(|&p| transform.transform_point3(p))
                .collect();
            let pattern = serde_json::from_value(serde_json::json!({
                "cut": cut, "low": 0., "high": 0.9, "cuff": 0.58
            }))
            .unwrap();
            let (_, check) = tailor(
                &mut scene,
                placement,
                Tailoring {
                    requested: 0,
                    candidates: Default::default(),
                    auto_range: false,
                    placement_only: false,
                    cut: PatternSelection(Some(pattern)),
                    hem: None,
                    dress: false,
                    distance: 85.,
                    ease: Some(3.),
                },
                |_, _| None,
                &AtomicBool::new(false),
            )?;
            let fitted = scene.garment().unwrap().clone();
            let mut scanner = ad_geometry::contact::Scanner::new(
                &profile.body,
                &fitted,
                0.003,
                &AtomicBool::new(false),
            )
            .map_err(failure)?;
            let measured = scanner
                .measure(
                    profile.body.positions.clone(),
                    fitted.positions.clone(),
                    &AtomicBool::new(false),
                )
                .map_err(failure)?;
            let check = check.expect("manual fits report reference contacts");
            assert_eq!(check.crossings, measured.crossings);
            assert!(check.more_overlaps.is_some());
            if cut == "exact" {
                assert_eq!(fitted.positions, placed);
            }
            assert!(fitted.skin.bones > 0);
            scene.edit.as_mut().unwrap().history.undo();
            scene.seek(0)?;
            assert_eq!(scene.garment_points, original);
            scene.edit.as_mut().unwrap().history.redo();
            scene.seek(0)?;
            assert_eq!(scene.garment_points, fitted.positions);
            let dir = tempfile::tempdir()?;
            let project = Directory::create(&dir.path().join(cut))?;
            let file = project.save(&scene.snapshot().unwrap(), false)?;
            drop(project);
            let mut restored = Scene::open(&file)?;
            assert_eq!(restored.garment(), Some(&fitted));
            assert_eq!(restored.garment_points, fitted.positions);
            let layout = &mut restored.edit.as_mut().unwrap().history.current;
            assert_eq!(layout.placement, placement);
            layout.solved = None;
            restored.seek(0)?;
            assert_eq!(restored.garment_points, placed);
        }
        Ok(())
    }

    #[test]
    fn correction_and_transfer_publish_one_undo_only_after_both_have_succeeded() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        let mut separate = Scene::import(&root.join("vest.obj"), Some(p))?;
        let before = scene.garment().unwrap().clone();
        let settings = |distance| Tailoring {
            requested: 0,
            candidates: Default::default(),
            auto_range: false,
            placement_only: false,
            dress: false,
            cut: PatternSelection(None),
            hem: None,
            distance,
            ease: None,
        };
        let stop = AtomicBool::new(true);
        for distance in [0., 20.] {
            let failure = tailor(
                &mut scene,
                Default::default(),
                settings(distance),
                |_, _| None,
                &stop,
            )
            .err()
            .unwrap();
            assert_eq!(failure.detail == "Cancelled", distance == 20.);
            assert_eq!(scene.garment().unwrap(), &before);
            assert!(!scene.edit.as_ref().unwrap().history.can_step(false));
        }
        stop.store(false, Ordering::Relaxed);
        batch(&mut separate, Operation::Correct)?;
        batch(
            &mut separate,
            Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let (summary, _) = tailor(
            &mut scene,
            Default::default(),
            settings(20.),
            |_, _| None,
            &stop,
        )?;
        assert!(!summary.contains("Transfer weights after fitting."));
        assert_eq!(scene.garment(), separate.garment());
        let edit = scene.edit.as_mut().unwrap();
        assert_eq!(edit.history.revision.0, 1);
        edit.history.undo();
        assert!(!edit.history.can_step(false));
        assert_eq!(scene.garment().unwrap(), &before);
        Ok(())
    }

    #[test]
    fn a_chained_transfer_checks_the_target_layout_before_using_its_locks() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let source = Arc::new(ad_import::read(&root.join("vest.obj"))?);
        let layout = Layout::new(source.parts.len());
        let mut target = layout.clone();
        target.gap_mm = f64::NAN;
        target.weight_locks.push((usize::MAX, 0, 1.));
        let result = Request {
            source,
            profile: Some(p),
            layout,
            op: Operation::Correct,
            weights: Some(WeightTarget {
                layout: &target,
                distance_mm: 20.,
                pin: vec![],
            }),
        }
        .run(&AtomicBool::new(false));
        assert_eq!(result.err().unwrap().detail, "Invalid placement request.");
        Ok(())
    }

    #[test]
    fn slide_errors_do_not_retry_an_invalid_or_cancelled_motion_pass() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let clip = Arc::new(ad_interchange::load_clip(&root.join("hinge.json"), &p)?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p))?;
        let slide = |ease, cached| Operation::Slide {
            ease,
            placement: Default::default(),
            cached: Some(cached),
            clip: Some(clip.clone()),
        };
        let invalid = || slide(Some(f64::NAN), vec![]);
        assert_eq!(
            batch(&mut scene, invalid()).unwrap_err().detail,
            "Select an unfrozen fitted garment."
        );
        batch(&mut scene, Operation::Fit)?;
        assert_eq!(
            batch(&mut scene, invalid()).unwrap_err().detail,
            "Choose a clearance between 1 and 30 mm."
        );
        assert_eq!(
            batch(&mut scene, slide(None, vec![])).unwrap_err().detail,
            "The preview no longer matches the garment."
        );
        for weighted in [false, true] {
            if weighted {
                batch(
                    &mut scene,
                    Operation::Transfer {
                        distance_mm: 20.,
                        pin: vec![],
                    },
                )?;
            }
            let before = scene.garment().unwrap().clone();
            let revision = scene.edit.as_ref().unwrap().history.revision;
            let stop = AtomicBool::new(false);
            let error = apply(
                &mut scene,
                slide(None, before.positions.clone()),
                &stop,
                &|stage| {
                    assert_eq!(stage, "Checking clearance in sample poses");
                    stop.store(weighted, Ordering::Relaxed);
                },
            )
            .unwrap_err();
            assert_eq!(
                error.detail,
                if weighted {
                    "Cancelled"
                } else {
                    "Choose a clip for this body and a weighted garment."
                }
            );
            assert_eq!(scene.garment().unwrap(), &before);
            assert_eq!(scene.edit.as_ref().unwrap().history.revision, revision);
        }
        Ok(())
    }

    #[test]
    fn failed_neckline_rolls_back_clearance_without_an_undo_entry() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let body = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(body))?;
        let edit = |ease| Operation::Neckline { offset: 13., ease };
        let rejected = batch(&mut scene, edit(Some(8.))).unwrap_err();
        assert_eq!(rejected.detail, "Select an unfrozen fitted garment.");
        batch(&mut scene, Operation::Fit)?;
        batch(
            &mut scene,
            Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let before = scene.garment().unwrap().clone();
        let history = &scene.edit.as_ref().unwrap().history;
        let gap = history.current.gap_mm;
        let revision = history.revision;
        assert_ne!(gap, 8.);
        for (ease, expect_slide) in [(None, false), (Some(gap), false), (Some(8.), true)] {
            let passed = AtomicBool::new(false);
            let result = apply(&mut scene, edit(ease), &AtomicBool::new(false), &|stage| {
                if stage == "Updating normals and validating the mesh" {
                    passed.store(true, Ordering::Relaxed);
                }
            });
            assert!(result.unwrap_err().detail.contains("choose an offset"));
            assert_eq!(passed.load(Ordering::Relaxed), expect_slide);
            assert_eq!(scene.garment().unwrap(), &before);
            let history = &scene.edit.as_ref().unwrap().history;
            assert_eq!(history.revision, revision);
            assert_eq!(history.current.gap_mm, gap);
        }
        let history = &mut scene.edit.as_mut().unwrap().history;
        history.undo();
        assert_eq!(scene.garment().unwrap().skin.bones, 0);
        Ok(())
    }

    #[test]
    fn slide_follows_current_fit_and_preserves_paint_and_history() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        let delta = ad_project::edit::Placement {
            translation_mm: [0., 4., 0.],
            ..Default::default()
        };
        let slide = |cached| Operation::Slide {
            ease: None,
            placement: delta,
            cached,
            clip: None,
        };
        assert!(batch(&mut scene, slide(None)).is_err());
        batch(&mut scene, Operation::Fit)?;
        batch(
            &mut scene,
            Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let before = scene.garment().unwrap().clone();
        let mask: Arc<[u8]> = (0..before.positions.len())
            .map(|i| (i % 2) as u8 * 255)
            .collect();
        let edit = scene.edit.as_mut().unwrap();
        edit.history.current.movement = mask.clone();
        edit.history.current.frozen.insert(0);
        assert!(batch(&mut scene, slide(None)).is_err());
        assert_eq!(scene.garment().unwrap(), &before);
        scene.edit.as_mut().unwrap().history.current.frozen.clear();
        batch(&mut scene, slide(None))?;
        let moved = scene.garment().unwrap().clone();
        assert_ne!(before.positions, moved.positions);
        assert_eq!(before.skin, moved.skin);
        let edit = scene.edit.as_mut().unwrap();
        assert_eq!(edit.history.current.movement, mask);
        edit.history.undo();
        assert_eq!(scene.garment().unwrap(), &before);
        let stop = AtomicBool::new(false);
        let mut preview = before.positions.clone();
        crate::studio::contour::PlacementBasis::prepare(p, &preview, &stop)?.apply(
            &before,
            &mut preview,
            &delta,
            &stop,
        )?;
        // The studio's Cancel action flips this same flag from a different task.
        // Interrupt both through the preview cache and during the final checks.
        let revision = scene.edit.as_ref().unwrap().history.revision;
        for stage in [
            "Keeping seams and trim together",
            "Checking the previous fit",
            "Checking the adjusted fit",
            "Updating normals and validating the mesh",
        ] {
            let cancelled = AtomicBool::new(false);
            let result = apply(
                &mut scene,
                slide(Some(preview.clone())),
                &cancelled,
                &|message| {
                    if message == stage {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                },
            );
            assert!(cancelled.load(Ordering::Relaxed), "{stage}");
            assert!(result.unwrap_err().detail.contains("Cancelled"));
            assert_eq!(scene.garment().unwrap(), &before);
            let history = &scene.edit.as_ref().unwrap().history;
            assert_eq!(history.revision, revision);
            assert_eq!(history.current.movement, mask);
        }
        batch(&mut scene, slide(Some(preview)))?;
        assert_eq!(scene.garment().unwrap(), &moved);
        assert_eq!(scene.edit.as_ref().unwrap().history.current.movement, mask);
        let change_gap = |ease| Operation::Slide {
            ease: Some(ease),
            placement: Default::default(),
            cached: None,
            clip: None,
        };
        let original_gap = scene.edit.as_ref().unwrap().history.current.gap_mm;
        assert!(batch(&mut scene, change_gap(31.)).is_err());
        assert_eq!(
            scene.edit.as_ref().unwrap().history.current.gap_mm,
            original_gap
        );
        batch(&mut scene, change_gap(8.))?;
        let edit = scene.edit.as_mut().unwrap();
        assert_eq!(edit.history.current.gap_mm, 8.);
        assert_eq!(edit.history.current.movement, mask);
        edit.history.undo();
        assert_eq!(edit.history.current.gap_mm, original_gap);
        assert_eq!(scene.garment().unwrap(), &moved);
        Ok(())
    }

    #[test]
    fn size_keeps_the_accepted_pose_and_mesh_until_weighting_succeeds() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        batch(&mut scene, Operation::Fit)?;
        let source = scene.edit.as_ref().unwrap().draft.clone();
        let mut target = scene.snapshot().unwrap();
        target.layout.pose.insert(0, [0.2, 0.1, 0.0]);
        let original = target.layout.clone();
        let saved = &original.solved.as_ref().unwrap().0;
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&p.body, &stop).map_err(failure)?;
        for (cancelled, distance) in [(true, 20.), (false, 0.)] {
            stop.store(cancelled, Ordering::Relaxed);
            let error =
                fit_size(source.clone(), &surface, &mut target, distance, &stop).unwrap_err();
            assert_eq!(
                error.detail,
                if cancelled {
                    "Cancelled"
                } else {
                    "InvalidInput"
                }
            );
            assert!(Arc::ptr_eq(
                &target.layout.solved.as_ref().unwrap().0,
                saved
            ));
            assert_eq!(target.layout.pose, original.pose);
        }
        // Even a mapping to the same body projects through the nearest
        // triangle. Compare the exact projected coordinates and the original
        // pair of independent editor commands, including normals and weights.
        let mapped =
            ad_geometry::resize::resize(&surface, &p.body, saved, &stop).map_err(failure)?;
        assert!(mapped.rigid.is_empty());
        let mut projection = saved.as_ref().clone();
        projection.positions = mapped.points.clone();
        ad_import::refresh_basis(&source.mesh, &mut projection)?;
        scene.edit.as_mut().unwrap().history.current.solved = Some(Solved(Arc::new(projection)));
        batch(&mut scene, Operation::Fit)?;
        batch(
            &mut scene,
            Operation::Transfer {
                distance_mm: 20.,
                pin: mapped.rigid,
            },
        )?;
        let report = fit_size(source, &surface, &mut target, 20., &stop)?;
        assert!(report.contains("vertices ·"));
        assert!(target.layout.pose.is_empty());
        let next = &target.layout.solved.unwrap().0;
        assert_eq!(next.skin.bones, p.body.skin.bones);
        assert_eq!(saved.skin.bones, 0);
        assert_eq!(next.positions, mapped.points);
        assert_eq!(Some(next.as_ref()), scene.garment());
        Ok(())
    }

    #[test]
    fn fit_undo_clip_and_portable_checkpoint() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        let initial = scene.garment_points.clone();
        batch(&mut scene, Operation::Fit)?;
        assert_eq!(scene.garment_points, initial);
        batch(
            &mut scene,
            Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let accepted = scene.garment().unwrap().clone();
        assert_eq!(accepted.skin.bones, p.body.skin.bones);
        let edit = scene.edit.as_mut().unwrap();
        edit.history.undo();
        assert_eq!(
            edit.history.current.solved.as_ref().unwrap().0.skin.bones,
            0
        );
        edit.history.redo();
        edit.linked_clip = Some(Arc::new(ad_interchange::load_clip(
            &root.join("hinge.json"),
            &p,
        )?));
        scene.clip = edit.linked_clip.clone();
        scene.seek(30)?;
        assert_ne!(initial, scene.garment_points);
        let dir = tempfile::tempdir()?;
        let project = Directory::create(&dir.path().join("Zkouška vah"))?;
        let file = project.save(&scene.snapshot().unwrap(), false)?;
        drop(project);
        let mut restored = Scene::open(&file)?;
        assert_eq!(restored.garment(), Some(&accepted));
        assert_eq!(restored.garment_points, initial);
        restored.clip = restored.edit.as_ref().unwrap().linked_clip.clone();
        restored.seek(30)?;
        assert_eq!(restored.garment_points, scene.garment_points);
        Ok(())
    }
}
