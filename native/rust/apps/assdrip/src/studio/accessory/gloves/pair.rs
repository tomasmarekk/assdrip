//! Some artists export both gloves centred on the same origin. A cutting
//! plane would pass through fingers on both hands. Use explicit part names
//! only when they describe two complete, independently movable meshes.
use super::*;
use ad_domain::kernel::footwear::Partition;
use ad_import::Draft;

// Use exactly the same partition for preview, seating, skinning and the
// rigid fallback. A single-hand selection always takes precedence.
pub(in crate::studio::accessory) fn hand_mask(
    draft: &Draft,
    plan: &Plan,
) -> Result<Option<Vec<bool>>> {
    Ok(match plan.hands {
        Plan::LEFT_HAND | Plan::RIGHT_HAND => Some(vec![
            plan.hands == Plan::LEFT_HAND;
            draft.mesh.positions.len()
        ]),
        Plan::BOTH_HANDS => Some(super::super::pair::assign(draft, Partition::Gloves)?),
        _ => None,
    })
}

#[cfg(test)]
pub(super) fn sides(draft: &Draft, kind: Kind) -> Result<Option<Vec<bool>>> {
    let plan = Plan {
        kind: kind as u8,
        ..Default::default()
    }
    .measure(&[], DVec3::ZERO, DVec3::ZERO)
    .map_err(placement_error)?;
    hand_mask(draft, &plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};
    use ad_import::Part;

    #[test]
    fn overlapping_gloves_use_complete_source_parts_without_splitting_seams() -> Result<()> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut draft = ad_import::read(&fixture)?;
        draft.mesh.positions = [1., 0.01]
            .into_iter()
            .flat_map(|scale| {
                [DVec3::ZERO, DVec3::X, DVec3::Y * 1.6, DVec3::Z * 0.45].map(|p| p * scale)
            })
            .collect();
        draft.mesh.faces = [[0, 1, 2], [4, 5, 6], [1, 2, 3], [5, 6, 7]]
            .map(|v| Face {
                vertices: v.map(VertexId),
                slot: 0,
            })
            .into();
        draft.parts = ["Glove.Right", "GLOVE_LEFT", "Right-glove", "glove_left.02"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| Part {
                name: label.into(),
                faces: i..i + 1,
            })
            .collect();
        assert!(supports_pair(&draft));
        assert_eq!(
            sides(&draft, Kind::Gloves)?.unwrap(),
            [false, false, false, false, true, true, true, true]
        );
        assert_eq!(sides(&draft, Kind::GloveLeft)?.unwrap(), [true; 8]);
        assert_eq!(sides(&draft, Kind::GloveRight)?.unwrap(), [false; 8]);
        assert_eq!(sides(&draft, Kind::Pair)?, None);
        draft.mesh.faces[1].vertices[0] = VertexId(0);
        assert!(named_glove_sides(&draft).is_none());
        draft.mesh.faces[1].vertices[0] = VertexId(4);
        for ambiguous in ["Glove Left Right", "bright_glove", "Left shoe", "buckle"] {
            draft.parts[0].name = ambiguous.to_owned();
            assert!(named_glove_sides(&draft).is_none());
        }
        Ok(())
    }
}
