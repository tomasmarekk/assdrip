//! Last contacts at narrow openings. A triangle can cut across a toe
//! while all of its corners clear the skin. Project the pressure of the
//! interior sample onto the three corners, then onto their shared lattice.
//! A bevel is protected in its short direction as well as along its edges.
use super::{AtomicBool, DVec3, Mesh, Result, Surface, author, sample_into, stencil};
use ad_domain::FaceId;
use ad_geometry::{area_vector, triangle};
use std::collections::{BTreeMap, HashMap, HashSet};

type Weights = [(usize, f64); 8];

fn shift(field: &[DVec3], weights: &Weights) -> DVec3 {
    weights.iter().map(|&(i, w)| field[i] * w).sum()
}

fn push(field: &mut [DVec3], weights: &Weights, step: DVec3) {
    for &(i, w) in weights {
        field[i] += step * w;
    }
}

#[derive(Clone, Copy)]
pub(in crate::studio) enum Support {
    Hand,
    Foot,
}

impl Support {
    fn pitch(self) -> f64 {
        match self {
            Self::Hand => 0.006,
            Self::Foot => 0.025,
        }
    }
    fn clearance(self) -> f64 {
        match self {
            Self::Hand => 0.00065,
            Self::Foot => 0.0012,
        }
    }
    fn travel(self) -> f64 {
        match self {
            Self::Hand => 0.006,
            Self::Foot => 0.012,
        }
    }
}

struct Contact {
    ids: [usize; 3],
    bary: DVec3,
    normal: DVec3,
    offset: f64,
}

impl Contact {
    fn deepest(
        skin: &Surface,
        base: &[DVec3],
        points: &[DVec3],
        ids: [usize; 3],
        support: Support,
    ) -> Option<Self> {
        let [a, b, c] = ids.map(|j| points[j]);
        let length = a.distance(b).max(a.distance(c)).max(b.distance(c));
        let steps = ((length / (support.pitch() * 0.48)).ceil() as usize).clamp(2, 9);
        let mut depth = support.clearance() * 0.5;
        let mut result = None;
        for i in 0..=steps {
            for j in 0..=steps - i {
                let bary = DVec3::new(i as f64, j as f64, (steps - i - j) as f64) / steps as f64;
                let p = bary.x * a + bary.y * b + bary.z * c;
                let near = skin.nearest(p);
                if let Some(gap) = near.gap(p)
                    && gap < depth
                {
                    depth = gap;
                    let origin =
                        base[ids[0]] * bary.x + base[ids[1]] * bary.y + base[ids[2]] * bary.z;
                    result = Some(Self {
                        ids,
                        bary,
                        normal: near.normal,
                        offset: near.normal.dot(p - origin)
                            + (support.clearance() - gap).min(support.travel() * 0.55),
                    });
                }
            }
        }
        result
    }
    fn apply(&self, field: &mut [DVec3], weights: &[Weights]) {
        let corners = self.ids.into_iter().zip(self.bary.to_array());
        let delta: DVec3 = corners
            .clone()
            .map(|(i, w)| shift(field, &weights[i]) * w)
            .sum();
        let amount = (self.offset - self.normal.dot(delta)).max(0.) / self.bary.length_squared();
        for (i, w) in corners {
            push(field, &weights[i], self.normal * amount * w);
        }
    }
}

// A uniform resize, or an independently authored left and right item,
// should use the same material budget in metres, centimetres or inches.
pub(in crate::studio) fn edge_ratios(
    mesh: &Mesh,
    points: &[DVec3],
    sides: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<Option<[Vec<f64>; 2]>> {
    let mut edges = [Vec::new(), Vec::new()];
    for (i, face) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = face.vertices.map(|v| v.0 as usize);
        if sides.is_some_and(|s| s[a] != s[b] || s[a] != s[c]) {
            return Ok(None);
        }
        let side = usize::from(sides.is_some_and(|s| s[a]));
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let rest = mesh.positions[u].distance(mesh.positions[v]);
            if rest > 1e-10 {
                edges[side].push(points[u].distance(points[v]) / rest);
            }
        }
    }
    Ok(Some(edges))
}

struct Material<'a> {
    sides: Option<&'a [bool]>,
    scales: [f64; 2],
}

impl Material<'_> {
    fn rest(&self, mesh: &Mesh, a: usize, b: usize) -> f64 {
        mesh.positions[a].distance(mesh.positions[b])
            * self.scales[usize::from(self.sides.is_some_and(|s| s[a]))]
    }
}

// One row of the interpolated displacement gradient. Project excess
// variation back onto the lattice instead of moving a single corner.
// Merging repeated nodes before taking the squared norm is important
// when three corners fall inside a single cell.
struct Limit {
    row: Vec<(usize, f64)>,
    cap: f64,
    floor: f64,
    offset: DVec3,
    inverse: f64,
}
impl Limit {
    fn new(weights: &[Weights], ids: [usize; 3], factors: [f64; 3], cap: f64) -> Self {
        let mut row: Vec<(usize, f64)> = Vec::with_capacity(24);
        for (i, s) in ids.into_iter().zip(factors) {
            if s == 0. {
                continue;
            }
            for &(k, v) in &weights[i] {
                if let Some((_, a)) = row.iter_mut().find(|(j, _)| *j == k) {
                    *a += v * s;
                } else {
                    row.push((k, v * s))
                }
            }
        }
        let inverse = 1. / row.iter().map(|(_, w)| w * w).sum::<f64>().max(1e-22);
        Self {
            row,
            cap,
            inverse,
            floor: 0.,
            offset: DVec3::ZERO,
        }
    }
    fn project(&self, field: &mut [DVec3]) {
        let d = self.offset + self.row.iter().map(|&(i, w)| field[i] * w).sum::<DVec3>();
        if d.length_squared() > self.cap * self.cap
            || (d.length_squared() > 0. && d.length_squared() < self.floor * self.floor)
        {
            let amount = (d - d.clamp_length(self.floor, self.cap)) * self.inverse;
            for &(i, w) in &self.row {
                field[i] -= amount * w
            }
        }
    }
}

struct Grid {
    weights: Vec<Weights>,
    links: Vec<(usize, usize)>,
    field: Vec<DVec3>,
    limits: BTreeMap<(usize, usize), Limit>,
}
impl Grid {
    fn build(points: &[DVec3], pitch: f64, stop: &AtomicBool) -> Result<Option<Self>> {
        let mut nodes = HashMap::new();
        let mut weights = Vec::with_capacity(points.len());
        for (i, &p) in points.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            weights.push(stencil(p, pitch, &mut nodes));
            if nodes.len() > 160_000 {
                return Ok(None);
            }
        }
        let mut links = vec![];
        for (&cell, &i) in &nodes {
            for axis in glam::I64Vec3::AXES {
                if let Some(&j) = nodes.get(&(cell + axis)) {
                    links.push((i, j))
                }
            }
        }
        links.sort_unstable();
        Ok(Some(Self {
            weights,
            links,
            field: vec![DVec3::ZERO; nodes.len()],
            limits: BTreeMap::new(),
        }))
    }

    fn protect(
        &mut self,
        mesh: &Mesh,
        pts: &[DVec3],
        material: &Material<'_>,
        stop: &AtomicBool,
    ) -> Result<bool> {
        let delta: Vec<DVec3> = self.weights.iter().map(|w| shift(&self.field, w)).collect();
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [u, v, w] = face.vertices.map(|id| id.0 as usize);
            if delta[u] == delta[v] && delta[u] == delta[w] {
                continue;
            }
            // A small displacement gradient can still overload a tight
            // seam. Project the deformed edge itself against the source
            // pattern. Do not force a pre-existing outlier to shrink.
            for (j, (a, b)) in [(u, v), (v, w), (w, u)].into_iter().enumerate() {
                let edge = pts[b] - pts[a];
                let length = edge.length();
                let rest = material.rest(mesh, a, b);
                let cap = (1.48 * rest).max(length * 1.005);
                let floor = (0.66 * rest).min(length * 0.995);
                let proposed = (edge + (delta[b] - delta[a])).length_squared();
                if proposed > cap * cap || proposed < floor * floor {
                    self.limits.entry((i, j + 2)).or_insert_with(|| {
                        let mut limit = Limit::new(&self.weights, [a, b, b], [-1., 1., 0.], cap);
                        limit.offset = edge;
                        limit.floor = floor;
                        limit
                    });
                }
            }
            // Resolve along the longest edge and the perpendicular
            // altitude. Bounding just the long edges can invert a strip.
            let uv = pts[u].distance_squared(pts[v]);
            let vw = pts[v].distance_squared(pts[w]);
            let wu = pts[w].distance_squared(pts[u]);
            let [a, b, c] = if uv >= vw && uv >= wu {
                [u, v, w]
            } else if vw >= wu {
                [v, w, u]
            } else {
                [w, u, v]
            };
            let edge = pts[b] - pts[a];
            let span = edge.length_squared();
            if span < 1e-25 {
                continue;
            }
            let t = ((pts[c] - pts[a]).dot(edge) / span).clamp(0., 1.);
            let height = pts[c] - pts[a].lerp(pts[b], t);
            let x = delta[b] - delta[a];
            let y = delta[c] - delta[a].lerp(delta[b], t);
            if x.length_squared() > 0.26f64.powi(2) * span {
                self.limits.entry((i, 0)).or_insert_with(|| {
                    Limit::new(&self.weights, [a, b, c], [-1., 1., 0.], 0.2 * span.sqrt())
                });
            }
            if y.length_squared() > 0.26f64.powi(2) * height.length_squared() {
                self.limits.entry((i, 1)).or_insert_with(|| {
                    Limit::new(
                        &self.weights,
                        [a, b, c],
                        [t - 1., -t, 1.],
                        0.2 * height.length(),
                    )
                });
            }
            if self.limits.len() > 16_384 {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

// Check the accepted surface exactly even when the solve was sparse.
// Do not turn a shallow cut into a smaller number of deeply buried points.
#[derive(Default)]
struct Buried {
    points: usize,
    peak: f64,
    energy: f64,
}
impl Buried {
    fn measure(skin: &Surface, points: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        let mut gaps = vec![0.; points.len()];
        sample_into(&mut gaps, stop, |i| {
            skin.nearest(points[i]).gap(points[i]).unwrap_or_default()
        })?;
        let mut state = Self::default();
        for g in gaps {
            if g < -0.0001 {
                state.points += 1;
                state.energy += g * g;
                state.peak = state.peak.max(-g);
            }
        }
        Ok(state)
    }
    fn admits(&self, other: &Self) -> bool {
        other.points <= self.points && other.peak <= self.peak && other.energy <= self.energy
    }
}
fn area(mesh: &Mesh, points: &[DVec3], hits: &[FaceId]) -> f64 {
    hits.iter()
        .map(|id| area_vector(triangle(&mesh.faces[id.0 as usize], points)).length())
        .sum()
}

fn stable(
    mesh: &Mesh,
    base: &[DVec3],
    trial: &[DVec3],
    support: Support,
    stop: &AtomicBool,
) -> Result<bool> {
    let floor = match support {
        Support::Foot => base.iter().map(|p| p.y).fold(f64::INFINITY, f64::min) - 0.0005,
        Support::Hand => f64::NEG_INFINITY,
    };
    if trial
        .iter()
        .zip(base)
        .any(|(&p, &a)| !p.is_finite() || p.y < floor || p.distance(a) > support.travel() + 1e-10)
    {
        return Ok(false);
    }
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let a = triangle(f, base);
        let b = triangle(f, trial);
        if a == b {
            continue;
        }
        let old = area_vector(a);
        if old.dot(area_vector(b)) < 0.35 * old.length_squared() {
            return Ok(false);
        }
        for (u, v) in [(0, 1), (1, 2), (2, 0)] {
            let d = a[u] - a[v];
            if (b[u] - b[v] - d).length_squared() > 0.34f64.powi(2) * d.length_squared() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(in crate::studio) fn ease(
    mesh: &Mesh,
    skin: &Surface,
    points: &mut [DVec3],
    sides: Option<&[bool]>,
    support: Support,
    stop: &AtomicBool,
) -> Result<()> {
    ad_geometry::check(stop).map_err(author::failure)?;
    // Bound the extra work on scans. This targets residual contacts after
    // registration and does not replace the full collision report.
    if points.len() > 350_000 || mesh.faces.len() > 500_000 {
        return Ok(());
    }
    let mut scan = skin.track_crossings(mesh);
    let mut hits = scan(points, stop).map_err(author::failure)?;
    if hits.is_empty() || hits.len() > 4096 {
        return Ok(());
    }
    let Some(ratios) = edge_ratios(mesh, points, sides, stop)? else {
        return Ok(());
    };
    let scales = ratios.map(|mut group| {
        if group.is_empty() {
            return 0.;
        }
        let mid = group.len() / 2;
        *group.select_nth_unstable_by(mid, f64::total_cmp).1
    });
    let material = Material { sides, scales };
    let pitch = support.pitch();
    let radius = support.travel();
    let target = support.clearance();
    let Some(mut grid) = Grid::build(points, pitch, stop)? else {
        return Ok(());
    };
    let mut best = hits.len();
    let initial_area = area(mesh, points, &hits);
    let mut buried = None;
    let mut trial = points.to_vec();
    let mut accepted = None;
    let mut seen = HashSet::new();
    let mut samples = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if !seen.insert((p / (pitch * 0.17)).floor().as_i64vec3()) {
            continue;
        }
        let h = skin.nearest(p);
        if h.distance < radius + target || h.gap(p).is_some_and(|g| g < 0.) {
            samples.push(i)
        }
    }
    for round in 0..4 {
        let mut contacts = Vec::new();
        for (i, id) in hits.iter().enumerate() {
            if i % 64 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let ids = mesh.faces[id.0 as usize].vertices.map(|v| v.0 as usize);
            if let Some(contact) = Contact::deepest(skin, points, &trial, ids, support) {
                contacts.push(contact);
            }
        }
        // Keep support on the full panel, including surfaces entirely
        // inside the hand, not just the ring of crossing triangles.
        let mut anchors = Vec::new();
        for (j, &i) in samples.iter().enumerate() {
            if j % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let p = trial[i];
            let h = skin.nearest(p);
            if let Some(d) = h.gap(p)
                && d < target * 2.
            {
                anchors.push((
                    i,
                    h.normal,
                    h.normal.dot(p - points[i]) + (target - d).min(radius * 0.55),
                ));
            }
        }
        for pass in 0..40 {
            ad_geometry::check(stop).map_err(author::failure)?;
            if (pass == 14 || pass == 27) && !grid.protect(mesh, points, &material, stop)? {
                return Ok(());
            }
            if pass < 12 {
                for &(i, n, t) in &anchors {
                    let w = &grid.weights[i];
                    let d = (t - n.dot(shift(&grid.field, w))).max(0.);
                    push(&mut grid.field, w, n * d);
                }
                for contact in &contacts {
                    contact.apply(&mut grid.field, &grid.weights)
                }
            }
            for v in &mut grid.field {
                *v = v.clamp_length_max(radius)
            }
            for &(a, b) in &grid.links {
                let diff = grid.field[b] - grid.field[a];
                let adjust = (diff - diff.clamp_length_max(pitch * 0.21)) * 0.5;
                grid.field[a] += adjust;
                grid.field[b] -= adjust;
            }
            for limit in grid.limits.values() {
                limit.project(&mut grid.field);
            }
        }
        for (i, p) in trial.iter_mut().enumerate() {
            *p = points[i] + shift(&grid.field, &grid.weights[i]);
        }
        hits = scan(&trial, stop).map_err(author::failure)?;
        if hits.len() < best
            && area(mesh, &trial, &hits) <= initial_area
            && stable(mesh, points, &trial, support, stop)?
        {
            if buried.is_none() {
                buried = Some(Buried::measure(skin, points, stop)?);
            }
            let next = Buried::measure(skin, &trial, stop)?;
            if buried.as_ref().is_some_and(|old| old.admits(&next)) {
                best = hits.len();
                accepted = Some(trial.clone());
            }
        }
        if best == 0 || round >= 2 && hits.len() > best * 2 {
            break;
        }
    }
    if let Some(accepted) = accepted {
        ad_geometry::check(stop).map_err(author::failure)?;
        points.copy_from_slice(&accepted);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::panel;
    use super::*;
    #[test]
    fn toe_box_clears_a_ridge_between_clear_corners_without_opening_uv_seams() -> Result<()> {
        let body = panel(
            &[
                [-0.12, -0.15, -0.032],
                [0., -0.15, 0.002],
                [0.12, -0.15, -0.032],
                [-0.12, 0.15, -0.032],
                [0., 0.15, 0.002],
                [0.12, 0.15, -0.032],
            ],
            &[[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
        );
        let mesh = panel(
            &[
                [-0.02, -0.012, 0.],
                [0.02, -0.012, 0.],
                [-0.02, 0.012, 0.],
                [0.02, -0.012, 0.],
                [0.02, 0.012, 0.],
                [-0.02, 0.012, 0.],
                [0.09, 0., 0.01],
                [0.1, 0., 0.01],
                [0.09, 0.01, 0.01],
            ],
            &[[0, 1, 2], [3, 4, 5], [6, 7, 8]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 2);
        assert!(
            points
                .iter()
                .all(|&p| skin.nearest(p).gap(p).is_some_and(|g| g > 0.))
        );
        ease(&mesh, &skin, &mut points, None, Support::Foot, &stop)?;
        assert!(
            skin.crossed_faces_at(&mesh, &points, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(points[1], points[3]);
        assert_eq!(points[2], points[5]);
        assert_eq!(points[6..], mesh.positions[6..]);
        let clear = points.clone();
        ease(&mesh, &skin, &mut points, None, Support::Foot, &stop)?;
        assert_eq!(points, clear);
        Ok(())
    }

    #[test]
    fn knuckle_relief_moves_a_buried_point_and_can_be_cancelled() -> Result<()> {
        let body = panel(
            &[[-0.2, -0.2, 0.], [0.2, -0.2, 0.], [0., 0.2, 0.]],
            &[[0, 1, 2]],
        );
        let mesh = panel(
            &[
                [-0.006, 0., 0.001],
                [0.006, 0., 0.001],
                [0., 0.005, -0.0008],
            ],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert!(
            ease(
                &mesh,
                &skin,
                &mut points,
                None,
                Support::Hand,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(points, mesh.positions);
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 1);
        ease(&mesh, &skin, &mut points, None, Support::Hand, &stop)?;
        assert!(points.iter().all(|p| p.z > 0.));
        assert!(stable(
            &mesh,
            &mesh.positions,
            &points,
            Support::Hand,
            &stop
        )?);
        Ok(())
    }

    #[test]
    fn gradient_projection_protects_the_height_of_a_thin_bevel() -> Result<()> {
        let mesh = panel(
            &[[-0.010, 0., 0.], [0.010, 0., 0.], [0., 0.00002, 0.]],
            &[[0, 1, 2]],
        );
        let stop = AtomicBool::new(false);
        let mut grid = Grid::build(&mesh.positions, 0.006, &stop)?.unwrap();
        let weight = grid.weights[2];
        push(&mut grid.field, &weight, -DVec3::Y * 0.0002);
        let points = |grid: &Grid| {
            mesh.positions
                .iter()
                .enumerate()
                .map(|(i, &p)| p + shift(&grid.field, &grid.weights[i]))
                .collect::<Vec<_>>()
        };
        let safe =
            |grid: &Grid| stable(&mesh, &mesh.positions, &points(grid), Support::Hand, &stop);
        assert!(!safe(&grid)?);
        assert!(grid.protect(
            &mesh,
            &mesh.positions,
            &Material {
                sides: None,
                scales: [1.; 2]
            },
            &stop
        )?);
        for limit in grid.limits.values() {
            limit.project(&mut grid.field);
        }
        assert!(safe(&grid)?);
        // Downward translation is strain free but cannot sink an outsole.
        let sunk = mesh
            .positions
            .iter()
            .map(|&p| p - DVec3::Y * 0.002)
            .collect::<Vec<_>>();
        assert!(!stable(
            &mesh,
            &mesh.positions,
            &sunk,
            Support::Foot,
            &stop
        )?);
        Ok(())
    }
}
