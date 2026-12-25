//! Identify the exact changes before offering a static working copy.
use super::*;
use gltf::mesh::Mode;

impl Plan {
    pub(super) fn changes(&self, asset: &codec::Asset, stop: &AtomicBool) -> Result<Vec<String>> {
        let doc = &asset.doc;
        let mut zero = 0;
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
                zero += ids
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|&tri| !surface(&positions, tri))
                    .count()
                    * self.instances[&mesh.index()].len();
            }
        }
        checked(zero < self.faces, "No triangles with nonzero area.")?;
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

fn surface(positions: &[[f32; 3]], ids: &[u32]) -> bool {
    let point = |i: usize| Vec3::from_array(positions[ids[i] as usize]).as_dvec3();
    (point(1) - point(0)).cross(point(2) - point(0)) != DVec3::ZERO
}

pub(super) fn remove_zero_area(ids: &mut Vec<u32>, positions: &[[f32; 3]]) {
    let mut end = 0;
    for i in (0..ids.len()).step_by(3) {
        if surface(positions, &ids[i..i + 3]) {
            if i != end {
                ids.copy_within(i..i + 3, end);
            }
            end += 3;
        }
    }
    ids.truncate(end);
}
