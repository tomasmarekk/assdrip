//! A separated pair may be stored in either order. Find the five
//! fingertip islands below the palm, then bend each one onto its chain.
//! Ambiguous or fused fingers use a continuous field across the palm.
use super::*;
mod coverage;
mod cuff;
mod gauntlet;
mod insertion;
mod islands;
mod landmarks;
mod pair;
mod release;
mod reserve;
mod shell;
mod spread;
pub(super) use cuff::include_slivers;
pub(super) use landmarks::settle_shell;
pub(super) use pair::{named_pair, sides};
pub(super) use shell::shell_binding;
pub(super) use spread::place as spread_pair;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellFit {
    Unmatched,
    FingerRow,
    OppositeHand,
}

const DIGITS: [&str; 5] = ["thumb", "index", "middle", "ring", "pinky"];

struct Glove {
    left: bool,
    indices: Vec<usize>,
    local: Vec<DVec3>,
    digits: Vec<Vec<usize>>,
}

fn center(p: impl Iterator<Item = DVec3>) -> DVec3 {
    let (a, b) = bounds(p);
    (a + b) * 0.5
}

fn separate(
    local: &[DVec3],
    adjacent: &[Vec<usize>],
    indices: &[usize],
    cut: f64,
) -> Option<Vec<Vec<usize>>> {
    let mut seen = vec![false; adjacent.len()];
    let mut groups = Vec::new();
    for &i in indices {
        if seen[i] || local[i].y > cut {
            continue;
        }
        let mut todo = vec![i];
        seen[i] = true;
        let mut island = vec![];
        while let Some(j) = todo.pop() {
            island.push(j);
            for &k in &adjacent[j] {
                if !seen[k] && local[k].y <= cut {
                    seen[k] = true;
                    todo.push(k);
                }
            }
        }
        let (lo, hi) = bounds(island.iter().map(|&i| local[i]));
        if island.len() >= 6 && hi.y - lo.y > 0.025 && hi.y > cut - 0.05 {
            if hi.x - lo.x > 0.21 || hi.z - lo.z > 0.24 {
                return None;
            }
            groups.push(island);
        }
    }
    if groups.len() != 5 {
        return None;
    }
    groups.sort_by(|a, b| {
        let mid = |v: &Vec<usize>| center(v.iter().map(|&i| local[i])).x;
        mid(a).total_cmp(&mid(b))
    });
    let bottom = |i: usize| bounds(groups[i].iter().map(|&j| local[j])).0.y;
    // The thumb is shorter and must be at one end of the row.
    if bottom(0).max(bottom(4)) < bottom(2) + 0.085 || (bottom(0) - bottom(4)).abs() < 0.03 {
        return None;
    }
    if bottom(0) < bottom(4) {
        groups.reverse()
    }
    Some(groups)
}

// A glove can be exported lying flat, with the cuff at either end. Keep
// the source winding even on the opposite hand: use rotations, never
// reflections. Prefer the larger transverse span for the knuckles.
fn axes(size: DVec3) -> [DMat3; 2] {
    let mut basis = [DVec3::Y, DVec3::X, DVec3::Z];
    basis.sort_by(|a, b| size.dot(*b).total_cmp(&size.dot(*a)));
    let [y, x, _] = basis;
    [y, -y].map(|up| DMat3::from_cols(x, up, x.cross(up)).transpose())
}

// For fused fingers, plated gauntlets and mittens there is no reliable
// per-digit correspondence. Seat the whole shell around the wrist. Bound
// the search to anatomical dimensions and score both clearance and excess
// space, so translating the glove off the hand cannot win.
pub(super) fn seat(
    profile: &Profile,
    points: &[DVec3],
    root: DVec3,
    frame: DMat3,
    length: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let (a, b) = bounds(points.iter().copied());
    let size = b - a;
    let span = size.max_element();
    if span < 1e-8 || size.min_element() < 0.13 * span {
        return Ok(None);
    }
    let body = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let samples = points
        .iter()
        .step_by(points.len().div_ceil(192))
        .copied()
        .collect::<Vec<_>>();
    let cost = |rot: DMat3, center: DVec3, offset: DVec3| {
        let mut sum = 0.;
        for &p in &samples {
            let q = root + frame * (rot * (p - center) + offset);
            let hit = body.nearest(q);
            let gap = (q - hit.point).dot(hit.normal);
            let residual = gap - 0.004;
            sum += if residual < 0. {
                72. * residual.powi(2)
            } else {
                (hit.distance - 0.004).min(0.045).powi(2)
            };
        }
        sum
    };
    let mut best = f64::INFINITY;
    let mut fit = None;
    for up in axes(size) {
        let width = (up * size).x.abs() / span;
        // A forearm gauntlet needs the same palm width as a short cuff.
        let nominal = (0.94 / width).clamp(1.6, 2.45);
        for factor in [1., 1.12] {
            let scale = nominal * factor;
            // Locate the wrist a hand length above the tips. Use the cuff
            // section, not the bounding box displaced by the thumb.
            let wrist = 1.25 / scale - 0.5;
            let mid = (a + b) * 0.5;
            let local = |p: &DVec3| up * (*p - mid) / span;
            let cuff = center(
                points
                    .iter()
                    .map(local)
                    .filter(|p| (p.y - wrist).abs() < 0.065),
            );
            if !cuff.is_finite() {
                continue;
            }
            let pivot = mid + up.transpose() * cuff.with_y(wrist) * span;
            for quarter in 0..4 {
                ad_geometry::check(stop).map_err(author::failure)?;
                let rot = yaw(quarter) * up * (length * scale / span);
                let offset = DVec3::ZERO;
                let score = cost(rot, pivot, offset);
                if score < best {
                    best = score;
                    fit = Some((rot, pivot, offset));
                }
            }
        }
    }
    let Some((mut rot, pivot, mut offset)) = fit else {
        return Ok(None);
    };
    for step in [0.065, 0.032, 0.016] {
        ad_geometry::check(stop).map_err(author::failure)?;
        for axis in [DVec3::X, DVec3::Z, DVec3::Y] {
            let before = (rot, offset);
            for delta in [-step, step] {
                let turn = DMat3::from_axis_angle(axis, delta) * before.0;
                let shift = before.1 + axis * delta * length;
                for (r, t) in [(turn, before.1), (before.0, shift)] {
                    let score = cost(r, pivot, t);
                    if score < best {
                        best = score;
                        (rot, offset) = (r, t);
                    }
                }
            }
        }
    }
    Ok(Some(
        points
            .iter()
            .map(|&p| root + frame * (rot * (p - pivot) + offset))
            .collect(),
    ))
}

// A few millimetres of contact correction can fold a thin seam back on
// itself. Limit the *difference* in displacement between neighbours,
// preserving translations and the scale of each glove independently.
pub(super) fn bound_correction(
    seated: &[DVec3],
    faces: &[ad_domain::Face],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    if points == seated {
        return Ok(());
    }
    let seams = contour::seam_parents(seated);
    let mut shift = points
        .iter()
        .zip(seated)
        .map(|(p, q)| *p - *q)
        .collect::<Vec<_>>();
    let mut peak: f64 = 0.;
    for pass in 0..=8 {
        peak = 0.;
        for (i, face) in faces.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = face.vertices.map(|v| seams[v.0 as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let delta = shift[v] - shift[u];
                let limit = seated[u].distance_squared(seated[v]) * 0.45f64.powi(2);
                if limit > 0. && delta.length_squared() > limit {
                    let ratio = (delta.length_squared() / limit).sqrt();
                    peak = peak.max(ratio);
                    if pass < 8 {
                        let relax = delta * (0.5 - 0.5 / ratio);
                        shift[u] += relax;
                        shift[v] -= relax;
                    }
                }
            }
        }
        if peak == 0. {
            break;
        }
    }
    // The final read-only pass also covers a very short bevel that did
    // not converge with the rest of the shell. Keep its change below 60%.
    let gain = 1. / (peak * 0.75).max(1.);
    for (i, point) in points.iter_mut().enumerate() {
        *point = seated[i] + shift[seams[i]] * gain;
    }
    Ok(())
}

// A dense glove can have a whole panel below the skin. Correcting only
// the ring of crossing triangles then moves the ring down the finger.
// Solve for a displacement over the entire glove, including its buried
// panels. Limit gradients on the lattice before sampling the fine trim.
pub(super) fn clear_hand(
    body: &Mesh,
    mesh: &Mesh,
    seated: &[DVec3],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let mut before = scan(points, stop).map_err(author::failure)?.len();
    // At a folded knuckle the first lift can expose a different surface.
    // Re-sample that contact on the accepted fit, keeping the original
    // shell as the reference for both displacement and seam strain.
    let mut lifted = false;
    for pass in 0..2 {
        if pass > 0 && before == 0 {
            break;
        }
        let mode = if pass == 0 {
            Projection::Seat
        } else if lifted {
            Projection::Lift
        } else {
            Projection::Follow
        };
        let follow = matches!(mode, Projection::Follow);
        let base = if follow { &*points } else { seated };
        let Some(Pressure { mut trial, samples }) =
            hand_pressure(&surface, base, mode, before == 0, stop)?
        else {
            continue;
        };
        if follow {
            for (p, &rest) in trial.iter_mut().zip(seated) {
                *p = rest + (*p - rest).clamp_length_max(0.012);
            }
        }
        bound_correction(seated, &mesh.faces, &mut trial, stop)?;
        let after = scan(&trial, stop).map_err(author::failure)?.len();
        if after > before {
            continue;
        }
        // A lower count alone could just mean a tip disappeared completely
        // inside the hand. Verify signed depth on the same material points.
        let (_, old_depth) = depth(&surface, points, &samples, stop)?;
        let (_, new_depth) = depth(&surface, &trial, &samples, stop)?;
        if new_depth <= old_depth && (after < before || new_depth < old_depth * 0.8) {
            points.copy_from_slice(&trial);
            before = after;
            lifted = true;
        }
    }
    Ok(())
}

fn depth(
    surface: &ad_geometry::Surface,
    vertices: &[DVec3],
    samples: &[usize],
    stop: &AtomicBool,
) -> Result<(usize, f64)> {
    let mut count = 0;
    let mut sum = 0.;
    for (n, &i) in samples.iter().enumerate() {
        if n % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let p = vertices[i];
        if let Some(gap) = surface.nearest(p).gap(p) {
            count += usize::from(gap < -0.0001);
            sum += gap.min(0.).powi(2);
        }
    }
    Ok((count, sum))
}

struct Pressure {
    trial: Vec<DVec3>,
    samples: Vec<usize>,
}

enum Projection<'a> {
    Seat,
    Lift,
    Follow,
    Finish {
        mesh: &'a Mesh,
        seated: &'a [DVec3],
        crossings: &'a [[DVec3; 3]],
    },
}

fn hand_pressure(
    surface: &ad_geometry::Surface,
    base: &[DVec3],
    mode: Projection<'_>,
    clear: bool,
    stop: &AtomicBool,
) -> Result<Option<Pressure>> {
    use std::collections::{HashMap, HashSet};
    const STEP: f64 = 0.006;
    // The skin-facing side of a finger changes after the first lift.
    // On the accepted shape build a new, smoother field with smaller
    // clearance for the web. The combined correction is still measured
    // against the same seated glove, including every bevel and UV seam.
    let (radius, clearance, rounds) = match mode {
        Projection::Seat => (0.012, 0.0025, 1),
        Projection::Lift => (0.012, 0.0025, 5),
        Projection::Follow => (0.003, 0.0025, 1),
        Projection::Finish { .. } => (0.005, 0.0015, 4),
    };
    let mut cells = HashSet::new();
    let mut nodes = HashMap::new();
    let mut pressure = vec![];
    let mut samples = vec![];
    for (i, &p) in base.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let weights = contour::stencil(p, STEP, &mut nodes);
        if nodes.len() > 200_000 {
            return Ok(None);
        }
        let cell = if matches!(mode, Projection::Finish { .. }) {
            0.001
        } else {
            0.0015
        };
        if !cells.insert((p / cell).floor().as_i64vec3()) {
            continue;
        }
        samples.push(i);
        let hit = surface.nearest(p);
        if let Some(gap) = hit.gap(p)
            && gap < 0.004
        {
            pressure.push((weights, hit.normal, clearance - gap));
        }
    }
    let (patches, limits) = if let Projection::Finish {
        mesh,
        seated,
        crossings,
    } = mode
    {
        let patches = release::panels(surface, crossings, STEP, &mut nodes, stop)?;
        let limits = release::limits(mesh, seated, base, STEP, &mut nodes, stop)?;
        (patches, limits)
    } else {
        (vec![], vec![])
    };
    if (pressure.is_empty() && patches.is_empty())
        || (clear && pressure.iter().all(|s| s.2 <= clearance))
    {
        return Ok(None);
    }
    // Keep the projection order independent of the hash seed.
    let mut links = vec![];
    for (&cell, &i) in &nodes {
        for axis in glam::I64Vec3::AXES {
            if let Some(&j) = nodes.get(&(cell + axis)) {
                links.push((i, j));
            }
        }
    }
    links.sort_unstable();
    let mut field = vec![DVec3::ZERO; nodes.len()];
    for round in 0..rounds {
        // Re-evaluate the moving contact in the same rest-space cells.
        // Adding a second independent field to an already strained seam
        // would compound its gradients on submillimetre edges.
        if round > 0 {
            pressure.clear();
            for (n, &i) in samples.iter().enumerate() {
                if n % 512 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let weights = contour::stencil(base[i], STEP, &mut nodes);
                let delta = weights.iter().map(|&(i, w)| field[i] * w).sum::<DVec3>();
                let p = base[i] + delta;
                let hit = surface.nearest(p);
                if let Some(gap) = hit.gap(p)
                    && gap < 0.004
                {
                    pressure.push((weights, hit.normal, clearance - gap + delta.dot(hit.normal)));
                }
            }
        }
        let gradient = match mode {
            Projection::Finish { .. } => 0.15,
            Projection::Follow => 0.17,
            _ if round == 0 => 0.32,
            _ => 0.28,
        };
        let (push, relax) = if matches!(mode, Projection::Finish { .. }) {
            (20, 48)
        } else {
            (14, 24)
        };
        for pass in 0..relax {
            ad_geometry::check(stop).map_err(author::failure)?;
            if pass < push {
                for patch in &patches {
                    patch.push(&mut field, radius);
                }
                for &(weights, normal, target) in &pressure {
                    let delta = weights.iter().map(|&(i, w)| field[i] * w).sum::<DVec3>();
                    let need = (target - normal.dot(delta)).clamp(0., 0.004);
                    for (i, w) in weights {
                        field[i] = (field[i] + normal * (need * w)).clamp_length_max(radius);
                    }
                }
            }
            for (v, limit) in field.iter_mut().zip(&limits) {
                *v = v.clamp_length_max(limit.radius);
            }
            for &(i, j) in &links {
                let diff = field[j] - field[i];
                let gradient = if limits.is_empty() {
                    gradient
                } else {
                    limits[i].gradient.min(limits[j].gradient)
                };
                let correction = (diff - diff.clamp_length_max(STEP * gradient)) * 0.5;
                field[i] += correction;
                field[j] -= correction;
            }
        }
    }
    let mut trial = Vec::with_capacity(base.len());
    for (i, &p) in base.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let delta = contour::stencil(p, STEP, &mut nodes)
            .iter()
            .map(|&(i, w)| field[i] * w)
            .sum::<DVec3>();
        trial.push(p + delta);
    }
    Ok(Some(Pressure { trial, samples }))
}

fn detect(source: &[DVec3], adjacent: &[Vec<usize>], indices: Vec<usize>) -> Option<Glove> {
    let (a, b) = bounds(indices.iter().map(|&i| source[i]));
    let size = b - a;
    let span = size.max_element();
    let upright = axes(size);
    if span < 1e-8 || !(0.32..0.95).contains(&((upright[0] * size).x / span)) {
        return None;
    }
    let mut local = vec![DVec3::ZERO; source.len()];
    let digits = upright.into_iter().find_map(|axis| {
        for &i in &indices {
            local[i] = axis * (source[i] - (a + b) * 0.5) / span;
        }
        [-0.20, -0.23, -0.17, -0.26, -0.14, -0.29, -0.32, -0.11]
            .into_iter()
            .find_map(|cut| separate(&local, adjacent, &indices, cut))
    })?;
    let mean = |d: usize| center(digits[d].iter().map(|&i| local[i]));
    let x = (mean(1) - mean(4)).with_y(0.).try_normalize()?;
    let z = x.cross(DVec3::Y);
    let mut curl = 0.;
    for g in &digits[1..] {
        let (lo, hi) = bounds(g.iter().map(|&i| local[i]));
        let tip = center(g.iter().map(|&i| local[i]).filter(|p| p.y < lo.y + 0.04));
        let base = center(g.iter().map(|&i| local[i]).filter(|p| p.y > hi.y - 0.04));
        curl += (tip - base).dot(z);
    }
    // With index to the right, a left glove curls towards +Z.
    if curl.abs() < 0.025 {
        return None;
    }
    let left = curl > 0.;
    let turn = DMat3::from_cols(x, DVec3::Y, z * curl.signum()).transpose();
    for &i in &indices {
        local[i] = turn * local[i];
    }
    Some(Glove {
        left,
        indices,
        local,
        digits,
    })
}

struct Chain {
    joints: [(BoneId, DVec3); 3],
    tip: DVec3,
}

impl Chain {
    fn sample(&self, t: f64) -> (DVec3, [(BoneId, f32); 2]) {
        let [(a, p), (b, q), (c, r)] = self.joints;
        let u = t.clamp(0., 1.) * (p.y - self.tip.y);
        let (start, end, first, second, v) = if u < p.y - q.y {
            (p, q, a, b, u)
        } else if u < p.y - r.y {
            (q, r, b, c, u - (p.y - q.y))
        } else {
            return (
                r.lerp(
                    self.tip,
                    ((u - (p.y - r.y)) / (r.y - self.tip.y).max(1e-5)).clamp(0., 1.),
                ),
                [(c, 1.), (c, 0.)],
            );
        };
        let w = (v / (start.y - end.y).max(1e-5)).clamp(0., 1.);
        let weight = smooth((w - 0.37) / 0.62) as f32;
        (start.lerp(end, w), [(first, 1. - weight), (second, weight)])
    }
}
type Binding = [(BoneId, f32); 3];
struct HandFrame {
    hand: BoneId,
    root: DVec3,
    length: f64,
    frame: DMat3,
}

impl HandFrame {
    fn new(profile: &Profile, left: bool) -> Option<Self> {
        let side = if left { "l" } else { "r" };
        let joint = |name: &str| bone(profile, &format!("{name}_{side}")).ok();
        let (hand, root) = joint("hand")?;
        let y = root - joint("middle_03")?.1;
        let length = y.length();
        let y = y.try_normalize()?;
        let across = joint("index_01")?.1 - joint("pinky_01")?.1;
        let z = across.cross(y).try_normalize()?;
        let frame = DMat3::from_cols(y.cross(z), y, if left { z } else { -z });
        Some(Self {
            hand,
            root,
            length,
            frame,
        })
    }

    // Allow the ball of the palm to cup without bulking up the back,
    // inflating the cuff or separating the fingertips.
    fn ease(&self, point: DVec3, surface: &ad_geometry::Surface) -> DVec3 {
        if point.distance_squared(self.root) > (self.length * 1.35).powi(2) {
            return point;
        }
        let t = (self.root - point).dot(self.frame.y_axis) / self.length;
        let palm = smooth((t - 0.28) / 0.18) * smooth((0.79 - t) / 0.17);
        if palm == 0. {
            return point;
        }
        let hit = surface.nearest(point);
        let normal = (point - hit.point).normalize_or_zero();
        let facing = normal.dot(self.frame.z_axis).max(0.);
        let allowance =
            (self.length * 0.016).min(0.0025) * palm * smooth((0.012 - hit.distance) / 0.006);
        point + self.frame.z_axis * (facing * allowance)
    }
}

pub(super) fn ease_palms(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let (Some(left), Some(right)) = (
        HandFrame::new(profile, true),
        HandFrame::new(profile, false),
    ) else {
        return Ok(());
    };
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut candidate = points.to_vec();
    for (i, p) in candidate.iter_mut().enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let hand = if p.distance_squared(left.root) < p.distance_squared(right.root) {
            &left
        } else {
            &right
        };
        *p = hand.ease(*p, &surface);
    }
    let count = |p: &[DVec3]| {
        surface
            .crossed_faces_at(mesh, p, stop)
            .map(|hits| hits.len())
            .map_err(author::failure)
    };
    if count(&candidate)? <= count(points)? {
        points.copy_from_slice(&candidate);
    }
    Ok(())
}

impl Glove {
    fn place(self, profile: &Profile, out: &mut [DVec3], weights: &mut [Binding]) -> Option<()> {
        let side = if self.left { "l" } else { "r" };
        let joint = |name: &str| bone(profile, &format!("{name}_{side}")).ok();
        let HandFrame {
            hand,
            root,
            length,
            frame,
        } = HandFrame::new(profile, self.left)?;
        let mut chains = vec![];
        for name in DIGITS {
            let at = |n| {
                let (b, p) = joint(&format!("{name}_0{n}"))?;
                Some((b, frame.transpose() * (p - root)))
            };
            let joints = [at(1)?, at(2)?, at(3)?];
            let end = joints[2].1;
            let axis = (end - joints[1].1).try_normalize()?;
            if axis.y > -0.25 || joints[0].1.y < end.y {
                return None;
            }
            let reach = profile
                .body
                .positions
                .iter()
                .map(|p| frame.transpose() * (*p - root) - end)
                .filter(|p| p.cross(axis).length_squared() < (length * 0.068).powi(2))
                .map(|p| p.dot(axis))
                .filter(|&v| v > 0. && v < length * 0.26)
                .reduce(f64::max)?;
            chains.push(Chain {
                joints,
                tip: end + axis * (reach + length * 0.028),
            });
        }
        let forearm = frame.transpose() * (joint("lowerarm")?.1 - root).try_normalize()?;
        // The cuff follows the forearm. Keeping it on the hand alone
        // swings the rigid ring through the wrist on every wrist bend.
        let forearm_bone = joint("lowerarm")?.0;
        let twist = joint("lowerarm_twist_01").map_or(forearm_bone, |j| j.0);
        let elbow = joint("lowerarm_twist_02").map_or(forearm_bone, |j| j.0);
        let mut tags = vec![None; out.len()];
        let mut bases = vec![];
        let p = &self.local;
        for (d, g) in self.digits.iter().enumerate() {
            let (lo, hi) = bounds(g.iter().map(|&i| p[i]));
            let start = center(g.iter().map(|&i| p[i]).filter(|v| v.y > hi.y - 0.045));
            let end = center(g.iter().map(|&i| p[i]).filter(|v| v.y < lo.y + 0.042));
            let base = if d == 0 { 0.102 } else { -0.064 };
            let delta = (start - end) / (start.y - end.y).max(0.06);
            bases.push((start, end, delta, base, lo.y));
            for &i in g {
                tags[i] = Some(d);
            }
        }
        let cuff = center(
            self.indices
                .iter()
                .map(|&i| p[i])
                .filter(|q| (q.y - 0.3).abs() < 0.065),
        );
        if !cuff.is_finite() {
            return None;
        }
        let width =
            (chains[1].joints[0].1.x - chains[4].joints[0].1.x) / (bases[1].0.x - bases[4].0.x);
        if !width.is_finite() || width <= 0. {
            return None;
        }
        let width = width.clamp(length * 1.35, length * 1.72);
        for i in self.indices {
            let v = p[i];
            let along = (v.y - 0.28) * length * 1.53;
            let base = (v - cuff).with_y(0.) * width
                + forearm * along.max(0.)
                + DVec3::Y * along.min(0.)
                + DVec3::Z * length * 0.038;
            let mut point = base;
            let arm = smooth((along / length + 0.13) / 0.34) as f32;
            let turn = if twist == elbow {
                0.
            } else {
                arm * (along / length * 0.8).clamp(0., 0.35) as f32
            };
            let mut binding = [(hand, 1. - arm), (twist, arm - turn), (elbow, turn)];
            if v.y < 0.24 {
                let mut total = 0.;
                let mut projected = DVec3::ZERO;
                let mut strongest = 0.;
                for (d, chain) in chains.iter().enumerate() {
                    if tags[i].is_some_and(|tag| tag != d) {
                        continue;
                    }
                    let (start, end, delta, base_y, min_y) = bases[d];
                    let t = (base_y - v.y) / (base_y - min_y);
                    let axis = start + delta * (v.y.clamp(end.y, start.y) - start.y);
                    let offset = (v - axis).with_y(0.);
                    let (center, [(a, wa), (b, wb)]) = chain.sample(t);
                    let transverse = width * if d == 0 { 1.32 } else { 1.05 };
                    let aligned = center
                        + offset * transverse
                        + if d == 0 {
                            DVec3::new(0.022, 0., 0.015) * length * smooth((0.55 - t) / 0.28)
                        } else {
                            DVec3::ZERO
                        };
                    let fraction = smooth(
                        (if d == 0 { 0.21 } else { 0.135 } - v.y)
                            / if d == 0 { 0.295 } else { 0.32 },
                    );
                    let score = if tags[i].is_some() {
                        1.
                    } else {
                        let reach = if d == 0 { 0.10 } else { 0.125 };
                        let distance = offset.length() / reach;
                        1. / (1. + distance.powi(6))
                    };
                    let anchor = aligned.with_y(aligned.y + (v.y - base_y).max(0.) * length * 1.52);
                    projected += base.lerp(anchor, fraction) * score;
                    total += score;
                    // Blend into the knuckle before the tips separate. A hard
                    // jump at the web would split the palm when making a fist.
                    let flex = (smooth((t + 0.06) / 0.42) * smooth(score * 1.65)) as f32;
                    if score > strongest && flex > 0. {
                        strongest = score;
                        binding = [(hand, 1. - flex), (a, wa * flex), (b, wb * flex)];
                    }
                }
                point = projected / total;
            }
            weights[i] = binding;
            out[i] = root + frame * point;
        }
        Some(())
    }
}

// Five disconnected tips can also be formed by seams and metal plates.
// Validate the candidate before accepting the finger binding. A uniform
// change of units has no effect on the edge ratios relative to the median.
fn plausible_registration(edges: &mut [f64]) -> bool {
    if edges.is_empty() {
        return false;
    }
    let mid = edges.len() / 2;
    let scale = *edges.select_nth_unstable_by(mid, f64::total_cmp).1;
    scale > 0. && edges.iter().filter(|&&e| e > 2. * scale).count() * 100 < edges.len()
}

// A pair may have independent source units. Keep the same stretch limit
// on each hand, so a large neighbour cannot mask a torn web either.
fn validate_digits(
    mesh: &Mesh,
    points: &[DVec3],
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<bool> {
    let mut edges = [Vec::new(), Vec::new()];
    for (i, face) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = face.vertices.map(|v| v.0 as usize);
        if sides[a] != sides[b] || sides[a] != sides[c] {
            return Ok(false);
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let rest = mesh.positions[u].distance(mesh.positions[v]);
            if rest > 1e-10 {
                edges[usize::from(sides[a])].push(points[u].distance(points[v]) / rest);
            }
        }
    }
    Ok([false, true].into_iter().all(|left| {
        !sides.contains(&left) || plausible_registration(&mut edges[usize::from(left)])
    }))
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, Skin)>> {
    let n = mesh.positions.len();
    let mut adjacent = vec![vec![]; n];
    // UV and normal seams split a finger into strips. Share only exact
    // positions within one glove, leaving the mesh and its corners intact.
    let mut seams = std::collections::HashMap::new();
    for (i, p) in mesh.positions.iter().enumerate() {
        let key = p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() });
        if let Some(j) = seams.insert((sides[i], key), i) {
            adjacent[i].push(j);
            adjacent[j].push(i);
        }
    }
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|i| i.0 as usize);
        adjacent[a].extend([b, c]);
        adjacent[b].extend([c, a]);
        adjacent[c].extend([a, b]);
    }
    let half = |side| {
        detect(
            &mesh.positions,
            &adjacent,
            sides
                .iter()
                .enumerate()
                .filter_map(|(i, &s)| (s == side).then_some(i))
                .collect(),
        )
    };
    let mut hands = Vec::new();
    for side in [true, false] {
        if sides.contains(&side) {
            let Some(hand) = half(side) else {
                return Ok(None);
            };
            hands.push(hand);
        }
    }
    match hands.as_slice() {
        [hand] if hand.left != sides[0] => return Ok(None),
        [a, b] if a.left == b.left => return Ok(None),
        _ => {}
    }
    let mut points = mesh.positions.clone();
    let mut weights = vec![[(BoneId(0), 0.); 3]; n];
    if hands
        .into_iter()
        .any(|hand| hand.place(profile, &mut points, &mut weights).is_none())
    {
        return Ok(None);
    }
    if !validate_digits(mesh, &points, sides, stop)? {
        return Ok(None);
    }
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: vec![0],
        influences: Vec::with_capacity(n * 2),
    };
    for w in weights {
        append_binding(&mut skin, w);
    }
    Ok(Some((points, skin)))
}

// The registration chains locate the fingers but cannot reproduce palm
// cupping, metacarpal spread or the correctives of a captured MetaHuman.
// Sample the fitted hand before any manual placement offset. Blend on
// sewn neighbours, never by proximity across the gap between fingers.
pub(super) fn surface_binding(
    profile: &Profile,
    source: &Mesh,
    points: &[DVec3],
    binding: Skin,
    stop: &AtomicBool,
) -> Result<Skin> {
    let body = &profile.body;
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let limit = profile.meta["max_garment_influences"]
        .as_u64()
        .unwrap_or(8)
        .min(8) as usize;
    let mut samples = Vec::with_capacity(points.len());
    let mut seams = std::collections::HashMap::new();
    let mut root = Vec::with_capacity(points.len());
    for (i, &point) in points.iter().enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let key = point.to_array().map(|x| (x * 1e6).round() as i64);
        root.push(*seams.entry(key).or_insert(i));
        let hit = surface.nearest(point);
        let mut sample = ad_motion::sample(body, hit).map_err(author::failure)?;
        // Keep some of the registered chain even at the web where the
        // nearest body face can belong to the neighbouring finger.
        let original = binding
            .at(ad_domain::VertexId(i as u32))
            .ok_or_else(|| invalid("Incomplete hand weights."))?;
        let palm = original
            .iter()
            .any(|a| profile.rig.0[a.bone.0 as usize].name.starts_with("hand_"));
        let blend = (if palm { 0.95 } else { 0.75 }) * smooth((0.040 - hit.distance) / 0.022);
        for weight in sample.values_mut() {
            *weight *= blend;
        }
        for influence in original {
            *sample.entry(influence.bone).or_default() +=
                (1. - blend) * f64::from(influence.weight);
        }
        samples.push(sample);
    }
    let mut graph = vec![vec![]; points.len()];
    for (i, face) in source.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = face.vertices.map(|v| root[v.0 as usize]);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let w = 1. / (1. + points[u].distance_squared(points[v]) / 0.004_f64.powi(2));
            graph[u].push((v, w));
            graph[v].push((u, w));
        }
    }
    let mut next = vec![ad_motion::Weights::new(); points.len()];
    for _ in 0..2 {
        for (i, neighbours) in graph.iter().enumerate() {
            if i % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if root[i] != i {
                continue;
            }
            let w = &mut next[i];
            w.clear();
            let total = neighbours.iter().map(|&(_, a)| a).sum::<f64>();
            for &(j, a) in neighbours {
                for (&bone, &weight) in &samples[j] {
                    *w.entry(bone).or_default() += 0.57 * weight * a / total;
                }
            }
            for (&bone, &weight) in &samples[i] {
                *w.entry(bone).or_default() += 0.43 * weight;
            }
        }
        std::mem::swap(&mut samples, &mut next);
    }
    let mut skin = Skin {
        bones: binding.bones,
        offsets: vec![0],
        influences: Vec::with_capacity(binding.influences.len()),
    };
    for (i, j) in root.into_iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let (weights, _) =
            ad_motion::reduce(&samples[j], &Default::default(), limit).map_err(author::failure)?;
        skin.influences.extend(weights);
        skin.offsets.push(skin.influences.len() as u32);
    }
    Ok(skin)
}

// The portable mesh contract requires strictly increasing bone IDs.
fn append_binding(skin: &mut Skin, mut w: Binding) {
    w.sort_unstable_by_key(|v| v.0);
    for (bone, weight) in w {
        if weight > 0. {
            skin.influences.push(Influence { bone, weight });
        }
    }
    skin.offsets.push(skin.influences.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glove_contact_recovers_a_submerged_panel_and_preserves_a_clear_one() -> Result<()> {
        use ad_domain::{Corner, Face, VertexId};
        use glam::{Vec2, Vec3};
        let body = Mesh {
            positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4],
                };
                3
            ],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; 4],
                influences: vec![],
            },
        };
        let mut mesh = body.clone();
        let stop = AtomicBool::new(false);
        for heights in [[-0.003; 3], [-0.002, 0.001, -0.003], [0.005; 3]] {
            for (i, p) in mesh.positions.iter_mut().enumerate() {
                *p = (body.positions[i] * 0.006).with_z(heights[i]);
            }
            let mut work = mesh.positions.clone();
            clear_hand(&body, &mesh, &mesh.positions, &mut work, &stop)?;
            assert!(work.iter().all(|v| v.z > 0.));
            if heights[0] > 0. {
                assert_eq!(work, mesh.positions);
            }
            let unchanged = work.clone();
            assert!(
                clear_hand(
                    &body,
                    &mesh,
                    &mesh.positions,
                    &mut work,
                    &AtomicBool::new(true)
                )
                .is_err()
            );
            assert_eq!(work, unchanged);
        }
        // The rigid registration can clear the skin while a later contour
        // adjustment clips a knuckle. Only re-sampling the fitted panel
        // finds this contact. Keep correction within the original shell.
        let seated = body
            .positions
            .iter()
            .map(|p| (*p * 0.006).with_z(0.005))
            .collect::<Vec<_>>();
        let mut work = seated.iter().map(|p| p.with_z(0.001)).collect::<Vec<_>>();
        work[0].z = -0.001;
        clear_hand(&body, &mesh, &seated, &mut work, &stop)?;
        assert!(work.iter().all(|v| v.z > 0.));
        assert!(
            work.iter()
                .zip(&seated)
                .all(|(p, q)| p.distance(*q) <= 0.012)
        );
        Ok(())
    }

    #[test]
    fn finger_registration_rejects_stretched_webs_independent_of_units() {
        for factor in [0.001, 1., 1000.] {
            let mut edges = [factor; 200];
            edges[0] = 3. * factor;
            let mut sparse = edges;
            assert!(plausible_registration(&mut sparse));
            edges[1] = 3. * factor;
            assert!(!plausible_registration(&mut edges));
        }
    }

    #[test]
    fn fingers_use_each_hands_scale_and_reject_damage_on_either_side() -> Result<()> {
        use ad_domain::{Face, VertexId};
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let mut mesh = ad_import::read(&fixture)?.mesh;
        let stop = &AtomicBool::new(false);
        let mut hands = Vec::new();
        let mut fitted = Vec::new();
        mesh.positions.clear();
        mesh.faces.clear();
        for i in 0..10 {
            let left = i < 4;
            let unit = if left { 1. } else { 86. };
            let start = hands.len() as u32;
            mesh.faces.push(Face {
                vertices: [start, start + 1, start + 2].map(VertexId),
                slot: 0,
            });
            for p in [DVec3::ZERO, DVec3::X, DVec3::Y] {
                mesh.positions.push(p * unit);
                fitted.push(p * 0.01 + DVec3::X * if left { -0.5 } else { 0.5 });
                hands.push(left);
            }
        }
        assert!(validate_digits(&mesh, &fitted, &hands, stop)?);
        for i in [1, 13] {
            let mut torn = fitted.clone();
            torn[i].x += 0.04;
            assert!(!validate_digits(&mesh, &torn, &hands, stop)?);
        }
        hands[0] = false;
        assert!(!validate_digits(&mesh, &fitted, &hands, stop)?);
        Ok(())
    }

    #[test]
    fn contact_correction_preserves_tiny_bevels_and_shared_corners() {
        use ad_domain::{Face, VertexId};
        let rest = [
            DVec3::ZERO,
            DVec3::X * 0.00005,
            DVec3::Y * 0.01,
            DVec3::ZERO,
        ];
        let mut points = rest;
        points[1].z += 0.005;
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        bound_correction(&rest, &faces, &mut points, &AtomicBool::new(false)).unwrap();
        assert_eq!(points[0], points[3]);
        assert!(points[0].z > 0.);
        assert!(points[0].distance(points[1]) <= 1.6 * rest[0].distance(rest[1]));
    }

    #[test]
    fn fingertip_orientation_preserves_chirality_for_every_export_axis() {
        let mut points = vec![];
        let mut adj = vec![vec![]; 41];
        for (finger, start) in [-0.39, -0.46, -0.50, -0.47, -0.27].into_iter().enumerate() {
            for i in 0..8 {
                let id = points.len();
                let t = i as f64 / 7.;
                points.push(DVec3::new(
                    finger as f64 * 0.12,
                    start + (-0.2 - start) * t,
                    0.06 * (1. - t),
                ));
                if i > 0 {
                    adj[id].push(id - 1);
                    adj[id - 1].push(id);
                }
            }
        }
        points.push(DVec3::new(0.24, 0.5, 0.));
        for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
            for turn in 0..4 {
                let rot = DMat3::from_axis_angle(axis, std::f64::consts::FRAC_PI_2 * turn as f64);
                for sign in [1., -1.] {
                    let source = points
                        .iter()
                        .map(|p| rot * p.with_z(p.z * sign))
                        .collect::<Vec<_>>();
                    let glove = detect(&source, &adj, (0..source.len()).collect()).unwrap();
                    assert_eq!(glove.left, sign > 0.);
                    assert_eq!(glove.digits[0][0], 32);
                    assert_eq!(glove.digits[4][0], 0);
                }
            }
        }
    }

    #[test]
    fn cuff_weights_are_sorted_even_when_the_twist_chain_runs_backwards() {
        let mut skin = Skin {
            bones: 19,
            offsets: vec![0],
            influences: vec![],
        };
        append_binding(
            &mut skin,
            [(BoneId(18), 0.2), (BoneId(4), 0.7), (BoneId(3), 0.1)],
        );
        append_binding(
            &mut skin,
            [(BoneId(18), 1.), (BoneId(4), 0.), (BoneId(4), 0.)],
        );
        assert_eq!(skin.offsets, [0, 3, 4]);
        assert_eq!(
            skin.influences
                .iter()
                .map(|w| (w.bone.0, w.weight))
                .collect::<Vec<_>>(),
            [(3, 0.1), (4, 0.7), (18, 0.2), (18, 1.)]
        );
    }
    #[test]
    fn digit_weights_blend_and_do_not_pass_the_tip() {
        let chain = Chain {
            joints: [
                (BoneId(3), DVec3::ZERO),
                (BoneId(4), -DVec3::Y),
                (BoneId(5), -DVec3::Y * 2.),
            ],
            tip: -DVec3::Y * 3.,
        };
        for i in 0..=48 {
            let t = i as f64 / 48.;
            let (at, [(_, a), (_, b)]) = chain.sample(t);
            assert!((a + b - 1.).abs() < 1e-6 && a >= 0. && b >= 0.);
            assert!((at.y + t * 3.).abs() < 1e-6);
        }
        let (p, [(bone, _), _]) = chain.sample(1.3);
        assert_eq!(p, chain.tip);
        assert_eq!(bone, BoneId(5));
    }
    #[test]
    fn short_thumb_orders_the_fingers_and_fused_tips_fall_back() {
        let mut points = vec![];
        let mut adj = vec![vec![]; 40];
        for finger in 0..5 {
            let start = [-0.39, -0.46, -0.50, -0.47, -0.27][finger];
            for i in 0..8 {
                let id = points.len();
                points.push(DVec3::new(
                    finger as f64 * 0.12,
                    start + (-0.2 - start) * i as f64 / 7.,
                    0.,
                ));
                if i > 0 {
                    adj[id].push(id - 1);
                    adj[id - 1].push(id);
                }
            }
        }
        let ids = (0..40).collect::<Vec<_>>();
        let groups = separate(&points, &adj, &ids, -0.19).unwrap();
        assert_eq!(groups[0][0], 32);
        adj[0].push(8);
        adj[8].push(0);
        assert!(separate(&points, &adj, &ids, -0.19).is_none());
    }
}
