//! Explicit integration-test requests for an editor copy. Release preflight
//! stays locked until a probe from the paired build reports proven support.
use super::*;
use ad_domain::Skin;
use ad_interchange::{Kind, check_entry, document, load_job, read_metadata, sha256, write_mesh};
use ad_project::storage::Snapshot;
use image::ImageEncoder;
use serde_json::{Value, json};
use std::{fs, io::Write, sync::Arc};

fn error(reason: impl ToString) -> Error {
    Error::new("AD_EXPORT", reason)
}
fn id<const N: usize>() -> Result<String> {
    use std::fmt::Write;
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(error)?;
    let mut s = String::new();
    for x in bytes {
        write!(s, "{x:02x}").unwrap();
    }
    Ok(s)
}
fn put(root: &Path, name: &str, data: &[u8]) -> Result<Value> {
    let mut f = fs::File::create_new(root.join(name))?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(json!({"path":name,"bytes":data.len(),"sha256":sha256(data)}))
}
fn valid_slug(slug: &str) -> bool {
    (1..=40).contains(&slug.len())
        && slug.as_bytes()[0].is_ascii_alphabetic()
        && slug.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
pub(super) fn check_materials(d: &ad_import::Draft, opaque: bool) -> Result<()> {
    let unresolved = d
        .warnings
        .iter()
        .filter(|w| {
            !(w.starts_with("OBJ has no units")
                || w.as_str() == ad_import::WORKING_COPY_NOTICE
                || (opaque && w.as_str() == ad_import::ALPHA_WARNING))
        })
        .cloned()
        .collect::<Vec<_>>();
    if !unresolved.is_empty() {
        return Err(error(format!(
            "Resolve material or geometry warnings before staging. {}",
            unresolved.join(" ")
        )));
    }
    Ok(())
}
/// Resolve only the material factors. Mesh and image buffers stay shared.
pub(super) fn styled<'a>(
    draft: &'a ad_import::Draft,
    layout: &ad_project::edit::Layout,
) -> std::borrow::Cow<'a, [ad_import::Material]> {
    let mut list = std::borrow::Cow::Borrowed(draft.materials.as_slice());
    for (&slot, finish) in &layout.finishes {
        let m = &mut list.to_mut()[slot];
        m.color = finish.color;
        m.roughness = finish.roughness;
        m.metallic = finish.metallic;
    }
    list
}

fn materials(
    root: &Path,
    d: &ad_import::Draft,
    opaque: bool,
    layout: &ad_project::edit::Layout,
) -> Result<Vec<Value>> {
    check_materials(d, opaque)?;
    let mut table = vec![];
    let mut slots = std::collections::BTreeSet::new();
    for (i, m) in styled(d, layout).iter().enumerate() {
        let mut slot = m.name.clone();
        if !valid_slug(&slot) || !slots.insert(slot.to_lowercase()) {
            slot = format!("Fabric{i}");
            while !slots.insert(slot.to_lowercase()) {
                slot.push('_');
            }
        }
        let mut record = json!({"slot":slot,"color_linear":m.color,"roughness":m.roughness,"metallic":m.metallic,"double_sided":m.two_sided});
        for (role, index) in [
            ("base_color", m.base),
            ("normal_y_plus", m.normal),
            ("orm", m.orm),
        ] {
            let Some(index) = index else { continue };
            let img = &d.textures[index];
            let mut rgb = image::RgbImage::from_fn(img.width(), img.height(), |x, y| {
                let [r, g, b, _] = img.get_pixel(x, y).0;
                image::Rgb([r, g, b])
            });
            if role == "orm" {
                for pixel in rgb.pixels_mut() {
                    pixel[1] = (pixel[1] as f32 * m.roughness).round() as u8;
                    pixel[2] = (pixel[2] as f32 * m.metallic).round() as u8;
                }
            }
            let larger = rgb.width().max(rgb.height());
            if larger > 2048 {
                rgb = image::imageops::resize(
                    &rgb,
                    (rgb.width() * 2048 / larger).max(1),
                    (rgb.height() * 2048 / larger).max(1),
                    image::imageops::FilterType::Nearest,
                );
            }
            let mut png = vec![];
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(error)?;
            record[role] = put(root, &format!("m{i}_{role}.png"), &png)?;
        }
        table.push(record);
    }
    Ok(table)
}

pub(super) fn validate_source(s: &Snapshot, d: &ad_import::Draft) -> Result<()> {
    let p = s
        .profile
        .as_ref()
        .ok_or_else(|| error("Choose a captured Full Body"))?;
    if p.meta["origin"] != "ue" {
        return Err(Error::new(
            "AD_SYNTHETIC",
            "Native output disabled for test data",
        ));
    }
    let c = s
        .clip
        .as_ref()
        .ok_or_else(|| error("Preview a compatible captured clip before staging"))?;
    let solved = s
        .layout
        .solved
        .as_ref()
        .ok_or_else(|| error("Accept a fit and transfer weights first"))?;
    if c.profile_hash != p.hash
        || solved.0.skin.bones == 0
        || d.topology_hash() != s.topology
        || d.mesh.faces != solved.0.faces
    {
        return Err(error("Stale profile, weights or topology"));
    }
    if p.meta["mesh"]["path"] != "body.admesh" {
        return Err(error("Unsupported body capture layout"));
    }
    Ok(())
}

pub(super) fn compatible(first: &Snapshot, other: &Snapshot) -> Result<()> {
    let (Some(a), Some(b)) = (&first.profile, &other.profile) else {
        return Err(error("Missing Full Body"));
    };
    if first.topology != other.topology || first.main != other.main || first.inputs != other.inputs
    {
        return Err(error(
            "All sizes must use the same original garment and material inputs.",
        ));
    }
    if a.hash == b.hash || a.meta["source_mesh"] == b.meta["source_mesh"] {
        return Err(error("Duplicate Full Body in the size set."));
    }
    if a.meta["source_skeleton"] != b.meta["source_skeleton"]
        || a.meta["engine_build"] != b.meta["engine_build"]
        || a.rig.0.len() != b.rig.0.len()
        || a.rig
            .0
            .iter()
            .zip(&b.rig.0)
            .any(|(x, y)| x.name != y.name || x.parent != y.parent)
    {
        return Err(error(
            "Choose sizes from the same working skeleton and engine build.",
        ));
    }
    if first.layout.detail != other.layout.detail {
        return Err(error("Use the same triangle detail on every size."));
    }
    if first.layout.finishes != other.layout.finishes {
        return Err(error("Use matching material settings for each size."));
    }
    if first.layout.movement != other.layout.movement {
        return Err(error(
            "Use the same fabric map for each size of this outfit.",
        ));
    }
    if first.layout.body_mask != other.layout.body_mask {
        return Err(error(
            "A shared outfit needs the same body mask on each size.",
        ));
    }
    if !first.layout.body_mask.is_empty()
        && (a.body.corners.len() != b.body.corners.len()
            || a.body
                .corners
                .iter()
                .zip(&b.body.corners)
                .any(|(a, b)| a.uv[0] != b.uv[0]))
    {
        return Err(error("Body UVs differ. Cannot share a body mask."));
    }
    Ok(())
}

fn collect_sizes(
    first: Snapshot,
    d: &ad_import::Draft,
    additional: &[PathBuf],
) -> Result<Vec<Snapshot>> {
    validate_source(&first, d)?;
    if additional.len() >= 8 {
        return Err(error("Up to eight source sizes per outfit."));
    }
    let members = if let [set] = additional
        && set.extension().is_some_and(|s| s == "adsizes")
    {
        sizes::members(set, &first)?
    } else {
        additional
            .iter()
            .enumerate()
            .map(|(i, path)| {
                Scene::open(path)
                    .and_then(|scene| {
                        scene
                            .snapshot()
                            .ok_or_else(|| error("Choose a saved garment project"))
                    })
                    .map_err(|e| error(format!("Size {:02} · {e}", i + 2)))
            })
            .collect::<Result<Vec<_>>>()?
    };
    checked_sizes(first, d, members)
}

fn checked_sizes(
    first: Snapshot,
    d: &ad_import::Draft,
    members: Vec<Snapshot>,
) -> Result<Vec<Snapshot>> {
    validate_source(&first, d)?;
    if members.len() >= 8 {
        return Err(error("Up to eight source sizes per outfit."));
    }
    let mut sizes = vec![first];
    for (i, extra) in members.into_iter().enumerate() {
        let load = || -> Result<Snapshot> {
            validate_source(&extra, d)?;
            for existing in &sizes {
                compatible(existing, &extra)?;
            }
            Ok(extra)
        };
        let size = load().map_err(|e| error(format!("Size {:02} · {e}", i + 2)))?;
        sizes.push(size);
    }
    Ok(sizes)
}

fn verify_capture(base: &Path, probe: &Value, p: &ad_interchange::Profile) -> Result<()> {
    let captures = base.join("Captures");
    check_entry(&captures)?;
    let cap = captures.join(
        p.meta["profile_id"]
            .as_str()
            .ok_or_else(|| error("Missing capture id"))?,
    );
    check_entry(&cap)?;
    let receipt = read_metadata(&cap.join("capture.json"))?;
    if probe["project_id"] != receipt["project_id"]
        || p.meta["engine_build"] != probe["engine_build"]
        || p.hash != receipt["profile"]["sha256"]
        || p.hash != sha256(&ad_interchange::checked_file(&cap, &receipt["profile"])?)
    {
        return Err(Error::new(
            "AD_PROFILE_MISMATCH",
            "Capture does not belong to this editor project and build",
        ));
    }
    Ok(())
}

pub fn stage_test(
    s: Snapshot,
    d: &ad_import::Draft,
    project: &Path,
    slug: &str,
    additional: &[PathBuf],
) -> Result<(PathBuf, Value)> {
    let sizes = collect_sizes(s, d, additional)?;
    stage_checked(sizes, d, project, slug, false)
}

pub(super) fn stage_wardrobe(
    s: Snapshot,
    d: &ad_import::Draft,
    project: &Path,
    slug: &str,
    additional: Vec<Snapshot>,
    opaque: bool,
) -> Result<PathBuf> {
    let sizes = checked_sizes(s, d, additional)?;
    stage_checked(sizes, d, project, slug, opaque).map(|p| p.0)
}

fn stage_checked(
    sizes: Vec<Snapshot>,
    d: &ad_import::Draft,
    project: &Path,
    slug: &str,
    opaque: bool,
) -> Result<(PathBuf, Value)> {
    check_materials(d, opaque)?;
    if !valid_slug(slug) {
        return Err(error(
            "Use a garment name beginning with a letter, up to 40 ASCII letters, numbers or underscores",
        ));
    }
    // Source identity and complete fitted surfaces were checked before
    // this point. Only the derived payloads use the selected draw list.
    let mut sizes = sizes;
    let detail = sizes[0].layout.detail;
    if detail < 100 {
        let reduction = ad_import::Reduction::new(&d.mesh, detail)?;
        for size in &mut sizes {
            let fitted = size
                .layout
                .solved
                .as_mut()
                .ok_or_else(|| error("Missing fit"))?;
            let (mesh, movement) = reduction.compact(&fitted.0, &size.layout.movement)?;
            fitted.0 = std::sync::Arc::new(mesh);
            size.layout.movement = movement.into();
        }
    }
    let s = &sizes[0];
    let p = s.profile.as_ref().unwrap();
    check_entry(project)?;
    if !project.is_file() || project.extension().is_none_or(|e| e != "uproject") {
        return Err(error("Select the paired .uproject copy"));
    }
    let root = project.canonicalize()?;
    let base = root
        .parent()
        .ok_or_else(|| error("Project directory"))?
        .join("Saved");
    check_entry(&base)?;
    let base = base.join("AssDrip");
    check_entry(&base)?;
    let probe = document(&base.join("probe.json"), Kind::Probe)?;
    for capability in ["parametric_wi", "profile", "dataflow", "wardrobe"] {
        if !matches!(
            probe["capabilities"][capability].as_str(),
            Some("available" | "proven")
        ) {
            return Err(Error::new("AD_CAPABILITY", capability));
        }
    }
    if !s.layout.movement.is_empty()
        && !matches!(
            probe["adapter_version"].as_str(),
            Some("1.3.0" | "1.3.1" | "1.3.2" | "1.3.3" | "1.3.4" | "1.3.5" | "1.3.6")
        )
    {
        return Err(Error::new(
            "AD_FABRIC",
            "Fabric needs AssDripEditor 1.3. Install the bundled plugin and check the project again.",
        ));
    }
    let mask_data = if s.layout.body_mask.is_empty() {
        None
    } else {
        if !matches!(
            probe["capabilities"]["mask"].as_str(),
            Some("available" | "proven")
        ) {
            return Err(Error::new(
                "AD_CAPABILITY",
                "The paired editor cannot apply a body mask. Use the matching plugin and refresh the project check.",
            ));
        }
        Some(crate::mask::encode(p, &s.layout.body_mask)?)
    };
    if sizes.len() > 1
        && !matches!(
            probe["adapter_version"].as_str(),
            Some(
                "1.1.0"
                    | "1.1.1"
                    | "1.2.0"
                    | "1.3.0"
                    | "1.3.1"
                    | "1.3.2"
                    | "1.3.3"
                    | "1.3.4"
                    | "1.3.5"
                    | "1.3.6"
            )
        )
    {
        return Err(Error::new(
            "AD_CAPABILITY",
            "Use a matching AssDripEditor 1.1 plugin and run Check project settings again.",
        ));
    }
    for size in &sizes {
        verify_capture(&base, &probe, size.profile.as_ref().unwrap())?;
    }
    let jobs = base.join("jobs");
    if !jobs.try_exists()? {
        fs::create_dir(&jobs)?;
    }
    check_entry(&jobs)?;
    let job = id::<16>()?;
    let build = format!("B_{}", id::<8>()?);
    for entry in fs::read_dir(&jobs)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry.path().join("manifest.json").try_exists()?
            && read_metadata(&entry.path().join("manifest.json"))?["build_id"] == build
        {
            return Err(error("Build ID already exists"));
        }
    }
    let target = jobs.join(&job);
    let temp = jobs.join(format!("{job}.partial"));
    if target.try_exists()? {
        return Err(error("Job ID already exists"));
    }
    fs::create_dir(&temp)?;
    let (sources, tests, digest) = write_sizes(&temp, &sizes)?;
    let table = materials(&temp, d, opaque, &s.layout)?;
    let mut meta = json!({
        "format":"assdrip.job/1","job_id":job,"build_id":build,"garment_slug":slug,
        "mode":"parametric","origin":"ue","revision":s.revision.0,"adapter_major":1,
        "engine":probe["engine"],"engine_build":probe["engine_build"],"project_id":probe["project_id"],
        "authoring_sha256":digest,"sources":sources,
        "materials":table,"tests":tests
    });
    write_fabric(&temp, &mut meta, &s.layout.movement)?;
    if let Some(data) = mask_data {
        meta["mask"] = put(&temp, "body-mask.png", &data)?;
    }
    let encoded = serde_json::to_vec(&meta).map_err(error)?;
    Kind::Job.validate(&meta)?;
    put(&temp, "manifest.json", &encoded)?;
    let checked = load_job(&temp.join("manifest.json"))?;
    match checked.preflight(&probe) {
        Ok(()) => (),
        Err(e)
            if e.code == "AD_CAPABILITY"
                && probe["capabilities"]["parametric_wi"] == "available" => {}
        Err(e) => return Err(e),
    }
    fs::rename(temp, &target)?;
    let file = target.join("manifest.json");
    let pending = json!({"kind":"pending", "manifest":checked.hash, "slug":slug, "engine":meta["engine"], "build":meta["engine_build"],"path":file});
    Ok((file, pending))
}

fn write_fabric(temp: &Path, meta: &mut Value, movement: &[u8]) -> Result<()> {
    if !movement.is_empty() {
        if !movement.contains(&0) || movement.iter().all(|&v| v == 0) {
            return Err(error(
                "Pin part of the garment and leave some fabric free to move.",
            ));
        }
        meta["format"] = json!("assdrip.job/2");
        meta["fabric"] = put(temp, "movement.bin", movement)?;
    }
    Ok(())
}

fn write_sizes(temp: &Path, sizes: &[Snapshot]) -> Result<(Vec<Value>, Vec<Value>, String)> {
    let mut sources = vec![];
    let mut tests = vec![];
    let mut hashes = vec![];
    for (i, s) in sizes.iter().enumerate() {
        // Keep local profile and clip references relative to their own directory.
        // Only the top-level manifest crosses a size directory boundary.
        let prefix = if i == 0 {
            String::new()
        } else {
            format!("size{:02}/", i + 1)
        };
        let dir = temp.join(&prefix);
        if i > 0 {
            fs::create_dir(&dir)?;
        }
        let p = s
            .profile
            .as_ref()
            .ok_or_else(|| error("Expected a Full Body"))?;
        let c = s
            .clip
            .as_ref()
            .ok_or_else(|| error("Each size needs a clip"))?;
        let solved = s
            .layout
            .solved
            .as_ref()
            .ok_or_else(|| error("Missing fit"))?;
        put(&dir, "body.admesh", &p.original.payload)?;
        let body = put(temp, &format!("{prefix}profile.json"), &p.original.json)?;
        let mut motion = Kind::Clip.parse(&c.original.json)?;
        motion["poses"] = put(&dir, "motion.adclip", &c.original.payload)?;
        tests.push(put(
            temp,
            &format!("{prefix}motion.json"),
            &serde_json::to_vec(&motion).map_err(error)?,
        )?);
        let mut garment = solved.0.as_ref().clone();
        let mut data = vec![];
        write_mesh(&mut data, &garment)?;
        hashes.push(sha256(&data));
        garment.skin = Skin {
            bones: 0,
            offsets: vec![0; garment.positions.len() + 1],
            influences: vec![],
        };
        data.clear();
        write_mesh(&mut data, &garment)?;
        let lod = put(temp, &format!("{prefix}garment.admesh"), &data)?;
        sources.push(json!({"profile":body,"lods":[lod]}));
    }
    // The single-source digest stays byte-compatible. Multiple sizes use
    // the SHA-256 of their ordered, fixed-width lower-case hex digests.
    let digest = if hashes.len() == 1 {
        hashes.remove(0)
    } else {
        sha256(hashes.concat().as_bytes())
    };
    Ok((sources, tests, digest))
}

pub fn stage_cli(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let mut arg = || {
        args.next()
            .ok_or_else(|| error("Expected --stage-test project.assdrip copy.uproject GarmentName"))
    };
    let path = PathBuf::from(arg()?);
    let uproject = PathBuf::from(arg()?);
    let slug = arg()?;
    let scene = Scene::open(&path)?;
    let snapshot = scene
        .snapshot()
        .ok_or_else(|| error("Open an editable garment"))?;
    let (file, _) = stage_test(
        snapshot,
        &scene.edit.unwrap().draft,
        &uproject,
        &slug.to_string_lossy(),
        &args.map(PathBuf::from).collect::<Vec<_>>(),
    )?;
    println!("{}", file.display());
    Ok(())
}

pub(super) fn build_result(path: &Path, expected: Option<&str>) -> Result<Value> {
    let job = load_job(&path.with_file_name("manifest.json"))?;
    let result = ad_interchange::load_result(path, &job)?;
    if let Some(expected) = expected
        && expected != job.hash
    {
        return Ok(
            json!({"kind":"mismatch","slug":result["garment_slug"],"build":result["build_id"]}),
        );
    }
    Ok(json!({"kind":"review","report":result,"detail":describe_report(&result)}))
}
pub fn read_report(path: &Path) -> Result<String> {
    let result = build_result(path, None)?;
    Ok(result["detail"].as_str().unwrap_or_default().to_owned())
}
fn describe_report(result: &Value) -> String {
    let mut report = format!(
        "{} · revision {} · {}",
        result["garment_slug"].as_str().unwrap_or_default(),
        result["revision"],
        result["status"].as_str().unwrap_or_default()
    );
    for a in result["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["kind"] == "WI")
    {
        report.push_str(&format!(
            "\n{}",
            a["object_path"].as_str().unwrap_or_default()
        ));
    }
    for (key, value) in result["checks"].as_object().into_iter().flatten() {
        report.push_str(&format!(
            "\n{}   {}",
            key.replace('_', " "),
            value.as_str().unwrap_or_default()
        ));
    }
    for issue in result["issues"].as_array().into_iter().flatten() {
        report.push_str(&format!(
            "\n{}",
            issue["message"].as_str().unwrap_or_default()
        ));
    }
    report
}

pub struct Staging {
    pub slug: String,
    pub sizes: Vec<PathBuf>,
    task: Option<Receiver<Result<String>>>,
    report: Option<String>,
    pub fitting: sizes::Selection,
}
impl Default for Staging {
    fn default() -> Self {
        Self {
            slug: "Garment".into(),
            sizes: vec![],
            task: None,
            report: None,
            fitting: Default::default(),
        }
    }
}
impl Staging {
    pub fn poll(&mut self, message: &mut String) {
        if let Some(task) = &self.task {
            let result = match task.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(error("Job writer stopped")),
            };
            *message = match result {
                Ok(report) => {
                    let title = report.lines().next().unwrap_or_default().to_owned();
                    self.report = Some(report);
                    title
                }
                Err(e) => e.to_string(),
            };
            self.task = None;
            self.fitting.finished();
        }
    }
    pub fn report(&mut self, ui: &mut Ui) {
        self.fitting.cancel_ui(ui);
        let Some(report) = &self.report else { return };
        let mut open = true;
        egui::Window::new("Unreal Engine · AssDrip")
            .open(&mut open)
            .default_width(510.)
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                ui.label(report);
                if ui.button("Copy report").clicked() {
                    ui.ctx().copy_text(report.clone());
                }
            });
        if !open {
            self.report = None;
        }
    }
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    fn start(&mut self, ui: &mut Ui, task: impl FnOnce() -> Result<String> + Send + 'static) {
        self.queue(ui, task);
        ui.close();
    }
    fn queue(&mut self, ui: &Ui, task: impl FnOnce() -> Result<String> + Send + 'static) {
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        let ctx = ui.ctx().clone();
        self.task = Some(recv);
        std::thread::spawn(move || {
            let _ = send.send(task());
            ctx.request_repaint();
        });
    }
    pub fn setup(&mut self, ui: &mut Ui) {
        if !self.busy()
            && let Some((engine, folder)) = bundle::choose()
        {
            self.queue(ui, move || bundle::setup(&engine, &folder));
        }
    }
    pub fn project_actions(&mut self, ui: &mut Ui) {
        if ui
            .add_enabled(!self.busy(), egui::Button::new("New Unreal project…"))
            .on_hover_text(
                "Create a fresh authoring project with the bundled AssDripEditor plugin.",
            )
            .clicked()
        {
            self.setup(ui);
            ui.close();
            return;
        }
        if ui
            .add_enabled(self.task.is_none(), egui::Button::new("Open UE result…"))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("UE job result", &["json"])
                .pick_file()
        {
            self.start(ui, move || read_report(&path));
        }
    }
    pub fn controls(&mut self, ui: &mut Ui, scene: &Scene, cards: &[Card]) {
        if self.task.is_some() {
            ui.spinner();
            return;
        }
        caption(ui, "UNREAL ENGINE   /   TEST COPY");
        ui.text_edit_singleline(&mut self.slug);
        if !scene.work.ready() || scene.matching.enabled || scene.brushes.active() {
            ui.weak("Finish the current edit and return from Match pose before staging.");
            return;
        }
        if let Some(task) = self.fitting.controls(ui, scene, cards) {
            self.start(ui, task);
            return;
        }
        let grouped = self
            .sizes
            .iter()
            .any(|p| p.extension().is_some_and(|s| s == "adsizes"));
        if grouped {
            ui.label("Saved size set  ·  1 wardrobe item");
        } else {
            ui.label(format!(
                "{} source sizes  ·  1 wardrobe item",
                1 + self.sizes.len()
            ));
        }
        ui.weak("Size 01 uses this project. Additional sizes use their saved fit and clip at staging time.");
        let mut remove = None;
        for (i, path) in self.sizes.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("×").clicked() {
                    remove = Some(i);
                }
                let name = path.parent().and_then(Path::file_name).unwrap_or_default();
                let label = if grouped {
                    format!("Set   {}", name.to_string_lossy())
                } else {
                    format!("Size {:02}   {}", i + 2, name.to_string_lossy())
                };
                ui.label(label).on_hover_text(path.display().to_string());
            });
        }
        if let Some(i) = remove {
            self.sizes.remove(i);
        }
        if self.sizes.is_empty()
            && ui.small_button("Load size set…").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("Fitted size set", &["adsizes"])
                .pick_file()
        {
            self.sizes.push(file);
        }
        if !grouped
            && self.sizes.len() < 7
            && ui.small_button("Add saved size…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("AssDrip project", &["assdrip"])
                .pick_file()
            && !self.sizes.contains(&path)
        {
            self.sizes.push(path);
        }
        ui.weak("Prepare a parametric job for a paired project copy. UE will recalculate all weights, including rigid assignments. Check the fit and resizing in the editor.");
        if ui.button("Select test project…").clicked()
            && let Some(s) = scene.snapshot()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Unreal project copy", &["uproject"])
                .pick_file()
        {
            let d = Arc::clone(&scene.edit.as_ref().unwrap().draft);
            let slug = self.slug.clone();
            let sizes = self.sizes.clone();
            self.start(ui, move || {
                let (p,_)=stage_test(s,&d,&path,&slug,&sizes)?;
                let job=p.parent().unwrap().file_name().unwrap().to_string_lossy();
                Ok(format!("Test request prepared\n{}\nChoose Tools > AssDrip > Build pending test job in your paired project. To select this specific job, run this in the UE Python console.\nimport assdrip_trial\nassdrip_trial.load_assdrip_job('{job}')",p.display()))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_checks_the_staged_manifest_even_for_the_same_garment() -> Result<()> {
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/result.json");
        let job = load_job(&file.with_file_name("manifest.json"))?;
        let valid = build_result(&file, Some(&job.hash))?;
        assert_eq!(valid["kind"], "review");
        assert_eq!(valid["report"]["status"], "failed");
        assert_eq!(valid["detail"], read_report(&file)?);
        let other = build_result(&file, Some(&"0".repeat(64)))?;
        assert_eq!(other["kind"], "mismatch");
        assert_eq!(other["slug"], valid["report"]["garment_slug"]);
        assert!(other.get("report").is_none());
        Ok(())
    }
    #[test]
    fn synthetic_trial_never_writes_to_project() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let s = Scene::import(&root.join("vest.obj"), Some(p))?;
        let temp = tempfile::tempdir()?;
        let editor = temp.path().join("Lab.uproject");
        fs::write(&editor, "{}")?;
        let err = stage_test(
            s.snapshot().unwrap(),
            &s.edit.unwrap().draft,
            &editor,
            "Vest",
            &[],
        )
        .unwrap_err();
        assert_eq!(err.code, "AD_SYNTHETIC");
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        assert!(valid_slug("Cloth_01"));
        assert!(!valid_slug("../Cloth"));
        Ok(())
    }
    #[test]
    fn four_size_packet_roundtrips_with_independent_clips_and_static_lods() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed");
        let data = root.join("data");
        let fixture = load_job(&root.join("manifest.json"))?;
        let mut meta = fixture.meta;
        meta["mode"] = json!("parametric");
        let mut sizes = vec![];
        for i in 1..=4 {
            let mut profile = ad_interchange::load_profile(&data.join("profile.json"))?;
            let mut clip = ad_interchange::load_clip(&data.join("hinge.json"), &profile)?;
            profile.meta["source_mesh"] = json!(format!("/Game/Synthetic/Body{i}.Body{i}"));
            profile.meta["profile_id"] = json!(format!("{i:032x}"));
            profile.original.json = serde_json::to_vec(&profile.meta).unwrap();
            profile.hash = sha256(&profile.original.json);
            clip.profile_hash = profile.hash.clone();
            let mut motion = Kind::Clip.parse(&clip.original.json)?;
            motion["profile_sha256"] = json!(profile.hash);
            clip.original.json = serde_json::to_vec(&motion).unwrap();
            let mut s = Scene::import(&data.join("vest.obj"), Some(Arc::new(profile)))?;
            let mut m = fixture.sources[0].lods[0].clone();
            for v in &mut m.positions {
                v.x *= 1. + i as f64 / 100.;
            }
            let g = s.edit.as_mut().unwrap();
            g.history.current.solved = Some(ad_project::edit::Solved(Arc::new(m)));
            g.linked_clip = Some(Arc::new(clip));
            let next = s.snapshot().unwrap();
            if let Some(first) = sizes.first() {
                compatible(first, &next)?;
            }
            sizes.push(next);
        }
        assert!(compatible(&sizes[0], &sizes[0]).is_err());
        let group = tempfile::tempdir()?;
        let mut rows = vec![];
        for (i, s) in sizes.iter().enumerate() {
            let folder = group.path().join(format!("Size{:02}", i + 1));
            ad_project::storage::Directory::create(&folder)?.save(s, false)?;
            rows.push(json!({"item":s.item_id,"profile":s.profile.as_ref().unwrap().hash}));
        }
        let index = group.path().join("sizes.adsizes");
        let write = |rows: &[Value]| {
            fs::write(
                &index,
                json!({"format":"assdrip.sizes/1","sizes":rows}).to_string(),
            )
        };
        write(&rows)?;
        assert_eq!(sizes::members(&index, &sizes[0])?.len(), 3);
        assert!(sizes::members(&index, &sizes[1]).is_err());
        rows.swap(2, 3);
        write(&rows)?;
        assert!(sizes::members(&index, &sizes[0]).is_err());
        let dir = tempfile::tempdir()?;
        let (sources, tests, digest) = write_sizes(dir.path(), &sizes)?;
        fs::create_dir(dir.path().join("data"))?;
        fs::copy(data.join("base.png"), dir.path().join("data/base.png"))?;
        meta["sources"] = json!(sources);
        meta["tests"] = json!(tests);
        meta["authoring_sha256"] = json!(digest);
        let manifest = dir.path().join("manifest.json");
        fs::write(&manifest, serde_json::to_vec(&meta).unwrap())?;
        let job = load_job(&manifest)?;
        assert_eq!((job.sources.len(), job.clips.len()), (4, 4));
        for (src, clip) in job.sources.iter().zip(&job.clips) {
            assert_eq!(clip.profile_hash, src.profile.hash);
            assert_eq!(src.lods[0].skin.bones, 0);
        }
        assert_ne!(
            job.sources[0].lods[0].positions,
            job.sources[3].lods[0].positions
        );
        let mut map = vec![0; job.sources[0].lods[0].positions.len()];
        assert!(write_fabric(dir.path(), &mut meta, &map).is_err());
        map[1] = 127;
        write_fabric(dir.path(), &mut meta, &map)?;
        fs::write(&manifest, serde_json::to_vec(&meta).unwrap())?;
        let with_fabric = load_job(&manifest)?;
        assert_eq!(with_fabric.meta["format"], "assdrip.job/2");
        let mut mixed = with_fabric.meta.clone();
        mixed["format"] = json!("assdrip.job/1");
        assert!(Kind::Job.validate(&mixed).is_err());
        let mut absent = with_fabric.meta;
        absent.as_object_mut().unwrap().remove("fabric");
        assert!(Kind::Job.validate(&absent).is_err());
        fs::write(dir.path().join("movement.bin"), vec![1; map.len()])?;
        assert!(load_job(&manifest).is_err());
        fs::write(dir.path().join("movement.bin"), &map)?;
        let mut short = meta.clone();
        let data = &map[1..];
        fs::write(dir.path().join("movement.bin"), data)?;
        short["fabric"]["bytes"] = json!(data.len());
        short["fabric"]["sha256"] = json!(sha256(data));
        fs::write(&manifest, serde_json::to_vec(&short).unwrap())?;
        assert!(matches!(load_job(&manifest), Err(e) if e.code == "AD_FABRIC"));
        fs::write(dir.path().join("movement.bin"), &map)?;
        fs::write(&manifest, serde_json::to_vec(&meta).unwrap())?;
        sizes[1].layout.movement = map.into();
        assert!(compatible(&sizes[0], &sizes[1]).is_err());
        sizes[1].layout.movement = Default::default();
        fs::write(dir.path().join("size03/garment.admesh"), b"truncated")?;
        assert!(load_job(&manifest).is_err());
        sizes[1].layout.body_mask.push([4, 1, 16]);
        assert!(compatible(&sizes[0], &sizes[1]).is_err());
        sizes[2].topology.clear();
        assert!(compatible(&sizes[0], &sizes[2]).is_err());
        Ok(())
    }
    #[test]
    fn working_copy_notice_does_not_block_staging_or_excuse_other_warnings() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import");
        let mut d = ad_import::read(&root.join("panel.glb"))?;
        d.warnings.push(ad_import::WORKING_COPY_NOTICE.to_owned());
        check_materials(&d, false)?;
        d.warnings.push(ad_import::ALPHA_WARNING.to_owned());
        assert!(check_materials(&d, false).is_err());
        check_materials(&d, true)?;
        d.warnings
            .push("Missing UV0. Geometry preview only.".into());
        assert!(check_materials(&d, true).is_err());
        Ok(())
    }

    #[test]
    fn opaque_export_requires_explicit_review_and_preserves_input_alpha() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import");
        let mut d = ad_import::read(&root.join("panel.glb"))?;
        d.warnings.push(ad_import::ALPHA_WARNING.to_owned());
        d.materials[0].base = Some(d.textures.len());
        d.textures.push(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([31, 80, 174, 42]),
        ));
        let temp = tempfile::tempdir()?;
        assert!(materials(temp.path(), &d, false, &ad_project::edit::Layout::new(0)).is_err());
        assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        materials(temp.path(), &d, true, &ad_project::edit::Layout::new(0))?;
        let rgb = image::open(temp.path().join("m0_base_color.png")).map_err(error)?;
        assert!(!rgb.color().has_alpha());
        assert_eq!(rgb.to_rgb8().get_pixel(0, 0).0, [31, 80, 174]);
        assert_eq!(d.textures.last().unwrap().get_pixel(0, 0).0[3], 42);
        assert!(check_materials(&d, false).is_err());
        d.warnings
            .push("Missing UV0. Geometry preview only.".to_string());
        assert!(check_materials(&d, true).is_err());
        Ok(())
    }

    #[test]
    fn packed_orm_includes_factors_once() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/import");
        let mut d = ad_import::read(&root.join("panel.glb"))?;
        let index = d.textures.len();
        d.textures.push(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([255, 128, 0, 255]),
        ));
        d.materials[0].orm = Some(index);
        d.materials[0].roughness = 0.5;
        let temp = tempfile::tempdir()?;
        let table = materials(temp.path(), &d, false, &ad_project::edit::Layout::new(0))?;
        let bytes = ad_interchange::checked_file(temp.path(), &table[0]["orm"])?;
        let img = image::load_from_memory(&bytes).map_err(error)?.to_rgb8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 64, 0]);
        let tint = ad_project::edit::Finish {
            color: [0.5, 1., 0.25],
            roughness: 0.25,
            metallic: 0.,
        };
        let mut layout = ad_project::edit::Layout::new(0);
        layout.finishes.insert(0, tint);
        let dir = tempfile::tempdir()?;
        let tinted = materials(dir.path(), &d, false, &layout)?;
        assert_eq!(tinted[0]["color_linear"], json!(tint.color));
        let bytes = ad_interchange::checked_file(dir.path(), &tinted[0]["orm"])?;
        let img = image::load_from_memory(&bytes).map_err(error)?.to_rgb8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 32, 0]);
        assert_eq!(d.materials[0].roughness, 0.5);
        Ok(())
    }
}
