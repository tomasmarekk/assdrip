//! Reindex only new triangles and skin rows. The prefix is read-only and no output is published if the suffix is rejected.
use super::{Face, Layout, Mesh, invoke};
use crate::kernel::mask::Run;

blood_layout!(Layout: 24, 4);
blood_layout!(Run: 6, 2);

blood_api! {
    fn ad_combine_topology(
        faces: &[Face], source: &[Provenance], first: usize, generated: &mut [Provenance],
        words: &mut [u32], selection: &[OutfitCheck], fitted: &[Face],
    ) -> u32;
    fn ad_combine_layer(
        base: &Layout, item: &Layout, movement: &[u8], corners: usize,
        prefix: &[u32], offsets: &[u32], faces: &mut [Face], ends: &mut [u32],
        next: &mut Layout,
    ) -> u32 as CombineLayer;
    fn ad_combine_mask(
        spans: &mut [Run],
    ) -> u64;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Rig,
    Limit,
    Movement,
    Invalid,
}

fn dimensions(m: &Mesh) -> Result<Layout, Failure> {
    let count = |n: usize| u32::try_from(n).map_err(|_| Failure::Limit);
    Ok(Layout {
        vertices: count(m.positions.len())?,
        faces: count(m.faces.len())?,
        sets: m.uv_sets,
        slots: m.slots,
        bones: m.skin.bones,
        influences: count(m.skin.influences.len())?,
    })
}

fn reserve<T>(rows: &mut Vec<T>, suffix: &[T]) -> Result<(), Failure> {
    rows.try_reserve(suffix.len()).map_err(|_| Failure::Limit)
}

/// Return whether this layer contributes a painted fabric map.
pub fn append(mesh: &mut Mesh, src: &Mesh, movement: &[u8]) -> Result<bool, Failure> {
    let base = dimensions(mesh)?;
    let item = dimensions(src)?;
    let mut next = Layout::default();
    let offsets = &mut mesh.skin.offsets;
    let start = mesh.faces.len();
    let boundary = offsets.len();
    let mut layer = |prefix: &[u32], faces: &mut [Face], ends: &mut [u32]| {
        CombineLayer {
            base: &base,
            item: &item,
            movement,
            corners: src.corners.len(),
            prefix,
            offsets: &src.skin.offsets,
            faces,
            ends,
            next: &mut next,
        }
        .invoke()
    };
    let admission = layer(offsets, &mut [], &mut []);
    match admission {
        Some(1) if item.faces == 0 && item.vertices == 0 => (),
        Some(5 | 6) if movement.is_empty() || movement.len() == src.positions.len() => {
            let ends = src.skin.offsets.get(1..).ok_or(Failure::Invalid)?;
            // Complete all fallible growth before modifying any lengths.
            reserve(&mut mesh.positions, &src.positions)?;
            reserve(&mut mesh.corners, &src.corners)?;
            reserve(&mut mesh.skin.influences, &src.skin.influences)?;
            reserve(&mut mesh.faces, &src.faces)?;
            reserve(offsets, ends)?;
            mesh.faces.extend_from_slice(&src.faces);
            offsets.extend_from_slice(ends);
            let (prefix, ends) = offsets.split_at_mut(boundary);
            if layer(prefix, &mut mesh.faces[start..], ends) != Some(1) {
                mesh.faces.truncate(start);
                offsets.truncate(boundary);
                return Err(Failure::Invalid);
            }
        }
        Some(2) => return Err(Failure::Rig),
        Some(3) => return Err(Failure::Limit),
        Some(4) => return Err(Failure::Movement),
        _ => return Err(Failure::Invalid),
    }
    mesh.positions.extend_from_slice(&src.positions);
    mesh.corners.extend_from_slice(&src.corners);
    mesh.skin.influences.extend_from_slice(&src.skin.influences);
    mesh.uv_sets = next.sets;
    mesh.slots = next.slots;
    Ok(admission == Some(6))
}

pub fn mask(mut spans: Vec<Run>) -> Option<Vec<Run>> {
    if !spans.is_empty() {
        let written = ad_combine_mask(&mut spans)?.checked_sub(1)? as usize;
        if written > spans.len() {
            return None;
        }
        spans.truncate(written);
    }
    Some(spans)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Provenance {
    pub polygon: u32,
    pub corners: [u32; 3],
}

blood_layout!(Provenance: 16, 4, corners: 4);

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Fit(u32) { Full => 1, Editing => 2, Unfitted => 3, Reduce => 4 }
}

#[repr(C)]
pub struct OutfitCheck {
    pub pending: bool,
    pub profile: bool,
    pub detail: u8,
    pub solved: bool,
    pub slots: u32,
    pub materials: usize,
}

blood_layout!(OutfitCheck: 16, 8, profile: 1, detail: 2, solved: 3, slots: 4, materials: 8);

impl OutfitCheck {
    pub fn fit(self, source: &[Face], fitted: &[Face]) -> Option<Fit> {
        let choice = ad_combine_topology(source, &[], 0, &mut [], &mut [], &[self], fitted)?;
        Fit::decode(choice)
    }
}

/// Use an empty source for combined layers. Only the primary outfit needs
/// to retain its new provenance. Additional sizes consume the same bytes.
pub fn topology<'a>(
    faces: &[Face],
    source: &[Provenance],
    first: usize,
    generated: &mut [Provenance],
    words: &'a mut [u32],
) -> Option<&'a [u8]> {
    // All buffers are disjoint. mesh_io verifies the little-endian word view.
    (ad_combine_topology(faces, source, first, generated, words, &[], &[]) == Some(1))
        .then(|| super::bytes(words))
}

#[test]
fn only_painted_layers_contribute_a_map_and_rejections_preserve_the_prefix() {
    use crate::{BoneId, Corner, Influence, Skin, VertexId};
    use glam::{DVec3, Vec2, Vec3};
    let mut dst = Mesh {
        positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
        faces: vec![Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }],
        corners: vec![
            Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.,
                uv: [Vec2::ZERO; 4],
            };
            3
        ],
        slots: 1,
        uv_sets: 1,
        skin: Skin {
            bones: 1,
            offsets: vec![0, 1, 2, 3],
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.
                };
                3
            ],
        },
    };
    let mut item = dst.clone();
    assert_eq!(append(&mut dst, &item, &[]), Ok(false));
    assert_eq!(append(&mut dst, &item, &[0; 3]), Ok(false));
    assert_eq!(append(&mut dst, &item, &[0, 0, 1]), Ok(true));
    assert_eq!(dst.faces[3].vertices, [9, 10, 11].map(VertexId));
    assert_eq!(&dst.skin.offsets[9..], &[9, 10, 11, 12]);
    let snapshot = dst.clone();
    item.faces[0].slot = 1;
    assert_eq!(append(&mut dst, &item, &[0, 0, 255]), Err(Failure::Invalid));
    assert_eq!(dst, snapshot);
    assert_eq!(append(&mut dst, &item, &[1]), Err(Failure::Movement));
    item.slots = 32;
    assert_eq!(append(&mut dst, &item, &[1]), Err(Failure::Limit));
    item.skin.bones = 2;
    assert_eq!(append(&mut dst, &item, &[1]), Err(Failure::Rig));
    assert_eq!(dst, snapshot);
}

#[test]
fn outfit_rechecks_every_row_before_reducing_and_preserves_error_priority() {
    use crate::{Skin, VertexId};
    let mut fitted = Mesh {
        positions: vec![],
        faces: (0..2051u32)
            .map(|v| Face {
                vertices: [v, !v, u32::MAX].map(VertexId),
                slot: v,
            })
            .collect(),
        corners: vec![],
        slots: 31,
        uv_sets: 1,
        skin: Skin {
            bones: 20,
            offsets: vec![],
            influences: vec![],
        },
    };
    let source = fitted.clone();
    let fit = |source: &Mesh, fitted: Option<&Mesh>, materials, pending, profile, detail| {
        OutfitCheck {
            pending,
            profile,
            detail,
            materials,
            solved: fitted.is_some(),
            slots: fitted.map_or(0, |m| m.slots),
        }
        .fit(&source.faces, fitted.map_or(&[][..], |m| &m.faces))
    };
    assert_eq!(fit(&source, None, 0, true, false, 0), Some(Fit::Editing));
    assert_eq!(fit(&source, None, 0, false, false, 0), Some(Fit::Unfitted));
    for percent in [0, 1, 99, 100, 101, 255] {
        let expected = if percent < 100 {
            Fit::Reduce
        } else {
            Fit::Full
        };
        assert_eq!(
            fit(&source, Some(&fitted), 31, false, true, percent),
            Some(expected)
        );
    }
    assert_eq!(fit(&source, Some(&fitted), 31, false, false, 99), None);
    assert_eq!(
        fit(&source, Some(&fitted), usize::MAX, false, true, 99),
        None
    );
    for i in [0, 1023, 1024, 2050] {
        for j in 0..3 {
            fitted.faces[i].vertices[j].0 ^= 1;
            assert_eq!(fit(&source, Some(&fitted), 31, false, true, 99), None);
            fitted.faces[i].vertices[j].0 ^= 1;
        }
        fitted.faces[i].slot ^= 1;
        assert_eq!(fit(&source, Some(&fitted), 31, false, true, 100), None);
        fitted.faces[i].slot ^= 1;
    }
    fitted.faces.pop();
    assert_eq!(fit(&source, Some(&fitted), 31, false, true, 99), None);
}
