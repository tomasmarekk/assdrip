//! Insert each finger along its joint chain, then clear residual collisions
//! on a material graph. A short glove can cut across a fingertip with all
//! three vertices outside it. A nearest normal alone can then push the
//! panels down opposite sides of the digit and trap it outside the glove.
use super::*;
use std::collections::VecDeque;

struct Probe {
    centre: DVec3,
    radius: f64,
}

impl Probe {
    fn track(
        profile: &Profile,
        surface: &ad_geometry::Surface,
        left: bool,
        digit: &str,
    ) -> Option<Vec<Self>> {
        let side = if left { "l" } else { "r" };
        let joint = |i| Some(bone(profile, &format!("{digit}_0{i}_{side}")).ok()?.1);
        let (a, b, c) = (joint(1)?, joint(2)?, joint(3)?);
        let d = c + (c - b).try_normalize()? * 0.020;
        let mut chain = Vec::new();
        // Keep only probes actually inside the wearer. Limit their radii
        // near the root where the knuckle merges into the palm.
        for (start, end) in [(a, b), (b, c), (c, d)] {
            let steps = ((start.distance(end) / 0.002).ceil() as usize).min(64);
            for j in 0..steps {
                let p = start.lerp(end, j as f64 / steps as f64);
                if let Some(gap) = surface.nearest(p).gap(p)
                    && gap < -0.003
                {
                    chain.push(Self {
                        centre: p,
                        radius: (-gap + 0.0015).min(if digit == "thumb" { 0.015 } else { 0.011 }),
                    });
                }
            }
        }
        (!chain.is_empty()).then_some(chain)
    }

    fn contact(&self, tri: [DVec3; 3]) -> Option<Contact> {
        let [a, b, c] = tri;
        let lo = a.min(b).min(c);
        let hi = a.max(b).max(c);
        let p = self.centre;
        if p.distance_squared(p.clamp(lo, hi)) >= self.radius * self.radius {
            return None;
        }
        let bary = ad_geometry::project(tri, p);
        let diff = a * bary.x + b * bary.y + c * bary.z - p;
        let len = diff.length();
        if !(1e-10..self.radius).contains(&len) {
            return None;
        }
        Some(Contact {
            bary,
            normal: diff / len,
            distance: self.radius - len,
        })
    }
}

struct Contact {
    bary: DVec3,
    normal: DVec3,
    distance: f64,
}

impl Contact {
    fn skin(surface: &ad_geometry::Surface, [a, b, c]: [DVec3; 3], finish: bool) -> Option<Self> {
        let n = ((a.distance(b).max(a.distance(c)).max(b.distance(c)) / 0.002).ceil() as usize)
            .clamp(2, 12);
        let mut best = None;
        let mut level = if finish { 0.0015 } else { 0. };
        for u in 0..=n {
            for v in 0..=n - u {
                let bary = DVec3::new(u as f64, v as f64, (n - u - v) as f64) / n as f64;
                let p = bary.x * a + bary.y * b + bary.z * c;
                let hit = surface.nearest(p);
                if let Some(gap) = hit.gap(p)
                    && gap < level
                {
                    level = gap;
                    best = Some(Self {
                        bary,
                        normal: hit.normal,
                        distance: 0.0008 - gap,
                    });
                }
            }
        }
        best
    }

    fn apply(&self, ids: [usize; 3], current: &[DVec3], push: &mut [DVec3], limit: f64) {
        // Resolve pressure at the barycentric point. Account for work
        // shared corners already received from the adjacent triangles.
        let mut delta = DVec3::ZERO;
        for (i, w) in ids.into_iter().zip(self.bary.to_array()) {
            delta += (push[i] - current[i]) * w;
        }
        let d = ((self.distance - self.normal.dot(delta)) / self.bary.length_squared())
            .clamp(0., limit);
        for (i, w) in ids.into_iter().zip(self.bary.to_array()) {
            push[i] += self.normal * (d * w);
        }
    }
}

struct Panel {
    seams: Vec<usize>,
    graph: Vec<Vec<(usize, f64)>>,
    triangles: Vec<[usize; 3]>,
}

impl Panel {
    fn new(mesh: &Mesh, pts: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        let seams = contour::seam_parents(pts);
        let mut graph = vec![vec![]; pts.len()];
        let mut triangles = Vec::with_capacity(mesh.faces.len());
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = face.vertices.map(|id| seams[id.0 as usize]);
            triangles.push([a, b, c]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if u != v {
                    let d = pts[u].distance(pts[v]);
                    graph[u].push((v, d));
                    graph[v].push((u, d));
                }
            }
        }
        for edges in &mut graph {
            edges.sort_unstable_by_key(|x| x.0);
            edges.dedup_by_key(|x| x.0);
        }
        Ok(Self {
            seams,
            graph,
            triangles,
        })
    }

    // The local gradient is relative to an already fitted glove. A seam
    // can still be tight in the original model. Project its lengths using
    // the median scale of *its own hand*, including the shorter bevels.
    fn relax(
        &self,
        mesh: &Mesh,
        sides: &[bool],
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<bool> {
        let mut lengths = [vec![], vec![]];
        let mut edges = Vec::with_capacity(self.triangles.len() * 3);
        for (i, &[a, b, c]) in self.triangles.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let rest = mesh.positions[u].distance(mesh.positions[v]);
                if rest > 1e-10 {
                    let side = usize::from(sides[u]);
                    lengths[side].push(points[u].distance(points[v]) / rest);
                    edges.push((u, v, rest));
                }
            }
        }
        let scales = lengths.map(|mut r| {
            if r.is_empty() {
                return 0.;
            }
            let i = r.len() / 2;
            *r.select_nth_unstable_by(i, f64::total_cmp).1
        });
        for (u, _, rest) in &mut edges {
            *rest *= scales[usize::from(sides[*u])];
        }
        // Project fine details last so the neighbouring panel cannot
        // lever a sub-millimetre bevel open on the final iteration.
        edges.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
        for _ in 0..12 {
            let mut settled = true;
            for (i, &(u, v, rest)) in edges.iter().enumerate() {
                if i % 8192 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let edge = points[v] - points[u];
                let length = edge.length();
                let target = length.clamp(rest * 0.61, rest * 1.65);
                if length < 1e-12 || (length - target).abs() < rest * 0.0001 {
                    continue;
                }
                let correction = edge * (0.5 * (1. - target / length));
                points[u] += correction;
                points[v] -= correction;
                settled = false;
            }
            if settled {
                break;
            }
        }
        for (i, &parent) in self.seams.iter().enumerate() {
            points[i] = points[parent];
        }
        // A conflicted patch cannot be repaired by stretching one
        // tiny edge. Keep the existing fit if the projection stalls.
        Ok(edges
            .iter()
            .all(|&(i, j, rest)| points[i].distance(points[j]) <= 1.85 * rest))
    }

    // Upper and lower envelopes of the requested shifts propagate only
    // across material edges, never between neighboring fingers. Along an
    // edge of length d each coordinate changes by at most slope*d.
    // In a conflict take the midpoint. Else keep the closest allowed
    // value to the previous shift. Both choices preserve the bound.
    fn extend(
        &self,
        current: &mut [DVec3],
        push: &[DVec3],
        slack: f64,
        slope: f64,
        stop: &AtomicBool,
    ) -> Result<bool> {
        let mut low = push.to_vec();
        let mut high = push.to_vec();
        let mut seen = vec![false; push.len()];
        let mut todo = VecDeque::new();
        for (i, &d) in push.iter().enumerate() {
            if d != current[i] {
                todo.push_back(i);
                seen[i] = true;
            } else {
                low[i] = current[i] + slack;
                high[i] = current[i] - slack;
            }
        }
        let mut work = 0;
        while let Some(i) = todo.pop_front() {
            if work % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            work += 1;
            if work > 64 * push.len() {
                return Ok(false);
            }
            seen[i] = false;
            for &(j, d) in &self.graph[i] {
                let room = d * slope;
                let l = low[j].min(low[i] + room);
                let h = high[j].max(high[i] - room);
                if low[j] != l || high[j] != h {
                    low[j] = l;
                    high[j] = h;
                    if !seen[j] {
                        todo.push_back(j);
                        seen[j] = true;
                    }
                }
                if high[i].cmplt(high[j] - room).any() || low[i].cmpgt(low[j] + room).any() {
                    high[i] = high[i].max(high[j] - room);
                    low[i] = low[i].min(low[j] + room);
                    if !seen[i] {
                        todo.push_back(i);
                        seen[i] = true;
                    }
                }
            }
        }
        for ((v, l), h) in current.iter_mut().zip(low).zip(high) {
            *v = v.min(l).max(h) * 0.5 + v.max(h).min(l) * 0.5;
        }
        Ok(true)
    }
}

#[derive(Clone, Copy)]
struct Sweep {
    steps: usize,
    travel: f64,
    slope: f64,
    motion: f64,
    contact: f64,
}

struct Solver<'a, 'b> {
    surface: &'a ad_geometry::Surface<'b>,
    mesh: &'a Mesh,
    sides: &'a [bool],
    panel: Panel,
    tracks: Vec<Vec<Probe>>,
    stop: &'a AtomicBool,
}

impl Solver<'_, '_> {
    fn run(&self, pts: &[DVec3], sweep: Sweep) -> Result<Option<Vec<DVec3>>> {
        let mut scan = self.surface.track_crossings(self.mesh);
        let mut trial = pts.to_vec();
        let mut shift = vec![DVec3::ZERO; pts.len()];
        for k in 0..sweep.steps {
            ad_geometry::check(self.stop).map_err(author::failure)?;
            let mut push = shift.clone();
            for &ids in &self.panel.triangles {
                let tri = ids.map(|j| trial[j]);
                for track in &self.tracks {
                    let probe = &track[(track.len() - 1) * k / (sweep.steps - 1)];
                    if let Some(hit) = probe.contact(tri) {
                        hit.apply(ids, &shift, &mut push, sweep.travel);
                    }
                }
            }
            for d in &mut push {
                *d = d.clamp_length_max(sweep.travel);
            }
            if !self
                .panel
                .extend(&mut shift, &push, sweep.motion, sweep.slope, self.stop)?
            {
                return Ok(None);
            }
            for (i, v) in trial.iter_mut().enumerate() {
                *v = pts[i] + shift[self.panel.seams[i]].clamp_length_max(sweep.travel);
            }
        }
        // Re-evaluate the exact body surface after insertion. A smaller
        // final pass handles thin contacts missed by the interior probes.
        let coarse = sweep.steps != 0;
        for finish in [false, true] {
            if finish && !coarse {
                break;
            }
            let seed = finish.then(|| trial.clone());
            let pts = seed.as_deref().unwrap_or(pts);
            if finish {
                shift.fill(DVec3::ZERO);
            }
            let slope = if finish { 0.055 } else { sweep.slope };
            let radius = if finish { 0.005 } else { sweep.travel };
            let slack = if finish { 0.00015 } else { sweep.contact };
            let mut active = vec![false; pts.len()];
            for k in 0..if coarse { 10 } else { 6 } {
                let hits = scan(&trial, self.stop).map_err(author::failure)?;
                if hits.is_empty() {
                    break;
                }
                let mut push = shift.clone();
                for (i, &p) in trial.iter().enumerate() {
                    if i % 2048 == 0 {
                        ad_geometry::check(self.stop).map_err(author::failure)?;
                    }
                    if i != self.panel.seams[i]
                        || k > 0 && !active[i] && (!coarse || trial[i] == pts[i])
                    {
                        continue;
                    }
                    let h = self.surface.nearest(p);
                    if let Some(g) = h.gap(p)
                        && g < if finish { 0. } else { 0.0008 }
                    {
                        push[i] += h.normal * (0.0008 - g).min(radius);
                        active[i] = true;
                    }
                }
                for (i, f) in hits.into_iter().enumerate() {
                    if i % 128 == 0 {
                        ad_geometry::check(self.stop).map_err(author::failure)?;
                    }
                    let ids = self.panel.triangles[f.0 as usize];
                    if let Some(hit) = Contact::skin(self.surface, ids.map(|j| trial[j]), finish) {
                        for j in ids {
                            active[j] = true;
                        }
                        hit.apply(ids, &shift, &mut push, radius);
                    }
                }
                for d in &mut push {
                    *d = d.clamp_length_max(radius);
                }
                if !self
                    .panel
                    .extend(&mut shift, &push, slack, slope, self.stop)?
                {
                    return Ok(None);
                }
                for (i, v) in trial.iter_mut().enumerate() {
                    *v = pts[i] + shift[self.panel.seams[i]].clamp_length_max(radius);
                }
            }
            if !finish
                && !self
                    .panel
                    .relax(self.mesh, self.sides, &mut trial, self.stop)?
            {
                return Ok(None);
            }
        }
        Ok(Some(trial))
    }
}

pub(super) fn finish(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    // Limit the work for scans. High-resolution pairs with a registered
    // finger row already have a separate, digit-aware projection.
    if mesh.faces.len() > 250_000 || points.len() > 350_000 {
        return Ok(());
    }
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut best = surface
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?
        .len();
    if best == 0 {
        return Ok(());
    }
    let mut tracks = vec![];
    if mesh.faces.len() <= 12_000 && best < 150 {
        for left in [false, true] {
            if !sides.contains(&left) {
                continue;
            }
            for digit in ["index", "middle", "ring", "pinky", "thumb"] {
                if let Some(track) = Probe::track(profile, &surface, left, digit) {
                    tracks.push(track);
                }
            }
        }
    }
    let solver = Solver {
        surface: &surface,
        mesh,
        sides,
        panel: Panel::new(mesh, points, stop)?,
        tracks,
        stop,
    };
    let samples = (0..points.len()).collect::<Vec<_>>();
    let (n, d) = depth(&surface, points, &samples, stop)?;
    let initial = points.to_vec();
    for sweep in [
        Sweep {
            steps: 33,
            travel: 0.024,
            slope: 0.21,
            motion: 0.0015,
            contact: 0.0008,
        },
        Sweep {
            steps: 48,
            travel: 0.033,
            slope: 0.185,
            motion: 0.0014,
            contact: 0.0006,
        },
        Sweep {
            steps: 0,
            travel: 0.014,
            slope: 0.18,
            motion: 0.,
            contact: 0.0002,
        },
    ] {
        if sweep.steps != 0 && solver.tracks.is_empty() {
            continue;
        }
        let Some(trial) = solver.run(&initial, sweep)? else {
            continue;
        };
        let after = surface
            .crossed_faces_at(mesh, &trial, stop)
            .map_err(author::failure)?
            .len();
        if after >= best || !validate_digits(mesh, &trial, sides, stop)? {
            continue;
        }
        let (m, e) = depth(&surface, &trial, &samples, stop)?;
        if m <= n && e <= d {
            points.copy_from_slice(&trial);
            best = after;
            if best == 0 {
                break;
            }
        }
    }
    if best > 0 {
        let mut trial = points.to_vec();
        contour::panel::ease(
            mesh,
            &surface,
            &mut trial,
            Some(sides),
            contour::panel::Support::Hand,
            stop,
        )?;
        if trial != points && validate_digits(mesh, &trial, sides, stop)? {
            points.copy_from_slice(&trial);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn a_fingertip_can_catch_the_middle_of_a_triangle_with_all_corners_clear() {
        let tri = [
            DVec3::new(-0.02, -0.01, 0.004),
            DVec3::new(0.02, -0.01, 0.004),
            DVec3::new(0., 0.02, 0.004),
        ];
        let probe = Probe {
            centre: DVec3::ZERO,
            radius: 0.009,
        };
        assert!(tri.iter().all(|p| p.distance(probe.centre) > probe.radius));
        let hit = probe.contact(tri).expect("interior contact");
        assert!(hit.bary.min_element() > 0.3);
        let shift = [DVec3::ZERO; 3];
        let mut push = shift;
        hit.apply([0, 1, 2], &shift, &mut push, 0.024);
        assert!(push.iter().all(|d| d.distance(DVec3::Z * 0.005) < 1e-12));
        let once = push;
        hit.apply([0, 1, 2], &shift, &mut push, 0.024);
        for (a, b) in push.into_iter().zip(once) {
            assert!(a.distance(b) < 1e-12);
        }
        assert!(probe.contact(tri.map(|p| p + DVec3::Z * 0.006)).is_none());
        assert!(probe.contact([DVec3::ZERO; 3]).is_none());
    }

    #[test]
    fn inserting_a_finger_clears_a_short_cap_without_moving_an_already_long_one() -> Result<()> {
        let mesh = |positions: Vec<DVec3>, faces: Vec<[u32; 3]>| Mesh {
            positions,
            faces: faces
                .into_iter()
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .collect(),
            slots: 1,
            corners: vec![],
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let body = mesh(
            [
                DVec3::X,
                DVec3::Y,
                -DVec3::X,
                -DVec3::Y,
                DVec3::Z,
                -DVec3::Z,
            ]
            .map(|p| p * 0.007)
            .into(),
            vec![
                [0, 1, 4],
                [1, 2, 4],
                [2, 3, 4],
                [3, 0, 4],
                [1, 0, 5],
                [2, 1, 5],
                [3, 2, 5],
                [0, 3, 5],
            ],
        );
        let stop = AtomicBool::new(false);
        let surface = ad_geometry::Surface::build(&body, &stop).map_err(author::failure)?;
        for z in [0.004, 0.015] {
            let cap = mesh(
                vec![
                    DVec3::new(-0.02, -0.01, z),
                    DVec3::new(0.02, -0.01, z),
                    DVec3::new(0., 0.02, z),
                ],
                vec![[0, 1, 2]],
            );
            assert_eq!(
                surface
                    .crossed_faces(&cap, &stop)
                    .map_err(author::failure)?
                    .len(),
                usize::from(z < 0.007)
            );
            let tracks = vec![vec![Probe {
                centre: DVec3::ZERO,
                radius: 0.009,
            }]];
            let solver = Solver {
                surface: &surface,
                mesh: &cap,
                sides: &[false; 3],
                panel: Panel::new(&cap, &cap.positions, &stop)?,
                tracks,
                stop: &stop,
            };
            let trial = solver
                .run(
                    &cap.positions,
                    Sweep {
                        steps: 2,
                        travel: 0.012,
                        slope: 0.18,
                        motion: 0.001,
                        contact: 0.0008,
                    },
                )?
                .unwrap();
            assert!(
                surface
                    .crossed_faces_at(&cap, &trial, &stop)
                    .map_err(author::failure)?
                    .is_empty()
            );
            for (i, p) in trial.iter().enumerate() {
                assert!(p.distance(cap.positions[i].with_z(z.max(0.009))) < 1e-10);
            }
        }
        Ok(())
    }

    #[test]
    fn large_panels_cannot_open_a_short_bevel_or_change_the_other_hands_scale() -> Result<()> {
        let mut positions = vec![DVec3::ZERO, DVec3::X * 0.001, DVec3::Y * 0.02];
        positions.extend([DVec3::ZERO, DVec3::X, DVec3::Y].map(|p| p * 100.));
        let mesh = Mesh {
            positions,
            faces: [[0, 1, 2], [3, 4, 5]]
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .into(),
            slots: 1,
            corners: vec![],
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let mut points = mesh.positions.clone();
        points[1].x = 0.004;
        for v in &mut points[3..] {
            *v = DVec3::Z + *v * 0.0002;
        }
        let previous = points.clone();
        let stop = AtomicBool::new(false);
        let panel = Panel::new(&mesh, &points, &stop)?;
        assert!(panel.relax(
            &mesh,
            &[false, false, false, true, true, true],
            &mut points,
            &stop
        )?);
        assert!(points[0].distance(points[1]) < 0.0018);
        assert_eq!(&points[3..], &previous[3..]);
        Ok(())
    }

    #[test]
    fn pressure_follows_the_connected_seam_and_not_the_adjacent_finger() -> Result<()> {
        let a = DVec3::ZERO;
        let b = DVec3::X * 0.001;
        let c = DVec3::Y * 0.002;
        let other = DVec3::Z * 0.00005;
        let positions = vec![a, b, c, b, c, b + c, a + other, b + other, c + other];
        let mesh = Mesh {
            positions,
            faces: [[0, 1, 2], [3, 5, 4], [6, 7, 8]]
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .into(),
            slots: 1,
            corners: vec![],
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let stop = AtomicBool::new(false);
        let panel = Panel::new(&mesh, &mesh.positions, &stop)?;
        assert_eq!(panel.seams[1], panel.seams[3]);
        let mut shift = vec![DVec3::ZERO; 9];
        let mut push = shift.clone();
        push[0] = DVec3::Z * 0.008;
        assert!(panel.extend(&mut shift, &push, 0.002, 0.15, &stop)?);
        assert!(shift[5].z > 0.001);
        assert!(shift[6..].iter().all(|&d| d == DVec3::ZERO));
        for (i, edges) in panel.graph.iter().enumerate() {
            for &(j, d) in edges {
                assert!(shift[i].distance(shift[j]) < d * 0.15 + 1e-12);
            }
        }
        let before = shift.clone();
        assert!(
            panel
                .extend(&mut shift, &push, 0.002, 0.15, &AtomicBool::new(true))
                .is_err()
        );
        assert_eq!(shift, before);
        Ok(())
    }
}
