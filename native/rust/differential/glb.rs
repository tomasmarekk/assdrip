//! Public import diagnostics include the parser's exact error strings.
//! Exercise complete files and malformed envelopes without modifying fixtures.
use super::Cases;
use ad_import::Inputs;
use std::{
    fs,
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

const NAME: &str = "triangle.glb";

fn word(bytes: &mut [u8], at: usize, n: u32) {
    bytes[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn resize_header(bytes: &mut [u8]) {
    let n = u32::try_from(bytes.len()).unwrap();
    word(bytes, 8, n);
}

// The extra triangle in the repair case has zero area. Its three positions
// are the first 36 bytes of the padding after the real triangle.
fn triangle(size: usize, repair: bool) -> Arc<[u8]> {
    let count = if repair { 6 } else { 3 };
    let length = count * 12;
    assert!(size >= length && size.is_multiple_of(4));
    let mut json = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{size}}}],
        "bufferViews":[{{"buffer":0,"byteLength":{length}}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"type":"VEC3","count":{count},"min":[0,0,0],"max":[1,1,0]}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
        "nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#
    ).into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut header = b"glTF".to_vec();
    header.extend(2u32.to_le_bytes());
    header.extend(u32::try_from(28 + json.len() + size).unwrap().to_le_bytes());
    header.extend((json.len() as u32).to_le_bytes());
    header.extend(b"JSON");
    header.extend(json);
    header.extend((size as u32).to_le_bytes());
    header.extend(b"BIN\0");
    header.extend(
        [0., 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes),
    );
    header
        .into_iter()
        .chain(std::iter::repeat_n(0, size - 36))
        .collect()
}

fn inputs(bytes: Arc<[u8]>) -> Inputs {
    [(NAME.to_owned(), bytes)].into()
}

fn check(cases: &mut Cases, bytes: &[u8]) {
    let result = ad_import::from_inputs(NAME, inputs(bytes.into()));
    if let Ok(d) = &result {
        assert_eq!(&*d.inputs[NAME], bytes);
    }
    cases.record(result);
}

pub fn compare(dir: &Path) -> String {
    let mut cases = Cases::default();
    let valid = triangle(36, false);
    let bin = valid.len() - 36 - 8;
    let n = valid.len() as u32;
    check(&mut cases, &valid);
    assert_eq!(cases.pass, 1);
    // First keep the original declared length, then expose the same cut to
    // the chunk reader. This covers every partial header and payload byte.
    for cut in 0..valid.len() {
        let mut bytes = valid[..cut].to_vec();
        check(&mut cases, &bytes);
        if cut >= 12 {
            resize_header(&mut bytes);
            check(&mut cases, &bytes);
        }
    }
    for (offset, full) in [(4, 2), (8, n), (12, bin as u32 - 20), (bin, 36)] {
        for value in (0..=13).chain([full - 1, full, full + 1, n, u32::MAX]) {
            let mut bytes = valid.to_vec();
            word(&mut bytes, offset, value);
            check(&mut cases, &bytes);
        }
    }
    for at in [0, 16, bin + 4] {
        for tag in [
            b"glTF",
            b"JSON",
            b"BIN\0",
            b"EXT!",
            b"\0\0\0\0",
            b"\xff\x01\x02\x03",
        ] {
            let mut bytes = valid.to_vec();
            bytes[at..at + 4].copy_from_slice(tag);
            check(&mut cases, &bytes);
        }
    }
    // A length error precedes a version error. Chunk framing is checked
    // before JSON syntax. Extra bytes after a valid BIN are accepted.
    let mut pair = valid.to_vec();
    word(&mut pair, 4, 1);
    word(&mut pair, 8, n + 4);
    check(&mut cases, &pair);
    pair = valid.to_vec();
    pair[20] = b'!';
    check(&mut cases, &pair);
    word(&mut pair, bin, u32::MAX);
    check(&mut cases, &pair);
    for prefix in [&valid[..bin], &valid[..]] {
        for extra in [
            &valid[12..bin],
            &valid[bin..],
            b"\0\0\0\0JUNK",
            b"\0\0\0\0BIN\0",
            b"!",
            b"1234567",
        ] {
            let mut bytes = prefix.to_vec();
            bytes.extend(extra);
            resize_header(&mut bytes);
            check(&mut cases, &bytes);
        }
    }
    // External buffers and images remain available in a JSON-only GLB.
    let mut json = fs::read(dir.join("import/panel.gltf")).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut wrapper = valid[..20].to_vec();
    word(&mut wrapper, 12, json.len() as u32);
    wrapper.extend(&json);
    resize_header(&mut wrapper);
    for data in [json, wrapper] {
        let mut files = inputs(data.into());
        for name in ["panel.bin", "corners.png"] {
            files.insert(
                name.into(),
                fs::read(dir.join("import").join(name)).unwrap().into(),
            );
        }
        cases.record(Ok(
            ad_import::from_inputs(NAME, files).expect("external GLB resources")
        ));
    }

    let work = std::env::temp_dir().join(format!("assdrip-glb-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let path = work.join(NAME);
    let repair = triangle(72, true);
    for bytes in [
        &repair[..],
        &valid[..],
        &pair[..],
        &repair[..repair.len() - 1],
    ] {
        fs::write(&path, bytes).unwrap();
        let copy = ad_import::working_copy(&path, &AtomicBool::new(false));
        if bytes == &repair[..] {
            assert_eq!(copy.as_ref().unwrap().mesh.faces.len(), 1);
        }
        cases.record(copy);
        cases.record(ad_import::working_copy(&path, &AtomicBool::new(true)));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::remove_file(path).unwrap();
    fs::remove_dir(work).unwrap();
    assert!(cases.rejected > valid.len());
    format!("GLB accepted={}, rejected={}", cases.pass, cases.rejected)
}

#[cfg(import_counts)]
pub fn measure() {
    // All source bytes and the input map exist before the observation.
    // Warm up codec and runtime paths with the same one-triangle shape.
    drop(ad_import::from_inputs(NAME, inputs(triangle(36, false))).unwrap());
    let data = triangle(48 << 20, false);
    let files = inputs(data.clone());
    let (result, counts) = super::meter::host_sample(|| ad_import::from_inputs(NAME, files));
    let draft = result.unwrap();
    assert_eq!(draft.mesh.faces.len(), 1);
    assert_eq!(draft.mesh.positions.len(), 3);
    assert_eq!(draft.inputs[NAME], data);
    let mut mesh = Vec::new();
    ad_interchange::write_mesh(&mut mesh, &draft.mesh).unwrap();
    println!("{}", ad_interchange::sha256(&mesh));
    println!(
        "GLB BIN=48MiB Rust allocations={} reallocations={} requested_bytes={} peak_extra_bytes={}",
        counts[0], counts[1], counts[2], counts[3]
    );
}
