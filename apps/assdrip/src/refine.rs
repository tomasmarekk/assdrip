//! Propose a local correction in bind space. Score the same discrete clip before
//! and after every pass. Nothing is written to an open document until acceptance.
use super::*;
use ad_domain::Mesh;
use ad_geometry::{Topology, contact::Scanner, resize};
use ad_interchange::{Clip, Profile};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn error(msg: impl ToString) -> Error {
    Error::new("AD_REFINE", msg)
}

#[derive(Default, Debug, Clone, Copy)]
struct Score {
    crossings: usize,
    affected: usize,
    cloth_pairs: usize,
    unknown: usize,
    depth: f64,
    stretch: f64,
    bind_crossings: usize,
    bind_depth: f64,
}
impl Score {
    fn improves(&self, old: &Self) -> bool {
        self.unknown <= old.unknown
            && self.crossings <= old.crossings
            && self.affected <= old.affected
            && self.cloth_pairs <= old.cloth_pairs
            && self.depth <= old.depth + 1e-6
            && self.bind_crossings <= old.bind_crossings
            && self.bind_depth <= old.bind_depth + 1e-6
            && self.stretch <= old.stretch.max(1.05) * 1.05
            && (self.crossings < old.crossings || self.depth + 0.001 < old.depth)
    }
}
mod patch;
struct Review {
    contacts: std::collections::BTreeMap<ad_domain::FaceId, usize>,
    score: Score,
    peak_frame: Option<usize>,
    offsets: Vec<DVec3>,
    constraints: Vec<MotionContact>,
    bind_crossing_faces: Vec<ad_domain::FaceId>,
    peak_deficit: Vec<f64>,
}

#[derive(Clone, Copy, Default)]
struct MotionContact {
    gradient: DVec3,
    deficit: f64,
}

pub(crate) fn bind_gradient(
    mesh: &Mesh,
    rig: &ad_domain::Skeleton,
    pose: &[glam::DMat4],
    i: usize,
    n: DVec3,
) -> Result<DVec3> {
    let mut gradient = DVec3::ZERO;
    let weights = mesh
        .skin
        .at(ad_domain::VertexId(i as u32))
        .ok_or_else(|| error("Missing weights"))?;
    for w in weights {
        let j = w.bone.0 as usize;
        let a = glam::DMat3::from_mat4(pose[j] * rig.0[j].inverse_bind);
        gradient += (a.transpose() * n) * f64::from(w.weight);
    }
    Ok(gradient)
}

impl MotionContact {
    // For posed point y = Ax + b, a bind edit d opens a posed gap by
    // n.dot(A d) = (A^T n).dot(d). Translation has no effect on a gap change.
    fn from_pose(
        mesh: &Mesh,
        rig: &ad_domain::Skeleton,
        pose: &[glam::DMat4],
        i: usize,
        request: DVec3,
    ) -> Result<Self> {
        let n = request.normalize_or_zero();
        let gradient = bind_gradient(mesh, rig, pose, i, n)?;
        Ok(Self {
            gradient,
            deficit: request.length(),
        })
    }

    fn project(self, delta: DVec3, normal: DVec3, needed: f64) -> DVec3 {
        let lift = (needed - delta.dot(normal)).max(0.);
        let mut edit = delta + normal * lift;
        let alignment = self.gradient.dot(normal);
        if alignment < 0. {
            // A limb can push cloth toward the torso. Recover the remaining
            // gap along the tangent, preserving clearance in the reference.
            let tangent = self.gradient - normal * alignment;
            let left = self.deficit - self.gradient.dot(edit);
            if left > 0. && tangent.length_squared() > 1e-6 {
                let slide = tangent * (left / tangent.length_squared());
                edit += slide.clamp_length_max(0.0025);
            }
        }
        edit.clamp_length_max(0.005)
    }
}
struct Context<'a> {
    profile: &'a Profile,
    clip: &'a Clip,
    gap: f64,
    fixed: Vec<bool>,
    stop: &'a AtomicBool,
}
impl Context<'_> {
    fn scan(&self, mesh: &Mesh) -> Result<Review> {
        // Each worker owns a refittable BVH. Bound both the worker count
        // and the total size of replicated geometry on large imports.
        let frames = self.clip.samples.frames() + 1;
        let size = self.profile.body.faces.len() + mesh.faces.len() + mesh.positions.len();
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8)
            .min((1_200_000 / size.max(1)).max(1))
            .min((frames / 4).max(1));
        if workers == 1 {
            return self.scan_range(mesh, 0..frames);
        }
        let stride = frames.div_ceil(workers);
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for start in (0..frames).step_by(stride) {
                jobs.push(std::thread::Builder::new().spawn_scoped(scope, move || {
                    self.scan_range(mesh, start..(start + stride).min(frames))
                })?);
            }
            let mut results = jobs
                .into_iter()
                .map(|job| job.join().map_err(|_| error("Motion scan failed."))?);
            let mut full = results.next().unwrap()?;
            for other in results {
                let part = other?;
                full.score.crossings += part.score.crossings;
                full.score.affected += part.score.affected;
                full.score.cloth_pairs += part.score.cloth_pairs;
                full.score.unknown += part.score.unknown;
                if part.score.depth > full.score.depth {
                    full.score.depth = part.score.depth;
                    full.peak_frame = part.peak_frame;
                }
                full.score.stretch = full.score.stretch.max(part.score.stretch);
                for (i, peak) in part.peak_deficit.into_iter().enumerate() {
                    if peak > full.peak_deficit[i] {
                        full.peak_deficit[i] = peak;
                        full.offsets[i] = part.offsets[i];
                        full.constraints[i] = part.constraints[i];
                    }
                }
                for (id, contact) in part.contacts {
                    full.contacts.entry(id).or_insert(contact);
                }
            }
            Ok(full)
        })
    }

    fn scan_range(&self, mesh: &Mesh, frames: std::ops::Range<usize>) -> Result<Review> {
        let mut contacts = std::collections::BTreeMap::<ad_domain::FaceId, usize>::new();
        let mut scanner =
            Scanner::new(&self.profile.body, mesh, self.gap, self.stop).map_err(author::failure)?;
        let n = mesh.positions.len();
        let mut offsets = vec![DVec3::ZERO; n];
        let mut constraints = vec![MotionContact::default(); n];
        let mut requested = vec![DVec3::ZERO; n];
        let mut deficit = vec![0.; n];
        let rig = &self.profile.rig;
        let mut score = Score::default();
        let mut bind_crossing_faces = vec![];
        let mut peak_frame = None;
        for index in frames {
            ad_geometry::check(self.stop).map_err(author::failure)?;
            let pose = index
                .checked_sub(1)
                .map(|i| {
                    self.clip
                        .samples
                        .frame(i)
                        .ok_or_else(|| error("Missing pose"))
                })
                .transpose()?;
            let deform = |m: &Mesh| {
                if let Some(globals) = pose {
                    m.deform(rig, globals)
                        .ok_or_else(|| error("Invalid pose or weights"))
                } else {
                    Ok(m.positions.clone())
                }
            };
            let before = deform(mesh)?;
            let r = scanner
                .measure_with_offsets(
                    deform(&self.profile.body)?,
                    before.clone(),
                    self.stop,
                    Some(&mut requested),
                )
                .map_err(author::failure)?;
            score.unknown += r.unknown;
            if pose.is_some() {
                for &id in scanner.crossing_faces() {
                    contacts.entry(id).or_insert(index - 1);
                }
                score.crossings += r.crossings;
                score.affected += usize::from(r.crossings > 0 || r.depth_mm > 0.);
                score.cloth_pairs += r.cloth_pairs;
                if r.depth_mm > score.depth {
                    score.depth = r.depth_mm;
                    peak_frame = Some(index - 1);
                }
                score.stretch = score.stretch.max(r.stretch);
            } else {
                score.bind_crossings = r.crossings;
                score.bind_depth = r.depth_mm;
                bind_crossing_faces = scanner.crossing_faces().to_vec();
            }
            // Each vertex follows its own worst sample, with a bounded step.
            let mut active = vec![];
            let mut after = before.clone();
            for (i, &request) in requested.iter().enumerate() {
                if self.fixed[i] {
                    continue;
                }
                let distance = request.length();
                if distance > deficit[i] {
                    after[i] += request.clamp_length_max(0.005);
                    deficit[i] = distance;
                    active.push(i);
                }
            }
            if active.is_empty() {
                continue;
            }
            let rest = if let Some(globals) = pose {
                ad_motion::pose::correct_pose(mesh, rig, globals, &before, &after, self.stop)
                    .map_err(|e| error(format!("Frame {} · {e:?}", index - 1)))?
                    .positions
            } else {
                after
            };
            for i in active {
                offsets[i] = (rest[i] - mesh.positions[i]).clamp_length_max(0.005);
                if let Some(globals) = pose {
                    constraints[i] = MotionContact::from_pose(mesh, rig, globals, i, requested[i])?;
                }
            }
        }
        Ok(Review {
            contacts,
            score,
            peak_frame,
            offsets,
            constraints,
            bind_crossing_faces,
            peak_deficit: deficit,
        })
    }
}
// Limit the correction independently at each vertex. Preserve the prior
// clearance up to the requested gap, even if the nearest body face changes.
fn backtrack(
    reference: &ad_geometry::Surface<'_>,
    base: &Mesh,
    current: &Mesh,
    candidate: &mut [DVec3],
    gap: f64,
    stop: &AtomicBool,
) -> Result<(usize, usize)> {
    let mut guard = ad_geometry::contact::SelfGuard::new(current, stop).map_err(author::failure)?;
    let min: Vec<_> = current
        .positions
        .iter()
        .map(|&p| {
            reference
                .nearest(p)
                .gap(p)
                .filter(|&g| g >= -0.025)
                .map(|g| g.min(gap))
        })
        .collect();
    // After step reduction the remaining failures only restore points.
    // On dense folds the boundary can propagate beyond the first rings.
    for pass in 0..=64 {
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut rejected = vec![false; min.len()];
        for (i, &p) in candidate.iter().enumerate() {
            if p == current.positions[i] {
                continue;
            }
            rejected[i] = min[i]
                .is_none_or(|bound| reference.nearest(p).gap(p).is_none_or(|d| d + 1e-8 < bound));
        }
        for face in &base.faces {
            let area =
                |points: &[DVec3]| ad_geometry::area_vector(ad_geometry::triangle(face, points));
            let new = area(candidate);
            if [base, current].iter().any(|m| {
                let old = area(&m.positions);
                new.dot(old) < 0.05 * old.length_squared()
            }) {
                for v in face.vertices {
                    rejected[v.0 as usize] = true;
                }
            }
        }
        if !rejected.contains(&true) {
            let count = guard
                .check_positions(candidate, &mut rejected, stop)
                .map_err(author::failure)?;
            if !rejected.contains(&true) {
                return Ok((guard.initial(), count));
            }
        }
        for (i, p) in candidate.iter_mut().enumerate() {
            if rejected[i] {
                *p = if pass < 7 {
                    current.positions[i].lerp(*p, 0.5)
                } else {
                    current.positions[i]
                };
            }
        }
    }
    // An unsettled proposal must never replace a previously verified
    // pass. Return an unchanged candidate so the caller can keep it or
    // try the other strategy.
    candidate.copy_from_slice(&current.positions);
    Ok((guard.initial(), guard.initial()))
}

// Keep independent edits when a pose missed by the local search exposes
// deeper penetration. Deficits include the target gap and use metres.
// The reduced set still needs both the reference guard and a full clip scan.
fn without_deeper_points(
    previous: &[DVec3],
    candidate: &[DVec3],
    peak_deficit: &[f64],
    gap: f64,
    prior_depth_mm: f64,
) -> Option<Vec<DVec3>> {
    let bound = gap + prior_depth_mm * 0.001 + 1e-9;
    let mut reduced = candidate.to_vec();
    for ((p, &old), &peak) in reduced.iter_mut().zip(previous).zip(peak_deficit) {
        if peak > bound {
            *p = old;
        }
    }
    (reduced != previous && reduced != candidate).then_some(reduced)
}

fn context<'a>(
    topology: &Topology,
    profile: &'a Profile,
    clip: &'a Clip,
    mesh: &Mesh,
    layout: &ad_project::edit::Layout,
    stop: &'a AtomicBool,
) -> Result<Context<'a>> {
    if profile.hash != clip.profile_hash || clip.samples.frames() == 0 || mesh.skin.bones == 0 {
        return Err(error("Use a weighted garment with its own captured clip."));
    }
    let mut fixed = (0..mesh.positions.len())
        .map(|i| layout.frozen.contains(&i))
        .collect::<Vec<_>>();
    for group in &topology.components {
        if resize::island_bone(mesh, group).is_some() {
            for &i in group {
                fixed[i] = true;
            }
        }
    }
    Ok(Context {
        profile,
        clip,
        gap: layout.gap_mm / 1000.,
        fixed,
        stop,
    })
}

pub fn adapt_weights(
    profile: &Profile,
    clip: &Clip,
    mesh: &mut Mesh,
    layout: &ad_project::edit::Layout,
    stop: &AtomicBool,
    status: &dyn Fn(&str),
) -> Result<String> {
    let mut ctx = context(&Topology::build(mesh), profile, clip, mesh, layout, stop)?;
    ctx.protect_weights(mesh, layout);
    let frames = clip.samples.frames();
    status(&format!("Finding moving contacts in {frames} frames"));
    let first = ctx.scan(mesh)?;
    if first.contacts.is_empty() {
        return Err(error(
            "No crossing faces to reweight. Check the fit and try another clip.",
        ));
    }
    for face in &first.bind_crossing_faces {
        for v in mesh.faces[face.0 as usize].vertices {
            ctx.fixed[v.0 as usize] = true;
        }
    }
    status("Testing nearby bone weights on the moving garment");
    let mut trial = mesh.clone();
    let changed = patch::rebalance(&ctx, &mut trial, &first.contacts, first.peak_frame)?;
    if changed == 0 {
        return Err(error(
            "No safe local weight adjustment found. Try Reduce clipping or paint the affected area.",
        ));
    }
    status(&format!("Verifying weights across {frames} frames"));
    let before = first.score;
    let after = ctx.scan(&trial)?.score;
    if !after.improves(&before) || after.stretch > before.stretch + 1e-6 {
        return Err(error(format!(
            "Weights unchanged. The trial failed the full clip check. Try Reduce clipping or paint weights locally.\nFrames {} to {} · crossings {} to {} · peak depth {:.3} to {:.3} mm · self-pairs {} to {} · stretch {:.3}× to {:.3}× · uncertain samples {} to {}.",
            before.affected,
            after.affected,
            before.crossings,
            after.crossings,
            before.depth,
            after.depth,
            before.cloth_pairs,
            after.cloth_pairs,
            before.stretch,
            after.stretch,
            before.unknown,
            after.unknown
        )));
    }
    ad_geometry::check(stop).map_err(author::failure)?;
    mesh.skin = trial.skin;
    Ok(format!(
        "{} · Body contacts in {} → {} of {frames} frames · {:.2} → {:.2} mm peak depth\nWeights changed at {changed} points. Reference shape unchanged.\nCrossing pairs {} to {}\nClip self-pairs {} to {}\nUnknown samples {} to {}\nPeak edge stretch {:.2}× to {:.2}×\nSelected garment · LBS only. Check other clips and UE.",
        clip.id.0,
        before.affected,
        after.affected,
        before.depth,
        after.depth,
        before.crossings,
        after.crossings,
        before.cloth_pairs,
        after.cloth_pairs,
        before.unknown,
        after.unknown,
        before.stretch,
        after.stretch
    ))
}

impl Context<'_> {
    fn protect_weights(&mut self, mesh: &Mesh, layout: &ad_project::edit::Layout) {
        // Keep both copies of a split UV edge together. Only vertices with
        // multiple influences can be adjusted without adding a new bone.
        for (i, parent) in ad_geometry::brush::sculpt_points(&mesh.faces, &mesh.positions)
            .into_iter()
            .enumerate()
        {
            if i != parent {
                self.fixed[parent] = true;
            }
            self.fixed[i] |= i != parent
                || mesh
                    .skin
                    .at(ad_domain::VertexId(i as u32))
                    .is_none_or(|row| !(2..=8).contains(&row.len()))
                || layout.movement.get(i).is_some_and(|x| *x != 0);
        }
        for &(i, _, _) in &layout.weight_locks {
            if let Some(fixed) = self.fixed.get_mut(i) {
                *fixed = true;
            }
        }
        for &(i, j) in &layout.lining {
            for v in [i, j] {
                if let Some(fixed) = self.fixed.get_mut(v) {
                    *fixed = true;
                }
            }
        }
    }
}

pub fn propose(
    profile: &Profile,
    clip: &Clip,
    mesh: &mut Mesh,
    layout: &ad_project::edit::Layout,
    stop: &AtomicBool,
    status: &dyn Fn(&str),
) -> Result<String> {
    let topology = Topology::build(mesh);
    let mut ctx = context(&topology, profile, clip, mesh, layout, stop)?;
    let frames = clip.samples.frames();
    status(&format!("Checking skin and fabric across {frames} frames"));
    let first = ctx.scan(mesh)?;
    if first.score.affected == 0 {
        return Err(error(format!(
            "No body crossings or measured penetration in {frames} frames. The garment is unchanged."
        )));
    }
    // Keep existing intersecting bind triangles for manual repair. A direction
    // from a moving frame is unsafe in a folded or trapped region.
    for face in &first.bind_crossing_faces {
        for id in mesh.faces[face.0 as usize].vertices {
            ctx.fixed[id.0 as usize] = true;
        }
    }
    let reference = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut score = first.score;
    let mut contacts = first.contacts;
    let mut offsets = first.offsets;
    let mut constraints = first.constraints;
    let mut trial = mesh.clone();
    let mut steps = 0;
    let mut retries = 0;
    let mut self_pairs = (0, 0);
    let mut reason = "No eligible sample needs a correction.".to_owned();
    // A small number of localized cuts can usually be repaired without
    // changing the fit of any other panel. A full before/after scan is
    // still required. Keep the broad correction for deeper intersections.
    while steps < 2 && !contacts.is_empty() && score.bind_crossings == 0 {
        status(&format!("Adjusting local fit · pass {} of 2", steps + 1));
        let mut candidate = patch::search(&ctx, &trial, &reference, &contacts, &offsets)?;
        if candidate == trial.positions {
            break;
        }
        let (before, mut after) =
            backtrack(&reference, mesh, &trial, &mut candidate, ctx.gap, stop)?;
        if candidate == trial.positions {
            break;
        }
        let previous = std::mem::replace(&mut trial.positions, candidate);
        status(&format!("Verifying edits across {frames} frames"));
        let mut result = ctx.scan(&trial)?;
        if result.score.depth > score.depth + 1e-6
            && result.score.crossings < score.crossings
            && let Some(mut reduced) = without_deeper_points(
                &previous,
                &trial.positions,
                &result.peak_deficit,
                ctx.gap,
                score.depth,
            )
        {
            trial.positions.clone_from(&previous);
            (_, after) = backtrack(&reference, mesh, &trial, &mut reduced, ctx.gap, stop)?;
            if reduced == previous {
                break;
            }
            trial.positions = reduced;
            status("Verifying a smaller correction across the clip");
            result = ctx.scan(&trial)?;
        }
        if !result.score.improves(&score) || !result.score.improves(&first.score) {
            trial.positions = previous;
            break;
        }
        if steps == 0 {
            self_pairs.0 = before;
        }
        self_pairs.1 = after;
        score = result.score;
        contacts = result.contacts;
        offsets = result.offsets;
        constraints = result.constraints;
        steps += 1;
    }
    // Never follow a successful local edit with a change to the whole
    // garment. Use the original smoothed proposal only as a fallback.
    let localized = steps > 0;
    while !localized && steps <= 3 {
        status("Checking a smoother fit across the clip");
        // Keep the first three smoothed passes unchanged. If a collision
        // remains, try a single local step at opposing body surfaces.
        let slide = steps == 3;
        for (i, d) in offsets.iter_mut().enumerate() {
            if ctx.fixed[i] || (slide && constraints[i].deficit <= ctx.gap) {
                *d = DVec3::ZERO;
            }
        }
        if offsets.iter().all(|v| v.length_squared() < 1e-14)
            || score.crossings == 0 && score.depth == 0.
        {
            break;
        }
        let mut candidate = if slide {
            trial.positions.clone()
        } else {
            resize::relax_offsets(&trial, &topology.adjacent, &offsets, &ctx.fixed, stop)
                .map_err(author::failure)?
        };
        // The closest surface during motion may be a different limb. Prevent
        // an offset from pushing a panel through its own body in bind space.
        for (i, p) in candidate.iter_mut().enumerate() {
            if i % 256 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if ctx.fixed[i] || (slide && offsets[i] == DVec3::ZERO) {
                continue;
            }
            let start = trial.positions[i];
            let bind = reference.nearest(start);
            let Some(gap) = bind.gap(start).filter(|v| *v >= -0.025) else {
                *p = start;
                continue;
            };
            if gap < ctx.gap + 0.006 {
                let needed = ctx.gap - gap;
                if slide {
                    if constraints[i].gradient.dot(bind.normal) >= 0. {
                        continue;
                    }
                    *p = start + constraints[i].project(offsets[i], bind.normal, needed);
                    // Across an edge the closest triangle can change. Restore
                    // the clearance against that triangle before backtracking.
                    for _ in 0..3 {
                        let hit = reference.nearest(*p);
                        let Some(d) = hit.gap(*p) else { break };
                        let deficit = ctx.gap.min(gap) - d;
                        if deficit <= 0. {
                            break;
                        }
                        *p = start
                            + (*p - start + hit.normal * (deficit + 1e-6)).clamp_length_max(0.005);
                    }
                } else {
                    *p = start + MotionContact::default().project(*p - start, bind.normal, needed);
                }
            }
        }
        let (before, after) = backtrack(&reference, mesh, &trial, &mut candidate, ctx.gap, stop)?;
        if candidate == trial.positions {
            reason =
                "All remaining edits would fold or intersect fabric, or reduce clearance.".into();
            break;
        }
        let previous = std::mem::replace(&mut trial.positions, candidate);
        status(&format!("Verifying edits across {frames} frames"));
        let result = ctx.scan(&trial)?;
        if !result.score.improves(&score) || !result.score.improves(&first.score) {
            let r = &result.score;
            reason = format!(
                "Rejected pass. Crossings {} to {}, self-pairs {} to {}, depth {:.3} to {:.3} mm, unknown {} to {}, peak stretch {:.2} to {:.2}×. Reference crossings {} to {}, depth {:.3} to {:.3} mm.",
                score.crossings,
                r.crossings,
                score.cloth_pairs,
                r.cloth_pairs,
                score.depth,
                r.depth,
                score.unknown,
                r.unknown,
                score.stretch,
                r.stretch,
                score.bind_crossings,
                r.bind_crossings,
                score.bind_depth,
                r.bind_depth
            );
            trial.positions = previous;
            // Retry once without the local edits which introduced the regression.
            if retries == 0 {
                let mut changed = false;
                let mut preserve = |i: usize| {
                    changed |= !ctx.fixed[i];
                    ctx.fixed[i] = true;
                };
                for face in &result.bind_crossing_faces {
                    for v in mesh.faces[face.0 as usize].vertices {
                        preserve(v.0 as usize);
                    }
                }
                for (i, d) in result.peak_deficit.iter().enumerate() {
                    if *d > ctx.gap + score.depth * 0.001 + 1e-8 {
                        preserve(i);
                        for &j in &topology.adjacent[i] {
                            preserve(j);
                        }
                    }
                }
                if changed {
                    retries += 1;
                    continue;
                }
            }
            break;
        }
        if steps == 0 {
            self_pairs.0 = before;
        }
        self_pairs.1 = after;
        score = result.score;
        offsets = result.offsets;
        constraints = result.constraints;
        steps += 1;
    }
    if steps == 0 {
        return Err(error(format!(
            "No safe improvement. The garment is unchanged. Use Scan motion to find the affected area, then sculpt or adjust weights.\n{reason}"
        )));
    }
    ad_geometry::check(stop).map_err(author::failure)?;
    let peak = mesh
        .positions
        .iter()
        .zip(&trial.positions)
        .map(|(a, b)| a.distance(*b))
        .fold(0., f64::max);
    mesh.positions = trial.positions;
    Ok(format!(
        "{} · Body contacts in {} → {} of {frames} frames · {:.2} → {:.2} mm peak depth\nSelected garment · LBS only · accepted passes {steps}\nCrossing pairs {} to {}\nClip self-pairs {} to {}\nPeak depth {:.3} to {:.3} mm\nUnknown samples {} to {}\nPeak edge stretch {:.2}× to {:.2}×\nBind crossings {} to {}\nBind self-intersections {} to {}\nLargest edit {:.2} mm. Check other clips and UE.",
        clip.id.0,
        first.score.affected,
        score.affected,
        first.score.depth,
        score.depth,
        first.score.crossings,
        score.crossings,
        first.score.cloth_pairs,
        score.cloth_pairs,
        first.score.depth,
        score.depth,
        first.score.unknown,
        score.unknown,
        first.score.stretch,
        score.stretch,
        first.score.bind_crossings,
        score.bind_crossings,
        self_pairs.0,
        self_pairs.1,
        peak * 1000.
    ))
}

pub fn cli(mut args: impl Iterator<Item = std::ffi::OsString>, weights: bool) -> Result<()> {
    let flag = if weights {
        "--adapt-weights"
    } else {
        "--refine-motion"
    };
    let usage = || error(format!("Expected {flag} <saved project> <new directory>"));
    let file = PathBuf::from(args.next().ok_or_else(usage)?);
    let out = PathBuf::from(args.next().ok_or_else(usage)?);
    if args.next().is_some() || out.try_exists()? {
        return Err(usage());
    }
    let mut scene = Scene::open(&file)?;
    let clip = scene
        .edit
        .as_ref()
        .and_then(|e| e.linked_clip.clone())
        .ok_or_else(|| error("Attach motion first."))?;
    let op = if weights {
        author::Operation::AdaptWeights(clip)
    } else {
        author::Operation::Refine(clip)
    };
    author::batch(&mut scene, op)?;
    let mut data = scene.snapshot().ok_or_else(usage)?;
    data.item_id = ad_project::storage::new_item_id();
    let result = ad_project::storage::Directory::create(&out)?.save(&data, false)?;
    println!("{}", result.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn folding_a_dense_strip_does_not_discard_a_safe_edit_on_the_other_end() -> Result<()> {
        use ad_domain::{Face, Skin, VertexId};
        let stop = AtomicBool::new(false);
        let face = |ids: [u32; 3]| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        };
        let body = Mesh {
            positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
            faces: vec![face([0, 1, 2])],
            corners: vec![
                ad_domain::Corner {
                    normal: glam::Vec3::Z,
                    tangent: glam::Vec3::X,
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4],
                };
                3
            ],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let reference = ad_geometry::Surface::build(&body, &stop).map_err(author::failure)?;
        let mut strip = body.clone();
        strip.faces.clear();
        strip.positions.clear();
        for j in 0..=32 {
            for y in [0., 0.001] {
                strip
                    .positions
                    .push(DVec3::new(f64::from(j) * 0.0001, y, 0.006));
            }
            if j > 0 {
                let k = 2 * j;
                strip.faces.push(face([k - 2, k, k - 1]));
                strip.faces.push(face([k - 1, k, k + 1]));
            }
        }
        strip
            .corners
            .resize(strip.faces.len() * 3, body.corners[0].clone());
        let mut points = strip.positions.clone();
        for p in &mut points[2..64] {
            p.x -= 0.003;
        }
        points[64].x += 0.0001;
        points[65].x += 0.0001;
        let counts = backtrack(&reference, &strip, &strip, &mut points, 0.003, &stop)?;
        assert_eq!(counts, (0, 0));
        assert!(points[64].x > strip.positions[64].x);
        for f in &strip.faces {
            assert!(ad_geometry::area_vector(ad_geometry::triangle(f, &points)).z > 0.);
        }
        Ok(())
    }

    #[test]
    fn smaller_retry_only_reverts_points_above_the_old_depth_in_mm() {
        let start = [DVec3::ZERO, DVec3::Y, DVec3::X];
        let candidate = start.map(|p| p + DVec3::Z * 0.002);
        let retry = |peaks: [f64; 3]| without_deeper_points(&start, &candidate, &peaks, 0.003, 2.);
        assert_eq!(
            retry([0.005, 0.0052, 0.0035]),
            Some(vec![candidate[0], start[1], candidate[2]])
        );
        assert_eq!(retry([0.005; 3]), None);
        assert_eq!(retry([0.0052; 3]), None);
    }

    #[test]
    fn constrained_slide_opens_motion_gap_and_keeps_reference_clearance() {
        let contact = MotionContact {
            gradient: DVec3::new(-0.6, 0.8, 0.),
            deficit: 0.001,
        };
        let delta = contact.project(-DVec3::X * 0.002, DVec3::X, 0.0004);
        assert!((delta.x - 0.0004).abs() < 1e-12);
        assert!((delta.dot(contact.gradient) - contact.deficit).abs() < 1e-12);
        let squeezed = MotionContact {
            gradient: -DVec3::X,
            deficit: 0.004,
        };
        assert_eq!(
            squeezed.project(-DVec3::X * 0.001, DVec3::X, 0.),
            DVec3::ZERO
        );
        let almost = MotionContact {
            gradient: DVec3::new(-1., 0.01, 0.),
            ..squeezed
        };
        let slide = almost.project(DVec3::ZERO, DVec3::X, 0.);
        assert!((slide.y - 0.0025).abs() < 1e-12);
    }

    #[test]
    fn blended_gradient_predicts_change_in_a_posed_gap() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        let clip = ad_interchange::load_clip(&root.join("hinge.json"), &profile)?;
        let pose = clip.samples.frame(30).unwrap();
        let mut mesh = profile.body;
        let index = (0..mesh.positions.len())
            .find(|&i| mesh.skin.at(ad_domain::VertexId(i as u32)).unwrap().len() > 1)
            .unwrap();
        let gap = DVec3::new(0.001, -0.003, 0.002);
        let contact = MotionContact::from_pose(&mesh, &profile.rig, pose, index, gap)?;
        let before = mesh.deform(&profile.rig, pose).unwrap()[index];
        let displacement = DVec3::new(0.003, 0.001, -0.002);
        mesh.positions[index] += displacement;
        let after = mesh.deform(&profile.rig, pose).unwrap()[index];
        let measured = (after - before).dot(gap.normalize());
        assert!((contact.gradient.dot(displacement) - measured).abs() < 1e-12);
        Ok(())
    }
    #[test]
    fn lower_depth_does_not_hide_more_crossings_or_lost_samples() {
        let before = Score {
            crossings: 100,
            depth: 8.,
            stretch: 1.2,
            ..Score::default()
        };
        let better = Score {
            crossings: 76,
            depth: 6.,
            ..before
        };
        assert!(better.improves(&before));
        for worse in [
            Score {
                affected: 1,
                ..better
            },
            Score {
                crossings: 101,
                ..better
            },
            Score {
                cloth_pairs: 1,
                ..better
            },
            Score {
                depth: 8.1,
                ..better
            },
            Score {
                unknown: 1,
                ..better
            },
            Score {
                bind_crossings: 1,
                ..better
            },
            Score {
                bind_depth: 0.1,
                ..better
            },
            Score {
                stretch: 1.35,
                ..better
            },
            before,
        ] {
            assert!(!worse.improves(&before));
        }
    }
    #[test]
    fn hinge_proposal_preserves_weights_and_freeze_and_undo() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let clip = Arc::new(ad_interchange::load_clip(&root.join("hinge.json"), &p)?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        author::batch(
            &mut scene,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let original = scene.garment().unwrap().clone();
        let g = scene.edit.as_mut().unwrap();
        g.history.current.frozen.insert(0);
        let mut test = original.clone();
        let stop = AtomicBool::new(true);
        assert!(adapt_weights(&p, &clip, &mut test, &g.history.current, &stop, &|_| {}).is_err());
        assert_eq!(test, original);
        assert!(propose(&p, &clip, &mut test, &g.history.current, &stop, &|_| {}).is_err());
        assert_eq!(test, original);
        let ctx = Context {
            profile: &p,
            clip: &clip,
            gap: 0.003,
            fixed: vec![false; test.positions.len()],
            stop: &AtomicBool::new(false),
        };
        // Even when every point has two influences, explicit edits and
        // both sides of a lining pair are excluded from weight adaptation.
        let mut editable = original.clone();
        let n = editable.positions.len();
        assert!(n > 5);
        editable.skin.offsets = (0..=n as u32).map(|k| k * 2).collect();
        editable.skin.influences = [0, 1]
            .map(|b| ad_domain::Influence {
                bone: ad_domain::BoneId(b),
                weight: 0.5,
            })
            .repeat(n);
        let mut layout = g.history.current.clone();
        layout.weight_locks = vec![(1, 0, 0.5)];
        layout.lining = vec![(2, 3)];
        let mut mask = vec![0; n];
        mask[4] = 1;
        layout.movement = mask.into();
        let mut protected = context(
            &Topology::build(&editable),
            &p,
            &clip,
            &editable,
            &layout,
            ctx.stop,
        )?;
        protected.protect_weights(&editable, &layout);
        assert!(protected.fixed[..5].iter().all(|&fixed| fixed));
        assert!(protected.fixed[5..].contains(&false));
        let full = ctx.scan(&original)?;
        let serial = ctx.scan_range(&original, 0..clip.samples.frames() + 1)?;
        assert_eq!(full.score.crossings, serial.score.crossings);
        assert_eq!(full.score.affected, serial.score.affected);
        assert_eq!(full.score.cloth_pairs, serial.score.cloth_pairs);
        assert_eq!(full.contacts, serial.contacts);
        assert_eq!(full.peak_frame, serial.peak_frame);
        assert_eq!(full.offsets, serial.offsets);
        let before = full.score;
        author::batch(&mut scene, author::Operation::Refine(clip.clone()))?;
        let accepted = scene.garment().unwrap();
        assert_eq!(accepted.positions[0], original.positions[0]);
        assert_eq!(accepted.skin, original.skin);
        let after = ctx.scan(accepted)?.score;
        assert!(after.improves(&before));
        scene.edit.as_mut().unwrap().history.undo();
        assert_eq!(*scene.garment().unwrap(), original);
        Ok(())
    }
}
