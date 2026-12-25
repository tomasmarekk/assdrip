//! Close tiny holes in a proposed cut through a noisy scanned wrist cap.
//! A bevel can point across the cap even though its neighbours face the
//! forearm. Leaving that triangle in the copy creates a floating shard.
use super::*;
use std::collections::HashMap;

pub(in crate::studio::accessory) fn include_slivers(
    faces: &[ad_domain::Face],
    points: &[DVec3],
    remove: &mut [bool],
    stop: &AtomicBool,
) -> Result<()> {
    // Use exact positions to join split UV corners, never a spatial
    // tolerance. Only match the same part and material.
    let key = |p: DVec3| p.to_array().map(|n| if n == 0. { 0 } else { n.to_bits() });
    let vertices = |face: &ad_domain::Face| face.vertices.map(|v| points[v.0 as usize]);
    fn edges<T: Copy>([a, b, c]: [T; 3]) -> [(T, T); 3] {
        [(a, b), (b, c), (c, a)]
    }
    let mut ids = HashMap::new();
    let mut selected = HashMap::new();
    let mut original = vec![false; points.len()];
    for (i, f) in faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if !remove[i] {
            continue;
        }
        for v in f.vertices {
            original[v.0 as usize] = true;
        }
        let v = vertices(f).map(|p| {
            let next = ids.len();
            *ids.entry((f.slot, key(p))).or_insert(next)
        });
        for e in edges(v) {
            *selected.entry(e).or_insert(0usize) += 1;
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    // Retain every component still connected to a sleeve or decoration,
    // even if the contact with it is a single corner.
    let mut outside = vec![false; ids.len()];
    let mut links = vec![Vec::new(); ids.len()];
    let mut small = vec![];
    let mut kept = HashMap::new();
    for (i, f) in faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if remove[i] {
            continue;
        }
        let v = vertices(f).map(|p| ids.get(&(f.slot, key(p))).copied());
        let [Some(a), Some(b), Some(c)] = v else {
            for j in v.into_iter().flatten() {
                outside[j] = true;
            }
            continue;
        };
        let row = [a, b, c];
        for j in row {
            links[j].push(small.len());
        }
        small.push((i, row));
        for edge in edges(row) {
            *kept.entry(edge).or_insert(0usize) += 1;
        }
    }
    let mut seen = vec![false; small.len()];
    for seed in 0..small.len() {
        if seed % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        if seen[seed] {
            continue;
        }
        let mut stack = vec![seed];
        let mut island = vec![];
        let mut eligible = true;
        let mut boundary = 0;
        while let Some(index) = stack.pop() {
            if std::mem::replace(&mut seen[index], true) {
                continue;
            }
            if island.len() % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let (i, row) = small[index];
            island.push(i);
            let p = vertices(&faces[i]);
            eligible &= edges([0, 1, 2])
                .into_iter()
                .all(|(a, b)| p[a].distance_squared(p[b]) <= 0.005f64.powi(2));
            for (a, b) in edges(row) {
                stack.append(&mut links[a]);
                // Every exposed edge must have exactly one reversed
                // neighbour from the cap. Exclude overlapping surfaces.
                let cap = selected.get(&(b, a)).copied().unwrap_or(0);
                boundary += cap;
                eligible &= !outside[a]
                    && a != b
                    && !selected.contains_key(&(a, b))
                    && kept[&(a, b)] == 1
                    && cap + kept.get(&(b, a)).copied().unwrap_or(0) == 1;
            }
        }
        // A coincident but independently authored embellishment can
        // share positions. A cap fragment must have belonged to the
        // original panel by point identity as well.
        if eligible
            && island.len() <= 8
            && boundary >= 3
            && island
                .iter()
                .any(|&i| faces[i].vertices.iter().any(|v| original[v.0 as usize]))
        {
            for i in island {
                remove[i] = true;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    fn panel() -> (Vec<Face>, Vec<DVec3>) {
        // A triangular hole in the preview selection. The corners in
        // the centre are split along their UV seams at two of the edges.
        let points = [
            [0., 0.],
            [1., 0.],
            [0., 1.],
            [0., -1.],
            [1., 1.],
            [-1., 0.],
            [0., 0.],
            [1., 0.],
            [0., 1.],
        ]
        .map(|[x, y]| DVec3::new(x * 0.001, y * 0.001, 0.));
        let faces = [[1, 0, 3], [2, 1, 4], [0, 2, 5], [0, 7, 8]].map(|v| Face {
            vertices: v.map(VertexId),
            slot: 0,
        });
        (faces.into(), points.into())
    }

    #[test]
    fn only_a_disconnected_interior_sliver_joins_the_proposed_cut() -> Result<()> {
        let (faces, points) = panel();
        let stop = AtomicBool::new(false);
        let mut cut = [true, true, true, false];
        include_slivers(&faces, &points, &mut cut, &stop)?;
        assert_eq!(cut, [true; 4]);
        let mut edge = [true, true, false, false];
        include_slivers(&faces, &points, &mut edge, &stop)?;
        assert_eq!(edge, [true, true, false, false]);
        let mut attached = faces.clone();
        attached.push(Face {
            vertices: [0, 3, 5].map(VertexId),
            slot: 0,
        });
        let mut border = [true, true, true, false, false];
        include_slivers(&attached, &points, &mut border, &stop)?;
        assert_eq!(border, [true, true, true, false, false]);
        assert!(include_slivers(&faces, &points, &mut cut, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn coincident_decoration_and_doubled_panels_are_preserved() -> Result<()> {
        let (faces, points) = panel();
        let stop = AtomicBool::new(false);
        for case in 0..4 {
            let mut candidates = faces.clone();
            match case {
                0 => candidates[3].vertices = [6, 7, 8].map(VertexId),
                1 => candidates[3].slot = 1,
                2 => candidates.push(faces[3].clone()),
                _ => candidates[3].vertices.swap(1, 2),
            }
            let mut cut = vec![false; candidates.len()];
            cut[..3].fill(true);
            let original = cut.clone();
            include_slivers(&candidates, &points, &mut cut, &stop)?;
            assert_eq!(cut, original);
        }
        Ok(())
    }
}
