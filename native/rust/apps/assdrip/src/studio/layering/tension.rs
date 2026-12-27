//! Spread a sharp change in spacing over nearby stitches. Work on
//! displacements from the individual fit so the original folds stay put.
use super::*;
use ad_domain::kernel::tension::{Panel, Step};

fn fits_cache_budget(faces: usize, points: usize, surfaces: usize) -> bool {
    surfaces <= crossing_capacity(faces, points, size_of::<bool>())
}

pub(super) fn relax(
    body: &Support,
    below: &[(usize, Obstacle)],
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    stop: &AtomicBool,
) -> Result<()> {
    let source = &layer.source;
    let rest = &source.positions;
    let start = &mesh.positions;
    // Every obstacle needs its own crossing cache for the local rollbacks.
    // Don't attempt an optional relaxation if we can't validate all of it.
    if !fits_cache_budget(source.faces.len(), rest.len(), 1 + below.len()) {
        return Ok(());
    }
    // Frozen IDs are ordered. Check the whole set before the first
    // cancellation point. Each seam root is at or before its source ID.
    if layer
        .frozen
        .last()
        .is_some_and(|&i| i >= start.len().min(rest.len()))
    {
        return Err(invalid("Invalid frozen point in layer."));
    }
    let seam = contour::seam_parents(start, stop)?;
    let mut locked = vec![0u8; rest.len()];
    for &i in &layer.frozen {
        locked[seam[i]] = 1;
    }
    let mut panel = Panel {
        rest,
        start,
        seam: &seam,
        faces: &source.faces,
        locked,
        pass: Default::default(),
        trial: start.clone(),
        outward: layer.settings.outward,
        obstacles: 1 + below.len(),
    };
    let mut scans = Vec::new();
    let mut hits = Vec::new();
    let mut evidence = None;
    let failed = || invalid("Invalid panel tension.");
    loop {
        ad_geometry::check(stop).map_err(author::failure)?;
        let index = match panel.advance(evidence).ok_or_else(failed)? {
            Step::Discard => return Ok(()),
            Step::Accept => {
                Arc::make_mut(mesh).positions = panel.trial;
                return Ok(());
            }
            Step::Continue => {
                evidence = None;
                hits = Vec::new();
                continue;
            }
            Step::Resume => continue,
            Step::Inspect(i) => i,
        };
        // Build caches only on demand. A surface with no new intersections
        // still owes the pending panel a complete, possibly empty, scan.
        if scans.is_empty() {
            for skin in std::iter::once(&body.skin).chain(below.iter().map(|(_, x)| &x.surface)) {
                let mut scan = skin.track_crossings(source);
                let mut existing = vec![false; source.faces.len()];
                for f in scan(start, stop).map_err(author::failure)? {
                    existing[f.0 as usize] = true;
                }
                scans.push((scan, existing));
            }
        }
        let (scan, existing) = scans.get_mut(index).ok_or_else(failed)?;
        drop(hits);
        hits = scan(&panel.trial, stop).map_err(author::failure)?;
        evidence = Some((index, existing.as_slice(), hits.as_slice()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_budget_includes_per_point_change_flags_for_every_surface() {
        let faces = 400_000;
        let points = (64 * 1024 * 1024 / 3 - 13 * faces) / 25;
        assert!(fits_cache_budget(faces, points, 3));
        assert!(!fits_cache_budget(faces, points + 1, 3));
        assert!(!fits_cache_budget(usize::MAX, 1, 1));
        assert!(!fits_cache_budget(1, usize::MAX, 2));
    }

    #[test]
    fn tension_sweep_returns_an_error_for_an_unknown_seam() {
        let rest = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let face = ad_domain::Face {
            vertices: [0, 1, 2].map(ad_domain::VertexId),
            slot: 0,
        };
        let faces = [face];
        let mut panel = Panel {
            rest: &rest,
            start: &rest,
            seam: &[0, 1, usize::MAX],
            faces: &faces,
            locked: vec![0; 3],
            pass: Default::default(),
            trial: rest.to_vec(),
            outward: 55,
            obstacles: 1,
        };
        assert_eq!(panel.advance(None), None);
        assert_eq!(panel.trial, rest);
    }
}
