//! An open jacket or a rolled cuff may have no continuous horizontal
//! underarm section. Map the source tube directly to the reference arm.
//! A single continuous field carries the sleeve, its lining and its trim.
use super::{AtomicBool, DVec3, Mesh, Pattern, Profile, Result, author, ramp};
use glam::DMat3;

mod draped;
pub(super) mod dropped;
pub(super) mod ensemble;
pub(super) mod frames;
pub(super) mod ground;
pub(super) mod hanging;
mod mixed;

pub(super) fn bounds(mut points: impl Iterator<Item = DVec3>) -> Option<(DVec3, DVec3)> {
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

fn middle(points: impl Iterator<Item = DVec3>) -> Option<DVec3> {
    bounds(points).map(|(a, b)| (a + b) * 0.5)
}

fn frame(axis: DVec3) -> Option<DMat3> {
    let across = DVec3::Z.cross(axis).try_normalize()?;
    Some(DMat3::from_cols(across, axis, across.cross(axis)))
}

struct Tube {
    shoulder: DVec3,
    direction: DVec3,
    length: f64,
    bow: DVec3,
}

impl Tube {
    fn measure(points: &[DVec3], sign: f64, compact: bool) -> Option<Self> {
        let arm = || {
            points
                .iter()
                .filter(|p| p.x * sign > 0.)
                .map(|p| p.with_x(p.x.abs()))
        };
        let half_band = if compact { 0.11 } else { 0.05 };
        let z = middle(arm().filter(|p| (p.x - 0.38).abs() < half_band && p.y > -0.34))?.z;
        let shoulder = DVec3::new(0.365, -0.18, z);
        let end = middle(arm().filter(|p| p.x > 0.82))?;
        let along = (end - shoulder).with_z(0.).try_normalize()?;
        let outer = || arm().filter(|p| p.x > if compact { 0.81 } else { 0.59 });
        let reach = outer()
            .map(|p| (p - shoulder).dot(along))
            .reduce(f64::max)?;
        // A small band at the distal end is much less sensitive to an
        // angled cuff than the single lowest or widest vertex.
        let mut delta =
            middle(outer().filter(|p| (p - shoulder).dot(along) > reach - 0.085))? - shoulder;
        delta += along * (reach - delta.dot(along) - 0.016);
        let length = delta.length();
        if !(0.45..1.55).contains(&length) || delta.x < 0.35 {
            return None;
        }
        let direction = delta / length;
        let center = if compact {
            shoulder + delta * 0.53
        } else {
            middle(arm().filter(|p| {
                p.x > 0.52 && ((p - shoulder).dot(direction) - length * 0.53).abs() < 0.06
            }))?
        } - shoulder;
        let bow = center - direction * center.dot(direction);
        Some(Self {
            shoulder,
            direction,
            length,
            bow: bow.clamp_length_max(0.16),
        })
    }
}
struct Arm {
    tube: Tube,
    root: DVec3,
    span: DVec3,
    rotation: DMat3,
    curve: DVec3,
}

impl Arm {
    fn new(tube: Tube, joints: [DVec3; 3], scale: f64, height: f64, cuff: f64) -> Option<Self> {
        let [root, elbow, wrist] = joints;
        let reach = (wrist - elbow).length();
        if reach < height * 0.05 || wrist.x <= elbow.x || elbow.x <= root.x {
            return None;
        }
        let full = (elbow - root).length() + reach;
        let ratio = (tube.length * scale / full).clamp(0.5, 1.);
        let portion = if cuff > 0.64 {
            0.06
        } else {
            ((ratio - 0.5) * 2.).max(0.12)
        };
        let span = elbow.lerp(wrist, portion) - root;
        let rotation = frame(span.try_normalize()?)? * frame(tube.direction)?.transpose();
        let curve = (elbow - root - span * 0.5) * portion - rotation * tube.bow * scale;
        Some(Self {
            tube,
            root,
            span,
            rotation,
            curve,
        })
    }
    fn map(&self, p: DVec3, scale: f64) -> DVec3 {
        let v = p - self.tube.shoulder;
        let along = v.dot(self.tube.direction);
        let u = along / self.tube.length;
        let radial = v - self.tube.direction * along;
        self.root
            + self.span * u
            + self.rotation * radial * scale
            + self.curve * (4. * u * (1. - u)).clamp(0., 1.).powi(2)
    }
}

pub(super) fn covers_forearms(
    points: &[DVec3],
    locate: impl Fn(f64) -> Option<[DVec3; 3]>,
) -> bool {
    [-1., 1.].into_iter().all(|sign| {
        let Some([_, elbow, wrist]) = locate(sign) else {
            return false;
        };
        let mid = elbow.lerp(wrist, 0.42);
        let near = 0.16 * elbow.distance_squared(wrist);
        // joints mirrors the two arms into a common local frame.
        let center = mid.with_x(mid.x * sign);
        points
            .iter()
            .filter(|v| v.distance_squared(center) < near)
            .take(6)
            .count()
            == 6
    })
}

pub(super) fn joints(profile: &Profile, sign: f64) -> Option<[DVec3; 3]> {
    let suffix = if sign > 0. { "_l" } else { "_r" };
    let joint = |name: &str| {
        let bone = profile
            .rig
            .0
            .iter()
            .find(|b| b.name.strip_suffix(suffix) == Some(name))?;
        Some(bone.bind.w_axis.truncate() * DVec3::new(sign, 1., 1.))
    };
    Some([joint("upperarm")?, joint("lowerarm")?, joint("hand")?])
}

// A broad shoulder span can turn a short-sleeved shirt into a tunic
// if it also determines the torso length. Keep one uniform scale for
// the panel and let the independent arm frames reach the cuffs.
fn limit_hem(scale: f64, breadth: f64, short: f64, hem: f64, rise: f64) -> f64 {
    if rise <= 0. || hem <= 0. {
        return scale;
    }
    let blend = ramp(0.18, 0.20, breadth) * ramp(0.15, 0.80, short);
    scale - blend * (scale - rise / hem).max(0.)
}

// A cropped panel with both sleeve caps behind it can hang from a
// wide neckline below the shoulders. Align its highest central edge
// with the upper arm roots, leaving the sleeve frames independent.
fn neckline_drop(points: &[DVec3], shoulder_z: f64, depth: f64, hem: f64) -> Option<f64> {
    if hem >= 0.9 || depth <= 0. {
        return None;
    }
    let (lo, hi) = bounds(points.iter().copied().filter(|p| p.x.abs() < 0.16))?;
    let front = (hi.z + lo.z) * 0.5 - shoulder_z;
    (hi.y < -0.02
        && hi.y > -0.15
        && lo.x < -0.08
        && hi.x > 0.08
        && hi.z - lo.z > depth * 0.65
        && front > depth * 0.18)
        .then_some(-hi.y)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Grade {
    Standard,
    Extended,
    Shoulders,
}

pub(super) fn register(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    grade: Grade,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let Some((lo, hi)) = bounds(mesh.positions.iter().copied()) else {
        return Ok(None);
    };
    let size = hi - lo;
    let half = size.x * 0.5;
    let fit_shoulder = grade == Grade::Shoulders;
    if fit_shoulder
        && dropped::tall(size)
        && let Some(result) = dropped::fit(profile, mesh, lo, hi, pattern, stop)?
    {
        return Ok(Some(result));
    }
    let (length, depth) = if fit_shoulder {
        (2.65, 1.31)
    } else {
        (2.18, 1.10)
    };
    if half < 1e-8 || size.y > half * length || size.z > half * depth {
        return Ok(None);
    }
    let mut origin = (lo + hi) * 0.5;
    let mut cap = mesh
        .positions
        .iter()
        .filter(|p| (0.36..0.47).contains(&((p.x - origin.x).abs() / half)))
        .map(|p| p.y)
        .collect::<Vec<_>>();
    if cap.len() < 8 {
        return Ok(None);
    }
    let index = cap.len() * 99 / 100;
    origin.y = *cap.select_nth_unstable_by(index, f64::total_cmp).1;
    // Narrow, full-length sleeves start with the section solver. Permit
    // the arm tubes as a second drape only if the first one needs repair.
    let hood = (hi.y - origin.y) / half > 0.42;
    let extended = (0.52..0.70).contains(&(size.z / half)) && size.y > half * 1.08 && !hood;
    if (!fit_shoulder && !hood && size.y > half * 1.95)
        || match grade {
            Grade::Standard => extended,
            Grade::Extended => !extended,
            Grade::Shoulders => hood || size.y < half * 1.08,
        }
    {
        return Ok(None);
    }
    let mut points = mesh
        .positions
        .iter()
        .map(|&p| (p - origin) / half)
        .collect::<Vec<_>>();
    ad_geometry::check(stop).map_err(author::failure)?;
    // A broad hem can contaminate the cuff band on a close-cut shirt.
    // Retry both sides together using only the two outer tips.
    let tubes = |compact| {
        Some([
            Tube::measure(&points, -1., compact)?,
            Tube::measure(&points, 1., compact)?,
        ])
    };
    let Some([a, b]) = tubes(false).or_else(|| if fit_shoulder { tubes(true) } else { None })
    else {
        return Ok(None);
    };
    let (Some(left), Some(right)) = (joints(profile, -1.), joints(profile, 1.)) else {
        return Ok(None);
    };
    if (a.length - b.length).abs() > 0.24 {
        return Ok(None);
    }
    let Some((bottom, top)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = top.y - bottom.y;
    if height < 1e-8 {
        return Ok(None);
    }
    let scale = (height * 0.315 / (0.5 * (a.length + b.length)))
        .clamp(height * 0.24, height * if hood { 0.35 } else { 0.29 });
    // A slim, extended sleeve can span the full arm despite a narrow torso.
    // Infer its reach separately from the width used for fitting the body.
    let reach_scale = if (size.z < half * 0.52 && !hood) || extended {
        scale.max(height * 0.315 / (0.5 * (a.length + b.length)))
    } else {
        scale
    };
    let hem = (origin.y - lo.y) / half;
    let short = if fit_shoulder && size.z > half * 0.78 {
        let rib = points
            .iter()
            .filter(|p| (-0.88 * hem..-0.64 * hem).contains(&p.y))
            .map(|p| p.x.abs())
            .fold(0., f64::max);
        ramp(0.48, 0.61, rib) * ramp(0.96, 0.74, rib)
    } else {
        0.
    };
    let joints = [left, right];
    let (Some(mut left), Some(mut right)) = (
        Arm::new(a, left, reach_scale, height, pattern.cuff),
        Arm::new(b, right, reach_scale, height, pattern.cuff),
    ) else {
        return Ok(None);
    };
    // On cap sleeves the torso occupies most of the cuff span. Keep
    // the first section of the sleeve above the elbow.
    for (arm, joints) in [&mut left, &mut right].into_iter().zip(joints) {
        arm.span = arm.span.lerp((joints[1] - joints[0]) * 0.64, short);
    }
    // Cuff reach is already fixed. A loose torso scaled by a short
    // sleeve can put the side seam all the way against the elbow.
    let scale = if grade == Grade::Shoulders {
        let span = left.root.x + right.root.x;
        // Account for clearance at the shoulder caps when mapping from
        // the surface of the sleeve to the two shoulder joint centres.
        let width = left.tube.shoulder.x + right.tube.shoulder.x + 0.06;
        let fitted = (span / width).clamp(scale * 0.70, scale) * (1. - 0.21 * short);
        limit_hem(
            fitted,
            span / height,
            short,
            hem,
            height * (pattern.high - pattern.low),
        )
    } else {
        scale
    };
    let shoulders = (left.root + right.root) * 0.5;
    let shoulder_z = (left.tube.shoulder.z + right.tube.shoulder.z) * 0.5;
    let high = bottom.y + height * (pattern.high - 0.012);
    let high = if !hood
        && pattern.high == 0.852
        && pattern.turns == 0
        && pattern.pose.is_none()
        && !pattern.skip_correction
        && let Some(drop) = neckline_drop(&points, shoulder_z, size.z / half, hem)
    {
        (shoulders.y + drop * scale).clamp(high - 0.04 * height, high)
    } else {
        high
    };
    let pivot = DVec3::new(0., high, shoulders.z - shoulder_z * scale);
    let extend = high - hem * scale - (bottom.y + pattern.low * height);
    for (index, p) in points.iter_mut().enumerate() {
        if index % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let sign = if p.x > 0. { 1. } else { -1. };
        let arm = if sign > 0. { &right } else { &left };
        let q = p.with_x(p.x.abs());
        let mut core = pivot + q * scale;

        if fit_shoulder {
            core.y -= extend.clamp(0., 0.06 * height) * ramp(-0.54, -hem.min(1.40), q.y);
        }
        core.x *= 1. + 0.08 * ramp(-0.65, -1.05, q.y);
        let diagonal = pattern.straighten.to_radians().tan()
            * (core.y - bottom.y - 0.706 * height)
            * ramp(0.106, 0.036, core.x / height)
            * ramp(-0.02, 0.035, (core.z - pivot.z) / height);
        core.x += sign * diagonal;
        // Never classify adjacent vertices as either torso or sleeve by
        // a hard slice boundary. In particular keep armpit triangles short.
        let axis = arm.tube.direction;
        let delta = q - arm.tube.shoulder;
        let inner = delta.y * axis.x - delta.x * axis.y;
        let mix = ramp(0.36, 0.64, q.x) * ramp(-0.46, -0.24, inner);
        *p = core.lerp(arm.map(q, scale), mix) * DVec3::new(sign, 1., 1.);
    }
    // A wide, short sleeve and a hood need more room than a close-cut
    // full sleeve. Avoid collapsing loose fabric against the upper arm.
    let length = 0.5 * (left.tube.length + right.tube.length);
    let pull = 0.21 + 0.21 * ramp(1.16, 1.3, length) + 0.26 * ramp(1.32, 1.41, length);
    let pull = if grade == Grade::Shoulders {
        0.42
    } else {
        pull
    };
    Ok(Some((points, pull)))
}

// The full-body preset spans the ankles by default. A knee-length skirt
// with long sleeves can have a similar silhouette, but scaling it to the
// ankles takes both cuffs far beyond the hands. Never infer a different
// length from a custom zone range, pose, or direction.
pub(super) fn default_length(pattern: Pattern) -> bool {
    pattern.cut == super::Cut::Outfit
        && pattern.turns == 0
        && pattern.low == 0.052
        && pattern.high == 0.879
        && pattern.cuff == 0.58
        && pattern.straighten == 0.
        && pattern.pose.is_none()
        && !pattern.skip_correction
        && !pattern.sleeve_weights
}

fn short_skirt(points: &[DVec3]) -> bool {
    let Some((a, b)) = bounds(points.iter().copied()) else {
        return false;
    };
    let size = b - a;
    if !(1.0..1.35).contains(&(size.x / size.y)) || !(0.18..0.4).contains(&(size.z / size.y)) {
        return false;
    }
    // Both front and back must cover the midline throughout the lower
    // quarter. A single inseam or touching trouser cuffs are insufficient.
    let origin = ((a + b) * 0.5).with_y(a.y);
    let mut bands = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for &p in points {
        let q = (p - origin) / size.y;
        if let Some((lo, hi)) = bands.get_mut((q.y / 0.09) as usize) {
            if q.x.abs() > 0.26 {
                return false;
            }
            if q.x.abs() < 0.01 {
                *lo = lo.min(q.z);
                *hi = hi.max(q.z);
            }
        }
    }
    bands.iter().all(|(lo, hi)| hi - lo > 0.13)
}

#[derive(Default, Clone, Copy)]
struct OutfitScore {
    far: usize,
    cost: f64,
    cuffs: [usize; 2],
    torso_cost: f64,
    torso_count: usize,
}

impl OutfitScore {
    fn overextended(self) -> bool {
        self.cuffs.iter().all(|&n| n >= 3) && self.cuffs.iter().sum::<usize>() * 2 >= self.far
    }

    fn resolves(self, previous: Self) -> bool {
        self.far == 0
            && self.cost < 0.6 * previous.cost
            && self.torso_count >= 16
            && self.torso_cost < 0.065_f64.powi(2) * self.torso_count as f64
    }
}

// In a one-piece outfit the cuffs, skirt and shoulder pads can all be
// equally wide. If the first pass leaves whole areas outside the bind
// radius, compare the other vertical orientation against this wearer.
// Keep the author's explicit direction even if another one scores better.
pub(super) fn register_outfit(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    if default_length(pattern)
        && let Some(source) = mixed::restore(mesh)
    {
        let mut points = outfit(profile, &source.mesh, pattern, None, stop)?;
        source.hands(profile, &mut points);
        return Ok(points);
    }
    // A ground origin also identifies upside-down exports that fit inside
    // the bind radius by accident. Keep a custom pose and range untouched.
    if default_length(pattern)
        && let Some((lo, hi)) = bounds(mesh.positions.iter().copied())
        && let Some((rotation, low)) = ground::orientation(lo, hi)
    {
        let mut work = mesh.clone();
        for (i, p) in work.positions.iter_mut().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            *p = rotation * *p;
        }
        return outfit(profile, &work, pattern, low, stop);
    }
    let first = outfit(profile, mesh, pattern, None, stop)?;
    if pattern.turns != 0 {
        return Ok(first);
    }
    let skin = ad_geometry::Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
    let (ground, top) = bounds(profile.body.positions.iter().copied())
        .ok_or_else(|| super::invalid("Check the character."))?;
    let height = top.y - ground.y;
    let score = |vertices: &[DVec3]| -> Result<OutfitScore> {
        let mut score = OutfitScore::default();
        for (i, &p) in vertices
            .iter()
            .step_by(vertices.len().div_ceil(3072).max(1))
            .enumerate()
        {
            if i % 256 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let d = skin.nearest(p).distance;
            score.far += usize::from(d > 0.25);
            score.cost += d.min(0.5).powi(2);
            let y = (p.y - ground.y) / height;
            if d > 0.30 && p.x.abs() > 0.32 * height && (0.30..0.65).contains(&y) {
                score.cuffs[usize::from(p.x > 0.)] += 1;
            }
            if p.x.abs() < 0.10 * height && (0.56..0.78).contains(&y) {
                score.torso_cost += d * d;
                score.torso_count += 1;
            }
        }
        Ok(score)
    };
    let initial = score(&first)?;
    if initial.far == 0 {
        return Ok(first);
    }
    let mut best = first;
    let mut merit = initial;
    let mut direction = 0;
    let mut work = mesh.clone();
    let (a, b) = bounds(mesh.positions.iter().copied()).unwrap();
    let span = b - a;
    // Outstretched arms can be wider than a knee-length outfit is tall.
    // Only reconsider the up axis if the first fit has clear outliers and
    // the original Y direction looks more like depth than height.
    let flat = span.y * 1.32 < span.z && span.z > span.x * 0.62;
    let rotate = |work: &mut Mesh, quarter| -> Result<()> {
        for (i, (dst, &p)) in work.positions.iter_mut().zip(&mesh.positions).enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            *dst = match quarter {
                1 => DVec3::new(p.x, -p.z, p.y),
                2 => DVec3::new(p.x, -p.y, -p.z),
                _ => DVec3::new(p.x, p.z, -p.y),
            };
        }
        Ok(())
    };
    for quarter in [2, 1, 3] {
        if quarter != 2 && !flat {
            break;
        }
        rotate(&mut work, quarter)?;
        let other = outfit(profile, &work, pattern, None, stop)?;
        let next = score(&other)?;
        if next.far < initial.far
            && next.cost < 0.85 * initial.cost
            && (next.far, next.cost) < (merit.far, merit.cost)
        {
            best = other;
            merit = next;
            direction = quarter;
        }
    }
    if default_length(pattern) && merit.overextended() {
        let source = if direction == 0 {
            mesh
        } else {
            rotate(&mut work, direction)?;
            &work
        };
        if short_skirt(&source.positions) {
            let knee = Pattern {
                low: 0.29,
                high: 0.85,
                ..pattern
            };
            let shorter = outfit(profile, source, knee, None, stop)?;
            if score(&shorter)?.resolves(merit) {
                return Ok(shorter);
            }
        }
    }
    Ok(best)
}

// A long outfit may have both a skirt and sleeves in the same primitive.
// Find the cuffs only in the upper half, so a wide hem cannot pull the
// sleeves sideways. Work in units of source height, with Y=0 at the neck.
fn outfit(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    raised: Option<f64>,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let (a, b) = bounds(mesh.positions.iter().copied())
        .ok_or_else(|| super::invalid("Check outfit dimensions."))?;
    let (ground, top) = bounds(profile.body.positions.iter().copied())
        .ok_or_else(|| super::invalid("Check the character."))?;
    let unit = b.y - a.y;
    if unit < 1e-8 {
        return Err(super::invalid(
            "Rotate the outfit upright in Self-position.",
        ));
    }
    let mut origin = (a + b) * 0.5;
    // A single asymmetric sleeve can shift both legs by half a boot.
    // Confirm an axis shared by the two boots and thighs near the
    // export origin before ignoring the horizontal bounding-box centre.
    let off_center = default_length(pattern)
        && a.y.abs() < 0.05 * unit
        && origin.x.abs() > 0.035 * unit
        && [0.09, 0.34].into_iter().all(|t| {
            bounds(
                mesh.positions
                    .iter()
                    .copied()
                    .filter(|v| ((v.y - a.y) / unit - t).abs() < 0.05),
            )
            .is_some_and(|(lo, hi)| {
                (lo.x + hi.x).abs() < 0.025 * unit && (0.12..0.31).contains(&((hi.x - lo.x) / unit))
            })
        });
    if off_center {
        origin.x = 0.;
    }
    origin.y = b.y;
    let mut points = mesh
        .positions
        .iter()
        .map(|p| (*p - origin) / unit)
        .collect::<Vec<_>>();
    let height = top.y - ground.y;
    if default_length(pattern)
        && let Some(draped) =
            draped::fit(profile, mesh, &points, (a.y / unit, ground.y, height), stop)?
    {
        return Ok(draped);
    }
    let topology = ad_geometry::Topology::build(mesh);
    if let Some(aligned) = hanging(profile, &topology, &points, pattern, height, stop)? {
        return Ok(aligned);
    }
    let foot = bounds(points.iter().copied().filter(|p| p.y < -0.95));
    let ankle = bounds(
        points
            .iter()
            .copied()
            .filter(|p| p.y < -0.845 && p.y > -0.905),
    );
    let low = raised.map_or(pattern.low, |ratio| pattern.high * ratio);
    let boots = low < 0.08
        && foot.zip(ankle).is_some_and(|((a, b), (c, d))| {
            b.z - a.z > 0.115 && b.z - a.z > (d.z - c.z) * 1.48 && c.x < -0.01 && d.x > 0.01
        });
    let detached_hem =
        points.iter().any(|p| p.y < -0.9) && !points.iter().any(|p| (-0.86..-0.81).contains(&p.y));
    // Low trim and a pair of solid shoes can both be detached from a
    // skirt. Only the latter should anchor it at floor level. Likewise a
    // covered head moves the top of the range, but not the shoulder joint.
    let grounded = a.y.abs() < unit * 0.075 && default_length(pattern);
    let brim = grounded && ground::brim(&points, &topology.components);
    let head = grounded && (brim || ground::crown(&points));
    let paired = grounded && detached_hem && ground::paired_boots(&points);
    let high = if brim {
        1.03
    } else if head {
        1.01
    } else {
        pattern.high
    };
    let ankles = grounded
        .then(|| ground::ankles(&points, &topology.components))
        .flatten();
    let scale = (high
        - if detached_hem && low < 0.2 && !paired {
            0.31
        } else if boots || head || paired {
            -0.004
        } else {
            low
        })
        * height
        / ankles.unwrap_or(1.0);
    let narrow = raised.is_some() && (b.x - a.x) < unit * 0.68;
    // Shoulder width, drop from the top and the sleeve search band are
    // measured in units of *garment* height, not wearer height.
    let (width, pit, cuff) = if head {
        (0.087, 0.19, if brim { 0.64 } else { 0.53 })
    } else if narrow {
        (0.147, 0.145, 0.75)
    } else {
        (0.103, 0.082, 0.46)
    };
    let chest = middle(points.iter().copied().filter(|p| {
        (if head {
            (p.y + pit).abs() < 0.08
        } else {
            p.y > -0.145
        }) && (0.065..0.12).contains(&p.x.abs())
    }))
    .unwrap_or_default();
    let shoulder = DVec3::new(width, -pit, chest.z);
    let pivot = DVec3::new(0., ground.y + high * height, -0.01 - scale * chest.z);
    // Follow two legs only where the source has a persistent centre gap.
    // Sample both sides together to avoid introducing an artificial lean.
    let mut offsets = [DVec3::ZERO; 13];
    for (i, d) in offsets.iter_mut().enumerate() {
        let t = 0.52 + i as f64 * 0.04;
        let y = pivot.y - t * scale;
        let row = points
            .iter()
            .filter(|p| (p.y + t).abs() < 0.025)
            .map(|p| p.with_x(p.x.abs()));
        let target = profile
            .body
            .positions
            .iter()
            .filter(|p| (p.y - y).abs() < 0.02 * height)
            .map(|p| p.with_x(p.x.abs()));
        if let (Some((a, b)), Some(center)) = (bounds(row), middle(target))
            && a.x > 0.004
            && b.x - a.x < 0.13
        {
            *d = (center - pivot - (a + b) * (0.5 * scale))
                .with_y(0.)
                .clamp_length_max(0.135);
        }
    }
    for _ in 0..2 {
        let old = offsets;
        for i in 1..12 {
            offsets[i] = (old[i - 1] + 2. * old[i] + old[i + 1]) * 0.25;
        }
    }
    let measure = |sign: f64| -> Option<(Arm, f64, bool)> {
        let side = || {
            points
                .iter()
                .filter(|p| p.x * sign > 0. && p.y > -cuff)
                .map(|p| p.with_x(p.x.abs()))
        };
        let x = side().map(|v| v.x).reduce(f64::max)?;
        if !(0.205..0.68).contains(&x) {
            return None;
        }
        let end = middle(side().filter(|p| p.x > x - 0.058))?;
        // A T-pose has horizontal cuffs at shoulder level. Require a
        // substantial reach on both sides before treating these as arms.
        if end.y > -0.18 && x < if off_center { 0.25 } else { 0.30 } {
            return None;
        }
        let horizontal =
            grounded && !head && !off_center && end.y > -0.15 && (0.34..0.485).contains(&x);
        let shoulder = if horizontal {
            let cap = middle(
                side().filter(|v| (v.x - 0.155).abs() < 0.035 && (v.y - end.y).abs() < 0.07),
            )?;
            DVec3::new(0.094, cap.y, cap.z)
        } else {
            shoulder
        };
        let axis = (end - shoulder).try_normalize()?;
        let section = || side().filter(|p| p.x > x - 0.068 && p.x > 0.15);
        let reach = section()
            .map(|p| (p - shoulder).dot(axis))
            .reduce(f64::max)?;
        let tip = middle(section().filter(|p| (p - shoulder).dot(axis) > reach - 0.044))?;
        let delta = tip - shoulder;
        let length = delta.length();
        if !(if off_center { 0.14 } else { 0.18 }..0.60).contains(&length) {
            return None;
        }
        let direction = delta / length;
        let mid = middle(side().filter(|p| {
            let v = p - shoulder;
            p.x > 0.14
                && (v.dot(direction) - length * 0.50).abs() < 0.025
                && (v - direction * v.dot(direction)).length() < 0.088
        }))
        .or_else(|| brim.then_some(shoulder + 0.5 * delta))?;
        let bow = mid - shoulder;
        let tube = Tube {
            direction,
            length,
            shoulder,
            bow: (bow - direction * bow.dot(direction)).clamp_length_max(0.065),
        };
        let mut target = joints(profile, sign)?;
        if (length > 0.42 || tip.x > 0.415) && !narrow {
            let suffix = if sign > 0. {
                "middle_03_l"
            } else {
                "middle_03_r"
            };
            if let Some(b) = profile.rig.0.iter().find(|b| b.name == suffix) {
                target[2] = b.bind.w_axis.truncate() * DVec3::new(sign, 1., 1.);
            }
        }
        let arm = Arm::new(tube, target, scale, height, pattern.cuff)?;
        Some((arm, tip.y, horizontal))
    };
    let pair = measure(-1.)
        .zip(measure(1.))
        .filter(|((a, y, _), (b, z, _))| {
            (a.tube.length - b.tube.length).abs() < 0.075
                || (off_center && *y > -0.145 && *z > -0.145 && (y - z).abs() < 0.035)
        });
    // On horizontal sleeves the shoulder section can lie well behind
    // the collar. Align the neck opening before any nearest-face push
    // can pull opposite edges through the neck in different directions.
    let collar = pair
        .as_ref()
        .and_then(|((_, _, right), (_, _, left))| {
            if !(*right && *left) {
                return None;
            }
            let (lo, hi) = bounds(
                points
                    .iter()
                    .copied()
                    .filter(|v| v.x.abs() < 0.064 && (-0.036..-0.012).contains(&v.y)),
            )?;
            let depth = (hi.z - lo.z) * scale;
            if !(0.045 * height..0.115 * height).contains(&depth) || lo.x > -0.024 || hi.x < 0.024 {
                return None;
            }
            let source = pivot + (lo + hi) * (0.5 * scale);
            let neck = middle(profile.body.positions.iter().copied().filter(|v| {
                (v.y - source.y).abs() < 0.009 * height && v.x.abs() < 0.034 * height
            }))?;
            let offset = neck.z - source.z;
            (0.020 * height..0.053 * height)
                .contains(&offset)
                .then_some(offset)
        })
        .unwrap_or(0.);
    // A long diagonal cloak can extend behind a detached glove. Only
    // expand the cuff band for sleeves that hang close to both flanks.
    let hanging_cuffs =
        grounded && !head && points.iter().all(|v| v.y <= -cuff || v.x.abs() < 0.32);
    let gauntlets = if paired {
        ground::gauntlets(&points, &topology.components, profile)
    } else {
        None
    };
    // Only the width of the upper part matters here. A flared skirt
    // can be much wider than both sleeves combined.
    let fixed = if pair.is_some()
        && (narrow
            || (grounded && !head && points.iter().all(|p| p.y <= -cuff || p.x.abs() < 0.24)))
    {
        ground::lower_panels(&points, &topology.components, narrow)
    } else {
        Vec::new()
    };
    for (i, p) in points.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let mut core = pivot + *p * scale;
        core.z += collar * ramp(-0.15, -0.032, p.y) * ramp(0.13, 0.048, p.x.abs());
        if p.y < -0.49 {
            let t = ((-p.y - 0.52) / 0.04).clamp(0., 12.);
            let j = (t as usize).min(11);
            let d = offsets[j].lerp(offsets[j + 1], t - j as f64) * ramp(0.49, 0.625, -p.y);
            core += d * DVec3::new(p.x.signum() * ramp(0., 0.018, p.x.abs()), 1., 1.);
        }
        if let Some(hands) = gauntlets
            && p.x.abs() > 0.21
        {
            let (origin, rot, target) = hands[usize::from(p.x > 0.)];
            core = target + rot * (*p - origin) * scale;
        } else if let Some((right, left)) = &pair
            && !(brim && p.y >= -0.10)
            && !fixed.get(i).copied().unwrap_or(false)
        {
            let sign = if p.x > 0. { 1. } else { -1. };
            let (arm, y, horizontal) = if sign > 0. { left } else { right };
            let q = p.with_x(p.x.abs());
            // Fade toward the centre line and below the cuff rather than
            // rotating the skirt, belt or lower sleeves into each other.
            let cuff_band = if *y > -0.18 {
                0.15
            } else if hanging_cuffs && *y < -0.35 && arm.tube.length > 0.30 {
                0.085 + 0.075 * ramp(0.19, 0.22, q.x)
            } else {
                0.085
            };
            let weight = if grounded
                && !head
                && !off_center
                && *y > -0.15
                && (0.21..0.37).contains(&arm.tube.length)
            {
                ramp(0.053, 0.129, q.x) * ramp(*y - 0.164, *y - 0.067, q.y)
            } else if fixed.is_empty() {
                (if narrow {
                    ramp(0.172, 0.216, q.x)
                } else {
                    ramp(0.098, 0.158, q.x)
                }) * ramp(*y - cuff_band, *y - cuff_band + 0.066, q.y)
                    * ramp(
                        if narrow { 0.23 } else { 0.16 },
                        if narrow { 0.125 } else { 0.085 },
                        q.distance(
                            shoulder + arm.tube.direction * (q - shoulder).dot(arm.tube.direction),
                        ),
                    )
            } else if narrow {
                ramp(0.10, 0.34, -q.y)
            } else {
                ramp(0.09, 0.24, -q.y)
            };
            // Drop the sleeve without flattening its cross section against
            // the elbow. Keep the shoulder seam and cuff length anchored.
            let ease = if *horizontal && (0.21..0.37).contains(&arm.tube.length) {
                1. + 0.18 * ramp(0.06, 0.19, q.x)
            } else {
                1.
            };
            let dst = arm.map(q, scale * ease) * DVec3::new(sign, 1., 1.);
            core = core.lerp(dst, weight);
        }
        *p = core;
    }
    if !fixed.is_empty() && ankles.is_some() {
        ground::trim(profile, &topology, &mut points, height, ground.y, stop)?;
    }
    Ok(points)
}

// Some sets are exported in an unposed stance, with loose sleeves lying
// next to the skirt. A side view can overlap the two completely. Use the
// actual panel connectivity and only accept a left/right pair.
fn hanging(
    profile: &Profile,
    topology: &ad_geometry::Topology,
    points: &[DVec3],
    pattern: Pattern,
    height: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let mut sleeves = [None, None];
    for (index, ids) in topology.components.iter().enumerate() {
        let Some((a, b)) = bounds(ids.iter().map(|&i| points[i])) else {
            continue;
        };
        let center = (a + b) * 0.5;
        let size = b - a;
        if b.y > -0.19
            && a.y < -0.56
            && a.y > -0.86
            && center.x.abs() > 0.125
            && size.x.max(size.z) < 0.36
        {
            let slot = &mut sleeves[usize::from(center.x > 0.)];
            if slot.is_some() {
                return Ok(None);
            }
            *slot = Some((index, center, a.y, b.y));
        }
    }
    let [Some(right), Some(left)] = sleeves else {
        return Ok(None);
    };
    let axis = left.1 - right.1;
    let turn = DMat3::from_rotation_y(axis.z.atan2(axis.x));
    let center = (right.1 + left.1).with_y(0.) * 0.5;
    let mut aligned = points
        .iter()
        .map(|p| turn * (*p - center))
        .collect::<Vec<_>>();
    let mut slot = vec![None; points.len()];
    let mut frames = Vec::new();
    for (s, (idx, _, low, high)) in [right, left].into_iter().enumerate() {
        let sign = if s == 0 { -1. } else { 1. };
        let Some([root, elbow, wrist]) = joints(profile, sign) else {
            return Ok(None);
        };
        let side = || {
            topology.components[idx]
                .iter()
                .map(|&i| aligned[i].with_x(aligned[i].x.abs()))
        };
        let Some(end) = middle(side().filter(|p| p.y < low + 0.048)) else {
            return Ok(None);
        };
        let Some(start) = middle(side().filter(|p| p.y > high - 0.09)) else {
            return Ok(None);
        };
        let span = wrist - root;
        let cuff = end - DVec3::Y * 0.040;
        let delta = cuff - start;
        if delta.length() < 0.28 || delta.x.abs() > 0.26 {
            return Ok(None);
        }
        let Some(r) = frame(span.normalize()).zip(frame(delta.normalize())) else {
            return Ok(None);
        };
        let scale = (span.length() / delta.length()).clamp(height * 0.40, height * 0.66);
        frames.push((
            root,
            elbow,
            wrist,
            start,
            delta,
            r.0 * r.1.transpose(),
            scale,
            sign,
        ));
        for (i, ids) in topology.components.iter().enumerate() {
            let Some((a, b)) = bounds(ids.iter().map(|&i| aligned[i])) else {
                continue;
            };
            let mid = (a + b) * 0.5;
            if i == idx
                || (mid.x * sign > 0.
                    && mid.with_x(mid.x.abs()).distance(cuff) < 0.11
                    && (b - a).max_element() < 0.20)
            {
                for &j in ids {
                    slot[j] = Some(s);
                }
            }
        }
    }
    let scale = (frames[0].6 + frames[1].6) * 0.5;
    let pivot = DVec3::new(0., height * pattern.high, -0.01);
    for (i, p) in aligned.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let mut core = pivot + *p * scale;
        if let Some(s) = slot[i] {
            let (root, elbow, wrist, start, delta, rotation, scale, sign) = frames[s];
            let diff = p.with_x(p.x.abs()) - start;
            let u = diff.dot(delta) / delta.length_squared();
            let axis = root.lerp(wrist, u)
                + (elbow - root.lerp(wrist, 0.5)) * (4. * u * (1. - u)).clamp(0., 1.).powi(2);
            let dst = axis + rotation * (diff - delta * u) * scale;
            core = core.lerp(dst * DVec3::new(sign, 1., 1.), ramp(-0.02, 0.27, u));
        }
        *p = core;
    }
    Ok(Some(aligned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_isolated_trim_or_a_single_arm_cannot_trigger_sleeve_weights() {
        let joint = |_| Some([DVec3::ZERO, DVec3::X * 0.3, DVec3::X * 0.55]);
        let mut points = vec![DVec3::new(-0.4, 0., 0.); 10];
        points.push(DVec3::new(0.4, 0., 0.));
        assert!(!covers_forearms(&points, joint));
        points.extend((1..=5).map(|i| DVec3::new(0.4, 0.01 * f64::from(i), 0.)));
        assert!(covers_forearms(&points, joint));
        assert!(!covers_forearms(&points, |_| None));
    }

    #[test]
    fn a_low_wide_neckline_needs_a_short_panel_and_set_back_sleeves() {
        let mut points = vec![];
        for x in [-0.12, 0.12] {
            for z in [-0.3, 0.3] {
                for y in [-0.52, -0.05] {
                    points.push(DVec3::new(x, y, z));
                }
            }
        }
        let drop = |p: &[DVec3], z, hem| neckline_drop(p, z, 0.6, hem);
        assert_eq!(drop(&points, -0.16, 0.7), Some(0.05));
        assert_eq!(drop(&points, 0., 0.7), None);
        assert_eq!(drop(&points, -0.16, 1.3), None);
        assert_eq!(drop(&points[0..4], -0.16, 0.7), None);
        points.push(DVec3::new(0., 0.06, 0.11));
        assert_eq!(drop(&points, -0.16, 0.7), None);
    }

    #[test]
    fn broad_shoulders_do_not_drag_a_short_sleeved_hem_below_the_hip() {
        let fit = |width, short, hem| limit_hem(0.368, width, short, hem, 0.68);
        assert!((fit(0.205, 0.90, 2.35) * 2.35 - 0.68).abs() < 1e-10);
        assert_eq!(fit(0.165, 0.90, 2.35), 0.368);
        assert_eq!(fit(0.205, 0., 2.35), 0.368);
        assert_eq!(fit(0.205, 0.90, 1.3), 0.368);
        assert!((0.29..0.368).contains(&fit(0.19, 0.90, 2.35)));
    }

    #[test]
    fn only_a_default_full_body_fit_can_choose_a_shorter_hem() {
        let automatic = Pattern {
            cut: super::super::Cut::Outfit,
            low: 0.052,
            high: 0.879,
            cuff: 0.58,
            match_rise: false,
            turns: 0,
            straighten: 0.,
            pose: None,
            sleeve_weights: false,
            skip_correction: false,
        };
        assert!(default_length(automatic));
        for manual in [
            Pattern {
                low: 0.07,
                ..automatic
            },
            Pattern {
                high: 0.87,
                ..automatic
            },
            Pattern {
                cuff: 0.677,
                ..automatic
            },
            Pattern {
                turns: 4,
                ..automatic
            },
            Pattern {
                straighten: 1.,
                ..automatic
            },
            Pattern {
                skip_correction: true,
                ..automatic
            },
        ] {
            assert!(!default_length(manual));
        }
    }

    #[test]
    fn an_inseam_or_an_ankle_length_outfit_is_not_a_short_skirt() {
        let mut points = vec![
            DVec3::Y,
            DVec3::new(-0.56, 0.48, 0.),
            DVec3::new(0.56, 0.48, 0.),
        ];
        for y in [0., 0.13, 0.22] {
            for x in [-0.19, 0., 0.19] {
                for z in [-0.11, 0.11] {
                    points.push(DVec3::new(x, y, z));
                }
            }
        }
        assert!(short_skirt(&points));
        points[0].y = 1.5;
        assert!(!short_skirt(&points));
        points[0].y = 1.;
        for p in &mut points {
            if p.x == 0. && p.y < 0.2 {
                p.x = p.z.signum() * 0.035;
            }
        }
        assert!(!short_skirt(&points));
    }

    #[test]
    fn shorter_fit_must_recover_both_cuffs_without_losing_the_torso() {
        let mut original = OutfitScore {
            far: 20,
            cuffs: [18, 0],
            cost: 5.,
            ..Default::default()
        };
        assert!(!original.overextended());
        original.cuffs = [9, 9];
        assert!(original.overextended());
        let mut trial = OutfitScore {
            torso_count: 100,
            torso_cost: 0.05,
            cost: 3.9,
            ..Default::default()
        };
        assert!(!trial.resolves(original));
        trial.cost = 1.4;
        assert!(trial.resolves(original));
        trial.torso_cost = 0.6;
        assert!(!trial.resolves(original));
        trial.torso_cost = 0.05;
        trial.far = 1;
        assert!(!trial.resolves(original));
    }
}
