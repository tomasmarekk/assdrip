use ad_import::{Draft, Inputs, from_inputs};
use glam::Vec3;
use std::sync::Arc;

const TRIANGLE: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\n";

fn load(source: &str, material: &str) -> ad_interchange::Result<Draft> {
    let inputs: Inputs = [
        ("panel.obj".into(), Arc::from(source.as_bytes())),
        ("látka.mtl".into(), Arc::from(material.as_bytes())),
    ]
    .into();
    from_inputs("panel.obj", inputs)
}

fn error(source: &str, material: &str) -> String {
    load(source, material)
        .err()
        .expect("invalid OBJ")
        .to_string()
}

#[test]
fn obj_materials_and_corner_provenance_across_batches() {
    let mut source = "\u{feff}# OBJ\nmtllib látka.mtl\nusemtl　Modrý\t\tkabát\n".to_owned();
    source.push_str("g　Část extra # ignored\n");
    source.push_str(&"vn 0 0 1\n".repeat(252));
    source.push_str("v 0 0 0\nv 2 0 0\nv 2 2 0\nv 1 1 0\nv 0 2 0\n");
    source.push_str("vt +.5 2.e-1\nf -5/1/-1 -4//-1 -3 -2 +5# tail\r\n");
    source.push_str("o\nf 1 4 5");
    let draft = load(
        &source,
        "\u{feff}Kd bad\nd bad\nnewmtl　Modrý kabát  # tail\nKd .5 .25 +1.0\nd .8",
    )
    .unwrap();
    assert_eq!(draft.materials[0].name, "Modrý kabát");
    assert_eq!(draft.materials[0].color, [0.5, 0.25, 1.0]);
    assert!(draft.warnings.iter().any(|w| w.contains("Opacity")));
    assert!(draft.warnings.iter().any(|w| w.contains("Missing UV0")));
    assert_eq!(draft.parts[0].name, "Část");
    assert_eq!(draft.parts[0].faces, 0..3);
    assert_eq!(draft.parts[1].name, "Part");
    assert_eq!(draft.parts[1].faces, 3..4);
    let provenance: Vec<_> = draft
        .source
        .iter()
        .map(|p| (p.polygon, p.corners))
        .collect();
    assert_eq!(
        provenance,
        [
            (0, [1, 2, 3]),
            (0, [0, 1, 3]),
            (0, [0, 3, 4]),
            (1, [5, 6, 7])
        ]
    );
    let reopened = from_inputs("panel.obj", draft.inputs.clone()).unwrap();
    assert_eq!(draft.mesh, reopened.mesh);
    assert_eq!(draft.topology_hash(), reopened.topology_hash());
}

#[test]
fn obj_smoothing_respects_groups_explicit_normals_and_part_boundaries() {
    let source =
        format!("{TRIANGLE}v 0 0 1\nvn 1 0 0\ns 7 extra\nf 1 2//1 3\nf 1 4 2\ng side\nf 1 2 3");
    let d = load(&source, "").unwrap();
    let normals: Vec<_> = d.mesh.corners.iter().map(|c| c.normal).collect();
    assert!(normals[0].abs_diff_eq((Vec3::Y + Vec3::Z).normalize(), 1e-6));
    assert_eq!(normals[1], Vec3::X);
    assert_eq!(normals[3], normals[0]);
    assert_eq!(normals[5], Vec3::Y);
    assert_eq!(normals[6], Vec3::Z);
}

#[test]
fn smoothing_labels_can_return_across_batches_and_span_many_parts() {
    let label = "ž".repeat(8192);
    let mut source = format!("{TRIANGLE}v 0 0 1\ns {label}\nf 1 2 3\ns other\n");
    source.push_str(&"f 1 2 3\n".repeat(257));
    source.push_str(&format!("s {label}\nf 1 4 2\n"));
    source.push_str(&"g next\nf 1 2 3\n".repeat(256));
    let draft = load(&source, "").unwrap();
    let normal = |face: usize| draft.mesh.corners[3 * face].normal;
    assert!(normal(0).abs_diff_eq((Vec3::Y + Vec3::Z).normalize(), 1e-6));
    assert_eq!(normal(0), normal(258));
    for i in (1..258).chain(259..515) {
        assert_eq!(normal(i), Vec3::Z);
    }
    assert_eq!(draft.parts.len(), 257);
}

#[test]
fn obj_error_precedence_preserves_source_lines_and_material_lookup() {
    for (line, detail) in [
        (
            "f / 2 3",
            "Line 6  AD_IMPORT  cannot parse integer from empty string",
        ),
        ("f -4 2 3", "Line 6  AD_IMPORT  Invalid OBJ index"),
        ("f 1/1 2 3", "Invalid OBJ index"),
        ("f 1//-1 2 3", "Invalid OBJ index"),
        ("f 1/// 2 3", "Invalid corner"),
        ("f 1 2", "Polygon needs 3 to 1024 corners"),
        ("v -inf 0 0", "Invalid number"),
        ("vt 1", "Missing number"),
        ("vn 0 0 1_2", "invalid float literal"),
        ("usemtl A\t B", "Unknown material A B"),
    ] {
        let source = format!("{TRIANGLE}\n# note\r\n{line}\nf 0 2 3");
        assert_eq!(error(&source, ""), format!("AD_IMPORT  {detail}"));
    }
    let source = format!("{TRIANGLE}mtllib látka.mtl\nf 0 2 3");
    for (mtl, detail) in [
        ("newmtl M\nnewmtl M", "Duplicate material"),
        ("newmtl M\nd", "cannot parse float from empty string"),
        ("newmtl M\nd 1 0", "invalid float literal"),
        ("newmtl M\nKd 1 2", "Missing number"),
    ] {
        assert_eq!(error(&source, mtl), format!("AD_IMPORT  {detail}"));
    }
    assert!(error(&source, "newmtl M\nmap_Kd ../unsafe.png").starts_with("AD_PATH  "));
    let huge = format!("{TRIANGLE}f {}", "1 ".repeat(1025));
    assert_eq!(error(&huge, ""), "AD_IMPORT  Polygon too large");
}
