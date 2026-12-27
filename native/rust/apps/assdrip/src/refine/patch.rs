//! Search only the one-ring of actual cuts. Minimise crossings even when
//! both endpoints of a long edge lie outside the body. The subset of poses
//! here guides the search, never acceptance.
use super::*;
use ad_domain::kernel::{
    GeometryError,
    refine::patch::{Atlas, Plan},
};
use ad_geometry::Surface;

mod weights;
pub(super) use weights::rebalance;

fn patch_error(error: GeometryError) -> Error {
    match error {
        GeometryError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        GeometryError::Invalid => kernel_error(),
    }
}

struct Neighborhood {
    plan: Plan,
    atlas: Atlas,
}

fn collect(
    ctx: &Context<'_>,
    mesh: &Mesh,
    contacts: &[u16],
    worst: Option<usize>,
    bind: &[DVec3],
) -> Result<Option<Neighborhood>> {
    let stop = ctx.stop;
    let Some(plan) = Plan::build(
        &mesh.faces,
        &ctx.fixed,
        contacts,
        ctx.clip.samples.frames(),
        worst,
    )
    .ok_or_else(kernel_error)?
    else {
        return Ok(None);
    };
    let body = &ctx.profile.body;
    let rig = &ctx.profile.rig;
    let mut skin = Surface::build(body, stop).map_err(author::failure)?;
    let mut cloth = Surface::build(mesh, stop).map_err(author::failure)?;
    let mut atlas = Atlas::default();
    atlas
        .points
        .try_reserve_exact(plan.frames.len() * mesh.positions.len())
        .map_err(|_| kernel_error())?;
    for &frame in &plan.frames {
        ad_geometry::check(stop).map_err(author::failure)?;
        let pose = ctx
            .clip
            .samples
            .frame(frame)
            .ok_or_else(|| error("Missing pose"))?;
        let (palette, [target, points]) = body
            .sample_frame(rig, pose, Some(mesh))
            .ok_or_else(|| error("Invalid pose or weights"))?;
        skin.set_pose(target, stop).map_err(author::failure)?;
        cloth.set_pose(points, stop).map_err(author::failure)?;
        let gathered = atlas.frame(
            (&mesh.skin, bind),
            &palette,
            &plan,
            skin.query_index(),
            cloth.query_index(),
            || stop.load(std::sync::atomic::Ordering::Relaxed),
        );
        ad_geometry::check(stop).map_err(author::failure)?;
        if !gathered.ok_or_else(kernel_error)? {
            return Ok(None);
        }
    }

    Ok(Some(Neighborhood { plan, atlas }))
}

pub(super) fn search(
    ctx: &Context<'_>,
    mesh: &Mesh,
    reference: &Surface<'_>,
    contacts: &[u16],
    offsets: &[DVec3],
) -> Result<Vec<DVec3>> {
    let stop = ctx.stop;
    let mut trial = mesh.positions.clone();
    let Some(mut local) = collect(ctx, mesh, contacts, None, &[])? else {
        return Ok(trial);
    };
    local
        .atlas
        .search(
            &local.plan,
            &reference.query_index(),
            ctx.gap,
            (&mesh.positions, offsets),
            &mut trial,
            stop,
        )
        .map_err(patch_error)?;
    Ok(trial)
}

// Shape preservation, replay and the trim budget are tested in the
// Blood refine_patch and refine_plan modules. Test-Refine compares both
// the accepted mesh and the rejected proposals with the original editor.
