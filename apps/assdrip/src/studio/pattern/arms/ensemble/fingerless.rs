//! A closed mitten and a decorative wrist band are not fingerless gloves.
//! Require a wrist and five distinct openings before rotating an entire
//! detached glove onto the corresponding hand. Keep each UV seam intact.
use super::{DVec3, Mesh, Profile, bounds};
use glam::DMat3;
use std::collections::BTreeMap;

fn openings(mesh: &Mesh, points: &[DVec3], ids: &[usize]) -> Option<[DVec3; 6]> {
    let mut keys = BTreeMap::new();
    let mut welded = BTreeMap::new();
    for &i in ids {
        let key = points[i].to_array().map(f64::to_bits);
        welded.insert(i, *keys.entry(key).or_insert(i));
    }
    let mut edges = BTreeMap::new();
    for face in &mesh.faces {
        let [a, b, c] = face.vertices.map(|i| welded.get(&(i.0 as usize)).copied());
        if [a, b, c] == [None; 3] {
            continue;
        }
        let (a, b, c) = (a?, b?, c?);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let count = edges.entry((u.min(v), u.max(v))).or_insert(0);
            *count += 1;
            if *count > 2 {
                return None;
            }
        }
    }
    let mut rim = BTreeMap::<usize, Vec<usize>>::new();
    for ((a, b), count) in edges {
        if count == 1 {
            rim.entry(a).or_default().push(b);
            rim.entry(b).or_default().push(a);
        }
    }
    let mut holes = vec![];
    while let Some(&start) = rim.keys().next() {
        let mut current = start;
        let mut prev = start;
        let mut ring = vec![];
        loop {
            ring.push(points[current]);
            let [a, b]: [usize; 2] = rim.remove(&current)?.try_into().ok()?;
            (prev, current) = (current, if a == prev { b } else { a });
            if current == start {
                break;
            }
        }
        if ring.len() < 5 || holes.len() == 6 {
            return None;
        }
        let center = ring.iter().sum::<DVec3>() / ring.len() as f64;
        let radius = ring.iter().map(|p| p.distance(center)).sum::<f64>() / ring.len() as f64;
        holes.push((center, radius));
    }
    holes.sort_by(|a, b| b.1.total_cmp(&a.1));
    if holes.len() != 6 || holes[0].1 < 1.6 * holes[1].1 || holes[5].1 < 0.002 {
        return None;
    }
    let mut p: [DVec3; 6] = std::array::from_fn(|i| holes[i].0);
    let center = p[1..].iter().sum::<DVec3>() / 5.;
    p[1..].sort_by(|a, b| {
        b.distance_squared(center)
            .total_cmp(&a.distance_squared(center))
    });
    let thumb = p[1];
    if thumb.distance(center) < 1.25 * p[2].distance(center) {
        return None;
    }
    p[2..].sort_by(|a, b| {
        a.distance_squared(thumb)
            .total_cmp(&b.distance_squared(thumb))
    });
    Some(p)
}

fn frame(p: &[DVec3; 6]) -> Option<DMat3> {
    let forward = (p[2..].iter().sum::<DVec3>() / 4. - p[0]).try_normalize()?;
    let normal = (p[2] - p[5]).cross(forward).try_normalize()?;
    Some(DMat3::from_cols(forward.cross(normal), forward, normal))
}

pub(super) fn place(
    mesh: &Mesh,
    points: &[DVec3],
    ids: &[usize],
    profile: &Profile,
    height: f64,
) -> Option<Vec<(usize, DVec3)>> {
    if ids.is_empty() {
        return Some(vec![]);
    }
    let mut result = Vec::with_capacity(ids.len());
    for (sign, side) in [(-1., "r"), (1., "l")] {
        let group = ids
            .iter()
            .copied()
            .filter(|&i| points[i].x * sign > 0.)
            .collect::<Vec<_>>();
        let (lo, hi) = bounds(group.iter().map(|&i| points[i]))?;
        if (hi - lo).max_element() > 0.13 {
            return None;
        }
        let from = openings(mesh, points, &group)?;
        let bone = |name: &str| {
            let key = format!("{name}_{side}");
            profile
                .rig
                .0
                .iter()
                .find(|b| b.name == key)
                .map(|b| b.bind.w_axis.truncate())
        };
        let mut to = [DVec3::ZERO; 6];
        to[0] = bone("hand")?.lerp(bone("lowerarm")?, 0.17);
        for (i, finger) in ["thumb", "index", "middle", "ring", "pinky"]
            .into_iter()
            .enumerate()
        {
            let a = if i == 0 { 2 } else { 1 };
            to[i + 1] =
                bone(&format!("{finger}_0{a}"))?.lerp(bone(&format!("{finger}_0{}", a + 1))?, 0.55);
        }
        let rotation = frame(&to)? * frame(&from)?.transpose();
        let pose = |p| to[0] + rotation * (p - from[0]) * height;
        let corrections: [DVec3; 6] = std::array::from_fn(|i| to[i] - pose(from[i]));
        if corrections.iter().any(|d| d.length() > 0.02 * height) {
            return None;
        }
        for i in group {
            let p = points[i];
            let weights = from.map(|a| 1. / (p.distance_squared(a) + 0.000025).powi(2));
            let delta = weights
                .iter()
                .zip(corrections)
                .map(|(&w, d)| w * d)
                .sum::<DVec3>()
                / weights.iter().sum::<f64>();
            result.push((i, pose(p) + delta));
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn identify_distinct_openings_but_not_an_extra_torn_edge() {
        let wrist = DVec3::new(0.3, 0., 0.);
        let mut mesh = super::super::tests::suit();
        mesh.positions.clear();
        let centers = [
            wrist,
            wrist + DVec3::new(-0.04, -0.05, 0.02),
            wrist + DVec3::new(-0.018, -0.08, 0.),
            wrist + DVec3::new(-0.006, -0.085, 0.),
            wrist + DVec3::new(0.006, -0.082, 0.),
            wrist + DVec3::new(0.018, -0.078, 0.),
        ];
        for i in [3, 0, 2, 5, 4, 1] {
            let radius = if i == 0 { 0.016 } else { 0.005 };
            let k = mesh.positions.len() as u32;
            mesh.positions.push(centers[i] + DVec3::Y * 0.001);
            for j in 0..8 {
                let angle = f64::from(j) * std::f64::consts::TAU / 8.;
                mesh.positions
                    .push(centers[i] + DVec3::new(angle.cos(), 0., angle.sin()) * radius);
                mesh.faces.push(Face {
                    vertices: [k, k + 1 + j, k + 1 + (j + 1) % 8].map(VertexId),
                    slot: 0,
                });
            }
        }
        let ids = (0..mesh.positions.len()).collect::<Vec<_>>();
        let found = openings(&mesh, &mesh.positions, &ids).unwrap();
        for (center, p) in centers.into_iter().zip(found) {
            assert!(center.distance(p) < 1e-10);
        }
        mesh.faces.truncate(mesh.faces.len() - 8);
        assert!(openings(&mesh, &mesh.positions, &ids).is_none());
    }
}
