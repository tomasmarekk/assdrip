use ad_import::{Draft, from_inputs, read, working_copy};
use glam::{DVec3, Vec2};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn panel(indices: &[u16]) -> (Value, Vec<u8>) {
    let points = [
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
        [1., 1., 0.],
        [0.5, 0., 0.],
        [0.5, 1e-8, 0.],
    ];
    let mut bytes: Vec<_> = points
        .into_iter()
        .flatten()
        .flat_map(f32::to_le_bytes)
        .collect();
    bytes.extend(
        points
            .into_iter()
            .flat_map(|[u, v, _]| [u, v])
            .flat_map(f32::to_le_bytes),
    );
    bytes.extend(indices.iter().copied().flat_map(u16::to_le_bytes));
    let doc = json!({
        "asset":{"version":"2.0"},"buffers":[{"byteLength":bytes.len(),"uri":"data.bin"}],
        "bufferViews":[{"buffer":0,"byteLength":72},{"buffer":0,"byteOffset":72,"byteLength":48},
            {"buffer":0,"byteOffset":120,"byteLength":indices.len()*2}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":6,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5126,"count":6,"type":"VEC2"},
            {"bufferView":2,"componentType":5123,"count":indices.len(),"type":"SCALAR"}],
        "materials":[{"name":"Stitch"},{"name":"Linen"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"indices":2,"material":1}]}],
        "nodes":[{"mesh":0,"name":"Front","translation":[1,2,3]}],
        "scenes":[{"nodes":[0]}],"scene":0
    });
    (doc, bytes)
}

fn source(root: &Path, doc: &Value, bytes: &[u8]) -> std::path::PathBuf {
    let file = root.join("panel.gltf");
    fs::write(&file, serde_json::to_vec(doc).unwrap()).unwrap();
    fs::write(root.join("data.bin"), bytes).unwrap();
    file
}

fn accepted(doc: &Value, bytes: &[u8], details: &[&str]) -> Draft {
    let dir = tempfile::tempdir().unwrap();
    let file = source(dir.path(), doc, bytes);
    let error = read(&file).err().unwrap();
    assert_eq!(error.code, "AD_REPAIR", "{error}");
    for text in details {
        assert!(error.detail.contains(text), "{text}: {}", error.detail);
    }
    let result = working_copy(&file, &AtomicBool::new(false)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), serde_json::to_vec(doc).unwrap());
    assert_eq!(fs::read(dir.path().join("data.bin")).unwrap(), bytes);
    drop(dir);
    let restored = from_inputs("panel.gltf", result.inputs.clone()).unwrap();
    assert_eq!(result.topology_hash(), restored.topology_hash());
    assert_eq!(result.mesh.positions, restored.mesh.positions);
    assert!(
        restored
            .warnings
            .iter()
            .any(|w| w == ad_import::WORKING_COPY_NOTICE)
    );
    result
}

#[test]
fn copy_filters_only_zero_area_and_preserves_winding_uv_slots_and_thin_stitches() {
    let (doc, bytes) = panel(&[1, 2, 0, 0, 1, 4, 0, 1, 5, 1, 2, 0, 1, 1, 3]);
    let d = accepted(&doc, &bytes, &["2 zero-area triangles"]);
    assert_eq!(d.mesh.faces.len(), 3);
    assert_eq!(d.mesh.positions.len(), 4);
    assert_eq!(d.mesh.positions[0], DVec3::new(1., 2., 3.));
    assert_eq!(d.mesh.faces[0].vertices.map(|i| i.0), [1, 2, 0]);
    assert_eq!(d.mesh.faces[1].vertices.map(|i| i.0), [0, 1, 3]);
    assert_eq!(d.mesh.faces[2].vertices.map(|i| i.0), [1, 2, 0]);
    assert_eq!(d.mesh.corners[0].uv[0], Vec2::X);
    assert_eq!(d.mesh.corners[1].uv[0], Vec2::Y);
    assert!(d.mesh.faces.iter().all(|f| f.slot == 1));
    assert_eq!(d.materials[1].name, "Linen");
    assert_eq!(d.parts[0].name, "Front");
}

#[test]
fn repair_uses_world_space_tolerance_per_instance_without_losing_valid_stitches() {
    let (mut doc, bytes) = panel(&[0, 1, 2, 0, 1, 5]);
    doc["nodes"] = json!([
        {"mesh":0, "name":"Normal"},
        {"children":[2], "scale":[0.001,1,1], "translation":[1,2,3]},
        {"mesh":0, "name":"Small", "scale":[1,0.0001,1]},
        {"mesh":0, "name":"Normal again", "translation":[2,0,0]}
    ]);
    doc["scenes"][0]["nodes"] = json!([0, 1, 3]);
    let d = accepted(
        &doc,
        &bytes,
        &["1 near-zero-area triangle", "after scene transforms"],
    );
    assert_eq!(d.mesh.faces.len(), 5);
    assert_eq!(d.mesh.positions.len(), 11);
    assert_eq!(d.mesh.positions[4], DVec3::new(1., 2., 3.));
    assert_eq!(d.mesh.faces[2].vertices.map(|i| i.0), [4, 5, 6]);
    assert_eq!(d.mesh.faces[4].vertices.map(|i| i.0), [7, 8, 10]);
    assert!(d.mesh.faces.iter().all(|face| {
        let [a, b, c] = face.vertices.map(|i| d.mesh.positions[i.0 as usize]);
        (b - a).cross(c - a).length_squared() >= 1e-28
    }));
    assert_eq!(d.mesh.corners[2 * 3 + 1].uv[0], Vec2::X);
}

#[test]
fn shared_mesh_repair_keeps_the_first_matching_instance_across_pages_and_primitives() {
    // At 256 faces per node the last pair starts a new measurement page.
    // The following material must not merge groups from the first primitive.
    // Collapsed faces exercise paging without burdening the tangent generator.
    let mut ids = vec![0, 1, 2];
    ids.resize(255 * 3, 0);
    ids.extend([0, 1, 5]);
    let (mut doc, bytes) = panel(&ids);
    let mut second = doc["meshes"][0]["primitives"][0].clone();
    second["material"] = json!(0);
    second["indices"] = json!(3);
    doc["accessors"]
        .as_array_mut()
        .unwrap()
        .push(json!({"bufferView":2,"componentType":5123,"count":3,"type":"SCALAR"}));
    doc["meshes"][0]["primitives"]
        .as_array_mut()
        .unwrap()
        .push(second);
    doc["nodes"] = json!(vec![json!({"mesh":0}); 258]);
    for i in [1, 256] {
        doc["nodes"][i]["scale"] = json!([0.001, 0.0001, 1]);
    }
    doc["scenes"][0]["nodes"] = json!((0..258).collect::<Vec<_>>());
    let result = accepted(
        &doc,
        &bytes,
        &["65532 zero-area triangles", "2 near-zero-area triangles"],
    );
    let stored: Value = serde_json::from_slice(&result.inputs["panel.gltf"]).unwrap();
    assert_eq!(stored["meshes"].as_array().unwrap().len(), 2);
    assert_eq!(
        [0, 1, 256, 257].map(|i| stored["nodes"][i]["mesh"].as_u64().unwrap()),
        [0, 1, 1, 0]
    );
    assert_eq!(result.mesh.faces.len(), 258 * 3 - 2);
    assert_eq!(
        result.mesh.faces.iter().filter(|f| f.slot == 0).count(),
        258
    );
}

#[test]
fn tiny_local_triangle_is_kept_when_scene_scale_brings_it_above_tolerance() {
    let (mut doc, mut bytes) = panel(&[0, 1, 5]);
    bytes[64..68].copy_from_slice(&1e-15f32.to_le_bytes());
    let dir = tempfile::tempdir().unwrap();
    doc["nodes"][0]["translation"] = json!([0, 0, 0]);
    let file = source(dir.path(), &doc, &bytes);
    assert_eq!(read(&file).err().unwrap().code, "AD_IMPORT");
    assert!(working_copy(&file, &AtomicBool::new(false)).is_err());
    doc["nodes"][0]["scale"] = json!([1., 1e7, 1.]);
    let file = source(dir.path(), &doc, &bytes);
    assert_eq!(read(&file).unwrap().mesh.faces.len(), 1);
}

#[test]
fn static_copy_omissions_are_explicit_and_never_reshape_the_base_mesh() {
    let (mut doc, bytes) = panel(&[0, 1, 2]);
    let attrs = &mut doc["meshes"][0]["primitives"][0]["attributes"];
    attrs["TEXCOORD_3"] = json!(1);
    attrs["TEXCOORD_4"] = json!(1);
    attrs["COLOR_0"] = json!(0);
    doc["skins"] = json!([{"joints":[1]}]);
    doc["nodes"][0]["skin"] = json!(0);
    doc["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"Joint"}));
    doc["scenes"][0]["nodes"] = json!([0, 1]);
    doc["meshes"][0]["primitives"]
        .as_array_mut()
        .unwrap()
        .push(json!({"attributes":{"POSITION":0},"mode":1}));
    let d = accepted(
        &doc,
        &bytes,
        &["vertex color", "UV3", "static base mesh", "line and point"],
    );
    assert_eq!(d.mesh.faces.len(), 1);
    assert_eq!(d.mesh.uv_sets, 4);
    assert_eq!(d.mesh.corners[1].uv[3], Vec2::X);
    assert_eq!(d.mesh.positions[1], DVec3::new(2., 2., 3.));
    assert_eq!(d.mesh.skin.bones, 0);
}

#[test]
fn fans_and_strips_preserve_triangle_order() {
    for (mode, ids, expected) in [(5, [0, 1, 2, 3], [2, 1, 3]), (6, [0, 1, 3, 2], [0, 3, 2])] {
        let (mut doc, bytes) = panel(&ids);
        doc["meshes"][0]["primitives"][0]["mode"] = json!(mode);
        let d = accepted(&doc, &bytes, &["fans and strips"]);
        assert_eq!(d.mesh.faces.len(), 2);
        assert_eq!(d.mesh.faces[1].vertices.map(|i| i.0), expected);
        assert!(d.mesh.corners.iter().all(|c| c.normal.z > 0.999));
    }
}

#[test]
fn recover_unreferenced_surfaces_only_when_no_scene_geometry_exists() {
    let (mut doc, bytes) = panel(&[0, 1, 2]);
    let extra = doc["meshes"][0].clone();
    doc["meshes"].as_array_mut().unwrap().push(extra);
    let dir = tempfile::tempdir().unwrap();
    let path = source(dir.path(), &doc, &bytes);
    assert_eq!(read(&path).unwrap().mesh.faces.len(), 1);
    assert!(working_copy(&path, &AtomicBool::new(false)).is_err());
    doc["scenes"][0]["nodes"] = json!([]);
    let copy = accepted(&doc, &bytes, &["unreferenced meshes"]);
    assert_eq!(copy.mesh.positions[0], DVec3::ZERO);
    assert_eq!(copy.mesh.faces.len(), 1);
}

#[test]
fn invalid_indices_and_empty_surfaces_are_not_repairable() {
    let dir = tempfile::tempdir().unwrap();
    for ids in [&[0, 1, 2, 0, 1, 9][..], &[0, 1, 4][..], &[0, 1, 2, 3][..]] {
        let (doc, bytes) = panel(ids);
        let file = source(dir.path(), &doc, &bytes);
        assert_eq!(read(&file).err().unwrap().code, "AD_IMPORT");
        assert!(working_copy(&file, &AtomicBool::new(false)).is_err());
    }
}

#[test]
fn copy_counts_attributes_once_and_checks_them_only_after_prior_geometry() {
    let (mut doc, bytes) = panel(&[0, 1, 2]);
    doc["nodes"] = json!([{"mesh":0}, {"mesh":0, "translation":[0,0,1]}]);
    doc["scenes"][0]["nodes"] = json!([0, 1]);
    let colored = json!({"attributes":{"POSITION":0, "COLOR_0":0}, "indices":2});
    let skipped = json!({"attributes":{"POSITION":0, "COLOR_0":2}, "mode":1});
    doc["meshes"][0]["primitives"] = json!([skipped, colored]);
    let d = accepted(&doc, &bytes, &["Omit 1 vertex color", "line and point"]);
    assert_eq!(d.mesh.faces.len(), 2);

    let dir = tempfile::tempdir().unwrap();
    let mismatch = json!({"attributes":{"POSITION":0, "COLOR_0":2}, "indices":2});
    let (_, bad_indices) = panel(&[0, 1, 9]);
    doc["meshes"][0]["primitives"] = json!([colored, mismatch]);
    let path = source(dir.path(), &doc, &bad_indices);
    let earlier = read(&path).err().unwrap().detail;
    assert!(earlier.contains("Invalid triangle indices"), "{earlier}");
    doc["meshes"][0]["primitives"] = json!([mismatch, colored]);
    let path = source(dir.path(), &doc, &bad_indices);
    assert_eq!(
        read(&path).err().unwrap().detail,
        "Attribute count mismatch"
    );
}

#[test]
fn zero_count_and_missing_positions_are_distinct_even_for_lines_or_unused_meshes() {
    let dir = tempfile::tempdir().unwrap();
    for mode in [1, 4] {
        for unused in [false, true] {
            let (mut doc, bytes) = panel(&[0, 1, 2]);
            let mut empty = doc["accessors"][0].clone();
            empty["count"] = json!(0);
            doc["accessors"].as_array_mut().unwrap().push(empty);
            let mesh =
                json!({"primitives":[{"attributes":{"POSITION":3},"mode":mode,"indices":2}]});
            let id = usize::from(unused);
            doc["meshes"].as_array_mut().unwrap().insert(id, mesh);
            for missing in [false, true] {
                if missing {
                    doc["meshes"][id]["primitives"][0]["attributes"] = json!({"NORMAL":3});
                }
                let path = source(dir.path(), &doc, &bytes);
                let error = read(&path).err().unwrap().detail;
                if missing {
                    assert!(
                        error.contains(r#"attributes["POSITION"]: Missing data"#),
                        "{error}"
                    );
                } else {
                    assert_eq!(error, "Accessor exceeds working limit");
                }
                let copy = working_copy(&path, &AtomicBool::new(false)).err().unwrap();
                assert_eq!(copy.detail, error);
            }
        }
    }
}

#[test]
fn opening_cuts_follow_scene_order_before_reindexing_surviving_meshes() {
    let (mut doc, bytes) = panel(&[0, 1, 2, 1, 3, 2]);
    let front = doc["meshes"][0].clone();
    let primitive = front["primitives"][0].clone();
    doc["meshes"] = json!([front, {"primitives":[primitive,primitive]}]);
    doc["nodes"] = json!([{"mesh":0,"name":"Sleeve"},{"mesh":1,"name":"Vest","children":[0]}]);
    doc["scenes"][0]["nodes"] = json!([1]);
    let root = tempfile::tempdir().unwrap();
    let path = source(root.path(), &doc, &bytes);
    let source = read(&path).unwrap();
    let inputs = source.inputs.clone();
    let mask = [true, true, false, true, false, false];
    let stop = AtomicBool::new(false);
    let cut = ad_import::open_copy("panel.gltf", &source, &mask, &stop).unwrap();
    assert_eq!(cut.mesh.faces.len(), 3);
    assert_eq!(cut.parts[0].name, "Vest");
    assert_eq!(cut.parts[0].faces.len(), 1);
    assert_eq!(cut.parts[1].name, "Sleeve");
    assert_eq!(cut.parts[1].faces.len(), 2);
    let removed = ad_import::open_copy(
        "panel.gltf",
        &source,
        &[true, true, true, true, false, false],
        &stop,
    )
    .unwrap();
    assert_eq!(removed.parts.len(), 1);
    assert_eq!(removed.parts[0].name, "Sleeve");
    assert_eq!(removed.mesh.faces.len(), 2);
    assert_eq!(
        ad_import::open_copy("panel.gltf", &source, &mask, &AtomicBool::new(true))
            .err()
            .unwrap()
            .detail,
        "Import cancelled."
    );
    assert_eq!(source.inputs, inputs);
}

#[test]
fn opening_rejects_repeated_meshes_and_changed_source_ranges() {
    let (mut doc, bytes) = panel(&[0, 1, 2, 1, 3, 2]);
    doc["nodes"] = json!([{"mesh":0},{"mesh":0}]);
    doc["scenes"][0]["nodes"] = json!([0, 1]);
    let root = tempfile::tempdir().unwrap();
    let path = source(root.path(), &doc, &bytes);
    let mut draft = read(&path).unwrap();
    let cut = |d: &Draft| {
        ad_import::open_copy(
            "panel.gltf",
            d,
            &[true, false, false, false],
            &AtomicBool::new(false),
        )
        .err()
        .unwrap()
        .detail
    };
    assert_eq!(
        cut(&draft),
        "Opening shared mesh instances needs a separate source."
    );
    doc["scenes"][0]["nodes"] = json!([0]);
    draft.inputs.insert(
        "panel.gltf".into(),
        serde_json::to_vec(&doc).unwrap().into(),
    );
    assert_eq!(cut(&draft), "The source triangles changed");
}
