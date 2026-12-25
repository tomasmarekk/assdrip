use ad_import::{Inputs, from_inputs, working_copy};
use glam::DVec3;
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

const EXT: &str = "EXT_meshopt_compression";

fn packed() -> (Value, Vec<u8>) {
    // Interleaved quantized positions with a signed, normalized normal.
    let bytes = [
        0, 0, 0, 0, 0, 0, 127, 0, 100, 0, 0, 0, 0, 0, 127, 0, 0, 100, 0, 0, 0, 0, 127, 0,
    ];
    let cap = meshoptimizer::encode_vertex_buffer_bound(3, 8).unwrap();
    let mut raw = vec![0; cap];
    let size = meshoptimizer::encode_vertex_buffer(&mut raw, cap, &bytes, 3, 8).unwrap();
    raw.truncate(size);
    let indices = [0u32, 1, 2];
    let cap = meshoptimizer::encode_index_buffer_bound(3, 3).unwrap();
    let mut triangles = vec![0; cap];
    let len = meshoptimizer::encode_index_buffer(&mut triangles, cap, &indices, 3).unwrap();
    raw.extend_from_slice(&triangles[..len]);
    (
        json!({
            "asset":{"version":"2.0"},"extensionsUsed":[EXT,"KHR_mesh_quantization"],"extensionsRequired":[EXT,"KHR_mesh_quantization"],
            "buffers":[{"uri":"mesh.bin","byteLength":raw.len()},{"byteLength":30,"extensions":{(EXT):{"fallback":true}}}],
            "bufferViews":[
                {"buffer":1,"byteLength":24,"byteStride":8,"extensions":{(EXT):{"buffer":0,"byteLength":size,"byteStride":8,"mode":"ATTRIBUTES","count":3}}},
                {"buffer":1,"byteOffset":24,"byteLength":6,"extensions":{(EXT):{"buffer":0,"byteOffset":size,"byteLength":len,"byteStride":2,"mode":"TRIANGLES","count":3}}}],
            "accessors":[
                {"bufferView":0,"componentType":5121,"count":3,"type":"VEC3","min":[0,0,0],"max":[100,100,0]},
                {"bufferView":0,"componentType":5120,"normalized":true,"byteOffset":4,"count":3,"type":"VEC3"},
                {"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1},"indices":2}]}],
            "nodes":[{"mesh":0,"scale":[0.01,0.01,0.01]}],"scenes":[{"nodes":[0]}],"scene":0
        }),
        raw,
    )
}

fn inputs(asset: &Value, bytes: &[u8]) -> Inputs {
    Inputs::from([
        (
            "test.gltf".into(),
            serde_json::to_vec(asset).unwrap().into(),
        ),
        ("mesh.bin".into(), bytes.into()),
    ])
}

#[test]
fn compressed_accessors_keep_local_transforms_and_winding() {
    let (a, b) = packed();
    let d = from_inputs("test.gltf", inputs(&a, &b)).unwrap();
    assert_eq!(d.mesh.faces.len(), 1);
    let [x, y, z] = d.mesh.faces[0]
        .vertices
        .map(|i| d.mesh.positions[i.0 as usize]);
    assert!((y - x).cross(z - x).abs_diff_eq(DVec3::Z, 1e-6));
    assert!(d.mesh.corners.iter().all(|c| c.normal.z > 0.999));
    assert_eq!(d.inputs["mesh.bin"].as_ref(), b);
}

#[test]
fn bad_compression_and_other_required_extensions_still_fail() {
    let (a, b) = packed();
    for (field, val) in [
        ("count", json!(usize::MAX)),
        ("buffer", json!(7)),
        ("byteOffset", json!(b.len())),
        ("byteLength", json!(1)),
        ("filter", json!("UNKNOWN")),
        ("byteStride", json!(4)),
    ] {
        let mut bad = a.clone();
        bad["bufferViews"][0]["extensions"][EXT][field] = val;
        assert!(
            from_inputs("test.gltf", inputs(&bad, &b)).is_err(),
            "{field}"
        );
    }
    let mut bad = a.clone();
    bad["extensionsRequired"]
        .as_array_mut()
        .unwrap()
        .push(json!("KHR_draco_mesh_compression"));
    assert!(from_inputs("test.gltf", inputs(&bad, &b)).is_err());
    let mut bad = a;
    bad["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = json!(23);
    assert!(from_inputs("test.gltf", inputs(&bad, &b)).is_err());
}

#[test]
fn old_glossiness_material_converts_alpha_to_linear_roughness() {
    let (mut a, b) = packed();
    let ext = "KHR_materials_pbrSpecularGlossiness";
    a["extensionsRequired"]
        .as_array_mut()
        .unwrap()
        .push(json!(ext));
    a["extensionsUsed"].as_array_mut().unwrap().push(json!(ext));
    a["images"] = json!([{"uri":"gloss.png"}]);
    a["textures"] = json!([{"source":0}]);
    a["materials"] = json!([{"extensions":{(ext):{"diffuseFactor":[0.4,0.2,0.3,1.0],"diffuseTexture":{"index":0},"glossinessFactor":0.5,"specularGlossinessTexture":{"index":0}}}}]);
    a["meshes"][0]["primitives"][0]["material"] = json!(0);
    let mut files = inputs(&a, &b);
    let mut texture = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([6, 14, 251, 128]))
        .write_to(&mut texture, image::ImageFormat::Png)
        .unwrap();
    files.insert("gloss.png".into(), texture.into_inner().into());
    let d = from_inputs("test.gltf", files).unwrap();
    assert_eq!(d.materials[0].color, [0.4, 0.2, 0.3]);
    assert_eq!(d.materials[0].base, Some(0));
    let orm = &d.textures[d.materials[0].orm.unwrap()];
    assert_eq!(orm.get_pixel(0, 0).0, [255, 191, 0, 255]);
    assert!(d.warnings.iter().any(|w| w.contains("approximated")));
}

#[test]
fn cancelled_or_unneeded_copy_does_not_modify_the_source() {
    let (a, b) = packed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.gltf");
    let bytes = serde_json::to_vec(&a).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    std::fs::write(dir.path().join("mesh.bin"), b).unwrap();
    for stop in [true, false] {
        assert!(working_copy(&path, &AtomicBool::new(stop)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }
}

#[test]
fn large_collections_reduce_per_panel_without_expanding_the_original() {
    let mut bytes = Vec::new();
    for v in [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        bytes.extend(v.to_le_bytes());
    }
    // Exporters can repeat identical draws. Five separately indexed panels
    // exceed the full-detail limit but simplify to one face per panel.
    bytes.extend([0u8, 1, 2].repeat(400_001));
    let scene = json!({
        "asset":{"version":"2.0"},"buffers":[{"byteLength":bytes.len()}],
        "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":bytes.len()-36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5121,"count":1_200_003,"type":"SCALAR"}],
        "meshes":[{"primitives":vec![json!({"attributes":{"POSITION":0},"indices":1});5]}],
        "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0
    });
    let glb = gltf::binary::Glb {
        header: gltf::binary::Header {
            magic: *b"glTF",
            version: 2,
            length: 0,
        },
        json: serde_json::to_vec(&scene).unwrap().into(),
        bin: Some(bytes.into()),
    }
    .to_vec()
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("panels.glb");
    std::fs::write(&path, &glb).unwrap();
    assert_eq!(
        ad_import::read(&path).err().unwrap().code,
        "AD_COPY_GEOMETRY"
    );
    assert_eq!(
        ad_import::read_original(&path).err().unwrap().code,
        "AD_COPY_GEOMETRY"
    );
    let draft = working_copy(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(draft.mesh.faces.len(), 5);
    assert_eq!(std::fs::read(path).unwrap(), glb);
    let restored = from_inputs("panels.glb", draft.inputs).unwrap();
    assert_eq!(restored.mesh.faces, draft.mesh.faces);
}

#[test]
fn dense_glb_requires_consent_and_reopens_as_a_self_contained_source() {
    // Reuse the same small panel across many static instances. Reduction
    // must budget the expanded scene and retain the original translations.
    let mut bytes = Vec::new();
    for y in 0..=20 {
        for x in 0..=20 {
            bytes.extend(
                [x as f32 / 20., y as f32 / 20., 0.]
                    .into_iter()
                    .flat_map(f32::to_le_bytes),
            );
        }
    }
    let start = bytes.len();
    for y in 0..20u16 {
        for x in 0..20 {
            let i = x + 21 * y;
            bytes.extend(
                [i, i + 1, i + 21, i + 21, i + 1, i + 22]
                    .into_iter()
                    .flat_map(u16::to_le_bytes),
            );
        }
    }
    let nodes: Vec<_> = (0..320)
        .map(|i| json!({"mesh":0,"translation":[i as f32,0.,0.]}))
        .collect();
    let scene = json!({
        "asset":{"version":"2.0"},"buffers":[{"byteLength":bytes.len()}],
        "bufferViews":[{"buffer":0,"byteLength":start},{"buffer":0,"byteOffset":start,"byteLength":bytes.len()-start}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":441,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5123,"count":2400,"type":"SCALAR"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
        "nodes":nodes,"scenes":[{"nodes":(0..320).collect::<Vec<_>>()}],"scene":0
    });
    let glb = gltf::binary::Glb {
        header: gltf::binary::Header {
            magic: *b"glTF",
            version: 2,
            length: 0,
        },
        json: serde_json::to_vec(&scene).unwrap().into(),
        bin: Some(bytes.into()),
    }
    .to_vec()
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("panel.glb");
    std::fs::write(&path, &glb).unwrap();
    let e = ad_import::read(&path).err().unwrap();
    assert_eq!(e.code, "AD_COPY");
    assert!(e.detail.contains("256000"));
    let full = ad_import::read_original(&path).unwrap();
    assert_eq!(full.mesh.faces.len(), 256000);
    assert_eq!(full.mesh.positions.len(), 320 * 441);
    assert_eq!(&*full.inputs["panel.glb"], &glb[..]);
    let hash = full.topology_hash();
    let reopened = from_inputs("panel.glb", full.inputs).unwrap();
    assert_eq!(hash, reopened.topology_hash());
    assert!(ad_import::working_copy_at(&path, &AtomicBool::new(false), 0).is_err());
    use ad_import::{CopyStage, working_copy_with_progress};
    let mut updates = vec![];
    let fast = working_copy_with_progress(&path, &AtomicBool::new(false), 50000, |stage, n| {
        updates.push((stage, n))
    })
    .unwrap();
    assert_eq!(updates.first(), Some(&(CopyStage::Geometry, 0)));
    assert_eq!(updates.last(), Some(&(CopyStage::Validate, 100)));
    assert!(updates.windows(2).all(|p| p[0].1 <= p[1].1));
    let cancel = AtomicBool::new(false);
    let interrupted = working_copy_with_progress(&path, &cancel, 50000, |stage, _| {
        if stage == CopyStage::Validate {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    assert!(interrupted.err().unwrap().detail.contains("cancelled"));
    let draft = working_copy(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), glb);
    assert_eq!(draft.parts.len(), 320);
    assert!(draft.mesh.faces.len() <= 250_000);
    assert!(fast.mesh.faces.len() < draft.mesh.faces.len());
    assert_eq!(draft.bounds(), (DVec3::ZERO, DVec3::new(320., 1., 0.)));
    assert!(draft.warnings.iter().any(|w| w.contains("Working copy")));
    let hash = draft.topology_hash();
    let mut over = scene;
    over["nodes"] = json!(vec![json!({"mesh":0}); 2501]);
    over["scenes"][0]["nodes"] = json!((0..2501).collect::<Vec<_>>());
    let mut dense = gltf::binary::Glb::from_slice(&glb).unwrap();
    dense.json = serde_json::to_vec(&over).unwrap().into();
    std::fs::write(&path, dense.to_vec().unwrap()).unwrap();
    let error = ad_import::read(&path).err().unwrap();
    assert_eq!(error.code, "AD_SOURCE_DENSE");
    assert!(error.detail.contains("triangles"));
    drop(dir);
    let restored = from_inputs("panel.glb", draft.inputs).unwrap();
    assert_eq!(hash, restored.topology_hash());
    assert_eq!(draft.mesh.positions, restored.mesh.positions);
}
