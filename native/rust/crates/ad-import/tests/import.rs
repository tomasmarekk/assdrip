use ad_import::{from_inputs, read};
use glam::{DVec3, Vec3};
use std::path::{Path, PathBuf};
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures")
}
#[test]
fn attributes_that_overflow_the_tangent_generator_are_rejected() {
    for (x, u) in [("1e40", "1"), ("1", "1e40")] {
        let text =
            format!("v 0 0 0\nv {x} 0 0\nv 0 1 0\nvt 0 0\nvt {u} 0\nvt 0 1\nf 1/1 2/2 3/3\n");
        let result = from_inputs("x.obj", [("x.obj".into(), text.into_bytes().into())].into());
        assert!(
            matches!(result,Err(e) if e.code=="AD_IMPORT" && e.detail=="Invalid triangle attributes")
        );
    }
}
#[test]
fn same_panel_in_all_four_formats() {
    for ext in ["obj", "glb", "gltf", "fbx"] {
        let name = format!("panel.{ext}");
        let d = read(&root().join("import").join(&name)).unwrap();
        println!(
            "{ext} {:?} {:?} {:?} {:?}",
            d.parts,
            d.materials,
            d.bounds(),
            d.warnings
        );
        let (lo, hi) = d.bounds();
        assert!(lo.abs_diff_eq(DVec3::new(-0.2, 1., 0.), 0.0001));
        assert!(hi.abs_diff_eq(DVec3::new(0.2, 1.6, 0.02), 0.0001));
        assert_eq!(
            (
                d.mesh.faces.len(),
                d.mesh.corners.len(),
                d.mesh.slots,
                d.mesh.uv_sets,
                d.parts.len()
            ),
            (6, 18, 2, 1, 2)
        );
        let mut seam = vec![];
        for part in &d.parts {
            let panel = part.name == "Panel";
            if !panel {
                assert_eq!(part.name, "Badge")
            }
            assert_eq!(part.faces.len(), if panel { 4 } else { 2 });
            let mut center = DVec3::ZERO;
            for i in part.faces.clone() {
                let f = &d.mesh.faces[i];
                let mat = &d.materials[f.slot as usize];
                assert_eq!(mat.name, if panel { "Print" } else { "White" });
                let [a, b, c] = f.vertices.map(|id| d.mesh.positions[id.0 as usize]);
                assert!((b - a).cross(c - a).normalize().z > 0.99999);
                for k in 0..3 {
                    let p = d.mesh.positions[f.vertices[k].0 as usize];
                    let attr = &d.mesh.corners[3 * i + k];
                    assert!(attr.normal.dot(Vec3::Z) > 0.9999);
                    if panel {
                        assert!(attr.bitangent().dot(Vec3::Y) > 0.9999);
                        let uv = attr.uv[0];
                        if p.x.abs() < 1e-5 {
                            seam.push(uv.x.round() as i32)
                        }
                        assert!((uv.y as f64 - (1.6 - p.y) / 0.6).abs() < 0.0001);
                        let texture = &d.textures[mat.base.unwrap()];
                        assert_eq!(texture.dimensions(), (16, 16));
                        let rgb = texture.get_pixel(1, 1);
                        assert!(rgb[0] > rgb[1] && rgb[0] > rgb[2]);
                    } else {
                        center += p / 6.;
                    }
                }
            }
            if !panel {
                assert!(center.abs_diff_eq(DVec3::new(0.1, 1.45, 0.02), 0.0001));
            }
        }
        seam.sort();
        seam.dedup();
        assert_eq!(seam, [0, 1]);
        let copy = from_inputs(&name, d.inputs).unwrap();
        assert_eq!(copy.mesh, d.mesh);
    }
}
#[test]
fn embedded_gltf_buffer_and_texture_match_external_files() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let panel = read(&root().join("import/panel.gltf")).unwrap();
    let source = std::str::from_utf8(&panel.inputs["panel.gltf"]).unwrap();
    let buffer = STANDARD.encode(&panel.inputs["panel.bin"]);
    let texture = STANDARD.encode(&panel.inputs["corners.png"]);
    let load = |data: &str| {
        let json = source
            .replace(
                "panel.bin",
                &format!("data:application/octet-stream;base64,{data}"),
            )
            .replace("corners.png", &format!("data:image/png;base64,{texture}"));
        from_inputs(
            "panel.gltf",
            [("panel.gltf".into(), json.into_bytes().into())].into(),
        )
    };
    let embedded = load(&buffer).unwrap();
    assert_eq!(embedded.mesh, panel.mesh);
    assert_eq!(embedded.textures, panel.textures);
    assert!(load(&format!("{buffer}!")).is_err());
}
#[test]
fn vest_respects_topological_indices() {
    let d = read(&root().join("fixed/data/vest.obj")).unwrap();
    assert_eq!((d.mesh.positions.len(), d.mesh.faces.len()), (48, 64));
    assert_eq!(d.textures.len(), 1);
}
#[test]
fn concave_and_malformed_obj() {
    let build = |face: &str| {
        let text = format!("v 0 0 0\nv 2 0 0\nv 2 2 0\nv 1 1 0\nv 0 2 0\nf {face}\n");
        from_inputs("x.obj", [("x.obj".into(), text.into_bytes().into())].into())
    };
    let d = build("-5 -4 -3 -2 -1").unwrap();
    assert_eq!(d.mesh.faces.len(), 3);
    assert!(build("1 2 0").is_err());
    assert!(build("1 3 2 5").is_err());
}
#[test]
fn external_uris_never_follow_network_or_leave_root() {
    let dir = tempfile::tempdir().unwrap();
    let folder = root().join("import");
    let text = std::fs::read_to_string(folder.join("panel.gltf")).unwrap();
    std::fs::copy(folder.join("panel.bin"), dir.path().join("panel.bin")).unwrap();
    for uri in [
        "https://example.invalid/x.png",
        "%2E%2E%2Fx.png",
        "C%3A/x.png",
        "//machine/x",
        "con.png",
    ] {
        let p = dir.path().join("panel.gltf");
        std::fs::write(&p, text.replace("corners.png", uri)).unwrap();
        assert_eq!(read(&p).err().unwrap().code, "AD_PATH");
    }
}
