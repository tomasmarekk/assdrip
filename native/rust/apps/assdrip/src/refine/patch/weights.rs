//! Transfer a small amount of weight between two existing bones. Unlike
//! translating the bind point this can pull in opposite directions at
//! different times in a stride. Keep every bone and its original index.
use super::*;
pub(in crate::refine) fn rebalance(
    ctx: &Context<'_>,
    (initial, mesh): (&[ad_domain::Influence], &mut Mesh),
    contacts: &[u16],
    worst: Option<usize>,
) -> Result<usize> {
    let Some(mut local) = collect(ctx, mesh, contacts, worst, &mesh.positions)? else {
        return Err(error(
            "No editable patch within the local search budget. Try Reduce clipping first or freeze other regions.",
        ));
    };
    local
        .atlas
        .shift(&local.plan, ctx.gap, initial, &mut mesh.skin, ctx.stop)
        .map_err(patch_error)?;
    // The full scan has validated every original row. Only incident
    // faces can change during an exchange. Replay them in every pose.
    drop(local.atlas);
    let kept = local
        .plan
        .replay(mesh, initial, &ctx.clip.samples, &ctx.profile.rig, ctx.stop);
    ad_geometry::check(ctx.stop).map_err(author::failure)?;
    kept.ok_or_else(kernel_error)
}
