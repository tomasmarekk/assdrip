//! Some artists export both gloves centred on the same origin. A cutting
//! plane would pass through fingers on both hands. Use explicit part names
//! only when they describe two complete, independently movable meshes.
use super::*;
use ad_import::{Draft, Part};

fn side(name: &str) -> Option<bool> {
    let tokens = name.split(|c: char| !c.is_ascii_alphanumeric());
    let has = |word| tokens.clone().any(|token| token.eq_ignore_ascii_case(word));
    let left = has("left");
    ((has("glove") || has("gloves")) && left != has("right")).then_some(left)
}

pub(in crate::studio::accessory) fn named_pair(mesh: &Mesh, parts: &[Part]) -> Option<Vec<bool>> {
    if let [part] = parts
        && side(&part.name).is_none()
        && part.faces == (0..mesh.faces.len())
    {
        return islands::split(mesh);
    }
    if parts.len() < 2 {
        return None;
    }
    let mut ends = 0;
    let mut count = [0; 2];
    for part in parts {
        let hand = side(&part.name)?;
        if part.faces.start != ends || part.faces.is_empty() {
            return None;
        }
        ends = part.faces.end;
        count[usize::from(hand)] += part.faces.len();
    }
    if ends != mesh.faces.len() || count[0].min(count[1]) * 3 < ends {
        return None;
    }
    let mut labels = vec![None; mesh.positions.len()];
    let mut lo = [DVec3::INFINITY; 2];
    let mut hi = [DVec3::NEG_INFINITY; 2];
    for part in parts {
        let left = side(&part.name)?;
        let k = usize::from(left);
        for face in &mesh.faces[part.faces.clone()] {
            for id in face.vertices {
                let i = id.0 as usize;
                if labels[i].replace(left).is_some_and(|old| old != left) {
                    return None;
                }
                lo[k] = lo[k].min(mesh.positions[i]);
                hi[k] = hi[k].max(mesh.positions[i]);
            }
        }
    }
    // Independent nodes can use different units. Compare proportions
    // after normalization, while leaving any user-selected size intact.
    let [a, b] = [0, 1].map(|i| {
        let mut size = (hi[i] - lo[i]).to_array();
        size.sort_by(f64::total_cmp);
        DVec3::from_array(size) / size[2]
    });
    if a.min(b).x < 0.13 || a.distance(b) > 0.23 {
        return None;
    }
    labels.into_iter().collect()
}

// Use exactly the same partition for preview, seating, skinning and the
// rigid fallback. A single-hand selection always takes precedence.
pub(in crate::studio::accessory) fn sides(draft: &Draft, kind: Kind) -> Result<Option<Vec<bool>>> {
    Ok(match kind {
        Kind::GloveLeft | Kind::GloveRight => {
            Some(vec![kind == Kind::GloveLeft; draft.mesh.positions.len()])
        }
        Kind::Gloves => Some(match named_pair(&draft.mesh, &draft.parts) {
            Some(left) => left,
            None => pair_sides(&draft.mesh, true)?,
        }),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn overlapping_gloves_use_complete_source_parts_without_splitting_seams() -> Result<()> {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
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
        assert!(named_pair(&draft.mesh, &draft.parts).is_none());
        draft.mesh.faces[1].vertices[0] = VertexId(4);
        for ambiguous in ["Glove Left Right", "bright_glove", "Left shoe", "buckle"] {
            draft.parts[0].name = ambiguous.to_owned();
            assert!(named_pair(&draft.mesh, &draft.parts).is_none());
        }
        Ok(())
    }
}
