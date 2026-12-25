//! Explicit, self-contained working copies for oversized static garments.
//! Re-import the generated source through the ordinary validator. Loading
//! a wardrobe never has to simplify again or consult the user's source file.
use super::*;
mod repair;
use repair::{area_squared, counts, remove_degenerate, triangles};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

const GENERATOR: &str = "AssDrip working copy";
const COPY_LIMIT: usize = 512 << 20;
const TARGET: usize = 150_000;
const TEXTURE_MAX: u32 = 2048;
// Simplification reads one primitive at a time. Permit larger *collections*
// of panels without raising the decoded mesh or per-primitive allocation limit.
const DECODE_LIMIT: usize = 2_000_000;
const COPY_SOURCE_LIMIT: usize = 8_000_000;

fn active(stop: &AtomicBool) -> Result<()> {
    checked(!stop.load(Ordering::Relaxed), "Import cancelled.")
}

enum ImageData<'a> {
    Embedded(&'a [u8]),
    External(Arc<[u8]>),
}
impl ImageData<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Embedded(slice) => slice,
            Self::External(data) => data,
        }
    }
}
fn images<'a>(asset: &'a codec::Asset, files: &mut Resolver) -> Result<Vec<ImageData<'a>>> {
    checked(asset.doc.images().len() <= 128, "Too many textures")?;
    asset
        .doc
        .images()
        .map(|src| match src.source() {
            gltf::image::Source::View { view, .. } => {
                Ok(ImageData::Embedded(slice(&asset.buffers, &view)?))
            }
            gltf::image::Source::Uri { uri, .. } => Ok(ImageData::External(files.uri(uri)?)),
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

struct Plan {
    faces: usize,
    positions: usize,
    pixels: usize,
    instances: BTreeMap<usize, Vec<(usize, DMat4)>>,
    recover: bool,
}
impl Plan {
    fn copy_only(&self) -> bool {
        self.faces.max(self.positions) > DECODE_LIMIT
    }
    fn geometry(&self) -> bool {
        self.faces > MAX_FACES || self.positions > MAX_VERTICES
    }
    fn textures(&self) -> bool {
        self.pixels > (COPY_LIMIT / 4)
    }
    fn needed(&self) -> bool {
        self.geometry() || self.textures()
    }
    fn inspect(asset: &codec::Asset, images: &[ImageData<'_>]) -> Result<Self> {
        let doc = &asset.doc;
        let mut plan = Plan {
            faces: 0,
            positions: 0,
            pixels: 0,
            instances: BTreeMap::new(),
            recover: false,
        };
        let scene = doc.default_scene().or_else(|| doc.scenes().next());
        let mut stack: Vec<_> = scene
            .iter()
            .flat_map(|s| s.nodes())
            .map(|n| (n, DMat4::IDENTITY))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut instanced = false;
        while let Some((node, parent)) = stack.pop() {
            checked(seen.insert(node.index()), "Cyclic or repeated scene node")?;
            let local =
                DMat4::from_cols_array_2d(&node.transform().matrix().map(|r| r.map(f64::from)));
            let frame = parent * local;
            checked(
                frame.is_finite()
                    && DMat3::from_mat4(frame).determinant().abs() > 1e-18
                    && frame.row(3) == glam::DVec4::W,
                "Invalid node transform",
            )?;
            stack.extend(node.children().map(|n| (n, frame)));
            if let Some(mesh) = node.mesh() {
                let frames = plan.instances.entry(mesh.index()).or_default();
                instanced |= !frames.is_empty();
                frames.push((node.index(), frame));
                for p in mesh.primitives() {
                    let (n, faces) = counts(&p)?;
                    plan.faces += faces;
                    plan.positions += n;
                    if plan.faces.max(plan.positions) > COPY_SOURCE_LIMIT
                        || faces.max(n) > DECODE_LIMIT
                        || (plan.copy_only() && instanced)
                    {
                        return Err(Error::new(
                            "AD_SOURCE_DENSE",
                            "Too many triangles or positions to reduce safely. Split the mesh into smaller pieces.",
                        ));
                    }
                }
            }
        }
        if plan.faces == 0 {
            // Only recover orphaned meshes when there is no active surface.
            let referenced: std::collections::HashSet<_> = doc
                .nodes()
                .filter_map(|n| n.mesh().map(|m| m.index()))
                .collect();
            plan.instances.clear();
            plan.recover = true;
            for mesh in doc.meshes().filter(|m| !referenced.contains(&m.index())) {
                let id = plan.instances.len();
                plan.instances
                    .insert(mesh.index(), vec![(id, DMat4::IDENTITY)]);
                for p in mesh.primitives() {
                    let (n, faces) = counts(&p)?;
                    plan.faces += faces;
                    plan.positions += n;
                    checked(
                        plan.faces.max(plan.positions) <= DECODE_LIMIT,
                        "Too much unreferenced geometry",
                    )?;
                }
            }
            checked(
                plan.faces > 0,
                "No triangle surfaces in the active scene or unreferenced meshes.",
            )?;
        }
        for img in images {
            let (w, h) = dimensions(img.bytes())?;
            plan.pixels += w as usize * h as usize;
        }
        Ok(plan)
    }
}

// A decorative thread can have more faces than the entire garment. Mix
// surface area in the selected scene with original sampling density. Reserve
// small patches first, then redistribute unused capacity from whole panels.
#[derive(Clone, Copy)]
struct PartSize {
    faces: usize,
    area: f64,
    instances: usize,
}

fn targets(parts: &[PartSize], limit: usize) -> Vec<usize> {
    let total: usize = parts.iter().map(|p| p.faces * p.instances).sum();
    let area: f64 = parts.iter().map(|p| p.area).sum();
    if total <= limit {
        return parts.iter().map(|p| p.faces).collect();
    }
    let copies: usize = parts.iter().map(|p| p.instances).sum();
    let reserve = (limit / 5 / copies.max(1)).min(2048);
    let mut goals: Vec<_> = parts.iter().map(|p| p.faces.min(reserve)).collect();
    let mut left = limit
        - parts
            .iter()
            .zip(&goals)
            .map(|(p, g)| p.instances * g)
            .sum::<usize>();
    let by_area = left * 2 / 5;
    if area > 0. {
        for (p, g) in parts.iter().zip(&mut goals) {
            let take = (by_area as f64 * (p.area / area) / p.instances as f64).floor() as usize;
            let share = take.min(p.faces - *g).min(left / p.instances);
            *g += share;
            left -= share * p.instances;
        }
    }
    let rest = total - (limit - left);
    for (p, g) in parts.iter().zip(&mut goals) {
        *g += (p.faces - *g) * left / rest;
    }
    goals
}

// A smooth tube can collapse to two distant rings when UV seams or
// small decorations consume most of a panel's budget. Retain intermediate
// samples to let the elbows and knees bend. Only retry if the new mesh
// contains very long edges that were absent from the source.
fn panel_anchors(positions: &[[f32; 3]], ids: &[u32], reduced: &[u32]) -> Option<Vec<u8>> {
    if ids.len() < 90000 || reduced.len() >= ids.len() {
        return None;
    }
    let point = |i: u32| Vec3::from_array(positions[i as usize]);
    let (a, b) = ids.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), &i| (lo.min(point(i)), hi.max(point(i))),
    );
    let mut sides = (b - a).to_array();
    sides.sort_by(f32::total_cmp);
    let span = sides[2];
    // Long edges on broad, nearly round panels (e.g. hat brims) are
    // often intentional. Only protect elongated garment panels.
    if sides[0] > 0.32 * span || sides[1] > 0.85 * span {
        return None;
    }
    let long = |tri: &[u32], ratio: f32| {
        (0..3).any(|j| {
            point(tri[j]).distance_squared(point(tri[(j + 1) % 3])) > (span * ratio).powi(2)
        })
    };
    if span <= 0.
        || reduced
            .chunks_exact(3)
            .filter(|tri| long(tri, 0.30))
            .nth(7)
            .is_none()
        || !reduced.chunks_exact(3).any(|tri| long(tri, 0.35))
        || ids.chunks_exact(3).any(|tri| long(tri, 0.15))
    {
        return None;
    }
    let mut cells = std::collections::HashSet::new();
    let mut lock = vec![0; positions.len()];
    for &id in ids {
        let cell = ((point(id) - a) * (37. / span)).as_ivec3();
        if cells.insert(cell) {
            lock[id as usize] = meshoptimizer::SIMPLIFY_VERTEX_LOCK;
        }
    }
    Some(lock)
}

impl Plan {
    fn budgets(
        &self,
        asset: &codec::Asset,
        stop: &AtomicBool,
        target: usize,
    ) -> Result<BTreeMap<(usize, usize), usize>> {
        let mut keys = Vec::new();
        let mut parts = Vec::new();
        if self.geometry() {
            for mesh in asset.doc.meshes() {
                let Some(instances) = self.instances.get(&mesh.index()) else {
                    continue;
                };
                for p in mesh.primitives() {
                    active(stop)?;
                    if counts(&p)?.1 == 0 {
                        continue;
                    }
                    let positions = vectors::<3>(
                        p.get(&Semantic::Positions)
                            .ok_or_else(|| bad("No positions"))?,
                        &asset.buffers,
                        asset.quantized,
                        false,
                    )?;
                    let ids = triangles(&p, &asset.buffers, positions.len())?;
                    let mut area = 0.;
                    let mut faces = 0;
                    for &(_, frame) in instances {
                        let mut valid = 0;
                        for tri in ids.chunks_exact(3) {
                            let squared = area_squared(&positions, tri, frame);
                            if squared >= repair::MIN_AREA_SQUARED {
                                area += squared.sqrt();
                                valid += 1;
                            }
                        }
                        faces = faces.max(valid);
                    }
                    if faces == 0 {
                        continue;
                    }
                    checked(
                        area.is_finite() && !ids.is_empty() && ids.len().is_multiple_of(3),
                        "Invalid surface area",
                    )?;
                    parts.push(PartSize {
                        faces,
                        area,
                        instances: instances.len(),
                    });
                    keys.push((mesh.index(), p.index()));
                }
            }
        }
        Ok(keys.into_iter().zip(targets(&parts, target)).collect())
    }
}

pub(super) fn load_textures(
    asset: &codec::Asset,
    files: &mut Resolver,
    d: &mut Draft,
    original: bool,
) -> Result<()> {
    let images = images(asset, files)?;
    let plan = Plan::inspect(asset, &images)?;
    if asset.doc.as_json().asset.generator.as_deref() == Some(GENERATOR) {
        d.warn(crate::WORKING_COPY_NOTICE);
    }
    let repairs = if !original || plan.copy_only() || plan.textures() {
        plan.changes(asset, &AtomicBool::new(false))?
    } else {
        Vec::new()
    };
    if !repairs.is_empty() || plan.copy_only() || plan.textures() || (!original && plan.geometry())
    {
        let repair = !repairs.is_empty();
        let mut reason = repairs;
        if plan.geometry() {
            reason.push(format!(
                "This mesh has {} triangles and {} points.",
                plan.faces, plan.positions
            ));
        }
        if plan.textures() {
            reason.push(format!("Textures need {} MiB when decoded. Studio will reduce large images to at most 2,048 px per side.",plan.pixels.div_ceil(1<<18)));
        }
        return Err(Error::new(
            if plan.textures() && plan.geometry() {
                "AD_COPY_BOTH"
            } else if plan.textures() {
                "AD_COPY_TEXTURES"
            } else if plan.copy_only() || (repair && plan.geometry()) {
                "AD_COPY_GEOMETRY"
            } else if repair {
                "AD_REPAIR"
            } else {
                "AD_COPY"
            },
            reason.join(" "),
        ));
    }
    for img in images {
        d.texture(img.bytes())?;
    }
    Ok(())
}

// Collapse repeated calls to draw the exact same triangle within one
// primitive. Cyclic shifts preserve winding. Reversed faces, independent
// points, other material slots and intentionally stacked shells stay distinct.
fn unique_triangles(indices: &mut Vec<u32>) {
    let mut seen = std::collections::HashSet::with_capacity(indices.len() / 3);
    let mut end = 0;
    for i in (0..indices.len()).step_by(3) {
        let (a, b, c) = (indices[i], indices[i + 1], indices[i + 2]);
        let key = [a, b, c].min([b, c, a]).min([c, a, b]);
        if seen.insert(key) {
            if end != i {
                indices.copy_within(i..i + 3, end);
            }
            end += 3;
        }
    }
    indices.truncate(end);
}

#[derive(Default)]
struct Pack {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Pack {
    fn view(&mut self, bytes: &[u8]) -> Result<usize> {
        let offset = self.bin.len().next_multiple_of(4);
        checked(
            offset + bytes.len() <= COPY_LIMIT,
            "Working copy exceeds 512 MiB",
        )?;
        self.bin.resize(offset, 0);
        self.bin.extend_from_slice(bytes);
        let id = self.views.len();
        self.views
            .push(json!({"buffer":0,"byteOffset":offset,"byteLength":bytes.len()}));
        Ok(id)
    }
    fn accessor(&mut self, bytes: &[u8], kind: &str, count: usize) -> Result<usize> {
        let view = self.view(bytes)?;
        let ty = if kind == "SCALAR" { 5125 } else { 5126 };
        let id = self.accessors.len();
        self.accessors
            .push(json!({"bufferView":view,"componentType":ty,"count":count,"type":kind}));
        Ok(id)
    }
    fn attribute<const N: usize>(&mut self, values: &[[f32; N]], used: &[usize]) -> Result<usize> {
        let bytes: Vec<_> = used
            .iter()
            .flat_map(|&i| values[i])
            .flat_map(f32::to_le_bytes)
            .collect();
        let kind = match N {
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            _ => unreachable!(),
        };
        self.accessor(&bytes, kind, used.len())
    }
    fn primitive(
        &mut self,
        p: gltf::Primitive<'_>,
        asset: &codec::Asset,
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
        checked(
            n > 0
                && n <= 2_000_000
                && p.attributes().all(|(s, a)| {
                    a.count() == n
                        && matches!(
                            s,
                            Semantic::Positions
                                | Semantic::Normals
                                | Semantic::Tangents
                                | Semantic::TexCoords(_)
                                | Semantic::Colors(_)
                                | Semantic::Weights(_)
                                | Semantic::Joints(_)
                        )
                }),
            "Working copies require positions with optional normals, tangents and up to four UV sets.",
        )?;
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
        let mut ids = triangles(&p, buffers, n)?;
        if let Some(mask) = omit {
            checked(mask.len() * 3 == ids.len(), "The source triangles changed")?;
            ids = ids
                .chunks_exact(3)
                .zip(mask)
                .filter(|(_, skip)| !**skip)
                .flat_map(|(triangle, _)| triangle.iter().copied())
                .collect();
            checked(
                !ids.is_empty(),
                "Opening a whole material group needs a mesh editor.",
            )?;
        }
        remove_degenerate(&mut ids, &positions, world);
        if ids.is_empty() {
            return Ok(Value::Null);
        }
        if let Some(budget) = budget {
            let goal = budget.max(32) * 3;
            unique_triangles(&mut ids);
            if ids.len() > goal {
                let mut out = vec![0u32; ids.len()];
                let mut attr = Vec::with_capacity(n * 5);
                for i in 0..n {
                    attr.extend(normals.as_ref().map_or([0.; 3], |v| v[i]));
                    attr.extend(uv[0].as_ref().map_or([0.; 2], |v| v[i]));
                }
                // Preserve topology and material boundaries, penalize UV and
                // normal changes. Never fall back to dropping arbitrary faces.
                let mut flags =
                    meshoptimizer::SIMPLIFY_LOCK_BORDER | meshoptimizer::SIMPLIFY_PRESERVE_FOLDS;
                // Triangle soups duplicate every point at attribute seams.
                // For oversized inputs allow collapses across those splits
                // while retaining true open boundaries and the UV/normal cost.
                if dense {
                    flags |= meshoptimizer::SIMPLIFY_PERMISSIVE;
                }
                let simplify = |out: &mut [u32], lock: Option<&[u8]>| -> Result<usize> {
                    let count = meshoptimizer::simplify_with_attributes(
                        out,
                        &ids,
                        ids.len(),
                        positions.as_flattened(),
                        n,
                        12,
                        &attr,
                        20,
                        &[0.04, 0.04, 0.04, 0.4, 0.4],
                        5,
                        lock,
                        goal,
                        0.05,
                        flags,
                        None,
                    )
                    .map_err(bad)?;
                    checked(
                        count > 0 && count.is_multiple_of(3) && count <= ids.len(),
                        "Could not preserve a garment part",
                    )?;
                    Ok(count)
                };
                let mut count = simplify(&mut out, None)?;
                if let Some(lock) = panel_anchors(&positions, &ids, &out[..count]) {
                    count = simplify(&mut out, Some(&lock))?;
                }
                out.truncate(count);
                ids = out;
                remove_degenerate(&mut ids, &positions, world);
                checked(
                    !ids.is_empty(),
                    "Simplification collapsed a whole garment part",
                )?;
            }
        }
        let mut used = Vec::new();
        let mut remap = vec![u32::MAX; n];
        if budget.is_none() && omit.is_none() {
            // Keep the original order of all referenced vertices, even when
            // the first triangle encountered uses a higher source index.
            for &id in &ids {
                remap[id as usize] = 0;
            }
            for (i, mapped) in remap.iter_mut().enumerate() {
                if *mapped != u32::MAX {
                    *mapped = used.len() as u32;
                    used.push(i);
                }
            }
            for id in &mut ids {
                *id = remap[*id as usize];
            }
        } else {
            for id in &mut ids {
                let i = *id as usize;
                if remap[i] == u32::MAX {
                    remap[i] = used.len() as u32;
                    used.push(i);
                }
                *id = remap[i];
            }
        }
        let index = self.accessor(
            &ids.iter()
                .copied()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
            "SCALAR",
            ids.len(),
        )?;
        let v = self.attribute(&positions, &used)?;
        let xyz = used.iter().map(|&i| Vec3::from_array(positions[i]));
        self.accessors[v]["min"] = json!(xyz.clone().reduce(Vec3::min).unwrap().to_array());
        self.accessors[v]["max"] = json!(xyz.reduce(Vec3::max).unwrap().to_array());
        let mut attrs = json!({"POSITION":v});
        if let Some(ns) = normals {
            attrs["NORMAL"] = json!(self.attribute(&ns, &used)?);
        }
        if let Some(t) = p.get(&Semantic::Tangents) {
            attrs["TANGENT"] =
                json!(self.attribute(&vectors::<4>(t, buffers, quantized, true)?, &used)?);
        }
        for (i, u) in uv.into_iter().enumerate() {
            if let Some(tex) = u {
                attrs[format!("TEXCOORD_{i}")] = json!(self.attribute(&tex, &used)?);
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

type PrimitiveRanges = std::collections::HashMap<(usize, usize), std::ops::Range<usize>>;

// The importer visits scene nodes in depth-first order. Mesh IDs in the
// file can be in an entirely different order. Do not edit shared instances.
fn face_ranges(doc: &gltf::Document, count: usize) -> Result<PrimitiveRanges> {
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or_else(|| bad("No scene"))?;
    let mut stack: Vec<_> = scene.nodes().collect();
    stack.reverse();
    let mut seen = std::collections::HashSet::new();
    let mut ranges = PrimitiveRanges::new();
    let mut cursor = 0;
    while let Some(node) = stack.pop() {
        checked(seen.insert(node.index()), "Repeated garment node")?;
        let children: Vec<_> = node.children().collect();
        stack.extend(children.into_iter().rev());
        let Some(mesh) = node.mesh() else { continue };
        for p in mesh.primitives() {
            let n = p
                .indices()
                .or_else(|| p.get(&Semantic::Positions))
                .ok_or_else(|| bad("No positions"))?
                .count();
            let end = cursor + n / 3;
            checked(
                n.is_multiple_of(3)
                    && end <= count
                    && ranges
                        .insert((mesh.index(), p.index()), cursor..end)
                        .is_none(),
                "Opening shared mesh instances needs a separate source.",
            )?;
            cursor = end;
        }
    }
    checked(cursor == count, "The source triangles changed")?;
    Ok(ranges)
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
    mut files: Resolver,
    main: String,
    stop: &AtomicBool,
    target: usize,
    omit: Option<&[bool]>,
    mut progress: impl FnMut(CopyStage, usize),
) -> Result<Draft> {
    active(stop)?;
    let ext = main.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    checked(
        matches!(ext.as_str(), "glb" | "gltf"),
        "Select a GLB or glTF garment",
    )?;
    let data = files.file(&main)?;
    let asset = codec::load(&mut files, &data)?;
    ranges(&asset.doc, &asset.buffers)?;
    let images = images(&asset, &mut files)?;
    let plan = Plan::inspect(&asset, &images)?;
    checked(
        omit.is_some() || plan.needed() || !plan.changes(&asset, stop)?.is_empty(),
        "The source changed. Add the garment again.",
    )?;
    let doc = &asset.doc;
    let mut scene = serde_json::to_value(doc.as_json()).map_err(bad)?;
    if plan.recover {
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
    let mut ranges = PrimitiveRanges::new();
    let budgets = if let Some(mask) = omit {
        ranges = face_ranges(doc, mask.len())?;
        Default::default()
    } else {
        plan.budgets(&asset, stop, target)?
    };
    let mut pack = Pack::default();
    let mut faces = 0;
    let mut vertices = 0;
    for (index, slot, world) in variants {
        let mesh = &meshes[index];
        let packed = &mut scene["meshes"][slot];
        packed.as_object_mut().unwrap().remove("weights");
        for p in mesh.primitives() {
            active(stop)?;
            let (n, count) = counts(&p)?;
            if count == 0 {
                packed["primitives"][p.index()] = Value::Null;
                done += 1;
                continue;
            }
            vertices += n;
            faces += count;
            checked(
                faces <= COPY_SOURCE_LIMIT && vertices <= COPY_SOURCE_LIMIT,
                "Too much source geometry for a working copy",
            )?;
            let i = p.index();
            let part = omit
                .and_then(|mask| ranges.get(&(mesh.index(), i)).map(|r| &mask[r.clone()]))
                .filter(|part| part.iter().any(|&v| v));
            packed["primitives"][i] = if part.is_some_and(|mask| mask.iter().all(|&b| b)) {
                Value::Null
            } else {
                pack.primitive(
                    p,
                    &asset,
                    budgets.get(&(mesh.index(), i)).copied(),
                    part,
                    plan.copy_only(),
                    world,
                )?
            };
            done += 1;
            progress(CopyStage::Geometry, done * 100 / units);
        }
    }
    compact_meshes(&mut scene)?;
    let shrink = omit.is_none() && plan.textures();
    let mut max = if shrink { TEXTURE_MAX } else { u32::MAX };
    while shrink && (max as usize).pow(2) * doc.images().len() * 4 > 384 << 20 {
        max /= 2;
    }
    for (i, img) in images.into_iter().enumerate() {
        active(stop)?;
        progress(CopyStage::Textures, (primitives + i) * 100 / units);
        active(stop)?;
        scene["images"][i] = pack_image(&mut pack, img.bytes(), max)?;
    }
    active(stop)?;
    progress(CopyStage::Validate, (units - 1) * 100 / units);
    active(stop)?;
    scene["accessors"] = Value::Array(pack.accessors);
    scene["bufferViews"] = Value::Array(pack.views);
    scene["buffers"] = json!([{"byteLength":pack.bin.len()}]);
    let mut inputs = Inputs::new();
    if ext == "glb" {
        let glb = gltf::binary::Glb {
            header: gltf::binary::Header {
                magic: *b"glTF",
                version: 2,
                length: 0,
            },
            json: serde_json::to_vec(&scene).map_err(bad)?.into(),
            bin: Some(pack.bin.into()),
        };
        checked(
            glb.json.len() + glb.bin.as_ref().unwrap().len() + 36 <= COPY_LIMIT,
            "Working copy exceeds 512 MiB",
        )?;
        inputs.insert(main.clone(), glb.to_vec().map_err(bad)?.into());
    } else {
        scene["buffers"][0]["uri"] = json!("working.bin");
        let text = serde_json::to_vec(&scene).map_err(bad)?;
        checked(
            text.len() + pack.bin.len() <= COPY_LIMIT,
            "Working copy exceeds 512 MiB",
        )?;
        inputs.insert(main.clone(), text.into());
        inputs.insert("working.bin".into(), pack.bin.into());
    }
    drop(asset);
    drop(files);
    drop(data);
    let draft = from_inputs(&main, inputs)?;
    active(stop)?;
    progress(CopyStage::Validate, 100);
    Ok(draft)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_retry_after_stretching_a_dense_panel_across_several_sections() {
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
        let lock = panel_anchors(&positions, &ids, &sparse).unwrap();
        assert_eq!(lock[0], meshoptimizer::SIMPLIFY_VERTEX_LOCK);
        assert!(lock.iter().filter(|&&b| b != 0).count() < 1000);
        assert!((70..80).any(|i| lock[i] != 0));
        assert!(panel_anchors(&positions, &ids, &ids[..300]).is_none());
        assert!(panel_anchors(&positions, &ids[..300], &sparse).is_none());
        // Long, intentional edges in the original are not a collapse.
        ids[..3].copy_from_slice(&sparse[..3]);
        assert!(panel_anchors(&positions, &ids, &sparse).is_none());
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
        let part = |faces, area, instances| PartSize {
            faces,
            area,
            instances,
        };
        let pieces = [
            part(450_000, 0.01, 2),
            part(40_000, 1., 1),
            part(150, 0.004, 1),
        ];
        let goals = targets(&pieces, TARGET);
        assert_eq!(&goals[1..], &[40_000, 150]);
        assert!(goals[0] > 0 && goals[0] * 2 + goals[1] + goals[2] <= TARGET);
        assert_eq!(targets(&[part(850, 1., 100)], TARGET), [850]);
        assert_eq!(targets(&[part(1_000, 5., 300)], TARGET), [500]);
    }

    #[test]
    fn remove_only_repeated_oriented_triangles() {
        let mut ids = vec![2, 0, 1, 1, 2, 0, 0, 1, 2, 0, 2, 1, 1, 2, 3];
        unique_triangles(&mut ids);
        assert_eq!(ids, [2, 0, 1, 0, 2, 1, 1, 2, 3]);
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
