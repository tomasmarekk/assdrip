//! Resolve compressed glTF views before any accessor reads. No filesystem
//! access outside the regular resolver, including optional fallback buffers.
use super::*;
use gltf::json::{Index, buffer::Buffer, validation::USize64};
use serde::Deserialize;

const MESHOPT: &str = "EXT_meshopt_compression";
const QUANTIZATION: &str = "KHR_mesh_quantization";
const DECODE_LIMIT: usize = 256 << 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stream {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: usize,
    count: usize,
    mode: String,
    filter: Option<String>,
}

impl Stream {
    fn decode(&self, src: &[u8], length: usize) -> Result<Arc<[u8]>> {
        let n = self.count;
        let stride = self.byte_stride;
        let filter = self.filter.as_deref().unwrap_or("NONE");
        checked(
            n > 0 && n.checked_mul(stride) == Some(length) && length <= DECODE_LIMIT,
            "Invalid meshopt output length",
        )?;
        match self.mode.as_str() {
            "ATTRIBUTES" => {
                checked(
                    (4..=256).contains(&stride) && stride.is_multiple_of(4),
                    "Invalid meshopt vertex stride",
                )?;
                let mut out = vec![0; length];
                meshoptimizer::decode_vertex_buffer(&mut out, n, stride, src, src.len())
                    .map_err(bad)?;
                match filter {
                    "NONE" => (),
                    "EXPONENTIAL" => {
                        meshoptimizer::decode_filter_exp(&mut out, n, stride).map_err(bad)?
                    }
                    "OCTAHEDRAL" if matches!(stride, 4 | 8) => {
                        meshoptimizer::decode_filter_oct(&mut out, n, stride).map_err(bad)?
                    }
                    "QUATERNION" if stride == 8 => {
                        meshoptimizer::decode_filter_quat(&mut out, n, stride).map_err(bad)?
                    }
                    _ => return Err(bad("Unsupported meshopt filter or stride")),
                }
                Ok(out.into())
            }
            "TRIANGLES" | "INDICES" => {
                checked(
                    matches!(stride, 2 | 4) && filter == "NONE" && n <= 6_000_000,
                    "Invalid meshopt indices",
                )?;
                let mut ids = vec![0u32; n];
                if self.mode == "TRIANGLES" {
                    checked(n.is_multiple_of(3), "Invalid meshopt triangle count")?;
                    meshoptimizer::decode_index_buffer(&mut ids, n, src, src.len()).map_err(bad)?;
                } else {
                    meshoptimizer::decode_index_sequence(&mut ids, n, src, src.len())
                        .map_err(bad)?;
                }
                let mut out = Vec::with_capacity(length);
                for i in ids {
                    checked(
                        stride == 4 || i <= u16::MAX as u32,
                        "Meshopt index overflow",
                    )?;
                    out.extend_from_slice(&i.to_le_bytes()[..stride]);
                }
                Ok(out.into())
            }
            _ => Err(bad("Unknown meshopt mode")),
        }
    }
}

pub(super) struct Asset {
    pub doc: gltf::Document,
    pub buffers: Vec<Arc<[u8]>>,
    pub quantized: bool,
}

pub(super) fn load(files: &mut Resolver, bytes: &[u8]) -> Result<Asset> {
    // The crate rejects our two extra required extensions. Remove just
    // these declarations, then run its full validator before traversing.
    let parsed = gltf::Gltf::from_slice_without_validation(bytes).map_err(bad)?;
    let mut root = parsed.document.into_json();
    let mut blob = parsed.blob.map(Arc::<[u8]>::from);
    let quantized = root.extensions_required.iter().any(|e| e == QUANTIZATION);
    let compressed = root.extensions_required.iter().any(|e| e == MESHOPT);
    root.extensions_required
        .retain(|e| e != MESHOPT && e != QUANTIZATION);
    checked(
        root.nodes.len() <= 10_000
            && root.materials.len() <= 32
            && root.buffer_views.len() <= 65_536
            && root.buffers.len() <= 256,
        "Too many scene nodes, materials or buffers",
    )?;
    for p in root.meshes.iter().flat_map(|m| &m.primitives) {
        checked(
            p.attributes
                .values()
                .all(|i| i.value() < root.accessors.len()),
            "Missing vertex accessor",
        )?;
    }
    let doc = gltf::Document::from_json(root).map_err(|e| {
        if e.to_string().contains("Unsupported extension") {
            bad(format!(
                "Export an uncompressed static copy with PNG/JPEG and up to 250,000 triangles. {e}"
            ))
        } else {
            bad(e)
        }
    })?;
    checked(
        doc.extensions_required()
            .all(|e| e == "KHR_materials_pbrSpecularGlossiness"),
        "Bake required extensions before import",
    )?;
    let mut buffers: Vec<Arc<[u8]>> = Vec::new();
    for b in doc.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin if compressed && b.index() != 0 => {
                // URI-less placeholders are legal only for compressed views.
                buffers.push(Arc::from([]));
                continue;
            }
            gltf::buffer::Source::Bin => {
                blob.take().ok_or_else(|| bad("Missing GLB binary chunk"))?
            }
            gltf::buffer::Source::Uri(uri) => files.uri(uri)?,
        };
        checked(b.length() <= data.len(), "Truncated buffer")?;
        buffers.push(data);
    }
    if !compressed {
        return Ok(Asset {
            doc,
            buffers,
            quantized,
        });
    }
    let mut root = doc.into_json();
    let mut remaining = DECODE_LIMIT;
    let originals = buffers.len();
    for view in &mut root.buffer_views {
        let parent = root.buffers[view.buffer.value()].byte_length.0;
        checked(
            view.byte_offset
                .unwrap_or_default()
                .0
                .checked_add(view.byte_length.0)
                .is_some_and(|end| end <= parent),
            "Invalid GLB view range",
        )?;
        let Some(ext) = view
            .extensions
            .as_mut()
            .and_then(|e| e.others.remove(MESHOPT))
        else {
            continue;
        };
        let spec: Stream = serde_json::from_value(ext).map_err(bad)?;
        let len = view.byte_length.0 as usize;
        checked(
            len > 0
                && len <= remaining
                && spec.buffer < originals
                && spec.byte_length > 0
                && view.byte_stride.is_none_or(|s| s.0 == spec.byte_stride),
            "Invalid or oversized meshopt view",
        )?;
        let src = buffers[spec.buffer]
            .get(..root.buffers[spec.buffer].byte_length.0 as usize)
            .and_then(|v| v.get(spec.byte_offset..))
            .and_then(|v| v.get(..spec.byte_length))
            .ok_or_else(|| bad("Truncated meshopt stream"))?;
        let data = spec.decode(src, len)?;
        remaining -= len;
        view.buffer = Index::new(buffers.len() as u32);
        view.byte_offset = None;
        root.buffers.push(Buffer {
            byte_length: USize64(len as u64),
            name: None,
            uri: None,
            extensions: None,
            extras: Default::default(),
        });
        buffers.push(data);
    }
    Ok(Asset {
        doc: gltf::Document::from_json(root).map_err(bad)?,
        buffers,
        quantized,
    })
}
