//! Non-destructive display and export detail. All decisions are made
//! on the imported mesh, so every fitted size uses the same corners.
use super::{bad, checked};
use ad_domain::{Face, Mesh, Skin, VertexId};
use ad_interchange::{Result, validate_mesh};
use std::collections::HashMap;

pub struct Reduction {
    // Triangle corners in source face order, grouped by material.
    picks: Vec<u32>,
    offsets: Vec<u32>,
    groups: Vec<u32>,
    source_faces: usize,
}

impl Reduction {
    pub fn new(source: &Mesh, percent: u8) -> Result<Self> {
        checked(
            (1..100).contains(&percent),
            "Choose a reduction between 1 and 99 percent",
        )?;
        checked(
            source.corners.len() == source.faces.len() * 3
                && source.faces.len() <= 5_000_000
                && (1..=32).contains(&source.slots),
            "Check the imported mesh",
        )?;
        let mut plan = Self {
            picks: vec![],
            offsets: vec![],
            groups: vec![],
            source_faces: source.faces.len(),
        };
        let mut groups = vec![Vec::<usize>::new(); source.slots as usize];
        for (i, f) in source.faces.iter().enumerate() {
            groups
                .get_mut(f.slot as usize)
                .ok_or_else(|| bad("Unknown material"))?
                .push(i);
        }
        let mut start = 0;
        for faces in groups {
            let count = faces.len() * 3;
            let target = (faces.len() * percent as usize / 100).max(16) * 3;
            if count <= target {
                plan.groups.push(count as u32);
                plan.offsets.extend(start..start + count as u32);
                for i in faces {
                    plan.picks.extend(3 * i as u32..3 * i as u32 + 3);
                }
                start += count as u32;
                continue;
            }
            // Long chords on smooth dense panels look accurate in the source
            // pose but can cut across a bent joint after skinning. Distribute
            // the remaining edges more evenly under heavy reduction, while
            // giving normals more weight to retain the creases and hems.
            let mut flags =
                meshoptimizer::SIMPLIFY_LOCK_BORDER | meshoptimizer::SIMPLIFY_PRESERVE_FOLDS;
            let normal = if percent <= 25 && faces.len() >= 16_384 {
                flags |= meshoptimizer::SIMPLIFY_REGULARIZE_LIGHT;
                0.1
            } else {
                0.04
            };
            let mut ids = Vec::with_capacity(count);
            let mut positions = Vec::new();
            let mut attrs = Vec::new();
            let mut lookup = HashMap::new();
            let mut corners = Vec::new();
            for i in faces {
                for (j, id) in source.faces[i].vertices.iter().enumerate() {
                    let k = i * 3 + j;
                    let c = &source.corners[k];
                    let key = (
                        id.0,
                        c.uv.map(|uv| uv.to_array().map(f32::to_bits)),
                        c.sign.to_bits(),
                    );
                    let p = source
                        .positions
                        .get(id.0 as usize)
                        .ok_or_else(|| bad("Missing source point"))?;
                    let next = *lookup.entry(key).or_insert_with(|| {
                        positions.extend(p.as_vec3().to_array());
                        attrs.extend(c.normal.to_array());
                        attrs.extend(c.uv[0].to_array());
                        let local = corners.len() as u32;
                        corners.push((k as u32, start + ids.len() as u32));
                        local
                    });
                    ids.push(next);
                }
            }
            let mut reduced = vec![0; count];
            let n = meshoptimizer::simplify_with_attributes(
                &mut reduced,
                &ids,
                count,
                &positions,
                corners.len(),
                12,
                &attrs,
                20,
                &[normal, normal, normal, 0.4, 0.4],
                5,
                None,
                target,
                0.05,
                flags,
                None,
            )
            .map_err(bad)?;
            checked(
                n > 0 && n <= count && n.is_multiple_of(3),
                "Could not preserve a material group",
            )?;
            plan.groups.push(n as u32);
            for &id in &reduced[..n] {
                let (corner, offset) = corners[id as usize];
                plan.picks.push(corner);
                plan.offsets.push(offset);
            }
            start += count as u32;
        }
        Ok(plan)
    }

    /// The viewport groups source triangles by slot in the same order.
    pub fn draw_indices(&self) -> (&[u32], &[u32]) {
        (&self.groups, &self.offsets)
    }

    pub fn compact(&self, mesh: &Mesh, movement: &[u8]) -> Result<(Mesh, Vec<u8>)> {
        checked(
            mesh.faces.len() == self.source_faces
                && mesh.corners.len() == 3 * self.source_faces
                && (movement.is_empty() || movement.len() == mesh.positions.len()),
            "Geometry changed while reducing the garment",
        )?;
        let mut remap = vec![u32::MAX; mesh.positions.len()];
        let mut mask = Vec::new();
        let mut out = Mesh {
            faces: Vec::with_capacity(self.picks.len() / 3),
            positions: vec![],
            corners: Vec::with_capacity(self.picks.len()),
            slots: mesh.slots,
            uv_sets: mesh.uv_sets,
            skin: Skin {
                bones: mesh.skin.bones,
                offsets: vec![0],
                influences: vec![],
            },
        };
        for tri in self.picks.chunks_exact(3) {
            let mut vertices = [VertexId(0); 3];
            let slot = mesh.faces[tri[0] as usize / 3].slot;
            for (dst, &k) in vertices.iter_mut().zip(tri) {
                let k = k as usize;
                let id = mesh.faces[k / 3].vertices[k % 3];
                let i = id.0 as usize;
                let index = remap
                    .get_mut(i)
                    .ok_or_else(|| bad("Missing fitted point"))?;
                if *index == u32::MAX {
                    *index = out.positions.len() as u32;
                    out.positions.push(mesh.positions[i]);
                    if mesh.skin.bones > 0 {
                        out.skin.influences.extend_from_slice(
                            mesh.skin
                                .at(id)
                                .ok_or_else(|| bad("Missing fitted weights"))?,
                        );
                    }
                    out.skin.offsets.push(out.skin.influences.len() as u32);
                    if !movement.is_empty() {
                        mask.push(movement[i]);
                    }
                }
                *dst = VertexId(*index);
                out.corners.push(mesh.corners[k].clone());
            }
            out.faces.push(Face { vertices, slot });
        }
        checked(
            movement.is_empty() || (mask.contains(&0) && mask.iter().any(|&v| v > 0)),
            "This detail level loses the pinned or loose fabric. Keep more triangles.",
        )?;
        validate_mesh(&out)?;
        Ok((out, mask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{BoneId, Corner, Influence};
    use glam::{DVec3, Vec2, Vec3};
    #[test]
    fn reduction_keeps_materials_uv_skin_and_pins_in_draw_order() -> Result<()> {
        let n = 12usize;
        let mut m = Mesh {
            faces: vec![],
            corners: vec![],
            positions: vec![],
            slots: 2,
            uv_sets: 1,
            skin: Skin {
                bones: 2,
                offsets: (0..=(2 * n * n) as u32).collect(),
                influences: vec![],
            },
        };
        let mut mask = vec![];
        for slot in [1u32, 0] {
            for y in 0..n {
                for x in 0..n {
                    let base = m.positions.len() as u32;
                    m.positions
                        .push(DVec3::new(x as f64, y as f64, slot as f64));
                    m.skin.influences.push(Influence {
                        bone: BoneId(slot),
                        weight: 1.,
                    });
                    mask.push(if y == 0 { 0 } else { y as u8 });
                    if x == 0 || y == 0 {
                        continue;
                    }
                    let up = base - n as u32;
                    for face in [[up - 1, up, base], [up - 1, base, base - 1]] {
                        m.faces.push(Face {
                            vertices: face.map(VertexId),
                            slot,
                        });
                        for id in face {
                            let p = m.positions[id as usize];
                            let mut uv = [Vec2::ZERO; 4];
                            uv[0] = p.truncate().as_vec2() / n as f32;
                            m.corners.push(Corner {
                                normal: Vec3::Z,
                                tangent: Vec3::X,
                                sign: 1.,
                                uv,
                            });
                        }
                    }
                }
            }
        }
        let source = m.clone();
        let plan = Reduction::new(&source, 45)?;
        let (groups, indices) = plan.draw_indices();
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|n| *n > 0));
        assert!(indices.len() < m.corners.len());
        let (out, paint) = plan.compact(&m, &mask)?;
        let per = m.corners.len() / 2;
        for (i, &k) in indices.iter().enumerate() {
            let src = (k as usize + per) % m.corners.len();
            assert_eq!(out.corners[i], m.corners[src]);
            let orig = m.faces[src / 3].vertices[src % 3];
            let id = out.faces[i / 3].vertices[i % 3];
            assert_eq!(out.positions[id.0 as usize], m.positions[orig.0 as usize]);
            assert_eq!(out.skin.at(id), m.skin.at(orig));
            assert_eq!(paint[id.0 as usize], mask[orig.0 as usize]);
            assert_eq!(out.faces[i / 3].slot, m.faces[src / 3].slot);
        }
        assert!(Reduction::new(&m, 0).is_err());
        assert!(plan.compact(&m, &mask[1..]).is_err());
        for v in &mut m.positions {
            v.x *= 1.5;
        }
        let (other, paint2) = plan.compact(&m, &mask)?;
        assert_eq!(out.faces, other.faces);
        assert_eq!(paint, paint2);
        Ok(())
    }

    #[test]
    fn dense_leg_keeps_clearance_when_bent_after_reduction() -> Result<()> {
        // A straight cylindrical panel makes a long edge along the leg
        // almost free to collapse. The same edge cuts through a bent knee.
        const N: usize = 96;
        const STEP: f64 = 0.0015;
        let mut panel = Mesh {
            faces: vec![],
            corners: vec![],
            positions: vec![],
            slots: 1,
            uv_sets: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; N * N + 1],
                influences: vec![],
            },
        };
        for i in 0..N * N {
            let (x, y) = (i % N, i / N);
            let angle = (x as f64 - N as f64 * 0.5) * STEP / 0.075;
            panel.positions.push(DVec3::new(
                0.075 * angle.sin(),
                y as f64 * STEP,
                0.075 * angle.cos(),
            ));
            if x == 0 || y == 0 {
                continue;
            }
            let up = i - N;
            for face in [[up - 1, up, i], [up - 1, i, i - 1]] {
                panel.faces.push(Face {
                    vertices: face.map(|id| VertexId(id as u32)),
                    slot: 0,
                });
                for id in face {
                    let p = panel.positions[id];
                    let mut uv = [Vec2::ZERO; 4];
                    uv[0] = Vec2::new((id % N) as f32, (id / N) as f32) * STEP as f32;
                    panel.corners.push(Corner {
                        normal: Vec3::new(p.x as f32, 0., p.z as f32).normalize(),
                        tangent: Vec3::new(p.z as f32, 0., -p.x as f32).normalize(),
                        sign: 1.,
                        uv,
                    });
                }
            }
        }
        let mut bent = panel.clone();
        for p in &mut bent.positions {
            let angle = (p.y - N as f64 * STEP * 0.5) / 0.12;
            let radius = 0.045 + p.z;
            p.y = radius * angle.sin();
            p.z = radius * angle.cos();
        }
        for percent in [4, 12] {
            let plan = Reduction::new(&panel, percent)?;
            let (out, _) = plan.compact(&bent, &[])?;
            assert!(out.faces.len() * 100 <= panel.faces.len() * (percent as usize + 1));
            let radius = |p: DVec3| p.y.hypot(p.z);
            for face in &out.faces {
                let p = face.vertices.map(|k| out.positions[k.0 as usize]);
                for i in 0..3 {
                    let (a, b) = (p[i], p[(i + 1) % 3]);
                    let inset = (radius(a) + radius(b)) * 0.5 - radius((a + b) * 0.5);
                    assert!(inset < 0.001, "{percent}% knee chord inset {inset} m");
                }
            }
        }
        Ok(())
    }
}
