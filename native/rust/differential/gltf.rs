use super::Cases;
use ad_import::Inputs;
use std::path::Path;

fn component(data: &mut Vec<u8>, ty: u32, x: u32) {
    match ty {
        5120 | 5121 => data.push(x as u8),
        5122 | 5123 => data.extend((x as u16).to_le_bytes()),
        5125 => data.extend(x.to_le_bytes()),
        5126 => data.extend((x as f32).to_le_bytes()),
        _ => unreachable!(),
    }
}

// Exercise a strided base, sparse-only data, dense + sparse, bad ordering,
// out-of-range indices and truncated values for each component combination.
fn inputs(ty: u32, id_type: u32, normalized: bool, quantized: bool, mode: usize) -> Inputs {
    let mut data = Vec::new();
    let mut packed = Vec::new();
    for vector in [[0, 0, 0], [127, 0, 0], [0, 127, 0]] {
        let start = data.len();
        data.extend([255; 4]);
        for x in vector {
            component(&mut data, ty, x);
            if vector != [0, 0, 0] {
                component(&mut packed, ty, x);
            }
        }
        data.resize(start + 20, 255);
    }
    let indices = data.len();
    for id in [0, 1, if mode == 7 { 3 } else { 2 }] {
        component(&mut data, id_type, id);
    }
    let index_len = data.len() - indices;
    let ids = data.len().next_multiple_of(4);
    data.resize(ids + 4, 255);
    let order = match mode {
        3 => [2, 1],
        4 => [1, 1],
        5 => [1, 3],
        _ => [1, 2],
    };
    for id in order {
        component(&mut data, id_type, id);
    }
    let id_len = data.len() - ids;
    let values = data.len().next_multiple_of(4);
    data.resize(values + 4, 255);
    data.extend(packed);
    let values_len = data.len() - values - usize::from(mode == 6);
    let vectors = data.len().next_multiple_of(4);
    data.resize(vectors, 0);
    for _ in 0..3 {
        data.extend(
            [0., 0., 1., 1., 0., 0., -1.]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
    }
    let nodes = match mode {
        1 => {
            r#"[{"translation":[1,2,-3],"scale":[-1,2,0.75],"children":[1]},{"rotation":[0,0,0.6,0.8],"mesh":0}]"#
        }
        2 => r#"[{"matrix":[0.5,-0.3,0.2,0,0,1.4,0,0,0,0,1,0,0.5,0.25,1.3,1],"mesh":0}]"#,
        _ => r#"[{"mesh":0}]"#,
    };

    let extension = if quantized {
        r#""extensionsUsed":["KHR_mesh_quantization"],"extensionsRequired":["KHR_mesh_quantization"],"#
    } else {
        ""
    };
    let base = if mode == 1 {
        ""
    } else {
        r#""bufferView":0,"byteOffset":4,"#
    };
    let sparse = if mode == 0 {
        String::new()
    } else {
        format!(
            r#""sparse":{{"count":2,"indices":{{"bufferView":2,"byteOffset":4,"componentType":{id_type}}},"values":{{"bufferView":3,"byteOffset":4}}}},"#
        )
    };
    let len = data.len();
    let document = format!(
        r#"{{
        "asset":{{"version":"2.0"}},{extension}
        "buffers":[{{"uri":"data.bin","byteLength":{len}}}],
        "bufferViews":[
            {{"buffer":0,"byteLength":60,"byteStride":20}},
            {{"buffer":0,"byteOffset":{indices},"byteLength":{index_len}}},
            {{"buffer":0,"byteOffset":{ids},"byteLength":{id_len}}},
            {{"buffer":0,"byteOffset":{values},"byteLength":{values_len}}},
            {{"buffer":0,"byteOffset":{vectors},"byteLength":84,"byteStride":28}}
        ],
        "accessors":[
            {{{base}{sparse}"type":"VEC3","count":3,"componentType":{ty},"normalized":{normalized},"min":[0,0,0],"max":[127,127,0]}},
            {{"type":"SCALAR","count":3,"componentType":{id_type},"bufferView":1}},
            {{"type":"VEC3","count":3,"componentType":5126,"bufferView":4}},
            {{"type":"VEC4","count":3,"componentType":5126,"bufferView":4,"byteOffset":12}}
        ],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":2,"TANGENT":3}},"indices":1}}]}}],
        "nodes":{nodes},"scenes":[{{"nodes":[0]}}],"scene":0
    }}"#
    );
    [
        ("accessors.gltf".into(), document.into_bytes().into()),
        ("data.bin".into(), data.into()),
    ]
    .into()
}

// The copy plan consumes the last sibling first. Geometry is emitted
// from the first sibling, with the original 128-edge limit. Include
// malformed siblings to exercise precedence across primitive validation.
fn scenes(t: &mut Cases) {
    let base = inputs(5126, 5123, false, false, 0);
    let name = "accessors.gltf";
    let original = std::str::from_utf8(&base[name]).unwrap();
    let mut run = |nodes: &str, roots: &str, invalid: bool| {
        let mut files = base.clone();
        let mut scene = original.replace(
            r#""nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0"#,
            &format!(r#""nodes":[{nodes}],"scenes":[{{"nodes":[{roots}]}}],"scene":0"#),
        );
        assert_ne!(scene, original);
        if invalid {
            scene = scene.replace(
                r#""type":"SCALAR","count":3"#,
                r#""type":"SCALAR","count":2"#,
            );
        }
        files.insert(name.into(), scene.into_bytes().into());
        let result = ad_import::from_inputs(name, files);
        if invalid {
            let error = result.as_ref().err().unwrap();
            assert_eq!(error.detail, "Invalid triangle count");
        }
        t.record(result);
    };
    run(
        r#"{"children":[1,2],"translation":[1,2,3]},{"mesh":0,"name":"A"},{"mesh":0,"name":"B"},{"mesh":0,"name":"C","scale":[-1,2,3]}"#,
        "0,3",
        false,
    );
    run(r#"{"mesh":0},{"children":[1],"scale":[0,0,0]}"#, "0", false);
    run(
        r#"{"children":[1]},{"children":[0]},{"mesh":0}"#,
        "0,2",
        false,
    );
    run(r#"{"children":[1,1]},{"mesh":0}"#, "0", false);
    run(r#"{"mesh":0},{"mesh":0}"#, "0,1,1", false);
    run(r#"{"scale":[0,1,1]},{"mesh":0}"#, "0,1", true);
    run(r#"{"children":[0]},{"mesh":0}"#, "0,1", true);
    run(r#"{"mesh":0},{"scale":[1,0,1]}"#, "0,1", false);
    let perspective = r#"{"mesh":0},{"mesh":0,"matrix":[1,0,0,0.1,0,1,0,0,0,0,1,0,0,0,0,1]}"#;
    run(perspective, "0", false);
    run(perspective, "1", false);
    for depth in [127, 128, 129, 9_999] {
        let mut chain = String::new();
        for child in 1..=depth {
            chain.push_str(&format!(r#"{{"children":[{child}]}}, "#));
        }
        chain.push_str(r#"{"mesh":0}"#);
        run(&chain, "0", false);
    }
}

// Cross a 4096-face normalization page twice. Positions are global in the
// draft but polygon and corner IDs must restart for each primitive instance.
fn primitive_pages(t: &mut Cases) {
    const FACES: usize = 4097;
    const N: usize = FACES * 3;
    let mut data = Vec::new();
    for i in 0..FACES {
        for [u, v] in [[0., 0.], [1., 0.], [0., 1.]] {
            let x = 2. * i as f32 + u;
            data.extend([x, v, 0., u, v].into_iter().flat_map(f32::to_le_bytes));
        }
    }
    let bytes = data.len();
    let scene = format!(
        r#"{{
        "asset":{{"version":"2.0"}},
        "buffers":[{{"uri":"data.bin","byteLength":{bytes}}}],
        "bufferViews":[{{"buffer":0,"byteLength":{bytes},"byteStride":20}}],
        "accessors":[
            {{"type":"VEC3","count":{N},"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[8193,1,0]}},
            {{"type":"VEC2","count":{N},"componentType":5126,"bufferView":0,"byteOffset":12}}
        ],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"TEXCOORD_0":1,"TEXCOORD_1":1,"TEXCOORD_2":1,"TEXCOORD_3":1}}}}]}}],
        "nodes":[{{"mesh":0}},{{"mesh":0,"scale":[-1,2,1]}}],
        "scenes":[{{"nodes":[0,1]}}],"scene":0
    }}"#
    );
    let load = |data: Vec<u8>| {
        ad_import::from_inputs(
            "pages.gltf",
            [
                ("pages.gltf".into(), scene.as_bytes().into()),
                ("data.bin".into(), data.into()),
            ]
            .into(),
        )
    };
    let result = load(data.clone());
    let draft = result.as_ref().unwrap();
    assert_eq!(draft.mesh.faces.len(), 2 * FACES);
    assert_eq!(draft.mesh.uv_sets, 4);
    let f = 2 * FACES - 1;
    assert_eq!(draft.source[f].polygon, 4096);
    assert_eq!(draft.source[f].corners, [12288, 12290, 12289]);
    assert_eq!(
        draft.mesh.faces[f].vertices.map(|id| id.0),
        [24579, 24581, 24580]
    );
    t.record(result);
    data.copy_within(bytes - 60..bytes - 48, bytes - 20);
    t.record(load(data));
}

pub fn compare(dir: &Path) -> String {
    let mut t = Cases::default();
    for file in ["import/panel.glb", "import/panel.gltf"] {
        t.record(Ok(
            ad_import::read(&dir.join(file)).expect("fixture must load")
        ));
    }
    for kind in [5120, 5121, 5122, 5123, 5125, 5126] {
        for id in [5121, 5123, 5125] {
            for normalized in [false, true] {
                for quantized in [false, true] {
                    for mode in 0..8 {
                        let input = inputs(kind, id, normalized, quantized, mode);
                        t.record(ad_import::from_inputs("accessors.gltf", input));
                    }
                }
            }
        }
    }
    scenes(&mut t);
    primitive_pages(&mut t);
    // Guard against accidental rejection of the whole generated corpus.
    assert!(t.pass > 2 && t.rejected > 0);
    format!(
        "glTF accepted={}, rejected={}, triangles={}, coordinates={}",
        t.pass, t.rejected, t.triangles, t.coordinates
    )
}
