//! Two complete hands may share one primitive and overlap in the
//! source. Keep every connected component intact, including cuff trim.
use super::*;

struct Hand {
    extent: f64,
    centre: DVec3,
    thumb: f64,
}

fn inspect(mesh: &Mesh, adjacent: &[Vec<usize>], part: &[usize]) -> Option<Hand> {
    let (lo, hi) = bounds(part.iter().map(|&i| mesh.positions[i]));
    let centre = (lo + hi) * 0.5;
    let extent = (hi - lo).max_element();
    if extent <= 1e-10 {
        return None;
    }
    let samples = part
        .iter()
        .map(|&i| (mesh.positions[i] - centre) / extent)
        .collect::<Vec<_>>();
    let mut local = vec![0; adjacent.len()];
    for (i, &j) in part.iter().enumerate() {
        local[j] = i;
    }
    let links = part
        .iter()
        .map(|&j| adjacent[j].iter().map(|&k| local[k]).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let axis = DVec3::AXES[(hi - lo).max_position()];
    let thumb = landmarks::palm_depth(&samples, &links, axis)?;
    Some(Hand {
        extent,
        centre,
        thumb,
    })
}

fn first_left(a: &Hand, b: &Hand) -> Option<bool> {
    let scale = a.extent.max(b.extent);
    if a.extent.min(b.extent) < 0.80 * scale || a.centre.distance(b.centre) < 0.25 * scale {
        return None;
    }
    // Require two distinct, opposing thumb lobes. Near-planar scans
    // are too ambiguous for an automatic assignment to either side.
    if a.thumb.abs().min(b.thumb.abs()) < 0.025
        || a.thumb * b.thumb >= 0.
        || (a.thumb - b.thumb).abs() < 0.08
    {
        return None;
    }
    Some(a.thumb > b.thumb)
}

pub(super) fn split(mesh: &Mesh) -> Option<Vec<bool>> {
    // Bound import-time detection. Larger assets and separated meshes
    // retain the usual name and plane tests.
    if !(512..=32768).contains(&mesh.positions.len())
        || mesh.faces.len() > 65536
        || pair_possible(mesh)
    {
        return None;
    }
    let seams = contour::seam_parents(&mesh.positions);
    let mut adjacent = vec![vec![]; seams.len()];
    for f in &mesh.faces {
        let [a, b, c] = f.vertices.map(|v| seams[v.0 as usize]);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            adjacent[u].push(v);
            adjacent[v].push(u);
        }
    }
    let mut components = vec![];
    let mut labels = vec![usize::MAX; seams.len()];
    for &i in &seams {
        if labels[i] != usize::MAX {
            continue;
        }
        if components.len() >= 16 || adjacent[i].is_empty() {
            return None;
        }
        let mut part = vec![i];
        labels[i] = components.len();
        let mut j = 0;
        while j < part.len() {
            for &k in &adjacent[part[j]] {
                if labels[k] == usize::MAX {
                    labels[k] = components.len();
                    part.push(k);
                }
            }
            j += 1;
        }
        components.push(part);
    }
    let mut order = (0..components.len()).collect::<Vec<_>>();
    order.sort_unstable_by_key(|&i| std::cmp::Reverse(components[i].len()));
    if order.len() < 2 || !order.len().is_multiple_of(2) {
        return None;
    }
    // Every part, including small buckles or wrist tabs, must have a
    // counterpart with matching topology after rejoining UV splits.
    for pair in order.chunks_exact(2) {
        let signature = |i: usize| {
            let mut degrees = components[i]
                .iter()
                .map(|&p| adjacent[p].len())
                .collect::<Vec<_>>();
            degrees.sort_unstable();
            degrees
        };
        if signature(pair[0]) != signature(pair[1]) {
            return None;
        }
    }
    let [a, b] = [order[0], order[1]];
    let n = components[a].len();
    if n < 200 || n * 3 < components.iter().map(Vec::len).sum::<usize>() {
        return None;
    }
    let hand = inspect(mesh, &adjacent, &components[a])?;
    let other = inspect(mesh, &adjacent, &components[b])?;
    let mut side = vec![false; components.len()];
    side[a] = first_left(&hand, &other)?;
    side[b] = !side[a];
    let scale = hand.extent.max(other.extent);
    for pair in order[2..].chunks_exact(2) {
        for &k in pair {
            let part = &components[k];
            let distance = |idx: usize| {
                let mut total = 0.;
                let mut count = 0;
                for &i in part.iter().step_by(part.len().div_ceil(16)) {
                    let p = mesh.positions[i];
                    let closest = components[idx]
                        .iter()
                        .map(|&j| p.distance_squared(mesh.positions[j]))
                        .fold(f64::INFINITY, f64::min);
                    total += closest.sqrt();
                    count += 1;
                }
                total / count as f64
            };
            let (u, v) = (distance(a), distance(b));
            if u.min(v) > 0.08 * scale || u.min(v) * 2. >= u.max(v) {
                return None;
            }
            side[k] = if u < v { side[a] } else { side[b] };
        }
        if side[pair[0]] == side[pair[1]] {
            return None;
        }
    }
    Some(seams.into_iter().map(|i| side[labels[i]]).collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(mesh: &mut Mesh, mirrored: bool) {
        use ad_domain::{Face, VertexId};
        mesh.faces.clear();
        mesh.positions.clear();
        for (i, s) in [-1., if mirrored { 1. } else { -1. }]
            .into_iter()
            .enumerate()
        {
            let mut emit = |x: f64, y: f64, z: f64| {
                let id = VertexId(mesh.positions.len() as u32);
                mesh.positions
                    .push(DVec3::new(x + i as f64 * 0.293, y, s * z));
                id
            };
            let mut face = |a, b, c| {
                mesh.faces.push(Face {
                    vertices: [a, b, c],
                    slot: 0,
                })
            };
            let a = emit(-0.15, 0.65, 0.);
            let b = emit(0.15, 0.65, 0.);
            let thumb = emit(0.31, 0.08, 0.14);
            face(a, b, thumb);
            for (j, h) in [0.20, 0.31, 0.35, 0.29].into_iter().enumerate() {
                let x = j as f64 * 0.10 - 0.15;
                let mut edge = [a, b];
                for k in 0..34 {
                    let t = k as f64 / 33.;
                    let y = 0.04 - (0.04 + h) * t;
                    let z = 0.06 * t * t;
                    let l = emit(x - 0.03, y, z);
                    let r = emit(x + 0.03, y, z);
                    face(edge[0], edge[1], l);
                    face(l, edge[1], r);
                    edge = [l, r];
                }
            }
        }
    }

    #[test]
    fn one_flat_thumb_cannot_establish_a_pair() {
        let a = Hand {
            extent: 1.,
            centre: DVec3::ZERO,
            thumb: 0.11,
        };
        let b = Hand {
            extent: 1.,
            centre: DVec3::X * 0.42,
            thumb: -0.001,
        };
        assert_eq!(first_left(&a, &b), None);
        assert_eq!(first_left(&b, &a), None);
    }

    #[test]
    fn overlapped_finger_rows_only_split_on_opposite_sides() -> Result<()> {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let mut draft = ad_import::read(&fixture)?;
        sample(&mut draft.mesh, true);
        draft.parts = vec![ad_import::Part {
            name: "mesh".into(),
            faces: 0..draft.mesh.faces.len(),
        }];
        let count = draft.mesh.positions.len();
        let hands = split(&draft.mesh).unwrap();
        assert!(hands[..count / 2].iter().all(|s| !*s));
        assert!(hands[count / 2..].iter().all(|s| *s));
        assert!(supports_pair(&draft));
        assert_eq!(sides(&draft, Kind::Gloves)?.unwrap(), hands);
        assert_eq!(
            sides(&draft, Kind::GloveRight)?.unwrap(),
            vec![false; count]
        );
        assert_eq!(sides(&draft, Kind::GloveLeft)?.unwrap(), vec![true; count]);
        draft.mesh.faces[0].vertices[0] = ad_domain::VertexId((count - 1) as u32);
        assert!(split(&draft.mesh).is_none());
        sample(&mut draft.mesh, false);
        assert!(split(&draft.mesh).is_none());
        Ok(())
    }
}
