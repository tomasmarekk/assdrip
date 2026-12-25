//! Register shirts exported with arms down. Coordinates below are in
//! garment heights, with depth measured downwards from the collar.
//! Fit to the shoulder and elbow without stretching the side seams.
use super::super::{Oval, STEPS, Sections, divide, sides};
use super::*;

struct Band {
    cut: f64,
    center: DVec3,
}

fn sample(sections: &Sections, sign: f64, depth: f64) -> Option<Band> {
    let row = sections.at(1. - depth);
    let (cut, gap) = divide(row, sign, 0.175, 0.46)?;
    if gap < 0.010 || cut - gap * 0.5 < 0.145 {
        return None;
    }
    let oval = Oval::new(sides(row, sign).filter(|p| p.x > cut))?;
    if !(0.032..0.130).contains(&oval.radius.x)
        || !(0.034..0.16).contains(&oval.radius.y)
        || !(0.25..0.67).contains(&oval.mid.x)
    {
        return None;
    }
    Some(Band {
        cut,
        center: DVec3::new(oval.mid.x, -depth, oval.mid.y),
    })
}

struct Channel {
    cut: Vec<f64>,
    elbow: DVec3,
    cuff: DVec3,
}

impl Channel {
    fn new(sections: &Sections, sign: f64) -> Option<Self> {
        let bands = (0..STEPS)
            .filter_map(|i| {
                let depth = i as f64 / STEPS as f64;
                if !(0.32..0.94).contains(&depth) {
                    return None;
                }
                sample(sections, sign, depth).map(|s| (i, s))
            })
            .collect::<Vec<_>>();
        let (_, a) = bands.first()?;
        let (last, b) = bands.last()?;
        // A belt or pocket cannot establish the sleeve direction.
        // Require a continuous span from the elbow to near the wrist.
        if bands.len() < STEPS / 8
            || b.center.y > -0.69
            || a.center.y < -0.65
            || a.center.y - b.center.y < 0.13
        {
            return None;
        }
        let mut cut = vec![a.cut; STEPS + 1];
        for [(lo, u), (hi, v)] in bands.array_windows() {
            for (j, p) in cut[*lo..=*hi].iter_mut().enumerate() {
                *p = u.cut + (v.cut - u.cut) * (j as f64 / (hi - lo) as f64);
            }
        }
        cut[*last..].fill(b.cut);
        let mean = |at: f64| {
            let mut center = DVec3::ZERO;
            let mut n = 0.;
            for (_, band) in &bands {
                if (band.center.y - at).abs() <= 0.045 {
                    center += band.center;
                    n += 1.;
                }
            }
            (n >= 3.).then(|| center / n)
        };
        let elbow = mean(a.center.y.min(-0.56))?;
        let cuff = mean(b.center.y + 0.030)?;
        (elbow.y - cuff.y > 0.080).then_some(Self { cut, elbow, cuff })
    }

    fn amount(&self, p: DVec3) -> f64 {
        let depth = (-p.y).clamp(0., 1.);
        let at = depth * STEPS as f64;
        let i = (at as usize).min(STEPS - 1);
        let cut = self.cut[i] + (self.cut[i + 1] - self.cut[i]) * (at - i as f64);
        let width = 0.004 + 0.135 * ramp(0.55, 0.22, depth);
        ramp(cut - width, cut + width, p.x)
    }
}

// Scale the radial part uniformly with the garment. Only the axial
// component changes length to meet the next joint.
struct Segment {
    source: DVec3,
    target: DVec3,
    rotation: DMat3,
    correction: DVec3,
    axis: DVec3,
}

impl Segment {
    fn new(source: DVec3, to: DVec3, target: DVec3, end: DVec3, scale: f64) -> Option<Self> {
        let delta = to - source;
        let axis = delta.try_normalize()?;
        let rotation = frame((end - target).try_normalize()?)? * frame(axis)?.transpose() * scale;
        Some(Self {
            source,
            target,
            rotation,
            axis,
            correction: (end - target - rotation * delta) / delta.length(),
        })
    }

    fn map(&self, p: DVec3) -> DVec3 {
        let v = p - self.source;
        self.target + self.rotation * v + self.correction * v.dot(self.axis)
    }
}

struct Limb {
    path: Channel,
    upper: Segment,
    lower: Segment,
}

impl Limb {
    fn new(path: Channel, joints: [DVec3; 3], shoulder: DVec3, scale: f64) -> Option<Self> {
        let [root, elbow, wrist] = joints;
        let t = (shoulder.y - path.elbow.y) / (shoulder.y - path.cuff.y + 0.055);
        let hinge = elbow.lerp(wrist, ((t - 0.53) * 2.).clamp(0., 0.46));
        let end = elbow.lerp(wrist, 0.88);
        Some(Self {
            upper: Segment::new(shoulder, path.elbow, root, hinge, scale)?,
            lower: Segment::new(path.elbow, path.cuff, hinge, end, scale)?,
            path,
        })
    }

    fn place(&self, p: DVec3, panel: DVec3, arm: Option<bool>) -> DVec3 {
        let bend = ramp(0.10, -0.10, p.y - self.path.elbow.y);
        let sleeve = self.upper.map(p).lerp(self.lower.map(p), bend);
        let base = self.path.amount(p);
        let weight = if let Some(outer) = arm {
            let broad = ramp(0.102, 0.358, p.x);
            let at_top = broad + 0.25 * (base - broad);
            let target = if outer { 1. } else { 0. };
            at_top + (target - at_top) * ramp(0.46, 0.64, -p.y)
        } else {
            base
        };
        panel.lerp(sleeve, weight)
    }
}

pub(in crate::studio::pattern) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let Some((lo, hi)) = bounds(mesh.positions.iter().copied()) else {
        return Ok(None);
    };
    let span = hi - lo;
    let up = if span.z > span.y * 1.35 {
        DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)
    } else {
        DMat3::IDENTITY
    };
    let size = (up * span).abs();
    if size.y < 1e-8
        || !(0.58..1.55).contains(&(size.x / size.y))
        || !(0.22..0.75).contains(&(size.z / size.y))
    {
        return Ok(None);
    }
    let mut work = mesh.clone();
    for p in &mut work.positions {
        *p = up * *p;
    }
    for flipped in [false, true] {
        if flipped {
            for p in &mut work.positions {
                *p *= DVec3::new(1., -1., -1.);
            }
        }
        let sections = Sections::new(&work, stop)?;
        let collar = sections
            .at(0.94)
            .iter()
            .map(|p| p.x.abs())
            .fold(0., f64::max);
        // A short sleeve selection must never acquire a wrist target.
        if pattern.cuff <= 0.64
            && collar < 0.255
            && let (Some(a), Some(b)) = (Channel::new(&sections, -1.), Channel::new(&sections, 1.))
            && (a.cuff.y - b.cuff.y).abs() < 0.095
        {
            return project(
                profile,
                &work,
                pattern,
                &sections,
                ([a, b], Vec::new()),
                stop,
            );
        }
        if pattern.cuff <= 0.64
            && collar < 0.205
            && let Some(data) = separate(&work, &sections, stop)?
        {
            return project(profile, &work, pattern, &sections, data, stop);
        }
        if let Some(short) = short(profile, &work, pattern, &sections, stop, true)? {
            return Ok(Some(short));
        }
    }
    Ok(None)
}

// A torso can lie several centimetres behind the character origin.
// Sample the waist and upper chest away from the arms. Preserve the
// existing loose drape when the nominal mid-plane is already accurate.
struct Torso {
    z: f64,
    width: f64,
    depth: f64,
    pull: f64,
}
impl Torso {
    fn new(points: &[DVec3], floor: f64, height: f64, fallback: f64) -> Self {
        let normal = Self {
            z: fallback * height,
            width: 1.,
            depth: 1.,
            pull: 0.18,
        };
        let centre = |h: f64| {
            bounds(points.iter().copied().filter(|v| {
                ((v.y - floor) / height - h).abs() < 0.012 && v.x.abs() < 0.064 * height
            }))
        };
        let (Some((a, b)), Some((c, d))) = (centre(0.62), centre(0.76)) else {
            return normal;
        };
        let z = 0.25 * (a.z + b.z + c.z + d.z);
        let breadth = (b.z - a.z + d.z - c.z) / (2. * height);
        if (z - normal.z).abs() < 0.019 * height || !(0.07..0.23).contains(&breadth) {
            return normal;
        }
        // Bound both multipliers. Keep the arm centre lines and length
        // independent of thickness, then ease the wider panel to the body.
        let scale = breadth / 0.115;
        Self {
            z,
            width: scale.clamp(0.95, 1.08),
            depth: scale.clamp(0.92, 1.15),
            pull: 0.37,
        }
    }
    fn map(&self, v: DVec3) -> DVec3 {
        v * DVec3::new(self.width, 1., self.depth)
    }
}

fn project(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    sections: &Sections,
    (mut channels, arms): ([Channel; 2], Vec<bool>),
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let Some((bottom, top)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = top.y - bottom.y;
    let backwards = channels.iter().map(|c| c.cuff.z - c.elbow.z).sum::<f64>() < -0.035;
    let turn = if backwards {
        channels.swap(0, 1);
        for c in &mut channels {
            c.elbow.z = -c.elbow.z;
            c.cuff.z = -c.cuff.z;
        }
        DVec3::new(-1., 1., -1.)
    } else {
        DVec3::ONE
    };
    let Some(chest) = Oval::new(
        sections
            .at(0.66)
            .iter()
            .copied()
            .filter(|p| p.x.abs() < 0.16),
    ) else {
        return Ok(None);
    };
    let chest_z = chest.mid.y * turn.z;
    let scale = height * (pattern.high - pattern.low + 0.035);
    let torso = Torso::new(&profile.body.positions, bottom.y, height, 0.015);
    let pivot = DVec3::new(
        0.,
        bottom.y + height * (pattern.high + 0.04),
        torso.z - chest_z * scale * torso.depth,
    );
    let shoulder = DVec3::new(0.23, -0.21, chest_z - 0.037);
    let [a, b] = channels;
    let make = |path, sign| Limb::new(path, joints(profile, sign)?, shoulder, scale);
    let (Some(left), Some(right)) = (make(a, -1.), make(b, 1.)) else {
        return Ok(None);
    };
    let mut result = Vec::with_capacity(mesh.positions.len());
    for (i, p) in mesh.positions.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let q = turn * ((*p - sections.origin) / sections.height - DVec3::Y);
        let (limb, sign) = if q.x > 0. { (&right, 1.) } else { (&left, -1.) };
        let reflect = DVec3::new(sign, 1., 1.);
        let v = q * reflect;
        result.push(limb.place(v, pivot + torso.map(v * scale), arms.get(i).copied()) * reflect);
    }
    Ok(Some((result, torso.pull)))
}

// Short cuffs can both end above the underarm. Their opening is tilted,
// so estimate its centre from a band at the outer edge, not the last row.
fn short(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    sections: &Sections,
    stop: &AtomicBool,
    align: bool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let source = || {
        mesh.positions
            .iter()
            .map(|&p| (p - sections.origin) / sections.height - DVec3::Y)
    };
    let extent = |depth: f64| {
        sections
            .at(1. - depth)
            .iter()
            .map(|p| p.x.abs())
            .fold(0., f64::max)
    };
    let waist = extent(0.66).max(extent(0.59));
    let outer = source().map(|p| p.x.abs()).fold(0., f64::max);
    if !(0.145..0.39).contains(&waist) || outer < waist * 1.28 || extent(0.85) > outer * 0.815 {
        return Ok(None);
    }
    let tip = |sign: f64| {
        let (a, b) = bounds(
            source()
                .filter(|p| p.x * sign > 0.85 * outer)
                .map(|p| p.with_x(p.x * sign)),
        )?;
        (a.y > -0.56 && b.y < -0.01 && b.y - a.y > 0.055 && b.z - a.z > 0.063)
            .then_some((a + b) * 0.5)
    };
    let (Some(mut a), Some(mut b)) = (tip(-1.), tip(1.)) else {
        return Ok(None);
    };
    // A yawed shirt has two equally tilted sleeve caps. Rotate the
    // garment in its own space before measuring the chest and neckline.
    if align && (a.z - b.z).abs() > 0.10 && (a.y - b.y).abs() < 0.060 {
        let angle = (b.z - a.z).atan2(a.x + b.x);
        if angle.abs() < 0.52 {
            let rotate = DMat3::from_rotation_y(angle);
            let mut work = mesh.clone();
            for p in &mut work.positions {
                *p = rotate * *p;
            }
            return short(
                profile,
                &work,
                pattern,
                &Sections::new(&work, stop)?,
                stop,
                false,
            );
        }
    }
    if (a - b).length() > 0.115 {
        return Ok(None);
    }
    let mut cuff = Vec::new();
    if a.y.min(b.y) < -0.24
        && let Some(([u, v], map)) = hems(mesh, &source().collect::<Vec<_>>(), stop)?
    {
        a = u;
        b = v;
        cuff = map;
    }
    let Some((bottom, top)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = top.y - bottom.y;
    let Some(chest) = Oval::new(
        sections
            .at(0.62)
            .iter()
            .copied()
            .filter(|p| p.x.abs() < 0.16),
    ) else {
        return Ok(None);
    };
    let neck = |side: f64| {
        source()
            .filter(|p| p.x.abs() < 0.064 && (p.z - chest.mid.y) * side > 0.052)
            .map(|p| p.y)
            .fold(-1., f64::max)
    };
    let backwards = neck(-1.) + 0.021 < neck(1.);
    let turn = if backwards {
        DVec3::new(-1., 1., -1.)
    } else {
        DVec3::ONE
    };
    let center = chest.mid.y * turn.z;
    let torso = Torso::new(&profile.body.positions, bottom.y, height, 0.010);
    let scale = (height * (pattern.high - pattern.low - 0.017)).clamp(0.30 * height, 0.44 * height);
    let pivot = DVec3::new(
        0.,
        bottom.y + height * (pattern.high + 0.015),
        torso.z - center * scale * torso.depth,
    );
    let shoulder = DVec3::new(0.215, -0.165, center - 0.035);
    let make = |tip: DVec3, sign: f64| {
        let [root, elbow, _] = joints(profile, sign)?;
        let end = tip.with_z(tip.z * turn.z);
        let reach = (end - shoulder).length() * scale;
        let target = root + (elbow - root).try_normalize()? * reach;
        Segment::new(shoulder, end, root, target, scale)
    };
    let (Some(left), Some(right)) = (
        make(if backwards { b } else { a }, -1.),
        make(if backwards { a } else { b }, 1.),
    ) else {
        return Ok(None);
    };
    let mut result = Vec::with_capacity(mesh.positions.len());
    for (i, p) in source().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let q = p * turn;
        let (limb, sign) = if q.x > 0. { (&right, 1.) } else { (&left, -1.) };
        let reflect = DVec3::new(sign, 1., 1.);
        let v = q * reflect;
        let weight = ramp(waist - 0.095, waist + 0.091, v.x) * ramp(-0.57, -0.31, v.y);
        let weight = weight.max(cuff.get(i).copied().unwrap_or(0.));
        result.push((pivot + torso.map(v * scale)).lerp(limb.map(v), weight) * reflect);
    }
    Ok(Some((result, torso.pull)))
}

// Padded sleeves may overlap the side seams in every horizontal slice.
// Follow edges below the armpits to keep the outer shell and lining
// together even when a sleeve and pocket overlap in projection.
fn separate(
    mesh: &Mesh,
    sections: &Sections,
    stop: &AtomicBool,
) -> Result<Option<([Channel; 2], Vec<bool>)>> {
    let points = mesh
        .positions
        .iter()
        .map(|&p| (p - sections.origin) / sections.height - DVec3::Y)
        .collect::<Vec<_>>();
    let mut parent = super::super::contour::seam_parents(&mesh.positions);
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|id| id.0 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if points[u].y.max(points[v].y) > -0.46 {
                continue;
            }
            let x = root(&mut parent, u);
            let y = root(&mut parent, v);
            parent[x.max(y)] = x.min(y);
        }
    }
    let mut width = vec![(f64::INFINITY, 0_f64); points.len()];
    for (i, p) in points.iter().enumerate() {
        let id = root(&mut parent, i);
        parent[i] = id;
        width[id].0 = width[id].0.min(p.x.abs());
        width[id].1 = width[id].1.max(p.x.abs());
    }
    let arms = parent
        .iter()
        .map(|&id| {
            let (lo, hi) = width[id];
            lo > 0.116 && hi > 0.31 && lo + hi > 0.526
        })
        .collect::<Vec<_>>();
    let channel = |sign: f64| {
        let center = |depth: f64| {
            let (lo, hi) = bounds(points.iter().zip(&arms).filter_map(|(&p, &arm)| {
                (arm && p.x * sign > 0. && (p.y + depth).abs() < 0.042)
                    .then_some(p.with_x(p.x * sign))
            }))?;
            let span = hi - lo;
            let mid = (lo + hi) * 0.5;
            (span.y > 0.06
                && (0.08..0.25).contains(&span.x)
                && (0.07..0.30).contains(&span.z)
                && mid.x > 0.24)
                .then_some(mid)
        };
        let elbow = center(0.61)?;
        let cuff = center(0.887)?;
        (cuff.x > elbow.x - 0.045).then_some(Channel {
            cut: vec![(elbow.x - 0.079).max(0.175); STEPS + 1],
            elbow,
            cuff,
        })
    };
    let (Some(a), Some(b)) = (channel(-1.), channel(1.)) else {
        return Ok(None);
    };
    if (a.elbow - b.elbow).length() > 0.08 || (a.cuff - b.cuff).length() > 0.11 {
        return Ok(None);
    }
    Ok(Some(([a, b], arms)))
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

// Follow an open hem through UV splits. A downward pointing short
// sleeve has a nearly horizontal rim well below its widest point.
fn hems(
    mesh: &Mesh,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<([DVec3; 2], Vec<f64>)>> {
    let seam = super::super::contour::seam_parents(&mesh.positions);
    let mut edges = Vec::with_capacity(mesh.faces.len() * 3);
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|id| seam[id.0 as usize]);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if u != v {
                edges.push((u.min(v), u.max(v)));
            }
        }
    }
    edges.sort_unstable();
    let mut paths = seam.clone();
    for pair in edges.chunk_by(|x, y| x == y) {
        if let &[(u, v)] = pair {
            let a = root(&mut paths, u);
            let b = root(&mut paths, v);
            paths[a.max(b)] = a.min(b);
        }
    }
    let mut boxes = std::collections::BTreeMap::new();
    for (i, &p) in points.iter().enumerate() {
        let j = root(&mut paths, i);
        paths[i] = j;
        if i == j && i == seam[i] {
            continue;
        }
        let (lo, hi) = boxes.entry(j).or_insert((points[j], points[j]));
        *lo = lo.min(p);
        *hi = hi.max(p);
    }
    let find = |sign: f64| {
        boxes
            .iter()
            .filter_map(|(&k, &(lo, hi))| {
                let mid = (lo + hi) * 0.5;
                let size = hi - lo;
                (mid.x * sign > 0.26
                    && (-0.56..-0.31).contains(&mid.y)
                    && (0.105..0.245).contains(&size.x)
                    && (0.095..0.26).contains(&size.z)
                    && size.y < 0.124)
                    .then_some((k, mid.with_x(mid.x * sign)))
            })
            .max_by(|a, b| b.1.y.total_cmp(&a.1.y))
    };
    let (Some((ia, a)), Some((ib, b))) = (find(-1.), find(1.)) else {
        return Ok(None);
    };
    if a.distance(b) > 0.105 {
        return Ok(None);
    }
    let mut distance = paths
        .iter()
        .map(|&id| if id == ia || id == ib { 0. } else { 0.20_f64 })
        .collect::<Vec<_>>();
    edges.dedup();
    for _ in 0..24 {
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut changed = false;
        for &(u, v) in edges.iter().chain(edges.iter().rev()) {
            if distance[u] == distance[v] {
                continue;
            }
            let d = points[u].distance(points[v]);
            if distance[u] > distance[v] + d {
                distance[u] = distance[v] + d;
                changed = true;
            }
            if distance[v] > distance[u] + d {
                distance[v] = distance[u] + d;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(Some((
        [a, b],
        seam.iter()
            .map(|&k| ramp(0.20, 0.038, distance[k]))
            .collect(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn chest_centre_follows_the_wearer_without_scaling_length_or_following_arms() {
        let mut points = vec![];
        for h in [0.62, 0.76] {
            for z in [-0.07, 0.07] {
                points.push(DVec3::new(0., 2. * h, 2. * z));
                points.push(DVec3::new(0.45, 2. * h, 0.70));
            }
        }
        let default = Torso::new(&points, 0., 2., 0.015);
        assert_eq!(default.map(DVec3::ONE), DVec3::ONE);
        for p in &mut points {
            p.z -= 0.075;
        }
        let shifted = Torso::new(&points, 0., 2., 0.015);
        assert!((shifted.z + 0.075).abs() < 1e-10);
        assert_eq!(shifted.map(DVec3::ONE), DVec3::new(1.08, 1., 1.15));
        assert_eq!(Torso::new(&points[..4], 0., 2., 0.015).z, 0.03);
    }

    #[test]
    fn bending_a_vertical_sleeve_does_not_scale_the_cuff_with_the_arm_length() {
        let shoulder = DVec3::new(0.2, -0.2, 0.);
        let cuff = shoulder - DVec3::Y * 0.64;
        let start = DVec3::new(0.14, 1.4, -0.02);
        let end = DVec3::new(0.43, 1.0, 0.16);
        let bend = Segment::new(shoulder, cuff, start, end, 0.65).unwrap();
        assert!(bend.map(shoulder).abs_diff_eq(start, 1e-10));
        assert!(bend.map(cuff).abs_diff_eq(end, 1e-10));
        for axis in [DVec3::X, DVec3::Z] {
            let radial = bend.map(cuff + axis * 0.08) - end;
            assert!((radial.length() - 0.052).abs() < 1e-10);
            assert!(radial.dot(end - start).abs() < 1e-10);
        }
    }

    #[test]
    fn a_torso_and_a_pocket_are_not_a_full_sleeve() {
        let mut sections = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows: vec![vec![]; STEPS + 1],
        };
        for i in 0..=STEPS {
            let row = &mut sections.rows[i];
            for x in 0..=22 {
                row.push(glam::DVec2::new(0.01 * x as f64, 0.));
            }
            if (10..=55).contains(&i) {
                for x in 28..=42 {
                    row.push(glam::DVec2::new(
                        0.01 * x as f64,
                        if x % 2 == 0 { -0.08 } else { 0.08 },
                    ));
                }
            }
        }
        let channel = Channel::new(&sections, 1.).unwrap();
        assert!(channel.amount(DVec3::new(0.29, -0.75, 0.)) > 0.99);
        assert!(channel.amount(DVec3::new(0.22, -0.75, 0.)) < 0.01);
        for row in &mut sections.rows[18..] {
            row.truncate(23);
        }
        assert!(Channel::new(&sections, 1.).is_none());
    }

    #[test]
    fn two_short_cuffs_share_motion_across_uv_splits_but_not_with_the_torso() -> Result<()> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions.clear();
        mesh.faces.clear();
        for side in [-1., 1.] {
            for y in [-0.44, -0.20] {
                for (x, z) in [
                    (-0.08, -0.06),
                    (0.08, -0.06),
                    (0.08, 0.06),
                    (-0.08, 0.06),
                    (-0.08, -0.06),
                ] {
                    mesh.positions.push(DVec3::new(0.33 * side + x, y, z));
                }
            }
            let start = mesh.positions.len() as u32 - 10;
            for i in start..start + 4 {
                for v in [[i, i + 1, i + 5], [i + 1, i + 6, i + 5]] {
                    mesh.faces.push(Face {
                        vertices: v.map(VertexId),
                        slot: 0,
                    });
                }
            }
        }
        let stop = AtomicBool::new(false);
        let (centers, weights) = hems(&mesh, &mesh.positions, &stop)?.unwrap();
        for p in centers {
            assert!(p.abs_diff_eq(DVec3::new(0.33, -0.44, 0.), 1e-10));
        }
        for chunk in weights.chunks_exact(10) {
            assert_eq!(chunk[..5], [1.; 5]);
            assert_eq!(chunk[5..], [0.; 5]);
        }
        assert!(hems(&mesh, &mesh.positions, &AtomicBool::new(true)).is_err());
        mesh.faces.truncate(8);
        assert!(hems(&mesh, &mesh.positions, &stop)?.is_none());
        Ok(())
    }
}
