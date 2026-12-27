//! Pull cloth toward the body through a trilinear displacement field.
//! Samples on disconnected trim, UV seams and adjacent panels share the field.
//! Distances are in metres. The field never changes topology or skin weights.
use super::{AtomicBool, Profile, Result, author};
use ad_domain::Mesh;
use ad_domain::kernel::contour::{self as kernel, Clearance, Sample};
use ad_domain::kernel::shape;
use ad_domain::kernel::spans::Spans;
use ad_geometry::{
    Surface,
    contact::{Scanner, SelfGuard},
};
use glam::DVec3;
pub(super) mod panel;
pub(super) mod relief;
pub(super) mod strain;

pub(crate) struct Target<'a> {
    pub cut: Option<super::pattern::Cut>,
    pub torso: Option<&'a [bool]>,
    pub locked: &'a [bool],
    pub gap: f64,
    pub pull: f64,
}

fn field_error(e: ad_domain::kernel::seams::Error) -> ad_interchange::Error {
    use ad_domain::kernel::seams::Error;
    match e {
        Error::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        Error::Invalid => contour_error(),
    }
}

fn contour_error() -> ad_interchange::Error {
    super::invalid("Cannot evaluate garment contour.")
}

pub(super) fn stencil(
    points: &[DVec3],
    scale: f64,
    indices: &mut kernel::Nodes,
    stop: &AtomicBool,
) -> Result<Vec<ad_domain::kernel::panel::Stencil>> {
    indices.stencils(points, scale, stop).map_err(field_error)
}

// Read the immutable body tree concurrently. Apply constraints in input
// order so the result is identical regardless of core count.
#[cfg(test)]
pub(super) fn sample_into<T: Send>(
    out: &mut [T],
    stop: &AtomicBool,
    at: impl Fn(usize) -> T + Sync,
) -> Result<()> {
    sample_batches(out, stop, |offset, slice| {
        for (i, dst) in slice.iter_mut().enumerate() {
            *dst = at(offset + i);
        }
        Ok(())
    })
}

pub(super) fn sample_batches<T: Send>(
    out: &mut [T],
    stop: &AtomicBool,
    apply: impl Fn(usize, &mut [T]) -> Result<()> + Sync,
) -> Result<()> {
    sample_pages::<128, _>(out, stop, "Body sampling failed.", apply)
}

// Layer pressure pages already contain 128 probes, whereas body and field
// sampling write individual positions. Check cancellation once per page in
// both paths. Split on the element count as before to preserve each offset.
pub(super) fn sample_pages<const WIDTH: usize, T: Send>(
    out: &mut [T],
    stop: &AtomicBool,
    failure: &'static str,
    apply: impl Fn(usize, &mut [T]) -> Result<()> + Sync,
) -> Result<()> {
    const { assert!(WIDTH != 0 && WIDTH <= usize::MAX / 16) }
    let fill = |offset: usize, slice: &mut [T]| -> Result<()> {
        for (i, batch) in slice.chunks_mut(WIDTH).enumerate() {
            ad_geometry::check(stop).map_err(author::failure)?;
            apply(offset + i * WIDTH, batch)?;
        }
        Ok(())
    };
    let cores = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    if out.len() < 16 * WIDTH || cores == 1 {
        return fill(0, out);
    }
    let stride = out.len().div_ceil(cores);
    std::thread::scope(|scope| {
        let mut jobs = vec![];
        for (i, slice) in out.chunks_mut(stride).enumerate() {
            let fill = &fill;
            jobs.push(
                std::thread::Builder::new().spawn_scoped(scope, move || fill(i * stride, slice))?,
            );
        }
        for job in jobs {
            job.join().map_err(|_| super::invalid(failure))??;
        }
        Ok(())
    })
}

/// Slide a solved shape over the body. Rotating or scaling the raw sleeves
/// before registration can put the inner wall on the opposite side of the
/// arm, at which point nearest-surface attraction folds the cuff in half.
pub(crate) fn reposition(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    placement: &ad_project::edit::Placement,
    stop: &AtomicBool,
) -> Result<()> {
    if *placement == ad_project::edit::Placement::default() {
        return Ok(());
    }
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    Slide::new(&skin, points, stop)?.apply(&skin, mesh, points, placement, stop)
}

/// Change the clearance of an accepted garment before applying its placement.
/// Smooth the relative offset over nearby panels, leaving loose ends alone.
/// Rebuild from the accepted mesh for every preview, never from a previous drag.
pub(crate) fn change_clearance(
    profile: &Profile,
    points: &mut [DVec3],
    delta: f64,
    stop: &AtomicBool,
) -> Result<()> {
    if delta.abs() < 1e-9 {
        return Ok(());
    }
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let slide = Slide::new(&skin, points, stop)?;
    slide.clearance(points, delta, stop)
}

/// Surface samples and interpolation weights belong to the untransformed
/// registration. Reuse them for every release, including Undo and Redo.
struct Slide {
    grid: kernel::Lattice,
    anchors: Vec<Clearance>,
}

pub(crate) struct PlacementBasis {
    skin: ad_geometry::StaticSurface<Profile>,
    slide: Slide,
}
impl PlacementBasis {
    pub(crate) fn prepare(
        profile: std::sync::Arc<Profile>,
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Self> {
        let skin = ad_geometry::StaticSurface::build(profile, |p| &p.body, stop)
            .map_err(author::failure)?;
        let slide = Slide::new(&skin.view(), points, stop)?;
        Ok(Self { skin, slide })
    }

    pub(crate) fn clearance(
        &self,
        points: &mut [DVec3],
        delta: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        self.slide.clearance(points, delta, stop)
    }

    pub(crate) fn apply(
        &self,
        mesh: &Mesh,
        points: &mut [DVec3],
        placement: &ad_project::edit::Placement,
        stop: &AtomicBool,
    ) -> Result<()> {
        self.slide
            .apply(&self.skin.view(), mesh, points, placement, stop)
    }
}

fn slide_grid(points: &[DVec3], scale: f64, stop: &AtomicBool) -> Result<(Vec<Sample>, usize)> {
    let mut nodes = kernel::Nodes::new(points.len());
    let mut grid = kernel::Lattice::default();
    grid.sample::<false>(points, scale, &[], None, &mut nodes, stop)
        .map_err(field_error)?;
    Ok((grid.samples, nodes.len()))
}

/// Keep a single rest shape for the entire clip. Sampled poses supply
/// half-space constraints for that shape, never per-frame corrections.
pub(crate) fn protect_motion(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    clip: &ad_interchange::Clip,
    stop: &AtomicBool,
) -> Result<()> {
    let frames = clip.samples.frames();
    if profile.hash != clip.profile_hash
        || frames == 0
        || mesh.skin.bones == 0
        || mesh.positions.len() != points.len()
    {
        return Err(super::invalid(
            "Choose a clip for this body and a weighted garment.",
        ));
    }
    let mut skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let (samples, node_count) = slide_grid(points, 0.023, stop)?;
    let mut field = vec![DVec3::ZERO; node_count];
    let mut posed = vec![DVec3::ZERO; points.len()];
    let mut hits = vec![ad_domain::kernel::nearest::SurfaceHit::default(); points.len()];
    let mut protection = kernel::Protection::new(&samples, &mesh.positions, node_count);
    let mut collect = |protection: &mut kernel::Protection,
                       skin: &Surface,
                       pose: Option<(&[DVec3], &[glam::DMat4])>|
     -> Result<()> {
        let index = skin.query_index();
        let positions = pose.map_or(&*points, |(p, _)| p);
        sample_batches(&mut hits, stop, |first, out| {
            index
                .query(&positions[first..first + out.len()], true, out)
                .then_some(())
                .ok_or_else(contour_error)
        })?;
        protection
            .collect(&profile.body, points, &mesh.skin, pose, &hits)
            .map_err(|error| match error {
                kernel::PlaneError::Contour => contour_error(),
                kernel::PlaneError::Gradient => crate::refine::kernel_error(),
            })?;
        Ok(())
    };
    let frames = kernel::poses(&clip.samples, 13).ok_or_else(contour_error)?;
    let missing = || super::invalid("Missing pose data for the adjusted fit.");
    for frame in frames {
        ad_geometry::check(stop).map_err(author::failure)?;
        let pose = clip.samples.frame(frame).ok_or_else(missing)?;
        let (palette, [body, _]) = profile
            .body
            .sample_frame(&profile.rig, pose, None)
            .ok_or_else(missing)?;
        skin.set_pose(body, stop).map_err(author::failure)?;
        if !kernel::Protection::pose(mesh, points, &palette, &mut posed) {
            return Err(missing());
        }
        collect(&mut protection, &skin, Some((&posed, &palette)))?;
    }
    if protection.is_empty() {
        return Ok(());
    }
    skin.set_pose(profile.body.positions.clone(), stop)
        .map_err(author::failure)?;
    collect(&mut protection, &skin, None)?;
    protection
        .apply(&mut field, points, stop)
        .map_err(field_error)?;
    field.fill(DVec3::ZERO);
    let spans = guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
    clear_faces(mesh, points, &skin, spans, stop, Bounds::Free)
}

impl Slide {
    fn clearance(&self, points: &mut [DVec3], delta: f64, stop: &AtomicBool) -> Result<()> {
        if points.len() != self.anchors.len() {
            return Err(super::invalid("Clearance does not match the garment."));
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut field = vec![DVec3::ZERO; self.grid.weights.len()];
        self.grid
            .advance(&self.anchors, delta, None, &mut [], &mut field, points)
            .ok_or_else(contour_error)?;
        ad_geometry::check(stop).map_err(author::failure)
    }

    fn new(skin: &Surface, points: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        let mut grid = kernel::Lattice::default();
        grid.sample::<true>(
            points,
            0.023,
            &[],
            None,
            &mut kernel::Nodes::new(points.len()),
            stop,
        )
        .map_err(field_error)?;
        let mut anchors = vec![Clearance::default(); points.len()];
        let index = skin.query_index();
        sample_batches(&mut anchors, stop, |first, rows| {
            kernel::targets(&index, points, first, &[], rows, &mut []).ok_or_else(contour_error)
        })?;
        Ok(Self { grid, anchors })
    }

    fn apply(
        &self,
        skin: &Surface,
        mesh: &Mesh,
        points: &mut [DVec3],
        placement: &ad_project::edit::Placement,
        stop: &AtomicBool,
    ) -> Result<()> {
        ad_geometry::check(stop).map_err(author::failure)?;
        let Self { grid, anchors } = self;
        if points.len() != anchors.len() || points.len() != mesh.positions.len() {
            return Err(super::invalid("Placement does not match the garment."));
        }
        if *placement == ad_project::edit::Placement::default() {
            return Ok(());
        }
        let mut field = vec![DVec3::ZERO; grid.weights.len()];
        let mut steps = vec![kernel::SlideStep::default(); points.len()];
        let global = placement.record();
        let index = skin.query_index();
        let mut remaining = 0;
        loop {
            let edit = Some((&global, remaining));
            remaining = grid
                .advance(anchors, 0., edit, &mut steps, &mut field, points)
                .ok_or_else(contour_error)?;
            if remaining == 0 {
                break;
            }
            sample_batches(&mut steps, stop, |first, out| {
                kernel::targets(&index, points, first, anchors, &mut [], out)
                    .ok_or_else(contour_error)
            })?;
        }
        let spans = guard_spans(mesh, points, skin, &grid.samples, &mut field, stop)?;
        clear_faces(mesh, points, skin, spans, stop, Bounds::Free)
    }
}

/// Same topology and same ordered skeleton. Move the fitted surface without
/// re-sampling skin weights across armholes, separate trim or the user's pins.
pub(super) fn resize(
    pair: ad_domain::kernel::wardrobe_refit::Matched<'_>,
    base: &Surface,
    target: &Profile,
    mesh: &mut Mesh,
    source: &Mesh,
    stop: &AtomicBool,
) -> Result<()> {
    let (mut points, locked) =
        ad_geometry::resize::resize_contour(base, &target.body, mesh, stop, pair)
            .map_err(author::failure)?;
    conform(
        target,
        mesh,
        &mut points,
        Target {
            cut: None,
            torso: None,
            locked: &locked,
            gap: 0.003,
            pull: 0.,
        },
        stop,
    )?;
    mesh.positions = points;
    let crossings = Surface::build(&target.body, stop)
        .and_then(|surface| surface.crossed_faces(mesh, stop))
        .map_err(author::failure)?
        .len();
    if crossings > 0 {
        return Err(super::invalid(format!(
            "{crossings} faces still intersect the new body. Use the original mesh to adjust the fit. Your wardrobe is unchanged."
        )));
    }
    ad_import::refresh_basis(source, mesh)?;
    ad_interchange::validate_mesh(mesh)?;
    Ok(())
}

pub(crate) fn conform(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    target: Target<'_>,
    stop: &AtomicBool,
) -> Result<()> {
    let body = &profile.body;
    let preserve = target.cut == Some(super::pattern::Cut::Placed);
    let plan = kernel::plan(
        &body.positions,
        target.gap,
        target.pull,
        preserve,
        target.cut == Some(super::pattern::Cut::Upper),
        target.torso.is_some(),
    )
    .ok_or_else(|| super::invalid("Select a body with a valid height."))?;
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    let torso = target
        .torso
        .map(|mask| {
            Surface::filtered(body, stop, |f| {
                f.vertices.iter().all(|v| mask[v.0 as usize])
            })
        })
        .transpose()
        .map_err(author::failure)?;
    let start = points.to_vec();
    let (samples, mut field) = plan
        .solve(
            skin.query_index(),
            torso.as_ref().map(Surface::query_index),
            target.locked,
            points,
            stop,
        )
        .map_err(field_error)?;
    if samples.is_empty() {
        return Ok(());
    }
    if preserve {
        let mut placed = points.to_vec();
        field.fill(DVec3::ZERO);
        let spans = guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
        let bounds = Bounds::Placed(&start, &mut placed);
        return clear_faces(mesh, points, &skin, spans, stop, bounds);
    }
    if target.cut == Some(super::pattern::Cut::Sleeves) && target.locked.is_empty() {
        regularize_sleeves(plan.center, plan.height, mesh, points, stop)?;
        ease_sleeves(profile, points, plan.height, target.gap, stop)?;
    }
    field.fill(DVec3::ZERO);
    let spans = guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
    if target.cut == Some(super::pattern::Cut::Legs) && target.locked.is_empty() {
        knee_allowance(profile, &skin, points, stop)?;
    }
    if target.torso.is_none() && target.locked.is_empty() {
        return clear_faces(mesh, points, &skin, spans, stop, Bounds::Free);
    }
    // A masked repair may not fall back to a full-body pass. Release
    // its sparse lookup before allocating the self-contact workspace.
    let fallback = target.locked.is_empty().then_some(spans);
    let full = points.to_vec();
    match repair(body, mesh, &start, &full, points, &target, stop) {
        Ok(true) => return Ok(()),
        // Dense trim can exhaust the self-contact budget. Fall back to the
        // full body pass only for initial fitting. A masked edit must keep
        // its lock and rollback guarantees. Acceptance reports the limit.
        Ok(_) => {}
        Err(ad_geometry::Failure::PairLimit) if fallback.is_some() => {}
        Err(e) => return Err(author::failure(e)),
    }
    let Some(spans) = fallback else { return Ok(()) };
    points.clone_from_slice(&full);
    clear_faces(mesh, points, &skin, spans, stop, Bounds::Free)
}

// Map a small neighbourhood of the source cloth with one affine transform.
// The same grid supports both sides of a seam and every UV island. A new
// cross section at the elbow should not crease an otherwise straight sleeve.
fn regularize_sleeves(
    center: f64,
    h: f64,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<(f64, f64)> {
    shape::regularize(&mesh.positions, points, &mesh.faces, center, h, stop).map_err(field_error)
}

fn pivot(profile: &Profile, name: &str) -> Option<DVec3> {
    profile
        .rig
        .0
        .iter()
        .find(|bone| bone.name.eq_ignore_ascii_case(name))
        .map(|bone| bone.bind.w_axis.truncate())
}

pub(super) fn ease_sleeves(
    profile: &Profile,
    points: &mut [DVec3],
    height: f64,
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let [Some(a), Some(b)] = ["upperarm_l", "upperarm_r"].map(|name| pivot(profile, name)) else {
        return Ok(());
    };
    shape::allowance(&Default::default(), &[a, b], height, gap, points, stop).map_err(field_error)
}

fn knee_allowance(
    profile: &Profile,
    skin: &Surface,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let [Some(a), Some(b), Some(hip)] =
        ["calf_l", "calf_r", "thigh_l"].map(|name| pivot(profile, name))
    else {
        return Ok(());
    };
    shape::allowance(&skin.query_index(), &[a, b, hip], 0., 0., points, stop).map_err(field_error)
}

// Long edges can cut through a convex body even if both endpoints are clear.
fn guard_spans<'a>(
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &'a Surface,
    samples: &'a [Sample],
    field: &'a mut [DVec3],
    stop: &AtomicBool,
) -> Result<Spans<'a>> {
    let mut spans =
        Spans::new(samples, points.len(), skin.query_index(), field).ok_or_else(contour_error)?;
    let mut hits = vec![];
    for batch in mesh.faces.chunks(32768).chain([&[][..]]) {
        spans
            .project(batch, &mut hits, points, stop)
            .map_err(field_error)?;
        if !hits.is_empty() {
            sample_batches(&mut hits, stop, |offset, rows| {
                spans.probe(points, offset, rows).ok_or_else(contour_error)
            })?;
        }
    }
    Ok(spans)
}

// A field large enough for a torso can move both sides of a shoe
// seam or two adjacent fingers together. Resolve residual contacts
// on a finer grid, accepting only bounded improvements to the fit.
pub(crate) fn refine_accessory(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    scale: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let initial = skin
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?;
    if initial.is_empty() {
        return Ok(());
    }
    let (samples, node_count) = slide_grid(points, scale, stop)?;
    let mut field = vec![DVec3::ZERO; node_count];
    let spans = Spans::new(&samples, points.len(), skin.query_index(), &mut field)
        .ok_or_else(contour_error)?;
    let mut trial = points.to_vec();
    let bounds = Bounds::Accessory(points, scale, initial);
    clear_faces(mesh, &mut trial, &skin, spans, stop, bounds)
}

enum Bounds<'a> {
    Free,
    Placed(&'a [DVec3], &'a mut [DVec3]),
    Accessory(&'a mut [DVec3], f64, Vec<ad_domain::FaceId>),
}

// A long triangle may span a shoulder or knee even with clear endpoints.
// Refine only intersecting triangles with a denser barycentric stencil.
fn clear_faces(
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface,
    mut spans: Spans<'_>,
    stop: &AtomicBool,
    bounds: Bounds<'_>,
) -> Result<()> {
    let scan = |p: &[DVec3]| {
        skin.crossed_faces_at(mesh, p, stop)
            .map_err(author::failure)
    };
    let (start, anchor, pitch, mut faces) = match bounds {
        Bounds::Free => (&[][..], &mut [][..], 0., scan(points)?),
        Bounds::Placed(start, anchor) => (start, anchor, 0., scan(points)?),
        Bounds::Accessory(anchor, pitch, first) => (&[][..], anchor, pitch, first),
    };
    let running = || !stop.load(std::sync::atomic::Ordering::Relaxed);
    while !spans
        .clear(
            points,
            (&mesh.faces, &faces),
            (start, anchor, pitch),
            running,
        )
        .map_err(field_error)?
    {
        drop(faces);
        faces = scan(points)?;
    }
    Ok(())
}

pub(super) fn seam_parents(source: &[DVec3], stop: &AtomicBool) -> Result<Vec<usize>> {
    ad_domain::kernel::seams::index(source, &[], stop)
        .map_err(|why| author::failure(ad_geometry::Failure::from(why)))
}

// A virtual cut below the armpits separates sleeves from the trunk
// even when all three are sewn together at the shoulders. Keep UV
// duplicates in the same component without welding the source mesh.
pub(super) fn panels_below(
    mesh: &Mesh,
    points: &[DVec3],
    depth: f64,
    stop: &AtomicBool,
) -> Result<Vec<usize>> {
    panels_at(mesh, &mesh.positions, points, depth, stop)
}

// Join seams in the oriented source frame. Normalization can round two
// nearby source positions to the same point or change a signed zero.
pub(super) fn panels_at(
    mesh: &Mesh,
    source: &[DVec3],
    points: &[DVec3],
    depth: f64,
    stop: &AtomicBool,
) -> Result<Vec<usize>> {
    ad_domain::kernel::openings::panels(source, points, &mesh.faces, depth, stop)
        .map_err(|why| author::failure(ad_geometry::Failure::from(why)))
}

pub(crate) fn preserve_trim(
    mesh: &Mesh,
    positions: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<bool> {
    guard_trim(mesh, positions, None, stop)
}

// For a partial refit, allow old folds to open but keep the surrounding
// fabric fixed. Full trim preservation also keeps contacts that went away.
pub(super) fn guard_trim(
    mesh: &Mesh,
    positions: &mut [DVec3],
    fixed: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<bool> {
    Ok(checked_trim(mesh, positions, fixed, stop)?.is_some())
}

pub(crate) fn checked_trim<'a>(
    mesh: &'a Mesh,
    positions: &mut [DVec3],
    fixed: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<Option<SelfGuard<'a>>> {
    let mut guard = SelfGuard::new(mesh, stop).map_err(author::failure)?;
    let seam = seam_parents(&mesh.positions, stop)?;
    let checked = guard
        .fit_patches(positions, None, fixed, seam, stop)
        .map_err(author::failure)?;
    Ok(checked.then_some(guard))
}

fn repair(
    body: &Mesh,
    mesh: &Mesh,
    source: &[DVec3],
    full: &[DVec3],
    points: &mut [DVec3],
    target: &Target,
    stop: &AtomicBool,
) -> std::result::Result<bool, ad_geometry::Failure> {
    let mut work = mesh.clone();
    work.positions.clone_from_slice(source);
    let mut guard = SelfGuard::new(&work, stop)?;
    let mut scanner = Scanner::new(body, &work, target.gap, stop)?;
    let shared = ad_domain::kernel::seams::index(source, &[], stop)?;
    let mut plan = kernel::Repair::default();
    let mut best = Vec::new();
    loop {
        guard.fit_patches(
            points,
            best.is_empty().then_some(full),
            Some(target.locked),
            shared.clone(),
            stop,
        )?;
        let result = scanner.measure_reference(points.to_vec(), stop)?;
        let counts = (result.crossings, result.cloth_pairs, guard.initial());
        loop {
            use kernel::Request;
            match plan
                .advance(source, full, counts, &mut best, points, stop)
                .ok_or(ad_geometry::Failure::InvalidInput)?
            {
                Request::Cancelled => return Err(ad_geometry::Failure::Cancelled),
                Request::Reference => {
                    let original = scanner.measure_reference(source.to_vec(), stop)?;
                    plan.reference(original.crossings);
                    best.try_reserve_exact(source.len())
                        .map_err(|_| ad_geometry::Failure::NoConvergence)?;
                    best.extend_from_slice(source);
                }
                Request::Fit => break,
                Request::Finished(clear) => return Ok(clear),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Face, Skin, VertexId};
    use glam::{Vec2, Vec3};
    pub(super) fn panel(points: &[[f64; 3]], faces: &[[u32; 3]]) -> Mesh {
        Mesh {
            positions: points.iter().copied().map(DVec3::from_array).collect(),
            faces: faces
                .iter()
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .collect(),
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4]
                };
                faces.len() * 3
            ],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; points.len() + 1],
                influences: vec![],
            },
        }
    }
    #[test]
    fn lattice_batches_keep_node_order_and_short_locks() -> Result<()> {
        let p = DVec3::new(-0.25, 0.6, 0.75);
        let points = vec![p; 2049];
        let mut locked = vec![true; 1025];
        locked[255] = false;
        locked[1023] = false;
        let mut grid = kernel::Lattice::default();
        let mut nodes = kernel::Nodes::new(points.len());
        grid.sample::<true>(
            &points,
            1.,
            &locked,
            Some((0., 1.)),
            &mut nodes,
            &AtomicBool::new(false),
        )
        .map_err(field_error)?;
        let samples = grid.samples;
        assert_eq!(nodes.len(), 8);
        assert_eq!(samples.len(), 1026);
        for (sample, expected) in samples
            .iter()
            .zip([255, 1023].into_iter().chain(1025..2049))
        {
            assert_eq!(sample.index, expected);
            assert_eq!(sample.nodes.map(|node| node.0), [0, 1, 2, 3, 4, 5, 6, 7]);
        }
        Ok(())
    }

    #[test]
    fn cancellation_discards_pending_fold_unions_before_moving_points() {
        let mesh = panel(
            &[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            &[[0, 1, 2], [1, 2, 3]],
        );
        let mut points = mesh.positions.clone();
        let stop = AtomicBool::new(true);
        assert!(slide_grid(&points, 0.023, &stop).is_err());
        assert!(panels_below(&mesh, &points, 0., &stop).is_err());
        let target = points.iter().map(|p| *p + DVec3::Z).collect::<Vec<_>>();
        let result = shape::fit_patches(
            &mesh,
            &mut points,
            Some(&target),
            Some(&[]),
            vec![0, 1, 2, 3],
            &[],
            |_, visit| {
                let hit = ad_domain::kernel::intersections::SelfHit {
                    first: ad_domain::FaceId(0),
                    second: ad_domain::FaceId(1),
                    coplanar: 0,
                };
                visit(&[hit; 1024]);
                visit(&[hit]);
                Err(ad_geometry::Failure::Cancelled)
            },
        );
        assert!(matches!(result, Err(ad_geometry::Failure::Cancelled)));
        assert_eq!(points, mesh.positions);
    }
    #[test]
    fn sample_distinct_poses_instead_of_repeating_walk_phases() {
        use glam::DMat4;
        let mut s = ad_domain::Samples {
            bones: 2,
            rate_num: 30,
            rate_den: 1,
            globals: Vec::new(),
        };
        assert!(kernel::poses(&s, 13).unwrap().is_empty());
        for i in 0..7 {
            let root = DMat4::from_translation(DVec3::Z * i as f64);
            let arm = DMat4::from_rotation_x(if i == 4 { 1. } else { 0. });
            s.globals.extend([root, root * arm]);
        }
        assert_eq!(kernel::poses(&s, 13).unwrap(), [0, 4]);
        s.globals[13] *= DMat4::from_translation(DVec3::X);
        assert_eq!(kernel::poses(&s, 2).unwrap(), [0, 6]);
        assert_eq!(kernel::poses(&s, 13).unwrap(), [0, 6, 4]);
    }

    #[test]
    fn motion_clearance_corrects_one_static_shape_and_requires_matching_clip() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data");
        let p = ad_interchange::load_profile(&root.join("profile.json"))?;
        let mut clip = ad_interchange::load_clip(&root.join("hinge.json"), &p)?;
        let stop = AtomicBool::new(false);
        let mesh = &p.body;
        // A weighted copy of the cylinder moved a millimetre inside itself.
        let moved: Vec<_> = mesh
            .positions
            .iter()
            .map(|&v| v * DVec3::new(0.995, 1., 0.995))
            .collect();
        let mut points = moved.clone();
        protect_motion(&p, mesh, &mut points, &clip, &stop)?;
        let radial = |points: &[DVec3]| points.iter().map(|v| v.x.hypot(v.z)).sum::<f64>();
        assert!(radial(&points) > radial(&moved));
        let mut same = moved.clone();
        protect_motion(&p, mesh, &mut same, &clip, &stop)?;
        assert_eq!(points, same);
        assert!(protect_motion(&p, mesh, &mut same, &clip, &AtomicBool::new(true)).is_err());
        clip.profile_hash.push('x');
        assert!(protect_motion(&p, mesh, &mut same, &clip, &stop).is_err());
        assert_eq!(points, same);
        Ok(())
    }

    #[test]
    fn layer_pages_preserve_offsets_and_check_for_cancel_after_one_full_page() -> Result<()> {
        for size in [0, 15, 16, 97] {
            let mut rows = vec![usize::MAX; size];
            sample_pages::<1, _>(
                &mut rows,
                &AtomicBool::new(false),
                "Layer sampling failed.",
                |offset, page| {
                    assert_eq!(page.len(), 1);
                    page[0] = offset;
                    Ok(())
                },
            )?;
            assert!(rows.into_iter().eq(0..size));
        }
        let stop = AtomicBool::new(false);
        let mut rows = [0; 3];
        let result = sample_pages::<1, _>(&mut rows, &stop, "Layer sampling failed.", |_, page| {
            page[0] = 1;
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(rows, [1, 0, 0]);
        Ok(())
    }

    #[test]
    fn sampling_is_ordered_and_cancellable_across_uneven_chunks() -> Result<()> {
        for n in [19, 8237] {
            let mut out = vec![0; n];
            sample_into(&mut out, &AtomicBool::new(false), |i| i * 17)?;
            assert!(out.iter().enumerate().all(|(i, &v)| v == i * 17));
            assert!(sample_into(&mut out, &AtomicBool::new(true), |_| 0).is_err());
        }
        Ok(())
    }

    #[test]
    #[ignore = "Requires a saved wardrobe with fitted pieces"]
    fn measure_placement() -> Result<()> {
        use super::super::{Placement, Wardrobe, invalid};
        let path = std::path::PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let w = Wardrobe::open(&path)?;
        let stop = AtomicBool::new(false);
        let profile = w.profile.as_ref().unwrap();
        let body = ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
        for p in &w.pieces {
            let garment = p.scene.garment().unwrap();
            let original = garment.positions.clone();
            let mut shifted = garment.clone();
            let start = std::time::Instant::now();
            let basis = PlacementBasis::prepare(profile.clone(), &original, &stop)?;
            println!("Prepare placement once: {:?}", start.elapsed());
            for y in [4., 12., 24., 38., 4.] {
                shifted.positions.clone_from(&original);
                let instant = std::time::Instant::now();
                reposition(
                    profile,
                    &p.edit().draft.mesh,
                    &mut shifted.positions,
                    &Placement {
                        translation_mm: [0., y, 0.],
                        ..Default::default()
                    },
                    &stop,
                )?;
                let time = instant.elapsed();
                let mut cached = original.clone();
                let instant = std::time::Instant::now();
                basis.apply(
                    &p.edit().draft.mesh,
                    &mut cached,
                    &Placement {
                        translation_mm: [0., y, 0.],
                        ..Default::default()
                    },
                    &stop,
                )?;
                let warm = instant.elapsed();
                assert_eq!(
                    cached, shifted.positions,
                    "cached placement drifted at {y} mm"
                );
                let cross = body
                    .crossed_faces(&shifted, &stop)
                    .map_err(author::failure)?
                    .len();
                println!(
                    "Move {} points {y} mm: {time:?} -> {warm:?} cached, {cross} crossing faces",
                    original.len()
                );
                assert_ne!(shifted.positions, original);
                assert!(shifted.positions.iter().all(|v| v.is_finite()));
            }
        }
        Ok(())
    }

    #[test]
    fn sleeve_registration_relaxes_abrupt_sections_but_preserves_even_sleeves() -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions.clear();
        mesh.faces.clear();
        for row in 0..64 {
            for col in 0..24 {
                let id = mesh.positions.len() as u32;
                mesh.positions.push(DVec3::new(
                    0.31 + col as f64 * 0.004,
                    1.0 + row as f64 * 0.004,
                    0.,
                ));
                if row > 0 && col > 0 {
                    for f in [[id - 25, id - 24, id], [id - 25, id, id - 1]] {
                        mesh.faces.push(ad_domain::Face {
                            vertices: f.map(ad_domain::VertexId),
                            slot: 0,
                        });
                    }
                }
            }
        }
        let mut even = mesh.positions.clone();
        regularize_sleeves(0., 1.7, &mesh, &mut even, &stop)?;
        assert_eq!(even, mesh.positions);
        let mut bumpy = even;
        for (i, p) in bumpy.iter_mut().enumerate() {
            if i / 24 % 8 == 4 {
                p.z += 0.012;
            }
        }
        let (before, after) = regularize_sleeves(0., 1.7, &mesh, &mut bumpy, &stop)?;
        assert!(before > 1.6);
        assert!(after < 1.2);
        let (committed, _) = regularize_sleeves(0., 1.7, &mesh, &mut bumpy, &stop)?;
        assert_eq!(committed, after);
        assert!(bumpy.iter().all(|v| v.z.abs() < 0.006));
        Ok(())
    }
    #[test]
    fn adjacent_trim_keeps_translation_and_respects_locked_points() {
        let start = [DVec3::X, DVec3::Y, DVec3::ZERO, DVec3::ZERO];
        let goal = start.map(|p| p + DVec3::Z * 0.02);
        let mut work = start;
        let mesh = panel(&start.map(|p| p.to_array()), &[[0, 1, 2], [1, 2, 3]]);
        let apply = |points: &mut [DVec3], fixed: &[bool]| {
            let mut first = true;
            shape::fit_patches(
                &mesh,
                points,
                Some(&goal),
                Some(fixed),
                vec![0; 4],
                &[],
                |_, visit| {
                    if first {
                        visit(&[ad_domain::kernel::intersections::SelfHit {
                            first: ad_domain::FaceId(0),
                            second: ad_domain::FaceId(1),
                            coplanar: 0,
                        }]);
                        first = false;
                    }
                    Ok::<_, ()>(())
                },
            )
            .unwrap()
        };
        assert_eq!(apply(&mut work, &[]), Some(true));
        assert_eq!(work, goal);
        assert_eq!(apply(&mut work, &[false, true, false, false]), Some(true));
        assert_eq!(work, start);
    }
}
