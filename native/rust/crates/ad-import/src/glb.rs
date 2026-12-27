mod codec;
mod copy;
use super::*;
use ad_domain::kernel::gltf::{
    Accessor, Primitive as GeometryPrimitive, gloss,
    scene::{GltfFrame, GltfNode, Scene},
};
pub use copy::{
    CopyStage, copy_offer, open_copy, working_copy, working_copy_at, working_copy_with_progress,
};
use glam::DMat4;
use gltf::Semantic;
use gltf::buffer::View;

fn slice<'a>(buffers: &'a [codec::Data<'_>], view: &View<'_>) -> Result<&'a [u8]> {
    buffers
        .get(view.buffer().index())
        .and_then(|b| b.bytes().get(view.offset()..)?.get(..view.length()))
        .ok_or_else(|| bad("Buffer view exceeds data"))
}

// The validated document owns the metadata. Borrow raw views directly so
// sparse data and interleaved streams share one decoder without repacking.
fn accessor<'a>(a: gltf::Accessor<'_>, buffers: &'a [codec::Data<'_>]) -> Result<Accessor<'a>> {
    let mut stream = Accessor::default();
    let layout = &mut stream.layout;
    layout.count = a.count() as u64;
    layout.offset = a.offset() as u64;
    layout.component = a.data_type().as_gl_enum();
    layout.dimensions = a.dimensions().multiplicity() as u32;
    layout.normalized = a.normalized().into();
    if let Some(view) = a.view() {
        stream.base = slice(buffers, &view)?;
        layout.stride = view.stride().unwrap_or(a.size()) as u64;
    }
    if let Some(sp) = a.sparse() {
        let ids = sp.indices();
        let values = sp.values();
        stream.ids = slice(buffers, &ids.view())?;
        stream.values = slice(buffers, &values.view())?;
        layout.sparse = sp.count() as u64;
        layout.ids_offset = ids.offset() as u64;
        layout.values_offset = values.offset() as u64;
        layout.id_size = ids.index_type().size() as u32;
        layout.sparse_stride =
            (ids.view().stride().is_some() || values.view().stride().is_some()).into();
    }
    Ok(stream)
}

fn ranges(doc: &gltf::Document, buffers: &[codec::Data<'_>]) -> Result<()> {
    for view in doc.views() {
        slice(buffers, &view)?;
    }
    for a in doc.accessors() {
        accessor(a, buffers)?.validate().map_err(bad)?;
    }
    Ok(())
}

fn vectors<const N: usize>(
    a: gltf::Accessor<'_>,
    buffers: &[codec::Data<'_>],
    quantized: bool,
    direction: bool,
) -> Result<Vec<[f32; N]>> {
    accessor(a, buffers)?
        .vectors(quantized, direction)
        .map_err(bad)
}

fn read_indices(
    p: &gltf::Primitive<'_>,
    buffers: &[codec::Data<'_>],
    n: usize,
) -> Result<Vec<u32>> {
    let source = p.indices().map(|a| accessor(a, buffers)).transpose()?;
    Accessor::triangles(source, n, p.mode().as_gl_enum()).map_err(bad)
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
    let factor = source.glossiness_factor();
    mat.orm = None;
    if let Some(t) = source.specular_glossiness_texture() {
        checked(t.tex_coord() == 0, "Glossiness requires UV0")?;
        let img = &d.textures[t.texture().source().index()];
        let used: usize = d.textures.iter().map(|t| t.as_raw().len()).sum();
        checked(
            used + img.as_raw().len() <= 512 << 20 && d.textures.len() < 128,
            "Texture budget exceeded",
        )?;
        let mut orm = image::RgbaImage::new(img.width(), img.height());
        mat.roughness = gloss(factor, img.as_raw(), orm.as_mut()).map_err(bad)?;
        mat.orm = Some(d.textures.len());
        d.textures.push(orm);
    } else {
        mat.roughness = gloss(factor, &[], &mut []).map_err(bad)?;
    }
    d.warn("Specular/glossiness material approximated using diffuse color and roughness. Check reflective details.");
    Ok(())
}

// Keep parser indices private to the glTF crate. Stream one sibling at
// a time instead of cloning whole child lists. After N+1 visits a repeat
// is certain, even when the file contains millions of duplicate edges.
fn active_scene(doc: &gltf::Document) -> Result<Option<Scene>> {
    let Some(scene) = doc.default_scene().or_else(|| doc.scenes().next()) else {
        return Ok(None);
    };
    let root = doc.as_json();
    let roots = &root.scenes[scene.index()].nodes;
    let mut stack = vec![(u32::MAX, roots.as_slice())];
    let mut nodes = Vec::with_capacity(roots.len().max(8).min(root.nodes.len() + 1));
    while let Some((parent, siblings)) = stack.last_mut() {
        let Some((next, rest)) = siblings.split_last() else {
            stack.pop();
            continue;
        };
        *siblings = rest;
        let index = next.value();
        let node = doc
            .nodes()
            .nth(index)
            .ok_or_else(|| bad("Invalid scene node"))?;
        let row = nodes.len();
        nodes.push(GltfNode {
            id: index as u32,
            parent: *parent,
            local: node.transform().matrix(),
        });
        if row == root.nodes.len() {
            break;
        }
        if let Some(children) = &root.nodes[index].children {
            stack.push((row as u32, children));
        }
    }
    drop(stack);
    Scene::new(&nodes).map(Some).map_err(bad)
}

fn scene_node<'a>(doc: &'a gltf::Document, frame: &GltfFrame) -> Result<gltf::Node<'a>> {
    doc.nodes()
        .nth(frame.index())
        .ok_or_else(|| bad("Invalid scene node"))
}

fn ordered(scene: Option<&Scene>) -> Result<impl Iterator<Item = &GltfFrame>> {
    scene.ok_or_else(|| bad("No scene"))?.ordered().map_err(bad)
}

pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8], original: bool) -> Result<()> {
    let asset = codec::load(files, bytes)?;
    ranges(&asset.doc, &asset.buffers)?;
    let scene = copy::load_textures(&asset, files, d, original)?;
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
    let mut default = None;
    for frame in ordered(scene.as_ref())? {
        checked(
            !frame.too_deep(),
            "Cyclic, repeated or overly deep scene node",
        )?;
        let node = scene_node(&doc, frame)?;
        let world = frame.world();
        let Some(mesh) = node.mesh() else { continue };
        checked(
            node.skin().is_none(),
            "Skinned node. Provide a static copy.",
        )?;
        let name = node.name().or_else(|| mesh.name()).unwrap_or("Part");
        let start = d.mesh.faces.len();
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
            let positions = vectors::<3>(pos, &buffers, quantized, false)?;
            let normals = p
                .get(&Semantic::Normals)
                .map(|a| vectors(a, &buffers, quantized, true))
                .transpose()?
                .unwrap_or_default();
            let tangents = p
                .get(&Semantic::Tangents)
                .map(|a| vectors(a, &buffers, quantized, true))
                .transpose()?
                .unwrap_or_default();
            let mut uv = std::array::from_fn(|_| Vec::new());
            for (i, set) in uv.iter_mut().enumerate() {
                if let Some(a) = p.get(&Semantic::TexCoords(i as u32)) {
                    *set = vectors(a, &buffers, quantized, false)?;
                }
            }
            checked(
                !p.attributes()
                    .any(|(s, _)| matches!(s,Semantic::TexCoords(i) if i>=4)),
                "Too many UV sets",
            )?;
            if uv[0].is_empty() {
                d.warn("Missing UV0. Geometry preview only.")
            }
            d.mesh.uv_sets = d.mesh.uv_sets.max(
                uv.iter()
                    .rposition(|set| !set.is_empty())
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
            GeometryPrimitive {
                world,
                positions,
                normals,
                tangents,
                uv,
                indices,
                slot,
            }
            .append(&mut d.mesh, &mut d.source)
            .map_err(bad)?;
        }
        d.finish_part(name, start);
    }
    Ok(())
}
