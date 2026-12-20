use super::*;
use glam::{DMat3, DMat4};

fn v(p: ufbx::Vec3) -> DVec3 {
    DVec3::new(p.x, p.y, p.z)
}
pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8]) -> Result<()> {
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
            mat.color = [c.x as f32, c.y as f32, c.z as f32];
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
            mat.roughness = m.pbr.roughness.value_vec4.x as f32
        }
        if m.pbr.metalness.has_value {
            mat.metallic = m.pbr.metalness.value_vec4.x as f32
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
        let normal_matrix = linear.inverse().transpose();
        let start = d.mesh.faces.len();
        let first = d.mesh.positions.len() as u32;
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
                let order = if linear.determinant() < 0. {
                    [0, 2, 1]
                } else {
                    [0, 1, 2]
                };
                let points = order.map(|c| {
                    let k = tri[c] as usize;
                    let mut point = Point {
                        id: first + mesh.vertex_indices[k],
                        corner: k as u32,
                        ..Default::default()
                    };
                    if mesh.vertex_normal.exists {
                        point.normal = (normal_matrix * v(mesh.vertex_normal[k])).as_vec3();
                    }
                    for (set, attr) in mesh.uv_sets.iter().enumerate() {
                        let t = attr.vertex_uv[k];
                        point.uv[set] = Vec2::new(t.x as f32, 1. - t.y as f32);
                    }
                    point
                });
                d.triangle(points, slot, i as u32)?;
            }
        }
        d.finish_part(&node.element.name, start);
    }
    Ok(())
}
