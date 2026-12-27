use ad_import::{Draft, from_inputs};
use glam::DVec3;
use serde_json::{Value, json};

fn sparse() -> (Value, Vec<u8>) {
    // Implicit zero first position. Sparse positions 1 and 2 have IDs with
    // a one-byte prefix and values with a separate four-byte prefix.
    let mut bytes = vec![255, 1, 2, 255, 255, 255, 255, 255];
    bytes.extend(
        [1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes),
    );
    bytes.extend([0, 0, 1, 0, 2, 0]);
    let doc = json!({
        "asset":{"version":"2.0"},
        "buffers":[{"uri":"data.bin","byteLength":bytes.len()}],
        "bufferViews":[
            {"buffer":0, "byteLength":3},
            {"buffer":0, "byteOffset":4, "byteLength":28},
            {"buffer":0, "byteOffset":32, "byteLength":6}
        ],
        "accessors":[
            {"type":"VEC3","componentType":5126,"count":3,"min":[0,0,0],"max":[1,1,0],
             "sparse":{"count":2,"indices":{"bufferView":0,"componentType":5121,"byteOffset":1},
                       "values":{"bufferView":1,"byteOffset":4}}},
            {"type":"SCALAR","componentType":5123,"count":3,"bufferView":2}
        ],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
        "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0
    });
    (doc, bytes)
}

fn load(doc: &Value, bytes: &[u8]) -> ad_interchange::Result<Draft> {
    from_inputs(
        "panel.gltf",
        [
            ("panel.gltf".into(), serde_json::to_vec(doc).unwrap().into()),
            ("data.bin".into(), bytes.into()),
        ]
        .into(),
    )
}

#[test]
fn sparse_positions_default_to_zero_and_override_only_selected_entries() {
    let (mut doc, mut data) = sparse();
    let draft = load(&doc, &data).unwrap();
    assert_eq!(draft.mesh.positions, [DVec3::ZERO, DVec3::X, DVec3::Y]);
    // The old base contains nonfinite entries. They are overridden before
    // checking finiteness. Nonfinite values still in use must fail.
    doc["accessors"][0]["bufferView"] = json!(3);
    doc["bufferViews"]
        .as_array_mut()
        .unwrap()
        .push(json!({"buffer":0, "byteOffset":40, "byteLength":44, "byteStride":16}));
    data.resize(84, 0);
    data[56..60].copy_from_slice(&f32::NAN.to_le_bytes());
    doc["buffers"][0]["byteLength"] = json!(data.len());
    assert_eq!(load(&doc, &data).unwrap().mesh, draft.mesh);
    data[40..44].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(
        load(&doc, &data).err().unwrap().detail,
        "Invalid vertex attribute value"
    );
}

#[test]
fn reject_invalid_sparse_order_sizes_and_out_of_bounds_indices() {
    let (doc, mut data) = sparse();
    for pair in [[1, 1], [2, 1], [1, 3]] {
        data[1..3].copy_from_slice(&pair);
        assert_eq!(
            load(&doc, &data).err().unwrap().detail,
            "Invalid sparse indices"
        );
    }
    data[1..3].copy_from_slice(&[1, 2]);
    for (field, value, message) in [
        ("/accessors/0/sparse/count", 4, "Invalid sparse record"),
        (
            "/accessors/0/sparse/values/byteOffset",
            5,
            "Invalid accessor range",
        ),
        (
            "/accessors/0/sparse/indices/byteOffset",
            2,
            "Invalid accessor range",
        ),
        (
            "/accessors/1/count",
            6_000_001,
            "Accessor exceeds working limit",
        ),
    ] {
        let mut bad = doc.clone();
        *bad.pointer_mut(field).unwrap() = json!(value);
        assert_eq!(load(&bad, &data).err().unwrap().detail, message);
    }
    data[36] = 3;
    assert_eq!(
        load(&doc, &data).err().unwrap().detail,
        "Invalid triangle indices"
    );
}
