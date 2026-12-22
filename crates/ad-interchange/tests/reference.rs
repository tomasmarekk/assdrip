use ad_domain::VertexId;
use ad_interchange::*;
use glam::{DVec3, Vec3};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}
fn data(path: &str) -> Value {
    parse_json(&fs::read(examples().join(path)).unwrap()).unwrap()
}
fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        let target = to.join(file.file_name());
        if file.file_type().unwrap().is_dir() {
            copy_folder(&file.path(), &target)
        } else {
            fs::copy(file.path(), target).unwrap();
        }
    }
}

#[test]
fn skeletal_reference_versions_are_separate_from_creator_profiles() {
    let mut meta = data("fixed/data/profile.json");
    assert!(Kind::Reference.validate(&meta).is_err());
    meta["format"] = "assdrip.reference/1".into();
    meta["origin"] = "ue_fbx".into();
    meta["to_d"] = serde_json::json!([0.01, 0, 0, 0, 0, 0, 0.01, 0, 0, 0.01, 0, 0, 0, 0, 0, 1]);
    for minor in 0..=9 {
        meta["engine"] = format!("5.{minor}.1").into();
        Kind::Reference.validate(&meta).unwrap();
        assert!(Kind::Profile.validate(&meta).is_err());
    }
    meta["engine"] = "4.27.2".into();
    assert!(Kind::Reference.validate(&meta).is_err());
    meta["engine"] = "5.9.0".into();
    meta["origin"] = "ue".into();
    assert!(Kind::Reference.validate(&meta).is_err());
}

#[test]
fn contracts_match_specification() {
    // Captured from the approved specification. Ignore checkout line endings only.
    let hashes = data("contract-hashes.json");
    for k in [
        "job",
        "probe",
        "project",
        "profile",
        "clip",
        "result",
        "portability",
    ] {
        let file = format!("{k}.schema.json");
        let source = fs::read_to_string(Path::new("contracts").join(&file)).unwrap();
        parse_json(source.as_bytes()).unwrap();
        assert_eq!(
            sha256(source.replace("\r\n", "\n").as_bytes()),
            hashes[&file],
            "{file}"
        );
    }
    assert!(Kind::Portability.validate(&Value::Null).is_err());
}

#[test]
fn strict_decoding() {
    for text in [
        r#"{"a":{"key":1,"\u006bey":2}}"#,
        "[1e700]",
        "{}{}",
        "\u{feff}{}",
        &format!("{}{}", "[".repeat(49), "]".repeat(49)),
    ] {
        assert_eq!(parse_json(text.as_bytes()).unwrap_err().code, "AD_JSON");
    }
}
#[test]
fn reference_round_trip() {
    let root = examples();
    let tmp = tempfile::tempdir().unwrap();
    let probe = document(&root.join("probe.json"), Kind::Probe).unwrap();
    let e = data("expected.json");
    let tolerance = e["pos_tolerance_m"].as_f64().unwrap();
    let xyz = |key: &str| DVec3::from_array(serde_json::from_value(e[key].clone()).unwrap());
    for name in ["fixed", "parametric"] {
        let to = tmp.path().join("Příliš žluťoučký").join(name);
        copy_folder(&root.join(name), &to);
        let path = to.join("manifest.json");
        let job = load_job(&path).unwrap();
        let src = &job.sources[0];
        let body = &src.profile.body;
        let m = &src.lods[0];
        let samples = &job.clips[0].samples;
        assert_eq!(job.meta["origin"], "synthetic");
        assert_eq!(job.meta["mode"], name);
        assert_eq!(
            e["expected_engine_response"],
            job.preflight(&probe).unwrap_err().code
        );
        assert!(!to.join("Content").exists());
        assert!(
            src.profile
                .to_d
                .transform_point3(xyz("ue_cm"))
                .abs_diff_eq(xyz("d_m"), tolerance)
        );
        for (k, v) in [
            ("body_vertices", body.positions.len()),
            ("body_triangles", body.faces.len()),
            ("vest_vertices", m.positions.len()),
            ("vest_triangles", m.faces.len()),
            ("vest_corners", m.corners.len()),
            ("frame_count", samples.frames()),
        ] {
            assert_eq!(e[k], v)
        }
        for (mesh, file) in [(body, "body.admesh"), (m, "vest.admesh")] {
            write_mesh(fs::File::create(to.join("data").join(file)).unwrap(), mesh).unwrap();
        }
        write_clip(
            fs::File::create(to.join("data/hinge.adclip")).unwrap(),
            samples,
        )
        .unwrap();
        let again = load_job(&path).unwrap();
        assert_eq!(&again.sources[0].lods[0], m);
        assert_eq!(&again.clips[0].samples, samples);
        if name == "parametric" {
            assert!(m.skin.offsets.iter().all(|&x| x == 0));
            assert!(
                m.deform(&src.profile.rig, samples.frame(0).unwrap())
                    .is_none()
            );
            continue;
        }
        load_project(&to.join("project.assdrip")).unwrap();
        load_result(&to.join("result.json"), &job).unwrap();
        assert_eq!(e["vest_influences"], m.skin.influences.len());
        assert!(m.positions[4].abs_diff_eq(xyz("vertex4_d_m"), tolerance));
        assert!(m.positions[32].abs_diff_eq(xyz("initial_vertex_32"), tolerance));
        assert_eq!(m.corners[0].bitangent(), Vec3::Y);
        let mut seam = vec![];
        let mut edges = HashSet::new();
        for (i, f) in m.faces.iter().enumerate() {
            for j in 0..3 {
                let a = f.vertices[j];
                let b = f.vertices[(j + 1) % 3];
                if e["uv_seam_vertex"] == a.0 {
                    seam.push(m.corners[3 * i + j].uv[0].x);
                }
                if !edges.remove(&(b, a)) {
                    edges.insert((a, b));
                }
            }
        }
        seam.sort_by(f32::total_cmp);
        seam.dedup();
        assert_eq!(
            seam,
            serde_json::from_value::<Vec<f32>>(e["uv0_u_values"].clone()).unwrap()
        );
        let mut boundary: HashMap<VertexId, VertexId> = edges.into_iter().collect();
        let mut loops = 0;
        while let Some(&start) = boundary.keys().next() {
            let mut at = start;
            loop {
                at = boundary.remove(&at).unwrap();
                if at == start {
                    break;
                }
            }
            loops += 1;
        }
        assert_eq!(e["garment_boundary_loops"], loops);
        let midpoint = |p: &[DVec3]| (p[0] + p[1]) * 0.5;
        let gap = (midpoint(&m.positions) - midpoint(&body.positions))
            .with_y(0.)
            .length();
        assert!((gap - e["positive_gap_midface_m"].as_f64().unwrap()).abs() < tolerance);
        let rig = &src.profile.rig;
        for i in 0..31 {
            let g = samples.frame(i).unwrap();
            let vertices = m.deform(rig, g).unwrap();
            let angle = (i as f64).to_radians();
            assert!(vertices[32].abs_diff_eq(
                DVec3::new(-0.28 * angle.sin(), 1.2 + 0.28 * angle.cos(), 0.21),
                tolerance
            ));
            assert!(vertices[0].abs_diff_eq(m.positions[0], tolerance));
            assert!(body.deform(rig, g).unwrap().iter().all(|p| p.is_finite()));
            if i == 30 {
                println!("frame 30: vertex 32 = {:?} m", vertices[32]);
                assert!(vertices[32].abs_diff_eq(xyz("frame30_vertex_32"), tolerance));
                assert!(
                    g[1].w_axis
                        .truncate()
                        .abs_diff_eq(xyz("joint_frame30_translation"), tolerance)
                );
            }
        }
        let g = samples.pose(0.35, rig).unwrap();
        assert!(
            (m.deform(rig, &g).unwrap()[32].x + 0.28 * 10.5_f64.to_radians().sin()).abs()
                < tolerance
        );
    }
}
#[test]
fn mutations() {
    let cases = data("mutations.json");
    let list = cases["cases"].as_array().unwrap();
    assert_eq!(list.len(), 24);
    let valid = load_job(&examples().join("fixed/manifest.json")).unwrap();
    for c in list {
        let tmp = tempfile::tempdir().unwrap();
        for folder in ["fixed", "parametric"] {
            copy_folder(&examples().join(folder), &tmp.path().join(folder));
        }
        let file = c["file"].as_str().unwrap();
        let path = tmp.path().join(file);
        let mut bytes = fs::read(examples().join(file)).unwrap();
        let level = c["level"].as_str().unwrap();
        let result = if matches!(level, "adm1" | "adc1") {
            let at = c["at"].as_u64().unwrap() as usize;
            if c["op"] == "truncate" {
                bytes.truncate(at)
            } else {
                let hex = c["value"].as_str().unwrap();
                for i in 0..hex.len() / 2 {
                    bytes[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
                }
            }
            if level == "adm1" {
                read_mesh(&bytes).map(drop)
            } else {
                read_clip(&bytes).map(drop)
            }
        } else {
            let mut doc = parse_json(&bytes).unwrap();
            let at = c["at"].as_str().unwrap();
            if c["op"] == "duplicate" {
                let extra = doc.pointer(at).unwrap().clone();
                doc.pointer_mut(at.rsplit_once('/').unwrap().0)
                    .unwrap()
                    .as_array_mut()
                    .unwrap()
                    .push(extra);
            } else {
                *doc.pointer_mut(at).unwrap() = c["value"].clone();
            }
            fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
            match level {
                "schema" => match doc["format"].as_str().unwrap() {
                    "assdrip.job/1" => Kind::Job,
                    "assdrip.project/1" => Kind::Project,
                    "assdrip.clip/1" => Kind::Clip,
                    "assdrip.probe/1" => Kind::Probe,
                    "assdrip.result/1" => Kind::Result,
                    _ => panic!(),
                }
                .validate(&doc),
                "asset_job" | "crossfile" => load_job(&path).map(drop),
                "clip" => load_clip(&path, &valid.sources[0].profile).map(drop),
                "profile" => load_profile(&path).map(drop),
                "result" => load_result(&path, &valid).map(drop),
                _ => panic!(),
            }
        };
        let err = result.unwrap_err();
        println!("{} {}", c["id"], err.code);
        assert_eq!(c["expected"], err.code, "{} {err}", c["id"]);
    }
}
