use crate::{Error, Job, Result, document::*, require};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

fn same(a: &Value, b: &Value, keys: &[&str]) -> Result<()> {
    for &k in keys {
        require(a[k] == b[k], "AD_JOB_CONFLICT", k)?
    }
    Ok(())
}

fn proof(bundle: &mut Bundle, base: &Path, p: &Value, job: &Job, result: &Value) -> Result<()> {
    same(
        p,
        result,
        &[
            "project_id",
            "job_id",
            "build_id",
            "engine_build",
            "mode",
            "origin",
            "manifest_sha256",
        ],
    )?;
    let assets = array(&result["assets"])?;
    let present = |kind: &str, obj: &Value| {
        assets
            .iter()
            .any(|a| a["kind"] == kind && a["object_path"] == *obj)
    };
    require(
        present("WI", &p["wardrobe_item"]) && present("OA", &p["outfit"]),
        "AD_EVIDENCE",
        "Wardrobe references",
    )?;
    let sources = array(&p["sources"])?;
    require(
        sources.len() == job.sources.len(),
        "AD_EVIDENCE",
        "Source count",
    )?;
    let mut cloth = HashSet::new();
    for (s, m) in sources.iter().zip(&job.sources) {
        require(
            s["profile_sha256"] == m.profile.hash
                && s["source_mesh"] == m.profile.meta["source_mesh"]
                && present("CA", &s["cloth_asset"])
                && cloth.insert(string(&s["cloth_asset"])?.to_lowercase()),
            "AD_EVIDENCE",
            "Source mismatch",
        )?;
    }
    for k in ["dependency_report", "startup_log"] {
        attachment(bundle, base, &p["isolation"][k])?;
    }
    let mut chars = HashSet::new();
    let mut shapes = HashSet::new();
    let mut measures: Vec<&Value> = vec![];
    for role in ["B", "C", "D"] {
        let t = &p["targets"][role];
        let body = string(&t["character"])?.to_lowercase();
        let metrics = &t["measurements_cm"];
        let keys = |v: &Value| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>());
        require(
            !sources.iter().any(|s| {
                s["source_mesh"]
                    .as_str()
                    .is_some_and(|x| x.eq_ignore_ascii_case(&body))
            }) && chars.insert(body)
                && shapes.insert(string(&t["body_shape_id"])?)
                && measures
                    .iter()
                    .all(|other| *other != metrics && keys(other) == keys(metrics))
                && t["wardrobe_item"] == p["wardrobe_item"]
                && number(&t["selected_source_index"])? < sources.len() as u64,
            "AD_EVIDENCE",
            role,
        )?;
        measures.push(metrics);
        require(
            t["width_before_mm"].as_f64() != t["width_after_mm"].as_f64()
                && t["before_image"]["sha256"] != t["after_image"]["sha256"],
            "AD_EVIDENCE",
            "No resize evidence",
        )?;
        for key in ["before_image", "after_image", "reload_log"] {
            attachment(bundle, base, &t[key])?;
        }
    }
    Ok(())
}
fn attachment(bundle: &mut Bundle, base: &Path, r: &Value) -> Result<()> {
    require(
        !matches!(
            string(&r["path"])?,
            "portability.json" | "result.json" | "manifest.json"
        ),
        "AD_EVIDENCE",
        "Cyclic reference",
    )?;
    bundle.resolve(base, r)?;
    Ok(())
}

/// Checks consistency of the adapter report. Native class and visual checks belong to UE.
pub fn load_result(path: &Path, job: &Job) -> Result<Value> {
    let mut bundle = Bundle::default();
    let (r, _) = bundle.root(path, Kind::Result)?;
    let base = path
        .parent()
        .ok_or_else(|| Error::new("AD_PATH", "No result folder"))?;
    same(
        &r,
        &job.meta,
        &[
            "project_id",
            "job_id",
            "build_id",
            "engine",
            "engine_build",
            "mode",
            "origin",
            "garment_slug",
            "revision",
        ],
    )?;
    require(
        r["manifest_sha256"] == job.hash,
        "AD_JOB_CONFLICT",
        "Manifest hash",
    )?;
    let root = format!(
        "/Game/AssDrip/Builds/{}/{}/",
        string(&r["garment_slug"])?,
        string(&r["build_id"])?
    );
    let mut paths = HashSet::new();
    let mut ca = 0;
    for a in array(&r["assets"])? {
        let path = string(&a["object_path"])?;
        let kind = string(&a["kind"])?;
        if kind == "CA" {
            ca += 1
        }
        let (package, name) = path
            .rsplit_once('.')
            .ok_or_else(|| Error::new("AD_ASSET_PATH", path))?;
        let prefix = match kind {
            "WI" => "WI_",
            "OA" => "OA_",
            "CA" => "CA_",
            "SM" => "SM_",
            "SK" => "SKM_",
            _ => "",
        };
        require(
            paths.insert(path.to_lowercase())
                && package.starts_with(&root)
                && package.rsplit('/').next() == Some(name)
                && name.starts_with(prefix),
            "AD_ASSET_PATH",
            path,
        )?;
    }
    if r["origin"] == "synthetic" {
        require(
            r["status"] == "failed"
                && paths.is_empty()
                && array(&r["issues"])?
                    .iter()
                    .any(|v| v["code"] == "AD_SYNTHETIC" && v["severity"] == "error"),
            "AD_SYNTHETIC",
            "Invalid synthetic outcome",
        )?;
    }
    if r["status"] == "verified" {
        require(
            (r["mode"] == "fixed" || ca == job.sources.len())
                && (job.meta.get("mask").is_none() || r["checks"]["mask"] == "pass")
                && (job.sources.iter().all(|s| s.lods.len() == 1) || r["checks"]["lod"] == "pass"),
            "AD_EVIDENCE",
            "Incomplete checks",
        )?;
    }
    for entry in array(&r["evidence"])? {
        if entry["path"] == "portability.json" {
            let bytes = bundle.resolve(base, entry)?.1;
            proof(
                &mut bundle,
                base,
                &Kind::Portability.parse(&bytes)?,
                job,
                &r,
            )?;
        } else {
            attachment(&mut bundle, base, entry)?;
        }
    }
    Ok(r)
}
