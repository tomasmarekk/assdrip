//! Pull cloth toward the body through a trilinear displacement field.
//! Samples on disconnected trim, UV seams and adjacent panels share the field.
//! Distances are in metres. The field never changes topology or skin weights.
use super::{AtomicBool, Profile, Result, author};
use ad_domain::Mesh;
use ad_geometry::{
    Surface,
    contact::{Scanner, SelfGuard},
};
use glam::{DMat3, DVec3};
use std::collections::HashMap;
pub(super) mod panel;
pub(super) mod relief;
pub(super) mod strain;

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

pub(crate) struct Target<'a> {
    pub cut: Option<super::pattern::Cut>,
    pub torso: Option<&'a [bool]>,
    pub locked: &'a [bool],
    pub gap: f64,
    pub pull: f64,
}

struct Sample {
    index: usize,
    strength: f64,
    nodes: [(usize, f64); 8],
}
impl Sample {
    fn delta(&self, field: &[DVec3]) -> DVec3 {
        self.nodes.iter().map(|&(i, w)| field[i] * w).sum()
    }
    fn distribute(&self, field: &mut [DVec3], push: DVec3) {
        for &(i, w) in &self.nodes {
            field[i] += push * w;
        }
    }
}

pub(super) fn stencil(
    p: DVec3,
    scale: f64,
    indices: &mut HashMap<glam::I64Vec3, usize>,
) -> [(usize, f64); 8] {
    let pos = p / scale;
    let lo = pos.floor();
    let f = pos - lo;
    std::array::from_fn(|i| {
        let offset = glam::IVec3::new(i as i32 & 1, (i as i32 >> 1) & 1, (i as i32 >> 2) & 1);
        let key = lo.as_ivec3().as_i64vec3() + offset.as_i64vec3();
        let n = indices.len();
        let node = *indices.entry(key).or_insert(n);
        let w = DVec3::ONE - (offset.as_dvec3() - f).abs();
        (node, w.x * w.y * w.z)
    })
}

// Read the immutable body tree concurrently. Apply constraints in input
// order so the result is identical regardless of core count.
pub(super) fn sample_into<T: Send>(
    out: &mut [T],
    stop: &AtomicBool,
    at: impl Fn(usize) -> T + Sync,
) -> Result<()> {
    let fill = |offset: usize, slice: &mut [T]| -> Result<()> {
        for (i, dst) in slice.iter_mut().enumerate() {
            if i % 128 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            *dst = at(offset + i);
        }
        Ok(())
    };
    let cores = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    if out.len() < 2048 || cores == 1 {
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
            job.join()
                .map_err(|_| super::invalid("Body sampling failed."))??;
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
    samples: Vec<Sample>,
    weights: Vec<f64>,
    anchors: Vec<(f64, DVec3)>,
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

fn slide_grid(points: &[DVec3], stop: &AtomicBool) -> Result<(Vec<Sample>, usize)> {
    let mut nodes = HashMap::new();
    let mut samples = Vec::with_capacity(points.len());
    for (index, &p) in points.iter().enumerate() {
        if index % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        samples.push(Sample {
            index,
            strength: 1.,
            nodes: stencil(p, 0.023, &mut nodes),
        });
    }
    Ok((samples, nodes.len()))
}

/// Choose distinct poses, so repeated steps in a looping clip don't
/// consume the entire sample budget. Score joint offsets relative to the
/// root to ignore travel across the floor.
fn sample_poses(samples: &ad_domain::Samples, limit: usize) -> Vec<usize> {
    let count = samples.frames();
    let candidates = count.min(256);
    let at = |i| i * (count - 1) / (candidates - 1).max(1);
    let mut distances = vec![f64::INFINITY; candidates];
    let mut selected = Vec::new();
    let mut next = 0;
    for _ in 0..limit.min(candidates) {
        let frame = at(next);
        selected.push(frame);
        let reference = samples.frame(frame).unwrap();
        let mut largest = 0.;
        for (i, min) in distances.iter_mut().enumerate() {
            let pose = samples.frame(at(i)).unwrap();
            let root = pose[0].w_axis - reference[0].w_axis;
            let dist = pose
                .iter()
                .zip(reference)
                .map(|(a, b)| {
                    // Include twists about a joint even when the joint centre stays put.
                    let axes = (a.x_axis - b.x_axis).length_squared()
                        + (a.y_axis - b.y_axis).length_squared()
                        + (a.z_axis - b.z_axis).length_squared();
                    (a.w_axis - b.w_axis - root).length_squared() + 0.05_f64.powi(2) * axes
                })
                .sum::<f64>();
            *min = min.min(dist);
            if *min > largest {
                largest = *min;
                next = i;
            }
        }
        if largest < 1e-10 {
            break;
        }
    }
    selected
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
    let (samples, node_count) = slide_grid(points, stop)?;
    let mut field = vec![DVec3::ZERO; node_count];
    let mut candidate = mesh.clone();
    candidate.positions.clone_from_slice(points);
    let mut contacts = vec![None; points.len()];
    let mut constraints = Vec::new();
    let mut hold = vec![0.0f64; node_count];
    let frames = sample_poses(&clip.samples, 13);
    let missing = || super::invalid("Missing pose data for the adjusted fit.");
    for frame in frames {
        ad_geometry::check(stop).map_err(author::failure)?;
        let pose = clip.samples.frame(frame).ok_or_else(missing)?;
        let body = profile
            .body
            .deform(&profile.rig, pose)
            .ok_or_else(missing)?;
        skin.set_pose(body, stop).map_err(author::failure)?;
        let posed = candidate.deform(&profile.rig, pose).ok_or_else(missing)?;
        sample_into(&mut contacts, stop, |i| {
            let hit = skin.nearest(posed[i]);
            let gap = hit.gap(posed[i])?;
            if !(-0.02..0.040).contains(&gap) {
                return None;
            }
            let face = &profile.body.faces[hit.face.0 as usize];
            let [a, b, c] = ad_geometry::triangle(face, &profile.body.positions);
            let origin = a * hit.bary.x + b * hit.bary.y + c * hit.bary.z;
            let separation = points[i] - origin;
            Some((hit.normal, 0.004 - gap, separation))
        })?;
        for (i, &contact) in contacts.iter().enumerate() {
            if let Some((normal, need, separation)) = contact {
                // Don't pull a loose panel toward the back of a passing
                // hand. Retain the previous drape near those contacts.
                if separation.length_squared() > 0.100f64.powi(2) {
                    let amount = smooth((need + 0.036) / 0.030);
                    for &(node, w) in &samples[i].nodes {
                        hold[node] = hold[node].max(amount * smooth(w / 0.025));
                    }
                } else if need > 0. {
                    // Taper a long gesture at tight bends before projecting
                    // the remaining clearance onto the shared field.
                    let travel = points[i].distance(mesh.positions[i]);
                    let soften = smooth((need - 0.003) / 0.006) * smooth((travel - 0.004) / 0.010);
                    for &(node, w) in &samples[i].nodes {
                        hold[node] = hold[node].max(0.95 * soften * smooth(w / 0.09));
                    }
                    let gradient =
                        crate::refine::bind_gradient(mesh, &profile.rig, pose, i, normal)?;
                    constraints.push((i, gradient, need));
                }
            }
        }
    }
    if constraints.is_empty() && hold.iter().all(|&h| h == 0.) {
        return Ok(());
    }
    skin.set_pose(profile.body.positions.clone(), stop)
        .map_err(author::failure)?;
    let mut contacts = vec![None; points.len()];
    sample_into(&mut contacts, stop, |i| {
        let hit = skin.nearest(points[i]);
        let gap = hit.gap(points[i])?;
        (gap < 0.014).then_some((hit.normal, (0.004 - gap).min(0.003)))
    })?;
    constraints.extend(
        contacts
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.map(|(n, d)| (i, n, d))),
    );
    for _ in 0..4 {
        ad_geometry::check(stop).map_err(author::failure)?;
        for &(i, normal, need) in &constraints {
            let s = &samples[i];
            let lift = need - s.delta(&field).dot(normal);
            if lift > 0. {
                let norm =
                    normal.length_squared() * s.nodes.iter().map(|(_, w)| w * w).sum::<f64>();
                s.distribute(&mut field, normal * (0.55 * lift / norm.max(0.01)));
            }
        }
    }
    for (i, s) in samples.iter().enumerate() {
        let limit = (points[i].distance(mesh.positions[i]) * 2.5).min(0.010);
        let keep = s.nodes.iter().map(|&(j, w)| hold[j] * w).sum();
        points[i] =
            (points[i] + s.delta(&field).clamp_length_max(limit)).lerp(mesh.positions[i], keep);
    }
    field.fill(DVec3::ZERO);
    guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
    clear_faces(mesh, points, &skin, &samples, &mut field, stop)
}

impl Slide {
    fn clearance(&self, points: &mut [DVec3], delta: f64, stop: &AtomicBool) -> Result<()> {
        if points.len() != self.anchors.len() {
            return Err(super::invalid("Clearance does not match the garment."));
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut field = vec![DVec3::ZERO; self.weights.len()];
        for (sample, &(distance, normal)) in self.samples.iter().zip(&self.anchors) {
            let amount = delta.max(-(distance - 0.0005).max(0.));
            let near = smooth((0.064 - distance) / 0.043);
            sample.distribute(&mut field, normal * (amount * near));
        }
        for (v, w) in field.iter_mut().zip(&self.weights) {
            *v /= w.max(1e-6);
        }
        for sample in &self.samples {
            points[sample.index] += sample.delta(&field);
        }
        ad_geometry::check(stop).map_err(author::failure)
    }

    fn new(skin: &Surface, points: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        let (samples, node_count) = slide_grid(points, stop)?;
        let mut weights = vec![0.; node_count];
        for s in &samples {
            for &(i, w) in &s.nodes {
                weights[i] += w;
            }
        }
        let mut anchors = vec![(0., DVec3::ZERO); points.len()];
        sample_into(&mut anchors, stop, |i| {
            let hit = skin.nearest(points[i]);
            (hit.distance, hit.normal)
        })?;
        Ok(Self {
            samples,
            weights,
            anchors,
        })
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
        let Self {
            samples,
            weights,
            anchors,
        } = self;
        if points.len() != anchors.len() || points.len() != mesh.positions.len() {
            return Err(super::invalid("Placement does not match the garment."));
        }
        if *placement == ad_project::edit::Placement::default() {
            return Ok(());
        }
        let mut field = vec![DVec3::ZERO; weights.len()];
        let matrix = placement.matrix(DVec3::ZERO);
        let mut deltas: Vec<DVec3> = points
            .iter()
            .map(|&p| matrix.transform_point3(p) - p)
            .collect();
        let max = deltas.iter().map(|d| d.length()).fold(0., f64::max);
        let steps = ((max / 0.009).ceil() as usize).clamp(1, 12);
        for delta in &mut deltas {
            *delta /= steps as f64;
        }
        let mut corrections = vec![DVec3::ZERO; points.len()];
        for _ in 0..steps {
            field.fill(DVec3::ZERO);
            sample_into(&mut corrections, stop, |i| {
                let (goal, normal) = anchors[i];
                let delta = deltas[i];
                let pull = smooth((0.064 - goal) / 0.043);
                let mut shift = delta;
                if pull > 0. {
                    let q = points[i] + delta;
                    let hit = skin.nearest(q);
                    let mut n = (q - hit.point).try_normalize().unwrap_or(hit.normal);
                    if n.dot(hit.normal) < 0. {
                        n = -n;
                    }
                    let around = smooth((normal.dot(n) - 0.25) / 0.65);
                    let needed = goal - n.dot(q - hit.point);
                    let lift = n * needed.clamp(-0.012, 0.014);
                    shift = delta.lerp((delta + lift) * around, pull);
                }
                shift - delta
            })?;
            for (s, &correction) in samples.iter().zip(&corrections) {
                s.distribute(&mut field, correction);
            }
            for (f, w) in field.iter_mut().zip(weights) {
                *f /= w.max(1e-6);
            }
            for s in samples {
                let i = s.index;
                points[i] += deltas[i] + s.delta(&field);
            }
        }
        field.fill(DVec3::ZERO);
        guard_spans(mesh, points, skin, samples, &mut field, stop)?;
        clear_faces(mesh, points, skin, samples, &mut field, stop)
    }
}

/// Same topology and same ordered skeleton. Move the fitted surface without
/// re-sampling skin weights across armholes, separate trim or the user's pins.
pub(super) fn resize(
    base: &Surface,
    target: &Profile,
    mesh: &mut Mesh,
    source: &Mesh,
    stop: &AtomicBool,
) -> Result<()> {
    let mapped =
        ad_geometry::resize::resize(base, &target.body, mesh, stop).map_err(author::failure)?;
    let mut points = mapped.points;
    let mut locked = vec![];
    if !mapped.rigid.is_empty() {
        locked.resize(points.len(), false);
        for (_, group) in mapped.rigid {
            for i in group {
                locked[i] = true;
            }
        }
    }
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
    let (floor, top) = body
        .positions
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p.y), b.max(p.y))
        });
    let height = top - floor;
    if height < 1e-8 || !height.is_finite() {
        return Err(super::invalid("Select a body with a valid height."));
    }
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
    let preserve = target.cut == Some(super::pattern::Cut::Placed);
    let scale = height
        * if preserve && target.pull < 0.5 {
            0.022
        } else {
            0.016
        };
    let start = points.to_vec();
    let mut indices = HashMap::new();
    let mut samples = Vec::new();
    for (index, &p) in points.iter().enumerate() {
        if index % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if target.locked.get(index) == Some(&true) {
            continue;
        }
        let strength = if torso.is_some() {
            let t = (p.y - floor) / height;
            if !(0.52..0.89).contains(&t) {
                continue;
            }
            smooth((t - 0.52) / 0.067)
        } else {
            1.
        };
        let nodes = stencil(p, scale, &mut indices);
        samples.push(Sample {
            index,
            strength,
            nodes,
        });
    }
    if samples.is_empty() {
        return Ok(());
    }
    let mut field = vec![DVec3::ZERO; indices.len()];
    let mut weights = vec![0.0f64; indices.len()];
    for s in &samples {
        for &(node, w) in &s.nodes {
            weights[node] += w;
        }
    }
    let mut constraints = Vec::with_capacity(samples.len());
    let desired = target
        .gap
        .max(if torso.is_some() { 0.0033 } else { 0.0045 });
    let passes = if torso.is_some() {
        5
    } else if target.cut == Some(super::pattern::Cut::Upper) {
        24
    } else {
        13
    };
    for pass in 0..passes {
        if pass > 0 && torso.is_none() && !preserve {
            indices.clear();
            // Re-sample the field in the current pose. Reusing the initial
            // stencil after a large move can fold a cuff onto itself.
            for (i, s) in samples.iter_mut().enumerate() {
                if i % 1024 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                s.nodes = stencil(points[s.index], scale, &mut indices);
            }
            field.resize(indices.len(), DVec3::ZERO);
            weights.resize(indices.len(), 0.);
            weights.fill(0.);
            for s in &samples {
                for &(node, w) in &s.nodes {
                    weights[node] += w;
                }
            }
        }
        constraints.clear();
        field.fill(DVec3::ZERO);
        for (i, s) in samples.iter().enumerate() {
            if i % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let p = points[s.index];
            let contact = skin.nearest(p);
            let hit = torso.as_ref().map_or(contact, |surface| surface.nearest(p));
            let outward = |h: ad_geometry::Hit| {
                let dir = (p - h.point).try_normalize().unwrap_or(h.normal);
                if h.gap(p).is_some_and(|d| d < 0.) {
                    (-dir, -h.distance)
                } else {
                    (dir, h.distance)
                }
            };
            let (n, d) = outward(contact);
            constraints.push((n, (desired - d).min(0.025)));
            let (dir, d) = outward(hit);
            // Keep distant free fabric (e.g. cuffs or decorative flaps) from
            // snapping onto an unrelated limb.
            let attraction = if torso.is_some() {
                1.
            } else {
                smooth((height * 0.085 - d) / (height * 0.04))
            };
            let amount = (d - desired).clamp(-0.005, 0.035);
            let pull = -dir * amount * s.strength * 0.52 * target.pull * attraction;
            s.distribute(&mut field, pull);
        }
        for (d, w) in field.iter_mut().zip(&weights) {
            *d /= w.max(0.001);
        }
        // Project clearance constraints onto the same nodes as the attraction.
        // A tight spot must carry its stitching and trim with it.
        for _ in 0..2 {
            for (s, &(dir, min)) in samples.iter().zip(&constraints) {
                let need = min - s.delta(&field).dot(dir);
                if need > 0. {
                    let correction =
                        dir * (need / s.nodes.iter().map(|&(_, w)| w * w).sum::<f64>());
                    s.distribute(&mut field, correction);
                }
            }
        }
        if torso.is_none() {
            let mut next = vec![DVec3::ZERO; field.len()];
            for _ in 0..3 {
                next.fill(DVec3::ZERO);
                for s in &samples {
                    let change = s.delta(&field);
                    s.distribute(&mut next, change);
                }
                for ((d, w), sum) in field.iter_mut().zip(&weights).zip(&next) {
                    *d = d.lerp(*sum / w.max(0.001), 0.80);
                }
            }
        }
        if torso.is_none() {
            for d in &mut field {
                *d = d.clamp_length_max(scale * 0.36);
            }
        }
        for s in &samples {
            points[s.index] += s.delta(&field) * s.strength;
        }
        if pass >= 12
            && field
                .iter()
                .all(|d| d.length_squared() < 0.0001_f64.powi(2))
        {
            break;
        }
    }
    if preserve {
        let placed = points.to_vec();
        field.fill(DVec3::ZERO);
        guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
        clear_faces(mesh, points, &skin, &samples, &mut field, stop)?;
        // Do not pull a capped opening apart trying to clear the body
        // inside it. Bound local change relative to the registered mesh.
        for (p, &prior) in points.iter_mut().zip(&placed) {
            *p = prior + (*p - prior).clamp_length_max(0.008);
        }
        for _ in 0..5 {
            for (i, f) in mesh.faces.iter().enumerate() {
                if i % 2048 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let tri = f.vertices.map(|v| v.0 as usize);
                for edge in 0..3 {
                    let a = tri[edge];
                    let b = tri[(edge + 1) % 3];
                    let change = (points[a] - start[a]) - (points[b] - start[b]);
                    let cap = start[a].distance(start[b]) * 0.55 + 0.0005;
                    if change.length_squared() > cap * cap {
                        let shift = (change - change.normalize() * cap) * 0.5;
                        points[a] -= shift;
                        points[b] += shift;
                    }
                }
            }
        }
        let limited = points.to_vec();
        // Clear shallow contacts reintroduced by the strain limiter. Do
        // not let an impossible correction spoil an otherwise usable fit.
        clear_faces(mesh, points, &skin, &samples, &mut field, stop)?;
        for (p, prev) in points.iter_mut().zip(limited) {
            *p = prev + (*p - prev).clamp_length_max(0.005);
        }
        return Ok(());
    }
    if target.cut == Some(super::pattern::Cut::Sleeves) && target.locked.is_empty() {
        let (lo, hi) = body
            .positions
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
                (a.min(p.x), b.max(p.x))
            });
        regularize_sleeves((lo + hi) * 0.5, height, mesh, points, stop)?;
        ease_sleeves(profile, points, height, target.gap, stop)?;
    }
    field.fill(DVec3::ZERO);
    guard_spans(mesh, points, &skin, &samples, &mut field, stop)?;
    if target.cut == Some(super::pattern::Cut::Legs) && target.locked.is_empty() {
        knee_allowance(profile, &skin, points, stop)?;
    }
    if target.torso.is_none() && target.locked.is_empty() {
        return clear_faces(mesh, points, &skin, &samples, &mut field, stop);
    }
    let full = points.to_vec();
    match repair(body, mesh, &start, points, &target, stop) {
        Ok(done) if done || !target.locked.is_empty() => return Ok(()),
        // Dense trim can exhaust the self-contact budget. Fall back to the
        // full body pass only for initial fitting. A masked edit must keep
        // its lock and rollback guarantees. Acceptance reports the limit.
        Ok(_) => {}
        Err(ad_geometry::Failure::PairLimit) if target.locked.is_empty() => {}
        Err(e) => return Err(author::failure(e)),
    }
    points.clone_from_slice(&full);
    clear_faces(mesh, points, &skin, &samples, &mut field, stop)
}

// Map a small neighbourhood of the source cloth with one affine transform.
// The same grid supports both sides of a seam and every UV island. A new
// cross section at the elbow should not crease an otherwise straight sleeve.
#[derive(Clone, Copy)]
struct Region {
    weight: f64,
    rest: DVec3,
    fit: DVec3,
    xx: DMat3,
    yx: DMat3,
}
impl Default for Region {
    fn default() -> Self {
        Self {
            weight: 0.,
            rest: DVec3::ZERO,
            fit: DVec3::ZERO,
            xx: DMat3::ZERO,
            yx: DMat3::ZERO,
        }
    }
}
fn outer(a: DVec3, b: DVec3) -> DMat3 {
    DMat3::from_cols(a * b.x, a * b.y, a * b.z)
}
fn regularize_sleeves(
    center: f64,
    h: f64,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let source = &mesh.positions;
    let (lo, hi) = source
        .iter()
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &p| {
            (a.min(p), b.max(p))
        });
    let scale = (hi.y - lo.y) * 0.092;
    if scale < 1e-10 {
        return Ok(());
    }
    let mut keys = HashMap::new();
    let mut samples = Vec::with_capacity(points.len());
    for (i, &p) in source.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        // A sleeve can be only a few millimetres from a pocket in the
        // source pose. Do not mix their local affine transforms.
        let detached = (points[i].x - center).abs() > h * 0.117;
        let group = if detached {
            DVec3::Y * scale * 32.
        } else {
            DVec3::ZERO
        };
        samples.push(stencil(p - lo + group, scale, &mut keys));
    }
    let mut regions = vec![Region::default(); keys.len()];
    for (i, s) in samples.iter().enumerate() {
        let x = (source[i] - lo) / scale;
        let y = points[i];
        for &(j, w) in s {
            let r = &mut regions[j];
            r.weight += w;
            r.rest += w * x;
            r.fit += w * y;
            r.xx += outer(w * x, x);
            r.yx += outer(w * y, x);
        }
    }
    for r in &mut regions {
        let mass = r.weight.max(1e-9);
        r.rest /= mass;
        r.fit /= mass;
        let gram = r.xx - outer(r.rest, r.rest) * mass;
        let cov = r.yx - outer(r.fit, r.rest) * mass;
        let ridge = mass * 0.002;
        r.yx = cov * (gram + DMat3::IDENTITY * ridge).inverse();
    }
    let mut candidate = points.to_vec();
    for (i, s) in samples.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let x = (source[i] - lo) / scale;
        let mut y = DVec3::ZERO;
        for &(j, w) in s {
            let r = &regions[j];
            y += w * (r.fit + r.yx * (x - r.rest));
        }
        let mix = smooth(((points[i].x - center).abs() / h - 0.114) / 0.042);
        candidate[i] = points[i].lerp(y, mix);
    }
    // An already even sleeve (often a low-poly jacket) may lose
    // clearance for no improvement in local stretch. Keep it unchanged.
    let before = sleeve_strain(mesh, points, center, h, stop)?;
    if before > 1.6 && sleeve_strain(mesh, &candidate, center, h, stop)? < before * 0.98 {
        points.copy_from_slice(&candidate);
    }
    Ok(())
}

fn sleeve_strain(
    mesh: &Mesh,
    points: &[DVec3],
    center: f64,
    h: f64,
    stop: &AtomicBool,
) -> Result<f64> {
    let mut stretch = Vec::new();
    let mut source = 0.;
    let mut target = 0.;
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let v = f.vertices.map(|id| id.0 as usize);
        for (a, b) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])] {
            if (points[a].x - center)
                .abs()
                .min((points[b].x - center).abs())
                < 0.126 * h
            {
                continue;
            }
            let dx = mesh.positions[a].distance(mesh.positions[b]);
            if dx <= 1e-10 {
                continue;
            }
            let dy = points[a].distance(points[b]);
            source += dx;
            target += dy;
            stretch.push(dy / dx);
        }
    }
    if stretch.is_empty() || target < 1e-10 {
        return Ok(1.);
    }
    let index = stretch.len() * 99 / 100;
    let (_, high, _) = stretch.select_nth_unstable_by(index, f64::total_cmp);
    Ok(*high * source / target)
}

// Leave room for the sleeve to fold when the arm closes on the torso.
// Lower the underarm seam in one continuous field across joined panels,
// with a slight expansion towards the chest and back. The two sides use
// their own shoulder pivots so the ease follows the wearer's proportions.
fn armhole_ease(point: DVec3, shoulder: DVec3, height: f64) -> DVec3 {
    let relative = (point - shoulder) / height;
    let u = (relative.x - shoulder.x.signum() * 0.007) / 0.055;
    let v = (relative.y + 0.066) / 0.092;
    let w = (relative.z + 0.007) / 0.078;
    let blend = (1. - u * u - v * v - w * w).max(0.).powi(2);
    let ease = DVec3::new(0., -0.019, 0.004 * (2.8 * w).clamp(-1., 1.));
    point + ease * (height * blend)
}

// When a shoulder rolls forward the rear seam stretches diagonally
// across the shoulder blade. Keep a little depth behind the fold even
// on a tight shirt, without adding volume to the chest or cuff.
fn rear_fold(point: DVec3, shoulder: DVec3, height: f64) -> DVec3 {
    let q = (point - shoulder) / height;
    let zone = DVec3::new(
        (q.x - shoulder.x.signum() * 0.007) / 0.042,
        (q.y + 0.072) / 0.069,
        (q.z + 0.010) / 0.056,
    );
    let smooth = |t: f64| {
        let v = t.clamp(0., 1.);
        v * v * (3. - 2. * v)
    };
    let envelope = smooth(1.6 * (1. - zone.length_squared()));
    let rear = smooth((0.019 - q.z) / 0.025);
    DVec3::new(0., -0.0045, -0.005) * (height * rear * envelope)
}

pub(super) fn ease_sleeves(
    profile: &Profile,
    points: &mut [DVec3],
    height: f64,
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let pivot = |name: &str| {
        profile
            .rig
            .0
            .iter()
            .find(|bone| bone.name.eq_ignore_ascii_case(name))
            .map(|bone| bone.bind.w_axis.truncate())
    };
    let (Some(a), Some(b)) = (pivot("upperarm_l"), pivot("upperarm_r")) else {
        return Ok(());
    };
    if height <= 0. || (a.x - b.x).abs() < 0.12 * height {
        return Ok(());
    }
    let center = DVec3::X * (0.5 * (a.x + b.x));
    for (i, p) in points.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let arm = if (p.x - a.x).abs() < (p.x - b.x).abs() {
            a
        } else {
            b
        };
        // A fitted shirt underneath another fitted sleeve only needs
        // a fraction of the full allowance for a relaxed armhole.
        let eased = center + armhole_ease(*p - center, arm - center, height);
        let fold = rear_fold(*p - center, arm - center, height);
        *p = p.lerp(eased, (gap / 0.016).clamp(0.2, 1.)) + fold;
    }
    Ok(())
}

// A long triangle spanning a bending knee cuts across the curved skin.
// Reserve a smooth allowance in front and a smaller one behind the joint.
// The reference pose, including its proportions, comes from the wearer.
fn knee_allowance(
    profile: &Profile,
    skin: &Surface,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let joint = |name: &str| {
        profile
            .rig
            .0
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(name))
            .map(|b| b.bind.w_axis.truncate())
    };
    let (Some(left), Some(right), Some(hip)) = (joint("calf_l"), joint("calf_r"), joint("thigh_l"))
    else {
        return Ok(());
    };
    let span = (hip.y - left.y).abs();
    if span < 0.01 {
        return Ok(());
    }
    for (i, p) in points.iter_mut().enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let knee = if p.distance_squared(left) < p.distance_squared(right) {
            left
        } else {
            right
        };
        let dy = (p.y - knee.y - 0.09 * span) / (0.35 * span);
        if dy.abs() >= 1. {
            continue;
        }
        let hit = skin.nearest(*p);
        if hit.normal.dot(*p - hit.point) <= 0. {
            continue;
        }
        let taper = smooth((span * 0.12 - hit.distance) / (span * 0.06));
        let front = ((hit.normal.z + 0.1) * 1.6).clamp(0., 1.);
        let extra = span * 0.024 * (1. - dy * dy).powi(2) * (0.35 + 0.65 * front) * taper;
        *p += (*p - hit.point).try_normalize().unwrap_or(hit.normal) * extra;
    }
    Ok(())
}

// Long edges can cut through a convex body even if both endpoints are clear.
fn guard_spans(
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface,
    samples: &[Sample],
    displacements: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut selected = vec![None; points.len()];
    for sample in samples {
        selected[sample.index] = Some(sample);
    }
    const WEIGHTS: [[f64; 3]; 4] = [[0.5, 0.5, 0.], [0., 0.5, 0.5], [0.5, 0., 0.5], [1. / 3.; 3]];
    let mut selected_faces = vec![];
    let mut hits = vec![];
    for batch in mesh.faces.chunks(32768) {
        ad_geometry::check(stop).map_err(author::failure)?;
        selected_faces.clear();
        for tri in batch {
            let [a, b, c] = tri.vertices.map(|v| v.0 as usize);
            let (Some(sa), Some(sb), Some(sc)) = (selected[a], selected[b], selected[c]) else {
                continue;
            };
            let coords = [points[a], points[b], points[c]];
            if (0..3).any(|i| coords[i].distance(coords[(i + 1) % 3]) >= 0.014) {
                selected_faces.push([sa, sb, sc]);
            }
        }
        hits.resize(selected_faces.len(), [(DVec3::ZERO, DVec3::ZERO); 4]);
        sample_into(&mut hits, stop, |i| {
            let [a, b, c] = selected_faces[i].map(|s| points[s.index]);
            WEIGHTS.map(|[wa, wb, wc]| {
                let center = a * wa + b * wb + c * wc;
                let hit = skin.nearest(center);
                (center - hit.point, hit.normal)
            })
        })?;
        for (face, samples) in selected_faces.iter().zip(&hits) {
            for (weights, &(offset, n)) in WEIGHTS.into_iter().zip(samples) {
                let mut delta = DVec3::ZERO;
                let mut norm = 0.;
                for (s, k) in face.iter().zip(weights) {
                    for &(node, w) in &s.nodes {
                        delta += displacements[node] * (k * w);
                        norm += (k * w).powi(2);
                    }
                }
                let need = 0.0016 - (offset + delta).dot(n);
                if need > 0. && need < 0.015 {
                    for (s, k) in face.iter().zip(weights) {
                        s.distribute(displacements, n * (need * k / norm));
                    }
                }
            }
        }
    }
    for s in samples {
        points[s.index] += s.delta(displacements)
    }
    Ok(())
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
    let count = |p: &[DVec3]| {
        skin.crossed_faces_at(mesh, p, stop)
            .map(|v| v.len())
            .map_err(author::failure)
    };
    let initial = count(points)?;
    if initial == 0 {
        return Ok(());
    }
    let mut indices = HashMap::new();
    let mut samples = Vec::with_capacity(points.len());
    for (index, &p) in points.iter().enumerate() {
        if index % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        samples.push(Sample {
            index,
            strength: 1.,
            nodes: stencil(p, scale, &mut indices),
        });
    }
    let mut field = vec![DVec3::ZERO; indices.len()];
    let mut candidate = points.to_vec();
    clear_faces(mesh, &mut candidate, &skin, &samples, &mut field, stop)?;
    for (p, &prior) in candidate.iter_mut().zip(points.iter()) {
        *p = prior + (*p - prior).clamp_length_max(scale * 0.68);
    }
    if count(&candidate)? < initial {
        points.copy_from_slice(&candidate);
    }
    Ok(())
}

// A long triangle may span a shoulder or knee even with clear endpoints.
// Refine only intersecting triangles with a denser barycentric stencil.
fn clear_faces(
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface,
    samples: &[Sample],
    field: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    // Only the crossed triangles are needed here. Reuse the body BVH.
    // The full contact scan still runs when the user accepts a fit.
    let mut lookup = vec![None; points.len()];
    for sample in samples {
        lookup[sample.index] = Some(sample);
    }
    let mut best = usize::MAX;
    let mut accepted = points.to_vec();
    for step in 0..=4 {
        let faces = skin
            .crossed_faces_at(mesh, points, stop)
            .map_err(author::failure)?;
        if faces.is_empty() {
            return Ok(());
        }
        if faces.len() < best {
            best = faces.len();
            accepted.clone_from_slice(points);
        }
        if step == 4 {
            break;
        }
        field.fill(DVec3::ZERO);
        for (n, face) in faces.iter().enumerate() {
            if n % 128 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = mesh.faces[face.0 as usize].vertices.map(|i| i.0 as usize);
            let [Some(sa), Some(sb), Some(sc)] = [lookup[a], lookup[b], lookup[c]] else {
                continue;
            };
            let mut worst = 0.;
            let mut shift = DVec3::ZERO;
            let mut weights = [0.; 3];
            for i in 0..=6 {
                for j in 0..=6 - i {
                    let w = [i, j, 6 - i - j].map(|n| f64::from(n) / 6.);
                    let center = points[a] * w[0] + points[b] * w[1] + points[c] * w[2];
                    let hit = skin.nearest(center);
                    let gap = (center - hit.point).dot(hit.normal);
                    let need = 0.002
                        - gap
                        - (sa.delta(field) * w[0]
                            + sb.delta(field) * w[1]
                            + sc.delta(field) * w[2])
                            .dot(hit.normal);
                    if need > worst {
                        worst = need;
                        shift = hit.normal * need.min(0.012);
                        weights = w;
                    }
                }
            }
            if worst > 0. {
                let mut norm = 0.;
                for (s, k) in [sa, sb, sc].iter().zip(weights) {
                    for &(_, w) in &s.nodes {
                        norm += (k * w).powi(2);
                    }
                }
                for (s, k) in [sa, sb, sc].iter().zip(weights) {
                    s.distribute(field, shift * (k / norm));
                }
            }
        }
        for s in samples {
            points[s.index] += s.delta(field).clamp_length_max(0.018);
        }
    }
    points.clone_from_slice(&accepted);
    Ok(())
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

// Restore one common affine deformation on either side of an accidental
// fold. A tiny regularizer keeps the solve stable on almost planar patches.
fn patch(
    ids: &[usize],
    source: &[DVec3],
    desired: &[DVec3],
    points: &mut [DVec3],
    locked: &[bool],
) {
    if ids.iter().any(|&i| locked.get(i) == Some(&true)) {
        for &i in ids {
            points[i] = source[i];
        }
        return;
    }
    let center = ids.iter().map(|&i| source[i]).sum::<DVec3>() / ids.len() as f64;
    let shift = ids.iter().map(|&i| desired[i] - source[i]).sum::<DVec3>() / ids.len() as f64;
    let mut xx = DMat3::IDENTITY * 1e-6;
    let mut yx = DMat3::ZERO;
    for &i in ids {
        let x = source[i] - center;
        let y = desired[i] - source[i] - shift;
        xx += DMat3::from_cols(x * x.x, x * x.y, x * x.z);
        yx += DMat3::from_cols(y * x.x, y * x.y, y * x.z);
    }
    let transform = yx * xx.inverse();
    for &i in ids {
        points[i] = source[i] + shift + transform * (source[i] - center);
    }
}

pub(super) fn seam_parents(source: &[DVec3]) -> Vec<usize> {
    let key = |p: DVec3| p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() });
    let mut duplicates = HashMap::<_, usize>::new();
    let mut shared = (0..source.len()).collect::<Vec<_>>();
    for (i, p) in source.iter().enumerate() {
        shared[i] = *duplicates.entry(key(*p)).or_insert(i);
    }
    shared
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
    let mut parent = seam_parents(&mesh.positions);
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|id| id.0 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if points[u].y.max(points[v].y) > -depth {
                continue;
            }
            let x = root(&mut parent, u);
            let y = root(&mut parent, v);
            parent[x.max(y)] = x.min(y);
        }
    }
    for i in 0..parent.len() {
        parent[i] = root(&mut parent, i);
    }
    Ok(parent)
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
    let desired = positions.to_vec();
    let mut guard = SelfGuard::new(mesh, stop).map_err(author::failure)?;
    let checked = fit_patches(
        mesh,
        &mesh.positions,
        &desired,
        positions,
        fixed.unwrap_or_default(),
        &seam_parents(&mesh.positions),
        |points, visit| {
            if fixed.is_some() {
                guard.visit_new_pairs(points, stop, visit)
            } else {
                guard.visit_changed_pairs(points, stop, visit)
            }
        },
    )
    .map_err(author::failure)?;
    Ok(checked.then_some(guard))
}

fn fit_patches(
    mesh: &Mesh,
    source: &[DVec3],
    desired: &[DVec3],
    points: &mut [DVec3],
    locked: &[bool],
    shared: &[usize],
    mut inspect: impl FnMut(
        &[DVec3],
        &mut dyn FnMut(ad_domain::FaceId, ad_domain::FaceId),
    ) -> std::result::Result<usize, ad_geometry::Failure>,
) -> std::result::Result<bool, ad_geometry::Failure> {
    let mut parent = shared.to_vec();
    for _ in 0..12 {
        let mut collision = false;
        inspect(points, &mut |a, b| {
            collision = true;
            let mut ids = mesh.faces[a.0 as usize]
                .vertices
                .into_iter()
                .chain(mesh.faces[b.0 as usize].vertices);
            let r = root(&mut parent, ids.next().unwrap().0 as usize);
            for id in ids {
                let node = root(&mut parent, id.0 as usize);
                parent[node] = r;
            }
        })?;
        if !collision {
            return Ok(true);
        }
        let mut groups = HashMap::<usize, Vec<usize>>::new();
        for i in 0..points.len() {
            let r = root(&mut parent, i);
            if r != i {
                groups.entry(r).or_insert_with(|| vec![r]).push(i);
            }
        }
        for ids in groups.values() {
            patch(ids, source, desired, points, locked);
        }
    }
    Ok(false)
}

fn repair(
    body: &Mesh,
    mesh: &Mesh,
    source: &[DVec3],
    points: &mut [DVec3],
    target: &Target,
    stop: &AtomicBool,
) -> std::result::Result<bool, ad_geometry::Failure> {
    let mut work = mesh.clone();
    work.positions.clone_from_slice(source);
    let mut guard = SelfGuard::new(&work, stop)?;
    let mut scanner = Scanner::new(body, &work, target.gap, stop)?;
    let shared = seam_parents(source);
    let mut best = None;
    let full = points.to_vec();
    for factor in [1., 0.88, 0.7] {
        for ((p, &a), &b) in points.iter_mut().zip(source).zip(&full) {
            *p = if factor == 1. || a == b {
                b
            } else {
                a + (b - a) * factor
            };
        }
        let desired = points.to_vec();
        fit_patches(
            mesh,
            source,
            &desired,
            points,
            target.locked,
            &shared,
            |points, visit| guard.visit_new_pairs(points, stop, visit),
        )?;
        let result = scanner.measure(body.positions.clone(), points.to_vec(), stop)?;
        let score = (
            result.crossings,
            result.cloth_pairs.saturating_sub(guard.initial()),
        );
        if score == (0, 0) {
            return Ok(true);
        }
        if best.is_none() {
            let original = scanner.measure(body.positions.clone(), source.to_vec(), stop)?;
            best = Some(((original.crossings, 0), source.to_vec()));
        }
        if best.as_ref().is_some_and(|(prev, _)| score < *prev) {
            best = Some((score, points.to_vec()));
        }
    }
    if let Some((score, best)) = best {
        points.clone_from_slice(&best);
        return Ok(score.0 == 0);
    }
    Ok(false)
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
    fn sample_distinct_poses_instead_of_repeating_walk_phases() {
        use glam::DMat4;
        let mut s = ad_domain::Samples {
            bones: 2,
            rate_num: 30,
            rate_den: 1,
            globals: Vec::new(),
        };
        assert!(sample_poses(&s, 13).is_empty());
        for i in 0..7 {
            let root = DMat4::from_translation(DVec3::Z * i as f64);
            let arm = DMat4::from_rotation_x(if i == 4 { 1. } else { 0. });
            s.globals.extend([root, root * arm]);
        }
        assert_eq!(sample_poses(&s, 13), [0, 4]);
        s.globals[13] *= DMat4::from_translation(DVec3::X);
        assert_eq!(sample_poses(&s, 2), [0, 6]);
        assert_eq!(sample_poses(&s, 13), [0, 6, 4]);
    }

    #[test]
    fn motion_clearance_corrects_one_static_shape_and_requires_matching_clip() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/fixed/data");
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
    fn ease_follows_the_shoulders_without_moving_the_neck_or_cuff() {
        let h = 1.68;
        let arm = DVec3::new(0.142, 1.35, -0.01);
        let point = arm + DVec3::new(0.01, -0.11, 0.02);
        let mirror = DVec3::new(-1., 1., 1.);
        let result = armhole_ease(point, arm, h);
        let back = point - DVec3::Z * 0.045;
        let fold = rear_fold(back, arm, h);
        assert!(fold.y < 0. && fold.z < 0. && fold.length() < 0.012);
        assert_eq!(rear_fold(back * mirror, arm * mirror, h), fold * mirror);
        assert_eq!(rear_fold(point + DVec3::Z * 0.03, arm, h), DVec3::ZERO);
        assert!(result.y < point.y - 0.02 && result.y > point.y - 0.035);
        assert!(result.z > point.z && result.x == point.x);
        assert_eq!(
            armhole_ease(point * mirror, arm * mirror, h),
            result * mirror
        );
        assert!((armhole_ease(point * 1.2, arm * 1.2, h * 1.2) - result * 1.2).length() < 1e-10);
        for p in [
            DVec3::Y * 1.4,
            DVec3::new(0.47, 1.0, 0.05),
            DVec3::new(0.15, 0.87, 0.),
        ] {
            assert_eq!(armhole_ease(p, arm, h), p);
        }
    }

    #[test]
    fn sleeve_registration_relaxes_abrupt_sections_but_preserves_even_sleeves() -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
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
        assert!(sleeve_strain(&mesh, &bumpy, 0., 1.7, &stop)? > 1.6);
        regularize_sleeves(0., 1.7, &mesh, &mut bumpy, &stop)?;
        assert!(sleeve_strain(&mesh, &bumpy, 0., 1.7, &stop)? < 1.2);
        assert!(bumpy.iter().all(|v| v.z.abs() < 0.006));
        Ok(())
    }
    #[test]
    fn adjacent_trim_keeps_translation_and_respects_locked_points() {
        let start = [DVec3::X, DVec3::Y, DVec3::ZERO, DVec3::ZERO];
        let goal = start.map(|p| p + DVec3::Z * 0.02);
        let mut work = start;
        patch(&[0, 1, 2, 3], &start, &goal, &mut work, &[]);
        assert_eq!(work, goal);
        patch(
            &[0, 1, 2, 3],
            &start,
            &goal,
            &mut work,
            &[false, true, false, false],
        );
        assert_eq!(work, start);
    }
}
