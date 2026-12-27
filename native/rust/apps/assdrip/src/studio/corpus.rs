//! Private regression suite. ASSDRIP_QA_CASES is a JSON array of {path, action?}.
//! Paths are relative to the manifest. Omit the studio action for import-only QA.
//! To exercise a separate user-selected copy first, add "extract": [axis, positive].
//! Use "slots": [0, 3] instead to keep all faces in those source material slots.
//! An explicit openAccessory action uses the same accessory options as
//! wearAccessory and checks the Studio opening count before applying it.
//! Use openCopy with tailor's pattern, ease and distance to review and
//! confirm a garment repair. No proposals means this case fails explicitly.
//! Supply ASSDRIP_QA_HASH, a fresh ASSDRIP_QA_REPORT and optionally a positive
//! ASSDRIP_QA_STRIDE (1 = every frame of every compatible clip).
//! Set "original": true to import full resolution without the working-copy
//! fallback. With payloads, "details": [12, 4] writes Studio draw plans for
//! the original imported corners alongside the fitted surface.
//! Set ASSDRIP_QA_DEPTH to also count signed vertex contacts in bind pose.
use super::*;
use ad_domain::Mesh;
use ad_geometry::Surface;
use std::io::Write;
mod contacts;

#[derive(Deserialize)]
struct Case {
    path: PathBuf,
    #[serde(default)]
    original: bool,
    #[serde(default)]
    details: Vec<u8>,
    action: Option<Value>,
    extract: Option<(usize, bool)>,
    slots: Option<Vec<usize>>,
}

fn import(path: &Path, stop: &AtomicBool) -> Result<(ad_import::Draft, bool)> {
    match ad_import::read(path) {
        Ok(d) => Ok((d, false)),
        Err(e)
            if matches!(
                e.code,
                "AD_COPY" | "AD_COPY_BOTH" | "AD_COPY_GEOMETRY" | "AD_REPAIR" | "AD_COPY_TEXTURES"
            ) =>
        {
            Ok((ad_import::working_copy_at(path, stop, 50_000)?, true))
        }
        Err(e) => Err(e),
    }
}

// Absolute scales vary by orders of magnitude. Report local stretch relative
// to the median edge scale, keeping decoration and seam vertices in the test.
fn strain(source: &Mesh, fitted: &Mesh, hand: Option<(&[bool], bool)>) -> Result<Value> {
    let mut ratios = Vec::new();
    let mut peak = (0., [0usize; 2], 0., 0.);
    for f in &source.faces {
        let v = f.vertices.map(|i| i.0 as usize);
        if hand.is_some_and(|(sides, left)| sides[v[0]] != left) {
            continue;
        }
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let length = |m: &Mesh| m.positions[v[i]].distance(m.positions[v[j]]);
            let before = length(source);
            if before > 1e-10 {
                let after = length(fitted);
                let ratio = after / before;
                ratios.push(ratio);
                if ratio > peak.0 {
                    peak = (ratio, [v[i], v[j]], before, after);
                }
            }
        }
    }
    ratios.sort_unstable_by(f64::total_cmp);
    if ratios.is_empty() || ratios[ratios.len() / 2] <= 0. {
        return Err(invalid("Collapsed mesh"));
    }
    let median = ratios[ratios.len() / 2];
    let q = |i| ratios[ratios.len() * i / 100] / median;
    let (max, edge, rest, actual) = peak;
    Ok(json!({
        "scale": median, "p01": q(1), "p99": q(99), "max": max / median,
        "maxEdge": edge, "maxRestMm": rest * median * 1000., "maxFittedMm": actual * 1000.
    }))
}

#[test]
fn peak_edge_uses_the_same_median_scale_and_hand_as_the_report() -> Result<()> {
    use ad_domain::{Face, VertexId};
    use glam::DVec3;

    let mut source = ad_interchange::load_profile(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/profile.json"),
    )?
    .body;
    source.positions = [DVec3::ZERO, DVec3::X, DVec3::Y].repeat(2);
    source.faces = [0, 3]
        .map(|i| Face {
            vertices: [i, i + 1, i + 2].map(VertexId),
            slot: 0,
        })
        .into();
    let mut fitted = source.clone();
    for p in &mut fitted.positions {
        *p *= 2.;
    }
    fitted.positions[4] *= 3.;
    let all = strain(&source, &fitted, None)?;
    assert_eq!(all["maxEdge"], json!([3, 4]));
    assert_eq!(all["maxRestMm"], 2000.);
    assert_eq!(all["maxFittedMm"], 6000.);
    assert_eq!(all["max"], 3.);
    let left = strain(
        &source,
        &fitted,
        Some((&[true, true, true, false, false, false], true)),
    )?;
    assert_eq!(left["maxEdge"], json!([0, 1]));
    assert_eq!(left["max"], 1.);
    Ok(())
}

// A panel entirely under the skin may have no intersecting edges.
// Keep uncertain signs separate at open boundaries and ambiguous folds.
fn depth(skin: &Surface, mesh: &Mesh, stop: &AtomicBool) -> Result<Value> {
    let mut gaps = vec![None; mesh.positions.len()];
    contour::sample_into(&mut gaps, stop, |i| {
        let p = mesh.positions[i];
        skin.nearest(p).gap(p)
    })?;
    let mut min = 0_f64;
    let mut deepest = None;
    let mut submerged = 0;
    let mut uncertain = 0;
    for (i, gap) in gaps.into_iter().enumerate() {
        if let Some(d) = gap {
            submerged += usize::from(d < -0.0001);
            if d < min {
                min = d;
                deepest = Some(mesh.positions[i].to_array());
            }
        } else {
            uncertain += 1;
        }
    }
    Ok(
        json!({"points":mesh.positions.len(), "uncertain": uncertain,
        "inside":submerged, "depthMm":-min * 1000., "deepest":deepest}),
    )
}

fn fit(
    profile: Arc<Profile>,
    scene: Scene,
    mut action: Value,
    selection: Option<openings::Selection>,
    stop: &AtomicBool,
) -> Result<Workspace> {
    let mut ws = Workspace::default();
    ws.wardrobe.profile = Some(profile);
    ws.wardrobe.add(scene)?;
    if let Some(selection) = selection {
        let p = &ws.wardrobe.pieces[0];
        let request = Action::ExtractItem {
            id: p.id.clone(),
            revision: p.edit().history.revision.0,
            selection,
        };
        ws.apply(request, stop, &TaskProgress::default())?;
        assert_eq!(ws.wardrobe.pieces.len(), 2);
        assert!(!ws.wardrobe.pieces[0].visible);
    }
    let p = ws.wardrobe.pieces.last().unwrap();
    action["id"] = json!(p.id);
    action["revision"] = json!(p.edit().history.revision.0);
    if action["placement"].is_null() {
        action["placement"] = json!(Placement::default());
    }
    let opening = if action["type"] == "openAccessory" {
        let request = accessory::caps::Request {
            id: p.id.clone(),
            revision: p.edit().history.revision.0,
            accessory: serde_json::from_value(action["accessory"].take()).map_err(invalid)?,
        };
        let mask = request.mask(ws.wardrobe.profile.as_ref().unwrap(), &p.edit().draft, stop)?;
        let expected = openings::count(&mask);
        Some((
            Action::OpenAccessory {
                request,
                expected,
                duplicate: false,
            },
            expected,
        ))
    } else if action["type"] == "openCopy" {
        let request: openings::Request = serde_json::from_value(action.clone()).map_err(invalid)?;
        let distance = serde_json::from_value(action["distance"].take()).map_err(invalid)?;
        let profile = ws.wardrobe.profile.as_ref().unwrap();
        let source = &p.edit().draft;
        let gap = request.ease / 1000.;
        let points =
            request
                .pattern
                .preview(profile, &source.mesh, gap, &request.placement, stop)?;
        let detection = openings::find(profile, &source.mesh, &points, request.pattern.cut, stop)?;
        let expected = openings::count(&detection.mask);
        let cache = CachedFit {
            solved: None,
            basis: None,
            placement: request.placement,
            source: Arc::downgrade(source),
            body: Arc::downgrade(profile),
            revision: request.revision,
            hem: None,
            pattern: Some(request.pattern),
            gap,
            points: Arc::new(points),
        };
        if request.placement == Placement::default() {
            ws.registered = Some(cache);
        } else {
            ws.fitted = Some(cache);
        }
        Some((
            Action::OpenCopy {
                request,
                expected,
                distance,
            },
            expected,
        ))
    } else {
        None
    };
    if let Some((request, expected)) = opening {
        if expected == 0 {
            return Err(invalid("No blocked openings were found."));
        }
        let id = p.id.clone();
        let source = p.edit().draft.clone();
        ws.apply(request, stop, &TaskProgress::default())?;
        let original = ws.wardrobe.get(&id)?;
        let copy = ws.wardrobe.pieces.last().unwrap();
        assert!(!original.visible && copy.visible && Arc::ptr_eq(&source, &original.edit().draft));
        assert_eq!(
            copy.edit().draft.mesh.faces.len() + expected,
            source.mesh.faces.len()
        );
        return Ok(ws);
    }
    let request = serde_json::from_value(action).map_err(invalid)?;
    if !matches!(
        request,
        Action::Tailor { .. } | Action::WearAccessory { .. } | Action::AttachRigid { .. }
    ) {
        return Err(invalid("Expected a fit or attachment action"));
    }
    ws.apply(request, stop, &TaskProgress::default())?;
    Ok(ws)
}

#[test]
#[ignore = "Requires a local garment manifest, registered body and optional motion library"]
fn garment_corpus() -> Result<()> {
    let env = |name| std::env::var(name).map_err(invalid);
    let path = PathBuf::from(env("ASSDRIP_QA_CASES")?);
    let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(&path)?).map_err(invalid)?;
    assert!(!cases.is_empty());
    let root = catalog::library()?;
    let hash = env("ASSDRIP_QA_HASH")?;
    let card = catalog::list(&root)?
        .into_iter()
        .find(|c| c.hash == hash)
        .ok_or_else(|| invalid("Unknown profile"))?;
    let profile = Arc::new(catalog::reopen(&root, &card)?);
    let stride: Option<std::num::NonZeroUsize> = std::env::var_os("ASSDRIP_QA_STRIDE")
        .map(|s| s.to_string_lossy().parse().map_err(invalid))
        .transpose()?;
    let payloads = std::env::var_os("ASSDRIP_QA_PAYLOADS").map(PathBuf::from);
    if let Some(dir) = &payloads {
        std::fs::create_dir(dir)?;
        std::fs::write(
            dir.join("bones.json"),
            json!(profile.rig.0.iter().map(|b| &b.name).collect::<Vec<_>>()).to_string(),
        )?;
        std::fs::write(
            dir.join("body.bin"),
            stream::surface(&profile.body, &profile.body.positions, None)?,
        )?;
    }
    let mut clips = Vec::new();
    if stride.is_some() || payloads.is_some() {
        for entry in motion::list(&root, &profile)? {
            let clip = load_clip(&entry.path, &profile)?;
            if let Some(dir) = &payloads {
                std::fs::write(
                    dir.join(format!("clip-{}.bin", clips.len())),
                    stream::palette(&clip.samples, &profile.rig)?,
                )?;
            }
            clips.push(clip);
        }
        assert!(!clips.is_empty());
        if let Some(dir) = &payloads {
            std::fs::write(
                dir.join("clips.json"),
                json!(clips.iter().map(|c| &c.id.0).collect::<Vec<_>>()).to_string(),
            )?;
        }
    }
    let stop = AtomicBool::new(false);
    let surface = Surface::build(&profile.body, &stop).map_err(author::failure)?;
    let mut posed = Surface::unsigned(&profile.body, &stop).map_err(author::failure)?;
    let mut output = std::fs::File::create_new(env("ASSDRIP_QA_REPORT")?)?;
    let mut failed = 0;
    for (index, case) in cases.into_iter().enumerate() {
        let start = std::time::Instant::now();
        let file = path.parent().unwrap().join(&case.path);
        let mut row = json!({"file":case.path,"profile":profile.hash, "stage":"import"});
        let check = || -> Result<()> {
            let (draft, copy) = if case.original {
                (ad_import::read_original(&file)?, false)
            } else {
                import(&file, &stop)?
            };
            if let Some(dir) = &payloads {
                for &percent in &case.details {
                    let plan = ad_import::Reduction::new(&draft.mesh, percent)?;
                    let (groups, indices) = plan.draw_indices();
                    let mut file = std::fs::File::create_new(
                        dir.join(format!("detail-{index}-{percent}.bin")),
                    )?;
                    file.write_all(bytemuck::cast_slice(groups))?;
                    file.write_all(bytemuck::cast_slice(indices))?;
                    row["detail"][percent.to_string()] = json!(indices.len() / 3);
                }
            }
            row["copy"] = json!(copy);
            row["faces"] = json!(draft.mesh.faces.len());
            row["pair"] = json!(accessory::supports_pair(&draft));
            row["size"] = json!((draft.bounds().1 - draft.bounds().0).to_array());
            let Some(action) = case.action else {
                return Ok(());
            };
            row["stage"] = json!("fit");
            let scene = Scene::from_draft(&file, Some(profile.clone()), draft)?;
            if let Some(side) = case.extract {
                row["extract"] = json!(side);
            }
            let opened = action["type"] == "openAccessory" || action["type"] == "openCopy";
            let selection = match (case.extract, &case.slots) {
                (Some((axis, positive)), None) => {
                    Some(openings::Selection::Side { axis, positive })
                }
                (None, Some(slots)) => {
                    row["slots"] = json!(slots);
                    Some(openings::Selection::Materials {
                        slots: slots.clone(),
                    })
                }
                (None, None) => None,
                _ => return Err(invalid("Select either a side or material slots.")),
            };
            let ws = fit(profile.clone(), scene, action, selection, &stop)?;
            let piece = ws.wardrobe.pieces.last().unwrap();
            if let Some(dir) = &payloads {
                std::fs::write(
                    dir.join(format!("item-{index}.bin")),
                    payload(&ws.wardrobe, &piece.id, None)?,
                )?;
            }
            let mesh = piece.scene.garment().unwrap();
            ad_interchange::validate_mesh(mesh)?;
            let source = &piece.edit().draft.mesh;
            if opened {
                let original = &ws.wardrobe.pieces[ws.wardrobe.pieces.len() - 2];
                row["openedFaces"] =
                    json!(original.edit().draft.mesh.faces.len() - source.faces.len());
            }
            if case.extract.is_some() || case.slots.is_some() {
                row["extractedFaces"] = json!(source.faces.len());
                assert!(source.faces.len() < ws.wardrobe.pieces[0].edit().draft.mesh.faces.len());
            }
            if mesh.skin.bones != profile.body.skin.bones
                || mesh.positions.len() != source.positions.len()
                || mesh.faces.len() != source.faces.len()
            {
                return Err(invalid("Incomplete skin or changed topology"));
            }
            row["strain"] = strain(source, mesh, None)?;
            // A pair exported in different units can have two entirely
            // different median scales. Keep the aggregate measurement too.
            if let Some(sides) = accessory::named_glove_sides(&piece.edit().draft) {
                row["handStrain"] = json!({
                    "left":strain(source, mesh, Some((&sides,true)))?,
                    "right":strain(source, mesh, Some((&sides,false)))?
                });
            }
            row["stage"] = json!("reference");
            let crossed = surface
                .crossed_faces(mesh, &stop)
                .map_err(author::failure)?
                .len();
            row["crossed"] = json!(crossed);
            if std::env::var_os("ASSDRIP_QA_DEPTH").is_some() {
                row["depth"] = depth(&surface, mesh, &stop)?;
            }
            let mut peak = crossed;
            if let Some(stride) = stride {
                row["stage"] = json!("motion");
                for clip in &clips {
                    let mut hits = vec![];
                    let n = clip.samples.frames();
                    for i in (0..n).filter(|i| i % stride.get() == 0 || i + 1 == n) {
                        let globals = clip.samples.frame(i).unwrap();
                        let deform = |mesh: &Mesh| {
                            mesh.deform(&profile.rig, globals)
                                .ok_or_else(|| invalid("Incompatible pose"))
                        };
                        posed
                            .set_pose(deform(&profile.body)?, &stop)
                            .map_err(author::failure)?;
                        let count = posed
                            .crossed_faces_at(mesh, &deform(mesh)?, &stop)
                            .map_err(author::failure)?
                            .len();
                        hits.push([i, count]);
                        peak = peak.max(count);
                    }
                    row["clips"][&clip.id.0] = json!(hits);
                }
            }
            if peak > 0 {
                return Err(invalid(format!("{peak} crossing faces at worst")));
            }
            Ok(())
        };
        if let Err(e) = check() {
            failed += 1;
            row["error"] = json!([e.code, e.detail]);
        }
        row["ms"] = json!(start.elapsed().as_millis());
        writeln!(output, "{row}")?;
    }
    assert_eq!(
        failed, 0,
        "Inspect ASSDRIP_QA_REPORT for individual failures"
    );
    Ok(())
}
