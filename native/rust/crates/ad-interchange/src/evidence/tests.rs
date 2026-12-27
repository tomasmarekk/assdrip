use super::*;
use serde_json::json;

fn fixture(dir: &Path) -> (Job, Value, Value, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/fixed/manifest.json");
    let job = crate::load_job(&path).unwrap();
    let file = |name: &str| {
        std::fs::write(dir.join(name), name).unwrap();
        json!({"path":name,"sha256":sha256(name.as_bytes()),"bytes":name.len()})
    };
    let before = file("before.png");
    let after = file("after.png");
    let log = file("log.txt");
    let item = "/Game/AssDrip/Builds/Vest/B_0123456789abcdef/WI_test.WI_test";
    let outfit = "/Game/AssDrip/Builds/Vest/B_0123456789abcdef/OA_test.OA_test";
    let cloth = "/Game/AssDrip/Builds/Vest/B_0123456789abcdef/CA_test.CA_test";
    let assets = [("WI", item), ("OA", outfit), ("CA", cloth)];
    let report = checked_report(
        [true; 11],
        assets.iter().map(|&(kind, path)| [kind, path]),
        ["ue", "verified", "parametric", "pass", "pass"],
        std::iter::empty(),
        std::iter::once(1),
        ["Vest", "B_0123456789abcdef"],
        None,
    )
    .unwrap_or_else(|_| panic!("invalid test report"));
    let mut p = json!({
        "format":"assdrip.portability/1","origin":"ue","mode":"parametric",
        "project_id":job.meta["project_id"],"job_id":job.meta["job_id"],"engine_build":"test",
        "build_id":job.meta["build_id"],"manifest_sha256":job.hash,"wardrobe_item":item,"outfit":outfit,
        "sources":[{"profile_sha256":job.sources[0].profile.hash,
           "source_mesh":job.sources[0].profile.meta["source_mesh"],"kind":"custom","size_label":"Č", "cloth_asset":cloth}],
        "isolation":{"desktop_available":false,"adapter_available":false,"authoring_data_available":false,
          "custom_dependencies":0,"dependency_report":log,"startup_log":log},
        "targets":{}
    });
    for (role, height) in [("B", json!(1)), ("C", json!(1.0)), ("D", json!(2))] {
        p["targets"][role] = json!({
            "character":format!("/Game/{role}.{role}"),"wardrobe_item":item,
            "body_shape_id":format!("Žluťoučký\0{role}"),"measurements_cm":{"height":height,"hip":92},
            "selected_source_index":0,"new_after_export":role=="D","garment_section":"top",
            "width_before_mm":20,"width_after_mm":21,"clips":["walk"],
            "checks":{"wear":"pass","auto_resize":"pass","shape_change":"pass","remove_rewear":"pass",
             "assembly":"pass","motion":"pass","reload":"pass","materials":"pass","fit":"pass"},
            "before_image":before,"after_image":after,"reload_log":log,
        });
    }
    let mut result = p.clone();
    result["assets"] = Value::Array(
        assets
            .iter()
            .map(|(kind, path)| json!({"kind":kind,"object_path":path}))
            .collect(),
    );
    (job, p, result, report)
}

#[test]
fn portability_preserves_numeric_kind_unicode_and_attachment_order() {
    let dir = tempfile::tempdir().unwrap();
    let (job, original, result, report) = fixture(dir.path());
    let check = |p: &Value| {
        Kind::Portability.validate(p).unwrap();
        proof(
            &mut Bundle::default(),
            dir.path(),
            p,
            &job,
            &result,
            &report,
        )
        .err()
        .map(|e| (e.code, e.detail))
    };
    assert_eq!(check(&original), None);
    // A failure in C precedes every C or D file, but follows B's
    // last file. The same rule holds at both other role boundaries.
    for (role, earlier, file) in [
        ("B", "isolation", "startup_log"),
        ("C", "B", "reload_log"),
        ("D", "C", "reload_log"),
    ] {
        let mut p = original.clone();
        let target = &mut p["targets"][role];
        target["width_after_mm"] = target["width_before_mm"].clone();
        target["before_image"]["path"] = json!("result.json");
        assert_eq!(
            check(&p),
            Some(("AD_EVIDENCE", "No resize evidence".into()))
        );
        let prior = if earlier == "isolation" {
            &mut p["isolation"]
        } else {
            &mut p["targets"][earlier]
        };
        prior[file]["path"] = json!("result.json");
        assert_eq!(check(&p), Some(("AD_EVIDENCE", "Cyclic reference".into())));
    }
    let mut last = original.clone();
    last["targets"]["D"]["reload_log"]["path"] = json!("portability.json");
    assert_eq!(
        check(&last),
        Some(("AD_EVIDENCE", "Cyclic reference".into()))
    );
    let mut p = original.clone();
    p["targets"]["C"]["measurements_cm"]["height"] = json!(1);
    assert_eq!(check(&p), Some(("AD_EVIDENCE", "C".into())));
    p["targets"]["B"]["reload_log"]["path"] = json!("manifest.json");
    assert_eq!(check(&p), Some(("AD_EVIDENCE", "Cyclic reference".into())));
    let mut p = original.clone();
    p["targets"]["B"]["selected_source_index"] = json!(0.0);
    assert_eq!(
        check(&p),
        Some(("AD_SCHEMA", "Expected unsigned integer".into()))
    );
    p["targets"]["B"]["character"] = json!("/Game/synthetic/body.body");
    assert_eq!(check(&p), Some(("AD_EVIDENCE", "B".into())));
    p["isolation"]["startup_log"]["path"] = json!("result.json");
    assert_eq!(check(&p), Some(("AD_EVIDENCE", "Cyclic reference".into())));
    p["sources"][0]["profile_sha256"] = json!("0".repeat(64));
    assert_eq!(check(&p), Some(("AD_EVIDENCE", "Source mismatch".into())));
    p["outfit"] = json!("/Game/OA_wrong.OA_wrong");
    assert_eq!(
        check(&p),
        Some(("AD_EVIDENCE", "Wardrobe references".into()))
    );
}

fn fixed() -> (tempfile::TempDir, Job, Value) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed");
    let job = crate::load_job(&source.join("manifest.json")).unwrap();
    let result = read_metadata(&source.join("result.json")).unwrap();
    (tempfile::tempdir().unwrap(), job, result)
}

fn outcome(dir: &Path, job: &Job, r: &Value) -> Option<(&'static str, String)> {
    let path = dir.join("result.json");
    std::fs::write(&path, serde_json::to_vec(r).unwrap()).unwrap();
    match load_result(&path, job) {
        Ok(value) => {
            assert_eq!(value, *r);
            None
        }
        Err(e) => Some((e.code, e.detail)),
    }
}

#[test]
fn report_errors_follow_identity_assets_diagnostics_then_attachments() {
    let (dir, job, mut r) = fixed();
    let check = |r: &Value| outcome(dir.path(), &job, r);
    assert_eq!(check(&r), None);
    let mut warning = r["issues"][0].clone();
    warning["severity"] = json!("warning");
    r["issues"][0]["code"] = json!("AD_OTHER");
    let issues = r["issues"].as_array_mut().unwrap();
    issues.resize(2000, warning);
    assert_eq!(
        check(&r),
        Some(("AD_SYNTHETIC", "Invalid synthetic outcome".into()))
    );
    r["issues"][1999]["severity"] = json!("error");
    assert_eq!(check(&r), None);
    r["issues"][1999]["severity"] = json!("info");
    r["evidence"] = json!([{"path":"manifest.json","sha256":"0".repeat(64),"bytes":1}]);
    assert_eq!(
        check(&r),
        Some(("AD_SYNTHETIC", "Invalid synthetic outcome".into()))
    );
    let bad = "/Game/not_this_build.WI_test";
    r["assets"] = json!([{"kind":"WI","object_path":bad}]);
    assert_eq!(check(&r), Some(("AD_ASSET_PATH", bad.into())));
    r["manifest_sha256"] = json!("0".repeat(64));
    assert_eq!(check(&r), Some(("AD_JOB_CONFLICT", "Manifest hash".into())));
    r["revision"] = json!(2);
    assert_eq!(check(&r), Some(("AD_JOB_CONFLICT", "revision".into())));
}

// Schema fixtures only. No native class, visible content or engine build is attested here.
#[test]
fn only_verified_claims_must_cover_the_actual_job_mask_and_levels() {
    let (dir, mut job, mut r) = fixed();
    job.meta["origin"] = json!("ue");
    r["origin"] = json!("ue");
    r["status"] = json!("staged");
    r["issues"] = json!([]);
    job.meta["mask"] = json!({});
    let lods = &mut job.sources[0].lods;
    lods.push(lods[0].clone());
    assert_eq!(outcome(dir.path(), &job, &r), None);
    let root = "/Game/AssDrip/Builds/Vest/B_0123456789abcdef";
    r["assets"] = json!([
        {"kind":"WI","object_path":format!("{root}/WI_test.WI_test")},
        {"kind":"SK","object_path":format!("{root}/SKM_test.SKM_test")}
    ]);
    for (name, value) in r["checks"].as_object_mut().unwrap() {
        *value = if matches!(name.as_str(), "mask" | "lod" | "resize") {
            json!("not_applicable")
        } else {
            json!("pass")
        };
    }
    r["status"] = json!("verified");
    r["evidence"] = json!([{"path":"result.json","sha256":"0".repeat(64),"bytes":1}]);
    let check = |r: &Value| outcome(dir.path(), &job, r);
    let incomplete = Some(("AD_EVIDENCE", "Incomplete checks".into()));
    assert_eq!(check(&r), incomplete);
    r["checks"]["lod"] = json!("pass");
    assert_eq!(check(&r), incomplete);
    r["checks"]["lod"] = json!("not_applicable");
    r["checks"]["mask"] = json!("pass");
    assert_eq!(check(&r), incomplete);
    r["checks"]["lod"] = json!("pass");
    assert_eq!(check(&r), Some(("AD_EVIDENCE", "Cyclic reference".into())));
    std::fs::write(dir.path().join("log.txt"), b"log").unwrap();
    r["evidence"] = json!([{"path":"log.txt","sha256":sha256(b"log"),"bytes":3}]);
    assert_eq!(check(&r), None);
    r["checks"]["asset_reload"] = json!("fail");
    assert_eq!(check(&r).unwrap().0, "AD_SCHEMA");
}

// Exercise the report contract without running UE or issuing a build.
#[test]
fn studio_requires_exact_wardrobe_entry_after_all_evidence() {
    let (dir, mut job, mut r) = fixed();
    let path = dir.path().join("result.json");
    job.meta["origin"] = json!("ue");
    r["origin"] = json!("ue");
    r["status"] = json!("staged");
    r["issues"] = json!([]);
    let package = "/Game/AssDrip/Builds/Vest/B_0123456789abcdef/WI_test";
    r["assets"] = json!([{"kind":"WI","object_path":format!("{package}.WI_test")}]);
    let matched = |size, asset: &str| read_result(&path, &job, Some((size, asset))).map(|p| p.1);
    assert_eq!(outcome(dir.path(), &job, &r), None);
    assert!(matched(1, package).unwrap());
    assert!(!matched(2, package).unwrap());
    assert!(!matched(1, &format!("{package}2")).unwrap());
    assert!(!matched(1, &package.to_lowercase()).unwrap());
    assert!(!matched(1, "").unwrap());
    r["evidence"] = json!([{"path":"result.json","sha256":"0".repeat(64),"bytes":1}]);
    std::fs::write(&path, r.to_string()).unwrap();
    let e = matched(2, "wrong").unwrap_err();
    assert_eq!(
        (e.code, e.detail.as_str()),
        ("AD_EVIDENCE", "Cyclic reference")
    );
}

#[test]
fn report_conflicts_precede_even_unsupported_in_memory_source_counts() {
    let (dir, mut job, mut r) = fixed();
    let expected = [
        "project_id",
        "job_id",
        "build_id",
        "engine",
        "engine_build",
        "mode",
        "origin",
        "garment_slug",
        "revision",
    ];
    for field in expected.into_iter().rev() {
        // Keep the result schema valid. A job may come from an external API.
        job.meta[field] = Value::Null;
        assert_eq!(
            outcome(dir.path(), &job, &r),
            Some(("AD_JOB_CONFLICT", field.into()))
        );
    }
    let (_, mut job, _) = fixed();
    r["manifest_sha256"] = json!("f".repeat(64));
    for _ in 1..9 {
        let (_, other, _) = fixed();
        job.sources.extend(other.sources);
    }
    // Ensure the diagnostic is not lost if the first job differs on revision
    // kind, even when the JSON numbers denote the same mathematical value.
    job.meta["revision"] = json!(r["revision"].as_f64().unwrap());
    assert_eq!(
        outcome(dir.path(), &job, &r),
        Some(("AD_JOB_CONFLICT", "revision".into()))
    );
    job.meta["revision"] = r["revision"].clone();
    assert_eq!(job.sources.len(), 9);
    assert_eq!(
        outcome(dir.path(), &job, &r),
        Some(("AD_JOB_CONFLICT", "Manifest hash".into()))
    );
}

#[test]
fn proof_conflicts_precede_file_access_and_reference_checks() {
    let dir = tempfile::tempdir().unwrap();
    let (job, mut p, mut result, report) = fixture(dir.path());
    p["isolation"]["dependency_report"]["path"] = json!("result.json");
    p["outfit"] = json!("/Game/OA_wrong.OA_wrong");
    for key in [
        "project_id",
        "job_id",
        "build_id",
        "engine_build",
        "mode",
        "origin",
        "manifest_sha256",
    ]
    .into_iter()
    .rev()
    {
        result[key] = Value::Null;
        let err = proof(
            &mut Bundle::default(),
            dir.path(),
            &p,
            &job,
            &result,
            &report,
        )
        .unwrap_err();
        assert_eq!((err.code, err.detail.as_str()), ("AD_JOB_CONFLICT", key));
    }
}
