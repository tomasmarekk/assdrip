//! Identify the exact changes before offering a static working copy.
use super::*;
use gltf::mesh::Mode;

// Match ad_geometry's squared cross-product threshold on imported points
// in metres, including nested scene transforms and rounding at translation.
pub(super) const MIN_AREA_SQUARED: f64 = 1e-28;

impl Plan {
    // Keep an instanced mesh shared unless its nodes actually need different
    // faces removed. Split only in the working copy, retaining node hierarchy.
    pub(super) fn variants(
        &self,
        asset: &codec::Asset,
        scene: &mut Value,
        stop: &AtomicBool,
    ) -> Result<Vec<(usize, usize, DMat4)>> {
        let mut variants = Vec::new();
        for mesh in asset.doc.meshes() {
            let id = mesh.index();
            let Some(nodes) = self.instances.get(&id) else {
                scene["meshes"][id]["primitives"] = json!([]);
                continue;
            };
            if nodes.len() == 1 {
                variants.push((id, id, nodes[0].1));
                continue;
            }
            let mut masks = vec![Vec::new(); nodes.len()];
            for p in mesh.primitives() {
                active(stop)?;
                let (n, faces) = counts(&p)?;
                if faces == 0 {
                    continue;
                }
                let positions = vectors::<3>(
                    p.get(&Semantic::Positions).unwrap(),
                    &asset.buffers,
                    asset.quantized,
                    false,
                )?;
                let ids = triangles(&p, &asset.buffers, n)?;
                for (mask, &(_, world)) in masks.iter_mut().zip(nodes) {
                    for (i, tri) in ids.chunks_exact(3).enumerate() {
                        if area_squared(&positions, tri, world) < MIN_AREA_SQUARED {
                            mask.push((p.index(), i));
                        }
                    }
                }
            }
            let mut shared = BTreeMap::new();
            for (mask, &(node, world)) in masks.into_iter().zip(nodes) {
                let first = shared.is_empty();
                let slot = shared.entry(mask).or_insert_with(|| {
                    let slot = if first {
                        id
                    } else {
                        let meshes = scene["meshes"].as_array_mut().unwrap();
                        meshes.push(meshes[id].clone());
                        meshes.len() - 1
                    };
                    variants.push((id, slot, world));
                    slot
                });
                scene["nodes"][node]["mesh"] = json!(*slot);
            }
        }
        Ok(variants)
    }

    pub(super) fn changes(&self, asset: &codec::Asset, stop: &AtomicBool) -> Result<Vec<String>> {
        let doc = &asset.doc;
        let mut zero = 0;
        let mut tiny = 0;
        let mut colors = 0;
        let mut uv = false;
        let mut lines = false;
        let mut strips = false;
        let mut rigged = doc.skins().len() > 0 || doc.animations().len() > 0;
        for mesh in doc
            .meshes()
            .filter(|m| self.instances.contains_key(&m.index()))
        {
            for p in mesh.primitives() {
                active(stop)?;
                let (n, faces) = counts(&p)?;
                if faces == 0 {
                    lines = true;
                    continue;
                }
                strips |= p.mode() != Mode::Triangles;
                rigged |= p.morph_targets().next().is_some();
                for (semantic, a) in p.attributes() {
                    checked(a.count() == n, "Attribute count mismatch")?;
                    match semantic {
                        Semantic::Colors(_) => colors += 1,
                        Semantic::TexCoords(4..) => uv = true,
                        Semantic::Joints(_) | Semantic::Weights(_) => rigged = true,
                        _ => (),
                    }
                }
                let positions = vectors::<3>(
                    p.get(&Semantic::Positions).unwrap(),
                    &asset.buffers,
                    asset.quantized,
                    false,
                )?;
                let ids = triangles(&p, &asset.buffers, n)?;
                for &(_, world) in &self.instances[&mesh.index()] {
                    for tri in ids.chunks_exact(3) {
                        let squared = area_squared(&positions, tri, world);
                        if squared == 0. {
                            zero += 1;
                        } else if squared < MIN_AREA_SQUARED {
                            tiny += 1;
                        }
                    }
                }
            }
        }
        checked(
            zero + tiny < self.faces,
            "No triangles large enough for fitting.",
        )?;
        let mut changes = Vec::new();
        if self.recover {
            changes.push(
                "The scene is empty. Load unreferenced meshes in their local coordinates.".into(),
            );
        }
        if zero > 0 {
            changes.push(format!(
                "Remove {zero} zero-area triangles and unused points."
            ));
        }
        if tiny > 0 {
            let noun = if tiny == 1 { "triangle" } else { "triangles" };
            changes.push(format!(
                "Remove {tiny} near-zero-area {noun} below the fitting tolerance after scene transforms, and any unused points."
            ));
        }
        if lines {
            changes.push("Skip line and point primitives.".into());
        }
        if strips {
            changes.push("Convert triangle fans and strips to triangles.".into());
        }
        if uv {
            changes.push("Keep UV0 through UV3 and omit higher UV sets.".into());
        }
        if colors > 0 {
            changes.push(format!(
                "Omit {colors} vertex color sets. The appearance may change."
            ));
        }
        if rigged {
            changes.push("Use the static base mesh without skin weights, morphs or animation. Check the pose before fitting.".into());
        }
        Ok(changes)
    }
}

pub(super) fn counts(p: &gltf::Primitive<'_>) -> Result<(usize, usize)> {
    let n = p
        .get(&Semantic::Positions)
        .ok_or_else(|| bad("Missing positions"))?
        .count();
    let count = p.indices().map_or(n, |a| a.count());
    let faces = match p.mode() {
        Mode::Triangles => {
            checked(
                count >= 3 && count.is_multiple_of(3),
                "Invalid triangle count",
            )?;
            count / 3
        }
        Mode::TriangleStrip | Mode::TriangleFan => {
            checked(count >= 3, "Incomplete triangle strip or fan")?;
            count - 2
        }
        _ => return Ok((0, 0)),
    };
    Ok((n, faces))
}

pub(super) fn triangles(
    p: &gltf::Primitive<'_>,
    buffers: &[Arc<[u8]>],
    n: usize,
) -> Result<Vec<u32>> {
    let (_, faces) = counts(p)?;
    checked(faces > 0 && faces <= DECODE_LIMIT, "Invalid triangle count")?;
    let ids = read_indices(p, buffers, n)?;
    if p.mode() == Mode::Triangles {
        return Ok(ids);
    }
    let mut list = Vec::with_capacity(faces * 3);
    for (i, tri) in ids.windows(3).enumerate() {
        list.extend(if p.mode() == Mode::TriangleFan {
            [ids[0], tri[1], tri[2]]
        } else if i.is_multiple_of(2) {
            [tri[0], tri[1], tri[2]]
        } else {
            [tri[1], tri[0], tri[2]]
        });
    }
    Ok(list)
}

pub(super) fn area_squared(positions: &[[f32; 3]], ids: &[u32], world: DMat4) -> f64 {
    let point =
        |i: usize| world.transform_point3(Vec3::from_array(positions[ids[i] as usize]).as_dvec3());
    let a = point(0);
    (point(1) - a).cross(point(2) - a).length_squared()
}

pub(super) fn remove_degenerate(ids: &mut Vec<u32>, positions: &[[f32; 3]], world: DMat4) {
    let mut end = 0;
    for i in (0..ids.len()).step_by(3) {
        if area_squared(positions, &ids[i..i + 3], world) >= MIN_AREA_SQUARED {
            if i != end {
                ids.copy_within(i..i + 3, end);
            }
            end += 3;
        }
    }
    ids.truncate(end);
}
