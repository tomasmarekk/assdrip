//! Skinning at the armhole. Keep the two filtered BVHs alive for the first
//! pass only. Every pass owns a new lattice and writes private transfer rows.
mod armhole;

use super::Sparse;
use ad_domain::Mesh;
use ad_domain::kernel::joints::SleeveGrid;
use ad_domain::kernel::joints::sleeves::{BATCH, Field, Grids, Pass};
use ad_geometry::{Failure, Result, Surface, check};
use std::sync::atomic::AtomicBool;

pub(super) fn blend(
    surface: &Surface<'_>,
    (body, grids): (&Mesh, Grids),
    garment: &Mesh,
    origins: &[u8],
    groups: &[u32],
    rows: &mut Sparse,
    stop: &AtomicBool,
) -> Result<()> {
    let Some(plan) = grids.prepare(body, &garment.positions, stop)? else {
        return Ok(());
    };
    if rows.len() != garment.positions.len() || origins.len() != rows.len() {
        return Err(Failure::InvalidInput);
    }
    let mut run = |grid: SleeveGrid, pass: Pass<'_>| -> Result<()> {
        let mut field = Field::new(body, surface.query_index(), grid);
        for (i, points) in garment.positions.chunks(BATCH).enumerate() {
            check(stop)?;
            let start = i * BATCH;
            let flags = &origins[start..start + points.len()];
            if !field.blend(&pass, points, plan.range, flags, rows, start) {
                return Err(Failure::InvalidInput);
            }
        }
        Ok(())
    };
    {
        let region = |face: &ad_domain::Face, side: u8| {
            face.vertices
                .iter()
                .all(|v| plan.labels.get(v.0 as usize) == Some(&side))
        };
        let sleeve = Surface::filtered(body, stop, |f| region(f, 1))?;
        let trunk = Surface::filtered(body, stop, |f| region(f, 0))?;
        run(
            plan.fields[0],
            Pass::Body(sleeve.query_index(), trunk.query_index()),
        )?;
    }
    drop(plan.labels);
    if plan.passes >= 2 {
        run(plan.fields[1], Pass::Crease)?;
    }
    if plan.passes >= 3 {
        run(plan.fields[2], Pass::Loose(plan.covered))?;
    }
    if plan.relax {
        armhole::relax(
            garment,
            groups,
            rows,
            &plan.arm,
            plan.fields[0].center,
            plan.fields[0].span,
            stop,
        )?;
    }
    Ok(())
}
