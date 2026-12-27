use super::*;
use glam::{DMat3, DMat4};

fn v(p: ufbx::Vec3) -> DVec3 {
    DVec3::new(p.x, p.y, p.z)
}

// A finite value in a source FBX can overflow the f32 material channels
// used by the renderer and by the portable wardrobe.
fn channel(value: f64) -> Result<f32> {
    let value = value as f32;
    checked(value.is_finite(), "Invalid FBX material value")?;
    Ok(value)
}

/// Both ufbx readers write directly into the final corner and provenance
/// arrays. Reference normals are normalized in double precision before the
/// winding vote. Static normals are rounded to binary32 before normalization.
pub(super) struct Surface<'a> {
    pub mesh: &'a ufbx::Mesh,
    pub normal: DMat3,
    pub first: u32,
    pub reference: bool,
}

impl Surface<'_> {
    pub fn triangle(&self, d: &mut Draft, corners: [u32; 3], slot: u32, polygon: u32) {
        let mesh = self.mesh;
        d.mesh.faces.push(Face {
            vertices: corners.map(|k| VertexId(self.first + mesh.vertex_indices[k as usize])),
            slot,
        });
        d.source.push(Provenance { polygon, corners });
        for k in corners.map(|k| k as usize) {
            let mut c = Corner {
                sign: 1.,
                ..ad_domain::kernel::mesh_io::EMPTY_CORNER
            };
            if mesh.vertex_normal.exists {
                let n = self.normal * v(mesh.vertex_normal[k]);
                c.normal = if self.reference {
                    n.normalize_or_zero()
                } else {
                    n
                }
                .as_vec3();
            }
            for (set, attr) in mesh.uv_sets.iter().enumerate() {
                let t = attr.vertex_uv[k];
                c.uv[set] = Vec2::new(t.x as f32, 1. - t.y as f32);
            }
            d.mesh.corners.push(c);
        }
    }
}

fn finish(d: &mut Draft, start: &mut usize) -> Result<()> {
    let begin = std::mem::replace(start, d.mesh.faces.len());
    basis::triangles(&mut d.mesh, &d.source, begin, false).map_err(bad)?;
    Ok(())
}

pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8]) -> Result<()> {
    let mut start = 0;
    let parsed = load(d, files, bytes, &mut start);
    // A bad triangle precedes a later FBX parser diagnostic in this batch.
    finish(d, &mut start)?;
    parsed
}

fn load(d: &mut Draft, files: &mut Resolver, bytes: &[u8], start: &mut usize) -> Result<()> {
    let opts = ufbx::LoadOpts {
        file_format: ufbx::FileFormat::Fbx,
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.,
        load_external_files: false,
        node_depth_limit: 128,
        temp_allocator: ufbx::AllocatorOpts {
            memory_limit: 512 << 20,
            ..Default::default()
        },
        result_allocator: ufbx::AllocatorOpts {
            memory_limit: 512 << 20,
            ..Default::default()
        },
        index_error_handling: ufbx::IndexErrorHandling::AbortLoading,
        ..Default::default()
    };
    let scene = ufbx::load_memory(bytes, opts).map_err(|e| bad(format!("FBX {e:?}")))?;
    checked(
        scene.nodes.len() <= 10000 && scene.materials.len() <= 32,
        "Too many FBX nodes or materials",
    )?;
    let mut slots = std::collections::HashMap::new();
    for m in &scene.materials {
        let mut mat = Material::new(&m.element.name);
        let base = &m.pbr.base_color;
        if base.has_value {
            let c = base.value_vec4;
            mat.color = [channel(c.x)?, channel(c.y)?, channel(c.z)?];
        }
        if let Some(t) = base
            .texture
            .as_ref()
            .or(m.fbx.diffuse_color.texture.as_ref())
        {
            mat.base = Some(if !t.content.is_empty() {
                d.texture(&t.content)?
            } else {
                d.texture(&files.file(&t.relative_filename)?)?
            });
        }
        if m.pbr.roughness.has_value {
            mat.roughness = channel(m.pbr.roughness.value_vec4.x)?;
        }
        if m.pbr.metalness.has_value {
            mat.metallic = channel(m.pbr.metalness.value_vec4.x)?;
        }
        slots.insert(m.element.element_id, d.slot(mat)?);
    }
    let mut default = None;
    for node in &scene.nodes {
        let Some(mesh) = &node.mesh else { continue };
        checked(
            mesh.all_deformers.is_empty(),
            "FBX deformers require a static copy",
        )?;
        d.check_room(mesh.vertices.len(), mesh.num_triangles)?;
        let m = node.geometry_to_world;
        let world = DMat4::from_cols_array(&[
            m.m00, m.m10, m.m20, 0., m.m01, m.m11, m.m21, 0., m.m02, m.m12, m.m22, 0., m.m03,
            m.m13, m.m23, 1.,
        ]);
        let linear = DMat3::from_mat4(world);
        checked(
            world.is_finite() && linear.determinant().abs() > 1e-18,
            "Invalid FBX transform",
        )?;
        let surface = Surface {
            mesh,
            normal: linear.inverse().transpose(),
            first: d.mesh.positions.len() as u32,
            reference: false,
        };
        let order = if linear.determinant() < 0. {
            [0, 2, 1]
        } else {
            [0, 1, 2]
        };
        let part = d.mesh.faces.len();
        d.mesh
            .positions
            .extend(mesh.vertices.iter().map(|&p| world.transform_point3(v(p))));
        checked(mesh.uv_sets.len() <= 4, "Too many UV sets")?;
        if mesh.uv_sets.is_empty() {
            d.warn("Missing UV0. Geometry preview only.")
        }
        d.mesh.uv_sets = d.mesh.uv_sets.max(mesh.uv_sets.len() as u32);
        let mut indices = vec![0; mesh.max_face_triangles * 3];
        for (i, &face) in mesh.faces.iter().enumerate() {
            checked(face.num_indices >= 3, "Non-polygonal FBX face")?;
            let count = ufbx::triangulate_face(&mut indices, mesh, face) as usize;
            checked(
                count + 2 == face.num_indices as usize,
                "Triangulation failed",
            )?;
            let slot = if node.materials.is_empty() {
                if default.is_none() {
                    default = Some(d.slot(Material::new("Default"))?)
                }
                default.unwrap()
            } else {
                let local = mesh.face_material.get(i).copied().unwrap_or_default() as usize;
                let material = node
                    .materials
                    .get(local)
                    .ok_or_else(|| bad("Unknown FBX material"))?;
                *slots
                    .get(&material.element.element_id)
                    .ok_or_else(|| bad("Material index"))?
            };
            for tri in indices[..3 * count].chunks_exact(3) {
                d.check_room(0, 1)?;
                surface.triangle(d, order.map(|k| tri[k]), slot, i as u32);
                if d.mesh.faces.len() - *start == 4096 {
                    finish(d, start)?;
                }
            }
        }
        finish(d, start)?;
        d.finish_part(&node.element.name, part);
    }
    Ok(())
}

#[test]
fn finite_fbx_channels_must_fit_the_desktop_material() {
    assert_eq!(channel(-3.5).unwrap(), -3.5);
    assert_eq!(channel(f64::from(f32::MAX)).unwrap(), f32::MAX);
    for bad in [f64::NAN, f64::INFINITY, 1e100, -1e100] {
        assert_eq!(
            channel(bad).unwrap_err().detail,
            "Invalid FBX material value"
        );
    }
}
