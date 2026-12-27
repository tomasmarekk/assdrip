//! A panel may bridge a crease with every vertex already outside.
//! Translate the patch along a separating direction of the intersecting
//! triangles, carrying its lining and trim on a shared displacement field.
use super::*;

pub(super) fn relieve(
    body: &Mesh,
    skin: &Surface,
    mesh: &Mesh,
    points: &mut [DVec3],
    stage: Stage,
    stop: &AtomicBool,
) -> Result<()> {
    let mut scan = skin.track_crossings(mesh);
    let hits = scan(points, stop).map_err(author::failure)?;
    if hits.is_empty() {
        return Ok(());
    }
    let start = points.to_vec();
    let mut trial = start.clone();
    let mut nodes = ad_domain::kernel::contour::Nodes::new(start.len());
    let stencils = stencil(&start, 0.026, &mut nodes, stop)?;
    let mut seam = Vec::new();
    Pressure {
        body: skin.query_index(),
        corners: &body.corners,
        mesh,
        start: &start,
        load: Load::Patch {
            rows: &stencils,
            cells: nodes.len(),
            final_stage: stage == Stage::Final,
        },
        stop,
    }
    .solve(
        &mut trial,
        points,
        hits,
        |query| {
            let next = match query {
                Scan::Trial(p) => p,
                Scan::Repair(p) => {
                    if seam.is_empty() {
                        seam = seam_parents(&start, stop)?;
                    }
                    share_pressure(mesh, &seam, &start, p, stop)?;
                    p
                }
            };
            scan(next, stop).map_err(author::failure)
        },
        sweep_error,
    )?;
    Ok(())
}

// Bound the change of displacement along two orthogonal directions in
// the original face. Edge lengths alone miss a bevel flipping across
// its long edge. Spread the excess over the three points in proportion
// to their contribution to the altitude, leaving translations unchanged.
fn share_pressure(
    mesh: &Mesh,
    seam: &[usize],
    base: &[DVec3],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    strain::sweep(
        seam,
        trial,
        &[],
        0,
        Some(Protection::Pressure(base, &mesh.faces)),
        stop,
    )
    .map_err(sweep_error)
}
