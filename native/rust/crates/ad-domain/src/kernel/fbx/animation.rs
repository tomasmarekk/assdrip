//! FBX takes and skinned garments share a name and parent correspondence.
//! Only animation uses scene indices distinct from the palette indices.
use super::invoke;
use crate::{
    Bone, Influence, Skeleton, Skin,
    kernel::{matrix_scalars, matrix_scalars_mut},
};
use glam::DMat4;
use std::collections::HashMap;

#[repr(C)]
struct FbxSourceBone {
    node: usize,
    parent: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct FbxTake {
    begin: f64,
    end: f64,
    rate: f64,
    pub frames: usize,
    pub numerator: u32,
    pub denominator: u32,
}

blood_layout!(FbxSourceBone: 16, 8, parent: 8);
blood_layout!(FbxTake: 40, 8, frames: 24, numerator: 32);

blood_api! {
    fn ad_fbx_correspondence(
        source: &[FbxSourceBone], names: &[usize], parents: &mut [usize], take: &mut [FbxTake],
        matrices: &[f64], offsets: &[u32], skin: &mut [Influence],
    ) -> u32;
    fn ad_fbx_components(basis: &[f64], inverse: &[f64], matrices: &mut [f64]) -> u32;
}

// Borrow case-sensitive UTF-8 keys for the duration of a single lookup.
// Only the two validated skeletons cross the boundary, never parser nodes.
fn correspondence(
    source: &Skeleton,
    rig: &Skeleton,
    nodes: impl Iterator<Item = usize>,
    take: &mut [FbxTake],
    skin: Option<&mut Skin>,
) -> (Option<u32>, Vec<usize>) {
    let count = source.0.len();
    let parent = |b: &Bone| b.parent.map_or(usize::MAX, |p| p.0 as usize);
    let mut names = HashMap::with_capacity(count);
    let mut links = Vec::with_capacity(count);
    for (i, (bone, node)) in source.0.iter().zip(nodes).enumerate() {
        names.insert(bone.name.as_str(), i);
        links.push(FbxSourceBone {
            node,
            parent: parent(bone),
        });
    }
    let mut parents: Vec<_> = rig.0.iter().map(parent).collect();
    let ids: Vec<_> = rig
        .0
        .iter()
        .map(|b| names.get(b.name.as_str()).copied().unwrap_or(usize::MAX))
        .collect();
    drop(names);
    let mut bind = Vec::new();
    let (offsets, weights) = if let Some(skin) = skin {
        if bind.try_reserve_exact(count + rig.0.len()).is_err() {
            return (None, parents);
        }
        bind.extend(source.0.iter().chain(&rig.0).map(|b| b.bind));
        (skin.offsets.as_slice(), skin.influences.as_mut_slice())
    } else {
        Default::default()
    };
    let status = ad_fbx_correspondence(
        &links,
        &ids,
        &mut parents,
        take,
        matrix_scalars(&bind),
        offsets,
        weights,
    );
    (status, parents)
}

/// Only a successful match may replace the static import. A trap or an
/// invalid row is an error, distinct from an incompatible reference pose.
pub fn rebind(
    skin: &mut Skin,
    garment: &Skeleton,
    profile: &Skeleton,
) -> Result<bool, &'static str> {
    match correspondence(profile, garment, 0.., &mut [], Some(skin)).0 {
        Some(1) => {
            skin.bones = profile.0.len() as u32;
            Ok(true)
        }
        Some(2) => Ok(false),
        _ => Err("Invalid garment reference weights."),
    }
}

pub fn plan(
    source: &Skeleton,
    rig: &Skeleton,
    nodes: impl Iterator<Item = usize>,
    begin: f64,
    end: f64,
    rate: f64,
) -> Result<(FbxTake, Vec<usize>), String> {
    const INVALID: &str = "Use a single sequence on the reference skeleton.";
    const LIMIT: &str = "Clip exceeds the preview limit.";
    let count = source.0.len();
    if !(1..=10_000).contains(&count) || count != rig.0.len() {
        return Err(INVALID.into());
    }
    let mut take = FbxTake {
        begin,
        end,
        rate,
        ..Default::default()
    };
    let (status, ids) = correspondence(source, rig, nodes, std::slice::from_mut(&mut take), None);
    match status {
        Some(1) if (1..=36_000).contains(&take.frames) && take.frames * count <= 8_000_000 => {
            Ok((take, ids))
        }
        Some(2) => Err("The animation hierarchy differs from the reference.".into()),
        Some(3) => Err("Invalid animation timing.".into()),
        Some(4) => Err(LIMIT.into()),
        Some(code) if (5..5 + count as u32).contains(&code) => Err(format!(
            "Missing bone {} in the sequence.",
            rig.0[code as usize - 5].name
        )),
        _ => Err(INVALID.into()),
    }
}

pub fn components(basis: DMat4, matrices: &mut [DMat4]) -> Result<(), &'static str> {
    match ad_fbx_components(
        basis.as_ref(),
        basis.inverse().as_ref(),
        matrix_scalars_mut(matrices),
    ) {
        Some(1) => Ok(()),
        _ => Err("Could not convert reference bone transforms."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BoneId;
    use glam::DVec4;

    fn skeleton(count: usize) -> Skeleton {
        Skeleton(
            (0..count)
                .map(|i| Bone {
                    name: format!("Příčka{i}"),
                    parent: (i > 0).then_some(BoneId(0)),
                    bind: DMat4::IDENTITY,
                    inverse_bind: DMat4::IDENTITY,
                })
                .collect(),
        )
    }

    #[test]
    fn only_weighted_bones_require_their_own_bind_and_exact_parent_name() {
        let garment = skeleton(4);
        let mut profile = skeleton(3);
        profile.0.swap(1, 2);
        profile.0[0].bind.w_axis.x = 2.;
        profile.0[1].bind.w_axis.z = 1e-4;
        let influence = |bone, weight| Influence {
            bone: BoneId(bone),
            weight,
        };
        let original = Skin {
            bones: 4,
            offsets: vec![0, 2, 3],
            influences: vec![influence(1, 0.25), influence(2, 0.75), influence(2, 1.)],
        };
        let mut skin = original.clone();
        let other = &mut profile.0[1];
        other.bind.w_axis.z = 1e-4f64.next_up();
        assert_eq!(rebind(&mut skin, &garment, &profile), Ok(false));
        profile.0[1].bind.w_axis.z = 1e-4;
        profile.0[0].name = "příčka0".into();
        assert_eq!(rebind(&mut skin, &garment, &profile), Ok(false));
        assert_eq!(skin, original);
        profile.0[0].name = garment.0[0].name.clone();
        assert_eq!(rebind(&mut skin, &garment, &profile), Ok(true));
        assert_eq!(skin.bones, 3);
        assert_eq!(skin.offsets, original.offsets);
        assert_eq!(
            skin.influences,
            [influence(1, 0.75), influence(2, 0.25), influence(1, 1.)]
        );
        for bad in [vec![0, 2, 2], vec![0, 3, 2], vec![], vec![0, 4, 3]] {
            let mut input = Skin {
                offsets: bad,
                ..original.clone()
            };
            assert!(rebind(&mut input, &garment, &profile).is_err());
            assert_eq!(input.influences, original.influences);
            assert_eq!(input.bones, 4);
        }
    }

    #[test]
    fn exact_names_and_parent_links_precede_timing() {
        let source = skeleton(3);
        let mut rig = source.clone();
        let run = |rig: &Skeleton| {
            plan(&source, rig, [2, 5, 6].into_iter(), 0., 1., f64::NAN)
                .err()
                .unwrap()
        };
        rig.0[1].parent = Some(BoneId(u32::MAX));
        rig.0[2].name = "příčka2".into();
        assert_eq!(
            run(&rig),
            "The animation hierarchy differs from the reference."
        );
        rig.0[1].parent = Some(BoneId(0));
        assert_eq!(run(&rig), "Missing bone příčka2 in the sequence.");
        assert_eq!(run(&source), "Invalid animation timing.");
    }

    #[test]
    fn frame_rounding_and_both_limits_apply_before_sample_allocation() {
        let small = skeleton(1);
        let large = skeleton(10_000);
        let run = |s: &Skeleton, end, rate| {
            plan(s, s, 0..s.0.len(), 0., end, rate)
                .map(|(p, _)| (p.frames, p.numerator, p.denominator))
        };
        let limit = Err("Clip exceeds the preview limit.".to_string());
        assert_eq!(run(&small, 35_999.5f64.next_down(), 1.), Ok((36_000, 1, 1)));
        assert_eq!(run(&small, 35_999.5, 1.), limit);
        assert_eq!(run(&large, 799., 1.), Ok((800, 1, 1)));
        assert_eq!(run(&large, 800., 1.), limit);
        assert_eq!(run(&small, 1., 240.), Ok((241, 240, 1)));
        assert_eq!(run(&small, 1., 24_000. / 1001.), Ok((25, 24_000, 1001)));
        assert_eq!(run(&small, 1., 24.375), Ok((25, 24_375, 1000)));
        assert_eq!(
            run(&small, 1., 240f64.next_up()).unwrap_err(),
            "Invalid animation timing."
        );
    }

    #[test]
    fn reference_pages_match_both_glam_products_bit_for_bit() {
        let basis = DMat4::from_cols(DVec4::X * 0.01, -DVec4::Z * 0.01, DVec4::Y * 0.01, DVec4::W);
        let mut state = 0xff81e2u64;
        let mut page = vec![DMat4::IDENTITY, DMat4::ZERO];
        for i in 0..16_384 {
            let mut m = std::array::from_fn(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                (state as i64 as f64) * 1.0e-17
            });
            m[3] = 0.;
            m[7] = 0.;
            m[11] = 0.;
            m[15] = 1.;
            m[i % 16] = if i % 3 == 0 { -0. } else { f64::from_bits(1) };
            page.push(DMat4::from_cols_array(&m));
        }
        let original = page.clone();
        components(basis, &mut page).unwrap();
        for (m, actual) in original.into_iter().zip(page) {
            let expected = basis * m * basis.inverse();
            assert_eq!(
                actual.to_cols_array().map(f64::to_bits),
                expected.to_cols_array().map(f64::to_bits)
            );
        }
    }
}
