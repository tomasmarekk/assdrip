use super::*;
use glam::{DMat3, DMat4};
use gltf::buffer::View;

fn span(view: View<'_>, offset: usize, n: usize, size: usize) -> Result<()> {
    let stride = view.stride().unwrap_or(size);
    let end = n
        .checked_sub(1)
        .and_then(|i| i.checked_mul(stride))
        .and_then(|b| b.checked_add(offset))
        .and_then(|b| b.checked_add(size));
    checked(
        stride >= size && end.is_some_and(|b| b <= view.length()),
        "Invalid accessor range",
    )
}
fn slice<'a>(buffers: &'a [Arc<[u8]>], view: &View<'_>) -> Result<&'a [u8]> {
    buffers
        .get(view.buffer().index())
        .and_then(|b| b.get(view.offset()..)?.get(..view.length()))
        .ok_or_else(|| bad("Buffer view exceeds data"))
}
fn ranges(doc: &gltf::Document, buffers: &[Arc<[u8]>]) -> Result<()> {
    for view in doc.views() {
        slice(buffers, &view)?;
    }
    for a in doc.accessors() {
        checked(a.count() <= MAX_VERTICES, "Accessor exceeds working limit")?;
        if let Some(view) = a.view() {
            span(view, a.offset(), a.count(), a.size())?;
        }
        if let Some(sp) = a.sparse() {
            let ids = sp.indices();
            let values = sp.values();
            let size = ids.index_type().size();
            checked(
                sp.count() <= a.count()
                    && ids.view().stride().is_none()
                    && values.view().stride().is_none(),
                "Invalid sparse record",
            )?;
            span(ids.view(), ids.offset(), sp.count(), size)?;
            span(values.view(), values.offset(), sp.count(), a.size())?;
            let mut last = None;
            for x in slice(buffers, &ids.view())?[ids.offset()..]
                .chunks_exact(size)
                .take(sp.count())
            {
                let mut bytes = [0u8; 4];
                bytes[..size].copy_from_slice(x);
                let id = u32::from_le_bytes(bytes) as usize;
                checked(
                    id < a.count() && last.is_none_or(|p| p < id),
                    "Invalid sparse indices",
                )?;
                last = Some(id);
            }
        }
    }
    Ok(())
}
pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8]) -> Result<()> {
    let gltf::Gltf {
        document: doc,
        blob,
    } = gltf::Gltf::from_slice(bytes).map_err(|e| {
        let details=e.to_string();
        if details.contains("Unsupported extension"){
            bad(format!("Export an uncompressed static copy with PNG/JPEG and up to 250,000 triangles. {details}"))
        }else{bad(details)}
    })?;
    checked(
        doc.extensions_required().next().is_none(),
        "Bake required extensions before import",
    )?;
    checked(
        doc.nodes().len() <= 10000 && doc.materials().len() <= 32,
        "Too many scene nodes or materials",
    )?;
    if doc.animations().next().is_some() {
        d.warn("Animated scene. Preview uses the initial node transforms only.")
    }
    let mut blob = blob.map(Arc::<[u8]>::from);
    let mut buffers = vec![];
    for b in doc.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => {
                blob.take().ok_or_else(|| bad("Missing GLB binary chunk"))?
            }
            gltf::buffer::Source::Uri(uri) => files.uri(uri)?,
        };
        checked(b.length() <= data.len(), "Truncated buffer")?;
        buffers.push(data);
    }
    ranges(&doc, &buffers)?;
    for src in doc.images() {
        match src.source() {
            gltf::image::Source::View { view, .. } => d.texture(slice(&buffers, &view)?)?,
            gltf::image::Source::Uri { uri, .. } => d.texture(&files.uri(uri)?)?,
        };
    }
    for source in doc.materials() {
        let p = source.pbr_metallic_roughness();
        let mut mat = Material::new(source.name().unwrap_or("Material"));
        mat.color = p.base_color_factor()[..3].try_into().unwrap();
        mat.metallic = p.metallic_factor();
        mat.roughness = p.roughness_factor();
        mat.two_sided = source.double_sided();
        if source.alpha_mode() != gltf::material::AlphaMode::Opaque {
            d.warn("The preview treats transparent materials as opaque.")
        }
        if let Some(t) = p.base_color_texture() {
            checked(t.tex_coord() == 0, "Base color requires UV0")?;
            mat.base = Some(t.texture().source().index());
        }
        mat.normal = source
            .normal_texture()
            .map(|t| t.texture().source().index());
        mat.orm = p
            .metallic_roughness_texture()
            .map(|t| t.texture().source().index());
        if source
            .occlusion_texture()
            .is_some_and(|t| Some(t.texture().source().index()) != mat.orm)
        {
            d.warn("Separate occlusion texture requires packing for export.")
        }
        d.slot(mat)?;
    }
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or_else(|| bad("No scene"))?;
    let mut stack: Vec<_> = scene.nodes().map(|n| (n, DMat4::IDENTITY, 0)).collect();
    stack.reverse();
    let mut visited = std::collections::HashSet::new();
    let mut default = None;
    while let Some((node, parent, depth)) = stack.pop() {
        checked(
            depth <= 128 && visited.insert(node.index()),
            "Cyclic, repeated or overly deep scene node",
        )?;
        let local =
            DMat4::from_cols_array_2d(&node.transform().matrix().map(|row| row.map(f64::from)));
        let world = parent * local;
        let linear = DMat3::from_mat4(world);
        let det = linear.determinant();
        checked(
            world.is_finite() && det.abs() > 1e-18 && world.row(3) == glam::DVec4::W,
            "Invalid node transform",
        )?;
        let children: Vec<_> = node.children().collect();
        stack.extend(
            children
                .into_iter()
                .rev()
                .map(|child| (child, world, depth + 1)),
        );
        let Some(mesh) = node.mesh() else { continue };
        checked(
            node.skin().is_none(),
            "Skinned node. Provide a static copy.",
        )?;
        let name = node.name().or_else(|| mesh.name()).unwrap_or("Part");
        let start = d.mesh.faces.len();
        let normal_matrix = linear.inverse().transpose();
        for p in mesh.primitives() {
            checked(
                p.mode() == gltf::mesh::Mode::Triangles && p.morph_targets().next().is_none(),
                "Expected static TRIANGLES",
            )?;
            let reader = p.reader(|b| buffers.get(b.index()).map(AsRef::as_ref));
            let pos = reader
                .read_positions()
                .ok_or_else(|| bad("Missing positions"))?;
            let n = pos.len();
            let count = p.indices().map_or(n, |a| a.count());
            checked(
                count % 3 == 0 && n > 0 && p.attributes().all(|(_, a)| a.count() == n),
                "Attribute count mismatch",
            )?;
            d.check_room(n, count / 3)?;
            let first = d.mesh.positions.len() as u32;
            d.mesh
                .positions
                .extend(pos.map(|v| world.transform_point3(Vec3::from_array(v).as_dvec3())));
            let normals = reader.read_normals().map(|x| x.collect::<Vec<_>>());
            let tangents = reader.read_tangents().map(|x| x.collect::<Vec<_>>());
            let uv: Vec<_> = (0..4)
                .map(|i| {
                    reader
                        .read_tex_coords(i)
                        .map(|x| x.into_f32().collect::<Vec<_>>())
                })
                .collect();
            checked(reader.read_tex_coords(4).is_none(), "Too many UV sets")?;
            if uv[0].is_none() {
                d.warn("Missing UV0. Geometry preview only.")
            }
            d.mesh.uv_sets = d.mesh.uv_sets.max(
                uv.iter()
                    .rposition(Option::is_some)
                    .map_or(1, |i| i as u32 + 1),
            );
            let indices: Vec<_> = match reader.read_indices() {
                Some(x) => x.into_u32().collect(),
                None => (0..n as u32).collect(),
            };
            checked(
                indices.len() == count && indices.iter().all(|&i| (i as usize) < n),
                "Invalid triangle indices",
            )?;
            let slot = if let Some(index) = p.material().index() {
                index as u32
            } else if let Some(i) = default {
                i
            } else {
                let id = d.slot(Material::new("Default"))?;
                default = Some(id);
                id
            };
            for (polygon, tri) in indices.chunks_exact(3).enumerate() {
                let order = if det < 0. { [0, 2, 1] } else { [0, 1, 2] };
                let points = order.map(|k| {
                    let i = tri[k] as usize;
                    let normal = normals.as_ref().map_or(Vec3::ZERO, |a| {
                        (normal_matrix * Vec3::from_array(a[i]).as_dvec3())
                            .as_vec3()
                            .normalize_or_zero()
                    });
                    let tangent = tangents.as_ref().map(|a| {
                        let [x, y, z, sign] = a[i];
                        let dir = (linear * Vec3::new(x, y, z).as_dvec3()).as_vec3();
                        (
                            (dir - normal * normal.dot(dir)).normalize_or_zero(),
                            sign * det.signum() as f32,
                        )
                    });
                    Point {
                        id: first + tri[k],
                        corner: (polygon * 3 + k) as u32,
                        normal,
                        tangent,
                        uv: std::array::from_fn(|set| {
                            uv[set]
                                .as_ref()
                                .map_or(Vec2::ZERO, |a| Vec2::from_array(a[i]))
                        }),
                    }
                });
                d.triangle(points, slot, polygon as u32)?;
            }
        }
        d.finish_part(name, start);
    }
    Ok(())
}
