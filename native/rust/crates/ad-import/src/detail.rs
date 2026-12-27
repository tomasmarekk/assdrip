//! Non-destructive display and export detail. All decisions are made
//! on the imported mesh, so every fitted size uses the same corners.
use super::bad;
use ad_domain::{Mesh, kernel::mesh_io::detail};
use ad_interchange::{Result, validate_mesh};

pub struct Reduction {
    draw: detail::Draw,
}

impl Reduction {
    pub fn new(source: &Mesh, percent: u8) -> Result<Self> {
        let draw = detail::plan(source, percent, |group, ids, positions, attrs, reduced| {
            let mut flags =
                meshoptimizer::SIMPLIFY_LOCK_BORDER | meshoptimizer::SIMPLIFY_PRESERVE_FOLDS;
            if group.regularize != 0 {
                flags |= meshoptimizer::SIMPLIFY_REGULARIZE_LIGHT;
            }
            meshoptimizer::simplify_with_attributes(
                reduced,
                ids,
                ids.len(),
                positions,
                group.vertices as usize,
                12,
                attrs,
                20,
                &group.weights,
                5,
                None,
                group.target as usize,
                0.05,
                flags,
                None,
            )
            .map_err(|why| why.to_string())
        })
        .map_err(bad)?;
        Ok(Self { draw })
    }

    /// The viewport groups source triangles by slot in the same order.
    pub fn draw_indices(&self) -> (&[u32], &[u32]) {
        (&self.draw.groups, &self.draw.offsets)
    }

    pub fn compact(&self, mesh: &Mesh, movement: &[u8]) -> Result<(Mesh, Vec<u8>)> {
        let result = self.draw.compact(mesh, movement).map_err(|why| match why {
            detail::Fault::Changed => bad("Geometry changed while reducing the garment"),
            detail::Fault::Point => bad("Missing fitted point"),
            detail::Fault::Weights => bad("Missing fitted weights"),
            detail::Fault::Movement => {
                bad("This detail level loses the pinned or loose fabric. Keep more triangles.")
            }
            detail::Fault::Limit => {
                ad_interchange::Error::new("AD_LIMIT", "Invalid mesh dimensions")
            }
            detail::Fault::Count => {
                ad_interchange::Error::new("AD_SKIN", "Invalid influence count")
            }
            detail::Fault::Capacity => bad("Could not allocate the reduced garment"),
        })?;
        validate_mesh(&result.0)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{BoneId, Corner, Face, Influence, Skin, VertexId};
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
