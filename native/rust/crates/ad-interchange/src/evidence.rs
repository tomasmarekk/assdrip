use crate::{Error, Job, Result, document::*, require};
use ad_domain::kernel::job::{Report, ReportError, checked_report, portability::Proof};
use serde_json::Value;
use std::path::Path;

// Only used for fields whose string type is guaranteed by the document schema.
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn proof(
    bundle: &mut Bundle,
    base: &Path,
    p: &Value,
    job: &Job,
    result: &Value,
    report: &Report,
) -> Result<()> {
    let identity = [
        "project_id",
        "job_id",
        "build_id",
        "engine_build",
        "mode",
        "origin",
        "manifest_sha256",
    ]
    .map(|field| p[field] == result[field]);
    let mut plan = Proof::new(text(&p["wardrobe_item"]), text(&p["outfit"]));
    for (i, s) in array(&p["sources"])?.iter().enumerate() {
        let expected = job
            .sources
            .get(i)
            .map(|m| {
                (
                    m.profile.hash.as_str(),
                    text(&m.profile.meta["source_mesh"]),
                )
            })
            .unwrap_or_default();
        plan.source(
            text(&s["profile_sha256"]),
            text(&s["source_mesh"]),
            expected,
            text(&s["cloth_asset"]),
        );
    }
    const ROLES: [&str; 3] = ["B", "C", "D"];
    for role in ROLES {
        let t = &p["targets"][role];
        let measures = t["measurements_cm"].as_object().into_iter().flatten();
        plan.target(
            ["character", "body_shape_id", "wardrobe_item"].map(|k| text(&t[k])),
            t["selected_source_index"].as_u64(),
            ["width_before_mm", "width_after_mm"].map(|k| t[k].as_f64().unwrap_or_default()),
            ["before_image", "after_image"].map(|k| text(&t[k]["sha256"])),
            measures.map(|(name, v)| (name.as_str(), v.as_u64(), v.as_f64().unwrap_or_default())),
        );
    }
    let review = plan
        .check(report, job.sources.len(), identity)
        .ok_or_else(|| Error::new("AD_CORE", "Portability validation failed"))?;
    let isolation = ["dependency_report", "startup_log"].map(|k| &p["isolation"][k]);
    let targets = ROLES.into_iter().flat_map(|role| {
        let t = &p["targets"][role];
        ["before_image", "after_image", "reload_log"].map(|key| &t[key])
    });
    for file in isolation.into_iter().chain(targets).take(review.before) {
        attachment(bundle, base, file)?;
    }
    review
        .result
        .map_err(|(code, detail)| Error::new(code, detail))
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
    bundle.verify(base, r)
}

/// Checks consistency of the adapter report. Native class and visual checks belong to UE.
pub fn load_result(path: &Path, job: &Job) -> Result<Value> {
    read_result(path, job, None).map(|p| p.0)
}

/// Check the same manifest staged by this process. A package mismatch
/// is reported only after all attachments have passed verification.
pub fn staged_result(manifest: &Path, expected: &str, sizes: usize, package: &str) -> Result<bool> {
    let job = crate::load_job_checked(manifest, Some(expected))?;
    read_result(
        &manifest.with_file_name("result.json"),
        &job,
        Some((sizes, package)),
    )
    .map(|p| p.1)
}

fn read_result(
    path: &Path,
    job: &Job,
    publication: Option<(usize, &str)>,
) -> Result<(Value, bool)> {
    let mut bundle = Bundle::default();
    let r = Kind::Result.parse(&bundle.json(path)?)?;
    let base = path
        .parent()
        .ok_or_else(|| Error::new("AD_PATH", "No result folder"))?;
    let keys = [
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
    let mut facts = [false; 11];
    for (flag, k) in facts.iter_mut().zip(keys) {
        *flag = r[k] == job.meta[k];
    }
    facts[9] = r["manifest_sha256"] == job.hash;
    facts[10] = job.meta.get("mask").is_some();
    let assets = array(&r["assets"])?;
    let report = checked_report(
        facts,
        assets
            .iter()
            .map(|a| [text(&a["kind"]), text(&a["object_path"])]),
        [
            text(&r["origin"]),
            text(&r["status"]),
            text(&r["mode"]),
            text(&r["checks"]["mask"]),
            text(&r["checks"]["lod"]),
        ],
        array(&r["issues"])?
            .iter()
            .map(|a| [text(&a["code"]), text(&a["severity"])]),
        job.sources.iter().map(|s| s.lods.len()),
        [text(&r["garment_slug"]), text(&r["build_id"])],
        publication,
    )
    .map_err(|why| match why {
        ReportError::Conflict(i) => Error::new(
            "AD_JOB_CONFLICT",
            keys.get(i).copied().unwrap_or("Manifest hash"),
        ),
        ReportError::Kernel => Error::new("AD_CORE", "Result validation failed"),
        ReportError::Asset(row) => Error::new("AD_ASSET_PATH", text(&assets[row]["object_path"])),
        ReportError::Synthetic => Error::new("AD_SYNTHETIC", "Invalid synthetic outcome"),
        ReportError::Checks => Error::new("AD_EVIDENCE", "Incomplete checks"),
    })?;
    for entry in array(&r["evidence"])? {
        if entry["path"] == "portability.json" {
            let bytes = bundle.resolve(base, entry)?.bytes;
            proof(
                &mut bundle,
                base,
                &Kind::Portability.parse(&bytes)?,
                job,
                &r,
                &report,
            )?;
        } else {
            attachment(&mut bundle, base, entry)?;
        }
    }
    Ok((r, report.staged))
}

#[cfg(test)]
mod tests;
