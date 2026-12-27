//! A continuous skirt in a multi-piece outfit may be skinned to two
//! different shins on adjacent vertices. Keep the sampled knee, ankle
//! and twist weights, but share their load across the sewn centre.
use super::{AtomicBool, Mesh, Profile, Result, arms};
use ad_domain::kernel::pattern::hem;
use ad_motion::Transfer;

pub(crate) fn balance_hem(
    profile: &Profile,
    mesh: &Mesh,
    tx: &mut Transfer,
    limit: usize,
    stop: &AtomicBool,
) -> Result<()> {
    hem::balance(
        &profile.rig,
        &profile.body.positions,
        mesh,
        &mut tx.skin,
        &mut tx.loss,
        limit,
        stop,
    )
    .map_err(arms::pattern_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Skeleton, Skin};

    #[test]
    fn ineligible_hem_leaves_the_transfer_unchanged() {
        let mut skin = Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        };
        let mesh = Mesh {
            positions: vec![],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: skin.clone(),
        };
        let stopped = AtomicBool::new(true);
        let mut loss = vec![(0, 0.25)];
        hem::balance(
            &Skeleton(vec![]),
            &[],
            &mesh,
            &mut skin,
            &mut loss,
            4,
            &stopped,
        )
        .unwrap();
        assert_eq!(skin, mesh.skin);
        assert_eq!(loss, [(0, 0.25)]);
    }
}
