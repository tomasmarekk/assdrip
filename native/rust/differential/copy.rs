//! Exercise the public working-copy API against synthetic local glTF files.
//! Only write inside a new, process-specific directory.
use super::Cases;
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn compare_scene(t: &mut Cases, dir: &Path, mode: u32, ids: &[u32], instanced: bool) {
    let mut data: Vec<u8> = [
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
        [1., 1., 0.],
        [0.5, 1e-16, 0.],
    ]
    .into_iter()
    .flatten()
    .flat_map(f32::to_le_bytes)
    .collect();
    let offset = data.len();
    let size = ids.len() * 4;
    data.extend(ids.iter().copied().flat_map(u32::to_le_bytes));
    let nodes = if instanced {
        r#""nodes":[{"mesh":0},{"mesh":0,"scale":[-1,1000000,1]}],"scenes":[{"nodes":[0,1]}]"#
    } else {
        r#""nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}]"#
    };
    let len = data.len();
    let count = ids.len();
    let document = |length: usize, indices: &str, extra_view: &str, overrides: &str| {
        format!(
            r#"{{
        "asset":{{"version":"2.0"}},
        "buffers":[{{"uri":"data.bin","byteLength":{length}}}],
        "bufferViews":[
            {{"buffer":0,"byteLength":{offset}}},
            {{"buffer":0,"byteOffset":{offset},"byteLength":{size}}}{extra_view}
        ],
        "accessors":[
            {{"type":"VEC3","count":5,"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[1,1,0]}},
            {{"type":"SCALAR","count":{count},"componentType":5125,"bufferView":1{overrides}}}
        ],
        "meshes":[{{"primitives":[{{"mode":{mode},"attributes":{{"POSITION":0}}{indices}}}]}}],
        {nodes},"scene":0
    }}"#
        )
    };
    let indexed = r#","indices":1"#;
    let doc = document(len, indexed, "", "");
    let path = dir.join("copy.gltf");
    fs::write(&path, &doc).unwrap();
    fs::write(dir.join("data.bin"), &data).unwrap();
    t.record(ad_import::read(&path));
    if ids.len() <= 128 {
        t.record(ad_import::read_original(&path));
    }
    t.record(ad_import::working_copy_at(
        &path,
        &AtomicBool::new(false),
        25_000,
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), doc);
    assert_eq!(fs::read(dir.join("data.bin")).unwrap(), data);
    if mode != 4 && count == 4 {
        // With no accessor the fan/strip spans all five positions.
        let implicit = document(len, "", "", "");
        fs::write(&path, implicit).unwrap();
        let copy = ad_import::working_copy(&path, &AtomicBool::new(false));
        assert!(copy.is_ok());
        t.record(copy);

        // Replace the third index through a sparse row. The dense base
        // is deliberately out of bounds until that override is applied.
        let extra = format!(r#",{{"buffer":0,"byteOffset":{len},"byteLength":8}}"#);
        let overrides = r#","sparse":{"count":1,"indices":{"bufferView":2,"componentType":5125},
                        "values":{"bufferView":2,"byteOffset":4}}"#;
        let sparse = document(len + 8, indexed, &extra, overrides);
        fs::write(&path, sparse).unwrap();
        data[offset + 8..offset + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        data.extend(2u32.to_le_bytes());
        for value in [ids[2], 5] {
            data.truncate(len + 4);
            data.extend(value.to_le_bytes());
            fs::write(dir.join("data.bin"), &data).unwrap();
            let copy = ad_import::working_copy(&path, &AtomicBool::new(false));
            assert_eq!(copy.is_ok(), value == ids[2]);
            t.record(copy);
        }
    }
}

// The first two primitives split the same mesh along independent axes.
// The third is identical for every instance and must preserve both splits.
// The transcript includes the exact output node and accessor indices.
fn shared_panels(t: &mut Cases, dir: &Path) {
    let path = dir.join("copy.gltf");
    let mut data: Vec<_> = [
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
        [0.5, 1e-16, 0.],
        [0.5, 0., 1e-16],
    ]
    .into_iter()
    .flatten()
    .flat_map(f32::to_le_bytes)
    .collect();
    data.extend(
        [0, 1, 2, 0, 1, 3, 0, 1, 2, 0, 1, 4]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    fs::write(dir.join("data.bin"), &data).unwrap();
    for rotation in 0..8 {
        let nodes = (0..8)
            .map(|i| {
                let id = (i + rotation) % 8;
                let y = if id & 1 == 0 { 1 } else { 1000000 };
                let z = if id & 2 == 0 { 1 } else { 1000000 };
                format!(r#"{{"mesh":0,"translation":[{i},0,0],"scale":[1,{y},{z}]}}"#)
            })
            .collect::<Vec<_>>()
            .join(",");
        let doc = format!(
            r#"{{
            "asset":{{"version":"2.0"}},
            "buffers":[{{"uri":"data.bin","byteLength":108}}],
            "bufferViews":[{{"buffer":0,"byteLength":60}},{{"buffer":0,"byteOffset":60,"byteLength":48}}],
            "accessors":[
                {{"type":"VEC3","count":5,"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[1,1,1e-16]}},
                {{"type":"SCALAR","count":6,"componentType":5125,"bufferView":1}},
                {{"type":"SCALAR","count":6,"componentType":5125,"bufferView":1,"byteOffset":24}},
                {{"type":"SCALAR","count":3,"componentType":5125,"bufferView":1}}
            ],
            "meshes":[{{"primitives":[
                {{"attributes":{{"POSITION":0}},"indices":1}},
                {{"attributes":{{"POSITION":0}},"indices":2}},
                {{"attributes":{{"POSITION":0}},"indices":3}}
            ]}}],
            "nodes":[{nodes}],"scenes":[{{"nodes":[0,1,2,3,4,5,6,7]}}],"scene":0
        }}"#
        );
        fs::write(&path, &doc).unwrap();
        let copy = ad_import::working_copy(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(copy.mesh.faces.len(), 32);
        t.record(Ok(copy));
        assert_eq!(fs::read_to_string(&path).unwrap(), doc);
    }
    // The single mesh is visited before the shared mesh but occurs later
    // in the source. Earlier primitive errors must still win in file order.
    for (mismatch, later) in [("", 0u32), (r#","NORMAL":4"#, 5), ("", 5)] {
        data[84..88].copy_from_slice(&later.to_le_bytes());
        fs::write(dir.join("data.bin"), &data).unwrap();
        let doc = format!(
            r#"{{
            "asset":{{"version":"2.0"}},
            "buffers":[{{"uri":"data.bin","byteLength":108}}],
            "bufferViews":[{{"buffer":0,"byteLength":60}},{{"buffer":0,"byteOffset":60,"byteLength":48}}],
            "accessors":[
                {{"type":"VEC3","count":5,"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[1,1,1e-16]}},
                {{"type":"SCALAR","count":6,"componentType":5125,"bufferView":1}},
                {{"type":"SCALAR","count":6,"componentType":5125,"bufferView":1,"byteOffset":24}},
                {{"type":"SCALAR","count":3,"componentType":5125,"bufferView":1,"byteOffset":24}},
                {{"type":"VEC3","count":3,"componentType":5126,"bufferView":0}}
            ],
            "meshes":[{{"primitives":[
                {{"attributes":{{"POSITION":0}},"indices":1,"mode":1}},
                {{"attributes":{{"POSITION":0{mismatch}}},"indices":1}}
            ]}},{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":3}}]}}],
            "nodes":[{{"mesh":0}},{{"mesh":0,"scale":[1,1000000,1]}},{{"mesh":1}}],
            "scenes":[{{"nodes":[2,1,0]}}],"scene":0
        }}"#
        );
        fs::write(&path, &doc).unwrap();
        let preview = ad_import::read(&path);
        let copy = ad_import::working_copy(&path, &AtomicBool::new(false));
        if later == 0 {
            assert_eq!(preview.as_ref().err().unwrap().code, "AD_REPAIR");
            assert_eq!(copy.as_ref().unwrap().mesh.faces.len(), 4);
        } else {
            let expected = if mismatch.is_empty() {
                "Invalid triangle indices"
            } else {
                "Attribute count mismatch"
            };
            for result in [&preview, &copy] {
                assert_eq!(result.as_ref().err().unwrap().detail, expected);
            }
        }
        t.record(preview);
        t.record(copy);
        assert_eq!(fs::read_to_string(&path).unwrap(), doc);
    }
    assert_eq!(fs::read(dir.join("data.bin")).unwrap(), data);
}

// Every cut of a nine-point panel, through both containers. The source
// uses a single interleaved buffer and starts at a high vertex ID. The
// derived buffers must agree down to the signs of zeros in bounds and UVs.
fn openings(t: &mut Cases, binary: bool) {
    let mut data = Vec::new();
    for i in 0..9 {
        let x = (i % 3) as f32 * 0.5;
        let y = (i / 3) as f32 * 0.5;
        let z = if i % 2 == 0 { -0.0 } else { 0.0 };
        data.extend(
            [x, y, z, 0., 0., 1., 1., 0., 0., 1., x, y]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
    }
    for i in [8u32, 7, 5, 4] {
        data.extend(
            [i, i - 1, i - 4, i, i - 4, i - 3]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
    }
    assert_eq!(data.len(), 528);
    let uri = if binary { "" } else { r#""uri":"data.bin","# };
    let mut doc=format!(r#"{{
        "asset":{{"version":"2.0"}},
        "buffers":[{{{uri}"byteLength":528}}],
        "bufferViews":[
            {{"buffer":0,"byteLength":432,"byteStride":48}},
            {{"buffer":0,"byteOffset":432,"byteLength":96}}
        ],
        "accessors":[
            {{"type":"VEC3","count":9,"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[1,1,0]}},
            {{"type":"VEC3","count":9,"componentType":5126,"bufferView":0,"byteOffset":12}},
            {{"type":"VEC4","count":9,"componentType":5126,"bufferView":0,"byteOffset":24}},
            {{"type":"VEC2","count":9,"componentType":5126,"bufferView":0,"byteOffset":40}},
            {{"type":"SCALAR","count":24,"componentType":5125,"bufferView":1}}
        ],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TANGENT":2,
            "TEXCOORD_0":3,"TEXCOORD_1":3,"TEXCOORD_2":3,"TEXCOORD_3":3}},"indices":4}}]}}],
        "nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0
    }}"#).into_bytes();
    let mut inputs = ad_import::Inputs::new();
    let name = if binary { "cut.glb" } else { "cut.gltf" };
    if binary {
        doc.resize(doc.len().next_multiple_of(4), b' ');
        let mut glb = Vec::from(*b"glTF");
        glb.extend(
            [2, (doc.len() + data.len() + 28) as u32, doc.len() as u32]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        glb.extend(b"JSON");
        glb.extend(doc);
        glb.extend((data.len() as u32).to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(data);
        inputs.insert(name.into(), glb.into());
    } else {
        inputs.insert(name.into(), doc.into());
        inputs.insert("data.bin".into(), data.into());
    }
    let source = ad_import::from_inputs(name, inputs.clone()).unwrap();
    let stop = AtomicBool::new(false);
    for bits in 0..256 {
        let mask: [bool; 8] = std::array::from_fn(|i| bits & (1 << i) != 0);
        let cut = ad_import::open_copy(name, &source, &mask, &stop);
        assert_eq!(cut.is_ok(), bits != 0 && bits != 255, "mask {bits}");
        t.record(cut);
    }
    assert_eq!(inputs, source.inputs);
}

// Distinct mesh IDs in reverse document order. Removing a panel also
// exercises empty parent meshes, surviving children and compacted node IDs.
fn opening_groups(t: &mut Cases) {
    let mut bytes = [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend([0u8, 1, 2, 1, 3, 2]);
    let primitive = r#"{"attributes":{"POSITION":0},"indices":1}"#;
    let doc = format!(
        r#"{{
        "asset":{{"version":"2.0"}},
        "buffers":[{{"uri":"data.bin","byteLength":54}}],
        "bufferViews":[{{"buffer":0,"byteLength":48}},{{"buffer":0,"byteOffset":48,"byteLength":6}}],
        "accessors":[
            {{"type":"VEC3","count":4,"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[1,1,0]}},
            {{"type":"SCALAR","count":6,"componentType":5121,"bufferView":1}}
        ],
        "meshes":[{{"primitives":[{primitive}]}},{{"primitives":[{primitive},{primitive}]}}],
        "nodes":[{{"mesh":0,"translation":[2,0,0]}},{{"mesh":1,"children":[0]}}],
        "scenes":[{{"nodes":[1]}}],"scene":0
    }}"#
    );
    let mut inputs = ad_import::Inputs::new();
    inputs.insert("groups.gltf".into(), doc.into_bytes().into());
    inputs.insert("data.bin".into(), bytes.into());
    let source = ad_import::from_inputs("groups.gltf", inputs.clone()).unwrap();
    let stop = AtomicBool::new(false);
    for bits in 0..64 {
        let mask: [bool; 6] = std::array::from_fn(|i| bits & (1 << i) != 0);
        let cut = ad_import::open_copy("groups.gltf", &source, &mask, &stop);
        assert_eq!(cut.is_ok(), bits != 0 && bits != 63, "groups mask {bits}");
        t.record(cut);
    }
    assert_eq!(source.inputs, inputs);
}

// Header-only probes. A valid 8192px IHDR announces a large image but its
// short payload cannot be decoded. Copy offers must precede pixel decoding.
fn offers(t: &mut Cases, dir: &Path) {
    let path = dir.join("copy.gltf");
    let image = dir.join("image.png");
    let header = [
        137u8, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 32, 0, 0, 0, 32, 0,
        8, 2, 0, 0, 0, 253, 200, 93, 14, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 96, 96, 0,
        0, 0, 4, 0, 1, 246, 23, 56, 85, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    fs::write(&image, header).unwrap();
    let mut data: Vec<_> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    data.extend([0, 1, 2].repeat(125_001));
    let bytes = data.len();
    let indices = bytes - 36;
    for (count, pictures, repair, expected) in [
        (3, true, false, "AD_COPY_TEXTURES"),
        (indices, true, false, "AD_COPY_BOTH"),
        (indices, false, false, "AD_COPY"),
        (indices, false, true, "AD_COPY_GEOMETRY"),
        (6, false, true, "AD_REPAIR"),
        (3, true, true, "AD_IMPORT"),
    ] {
        data[38] = if repair { 0 } else { 2 };
        fs::write(dir.join("data.bin"), &data).unwrap();
        let images = if pictures {
            r#","images":[{"uri":"image.png"},{"uri":"image.png"},{"uri":"image.png"}]"#
        } else {
            ""
        };
        let doc = format!(
            r#"{{
            "asset":{{"version":"2.0"}},
            "buffers":[{{"uri":"data.bin","byteLength":{bytes}}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":{indices}}}],
            "accessors":[{{"type":"VEC3","count":3,"componentType":5126,"bufferView":0,"min":[0,0,0],"max":[1,1,0]}},
                         {{"type":"SCALAR","count":{count},"componentType":5121,"bufferView":1}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "nodes":[{{"mesh":0}},{{"mesh":0}}],"scenes":[{{"nodes":[0,1]}}],"scene":0{images}
        }}"#
        );
        fs::write(&path, &doc).unwrap();
        let result = ad_import::read(&path);
        assert_eq!(result.as_ref().err().unwrap().code, expected);
        t.record(result);
        if pictures {
            let reopened = ad_import::read_original(&path);
            assert_eq!(reopened.as_ref().err().unwrap().code, expected);
            t.record(reopened);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), doc);
    }
    assert_eq!(fs::read(&image).unwrap(), header);
    fs::remove_file(image).unwrap();
}

pub fn compare() -> String {
    let dir = std::env::temp_dir().join(format!("assdrip-copy-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut t = Cases::default();
    openings(&mut t, false);
    openings(&mut t, true);
    opening_groups(&mut t);
    shared_panels(&mut t, &dir);
    offers(&mut t, &dir);
    for instanced in [false, true] {
        for (mode, ids) in [
            (4, &[0, 1, 2, 0, 1, 0, 0, 1, 4, 2, 1, 3][..]),
            (4, &[0, 1, 4]),
            (4, &[0, 1, 5]),
            (4, &[0, 1, 2, 3]),
            (4, &[0, 1, 2]),
            (5, &[0, 1, 2, 3]),
            (6, &[0, 1, 3, 2]),
            (5, &[0, 1]),
            (6, &[0, 1, 1, 3, 2]),
        ] {
            compare_scene(&mut t, &dir, mode, ids, instanced);
        }
    }
    // Keep polygon diagnostics local to the primitive even when a later
    // batch contains the first degenerate triangle.
    for prefix in [4095, 4096, 4097] {
        let mut ids = [0, 1, 2].repeat(prefix);
        ids.extend([0, 1, 0]);
        compare_scene(&mut t, &dir, 4, &ids, true);
    }
    // Two instances straddle a 65,536-triangle page. The scaled node
    // keeps the tiny face, so each output needs a distinct accessor.
    // The last case also forces budgeting after partitioning the nodes.
    for count in [32_767, 32_768, 32_769, 125_001] {
        let mut ids = [0, 0, 1].repeat(count - 2);
        ids.extend([0, 1, 2, 0, 1, 4]);
        compare_scene(&mut t, &dir, 4, &ids, true);
    }
    {
        use ad_import::CopyStage::{Geometry, Validate};
        let stop = AtomicBool::new(false);
        let path = dir.join("copy.gltf");
        for cancel in [false, true] {
            let mut visits = Vec::new();
            let copy = ad_import::working_copy_with_progress(&path, &stop, 25_000, |stage, pct| {
                visits.push((stage, pct));
                if cancel && pct == 33 {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
            assert_eq!(copy.is_err(), cancel);
            let steps = [
                (Geometry, 0),
                (Geometry, 33),
                (Geometry, 66),
                (Validate, 66),
                (Validate, 100),
            ];
            assert_eq!(visits, steps[..if cancel { 2 } else { 5 }]);
            t.record(copy);
        }
    }
    // A dense primitive forces budget allocation and cyclic deduplication
    // without requiring a multi-gigabyte source or external data.
    let repeated = [0, 1, 2, 1, 2, 0, 0, 2, 1].repeat(83_334);
    compare_scene(&mut t, &dir, 4, &repeated, false);
    fs::remove_file(dir.join("copy.gltf")).unwrap();
    fs::remove_file(dir.join("data.bin")).unwrap();
    fs::remove_dir(dir).unwrap();
    assert!(t.pass > 0 && t.rejected > 0);
    format!(
        "copies accepted={}, rejected={}, triangles={}",
        t.pass, t.rejected, t.triangles
    )
}
