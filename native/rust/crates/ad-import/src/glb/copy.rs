//! Explicit, self-contained working copies for oversized static garments.
//! Re-import the generated source through the ordinary validator. Loading
//! a wardrobe never has to simplify again or consult the user's source file.
use super::*;
mod repair;
use ad_domain::kernel::gltf::copy::{
    PartSize, Primitive, Repair, Request, attribute, indices, prepare_triangles, targets,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

const GENERATOR: &str = "AssDrip working copy";
// Blood returns the exact set of choices (original, geometry, textures,
// repair). Keep the public diagnostic codes and the UI on the same mapping.
const OFFERS: [(&str, u32); 5] = [
    ("AD_COPY", 0x103),
    ("AD_COPY_GEOMETRY", 0x102),
    ("AD_COPY_TEXTURES", 0x104),
    ("AD_COPY_BOTH", 0x106),
    ("AD_REPAIR", 0x108),
];

pub fn copy_offer(code: &str) -> Option<[bool; 4]> {
    let (_, bits) = OFFERS.iter().find(|(name, _)| *name == code)?;
    Some([1, 2, 4, 8].map(|mask| bits & mask != 0))
}

const COPY_LIMIT: usize = 512 << 20;
const TARGET: usize = 150_000;

fn active(stop: &AtomicBool) -> Result<()> {
    checked(!stop.load(Ordering::Relaxed), "Import cancelled.")
}

fn images<'a>(asset: &'a codec::Asset<'_>, files: &mut Resolver) -> Result<Vec<codec::Data<'a>>> {
    checked(asset.doc.images().len() <= 128, "Too many textures")?;
    asset
        .doc
        .images()
        .map(|src| match src.source() {
            gltf::image::Source::View { view, .. } => {
                Ok(codec::Data::Embedded(slice(&asset.buffers, &view)?))
            }
            gltf::image::Source::Uri { uri, .. } => Ok(codec::Data::External(files.uri(uri)?)),
        })
        .collect()
}

fn dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()?
        .into_dimensions()
        .map_err(bad)?;
    checked(
        w > 0 && h > 0 && w <= 8192 && h <= 8192,
        "Expected an image up to 8192 px per side",
    )?;
    Ok((w, h))
}

#[derive(Default)]
struct Instances {
    nodes: Vec<usize>,
    worlds: Vec<DMat4>,
    parts: Vec<Primitive>,
    leaders: Vec<usize>,
    first_panel: usize,
}

#[derive(Default)]
struct Plan {
    scene: Option<Scene>,
    repair: Repair,
    instances: BTreeMap<usize, Instances>,
    panels: Vec<PartSize>,
}
impl Plan {
    fn inspect(
        asset: &codec::Asset<'_>,
        images: &[codec::Data<'_>],
        request: Request,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let doc = &asset.doc;
        let mut plan = Plan::default();
        let scene = active_scene(doc)?;
        if let Some(active) = &scene {
            for frame in active.inspect() {
                let frame = frame.map_err(bad)?;
                if let Some(mesh) = scene_node(doc, frame)?.mesh() {
                    plan.visit(mesh, frame.index(), frame.world())?;
                }
            }
            // Capture the active order before a recovery can replace the
            // original groups. Keep shared sections once for rejection.
            if matches!(request, Request::Opening) {
                let panels = &mut plan.panels;
                for frame in active.ordered().map_err(bad)? {
                    let Some(mesh) = scene_node(doc, frame)?.mesh() else {
                        continue;
                    };
                    let group = plan.instances.get_mut(&mesh.index()).unwrap();
                    if group.nodes[0] != frame.index() {
                        continue;
                    }
                    group.first_panel = panels.len();
                    panels.extend(group.parts.iter().map(|p| PartSize {
                        indices: p.count,
                        instances: group.nodes.len() as u32,
                        ..Default::default()
                    }));
                }
            }
        }
        if plan.repair.faces == 0 {
            // Only recover orphaned meshes when there is no active surface.
            let referenced: std::collections::HashSet<_> = doc
                .nodes()
                .filter_map(|n| n.mesh().map(|m| m.index()))
                .collect();
            plan.instances.clear();
            plan.repair = Repair::default();
            plan.repair.recover = 1;
            for mesh in doc.meshes().filter(|m| !referenced.contains(&m.index())) {
                plan.visit(mesh, plan.instances.len(), DMat4::IDENTITY)?;
            }
            checked(
                plan.repair.faces > 0,
                "No triangle surfaces in the active scene or unreferenced meshes.",
            )?;
        }
        for img in images {
            let (w, h) = dimensions(img.bytes())?;
            plan.repair.pixels += w as usize * h as usize;
        }
        plan.repair.images = images.len() as u16;
        plan.repair.rigged |= u8::from(doc.skins().len() > 0 || doc.animations().len() > 0);
        plan.scene = scene;
        plan.decide(asset, stop, request)?;
        Ok(plan)
    }
}

pub(super) fn load_textures(
    asset: &codec::Asset<'_>,
    files: &mut Resolver,
    d: &mut Draft,
    original: bool,
) -> Result<Option<Scene>> {
    let images = images(asset, files)?;
    if asset.doc.as_json().asset.generator.as_deref() == Some(GENERATOR) {
        d.warn(crate::WORKING_COPY_NOTICE);
    }
    let request = if original {
        Request::Original
    } else {
        Request::Preview
    };
    let plan = Plan::inspect(asset, &images, request, &AtomicBool::new(false))?;
    for img in images {
        d.texture(img.bytes())?;
    }
    Ok(plan.scene)
}

#[derive(Default)]
struct Pack {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Pack {
    fn reserve_view(&mut self, len: usize) -> Result<(usize, &mut [u8])> {
        let offset = self.bin.len().next_multiple_of(4);
        checked(
            len <= COPY_LIMIT.saturating_sub(offset),
            "Working copy exceeds 512 MiB",
        )?;
        self.bin.resize(offset + len, 0);
        let id = self.views.len();
        self.views
            .push(json!({"buffer":0,"byteOffset":offset,"byteLength":len}));
        Ok((id, &mut self.bin[offset..]))
    }
    fn view(&mut self, bytes: &[u8]) -> Result<usize> {
        let (id, out) = self.reserve_view(bytes.len())?;
        out.copy_from_slice(bytes);
        Ok(id)
    }
    fn accessor(&mut self, view: usize, kind: &str, count: usize) -> usize {
        let ty = if kind == "SCALAR" { 5125 } else { 5126 };
        let id = self.accessors.len();
        self.accessors
            .push(json!({"bufferView":view,"componentType":ty,"count":count,"type":kind}));
        id
    }
    fn attribute<const N: usize>(
        &mut self,
        values: &[[f32; N]],
        used: &[u32],
        bounds: &mut [f32],
    ) -> Result<usize> {
        let kind = match N {
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            _ => unreachable!(),
        };
        let (view, out) = self.reserve_view(used.len() * N * 4)?;
        attribute(values, used, bounds, out).map_err(bad)?;
        Ok(self.accessor(view, kind, used.len()))
    }
    fn primitive(
        &mut self,
        p: gltf::Primitive<'_>,
        asset: &codec::Asset<'_>,
        budget: Option<usize>,
        omit: Option<&[bool]>,
        dense: bool,
        world: DMat4,
    ) -> Result<Value> {
        let buffers = &asset.buffers;
        let quantized = asset.quantized;
        let pos = p
            .get(&Semantic::Positions)
            .ok_or_else(|| bad("No positions"))?;
        let n = pos.count();
        let positions = vectors::<3>(pos, buffers, quantized, false)?;
        let normals = p
            .get(&Semantic::Normals)
            .map(|a| vectors::<3>(a, buffers, quantized, true))
            .transpose()?;
        let uv = (0..4)
            .map(|i| {
                p.get(&Semantic::TexCoords(i))
                    .map(|a| vectors::<2>(a, buffers, quantized, false))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let mut ids = read_indices(&p, buffers, n)?;
        let mut attributes = Vec::new();
        prepare_triangles(
            &mut ids,
            &positions,
            world,
            omit,
            budget,
            meshoptimizer::SIMPLIFY_VERTEX_LOCK,
            |out, source, goal, lock| {
                // A retry reuses both the original indices and the external
                // simplifier's packed normal and UV stream.
                if attributes.is_empty() {
                    attributes.reserve_exact(n * 5);
                    for i in 0..n {
                        attributes.extend(normals.as_ref().map_or([0.; 3], |v| v[i]));
                        attributes.extend(uv[0].as_ref().map_or([0.; 2], |v| v[i]));
                    }
                }
                let mut flags =
                    meshoptimizer::SIMPLIFY_LOCK_BORDER | meshoptimizer::SIMPLIFY_PRESERVE_FOLDS;
                if dense {
                    flags |= meshoptimizer::SIMPLIFY_PERMISSIVE;
                }
                meshoptimizer::simplify_with_attributes(
                    out,
                    source,
                    source.len(),
                    positions.as_flattened(),
                    n,
                    12,
                    &attributes,
                    20,
                    &[0.04, 0.04, 0.04, 0.4, 0.4],
                    5,
                    lock,
                    goal,
                    0.05,
                    flags,
                    None,
                )
                .map_err(|e| e.to_string())
            },
        )
        .map_err(bad)?;
        drop(attributes);
        if ids.is_empty() {
            return Ok(Value::Null);
        }
        let (view, bytes) = self.reserve_view(ids.len() * 4)?;
        let used = indices(&ids, n, budget.is_none() && omit.is_none(), bytes).map_err(bad)?;
        let index = self.accessor(view, "SCALAR", ids.len());
        drop(ids);
        let mut bounds = [0f32; 6];
        let v = self.attribute(&positions, &used, &mut bounds)?;
        self.accessors[v]["min"] = json!(bounds[..3]);
        self.accessors[v]["max"] = json!(bounds[3..]);
        let mut attrs = json!({"POSITION":v});
        if let Some(ns) = normals {
            attrs["NORMAL"] = json!(self.attribute(&ns, &used, &mut [])?);
        }
        if let Some(t) = p.get(&Semantic::Tangents) {
            attrs["TANGENT"] = json!(self.attribute(
                &vectors::<4>(t, buffers, quantized, true)?,
                &used,
                &mut []
            )?);
        }
        for (i, u) in uv.into_iter().enumerate() {
            if let Some(tex) = u {
                attrs[format!("TEXCOORD_{i}")] = json!(self.attribute(&tex, &used, &mut [])?);
            }
        }
        let mut primitive = json!({"attributes":attrs,"indices":index});
        if let Some(m) = p.material().index() {
            primitive["material"] = json!(m);
        }
        Ok(primitive)
    }
}

fn pack_image(pack: &mut Pack, bytes: &[u8], max: u32) -> Result<Value> {
    let (w, h) = dimensions(bytes)?;
    let (view, mime) = if w.max(h) <= max {
        let mime = match image::guess_format(bytes).map_err(bad)? {
            image::ImageFormat::Png => "image/png",
            image::ImageFormat::Jpeg => "image/jpeg",
            _ => return Err(bad("Expected PNG or JPEG")),
        };
        (pack.view(bytes)?, mime)
    } else {
        let mut scratch = Draft::empty();
        scratch.texture(bytes)?;
        let img = scratch.textures.pop().unwrap();
        let scale = max as f64 / w.max(h) as f64;
        let small = image::imageops::resize(
            &img,
            ((w as f64 * scale).round() as u32).max(1),
            ((h as f64 * scale).round() as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
        let mut data = std::io::Cursor::new(Vec::new());
        small
            .write_to(&mut data, image::ImageFormat::Png)
            .map_err(bad)?;
        (pack.view(data.get_ref())?, "image/png")
    };
    Ok(json!({"bufferView":view,"mimeType":mime}))
}

pub fn working_copy(path: &Path, stop: &AtomicBool) -> Result<Draft> {
    working_copy_at(path, stop, TARGET)
}
pub fn working_copy_at(path: &Path, stop: &AtomicBool, target: usize) -> Result<Draft> {
    working_copy_with_progress(path, stop, target, |_, _| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyStage {
    Geometry,
    Textures,
    Validate,
}

/// Progress is based on completed primitives, image files and validation,
/// not an estimate of remaining wall time.
pub fn working_copy_with_progress(
    path: &Path,
    stop: &AtomicBool,
    target: usize,
    progress: impl FnMut(CopyStage, usize),
) -> Result<Draft> {
    checked(
        (25_000..=250_000).contains(&target),
        "Choose a target between 25,000 and 250,000 triangles.",
    )?;
    active(stop)?;
    let (files, main) = Resolver::open(path)?;
    repack(files, main, stop, target, None, progress)
}

/// Build a new project source entirely from the already imported bytes.
/// Keep texture resolution and the original face order of every retained
/// triangle. Reopening the copy never depends on detection or the original.
pub fn open_copy(main: &str, draft: &Draft, omit: &[bool], stop: &AtomicBool) -> Result<Draft> {
    checked(
        omit.len() == draft.mesh.faces.len() && omit.iter().any(|&v| v),
        "No blocked openings found.",
    )?;
    let result = repack(
        Resolver::managed(draft.inputs.clone()),
        main.to_owned(),
        stop,
        0,
        Some(omit),
        |_, _| {},
    )?;
    checked(
        result.mesh.faces.len() == omit.iter().filter(|&&b| !b).count(),
        "The source layout changed.",
    )?;
    Ok(result)
}

// A separated variant may occupy whole glTF primitives or meshes. Keep
// transforms and material indices stable, including children of empty nodes.
fn compact_meshes(scene: &mut Value) -> Result<()> {
    let meshes = scene["meshes"]
        .as_array_mut()
        .ok_or_else(|| bad("Missing meshes"))?;
    let mut ids = Vec::with_capacity(meshes.len());
    let mut kept = Vec::new();
    for mut mesh in std::mem::take(meshes) {
        let prims = mesh["primitives"]
            .as_array_mut()
            .ok_or_else(|| bad("Missing primitives"))?;
        prims.retain(|p| !p.is_null());
        ids.push((!prims.is_empty()).then_some(kept.len()));
        if !prims.is_empty() {
            kept.push(mesh);
        }
    }
    checked(!kept.is_empty(), "Choose at least one piece.")?;
    *meshes = kept;
    for node in scene["nodes"]
        .as_array_mut()
        .ok_or_else(|| bad("Missing nodes"))?
    {
        if let Some(i) = node.get("mesh").and_then(Value::as_u64) {
            match ids.get(i as usize).ok_or_else(|| bad("Invalid mesh"))? {
                Some(index) => node["mesh"] = json!(index),
                None => {
                    node.as_object_mut()
                        .ok_or_else(|| bad("Invalid node"))?
                        .remove("mesh");
                }
            }
        }
    }
    Ok(())
}

fn repack(
    files: Resolver,
    main: String,
    stop: &AtomicBool,
    target: usize,
    omit: Option<&[bool]>,
    mut progress: impl FnMut(CopyStage, usize),
) -> Result<Draft> {
    active(stop)?;
    let binary = match crate::Input::managed(&main) {
        Some(crate::Input::Glb) => true,
        Some(crate::Input::Gltf) => false,
        _ => return Err(bad("Select a GLB or glTF garment")),
    };
    let (mut scene, bin) = pack_scene(files, &main, stop, target, omit, &mut progress)?;
    if !binary {
        scene["buffers"][0]["uri"] = json!("working.bin");
    }
    let json = serde_json::to_vec(&scene).map_err(bad)?;
    drop(scene);
    let mut inputs = Inputs::new();
    if binary {
        let bytes = ad_domain::kernel::gltf::working_glb(&json, &bin).map_err(bad)?;
        drop((json, bin));
        inputs.insert(main.clone(), bytes);
    } else {
        checked(
            json.len() + bin.len() <= COPY_LIMIT,
            "Working copy exceeds 512 MiB",
        )?;
        inputs.insert(main.clone(), json.into());
        inputs.insert("working.bin".into(), bin.into());
    }
    let draft = from_inputs(&main, inputs)?;
    active(stop)?;
    progress(CopyStage::Validate, 100);
    Ok(draft)
}

// End every borrow of the document and release the resolver, input bytes,
// decoded buffers and traversal plan before allocating the output file.
fn pack_scene(
    mut files: Resolver,
    main: &str,
    stop: &AtomicBool,
    target: usize,
    omit: Option<&[bool]>,
    progress: &mut impl FnMut(CopyStage, usize),
) -> Result<(Value, Vec<u8>)> {
    let data = files.file(main)?;
    let asset = codec::load(&mut files, &data)?;
    ranges(&asset.doc, &asset.buffers)?;
    let images = images(&asset, &mut files)?;
    let request = if omit.is_some() {
        Request::Opening
    } else {
        Request::Copy
    };
    let mut plan = Plan::inspect(&asset, &images, request, stop)?;
    let doc = &asset.doc;
    let mut scene = serde_json::to_value(doc.as_json()).map_err(bad)?;
    if plan.repair.recover != 0 {
        checked(
            plan.instances.len() <= 10_000,
            "Too many unreferenced meshes.",
        )?;
        scene["nodes"] = json!(
            plan.instances
                .keys()
                .map(|i| json!({"mesh":i}))
                .collect::<Vec<_>>()
        );
        scene["scenes"] = json!([{"nodes":(0..plan.instances.len()).collect::<Vec<_>>() }]);
        scene["scene"] = json!(0);
    }
    // Skin/morph/animation accessors are not part of a static base mesh.
    // Remove their references before replacing the entire accessor table.
    scene.as_object_mut().unwrap().remove("skins");
    scene.as_object_mut().unwrap().remove("animations");
    for node in scene["nodes"]
        .as_array_mut()
        .ok_or_else(|| bad("Missing nodes"))?
    {
        node.as_object_mut().unwrap().remove("skin");
        node.as_object_mut().unwrap().remove("weights");
    }
    scene["asset"]["generator"] = json!(GENERATOR);
    if let Some(exts) = scene
        .get_mut("extensionsUsed")
        .and_then(Value::as_array_mut)
    {
        exts.retain(|e| e != "KHR_mesh_quantization" && e != "EXT_meshopt_compression");
        if exts.is_empty() {
            scene.as_object_mut().unwrap().remove("extensionsUsed");
        }
    }
    if plan.repair.geometry == 1 {
        plan.panels
            .try_reserve_exact(plan.repair.panels as usize)
            .map_err(|_| bad("Could not allocate the working copy plan"))?;
    }
    let variants = plan.variants(&asset, &mut scene, stop)?;
    let meshes = doc.meshes().collect::<Vec<_>>();
    let primitives: usize = variants
        .iter()
        .map(|&(i, _, _)| meshes[i].primitives().len())
        .sum();
    let units = primitives + images.len() + 1;
    let mut done = 0;
    progress(CopyStage::Geometry, 0);
    active(stop)?;
    if let Some(mask) = omit {
        checked(plan.scene.is_some(), "No scene")?;
        targets(&mut plan.panels, target, mask).map_err(bad)?;
        if plan.repair.recover != 0 {
            plan.panels.clear();
        }
    } else if !plan.panels.is_empty() {
        plan.measure(&asset, stop)?;
        targets(&mut plan.panels, target, &[]).map_err(bad)?;
    }
    let mut pack = Pack::default();
    // Each variant represents a disjoint group of the instances already
    // counted by inspect. Packing cannot increase that source bound.
    for (index, slot, world) in variants {
        let mesh = &meshes[index];
        let group = &plan.instances[&index];
        let parts = &group.parts;
        let mut next = group.first_panel;
        let packed = &mut scene["meshes"][slot];
        packed.as_object_mut().unwrap().remove("weights");
        for p in mesh.primitives() {
            active(stop)?;
            let i = p.index();
            if parts[i].faces == 0 {
                packed["primitives"][i] = Value::Null;
                next += usize::from(omit.is_some());
                done += 1;
                continue;
            }
            let row = plan.panels.get(next);
            next += 1;
            let part = if let (Some(mask), Some(row)) = (omit, row)
                && row.first != 0
            {
                let start = row.first as usize - 1;
                Some(
                    mask.get(start..start + parts[i].count as usize / 3)
                        .ok_or_else(|| bad("The source triangles changed"))?,
                )
            } else {
                None
            };
            packed["primitives"][i] = if omit.is_some() && row.is_some_and(|p| p.goal == 0) {
                Value::Null
            } else {
                checked(
                    parts[i].mismatch == 0,
                    "Working copies require positions with optional normals, tangents and up to four UV sets.",
                )?;
                let budget = row.filter(|_| omit.is_none()).map(|p| p.goal as usize);
                pack.primitive(p, &asset, budget, part, plan.repair.dense != 0, world)?
            };
            done += 1;
            progress(CopyStage::Geometry, done * 100 / units);
        }
    }
    compact_meshes(&mut scene)?;
    for (i, img) in images.into_iter().enumerate() {
        active(stop)?;
        progress(CopyStage::Textures, (primitives + i) * 100 / units);
        active(stop)?;
        scene["images"][i] = pack_image(&mut pack, img.bytes(), plan.repair.texture_max)?;
    }
    active(stop)?;
    progress(CopyStage::Validate, (units - 1) * 100 / units);
    active(stop)?;
    scene["accessors"] = Value::Array(pack.accessors);
    scene["bufferViews"] = Value::Array(pack.views);
    scene["buffers"] = json!([{"byteLength":pack.bin.len()}]);
    Ok((scene, pack.bin))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn studio_copy_choices_preserve_the_public_error_codes() {
        for (code, choices) in [
            ("AD_COPY", [true, true, false, false]),
            ("AD_COPY_GEOMETRY", [false, true, false, false]),
            ("AD_COPY_TEXTURES", [false, false, true, false]),
            ("AD_COPY_BOTH", [false, true, true, false]),
            ("AD_REPAIR", [false, false, false, true]),
        ] {
            assert_eq!(copy_offer(code), Some(choices));
        }
        assert_eq!(copy_offer("AD_SOURCE_DENSE"), None);
        assert_eq!(copy_offer("AD_IMPORT"), None);
    }

    #[test]
    fn only_retry_after_stretching_a_dense_panel_across_several_sections() {
        fn panel_anchors(
            positions: &[[f32; 3]],
            ids: &[u32],
            reduced: &[u32],
        ) -> Result<Option<Vec<u8>>> {
            let mut first = None;
            let mut locks = None;
            let mut work = ids.to_vec();
            prepare_triangles(
                &mut work,
                positions,
                DMat4::IDENTITY,
                None,
                Some(1),
                meshoptimizer::SIMPLIFY_VERTEX_LOCK,
                |out, source, goal, lock| {
                    assert_eq!(goal, 96);
                    if let Some(lock) = lock {
                        assert_eq!(first.as_deref(), Some(source));
                        assert!(locks.is_none());
                        locks = Some(lock.to_vec());
                    } else {
                        assert!(first.replace(source.to_vec()).is_none());
                    }
                    out[..reduced.len()].copy_from_slice(reduced);
                    Ok(reduced.len())
                },
            )
            .map_err(bad)?;
            assert!(first.is_some());
            Ok(locks)
        }

        let mut positions = Vec::new();
        let mut ids = Vec::new();
        for row in 0..=100 {
            for x in 0..=150 {
                let i = positions.len() as u32;
                positions.push([x as f32 / 150., row as f32 / 200., 0.]);
                if x < 150 && row < 100 {
                    ids.extend([i, i + 1, i + 151, i + 1, i + 152, i + 151]);
                }
            }
        }
        let mut sparse = Vec::new();
        for y in 0..24 {
            let start = 151 * y;
            sparse.extend([start, start + 100, start + 151]);
        }
        let lock = panel_anchors(&positions, &ids, &sparse).unwrap().unwrap();
        assert_eq!(lock[0], meshoptimizer::SIMPLIFY_VERTEX_LOCK);
        assert!(lock.iter().filter(|&&b| b != 0).count() < 1000);
        assert!((70..80).any(|i| lock[i] != 0));
        assert!(
            panel_anchors(&positions, &ids, &ids[..300])
                .unwrap()
                .is_none()
        );
        assert!(
            panel_anchors(&positions, &ids[..300], &sparse)
                .unwrap()
                .is_none()
        );
        // Long, intentional edges in the original are not a collapse.
        ids[..3].copy_from_slice(&sparse[..3]);
        assert!(panel_anchors(&positions, &ids, &sparse).unwrap().is_none());
    }

    #[test]
    fn working_glb_matches_the_previous_writer_for_all_alignments() {
        let json = br#"{"asset":{"version":"2.0"}}   "#;
        let binary = [0u8, 255, 17, 0, 62, 33, 17, 8, 0];
        for trailing in 0..4 {
            let text = &json[..json.len() - trailing];
            for n in 0..=binary.len() {
                let bin = &binary[..n];
                let previous = gltf::binary::Glb {
                    header: gltf::binary::Header {
                        magic: *b"glTF",
                        version: 2,
                        length: 0,
                    },
                    json: text.into(),
                    bin: Some(bin.into()),
                }
                .to_vec()
                .unwrap();
                let actual = ad_domain::kernel::gltf::working_glb(text, bin).unwrap();
                assert_eq!(&*actual, &previous);
            }
        }
    }

    #[test]
    fn removing_variants_retains_parent_transforms_and_primitive_slots() {
        let mut scene = json!({"meshes":[{"primitives":[null]},{"primitives":[null,{"material":4}]}],
            "nodes":[{"mesh":0,"children":[1],"translation":[1,2,3]},{"mesh":1}]});
        compact_meshes(&mut scene).unwrap();
        assert_eq!(scene["meshes"], json!([{"primitives":[{"material":4}]}]));
        assert_eq!(
            scene["nodes"],
            json!([{"children":[1],"translation":[1,2,3]},{"mesh":0}])
        );
    }

    #[test]
    fn dense_trim_cannot_starve_the_main_panel_and_patches() {
        let part = |faces: u32, area, instances| PartSize {
            indices: faces * 3,
            area,
            instances,
            ..Default::default()
        };
        let mut pieces = [
            part(450_000, 0.01, 2),
            part(40_000, 1., 1),
            part(150, 0.004, 1),
        ];
        targets(&mut pieces, TARGET, &[]).unwrap();
        let goals = pieces.map(|p| p.goal as usize);
        assert_eq!(&goals[1..], &[40_000, 150]);
        assert!(goals[0] > 0 && goals[0] * 2 + goals[1] + goals[2] <= TARGET);
        for (panel, expected) in [(part(850, 1., 100), 850), (part(1_000, 5., 300), 500)] {
            let mut rows = [panel];
            targets(&mut rows, TARGET, &[]).unwrap();
            assert_eq!(rows[0].goal, expected);
        }
    }

    #[test]
    fn remove_only_repeated_oriented_triangles() {
        let mut ids = vec![2, 0, 1, 1, 2, 0, 0, 1, 2, 0, 2, 1, 1, 2, 3];
        let points = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]];
        prepare_triangles(
            &mut ids,
            &points,
            DMat4::IDENTITY,
            None,
            Some(1),
            1,
            |_, _, _, _| panic!("small batch"),
        )
        .unwrap();
        assert_eq!(ids, [2, 0, 1, 0, 2, 1, 1, 2, 3]);
    }
    #[test]
    fn openings_check_the_exact_mask_before_simplification() {
        let points = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let mut ids = vec![0, 1, 2, 1, 2, 0, 0, 1, 2];
        let mut cut = |mask: &[bool]| {
            prepare_triangles(
                &mut ids,
                &points,
                DMat4::IDENTITY,
                Some(mask),
                Some(1),
                1,
                |_, _, _, _| panic!("small batch"),
            )
        };
        assert_eq!(cut(&[]), Err("The source triangles changed".into()));
        assert_eq!(
            cut(&[true; 3]),
            Err("Opening a whole material group needs a mesh editor.".into())
        );
        cut(&[true, false, false]).unwrap();
        assert_eq!(ids, [1, 2, 0]);
    }

    #[test]
    fn texture_copy_respects_aspect_ratio_and_smaller_images() {
        let mut pack = Pack::default();
        let mut original = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(32, 16, image::Rgba([1, 50, 100, 255]))
            .write_to(&mut original, image::ImageFormat::Png)
            .unwrap();
        let image = pack_image(&mut pack, original.get_ref(), 8).unwrap();
        assert_eq!(image["mimeType"], "image/png");
        assert_eq!(dimensions(&pack.bin).unwrap(), (8, 4));
        let mut pass = Pack::default();
        pack_image(&mut pass, original.get_ref(), 64).unwrap();
        assert_eq!(pass.bin, original.into_inner());
    }
}
