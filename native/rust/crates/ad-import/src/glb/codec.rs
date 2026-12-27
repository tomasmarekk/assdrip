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
    // The compressed view can be tiny even when its decoded size is close
    // to the entire per-document budget. Reject an unavailable allocation.
    fn storage(size: usize) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size)
            .map_err(|_| bad("Cannot allocate meshopt output"))?;
        bytes.resize(size, 0);
        Ok(bytes)
    }

    fn decode(&self, src: &[u8], length: usize) -> Result<Vec<u8>> {
        use ad_domain::kernel::gltf::stream::{self, Decoder, Filter};
        let n = self.count;
        let stride = self.byte_stride;
        let filter = self.filter.as_deref().unwrap_or("NONE");
        let process = |ids: &mut [u32]| {
            stream::process(&self.mode, filter, n, stride, length, ids).map_err(bad)
        };
        match process(&mut [])? {
            Decoder::Vertices(filter) => {
                let mut out = Self::storage(length)?;
                meshoptimizer::decode_vertex_buffer(&mut out, n, stride, src, src.len())
                    .map_err(bad)?;
                match filter {
                    Filter::Plain => (),
                    Filter::Exponential => {
                        meshoptimizer::decode_filter_exp(&mut out, n, stride).map_err(bad)?
                    }
                    Filter::Octahedral => {
                        meshoptimizer::decode_filter_oct(&mut out, n, stride).map_err(bad)?
                    }
                    Filter::Quaternion => {
                        meshoptimizer::decode_filter_quat(&mut out, n, stride).map_err(bad)?
                    }
                    Filter::Unsupported => return Err(bad("Unsupported meshopt filter or stride")),
                }
                Ok(out)
            }
            decoder => {
                // Always decode at full width. Decoding to u16 would silently
                // truncate an out-of-range index before the overflow check.
                // Preflight limits the count to six million indices.
                let mut out = Self::storage(4 * n + 3)?;
                let (start, words) = stream::index_words(&mut out).map_err(bad)?;
                if matches!(decoder, Decoder::Triangles) {
                    meshoptimizer::decode_index_buffer(words, n, src, src.len()).map_err(bad)?;
                } else {
                    meshoptimizer::decode_index_sequence(words, n, src, src.len()).map_err(bad)?;
                }
                if stride == 2 {
                    process(words)?;
                }
                if start != 0 {
                    out.copy_within(start..start + length, 0);
                }
                out.truncate(length);
                if stride == 2 {
                    out.shrink_to_fit();
                }
                Ok(out)
            }
        }
    }
}

/// A GLB view never outlives its input. External resources retain the
/// resolver's shared ownership. Each decompressed view has one owner.
pub(super) enum Data<'a> {
    Embedded(&'a [u8]),
    External(Arc<[u8]>),
    Decoded(Vec<u8>),
}

impl Data<'_> {
    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Embedded(bytes) => bytes,
            Self::External(bytes) => bytes,
            Self::Decoded(bytes) => bytes,
        }
    }
}

pub(super) struct Asset<'a> {
    pub doc: gltf::Document,
    pub buffers: Vec<Data<'a>>,
    pub quantized: bool,
}

pub(super) fn load<'a>(files: &mut Resolver, bytes: &'a [u8]) -> Result<Asset<'a>> {
    let input = ad_domain::kernel::gltf::container(bytes).map_err(bad)?;
    let mut root: gltf::json::Root =
        gltf::json::deserialize::from_slice(input.json).map_err(bad)?;
    let mut blob = input.binary;
    // The crate rejects our two extra required extensions. Remove just
    // these declarations, then run its full validator before traversing.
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
    let mut buffers = Vec::with_capacity(doc.buffers().len());
    for b in doc.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin if compressed && b.index() != 0 => {
                // URI-less placeholders are legal only for compressed views.
                buffers.push(Data::Embedded(&[]));
                continue;
            }
            gltf::buffer::Source::Bin => {
                Data::Embedded(blob.take().ok_or_else(|| bad("Missing GLB binary chunk"))?)
            }
            gltf::buffer::Source::Uri(uri) => Data::External(files.uri(uri)?),
        };
        checked(b.length() <= data.bytes().len(), "Truncated buffer")?;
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
            .bytes()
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
        buffers.push(Data::Decoded(data));
    }
    Ok(Asset {
        doc: gltf::Document::from_json(root).map_err(bad)?,
        buffers,
        quantized,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_binary_stays_in_the_original_file_and_sidecars_stay_shared() {
        let doc = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4},{"uri":"a.bin","byteLength":4}]}"#;
        let mut glb = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
        let size = doc.len().next_multiple_of(4);
        glb.extend_from_slice(&(size as u32).to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(doc);
        glb.resize(20 + size, b' ');
        glb.extend_from_slice(b"\x04\0\0\0BIN\0");
        let start = glb.len();
        glb.extend_from_slice(&[42, 0, 3, 5]);
        let total = glb.len() as u32;
        glb[8..12].copy_from_slice(&total.to_le_bytes());
        let sidecar = Arc::<[u8]>::from([1, 2, 3, 4]);
        let mut files = Resolver::managed(Inputs::from([("a.bin".into(), sidecar.clone())]));
        let loaded = load(&mut files, &glb).unwrap();
        assert_eq!(loaded.buffers.len(), 2);
        assert!(std::ptr::eq(loaded.buffers[0].bytes(), &glb[start..]));
        assert!(std::ptr::eq(loaded.buffers[1].bytes(), &*sidecar));
    }

    #[test]
    fn malformed_bin_diagnostics_match_the_external_reader() {
        let mut file = *b"glTF\x02\0\0\0\x20\0\0\0\x04\0\0\0JSON{}  \x04\0\0\0BIN\0";
        for tag in [b"JSON", b"BIN\0"] {
            file[16..20].copy_from_slice(tag);
            let expected = gltf::Gltf::from_slice_without_validation(&file)
                .unwrap_err()
                .to_string();
            let actual = load(&mut Resolver::managed(Inputs::new()), &file)
                .err()
                .unwrap();
            assert_eq!(actual.code, "AD_IMPORT");
            assert_eq!(actual.detail, expected);
        }
    }

    #[test]
    fn header_cannot_be_shorter_than_its_own_length_field() {
        let mut file = *b"glTF\x02\0\0\0\0\0\0\0";
        let mut files = Resolver::managed(Inputs::new());
        for len in 0..12 {
            file[8] = len;
            let error = load(&mut files, &file).err().unwrap();
            assert_eq!(error.code, "AD_IMPORT");
            assert_eq!(error.detail, "could not completely read the object");
        }
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn storage_refuses_an_unrepresentable_size() {
        assert_eq!(
            Stream::storage(usize::MAX).unwrap_err().detail,
            "Cannot allocate meshopt output"
        );
    }

    fn stream(mode: &str, count: usize, byte_stride: usize) -> Stream {
        Stream {
            buffer: 0,
            byte_offset: 0,
            byte_length: 0,
            byte_stride,
            count,
            mode: mode.into(),
            filter: None,
        }
    }

    #[test]
    fn filter_errors_follow_vertex_decode_but_index_layout_precedes_it() {
        let mut vertices = stream("ATTRIBUTES", 3, 4);
        vertices.filter = Some("QUATERNION".into());
        let err = meshoptimizer::decode_vertex_buffer(&mut [0; 12], 3, 4, &[], 0).unwrap_err();
        assert_eq!(
            vertices.decode(&[], 12).unwrap_err().detail,
            err.to_string()
        );
        let cap = meshoptimizer::encode_vertex_buffer_bound(3, 4).unwrap();
        let mut bytes = vec![0; cap];
        let size = meshoptimizer::encode_vertex_buffer(&mut bytes, cap, &[0; 12], 3, 4).unwrap();
        assert_eq!(
            vertices.decode(&bytes[..size], 12).unwrap_err().detail,
            "Unsupported meshopt filter or stride"
        );
        let mut indices = stream("TRIANGLES", 4, 2);
        indices.filter = Some("EXPONENTIAL".into());
        assert_eq!(
            indices.decode(&[], 7).unwrap_err().detail,
            "Invalid meshopt output length"
        );
        assert_eq!(
            indices.decode(&[], 8).unwrap_err().detail,
            "Invalid meshopt indices"
        );
        indices.filter = None;
        assert_eq!(
            indices.decode(&[], 8).unwrap_err().detail,
            "Invalid meshopt triangle count"
        );
    }

    #[test]
    fn index_sequences_keep_full_width_until_checked_for_overflow() {
        let values = [0x1234u32, 0xffff, 0x5678, 0, 0xabcd];
        let n = values.len();
        let mut bytes = [0; 64];
        for last in [0xabcdu32, 0x10000] {
            let mut ids = values;
            ids[n - 1] = last;
            let size = meshoptimizer::encode_index_sequence(&mut bytes, 64, &ids, n).unwrap();
            let src = &bytes[..size];
            let full = stream("INDICES", n, 4).decode(src, 4 * n).unwrap();
            assert_eq!(full, ids.map(u32::to_le_bytes).as_flattened());
            let short = stream("INDICES", n, 2).decode(src, 2 * n);
            if last > u16::MAX as u32 {
                assert_eq!(short.unwrap_err().detail, "Meshopt index overflow");
            } else {
                assert_eq!(short.unwrap(), [52, 18, 255, 255, 120, 86, 0, 0, 205, 171]);
            }
        }
    }
}
