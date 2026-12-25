use super::*;
use ad_domain::{BoneId, Mesh, Revision};
use ad_geometry::{Failure, Surface, diagnosis};
use ad_interchange::{Profile, validate_mesh};
use ad_project::edit::{Layout, Solved};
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
    Registered {
        distance_mm: f64,
        auto_range: bool,
        pattern: crate::studio::pattern::Pattern,
    },
}
struct Request {
    source: Arc<ad_import::Draft>,
    profile: Option<Arc<Profile>>,
    layout: Layout,
    op: Operation,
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
impl Request {
    fn new(g: &scene::Garment, p: Option<Arc<Profile>>, op: Operation) -> Self {
        Self {
            source: g.draft.clone(),
            profile: p,
            layout: g.history.current.clone(),
            op,
        }
    }
    fn run(self, stop: &AtomicBool) -> Result<Outcome> {
        self.run_tracked(stop, &|_| {})
    }
    fn run_tracked(self, stop: &AtomicBool, status: &dyn Fn(&str)) -> Result<Outcome> {
        ad_geometry::check(stop).map_err(failure)?;
        let mesh = if let Some(current) = &self.layout.solved {
            current.0.as_ref().clone()
        } else {
            let mut m = self.source.mesh.clone();
            m.positions = self.layout.apply(
                &m,
                &self
                    .source
                    .parts
                    .iter()
                    .map(|p| p.faces.clone())
                    .collect::<Vec<_>>(),
            );
            m
        };
        self.run_with_mesh(mesh, stop, status)
    }

    fn run_with_mesh(
        self,
        mut mesh: Mesh,
        stop: &AtomicBool,
        status: &dyn Fn(&str),
    ) -> Result<Outcome> {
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
        let profile = self
            .profile
            .ok_or_else(|| Error::new("AD_PROFILE", "Select a body preset"))?;
        let mut review = None;
        let (summary, focus) = match self.op {
            Operation::Inspect => unreachable!(),
            op @ (Operation::Conform | Operation::Slide { .. }) => {
                let sliding = matches!(op, Operation::Slide { .. });
                let mut reference_only = false;
                let mut checked = None;
                let previous_gap = self.layout.gap_mm / 1000.;
                let mut gap = previous_gap;
                let mut points;
                if let Operation::Slide {
                    ease,
                    placement,
                    cached,
                    clip,
                } = op
                {
                    if self.layout.solved.is_none() || !self.layout.frozen.is_empty() {
                        return Err(Error::new("AD_FIT", "Select an unfrozen fitted garment."));
                    }
                    gap = clearance(ease, previous_gap)?;
                    if let Some(preview) = cached {
                        if preview.len() != mesh.positions.len() {
                            return Err(Error::new(
                                "AD_FIT",
                                "The preview no longer matches the garment.",
                            ));
                        }
                        points = preview;
                    } else {
                        status("Moving the fitted garment");
                        points = mesh.positions.clone();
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
                    }
                    let keep_trim = |points: &mut [glam::DVec3]| {
                        status("Keeping seams and trim together");
                        crate::studio::dress::move_hardware(
                            &self.source.mesh,
                            &mesh.positions,
                            points,
                            &profile.body,
                            stop,
                        )?;
                        crate::studio::contour::checked_trim(&mesh, points, None, stop)
                    };
                    // A dense crease can prevent the additional pose correction.
                    // Retry the user's original slide with exactly the same checks.
                    if let Some(clip) = clip {
                        status("Checking clearance in sample poses");
                        let mut corrected = points.clone();
                        crate::studio::contour::protect_motion(
                            &profile,
                            &mesh,
                            &mut corrected,
                            &clip,
                            stop,
                        )?;
                        checked = keep_trim(&mut corrected)?;
                        if checked.is_some() {
                            points = corrected;
                        } else {
                            reference_only = true;
                        }
                    }
                    if checked.is_none() {
                        checked = keep_trim(&mut points)?;
                    }
                    if checked.is_none() {
                        return Err(Error::new(
                            "AD_FIT",
                            "Could not keep overlapping trim together. Try a smaller move.",
                        ));
                    }
                } else {
                    let locked: Vec<_> = (0..mesh.positions.len())
                        .map(|i| self.layout.frozen.contains(&i))
                        .collect();
                    points = mesh.positions.clone();
                    if crate::studio::dress::flared(&points) {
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
                }
                if sliding {
                    status("Checking the previous fit");
                }
                let mut scanner = match checked {
                    Some(guard) => guard.into_scanner(&profile.body, gap, stop),
                    None => ad_geometry::contact::Scanner::new(&profile.body, &mesh, gap, stop),
                }
                .map_err(failure)?;
                let before = scanner
                    .measure(profile.body.positions.clone(), mesh.positions.clone(), stop)
                    .map_err(failure)?;
                if sliding {
                    status("Checking the adjusted fit");
                }
                let after = scanner
                    .measure(profile.body.positions.clone(), points.clone(), stop)
                    .map_err(failure)?;
                if after.crossings > before.crossings
                    || after.depth_mm > before.depth_mm + 0.1
                    || after.cloth_pairs > before.cloth_pairs
                {
                    if sliding {
                        return Err(Error::new(
                            "AD_FIT",
                            format!(
                                "Try a smaller move. The previous fit is intact. Body crossings {} to {}, depth {:.1} to {:.1} mm, self-intersections {} to {}.",
                                before.crossings,
                                after.crossings,
                                before.depth_mm,
                                after.depth_mm,
                                before.cloth_pairs,
                                after.cloth_pairs
                            ),
                        ));
                    }
                    return Err(Error::new(
                        "AD_FIT",
                        "Tightening would add intersections. Kept the previous shape.",
                    ));
                }
                if sliding {
                    status("Updating normals and validating the mesh");
                }
                let changed = mesh.positions != points;
                mesh.positions = points;
                if sliding && !changed {
                    return Err(Error::new(
                        "AD_FIT",
                        "No change to the fit. Try moving along the surface.",
                    ));
                }
                let note = if reference_only {
                    "Placement updated in the reference pose only. Sampled poses would separate trim. Check the motion."
                } else if sliding {
                    "Placement updated. Weights and fabric preserved. Check the motion and body mask."
                } else if changed {
                    "Fitted to the body. Existing weights kept."
                } else {
                    "No safe change found. Try the sculpt brush."
                };
                (
                    format!(
                        "{note}\nBody crossings {} to {} · self-intersections {} to {}.",
                        before.crossings, after.crossings, before.cloth_pairs, after.cloth_pairs
                    ),
                    None,
                )
            }
            Operation::Dress { align } => {
                if !self.layout.frozen.is_empty()
                    || !self.layout.weight_locks.is_empty()
                    || self.layout.solved.is_some()
                {
                    return Err(Error::new(
                        "AD_FIT",
                        "Use local fitting to keep existing edits.",
                    ));
                }
                (
                    crate::studio::dress::fit(
                        &profile,
                        &mut mesh,
                        align,
                        self.layout.gap_mm / 1000.,
                        stop,
                    )?,
                    None,
                )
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
                let limit = profile.meta["max_garment_influences"]
                    .as_u64()
                    .unwrap_or(8)
                    .min(8) as usize;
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
            Operation::Neckline { offset, .. } => (
                crate::studio::dress::refit_neckline(
                    &profile,
                    &self.source.mesh,
                    &mut mesh,
                    &self.layout,
                    offset,
                    stop,
                )?,
                None,
            ),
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
                let correction = matches!(op, Operation::Correct);
                let local = correction || matches!(op, Operation::FitRegion(_));
                let region::Selection { locked, label } = match op {
                    Operation::FitRegion(region) => {
                        region.select(&mesh, &profile, &surface, &self.layout.frozen, stop)?
                    }
                    _ => region::Selection {
                        locked: (0..mesh.positions.len())
                            .map(|i| self.layout.frozen.contains(&i))
                            .collect(),
                        label: String::new(),
                    },
                };
                let fit = ad_geometry::fit_with_controls(
                    &surface,
                    &mesh,
                    self.layout.gap_mm / 1000.,
                    &locked,
                    self.layout.retention,
                    self.layout.smoothing,
                    stop,
                )
                .map_err(failure)?;
                let r = fit.report;
                let mut scanner = ad_geometry::contact::Scanner::new(
                    &profile.body,
                    &mesh,
                    self.layout.gap_mm / 1000.,
                    stop,
                )
                .map_err(failure)?;
                let before = scanner
                    .measure(profile.body.positions.clone(), mesh.positions.clone(), stop)
                    .map_err(failure)?;
                let after = scanner
                    .measure(profile.body.positions.clone(), fit.points.clone(), stop)
                    .map_err(failure)?;
                if correction
                    && (after.crossings > before.crossings
                        || after.depth_mm > before.depth_mm + 0.1)
                {
                    return Err(Error::new(
                        "AD_FIT",
                        format!(
                            "This correction would make clipping worse ({} to {} crossings, {:.1} to {:.1} mm deep). Kept your previous shape. Adjust placement or brush the tight spots.",
                            before.crossings, after.crossings, before.depth_mm, after.depth_mm
                        ),
                    ));
                }
                mesh.positions = fit.points;
                if !local {
                    mesh.skin = self.source.mesh.skin.clone();
                }
                let next = if mesh.skin.bones > 0 {
                    "Weights kept. Check motion again."
                } else {
                    "Transfer weights after fitting."
                };
                let mut detail = String::new();
                let label = if correction {
                    if after.crossings > 0 || r.unresolved > 0 {
                        format!(
                            "Partial fit · {} body crossings remain. Brush tight spots before testing motion.\n",
                            after.crossings
                        )
                    } else {
                        format!("Fit applied. {next}\n")
                    }
                } else {
                    label
                };
                if let Some(i) = r.worst_vertex {
                    let reason = if self.layout.frozen.contains(&i) {
                        "frozen"
                    } else if locked[i] {
                        "outside region"
                    } else if r.steps == 20 {
                        "iteration limit"
                    } else {
                        "correction stalled or blocked by shape constraints"
                    };
                    detail = format!(" Worst V{i} · {reason}.");
                }
                if r.ssor_axes > 0 {
                    detail.push_str(&format!(" Solver retries with SSOR · {}.", r.ssor_axes));
                }
                (
                    format!(
                        "{label}{} steps · {} vertices short of target ({} locked) · {} uncertain · maximum deficit {:.2} mm.{detail}\nBody crossings {} to {}\nSample depth {:.2} to {:.2} mm\nMinimum gap {:.2} to {:.2} mm\nBind self-intersections {} to {}. {next}",
                        r.steps,
                        r.unresolved,
                        r.locked,
                        r.unknown,
                        r.worst_mm,
                        before.crossings,
                        after.crossings,
                        before.depth_mm,
                        after.depth_mm,
                        before.minimum_mm,
                        after.minimum_mm,
                        r.initial_self_pairs,
                        r.final_self_pairs
                    ),
                    r.worst_vertex
                        .or_else(|| after.focus.map(|f| f.vertex.0 as usize)),
                )
            }
            Operation::Bind { distance_mm } => {
                if mesh.skin.bones > 0 || self.layout.pose.is_empty() {
                    return Err(Error::new(
                        "AD_POSE",
                        "Start with an unweighted garment and a matching pose.",
                    ));
                }
                crate::matching::convert(&profile, &self.layout, &mut mesh, distance_mm, stop)?
            }
            op @ (Operation::Transfer { .. } | Operation::Registered { .. }) => {
                use crate::studio::pattern::Cut;
                let (distance_mm, pin, pattern, auto_range) = match op {
                    Operation::Transfer { distance_mm, pin } => (distance_mm, pin, None, false),
                    Operation::Registered {
                        distance_mm,
                        pattern,
                        auto_range,
                    } => (distance_mm, vec![], Some(pattern), auto_range),
                    _ => unreachable!(),
                };
                let mut pinned = std::collections::BTreeMap::new();
                for (bone, points) in pin {
                    for i in points {
                        pinned.insert(i, [(bone, 1.)].into());
                    }
                }
                let options = ad_motion::Options {
                    lining: &self.layout.lining,
                    limit: profile.meta["max_garment_influences"]
                        .as_u64()
                        .unwrap_or(8)
                        .min(8) as usize,
                    distance_m: distance_mm / 1000.,
                    pinned: &pinned,
                };
                let limit = options.limit;
                let cut = pattern.map(|p| p.binding(&profile, &mesh.positions));
                let mut tx = match cut {
                    Some(cut) if auto_range => {
                        use ad_motion::Registration;
                        let registration = match cut {
                            Cut::Sleeves => Registration::Sleeves(&profile.rig),
                            Cut::Legs => Registration::Trousers(&profile.rig),
                            _ => Registration::Aligned,
                        };
                        ad_motion::transfer_automatic(
                            &profile.body,
                            &mesh,
                            options,
                            registration,
                            stop,
                        )
                    }
                    Some(Cut::Sleeves) => ad_motion::transfer_sleeves(
                        &profile.body,
                        &profile.rig,
                        &mesh,
                        options,
                        stop,
                    ),
                    Some(Cut::Legs) => ad_motion::transfer_trousers(
                        &profile.body,
                        &profile.rig,
                        &mesh,
                        options,
                        stop,
                    ),
                    Some(_) => ad_motion::transfer_registered(&profile.body, &mesh, options, stop),
                    None => ad_motion::transfer(&profile.body, &mesh, options, stop),
                }
                .map_err(failure)?;
                if let Some(pattern) = pattern
                    && self.layout.lining.is_empty()
                {
                    pattern.balance_hem(&profile, &mesh, &mut tx, limit, stop)?;
                }
                let significant = tx.loss.iter().filter(|(_, loss)| *loss > 0.02).count();
                let summary = format!(
                    "{} vertices · {} interpolated · {} linked · {} pinned · {} lost over 2% weight. Check motion before export.",
                    tx.samples.len(),
                    tx.interpolated.len(),
                    tx.linked.len(),
                    pinned.len(),
                    significant
                );
                let locks = ad_motion::paint::lock_table(
                    &self.layout.weight_locks,
                    mesh.positions.len(),
                    tx.skin.bones,
                )
                .map_err(failure)?;
                if pinned
                    .iter()
                    .any(|(i, row)| locks.get(i).is_some_and(|locked| locked != row))
                {
                    return Err(Error::new(
                        "AD_SKIN",
                        "Unlock the pinned part before rigid transfer",
                    ));
                }
                let report = transfer_review::Review::new(&tx, &pinned, &locks);
                let focus = report.first();
                review = Some(report);
                mesh.skin = if locks.is_empty() {
                    tx.skin
                } else {
                    ad_motion::paint::correct(&tx.skin, &locks, &Default::default(), limit)
                        .map_err(failure)?
                };
                (summary, focus)
            }
        };
        ad_geometry::check(stop).map_err(failure)?;
        ad_import::refresh_basis(&self.source.mesh, &mut mesh)?;
        validate_mesh(&mesh)?;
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
    stop: &AtomicBool,
) -> Result<(String, Option<usize>)> {
    let mut guard = ad_geometry::contact::SelfGuard::new(mesh, stop).map_err(failure)?;
    let mut affected = vec![false; mesh.positions.len()];
    let total = guard
        .check_positions(points, &mut affected, stop)
        .map_err(failure)?;
    let first = affected.iter().position(|&b| b);
    let mut status = format!("Self-intersections {} to {total}.", guard.initial());
    if let Some(i) = first {
        let count = affected.iter().filter(|&&b| b).count();
        status.push_str(&format!(
            " New crossings affect {count} points from V{i}. Review before continuing."
        ));
    }
    Ok((status, first))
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
    let mut mesh = layout
        .solved
        .as_ref()
        .ok_or_else(|| Error::new("AD_FIT", "Missing source fit"))?
        .0
        .as_ref()
        .clone();
    let mapped =
        ad_geometry::resize::resize(base, &profile.body, &mesh, stop).map_err(|e| match e {
            Failure::Unassigned(ids) => Error::new(
                "AD_FIT",
                format!(
                    "V{} has an ambiguous body anchor. Fit this size by hand.",
                    ids[0]
                ),
            ),
            _ => failure(e),
        })?;
    let (contacts, _) = check_shape(&mesh, &mapped.points, stop)?;
    let projection = format!(
        "{} points adjusted to prevent flipped faces · max {:.2} mm. {contacts}",
        mapped.adjusted, mapped.largest_adjustment_mm
    );
    mesh.positions = mapped.points;
    mesh.skin = source.mesh.skin.clone();
    ad_import::refresh_basis(&source.mesh, &mut mesh)?;
    layout.pose.clear();
    layout.solved = Some(Solved(Arc::new(mesh)));
    let mut fitting = layout.clone();
    for (_, group) in &mapped.rigid {
        fitting.frozen.extend(group);
    }
    let fit = Request {
        source: source.clone(),
        profile: Some(profile.clone()),
        layout: fitting,
        op: Operation::Fit,
    }
    .run(stop)?;
    layout.solved = fit.mesh.map(Solved);
    let weighted = Request {
        source,
        profile: Some(profile.clone()),
        layout: layout.clone(),
        op: Operation::Transfer {
            distance_mm,
            pin: mapped.rigid,
        },
    }
    .run(stop)?;
    layout.solved = weighted.mesh.map(Solved);
    Ok(format!(
        "{projection}\n{}\n{}",
        fit.summary
            .trim_end_matches(" Transfer weights after fitting."),
        weighted.summary
    ))
}

struct Task {
    revision: Revision,
    rx: Receiver<Result<Outcome>>,
    stop: Arc<AtomicBool>,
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
    task: Option<Task>,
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
pub(super) fn transfer_missing<'a>(
    pieces: impl Iterator<Item = (&'a str, &'a mut Scene)>,
    distance_mm: f64,
    stop: &AtomicBool,
    progress: &std::sync::atomic::AtomicUsize,
) -> Result<String> {
    if !(1.0..=300.).contains(&distance_mm) {
        return Err(Error::new(
            "AD_FIT",
            "Choose a transfer range from 1 to 300 mm.",
        ));
    }
    let mut prepared = Vec::new();
    let mut reports = Vec::new();
    for (name, scene) in pieces {
        if scene.garment().is_some_and(|mesh| mesh.skin.bones > 0) {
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
    if prepared.is_empty() {
        return Err(Error::new("AD_FIT", "All garments already have weights."));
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
pub(super) struct Tailoring {
    pub auto_range: bool,
    pub placement_only: bool,
    pub cached: Option<Vec<glam::DVec3>>,
    pub dress: bool,
    pub hem: Option<f64>,
    pub distance: f64,
    pub pattern: Option<crate::studio::pattern::Pattern>,
    pub ease: Option<f64>,
}

pub(super) fn clearance(ease: Option<f64>, default: f64) -> Result<f64> {
    match ease {
        Some(v) if (1.0..=30.0).contains(&v) => Ok(v / 1000.),
        None => Ok(default),
        _ => Err(Error::new(
            "AD_FIT",
            "Choose a clearance between 1 and 30 mm.",
        )),
    }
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
    revision: u64,
    placement: ad_project::edit::Placement,
    settings: Tailoring,
    stop: &AtomicBool,
) -> Result<(String, Option<FitCheck>)> {
    let Tailoring {
        auto_range,
        placement_only,
        cached,
        dress,
        hem,
        distance,
        pattern,
        ease,
    } = settings;
    let edit = scene
        .edit
        .as_ref()
        .ok_or_else(|| Error::new("AD_FIT", "Import a garment"))?;
    let profile = scene
        .profile
        .clone()
        .ok_or_else(|| Error::new("AD_FIT", "Choose a character."))?;
    let op = if dress {
        Operation::Dress { align: false }
    } else {
        Operation::Correct
    };
    let mut request = Request::new(edit, Some(profile.clone()), op);
    let gap = clearance(ease, request.layout.gap_mm / 1000.)?;
    request.layout.gap_mm = gap * 1000.;
    request.layout.placement = placement;
    if edit.history.revision.0 != revision
        || request.layout.solved.is_some()
        || !request.layout.valid(edit.draft.parts.len())
        || !(1.0..=300.).contains(&distance)
    {
        return Err(Error::new(
            "AD_FIT",
            "The placement is invalid or has changed. Reopen placement.",
        ));
    }
    if placement_only && pattern.is_none() {
        return Err(Error::new("AD_FIT", "Choose a pattern for placement only."));
    }
    let mut check = None;
    let (mesh, summary, review) = if let Some(pattern) = pattern {
        if dress
            || hem.is_some()
            || !request.layout.frozen.is_empty()
            || !request.layout.weight_locks.is_empty()
        {
            return Err(Error::new(
                "AD_FIT",
                "Choose an editable garment for automatic placement.",
            ));
        }
        let source = &edit.draft.mesh;
        let points = match cached {
            Some(p) => p,
            None => pattern.preview(&profile, source, gap, &placement, stop)?,
        };
        // Diagnostics may exceed the self-pair budget on dense mail or
        // stacked lining. Preserve the limit, still check actual body faces,
        // and never turn an incomplete check into a clean report.
        let inspect = || -> std::result::Result<_, Failure> {
            let mut scanner = ad_geometry::contact::Scanner::new(&profile.body, source, gap, stop)?;
            let initial = scanner.cloth_pairs(stop);
            let after = scanner.measure(profile.body.positions.clone(), points.clone(), stop)?;
            Ok((after, initial?))
        };
        let summary = match inspect() {
            Ok((after, initial)) => {
                check = Some(FitCheck {
                    crossings: after.crossings,
                    more_overlaps: Some(after.cloth_pairs > initial),
                });
                let lead = if after.crossings > 0 {
                    format!(
                        "Partial fit · {} body crossings. Check seams and closed openings before export.",
                        after.crossings
                    )
                } else {
                    "No body crossings in the reference pose. Check motion next.".into()
                };
                let note = if after.cloth_pairs > initial {
                    " Some panels overlap. Inspect folds."
                } else {
                    ""
                };
                format!(
                    "{lead}\nSelf-intersections {initial} to {}.{note}",
                    after.cloth_pairs
                )
            }
            Err(Failure::PairLimit) => {
                let crossed = Surface::build(&profile.body, stop)
                    .and_then(|surface| surface.crossed_faces_at(source, &points, stop))
                    .map_err(failure)?;
                check = Some(FitCheck {
                    crossings: crossed.len(),
                    more_overlaps: None,
                });
                format!(
                    "Partial check · {} triangles cross the body. Too many overlapping faces to verify self-intersections. Inspect folds before export.",
                    crossed.len()
                )
            }
            Err(e) => return Err(failure(e)),
        };
        let summary = if pattern.fastening(source, stop)?.is_some() {
            format!(
                "Auto fit placed a detached detail near the upper edge. Check its position and scale.\n{summary}"
            )
        } else {
            summary
        };
        let mut mesh = source.clone();
        mesh.positions = points;
        if placement_only {
            ad_import::refresh_basis(source, &mut mesh)?;
            validate_mesh(&mesh)?;
            (
                Arc::new(mesh),
                format!("Placement kept without weight transfer. {summary}"),
                None,
            )
        } else if pattern.cut == crate::studio::pattern::Cut::Skirt {
            mesh.skin = crate::studio::dress::skirt_weights(&profile, &mesh, stop)?;
            if let Some(pair) = pattern.stockings(source, stop)? {
                pair.bind(&profile, &mut mesh, stop)?;
            }
            ad_import::refresh_basis(source, &mut mesh)?;
            validate_mesh(&mesh)?;
            (Arc::new(mesh), summary, None)
        } else {
            let transfer = Request::new(
                edit,
                Some(profile),
                Operation::Registered {
                    distance_mm: distance,
                    auto_range: auto_range
                        && !matches!(
                            pattern.cut,
                            crate::studio::pattern::Cut::Placed
                                | crate::studio::pattern::Cut::Exact
                        ),
                    pattern,
                },
            );
            let weighted = transfer.run_with_mesh(mesh, stop, &|_| {})?;
            let summary = if let Some((count, reach)) =
                weighted.review.as_ref().and_then(|r| r.extended)
            {
                format!(
                    "{summary}\nReview loose panels. Auto fit sampled {count} points up to {:.0} mm from the body.",
                    reach * 1000.
                )
            } else {
                summary
            };
            (weighted.mesh.unwrap(), summary, weighted.review)
        }
    } else if let Some(hem) = hem {
        if !dress
            || !(0.02..=0.46).contains(&hem)
            || !request.layout.frozen.is_empty()
            || !request.layout.weight_locks.is_empty()
        {
            return Err(Error::new(
                "AD_FIT",
                "Choose an editable dress and a valid hem height.",
            ));
        }
        let mut mesh = edit.draft.mesh.clone();
        let summary = if let Some(points) = cached {
            crate::studio::dress::bind(&profile, &mut mesh, gap, points, stop)?
        } else {
            crate::studio::dress::finish(
                &profile,
                &mut mesh,
                true,
                request.layout.gap_mm / 1000.,
                Some((hem, &placement)),
                stop,
            )?
        };
        ad_import::refresh_basis(&edit.draft.mesh, &mut mesh)?;
        validate_mesh(&mesh)?;
        (Arc::new(mesh), summary, None)
    } else {
        let fit = request.run(stop)?;
        let mesh = fit.mesh.unwrap();
        if mesh.skin.bones > 0 {
            (mesh, fit.summary, fit.review)
        } else {
            let mut transfer = Request::new(
                edit,
                Some(profile),
                Operation::Transfer {
                    distance_mm: distance,
                    pin: vec![],
                },
            );
            transfer.layout.solved = Some(Solved(mesh));
            let weighted = transfer.run(stop)?;
            (
                weighted.mesh.unwrap(),
                fit.summary
                    .replace("Transfer weights after fitting.", "Weights applied."),
                weighted.review,
            )
        }
    };
    ad_geometry::check(stop).map_err(failure)?;
    scene.work.pending_review = review;
    // Self-position starts from the imported mesh. Keep its absolute
    // transform for Reset and reposition, even after correcting contact.
    // Auto fit offsets are relative to the registered mesh and cannot be
    // applied to the source again.
    use crate::studio::pattern::Cut;
    let from_source = match pattern {
        Some(pattern) => matches!(pattern.cut, Cut::Placed | Cut::Exact),
        None => hem.is_none(),
    };
    accept_placed(scene, mesh, from_source.then_some(placement), ease);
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
    let mut request = Request::new(edit, scene.profile.clone(), op);
    // Stage both edits on a private mesh. A rejected strap offset must not
    // change the previous clearance or leave an extra undo entry.
    if let Operation::Neckline { ease: Some(mm), .. } = request.op
        && mm != request.layout.gap_mm
    {
        let slide = Operation::Slide {
            ease: Some(mm),
            placement: Default::default(),
            cached: None,
            clip: None,
        };
        let adjusted =
            Request::new(edit, scene.profile.clone(), slide).run_tracked(stop, status)?;
        request.layout.solved =
            Some(Solved(adjusted.mesh.ok_or_else(|| {
                Error::new("AD_FIT", "No adjusted dress available.")
            })?));
        request.layout.gap_mm = mm;
    }
    let result = request.run_tracked(stop, status)?;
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
pub fn controls(ui: &mut Ui, s: &mut Scene) {
    let Some(g) = s.edit.as_mut() else { return };
    let rev = g.history.revision;
    let work = &mut s.work;
    if let Some(t) = &work.task {
        if t.revision != rev || g.history.preview() || s.clip.is_some() {
            work.task = None;
            work.status = "Inputs changed. Calculation cancelled.".into();
        } else {
            let result = match t.rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(Error::new("AD_FIT", "Worker stopped")))
                }
                Err(_) => None,
            };
            if let Some(result) = result {
                work.task = None;
                match result {
                    Ok(out) => {
                        work.status = out.summary;
                        work.inspection =
                            out.findings.map(|r| crate::diagnostics::Panel::new(rev, r));
                        if let Some(i) = out.focus {
                            s.vertex = i;
                        }
                        if let Some(m) = out.mesh {
                            work.pending_review = out.review.map(|mut review| {
                                review.revision = rev;
                                review
                            });
                            s.garment_points = m.positions.clone();
                            s.dirty = true;
                            work.preview = Some((rev, m));
                            work.before = false;
                        }
                    }
                    Err(e) => work.status = e.to_string(),
                }
            }
        }
    }
    if work.inspection.as_ref().is_some_and(|p| p.revision != rev) {
        work.inspection = None;
    }
    if work.review.as_ref().is_some_and(|r| r.revision != rev) {
        work.review = None;
    }
    if work.preview.as_ref().is_some_and(|(r, _)| *r != rev)
        || g.history.preview()
        || s.clip.is_some()
    {
        work.pending_review = None;
        if work.preview.take().is_some() && s.clip.is_none() {
            s.garment_points = g.positions();
            s.dirty = true;
        }
        work.status.clear();
    }
    if s.clip.is_some() {
        return;
    }
    caption(ui, "FIT & WEIGHTS");
    if !work.status.is_empty() {
        ui.colored_label(AMBER, &work.status);
    }
    if work.task.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            if ui.button("Cancel").clicked() {
                work.task = None;
            }
        });
        return;
    }
    if let Some((_, m)) = &work.preview {
        let mut yes = false;
        let mut no = false;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut work.before, "Before").changed() {
                s.garment_points = if work.before {
                    g.positions()
                } else {
                    m.positions.clone()
                };
                s.dirty = true;
            }
            yes = ui.button("Accept").clicked();
            no = ui.button("Discard").clicked();
        });
        if no {
            work.pending_review = None;
            work.preview = None;
            work.status.clear();
            s.garment_points = g.positions();
            s.dirty = true;
        } else if yes {
            let (_, mesh) = work.preview.take().unwrap();
            let summary = work.status.clone();
            s.matching.enabled = false;
            accept(s, mesh);
            s.work.status = format!("Applied  ·  {summary}");
        }
        return;
    }
    let mut op = None;
    if !s.matching.enabled && s.profile.is_some() {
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
        if !s.matching.enabled && ui.button("Inspect mesh").clicked() {
            op = Some(Operation::Inspect);
        }
        if !s.matching.enabled
            && s.profile.is_some()
            && ui
                .button("Fit")
                .on_hover_text("Move nearby points outward toward the target gap")
                .clicked()
        {
            op = Some(Operation::Fit);
        }
    });
    if let Some(profile) = &s.profile {
        if !s.matching.enabled
            && let Some(region) = work.region.controls(ui, g, profile, s.vertex)
        {
            op = Some(Operation::FitRegion(region));
        }
        if !s.matching.enabled && let Some(clip)=&g.linked_clip
            && g.history.current.solved.as_ref().is_some_and(|m|m.0.skin.bones>0)
            && ui.button(format!("Refine from {}",clip.id.0)).on_hover_text("Propose reference shape edits using every LBS frame. Keeps fixed weights, frozen points and rigid islands.").clicked()
        {
            op=Some(Operation::Refine(clip.clone()));
        }
        ui.horizontal(|ui| {
            if s.matching.enabled {
                if g.history
                    .current
                    .solved
                    .as_ref()
                    .is_some_and(|m| m.0.skin.bones > 0)
                {
                    ui.weak("Weighted preview. Exit Match pose to edit.");
                } else if ui
                    .add_enabled(
                        !g.history.current.pose.is_empty(),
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
        if !s.matching.enabled
            && g.history
                .current
                .solved
                .as_ref()
                .is_some_and(|m| m.0.skin.bones > 0)
        {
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
            if s.matching.enabled {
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
        work.task = Some(Task {
            revision: rev,
            rx,
            stop: stop.clone(),
        });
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
    fn keeping_placement_commits_geometry_and_clearance_in_one_step() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
            0,
            placement,
            Tailoring {
                cached: None,
                auto_range: false,
                placement_only: true,
                pattern: Some(pattern),
                hem: None,
                dress: false,
                distance: 85.,
                ease: Some(8.),
            },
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
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
                0,
                placement,
                Tailoring {
                    cached: None,
                    auto_range: false,
                    placement_only: false,
                    pattern: Some(pattern),
                    hem: None,
                    dress: false,
                    distance: 85.,
                    ease: Some(3.),
                },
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
    fn slide_follows_current_fit_and_preserves_paint_and_history() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
    fn fit_undo_clip_and_portable_checkpoint() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
