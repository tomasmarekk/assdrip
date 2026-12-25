//! Interpolate from trusted body triangles, then extend within connected
//! islands. Coincident points on separate panels never create graph edges.
pub mod paint;
pub mod pose;
mod sleeves;
use ad_domain::{BoneId, Influence, Mesh, Skin};
use ad_geometry::{Failure, Hit, Result, Surface, Topology, check, components, normals, solve};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::AtomicBool,
};

pub type Weights = BTreeMap<BoneId, f64>;

pub enum Registration<'a> {
    None,
    Aligned,
    Sleeves(&'a ad_domain::Skeleton),
    Trousers(&'a ad_domain::Skeleton),
}

#[derive(Debug)]
pub struct Transfer {
    pub skin: Skin,
    pub samples: Vec<Hit>,
    pub interpolated: Vec<usize>,
    /// Direct samples outside the nominal range on otherwise unsupported islands.
    pub extended: Vec<usize>,
    /// Points projected onto the explicitly selected outer panel.
    pub linked: Vec<usize>,
    pub loss: Vec<(usize, f64)>,
}

pub fn sample(mesh: &Mesh, hit: Hit) -> Result<Weights> {
    let face = mesh
        .faces
        .get(hit.face.0 as usize)
        .ok_or(Failure::InvalidInput)?;
    if !hit.bary.is_finite()
        || (hit.bary.element_sum() - 1.).abs() > 1e-8
        || hit.bary.min_element() < -1e-10
    {
        return Err(Failure::InvalidInput);
    }
    let mut weights = Weights::new();
    for (id, mix) in face.vertices.iter().zip(hit.bary.to_array()) {
        if mix <= 0. {
            continue;
        }
        for w in mesh.skin.at(*id).ok_or(Failure::InvalidInput)? {
            *weights.entry(w.bone).or_default() += mix * f64::from(w.weight);
        }
    }
    Ok(weights)
}

/// Resolve a budget of K influences, reserving exact fractions for locked bones.
/// Return the fraction lost to truncation before normalization.
pub fn reduce(weights: &Weights, locked: &Weights, limit: usize) -> Result<(Vec<Influence>, f64)> {
    reduce_impl(weights, locked, limit, false)
}

fn reduce_impl(
    weights: &Weights,
    locked: &Weights,
    limit: usize,
    taper: bool,
) -> Result<(Vec<Influence>, f64)> {
    let valid = |&v: &f64| v.is_finite() && v >= -1e-8;
    if !(1..=64).contains(&limit)
        || !weights.values().all(valid)
        || !locked.values().all(|&v| v > 0. && v <= 1.)
        || locked.len() > limit
    {
        return Err(Failure::InvalidInput);
    }
    let remaining = 1. - locked.values().sum::<f64>();
    if remaining < 0. {
        return Err(Failure::InvalidInput);
    }
    let mut free = weights
        .iter()
        .filter(|(k, v)| **v > 1e-12 && !locked.contains_key(k))
        .map(|(&id, &v)| (id, v))
        .collect::<Vec<_>>();
    free.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.cmp(b)));
    let full = free.iter().map(|(_, v)| v).sum::<f64>();
    // Avoid a discontinuous swap of two nearly equal bones at the
    // influence limit. Fade only the tail, without modifying pins or the
    // truncation loss reported for the original weights.
    let cutoff = if taper && limit >= 4 {
        free.get(limit).map(|p| p.1)
    } else {
        None
    };
    free.truncate(limit - locked.len());
    let kept = free.iter().map(|(_, v)| v).sum::<f64>();
    let mut norm = kept;
    if let Some(edge) = cutoff
        && free[0].1 >= 2. * edge
    {
        for (_, v) in &mut free {
            *v *= ((*v - edge) / edge).clamp(0., 1.);
        }
        free.retain(|(_, w)| *w > 1e-12);
        norm = free.iter().map(|(_, v)| v).sum::<f64>();
    }
    if remaining > 0. && kept == 0. {
        return Err(Failure::InvalidInput);
    }
    let mut out: Vec<_> = locked
        .iter()
        .map(|(&bone, &w)| Influence {
            bone,
            weight: w as f32,
        })
        .collect();
    if remaining > 0. {
        for (bone, w) in free {
            out.push(Influence {
                bone,
                weight: (remaining * w / norm) as f32,
            });
        }
    }
    out.sort_by_key(|x| x.bone);
    let loss = if full > 0. {
        remaining * (1. - kept / full)
    } else {
        0.
    };
    Ok((out, loss))
}

fn interpolate(graph: &[Vec<usize>], w: &mut [Weights], stop: &AtomicBool) -> Result<()> {
    let mut missing = vec![];
    let mut map = vec![usize::MAX; graph.len()];
    for group in components(graph) {
        check(stop)?;
        let unknown = group
            .iter()
            .copied()
            .filter(|&i| w[i].is_empty())
            .collect::<Vec<_>>();
        if unknown.is_empty() {
            continue;
        }
        if group.len() == unknown.len() {
            missing.extend(unknown);
            continue;
        }
        let n = unknown.len();
        for (row, &i) in unknown.iter().enumerate() {
            map[i] = row;
        }
        let mut a = vec![vec![]; n];
        let mut boundary = vec![vec![]; n];
        let mut diag = vec![0.; n];
        let mut bones = BTreeSet::new();
        for (row, &i) in unknown.iter().enumerate() {
            diag[row] = graph[i].len() as f64;
            for &j in &graph[i] {
                if map[j] == usize::MAX {
                    boundary[row].push(j);
                    bones.extend(w[j].keys().copied());
                } else {
                    a[row].push(map[j]);
                }
            }
        }
        let mut rhs = vec![0.; n];
        let mut x = vec![0.; n];
        for bone in bones {
            check(stop)?;
            x.fill(0.);
            for (row, known) in boundary.iter().enumerate() {
                rhs[row] = known.iter().filter_map(|&j| w[j].get(&bone)).sum();
            }
            solve(&a, &diag, &rhs, &mut x, 1000, stop)?;
            for (&i, &weight) in unknown.iter().zip(&x) {
                if !weight.is_finite() || weight < -1e-6 {
                    return Err(Failure::NoConvergence);
                }
                if weight > 1e-10 {
                    w[i].insert(bone, weight);
                }
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Failure::Unassigned(missing))
    }
}

pub struct Options<'a> {
    /// Explicit pairs of one vertex on the lining and one on its outer panel.
    pub lining: &'a [(usize, usize)],
    pub limit: usize,
    pub distance_m: f64,
    pub pinned: &'a BTreeMap<usize, Weights>,
}
pub fn transfer(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_impl(body, garment, options, Registration::None, false, stop)
}

/// A registered garment may contain isolated, reversed lining and trim.
/// For this case use the nearest unambiguous samples on either side of the
/// fabric. Preserve the selected transfer distance and explicit lining rules.
pub fn transfer_registered(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_impl(body, garment, options, Registration::Aligned, false, stop)
}

/// Bind an aligned sleeved garment to both surfaces of the armhole. Falls
/// back to registered transfer on rigs without identifiable arm influences.
pub fn transfer_sleeves(
    body: &Mesh,
    rig: &ad_domain::Skeleton,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_impl(
        body,
        garment,
        options,
        Registration::Sleeves(rig),
        false,
        stop,
    )
}

/// Bind the top of a trouser inseam towards the wearer's own hip on each side.
pub fn transfer_trousers(
    body: &Mesh,
    rig: &ad_domain::Skeleton,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_impl(
        body,
        garment,
        options,
        Registration::Trousers(rig),
        false,
        stop,
    )
}

/// Auto fit can search farther for a disconnected panel without a single
/// reliable sample. Never extend a manually selected range, reuse a sample
/// from another cloth island, or guess a root bone.
pub fn transfer_automatic(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    registration: Registration<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    if matches!(registration, Registration::None) || options.distance_m > 0.30 {
        return Err(Failure::InvalidInput);
    }
    transfer_impl(body, garment, options, registration, true, stop)
}

struct Inseam {
    stagger: bool,
    mid: glam::DVec3,
    width: f64,
    length: f64,
    nodes: std::collections::HashMap<glam::IVec3, Option<(glam::DVec3, Weights)>>,
}

impl Inseam {
    fn from_rig(rig: &ad_domain::Skeleton, stagger: bool) -> Option<Self> {
        let joint = |name: &str| {
            rig.0
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(name))
                .map(|b| b.bind.w_axis.truncate())
        };
        let left = joint("thigh_l")?;
        let right = joint("thigh_r")?;
        let mid = (left + right) * 0.5;
        let width = (left.x - right.x).abs();
        let length = mid.y - (joint("calf_l")?.y + joint("calf_r")?.y) * 0.5;
        (width > 0.01 && length > 0.01).then_some(Self {
            stagger,
            mid,
            width,
            length,
            nodes: Default::default(),
        })
    }

    // A row of stitches can cross the medial axis several times in a
    // millimetre. Reuse a continuous field across disconnected panels.
    // Sample on both sides of the axis, staggered by half a cell in height
    // and depth to soften changes between the pelvis and inner thighs.
    fn blend(
        &mut self,
        body: &Mesh,
        surface: &Surface<'_>,
        p: glam::DVec3,
        distance: f64,
        row: &mut Weights,
    ) -> Result<()> {
        use glam::{DVec3, IVec3};
        let u = (p.x - self.mid.x) / (self.width * 0.32);
        let v = ((p.y - self.mid.y) / self.length + 0.22) / 0.205;
        let blend = ((1. - u * u - v * v) * 1.8).clamp(0., 1.);
        let wide = (0.14 * self.width).min(0.025);
        let stagger = self.stagger && distance >= 2. * wide;
        let step = if stagger {
            wide
        } else {
            (0.11 * self.width).min(0.025)
        };
        if blend <= 0. || distance < 2. * step || (p.z - self.mid.z).abs() > self.length {
            return Ok(());
        }
        let mut field = Weights::new();
        let mut sum = 0.;
        // A single transverse phase reaches the nearest thigh abruptly at
        // half a cell. In an automatic transfer, stagger it by a quarter
        // cell each way. Bias the query towards the wearer's own leg by up
        // to a fifth of a cell so that the wider kernel follows the stride.
        let mut q = (p - self.mid) / step;
        let phases = if stagger {
            q.x += 0.2 * q.x.clamp(-1., 1.);
            8
        } else {
            4
        };
        for phase in 0..phases {
            let x = if stagger { 1 + 2 * (phase / 4) } else { 2 };
            let shift = IVec3::new(x, 2 * (phase & 1), phase & 2);
            let cell = q + shift.as_dvec3() * 0.25;
            let base = cell.floor();
            let frac = cell - base;
            for k in 0..8 {
                let corner = IVec3::new(k & 1, (k >> 1) & 1, k >> 2);
                let node = (base.as_ivec3() + corner) * 4 - shift;
                let weight = DVec3::ONE - (corner.as_dvec3() - frac).abs();
                let basis = weight.x * weight.y * weight.z / f64::from(phases);
                if basis <= 0. {
                    continue;
                }
                use std::collections::hash_map::Entry;
                let cached = match self.nodes.entry(node) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let hit = surface.nearest(self.mid + node.as_dvec3() * (0.25 * step));
                        entry.insert(if hit.ambiguous {
                            None
                        } else {
                            Some((hit.point, sample(body, hit)?))
                        })
                    }
                };
                let Some((point, sample)) = cached.as_ref() else {
                    continue;
                };
                // Respect the original garment-to-body transfer distance
                // even though the query originated on the grid.
                let a = basis * ((distance - p.distance(*point)) / step).clamp(0., 1.);
                sum += a;
                for (&bone, &w) in sample {
                    *field.entry(bone).or_default() += a * w;
                }
            }
        }
        for w in row.values_mut() {
            *w *= (1. - sum * blend).max(0.);
        }
        for (bone, w) in field {
            *row.entry(bone).or_default() += blend * w;
        }
        row.retain(|_, v| *v > 0.);
        Ok(())
    }

    // At the saddle a closest sample can switch abruptly between the pelvis
    // and a thigh. Move the sample a few millimetres into the same side of
    // the body, fading the lateral bias to zero across the centre line.
    fn support(&self, p: glam::DVec3) -> Option<(glam::DVec3, f64)> {
        let u = (p.x - self.mid.x) / (self.width * 0.27);
        let v = ((p.y - self.mid.y) / self.length + 0.22) / 0.16;
        let blend = ((1. - u * u - v * v) * 1.6).clamp(0., 1.);
        if blend <= 0. {
            return None;
        }
        let side = ((p.x - self.mid.x) / (self.width * 0.065)).clamp(-1., 1.);
        Some((
            p + glam::DVec3::new(side, 1., 0.) * (0.013 * self.length),
            blend,
        ))
    }
}

// A tiny trim island can land entirely over a split edge at a neck or
// shoulder. Probe just inside the same skin patch. Do not join cloth
// islands, accept ambiguous samples, or increase the requested range.
fn patch_sample(surface: &Surface<'_>, point: glam::DVec3, hit: Hit, limit: f64) -> Option<Hit> {
    if !hit.ambiguous || hit.distance > limit {
        return None;
    }
    let mut best = None;
    for axis in [glam::DVec3::X, glam::DVec3::Y, glam::DVec3::Z] {
        for offset in [-0.003, 0.003] {
            let mut probe = surface.nearest(hit.point + axis * offset);
            probe.distance = point.distance(probe.point);
            if !probe.ambiguous
                && probe.distance <= limit
                && hit.point.distance_squared(probe.point) < 0.004f64.powi(2)
                && probe.normal.dot(hit.normal) > 0.75
                && best.is_none_or(|b: Hit| b.distance > probe.distance)
            {
                best = Some(probe);
            }
        }
    }
    best
}

// A detached button or embroidery can sit a few millimetres above a loose
// panel outside the body search radius. Only use an already weighted panel
// in this same garment. Never chain through newly assigned trim, or create
// an edge between the two islands in the interpolation graph.
fn support_trim(
    garment: &Mesh,
    graph: &Topology,
    weights: &mut [Weights],
    stop: &AtomicBool,
) -> Result<()> {
    let unsupported = |g: &&Vec<usize>| weights[g[0]].is_empty();
    let groups = graph
        .components
        .iter()
        .filter(unsupported)
        .collect::<Vec<_>>();
    if groups.iter().any(|g| g.len() > 2048) || groups.len() == graph.components.len() {
        return Err(Failure::Unassigned(
            groups.into_iter().flatten().copied().collect(),
        ));
    }
    let panel = Surface::filtered(garment, stop, |f| {
        f.vertices.iter().all(|v| !weights[v.0 as usize].is_empty())
    })?;
    for group in groups {
        check(stop)?;
        let mut contacts = Vec::new();
        let origin = garment.positions[group[0]];
        for &i in group {
            let p = garment.positions[i];
            if p.distance_squared(origin) > 0.08_f64.powi(2) {
                contacts.clear();
                break;
            }
            let hit = panel.nearest(p);
            if hit.distance > 0.018 {
                contacts.clear();
                break;
            }
            if hit.distance <= 0.003 {
                contacts.push((i, hit));
            }
        }
        if contacts.len() < 3 {
            continue;
        }
        for (i, hit) in contacts {
            let face = &garment.faces[hit.face.0 as usize];
            let mut row = Weights::new();
            for (v, mix) in face.vertices.iter().zip(hit.bary.to_array()) {
                if mix > 0. {
                    for (&bone, &w) in &weights[v.0 as usize] {
                        *row.entry(bone).or_default() += w * mix;
                    }
                }
            }
            weights[i] = row;
        }
    }
    interpolate(&graph.adjacent, weights, stop)
}

fn transfer_impl(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    registration: Registration<'_>,
    automatic: bool,
    stop: &AtomicBool,
) -> Result<Transfer> {
    let surface = Surface::build(body, stop)?;
    let registered = !matches!(registration, Registration::None);
    let mut seam = match registration {
        Registration::Trousers(rig) if options.lining.is_empty() => {
            Inseam::from_rig(rig, automatic && options.pinned.is_empty())
        }
        _ => None,
    };
    let graph = Topology::build(garment);
    let n = normals(&garment.faces, &garment.positions);
    let mut samples = vec![];
    let mut missing = vec![false; garment.positions.len()];
    let mut extended = vec![];
    let mut linked = vec![];
    let mut weights = vec![];
    if !options.distance_m.is_finite() || options.distance_m <= 0. {
        return Err(Failure::InvalidInput);
    }
    for (i, &p) in garment.positions.iter().enumerate() {
        if i % 256 == 0 {
            check(stop)?;
        }
        let hit = surface.nearest(p);
        let w = if let Some(lock) = options.pinned.get(&i) {
            if lock.is_empty() || lock.keys().any(|id| id.0 >= body.skin.bones) {
                return Err(Failure::InvalidInput);
            }
            lock.clone()
        } else if !hit.ambiguous
            && hit.distance <= options.distance_m
            && ((registered && options.lining.is_empty()) || n[i].dot(hit.normal) >= 0.5)
        {
            let mut row = sample(body, hit)?;
            if let Some((probe, blend)) = seam.as_ref().and_then(|s| s.support(p)) {
                let support = surface.nearest(probe);
                if !support.ambiguous && p.distance(support.point) <= options.distance_m {
                    for w in row.values_mut() {
                        *w *= 1. - blend;
                    }
                    for (bone, weight) in sample(body, support)? {
                        *row.entry(bone).or_default() += blend * weight;
                    }
                    row.retain(|_, v| *v > 0.);
                }
            }
            if let Some(seam) = &mut seam {
                seam.blend(body, &surface, p, options.distance_m, &mut row)?;
            }
            row
        } else {
            missing[i] = true;
            Weights::new()
        };
        samples.push(hit);
        weights.push(w);
    }
    if !options.lining.is_empty() {
        let mut group_ids = vec![0; weights.len()];
        for (index, group) in graph.components.iter().enumerate() {
            for &id in group {
                group_ids[id] = index;
            }
        }
        let mut links = BTreeMap::new();
        for &(inside, outside) in options.lining {
            let (&i, &j) = (
                group_ids.get(inside).ok_or(Failure::InvalidInput)?,
                group_ids.get(outside).ok_or(Failure::InvalidInput)?,
            );
            if i == j || links.insert(i, j).is_some() {
                return Err(Failure::InvalidInput);
            }
        }
        if links.values().any(|id| links.contains_key(id)) {
            return Err(Failure::InvalidInput);
        }
        // Complete the source panels first. Missing sources on explicitly
        // paired linings are resolved from those panels in a second pass.
        match interpolate(&graph.adjacent, &mut weights, stop) {
            Err(Failure::Unassigned(ids))
                if ids.iter().all(|&id| links.contains_key(&group_ids[id])) => {}
            result => result?,
        }
        for (&inside, &outside) in &links {
            check(stop)?;
            let outer = Surface::filtered(garment, stop, |f| {
                group_ids[f.vertices[0].0 as usize] == outside
            })?;
            for &i in &graph.components[inside] {
                if options.pinned.contains_key(&i) {
                    continue;
                }
                let h = outer.nearest(garment.positions[i]);
                let mut row = Weights::new();
                if h.distance <= options.distance_m {
                    let ids = garment.faces[h.face.0 as usize].vertices;
                    for (id, mix) in ids.into_iter().zip(h.bary.to_array()) {
                        for (&bone, &w) in &weights[id.0 as usize] {
                            *row.entry(bone).or_default() += w * mix;
                        }
                    }
                }
                missing[i] = row.is_empty();
                if !missing[i] {
                    linked.push(i);
                }
                weights[i] = row;
            }
        }
    }
    match interpolate(&graph.adjacent, &mut weights, stop) {
        Err(Failure::Unassigned(ids)) if registered && options.lining.is_empty() => {
            for i in ids {
                if i % 256 == 0 {
                    check(stop)?;
                }
                if let Some(h) = patch_sample(
                    &surface,
                    garment.positions[i],
                    samples[i],
                    options.distance_m,
                ) {
                    weights[i] = sample(body, h)?;
                    samples[i] = h;
                }
            }
            match interpolate(&graph.adjacent, &mut weights, stop) {
                Err(Failure::Unassigned(ids)) if automatic => {
                    // This panel is still completely unsupported after the
                    // seam probes. Sample only its closest band. Leave
                    // loose ends for interpolation along the actual panel.
                    let mut unresolved = vec![false; weights.len()];
                    for i in ids {
                        unresolved[i] = true;
                    }
                    for group in &graph.components {
                        if !unresolved[group[0]] {
                            continue;
                        }
                        check(stop)?;
                        let nearest = group
                            .iter()
                            .filter(|&&i| !samples[i].ambiguous)
                            .map(|&i| samples[i].distance)
                            .fold(f64::INFINITY, f64::min);
                        let band = (nearest + 0.025).min(0.30);
                        for (n, &i) in group.iter().enumerate() {
                            if n % 512 == 0 {
                                check(stop)?;
                            }
                            let h = samples[i];
                            if !h.ambiguous && h.distance <= band {
                                weights[i] = sample(body, h)?;
                                extended.push(i);
                                missing[i] = false;
                            }
                        }
                    }
                    match interpolate(&graph.adjacent, &mut weights, stop) {
                        Err(Failure::Unassigned(_)) => {
                            support_trim(garment, &graph, &mut weights, stop)?
                        }
                        result => result?,
                    }
                }
                result => result?,
            }
        }
        other => other?,
    }
    if let Registration::Sleeves(rig) = registration
        && options.lining.is_empty()
    {
        sleeves::blend(
            &surface,
            (body, rig),
            garment,
            &options,
            automatic.then_some(&graph),
            &mut weights,
            stop,
        )?;
    }
    let mut loss = vec![];
    let mut skin = Skin {
        bones: body.skin.bones,
        offsets: vec![0],
        influences: vec![],
    };
    for (i, w) in weights.iter().enumerate() {
        let taper = (seam.is_some()
            || matches!(registration, Registration::Sleeves(_)) && options.lining.is_empty())
            && !options.pinned.contains_key(&i);
        let (influences, lost) = reduce_impl(w, &Weights::new(), options.limit, taper)?;
        if lost > 1e-12 {
            loss.push((i, lost));
        }
        skin.influences.extend(influences);
        skin.offsets.push(skin.influences.len() as u32);
    }
    Ok(Transfer {
        skin,
        samples,
        extended,
        interpolated: missing
            .into_iter()
            .enumerate()
            .filter_map(|(i, m)| m.then_some(i))
            .collect(),
        linked,
        loss,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearly_tied_influences_fade_at_the_budget_without_hiding_truncation() {
        for sign in [-1., 1.] {
            let w: Weights = [0.55, 0.2, 0.15, 0.05 + sign * 1e-6, 0.05 - sign * 1e-6]
                .into_iter()
                .enumerate()
                .map(|(i, w)| (BoneId(i as u32), w))
                .collect();
            let (before, loss) = reduce(&w, &Weights::new(), 4).unwrap();
            let (after, reported) = reduce_impl(&w, &Weights::new(), 4, true).unwrap();
            assert_eq!(loss, reported);
            assert!(before.last().unwrap().weight > 0.05);
            assert!(after.last().unwrap().weight < 1e-5);
            assert!((after.iter().map(|i| i.weight).sum::<f32>() - 1.).abs() < 1e-6);
        }
    }

    #[test]
    fn harmonic_chain_and_isolated_component() {
        let mut graph = vec![vec![1], vec![0, 2], vec![1, 3], vec![2, 4], vec![3]];
        let mut weights = vec![Weights::new(); 5];
        weights[0].insert(BoneId(0), 1.);
        weights[4].insert(BoneId(1), 1.);
        let token = AtomicBool::new(false);
        interpolate(&graph, &mut weights, &token).unwrap();
        for (i, values) in weights.iter().enumerate() {
            assert!(
                (values.get(&BoneId(0)).copied().unwrap_or(0.) - (1. - i as f64 / 4.)).abs() < 1e-5
            );
        }
        graph.push(vec![]);
        weights.push(Weights::new());
        assert_eq!(
            interpolate(&graph, &mut weights, &token),
            Err(Failure::Unassigned(vec![5]))
        );
    }
    #[test]
    fn deterministic_budget_and_locked_fraction() {
        let w = [(BoneId(0), 0.4), (BoneId(1), 0.2), (BoneId(2), 0.4)].into();
        let lock = [(BoneId(1), 0.75)].into();
        let (out, lost) = reduce(&w, &lock, 2).unwrap();
        assert_eq!(
            out,
            [
                Influence {
                    bone: BoneId(0),
                    weight: 0.25
                },
                Influence {
                    bone: BoneId(1),
                    weight: 0.75
                }
            ]
        );
        assert_eq!(lost, 0.125);
        assert!(reduce(&w, &lock, 1).is_err());
    }
}
