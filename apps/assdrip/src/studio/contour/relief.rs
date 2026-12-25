//! Reduce isolated, deep contacts left at the edge of a collar or hem.
//! Translating just the buried vertex would split its seam and may turn a
//! small triangle inside out. Carry its neighbourhood on a smooth field.
use super::*;

struct Patch {
    centre: DVec3,
    delta: DVec3,
    core: f64,
    radius: f64,
}

impl Patch {
    fn new(centre: DVec3, delta: DVec3) -> Self {
        // Smoothstep has a maximum slope of 1.5. This radius limits
        // differential motion along any edge to a third of its length.
        let delta = delta.clamp_length_max(0.026);
        Self {
            centre,
            delta,
            core: 0.,
            radius: (delta.length() * 4.6).max(0.012),
        }
    }

    // A pleat can bridge the skin with both endpoints already clear. Sample
    // inside a confirmed crossing, including the edges. Skip large panels and
    // deep cuts through a limb. Those can be sealed openings, not local folds.
    fn fold(skin: &Surface, tri: [DVec3; 3]) -> Option<Self> {
        let [a, b, c] = tri;
        if [a - b, b - c, c - a]
            .iter()
            .any(|e| e.length_squared() > 0.12_f64.powi(2))
        {
            return None;
        }
        let mut depth = 0.;
        let mut normal = DVec3::ZERO;
        for i in 0..=8 {
            for j in 0..=8 - i {
                let p = a + (b - a) * f64::from(i) * 0.125 + (c - a) * f64::from(j) * 0.125;
                let near = skin.nearest(p);
                if let Some(gap) = near.gap(p)
                    && -gap > depth
                {
                    depth = -gap;
                    normal = near.normal;
                }
            }
        }
        if depth <= 0. || depth > 0.014 {
            return None;
        }
        // A flat centre translates all three corners equally. In particular
        // a long edge cannot clear the skin by moving just its midpoint.
        let centre = (a + b + c) / 3.;
        let core = tri
            .into_iter()
            .map(|p| p.distance(centre))
            .fold(0., f64::max);
        Some(Self {
            centre,
            delta: normal * (depth + 0.001),
            core,
            radius: (6. * (depth + 0.001)).max(0.040),
        })
    }

    fn adjusted(&self, amount: f64, width: f64) -> Self {
        Self {
            centre: self.centre,
            delta: self.delta * amount,
            radius: (self.radius * amount).max(0.040),
            core: (self.core * width).min(0.080),
        }
    }

    fn map(&self, p: DVec3) -> DVec3 {
        let d = p.distance_squared(self.centre);
        if d >= (self.core + self.radius).powi(2) {
            return p;
        }
        let t = 1. - (d.sqrt() - self.core).max(0.) / self.radius;
        p + self.delta * (t * t * (3. - 2. * t))
    }
}
fn valid(mesh: &Mesh, initial: &[DVec3], trial: &[DVec3], stop: &AtomicBool) -> Result<bool> {
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let old = f.vertices.map(|id| initial[id.0 as usize]);
        let new = f.vertices.map(|id| trial[id.0 as usize]);
        if old == new {
            continue;
        }
        let n = |[a, b, c]: [DVec3; 3]| (b - a).cross(c - a);
        if n(old).dot(n(new)) <= 0. || n(new).length_squared() < 1e-28 {
            return Ok(false);
        }
        for (j, k) in [(0, 1), (1, 2), (2, 0)] {
            let d = old[j] - old[k];
            if (new[j] - new[k] - d).length_squared() > 0.34_f64.powi(2) * d.length_squared() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

// A face which used to be fully buried may now emerge. Do not trade
// an old crossing for one on a previously clear panel.
fn buried(skin: &Surface, mesh: &Mesh, points: &[DVec3], id: ad_domain::FaceId) -> bool {
    mesh.faces[id.0 as usize].vertices.iter().any(|v| {
        let p = points[v.0 as usize];
        skin.nearest(p).gap(p).is_some_and(|g| g < -0.0001)
    })
}

fn improves(
    skin: &Surface,
    before: &[DVec3],
    after: &[DVec3],
    stop: &AtomicBool,
    fewer_crossings: bool,
) -> Result<bool> {
    let mut improved = false;
    let mut uncertain = 0;
    for (i, (&p, &q)) in before.iter().zip(after).enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if p == q {
            continue;
        }
        let ap = skin.nearest(p).gap(p);
        let a = ap.unwrap_or_default();
        let b = skin.nearest(q).gap(q);
        uncertain += i32::from(b.is_none()) - i32::from(ap.is_none());
        if a < -0.0001 && b.is_none() {
            return Ok(false);
        }
        let b = b.unwrap_or_default();
        if b < -0.0001 && (a >= -0.0001 || b < a) {
            return Ok(false);
        }
        improved |= a < -0.0001 && b > a + 0.0001;
    }
    Ok(if fewer_crossings {
        uncertain <= 0
    } else {
        improved
    })
}

pub(in crate::studio) fn ease(
    skin: &Surface,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut scan = skin.track_crossings(mesh);
    let hits = scan(points, stop).map_err(author::failure)?;
    if hits.is_empty() {
        return Ok(());
    }
    let mut boundary = vec![false; points.len()];
    for id in &hits {
        for v in mesh.faces[id.0 as usize].vertices {
            boundary[v.0 as usize] = true
        }
    }
    // A deeply embedded corner can belong only to a neighbouring triangle.
    let mut nearby = boundary.clone();
    for f in &mesh.faces {
        if f.vertices.iter().any(|v| boundary[v.0 as usize]) {
            for v in f.vertices {
                nearby[v.0 as usize] = true
            }
        }
    }
    let mut candidates = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if !nearby[i] {
            continue;
        }
        let hit = skin.nearest(p);
        if let Some(gap) = hit.gap(p)
            && gap < -0.0001
        {
            candidates.push((gap, Patch::new(p, hit.normal * (0.001 - gap))));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let initial = points.to_vec();
    let mut trial = initial.clone();
    let mut best = hits.len();
    let mut centres = Vec::new();
    // Bound the extra work per drape and shrink the support along with
    // each trial. Opposing sides of a small opening can be close together.
    for (_, patch) in candidates {
        if centres
            .iter()
            .any(|&p| patch.centre.distance_squared(p) < 0.018_f64.powi(2))
        {
            continue;
        }
        if centres.len() >= 6 {
            break;
        }
        centres.push(patch.centre);
        for amount in [1., 0.65, 0.39, 0.19, 0.09] {
            let patch = Patch::new(patch.centre, patch.delta * amount);
            ad_geometry::check(stop).map_err(author::failure)?;
            for (&p, q) in points.iter().zip(&mut trial) {
                *q = patch.map(p)
            }
            if !valid(mesh, &initial, &trial, stop)? {
                continue;
            }
            let count = scan(&trial, stop).map_err(author::failure)?.len();
            if count <= best && improves(skin, points, &trial, stop, false)? {
                points.copy_from_slice(&trial);
                best = count;
                break;
            }
        }
        if best == 0 {
            break;
        }
    }

    // Limit this to isolated contacts. A widespread collision needs a
    // different registration. Never use a partial scan to accept a change.
    if best == 0 || best > 256 {
        return Ok(());
    }
    let mut hits = scan(points, stop).map_err(author::failure)?;
    let mut folds = Vec::new();
    for &id in &hits {
        ad_geometry::check(stop).map_err(author::failure)?;
        let tri = mesh.faces[id.0 as usize]
            .vertices
            .map(|v| points[v.0 as usize]);
        if let Some(patch) = Patch::fold(skin, tri) {
            folds.push((id, patch));
        }
    }
    if folds.is_empty() {
        return Ok(());
    }
    folds.sort_by(|a, b| {
        b.1.delta
            .length_squared()
            .total_cmp(&a.1.delta.length_squared())
    });
    let start = points.to_vec();
    centres.clear();
    for (id, fold) in folds {
        if hits.is_empty() || centres.len() >= 24 {
            break;
        }
        if !hits.contains(&id)
            || centres
                .iter()
                .any(|&p| fold.centre.distance_squared(p) < 0.009_f64.powi(2))
        {
            continue;
        }
        centres.push(fold.centre);
        // Retry with different support if the falloff would turn a thin
        // bevel inside out. Validate against the original drape each time.
        for patch in [
            fold.adjusted(1., 1.),
            fold.adjusted(1., 0.4),
            fold.adjusted(1., 2.2),
            fold.adjusted(0.5, 0.55),
        ] {
            ad_geometry::check(stop).map_err(author::failure)?;
            for (i, q) in trial.iter_mut().enumerate() {
                let p = points[i];
                let moved = patch.map(p);
                *q = if moved == p {
                    p
                } else {
                    let local = start[i] + (moved - start[i]).clamp_length_max(0.015);
                    initial[i] + (local - initial[i]).clamp_length_max(0.026)
                };
            }
            if !valid(mesh, &initial, &trial, stop)? {
                continue;
            }
            let next = scan(&trial, stop).map_err(author::failure)?;
            if next.len() < hits.len()
                && next
                    .iter()
                    .all(|&id| hits.contains(&id) || buried(skin, mesh, points, id))
                && improves(skin, points, &trial, stop, true)?
            {
                points.copy_from_slice(&trial);
                hits = next;
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Face, Skin, VertexId};
    use glam::{Vec2, Vec3};

    fn panel(p: &[[f64; 3]], faces: &[[u32; 3]]) -> Mesh {
        Mesh {
            positions: p.iter().copied().map(DVec3::from_array).collect(),
            faces: faces
                .iter()
                .map(|f| Face {
                    vertices: f.map(VertexId),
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
            slots: 1,
            uv_sets: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; p.len() + 1],
                influences: vec![],
            },
        }
    }
    #[test]
    fn an_embedded_vertex_can_clear_the_surface_without_opening_a_uv_seam() -> Result<()> {
        let body = panel(
            &[[-0.2, -0.2, 0.], [0.2, -0.2, 0.], [0., 0.2, 0.]],
            &[[0, 1, 2]],
        );
        let mesh = panel(
            &[
                [-0.02, -0.02, 0.005],
                [0., 0., -0.007],
                [-0.02, 0.02, 0.005],
                [0., 0., -0.007],
                [0.02, 0., 0.005],
            ],
            &[[0, 1, 2], [2, 3, 4]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 2);
        ease(&skin, &mesh, &mut points, &stop)?;
        assert_eq!(points[1], points[3]);
        assert!(points.iter().all(|p| p.z > 0.));
        assert!(
            skin.crossed_faces_at(&mesh, &points, &stop)
                .unwrap()
                .is_empty()
        );
        let clear = points.clone();
        ease(&skin, &mesh, &mut points, &stop)?;
        assert_eq!(points, clear);
        assert!(ease(&skin, &mesh, &mut points, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn fold_relief_moves_an_edge_clear_without_tearing_the_hem_or_shifting_remote_trim()
    -> Result<()> {
        // A shallow ridge between two clear corners. The original vertex
        // pressure stage sees no buried points at all.
        let body = panel(
            &[
                [-0.16, -0.16, -0.045],
                [0., -0.16, 0.004],
                [0.16, -0.16, -0.045],
                [-0.16, 0.16, -0.045],
                [0., 0.16, 0.004],
                [0.16, 0.16, -0.045],
            ],
            &[[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
        );
        let mesh = panel(
            &[
                [-0.03, -0.01, 0.],
                [0.03, -0.01, 0.],
                [-0.03, 0.01, 0.],
                [0.03, -0.01, 0.],
                [0.03, 0.01, 0.],
                [-0.03, 0.01, 0.],
                [0.12, 0., 0.],
                [0.12, 0.01, 0.],
                [0.11, 0., 0.],
            ],
            &[[0, 1, 2], [3, 4, 5], [6, 7, 8]],
        );
        let stop = AtomicBool::new(false);
        let skin = Surface::build(&body, &stop).unwrap();
        let mut points = mesh.positions.clone();
        assert!(
            points
                .iter()
                .all(|&p| skin.nearest(p).gap(p).is_some_and(|g| g > 0.))
        );
        assert_eq!(skin.crossed_faces(&mesh, &stop).unwrap().len(), 2);
        ease(&skin, &mesh, &mut points, &stop)?;
        assert!(
            skin.crossed_faces_at(&mesh, &points, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(points[1], points[3]);
        assert_eq!(points[2], points[5]);
        assert_eq!(&points[6..], &mesh.positions[6..]);
        assert!(valid(&mesh, &mesh.positions, &points, &stop)?);
        // A broad closure across the same opening must not pull the
        // surrounding panels along with it.
        let cap = panel(
            &[[-0.1, -0.01, 0.], [0.1, -0.01, 0.], [0.1, 0.01, 0.]],
            &[[0, 1, 2]],
        );
        assert_eq!(skin.crossed_faces(&cap, &stop).unwrap().len(), 1);
        let mut points = cap.positions.clone();
        ease(&skin, &cap, &mut points, &stop)?;
        assert_eq!(points, cap.positions);
        Ok(())
    }
    #[test]
    fn a_clearance_attempt_may_not_invert_or_elongate_a_face() -> Result<()> {
        let mesh = panel(
            &[[0., 0., 0.], [0.01, 0., 0.], [0., 0.01, 0.]],
            &[[0, 1, 2]],
        );
        for scale in [-0.5, 1.6] {
            let mut trial = mesh.positions.clone();
            trial[1] *= scale;
            assert!(!valid(
                &mesh,
                &mesh.positions,
                &trial,
                &AtomicBool::new(false)
            )?);
        }
        Ok(())
    }
}
