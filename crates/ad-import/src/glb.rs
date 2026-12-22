mod codec;
mod copy;
use super::*;
pub use copy::{CopyStage, open_copy, working_copy, working_copy_at, working_copy_with_progress};
use glam::{DMat3, DMat4};
use gltf::Semantic;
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
        checked(
            a.count() > 0 && a.count() <= 6_000_000,
            "Accessor exceeds working limit",
        )?;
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
// The standard position/normal readers assume float data. Read the actual
// component type so quantized, sparse and interleaved streams share bounds checks.
fn vectors<const N: usize>(
    a: gltf::Accessor<'_>,
    buffers: &[Arc<[u8]>],
    quantized: bool,
    direction: bool,
) -> Result<Vec<[f32; N]>>
where
    [f32; N]: gltf::accessor::Item,
    [i8; N]: gltf::accessor::Item,
    [i16; N]: gltf::accessor::Item,
    [u8; N]: gltf::accessor::Item,
    [u16; N]: gltf::accessor::Item,
{
    use gltf::accessor::{DataType::*, Iter};
    let normalized = a.normalized();
    let ty = a.data_type();
    checked(
        a.dimensions().multiplicity() == N
            && a.count() > 0
            && a.count() <= 2_000_000
            && (ty == F32 && !normalized
                || (quantized || N == 2 && normalized && matches!(ty, U8 | U16))
                    && (!direction || normalized && matches!(ty, I8 | I16))),
        "Invalid vertex attribute format",
    )?;
    let data = |b: gltf::Buffer<'_>| buffers.get(b.index()).map(AsRef::as_ref);
    macro_rules! read {
        ($t:ty) => {
            Iter::<[$t; N]>::new(a, data).ok_or_else(|| bad("Missing attribute data"))?
        };
    }
    macro_rules! integers {
        ($t:ty) => {{
            let scale = if normalized { <$t>::MAX as f32 } else { 1. };
            read!($t)
                .map(|p| {
                    p.map(|v| {
                        if normalized {
                            (v as f32 / scale).max(-1.)
                        } else {
                            v as f32
                        }
                    })
                })
                .collect()
        }};
    }
    let out: Vec<[f32; N]> = match ty {
        F32 => read!(f32).collect(),
        I8 => integers!(i8),
        I16 => integers!(i16),
        U8 => integers!(u8),
        U16 => integers!(u16),
        U32 => return Err(bad("Unsupported vertex attribute type")),
    };
    checked(
        out.iter().flatten().all(|v| v.is_finite()),
        "Invalid vertex attribute value",
    )?;
    Ok(out)
}

fn read_indices(p: &gltf::Primitive<'_>, buffers: &[Arc<[u8]>], n: usize) -> Result<Vec<u32>> {
    use gltf::accessor::{DataType, Dimensions};
    let Some(a) = p.indices() else {
        return Ok((0..n as u32).collect());
    };
    checked(
        a.dimensions() == Dimensions::Scalar
            && !a.normalized()
            && matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::U32),
        "Invalid index type",
    )?;
    let indices: Vec<_> = p
        .reader(|b| buffers.get(b.index()).map(AsRef::as_ref))
        .read_indices()
        .ok_or_else(|| bad("Missing index data"))?
        .into_u32()
        .collect();
    checked(
        indices.len() == a.count() && indices.iter().all(|&i| (i as usize) < n),
        "Invalid triangle indices",
    )?;
    Ok(indices)
}

fn legacy(
    d: &mut Draft,
    mat: &mut Material,
    source: gltf::material::PbrSpecularGlossiness<'_>,
) -> Result<()> {
    mat.color = source.diffuse_factor()[..3].try_into().unwrap();
    mat.base = if let Some(t) = source.diffuse_texture() {
        checked(t.tex_coord() == 0, "Diffuse color requires UV0")?;
        Some(t.texture().source().index())
    } else {
        None
    };
    mat.metallic = 0.;
    let gloss = source.glossiness_factor().clamp(0., 1.);
    mat.roughness = 1. - gloss;
    mat.orm = None;
    if let Some(t) = source.specular_glossiness_texture() {
        checked(t.tex_coord() == 0, "Glossiness requires UV0")?;
        let img = &d.textures[t.texture().source().index()];
        let used: usize = d.textures.iter().map(|t| t.as_raw().len()).sum();
        checked(
            used + img.as_raw().len() <= 512 << 20 && d.textures.len() < 128,
            "Texture budget exceeded",
        )?;
        let orm = image::RgbaImage::from_fn(img.width(), img.height(), |x, y| {
            let alpha = img.get_pixel(x, y)[3] as f32;
            image::Rgba([255, (255. - gloss * alpha).round() as u8, 0, 255])
        });
        mat.orm = Some(d.textures.len());
        mat.roughness = 1.;
        d.textures.push(orm);
    }
    d.warn("Specular/glossiness material approximated using diffuse color and roughness. Check reflective details.");
    Ok(())
}

pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8], original: bool) -> Result<()> {
    let asset = codec::load(files, bytes)?;
    ranges(&asset.doc, &asset.buffers)?;
    copy::load_textures(&asset, files, d, original)?;
    let codec::Asset {
        doc,
        buffers,
        quantized,
    } = asset;
    if doc.animations().next().is_some() {
        d.warn("Animated scene. Preview uses the initial node transforms only.")
    }

    for source in doc.materials() {
        let p = source.pbr_metallic_roughness();
        let mut mat = Material::new(source.name().unwrap_or("Material"));
        mat.color = p.base_color_factor()[..3].try_into().unwrap();
        mat.metallic = p.metallic_factor();
        mat.roughness = p.roughness_factor();
        mat.two_sided = source.double_sided();
        if source.alpha_mode() != gltf::material::AlphaMode::Opaque {
            d.warn(ALPHA_WARNING)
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
        if let Some(sg) = source.pbr_specular_glossiness() {
            legacy(d, &mut mat, sg)?;
        }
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
            let pos = p
                .get(&Semantic::Positions)
                .ok_or_else(|| bad("Missing positions"))?;
            let n = pos.count();
            let count = p.indices().map_or(n, |a| a.count());
            checked(
                count % 3 == 0 && n > 0 && p.attributes().all(|(_, a)| a.count() == n),
                "Attribute count mismatch",
            )?;
            checked(
                d.mesh.positions.len() + n <= 2_000_000
                    && d.mesh.faces.len() + count / 3 <= 2_000_000,
                "Expanded GLB exceeds 2 million triangles or positions",
            )?;
            let first = d.mesh.positions.len() as u32;
            d.mesh.positions.extend(
                vectors::<3>(pos, &buffers, quantized, false)?
                    .into_iter()
                    .map(|v| world.transform_point3(Vec3::from_array(v).as_dvec3())),
            );
            let normals = p
                .get(&Semantic::Normals)
                .map(|a| vectors::<3>(a, &buffers, quantized, true))
                .transpose()?;
            let tangents = p
                .get(&Semantic::Tangents)
                .map(|a| vectors::<4>(a, &buffers, quantized, true))
                .transpose()?;
            let uv = (0..4)
                .map(|i| {
                    p.get(&Semantic::TexCoords(i))
                        .map(|a| vectors::<2>(a, &buffers, quantized, false))
                        .transpose()
                })
                .collect::<Result<Vec<_>>>()?;
            checked(
                !p.attributes()
                    .any(|(s, _)| matches!(s,Semantic::TexCoords(i) if i>=4)),
                "Too many UV sets",
            )?;
            if uv[0].is_none() {
                d.warn("Missing UV0. Geometry preview only.")
            }
            d.mesh.uv_sets = d.mesh.uv_sets.max(
                uv.iter()
                    .rposition(Option::is_some)
                    .map_or(1, |i| i as u32 + 1),
            );
            let indices = read_indices(&p, &buffers, n)?;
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
                            project_tangent(normal, dir).unwrap_or_default(),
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
                d.push_triangle(points, slot, polygon as u32)?;
            }
        }
        d.finish_part(name, start);
    }
    Ok(())
}
