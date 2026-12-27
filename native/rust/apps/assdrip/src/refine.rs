//! Propose a local correction in bind space. Score the same discrete clip before
//! and after every pass. Nothing is written to an open document until acceptance.
use super::*;
use ad_domain::{
    Mesh,
    kernel::refine::{self as kernel, Decision, MotionContact, Pass, RefinePlan, Review, Score},
    kernel::{solver::Solver, topology},
};
use ad_geometry::{contact::Scanner, resize};
use ad_interchange::{Clip, Profile};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn error(msg: impl ToString) -> Error {
    Error::new("AD_REFINE", msg)
}

pub(crate) fn kernel_error() -> Error {
    error("Motion correction failed. The garment is unchanged.")
}

mod patch;

#[cfg(test)]
fn bind_gradients(
    mesh: &Mesh,
    palette: &[glam::DMat4],
    rows: &mut [ad_domain::kernel::contour::Plane],
) -> Result<()> {
    use ad_domain::kernel::{
        contour::{Protection, Sample},
        nearest::SurfaceHit,
    };
    // Place each requested contact at the first corner of a real face.
    // Keep the original skin and bone indices, including mixed rows.
    let n = mesh.positions.len();
    let samples: Vec<_> = (0..n)
        .map(|index| Sample {
            index,
            ..Sample::default()
        })
        .collect();
    let first = mesh.positions[mesh.faces[0].vertices[0].0 as usize];
    let points = vec![first; n];
    let mut protection = Protection::new(&samples, &points, 1);
    let mut hits = vec![
        SurfaceHit {
            point: first,
            bary: DVec3::X,
            ..SurfaceHit::default()
        };
        n
    ];
    for batch in rows.chunks_mut(n) {
        for h in &mut hits {
            h.ambiguous = 1;
        }
        for row in &*batch {
            hits[row.0].ambiguous = 0;
            hits[row.0].normal = row.1;
        }
        let moved = protection
            .collect(mesh, &points, &mesh.skin, Some((&points, palette)), &hits)
            .map_err(|_| kernel_error())?;
        assert_eq!(moved.len(), batch.len());
        for (row, gradient) in batch.iter_mut().zip(moved) {
            assert_eq!(row.0, gradient.0);
            row.1 = gradient.1;
        }
    }
    Ok(())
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
                full.merge(other?).ok_or_else(kernel_error)?;
            }
            Ok(full)
        })
    }

    fn scan_range(&self, mesh: &Mesh, frames: std::ops::Range<usize>) -> Result<Review> {
        let mut scanner =
            Scanner::new(&self.profile.body, mesh, self.gap, self.stop).map_err(author::failure)?;
        let n = mesh.positions.len();
        let mut review = Review {
            offsets: vec![DVec3::ZERO; n],
            constraints: vec![MotionContact::default(); n],
            peak_deficit: vec![0.; n],
            ..Default::default()
        };
        let mut requested = vec![DVec3::ZERO; n];
        let rig = &self.profile.rig;
        for index in frames {
            ad_geometry::check(self.stop).map_err(author::failure)?;
            let (palette, measured) = if let Some(i) = index.checked_sub(1) {
                let pose = self
                    .clip
                    .samples
                    .frame(i)
                    .ok_or_else(|| error("Missing pose"))?;
                let (palette, [garment, body]) = mesh
                    .sample_frame(rig, pose, Some(&self.profile.body))
                    .ok_or_else(|| error("Invalid pose or weights"))?;
                let measured =
                    scanner.measure_with_offsets(body, garment, self.stop, Some(&mut requested));
                (palette, measured)
            } else {
                (
                    Vec::new(),
                    scanner.measure_bind_with_offsets(self.stop, &mut requested),
                )
            };
            let r = measured.map_err(author::failure)?;
            let report = Score {
                unknown: r.unknown,
                crossings: r.crossings,
                cloth_pairs: r.cloth_pairs,
                depth: r.depth_mm,
                stretch: r.stretch,
                peak_sample: index,
                ..Score::default()
            };
            review
                .add(&report, scanner.crossing_faces(), &mesh.faces)
                .ok_or_else(kernel_error)?;
            kernel::ContactPass {
                fixed: &self.fixed,
                requested: &requested,
                deficit: &mut review.peak_deficit,
                edits: &mut review.offsets,
                contacts: &mut review.constraints,
            }
            .record(mesh, scanner.garment_points(), &palette, self.stop)
            .map_err(|fail| {
                use ad_motion::pose::Error::*;
                match fail {
                    InvalidPose => kernel_error(),
                    Cancelled if index == 0 => author::failure(ad_geometry::Failure::Cancelled),
                    _ if index == 0 => kernel_error(),
                    _ => error(format!("Frame {} · {fail:?}", index - 1)),
                }
            })?;
        }
        Ok(review)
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
    let index = reference.query_index();
    let mut walk = kernel::Backtrack::new(current.positions.len());
    loop {
        ad_geometry::check(stop).map_err(author::failure)?;
        match walk
            .advance(&index, base, &current.positions, gap, candidate)
            .ok_or_else(kernel_error)?
        {
            kernel::Stage::Continue => continue,
            kernel::Stage::Restored => return Ok((guard.initial(), guard.initial())),
            kernel::Stage::CheckPairs => {
                let count = guard
                    .mark_positions(candidate, &mut walk.rejected, stop)
                    .map_err(author::failure)?;
                if walk.rejected.iter().all(|&v| v == 0) {
                    return Ok((guard.initial(), count));
                }
            }
        }
    }
}
fn validate_inputs(profile: &Profile, clip: &Clip, mesh: &Mesh) -> Result<()> {
    if profile.hash != clip.profile_hash || clip.samples.frames() == 0 || mesh.skin.bones == 0 {
        return Err(error("Use a weighted garment with its own captured clip."));
    }
    Ok(())
}

fn context<'a>(
    graph: Option<&topology::Compact>,
    profile: &'a Profile,
    clip: &'a Clip,
    mesh: &Mesh,
    layout: &ad_project::edit::Layout,
    stop: &'a AtomicBool,
) -> Result<Context<'a>> {
    let mut fixed = if let Some(graph) = graph {
        graph.rigid_mask(&mesh.skin).map_err(|_| kernel_error())?
    } else {
        // Weight edits cannot change single-influence rows. This already
        // protects all rigid islands, without building any adjacency.
        let parents = ad_domain::kernel::seams::sculpt(&mesh.faces, &mesh.positions)
            .map_err(|_| kernel_error())?;
        let mut fixed = topology::reweight_mask(&parents, &mesh.skin, &layout.movement)
            .map_err(|_| kernel_error())?;
        for &(i, _, _) in &layout.weight_locks {
            if let Some(fixed) = fixed.get_mut(i) {
                *fixed = true;
            }
        }
        for &(i, j) in &layout.lining {
            for v in [i, j] {
                if let Some(fixed) = fixed.get_mut(v) {
                    *fixed = true;
                }
            }
        }
        fixed
    };
    for &id in layout.frozen.range(..fixed.len()) {
        fixed[id] = true;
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
    validate_inputs(profile, clip, mesh)?;
    ad_geometry::check(stop).map_err(author::failure)?;
    let mut ctx = context(None, profile, clip, mesh, layout, stop)?;
    let frames = clip.samples.frames();
    status(&format!("Finding moving contacts in {frames} frames"));
    let (mut plan, before, contacts) = {
        let first = ctx.scan(mesh)?;
        let plan = RefinePlan::start(&first, ctx.gap, true, (&mesh.faces, &mut ctx.fixed))
            .ok_or_else(kernel_error)?;
        match plan.pass() {
            Some(Pass::Weights) => (),
            Some(Pass::Done) => {
                return Err(error(
                    "No crossing faces to reweight. Check the fit and try another clip.",
                ));
            }
            _ => return Err(kernel_error()),
        }
        (plan, first.score, first.contacts)
    };
    status("Testing nearby bone weights on the moving garment");
    let mut trial = mesh.clone();
    let changed = patch::rebalance(
        &ctx,
        (&mesh.skin.influences, &mut trial),
        &contacts,
        before.peak_frame(),
    )?;
    drop(contacts);
    if changed == 0 {
        return Err(error(
            "No safe local weight adjustment found. Try Reduce clipping or paint the affected area.",
        ));
    }
    status(&format!("Verifying weights across {frames} frames"));
    let verified = ctx.scan(&trial)?;
    let decision = plan
        .review(&verified, &[], &mut [], (&mesh.faces, &mut ctx.fixed))
        .ok_or_else(kernel_error)?;
    let after = verified.score;
    drop(verified);
    if decision != Decision::Accept {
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

// Keep the narrow adjacency until a nonempty smoothing pass actually needs it.
struct Smoothing {
    graph: Option<topology::Compact>,
    system: Option<Solver>,
}

impl Smoothing {
    fn solver(&mut self) -> Result<&mut Solver> {
        if let Some(graph) = self.graph.take() {
            self.system = Solver::from_compact(graph);
        }
        self.system.as_mut().ok_or_else(kernel_error)
    }
}

impl Context<'_> {
    fn smooth(
        &self,
        trial: &Mesh,
        smoothing: &mut Smoothing,
        reference: &ad_geometry::Surface<'_>,
        review: &mut Review,
        plan: &RefinePlan,
    ) -> Result<Option<Vec<DVec3>>> {
        use kernel::Projection::*;
        let index = reference.query_index();
        let mut candidate = Vec::new();
        let mut at = 0;
        loop {
            if at != 0 {
                ad_geometry::check(self.stop).map_err(author::failure)?;
            }
            match review
                .project(
                    &index,
                    plan,
                    &trial.positions,
                    &self.fixed,
                    &mut candidate,
                    &mut at,
                )
                .ok_or_else(kernel_error)?
            {
                Idle => return Ok(None),
                Relax => {
                    candidate = resize::relax_with_solver(
                        trial,
                        smoothing.solver()?,
                        &review.offsets,
                        &self.fixed,
                        self.stop,
                    )
                    .map_err(author::failure)?;
                }
                Slide => candidate = trial.positions.clone(),
                Continue => (),
                Complete => return Ok(Some(candidate)),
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
    validate_inputs(profile, clip, mesh)?;
    ad_geometry::check(stop).map_err(author::failure)?;
    let graph = topology::compact(&mesh.positions, &mesh.faces).map_err(|_| kernel_error())?;
    let mut ctx = context(Some(&graph), profile, clip, mesh, layout, stop)?;
    let frames = clip.samples.frames();
    status(&format!("Checking skin and fabric across {frames} frames"));
    let first = ctx.scan(mesh)?;
    let mut plan = RefinePlan::start(&first, ctx.gap, false, (&mesh.faces, &mut ctx.fixed))
        .ok_or_else(kernel_error)?;
    if plan.pass() == Some(Pass::Done) {
        return Err(error(format!(
            "No body crossings or measured penetration in {frames} frames. The garment is unchanged."
        )));
    }
    let reference = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let initial = first.score;
    let mut review = first;
    let mut trial = mesh.clone();
    let mut self_pairs = (0, 0);
    let mut reason = "No eligible sample needs a correction.".to_owned();

    let mut smoothing = Smoothing {
        graph: Some(graph),
        system: None,
    };
    let mut smaller = None;
    loop {
        let score = review.score;
        let pass = plan.pass().ok_or_else(kernel_error)?;
        let mut candidate = match pass {
            Pass::Done => break,
            Pass::Weights => return Err(kernel_error()),
            Pass::Smaller => smaller.take().ok_or_else(kernel_error)?,
            Pass::Local => {
                status(&format!(
                    "Adjusting local fit · pass {} of 2",
                    plan.steps() + 1
                ));
                patch::search(&ctx, &trial, &reference, &review.contacts, &review.offsets)?
            }
            Pass::Smooth | Pass::Slide => {
                status("Checking a smoother fit across the clip");
                let Some(points) =
                    ctx.smooth(&trial, &mut smoothing, &reference, &mut review, &plan)?
                else {
                    break;
                };
                points
            }
        };
        let local = matches!(pass, Pass::Local | Pass::Smaller);
        let counts = if pass == Pass::Local && candidate == trial.positions {
            None
        } else {
            let pairs = backtrack(&reference, mesh, &trial, &mut candidate, ctx.gap, stop)?;
            (candidate != trial.positions).then_some(pairs)
        };
        let Some((before, after)) = counts else {
            if plan
                .review(&review, &[], &mut [], (&mesh.faces, &mut ctx.fixed))
                .ok_or_else(kernel_error)?
                == Decision::Blocked
            {
                reason = "All remaining edits would fold or intersect fabric, or reduce clearance."
                    .into();
            }
            continue;
        };
        std::mem::swap(&mut trial.positions, &mut candidate);
        if pass == Pass::Smaller {
            status("Verifying a smaller correction across the clip");
        } else {
            status(&format!("Verifying edits across {frames} frames"));
        }
        let result = ctx.scan(&trial)?;
        let decision = plan
            .review(
                &result,
                &candidate,
                &mut trial.positions,
                (&mesh.faces, &mut ctx.fixed),
            )
            .ok_or_else(kernel_error)?;
        if decision == Decision::Accept {
            if plan.steps() == 1 {
                self_pairs.0 = before;
            }
            self_pairs.1 = after;
            review = result;
            continue;
        }
        // Only a fully accepted scan may replace the previous points.
        // A reduced proposal reuses the candidate, including the guard.
        std::mem::swap(&mut trial.positions, &mut candidate);
        if decision == Decision::Reduce {
            smaller = Some(candidate);
            continue;
        }
        if !local {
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
        }
    }
    let steps = plan.steps();
    drop(smoothing);
    let score = review.score;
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
    ad_geometry::check(stop).map_err(author::failure)?;
    mesh.positions = trial.positions;
    Ok(format!(
        "{} · Body contacts in {} → {} of {frames} frames · {:.2} → {:.2} mm peak depth\nSelected garment · LBS only · accepted passes {steps}\nCrossing pairs {} to {}\nClip self-pairs {} to {}\nPeak depth {:.3} to {:.3} mm\nUnknown samples {} to {}\nPeak edge stretch {:.2}× to {:.2}×\nBind crossings {} to {}\nBind self-intersections {} to {}\nLargest edit {:.2} mm. Check other clips and UE.",
        clip.id.0,
        initial.affected,
        score.affected,
        initial.depth,
        score.depth,
        initial.crossings,
        score.crossings,
        initial.cloth_pairs,
        score.cloth_pairs,
        initial.depth,
        score.depth,
        initial.unknown,
        score.unknown,
        initial.stretch,
        score.stretch,
        initial.bind_crossings,
        score.bind_crossings,
        self_pairs.0,
        self_pairs.1,
        peak * 1000.
    ))
}

pub fn cli(file: &Path, out: &Path, weights: bool) -> Result<()> {
    let flag = if weights {
        "--adapt-weights"
    } else {
        "--refine-motion"
    };
    let usage = || error(format!("Expected {flag} <saved project> <new directory>"));
    if out.try_exists()? {
        return Err(usage());
    }
    let mut scene = Scene::open(file)?;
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
    let result = ad_project::storage::Directory::create(out)?.save(&data, false)?;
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
        let retry = |peaks: [f64; 3]| {
            let mut reduced = candidate.to_vec();
            let first = Review {
                contacts: vec![1],
                score: Score {
                    affected: 1,
                    crossings: 2,
                    depth: 2.,
                    ..Score::default()
                },
                ..Review::default()
            };
            let result = Review {
                score: Score {
                    crossings: 1,
                    depth: 2.1,
                    ..first.score
                },
                peak_deficit: peaks.into(),
                ..Review::default()
            };
            let mut plan = RefinePlan::start(&first, 0.003, false, (&[], &mut [])).unwrap();
            (plan
                .review(&result, &start, &mut reduced, (&[], &mut []))
                .unwrap()
                == Decision::Reduce)
                .then_some(reduced)
        };
        assert_eq!(
            retry([0.005, 0.0052, 0.0035]),
            Some(vec![candidate[0], start[1], candidate[2]])
        );
        assert_eq!(retry([0.005; 3]), None);
        assert_eq!(retry([0.0052; 3]), None);
    }

    #[test]
    fn constrained_slide_opens_motion_gap_and_keeps_reference_clearance() {
        use ad_domain::{Face, Skin, VertexId};
        let body = Mesh {
            positions: vec![DVec3::new(0., -1., -1.), DVec3::new(0., 1., -1.), DVec3::Z],
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                ad_domain::Corner {
                    normal: glam::Vec3::X,
                    tangent: glam::Vec3::Y,
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4]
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
        let surface = ad_geometry::Surface::build(&body, &AtomicBool::new(false)).unwrap();
        let project = |contact: MotionContact, delta: DVec3, gap: f64| {
            let mut out = [DVec3::ZERO];
            let mut review = Review {
                score: Score {
                    affected: 1,
                    crossings: 4,
                    ..Score::default()
                },
                constraints: vec![contact],
                offsets: vec![delta],
                peak_deficit: vec![contact.deficit],
                ..Review::default()
            };
            let mut plan = RefinePlan::start(&review, gap, false, (&[], &mut [])).unwrap();
            for _ in 0..3 {
                review.score.crossings -= 1;
                assert_eq!(
                    plan.review(&review, &[DVec3::ZERO], &mut out, (&[], &mut [])),
                    Some(Decision::Accept)
                );
            }
            assert_eq!(plan.pass(), Some(Pass::Slide));
            let mut at = 0;
            let mut advance = |points: &mut [DVec3]| {
                review.project(
                    &surface.query_index(),
                    &plan,
                    &[DVec3::ZERO],
                    &[false],
                    points,
                    &mut at,
                )
            };
            assert_eq!(advance(&mut []), Some(kernel::Projection::Slide));
            assert_eq!(advance(&mut out), Some(kernel::Projection::Complete));
            out[0]
        };
        let contact = MotionContact {
            gradient: DVec3::new(-0.6, 0.8, 0.),
            deficit: 0.001,
        };
        let delta = project(contact, -DVec3::X * 0.002, 0.0004);
        assert!((delta.x - 0.0004).abs() < 1e-12);
        assert!((delta.dot(contact.gradient) - contact.deficit).abs() < 1e-12);
        let squeezed = MotionContact {
            gradient: -DVec3::X,
            deficit: 0.004,
        };
        assert_eq!(project(squeezed, -DVec3::X * 0.001, 0.), DVec3::ZERO);
        let almost = MotionContact {
            gradient: DVec3::new(-1., 0.01, 0.),
            ..squeezed
        };
        let slide = project(almost, -DVec3::X * 0.001, 0.);
        assert!((slide.y - 0.0025).abs() < 1e-12);
    }

    #[test]
    fn blended_gradient_predicts_change_in_a_posed_gap() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        let clip = ad_interchange::load_clip(&root.join("hinge.json"), &profile)?;
        let pose = clip.samples.frame(30).unwrap();
        let mut mesh = profile.body;
        let index = (0..mesh.positions.len())
            .find(|&i| mesh.skin.at(ad_domain::VertexId(i as u32)).unwrap().len() > 1)
            .unwrap();
        let gap = DVec3::new(0.001, -0.003, 0.002);
        let mut rows = [ad_domain::kernel::contour::Plane(
            index,
            gap.normalize(),
            gap.length(),
        )];
        bind_gradients(&mesh, &profile.rig.palette(pose).unwrap(), &mut rows)?;
        let gradient = rows[0].1;
        let before = mesh.deform(&profile.rig, pose).unwrap()[index];
        let displacement = DVec3::new(0.003, 0.001, -0.002);
        mesh.positions[index] += displacement;
        let after = mesh.deform(&profile.rig, pose).unwrap()[index];
        let measured = (after - before).dot(gap.normalize());
        assert!((gradient.dot(displacement) - measured).abs() < 1e-12);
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
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let mut invalid = original.clone();
        invalid.skin.bones = 0;
        invalid.faces[0].vertices[0] = ad_domain::VertexId(u32::MAX);
        let ready = AtomicBool::new(false);
        let failure =
            propose(&p, &clip, &mut invalid, &g.history.current, &ready, &|_| {}).unwrap_err();
        assert_eq!(
            failure.detail,
            "Use a weighted garment with its own captured clip."
        );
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
        let protected = context(None, &p, &clip, &editable, &layout, ctx.stop)?;
        assert!(protected.fixed[..5].iter().all(|&fixed| fixed));
        assert!(protected.fixed[5..].contains(&false));
        let full = ctx.scan(&original)?;
        let serial = ctx.scan_range(&original, 0..clip.samples.frames() + 1)?;
        assert_eq!(full.score.crossings, serial.score.crossings);
        assert_eq!(full.score.affected, serial.score.affected);
        assert_eq!(full.score.cloth_pairs, serial.score.cloth_pairs);
        assert_eq!(full.contacts, serial.contacts);
        assert_eq!(full.score.peak_frame(), serial.score.peak_frame());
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
