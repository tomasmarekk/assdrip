//! Resolve distinct source axes on complete islands. The initial bounds
//! gate runs before building the topology. All edits use a pending mesh.
use super::*;
use ad_domain::kernel::pattern::{frames::Assembly, ground::Islands};

pub(in crate::studio::pattern) fn assemble(
    mesh: &Mesh,
    lo: DVec3,
    hi: DVec3,
    stop: &AtomicBool,
) -> Result<Option<Mesh>> {
    let Some(mut plan) = Assembly::plan(lo, hi).map_err(pattern_error)? else {
        return Ok(None);
    };
    let groups = ground::islands(mesh, stop)?;
    ad_geometry::check(stop).map_err(author::failure)?;
    let Some(mut labels) = plan.scan(&mesh.positions, &groups).map_err(pattern_error)? else {
        return Ok(None);
    };
    if labels.contains(&0) {
        attach_trim(mesh, &mut labels, &groups, stop)?;
    }
    drop(groups);
    let mut work = mesh.clone();
    plan.apply(&mut work.positions, &labels, stop)
        .map_err(pattern_error)?;
    Ok(Some(work))
}

// A fastener belongs to one frame as a whole. Query its centre on the
// original labelled surface so it can never attach to another fastener.
fn attach_trim(mesh: &Mesh, labels: &mut [u8], groups: &Islands, stop: &AtomicBool) -> Result<()> {
    let surface =
        ad_geometry::Surface::filtered(mesh, stop, |face| labels[face.vertices[0].0 as usize] != 0)
            .map_err(author::failure)?;
    let trim: Vec<_> = groups
        .iter()
        .filter(|ids| ids.first().is_some_and(|&i| labels[i] == 0))
        .collect();
    let mut hits = [ad_geometry::Hit::default(); 128];
    let mut centers = Vec::with_capacity(128);
    for batch in trim.chunks(128) {
        ad_geometry::check(stop).map_err(author::failure)?;
        centers.clear();
        for ids in batch {
            let center = middle(ids.iter().map(|&i| mesh.positions[i]))
                .ok_or_else(|| pattern_error(kernel::Fault::Kernel))?;
            centers.push(center);
        }
        surface
            .nearest_batch(&centers, &mut hits[..batch.len()])
            .map_err(author::failure)?;
        for (ids, hit) in batch.iter().zip(hits.iter()) {
            let side = labels[mesh.faces[hit.face.0 as usize].vertices[0].0 as usize];
            for &i in ids.iter() {
                labels[i] = side;
            }
        }
    }
    Ok(())
}
