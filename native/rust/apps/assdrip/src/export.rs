//! Explicit integration-test requests for an editor copy. Release preflight
//! stays locked until a probe from the paired build reports proven support.
use super::*;
use ad_domain::kernel::publish;
use ad_interchange::{Kind, MeshPacket, check_entry, document, load_job, read_metadata, sha256};
use ad_project::{
    edit::Layout,
    storage::{Snapshot, SnapshotData},
};
use image::ImageEncoder;
use serde_json::{Value, json};
use std::borrow::Borrow;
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
// Bind approval and the ordered slot names to this exact immutable
// draft. A staging operation must complete both before writing files.
struct CheckedMaterials<'a>(&'a ad_import::Draft, Vec<String>);

fn check_materials<'a>(
    d: &'a ad_import::Draft,
    opaque: bool,
    slug: &str,
) -> Result<CheckedMaterials<'a>> {
    let names = std::iter::once(slug).chain(d.materials.iter().map(|m| m.name.as_str()));
    let (_, slots) = publish::materials(
        std::iter::once((None, d.warnings.as_slice(), true)),
        opaque,
        true,
        names,
    )
    .map_err(error)?;
    if d.materials.len() != slots.len() {
        return Err(error("Could not check the garment."));
    }
    Ok(CheckedMaterials(d, slots))
}

/// Review the whole selection before staging any garment.
pub(super) fn check_pieces<'a>(
    pieces: impl ExactSizeIterator<Item = (Option<&'a str>, &'a [String], bool)> + Clone,
    opaque: bool,
    clip: bool,
) -> Result<Vec<String>> {
    publish::materials(pieces, opaque, clip, std::iter::empty())
        .map(|r| r.0)
        .map_err(error)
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
    CheckedMaterials(d, slots): CheckedMaterials<'_>,
    layout: &ad_project::edit::Layout,
) -> Result<Vec<Value>> {
    use ad_domain::kernel::texture::{self, Format};
    let mut table = vec![];
    for (i, (m, slot)) in styled(d, layout).iter().zip(slots).enumerate() {
        let mut record = json!({"slot":slot,"color_linear":m.color,"roughness":m.roughness,"metallic":m.metallic,"double_sided":m.two_sided});
        for (role, index) in [
            ("base_color", m.base),
            ("normal_y_plus", m.normal),
            ("orm", m.orm),
        ] {
            let Some(index) = index else { continue };
            let img = &d.textures[index];
            let format = if role == "orm" {
                Format::Orm {
                    roughness: m.roughness,
                    metallic: m.metallic,
                }
            } else {
                Format::Rgb
            };
            let rgb = texture::prepare(img.as_raw(), img.dimensions(), 2048, format)
                .map_err(|_| error("Could not prepare a material texture."))?;
            let mut png = vec![];
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(
                    &rgb.bytes,
                    rgb.width,
                    rgb.height,
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(error)?;
            record[role] = put(root, &format!("m{i}_{role}.png"), &png)?;
        }
        table.push(record);
    }
    Ok(table)
}

pub(super) fn source(
    p: Option<&ad_interchange::Profile>,
    clip: Option<&ad_interchange::Clip>,
    layout: &Layout,
) -> publish::Source {
    let fit = layout.solved.as_ref();
    publish::Source {
        profile: p.is_some(),
        captured: p.is_some_and(|p| p.meta["origin"] == "ue"),
        clip: clip.is_some(),
        fit: fit.is_some(),
        linked: clip.zip(p).is_some_and(|(c, p)| c.profile_hash == p.hash),
        weighted: fit.is_some_and(|m| m.0.skin.bones != 0),
        layout: p.is_some_and(|p| p.meta["mesh"]["path"] == "body.admesh"),
        ..Default::default()
    }
}

/// Retain the identity we staged instead of reopening the manifest to
/// discover a job ID that could already belong to a different export.
pub(super) struct Receipt {
    pub id: String,
    pub manifest: PathBuf,
    pub hash: String,
}

// Scope the lazy digest to an immutable borrow of this exact garment.
// An additional size can never substitute its own declared topology.
pub(super) struct GarmentSource<'a> {
    draft: &'a ad_import::Draft,
    topology: std::cell::OnceCell<String>,
}

impl<'a> GarmentSource<'a> {
    pub(super) fn new(draft: &'a ad_import::Draft) -> Self {
        Self {
            draft,
            topology: Default::default(),
        }
    }

    pub(super) fn check(
        &self,
        s: &SnapshotData<impl Borrow<Layout>, impl Sized>,
        (phase, detail): (u8, String),
    ) -> Result<()> {
        let fit = s.layout.borrow().solved.as_ref();
        match phase {
            3 => Err(Error::new("AD_SYNTHETIC", detail)),
            1 | 4
                if self.topology.get_or_init(|| self.draft.topology_hash()) != &s.topology
                    || fit.is_none_or(|m| self.draft.mesh.faces != m.0.faces) =>
            {
                Err(error("Stale profile, weights or topology"))
            }
            1 => Ok(()),
            _ => Err(error(detail)),
        }
    }

    // Only the primary is present before opening a list of files. Validate
    // all loaded sizes together, but report each pair before the next row.
    fn admit(
        &self,
        first: &Snapshot,
        members: &[Snapshot],
        additional: usize,
        paired: bool,
    ) -> Result<()> {
        let row = |s: &Snapshot| source(s.profile.as_deref(), s.clip.as_deref(), &s.layout);
        let mut rows = [row(first); 8];
        // An oversized list is rejected on the primary, before visiting its members.
        let extra = rows[1..].get_mut(..members.len()).unwrap_or_default();
        let n = extra.len();
        for (i, (entry, s)) in extra.iter_mut().zip(members).enumerate() {
            *entry = row(s);
            if paired && let Some(p) = &s.profile {
                relations(&members[..i], p, &mut entry.prior);
            }
        }
        let failed = || error("Could not check the garment.");
        let mut review = publish::sources(&rows[..=n], additional).ok_or_else(failed)?;
        self.check(first, review.next().ok_or_else(failed)?)?;
        for (i, extra) in members.iter().enumerate() {
            let context = |e| error(format!("Size {:02} · {e}", i + 2));
            self.check(extra, review.next().ok_or_else(failed)?)
                .map_err(context)?;
            if !paired {
                compatible_next(first, &members[..i], extra).map_err(context)?;
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self, s: &Snapshot) -> Result<()> {
        self.admit(s, &[], 0, false)
    }

    fn checked_sizes(
        &self,
        first: Snapshot,
        mut members: Vec<Snapshot>,
        paired: bool,
    ) -> Result<Vec<Snapshot>> {
        self.admit(&first, &members, members.len(), paired)?;
        members.insert(0, first);
        Ok(members)
    }

    pub(super) fn stage(
        &self,
        submission: crate::studio::Submission,
        project: &Path,
        slug: &str,
        opaque: bool,
    ) -> Result<Receipt> {
        let (first, members, paired) = submission.into_parts();
        let sizes = self.checked_sizes(first, members, paired)?;
        stage_checked(sizes, self.draft, project, slug, opaque).map(|p| p.0)
    }
}

fn relations(previous: &[Snapshot], b: &ad_interchange::Profile, flags: &mut [u8]) {
    for (flag, size) in flags.iter_mut().zip(previous) {
        *flag = size.profile.as_ref().map_or(4, |p| {
            u8::from(p.hash == b.hash)
                | (u8::from(p.meta["source_mesh"] == b.meta["source_mesh"]) << 1)
        });
    }
}

pub(super) fn compatible<L: Borrow<Layout>, I: PartialEq>(
    first: &SnapshotData<L, I>,
    other: &SnapshotData<L, I>,
) -> Result<()> {
    compatible_next(first, &[], other)
}

/// Only pass sizes already accepted against this primary. Loading and
/// validating each project still precedes every cross-size comparison.
pub(super) fn compatible_next<L: Borrow<Layout>, I: PartialEq>(
    first: &SnapshotData<L, I>,
    accepted: &[Snapshot],
    other: &SnapshotData<L, I>,
) -> Result<()> {
    let (Some(a), Some(b)) = (&first.profile, &other.profile) else {
        return Err(error("Missing Full Body"));
    };
    use ad_domain::kernel::profiles::{self, Size, SizePair};
    let left = first.layout.borrow();
    let right = other.layout.borrow();
    let same = SizePair {
        topology: first.topology == other.topology,
        main: first.main == other.main,
        inputs: first.inputs == other.inputs,
        profile: a.hash == b.hash,
        mesh: a.meta["source_mesh"] == b.meta["source_mesh"],
        skeleton: a.meta["source_skeleton"] == b.meta["source_skeleton"],
        build: a.meta["engine_build"] == b.meta["engine_build"],
        hierarchy: a.rig.same_hierarchy(&b.rig),
        detail: left.detail == right.detail,
        finishes: left.finishes == right.finishes,
    };
    // One sentinel beyond the six previous secondary sizes suffices.
    let mut flags = [0; 7];
    let prior = &mut flags[..accepted.len().min(7)];
    relations(accepted, b, prior);
    profiles::compatible_set(
        same,
        Size {
            fabric: &left.movement,
            mask: &left.body_mask,
            body: &a.body.corners,
        },
        Size {
            fabric: &right.movement,
            mask: &right.body_mask,
            body: &b.body.corners,
        },
        prior,
    )
    .map_err(error)
}

fn collect_sizes(
    first: Snapshot,
    d: &ad_import::Draft,
    additional: &[PathBuf],
) -> Result<Vec<Snapshot>> {
    let source = GarmentSource::new(d);
    source.admit(&first, &[], additional.len(), false)?;
    if additional.is_empty() {
        return Ok(vec![first]);
    }
    if let [set] = additional
        && set.extension().is_some_and(|s| s == "adsizes")
    {
        let members = sizes::members(set, &first)?;
        return source.checked_sizes(first, members, true);
    }
    let members = additional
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
        .collect::<Result<Vec<_>>>()?;
    source.checked_sizes(first, members, false)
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
    {
        return Err(Error::new(
            "AD_PROFILE_MISMATCH",
            "Capture does not belong to this editor project and build",
        ));
    }
    // The pinned receipt now names exactly this profile. Stream the opened
    // file through the same size, final-path and digest checks just once.
    ad_interchange::verify_file(&cap, &receipt["profile"])
}

pub fn stage_test(
    s: Snapshot,
    d: &ad_import::Draft,
    project: &Path,
    slug: &str,
    additional: &[PathBuf],
) -> Result<(PathBuf, Value)> {
    let sizes = collect_sizes(s, d, additional)?;
    let (receipt, meta) = stage_checked(sizes, d, project, slug, false)?;
    let file = receipt.manifest;
    let pending = json!({"kind":"pending", "manifest":receipt.hash, "slug":slug, "engine":meta["engine"], "build":meta["engine_build"],"path":file});
    Ok((file, pending))
}

fn check_probe<T>(
    probe: &Value,
    fabric: bool,
    mask: bool,
    sizes: usize,
    encode: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    let caps = ["parametric_wi", "profile", "dataflow", "wardrobe", "mask"]
        .map(|key| probe["capabilities"][key].as_str().unwrap_or_default());
    let version = probe["adapter_version"].as_str().unwrap_or_default();
    let review = publish::probe(version, caps, fabric, mask, sizes)
        .ok_or_else(|| error("Could not check the editor version."))?;
    let encoded = (review.before != 0).then(encode).transpose()?;
    review
        .result
        .map_err(|(code, detail)| Error::new(code, detail))?;
    Ok(encoded)
}

fn stage_checked(
    sizes: Vec<Snapshot>,
    d: &ad_import::Draft,
    project: &Path,
    slug: &str,
    opaque: bool,
) -> Result<(Receipt, Value)> {
    let checked = check_materials(d, opaque, slug)?;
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
    let mask_data = check_probe(
        &probe,
        !s.layout.movement.is_empty(),
        !s.layout.body_mask.is_empty(),
        sizes.len(),
        || crate::mask::encode(p, &s.layout.body_mask),
    )?;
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
    let table = materials(&temp, checked, &s.layout)?;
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
    let receipt = put(&temp, "manifest.json", &encoded)?;
    let checked = staged_job(&temp, &receipt)?;
    checked.check_staging(&probe)?;
    fs::rename(temp, &target)?;
    let issued = Receipt {
        id: job,
        manifest: target.join("manifest.json"),
        hash: checked.hash,
    };
    Ok((issued, meta))
}

fn staged_job(root: &Path, receipt: &Value) -> Result<ad_interchange::Job> {
    let expected = receipt["sha256"].as_str().unwrap_or_default();
    ad_interchange::load_job_checked(&root.join("manifest.json"), Some(expected))
}

fn write_fabric(temp: &Path, meta: &mut Value, movement: &[u8]) -> Result<()> {
    if !movement.is_empty() {
        if !ad_domain::kernel::job::fabric(movement, None) {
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
        let (data, hash) = MeshPacket::new(&solved.0)?.static_lod()?;
        hashes.push(hash);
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

pub fn stage_cli(
    path: &Path,
    uproject: &Path,
    slug: &str,
    extra: &[std::ffi::OsString],
) -> Result<()> {
    let scene = Scene::open(path)?;
    let snapshot = scene
        .snapshot()
        .ok_or_else(|| error("Open an editable garment"))?;
    let (file, _) = stage_test(
        snapshot,
        &scene.edit.unwrap().draft,
        uproject,
        slug,
        &extra.iter().map(PathBuf::from).collect::<Vec<_>>(),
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
            && let Some(path) = crate::choose_file("report")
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
            && let Some(file) = crate::choose_file("size")
        {
            self.sizes.push(file);
        }
        if !grouped
            && self.sizes.len() < 7
            && ui.small_button("Add saved size…").clicked()
            && let Some(path) = crate::choose_file("project")
            && !self.sizes.contains(&path)
        {
            self.sizes.push(path);
        }
        ui.weak("Prepare a parametric job for a paired project copy. UE will recalculate all weights, including rigid assignments. Check the fit and resizing in the editor.");
        if ui.button("Select test project…").clicked()
            && let Some(s) = scene.snapshot()
            && let Some(path) = crate::choose_file("projectCopy")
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
    fn staged_manifest_rejects_another_valid_job_of_the_same_length() -> Result<()> {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/parametric");
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let data = root.join("data");
        fs::create_dir(&data)?;
        for entry in fs::read_dir(fixture.join("data"))? {
            let file = entry?;
            fs::copy(file.path(), data.join(file.file_name()))?;
        }
        let mut meta = load_job(&fixture.join("manifest.json"))?.meta;
        let encoded = serde_json::to_vec(&meta).unwrap();
        let receipt = put(root, "manifest.json", &encoded)?;
        let original = staged_job(root, &receipt)?;
        meta["build_id"] = json!("B_fedcba9876543210");
        let changed = serde_json::to_vec(&meta).unwrap();
        assert_eq!(encoded.len(), changed.len());
        let path = root.join("manifest.json");
        fs::write(&path, changed)?;
        assert_ne!(load_job(&path)?.hash, original.hash);
        assert!(matches!(staged_job(root, &receipt), Err(e) if e.code == "AD_JOB_CONFLICT"));
        Ok(())
    }

    #[test]
    fn report_checks_the_staged_manifest_even_for_the_same_garment() -> Result<()> {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/result.json");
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
    fn probe_checks_capabilities_before_fabric_and_mask_before_size_version() -> Result<()> {
        let mut probe = json!({"adapter_version":"1.0.0","capabilities":{
            "parametric_wi":"proven", "profile":"available", "mask":"available"
        }});
        let failed_mask = || Err::<u8, _>(Error::new("AD_MASK", "Invalid mask"));
        let err = check_probe(&probe, true, true, 8, failed_mask).unwrap_err();
        assert_eq!(
            (err.code, err.detail.as_str()),
            ("AD_CAPABILITY", "dataflow")
        );
        probe["capabilities"]["dataflow"] = json!("available");
        probe["capabilities"]["wardrobe"] = json!("proven");
        assert_eq!(
            check_probe(&probe, true, true, 8, failed_mask)
                .unwrap_err()
                .code,
            "AD_FABRIC"
        );
        assert_eq!(
            check_probe(&probe, false, true, 8, failed_mask)
                .unwrap_err()
                .code,
            "AD_MASK"
        );
        assert_eq!(
            check_probe(&probe, false, false, 8, failed_mask)
                .unwrap_err()
                .code,
            "AD_CAPABILITY"
        );
        assert_eq!(check_probe(&probe, false, false, 1, failed_mask)?, None);
        probe["adapter_version"] = json!("1.3.6");
        assert_eq!(check_probe(&probe, true, true, 8, || Ok(37))?, Some(37));
        Ok(())
    }
    #[test]
    fn fitted_sources_keep_error_order_and_share_only_the_draft_digest() -> Result<()> {
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let draft = ad_import::read(&data.join("vest.obj"))?;
        let source = GarmentSource::new(&draft);
        let sample = |id: usize| -> Result<Snapshot> {
            // In-memory metadata only. No native capture or job is produced.
            let mut profile = ad_interchange::load_profile(&data.join("profile.json"))?;
            let mut clip = ad_interchange::load_clip(&data.join("hinge.json"), &profile)?;
            profile.meta["origin"] = json!("ue");
            profile.meta["source_mesh"] = json!(format!("test{id}"));
            profile.hash = format!("{id:064x}");
            clip.profile_hash = profile.hash.clone();
            let mut mesh = draft.mesh.clone();
            mesh.skin.bones = 1;
            let mut layout = ad_project::edit::Layout::new(draft.parts.len());
            layout.solved = Some(ad_project::edit::Solved(Arc::new(mesh)));
            Ok(Snapshot {
                item_id: id.to_string(),
                revision: ad_domain::Revision(1),
                main: "vest.obj".into(),
                inputs: draft.inputs.clone(),
                layout,
                topology: draft.topology_hash(),
                visible: true,
                profile: Some(Arc::new(profile)),
                clip: Some(Arc::new(clip)),
            })
        };
        let mut first = sample(0)?;
        let mut members = (1..=8).map(sample).collect::<Result<Vec<_>>>()?;
        let failed = |first: &Snapshot, members: &[Snapshot]| {
            source
                .admit(first, members, members.len(), false)
                .unwrap_err()
                .detail
        };
        let profile = Arc::get_mut(first.profile.as_mut().unwrap()).unwrap();
        profile.meta["origin"] = json!("synthetic");
        profile.meta["mesh"]["path"] = json!("old.admesh");
        first.topology.clear();
        assert_eq!(
            source.admit(&first, &members, 8, false).unwrap_err().code,
            "AD_SYNTHETIC"
        );
        assert!(source.topology.get().is_none());
        Arc::get_mut(first.profile.as_mut().unwrap()).unwrap().meta["origin"] = json!("ue");
        assert_eq!(
            failed(&first, &members),
            "Stale profile, weights or topology"
        );
        first.topology = source.topology.get().unwrap().clone();
        assert_eq!(failed(&first, &members), "Unsupported body capture layout");
        Arc::get_mut(first.profile.as_mut().unwrap()).unwrap().meta["mesh"]["path"] =
            json!("body.admesh");
        assert_eq!(
            failed(&first, &members),
            "Up to eight source sizes per outfit."
        );
        members.pop();
        source.admit(&first, &members, 7, false)?;
        // Index and Studio each compare with the primary while loading.
        // Duplicate secondary bodies still fail only after their own source.
        let paired = |members: &[Snapshot]| {
            for member in members {
                compatible(&first, member)?;
            }
            source.admit(&first, members, members.len(), true)
        };
        paired(&members)?;
        let repeated = members[0].profile.as_ref().unwrap().meta["source_mesh"].clone();
        let other = Arc::get_mut(members[1].profile.as_mut().unwrap()).unwrap();
        let original = other.meta["source_mesh"].take();
        other.meta["source_mesh"] = repeated;
        let duplicate = "Size 03 · AD_EXPORT  Duplicate Full Body in the size set.";
        assert_eq!(paired(&members).unwrap_err().detail, duplicate);
        assert_eq!(failed(&first, &members), duplicate);
        let clip = members[1].clip.take();
        assert_eq!(
            paired(&members).unwrap_err().detail,
            failed(&first, &members)
        );
        assert!(failed(&first, &members).starts_with("Size 03 · AD_EXPORT  Preview"));
        members[1].clip = clip;
        let fit = &mut members[1].layout.solved.as_mut().unwrap().0;
        Arc::make_mut(fit).faces[0].slot += 1;
        assert_eq!(
            paired(&members).unwrap_err().detail,
            failed(&first, &members)
        );
        assert!(failed(&first, &members).starts_with("Size 03 · AD_EXPORT  Stale"));
        members[1].layout.solved = members[0].layout.solved.clone();
        Arc::get_mut(members[1].profile.as_mut().unwrap())
            .unwrap()
            .meta["source_mesh"] = original;
        paired(&members)?;
        let prior = members[1].profile.take();
        members[0].main.clear();
        assert_eq!(
            compatible_next(&first, &members, &members[0])
                .unwrap_err()
                .detail,
            "Up to eight source sizes per outfit."
        );
        assert_eq!(
            compatible_next(&first, &members[..2], &members[0])
                .unwrap_err()
                .detail,
            "Missing Full Body"
        );
        members[1].profile = prior;
        members[1].clip = None;
        assert!(failed(&first, &members).starts_with("Size 02 · AD_EXPORT  All sizes"));
        members[0].main.clone_from(&first.main);
        assert!(failed(&first, &members).starts_with("Size 03 · AD_EXPORT  Preview"));
        let fit = &mut members[0].layout.solved.as_mut().unwrap().0;
        Arc::make_mut(fit).faces[0].slot += 1;
        assert!(failed(&first, &members).starts_with("Size 02 · AD_EXPORT  Stale"));
        Ok(())
    }
    #[test]
    fn verify_capture_keeps_identity_before_streamed_length_and_file_hash() -> Result<()> {
        let data =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = ad_interchange::load_profile(&data.join("profile.json"))?;
        let root = tempfile::tempdir()?;
        let cap = root
            .path()
            .join("Captures")
            .join(p.meta["profile_id"].as_str().unwrap());
        fs::create_dir_all(&cap)?;
        let probe = json!({"project_id":"test","engine_build":p.meta["engine_build"]});
        let receipt = json!({"project_id":"test","profile":{"path":"profile.json",
            "bytes":p.original.json.len(), "sha256":p.hash}});
        let mut wrong = receipt.clone();
        wrong["profile"]["sha256"] = json!("f".repeat(64));
        fs::write(cap.join("capture.json"), wrong.to_string())?;
        let check = || verify_capture(root.path(), &probe, &p);
        assert_eq!(check().unwrap_err().code, "AD_PROFILE_MISMATCH");
        fs::write(cap.join("capture.json"), receipt.to_string())?;
        let path = cap.join("profile.json");
        fs::write(&path, &p.original.json)?;
        check()?;
        fs::write(&path, vec![0; p.original.json.len()])?;
        assert_eq!(check().unwrap_err().code, "AD_FILE_HASH");
        fs::write(&path, b"")?;
        assert_eq!(check().unwrap_err().code, "AD_LENGTH");
        Ok(())
    }

    #[test]
    fn synthetic_trial_never_writes_to_project() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let s = Scene::import(&root.join("vest.obj"), Some(p))?;
        let temp = tempfile::tempdir()?;
        let editor = temp.path().join("Lab.uproject");
        fs::write(&editor, "{}")?;
        let err = stage_test(
            s.snapshot().unwrap(),
            &s.edit.as_ref().unwrap().draft,
            &editor,
            "Vest",
            &[],
        )
        .unwrap_err();
        assert_eq!(err.code, "AD_SYNTHETIC");
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        Ok(())
    }
    #[test]
    fn staging_checks_warnings_before_slug_and_reserves_slots_in_draft_order() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/import");
        let mut d = ad_import::read(&root.join("panel.glb"))?;
        let first = d.materials[0].clone();
        d.materials = ["fabric3", "Fabric3_", "Wool", "wOoL", "Látka"]
            .map(|name| ad_import::Material {
                name: name.into(),
                ..first.clone()
            })
            .into();
        let approved = check_materials(&d, false, "Cloth_01")?;
        assert_eq!(
            approved.1,
            ["fabric3", "Fabric3_", "Wool", "Fabric3__", "Fabric4"]
        );
        let failure =
            |d: &ad_import::Draft| check_materials(d, false, "../Cloth").err().unwrap().detail;
        assert!(failure(&d).starts_with("Use a garment name beginning"));
        d.warnings.push(ad_import::ALPHA_WARNING.to_owned());
        assert!(failure(&d).ends_with(ad_import::ALPHA_WARNING));
        Ok(())
    }
    #[test]
    fn four_size_packet_roundtrips_with_independent_clips_and_static_lods() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed");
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
        compatible_next(&sizes[0], &sizes[1..3], &sizes[3])?;
        for repeated in &sizes[1..3] {
            let err = compatible_next(&sizes[0], &sizes[1..3], repeated).unwrap_err();
            assert_eq!(err.detail, "Duplicate Full Body in the size set.");
        }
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
        let duplicate = sizes[2].profile.clone().unwrap();
        let original = sizes[1].profile.replace(duplicate);
        let err = compatible_next(&sizes[0], &sizes[2..3], &sizes[1]).unwrap_err();
        sizes[1].profile = original;
        assert_eq!(
            err.detail,
            "Use the same fabric map for each size of this outfit."
        );
        sizes[1].layout.movement = Default::default();
        fs::write(dir.path().join("size03/garment.admesh"), b"truncated")?;
        assert!(load_job(&manifest).is_err());
        sizes[1].layout.body_mask.push([4, 1, 16]);
        assert!(compatible(&sizes[0], &sizes[1]).is_err());
        let joined: Vec<_> = (0..1024u16)
            .flat_map(|y| (0..1024u16).step_by(16).map(move |x| [y, x, x + 2]))
            .collect();
        sizes[0].layout.body_mask = joined.clone();
        sizes[1].layout.body_mask = joined;
        compatible(&sizes[0], &sizes[1])?;
        sizes[1].layout.body_mask.last_mut().unwrap()[2] += 1;
        assert!(compatible(&sizes[0], &sizes[1]).is_err());
        sizes[0].layout.body_mask.clear();
        sizes[1].layout.body_mask.clear();
        sizes[2].topology.clear();
        assert!(compatible(&sizes[0], &sizes[2]).is_err());
        Ok(())
    }
    #[test]
    fn working_copy_notice_does_not_block_staging_or_excuse_other_warnings() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/import");
        let mut d = ad_import::read(&root.join("panel.glb"))?;
        d.warnings.push(ad_import::WORKING_COPY_NOTICE.to_owned());
        check_materials(&d, false, "Cloth")?;
        d.warnings.push(ad_import::ALPHA_WARNING.to_owned());
        assert!(check_materials(&d, false, "Cloth").is_err());
        check_materials(&d, true, "Cloth")?;
        let run = |d: &ad_import::Draft, opaque, weighted, clip| {
            check_pieces(
                std::iter::once((Some("Vest"), d.warnings.as_slice(), weighted)),
                opaque,
                clip,
            )
        };
        assert_eq!(run(&d, true, true, true)?, ["Vest"]);
        assert_eq!(
            run(&d, true, false, true).unwrap_err().detail,
            "Finish weight transfer and choose a clip for Vest."
        );
        d.warnings
            .push("Missing UV0. Geometry preview only.".into());
        assert!(check_materials(&d, true, "Cloth").is_err());
        let err = run(&d, false, false, false).unwrap_err();
        assert!(err.detail.ends_with(&format!(
            "{} Missing UV0. Geometry preview only.",
            ad_import::ALPHA_WARNING
        )));
        Ok(())
    }

    #[test]
    fn only_units_permits_a_suffix_and_blocked_messages_keep_the_full_original_text() {
        let copy = format!("{}Š{}", ad_import::WORKING_COPY_NOTICE, "🧵".repeat(128));
        let alpha = format!("{}!", ad_import::ALPHA_WARNING);
        let warnings = [
            "OBJ has no units · choose a scale".into(),
            ad_import::WORKING_COPY_NOTICE.into(),
            copy.clone(),
            ad_import::ALPHA_WARNING.into(),
            alpha.clone(),
        ];
        let result = check_pieces(
            std::iter::once((Some("Šev"), warnings.as_slice(), false)),
            true,
            false,
        );
        assert_eq!(
            result.unwrap_err().detail,
            format!("Šev · Resolve material or geometry warnings before staging. {copy} {alpha}")
        );
    }

    #[test]
    fn first_piece_error_precedes_later_warnings_and_alpha_conversion_preserves_order() -> Result<()>
    {
        let alpha = [ad_import::ALPHA_WARNING.to_owned()];
        let missing = [
            "UV0".to_owned(),
            ad_import::WORKING_COPY_NOTICE.to_owned(),
            "Šev".to_owned(),
        ];
        let run = |weighted| {
            check_pieces(
                [
                    (Some("A"), alpha.as_slice(), weighted),
                    (Some("B"), missing.as_slice(), false),
                ]
                .into_iter(),
                true,
                true,
            )
        };
        assert_eq!(
            run(false).unwrap_err().detail,
            "Finish weight transfer and choose a clip for A."
        );
        assert_eq!(
            run(true).unwrap_err().detail,
            "B · Resolve material or geometry warnings before staging. UV0 Šev"
        );
        assert_eq!(
            check_pieces(
                [
                    (Some("B"), alpha.as_slice(), true),
                    (Some("A"), &[], true),
                    (Some("Š"), alpha.as_slice(), true),
                ]
                .into_iter(),
                true,
                true
            )?,
            ["B", "Š"]
        );
        Ok(())
    }

    #[test]
    fn grouped_diagnostics_preserve_utf8_nuls_and_an_explicit_empty_title() {
        let converted = [ad_import::ALPHA_WARNING.to_owned()];
        let list = [
            "Šev\0左".to_owned(),
            ad_import::WORKING_COPY_NOTICE.to_owned(),
            String::new(),
            "🌐".to_owned(),
        ];
        for (title, prefix) in [(None, ""), (Some(""), " · "), (Some("右\0"), "右\0 · ")] {
            let pieces = [
                (Some("První"), converted.as_slice(), true),
                (title, list.as_slice(), true),
                (Some("Další"), list.as_slice(), false),
            ];
            assert_eq!(
                check_pieces(pieces.into_iter(), true, true)
                    .unwrap_err()
                    .detail,
                format!(
                    "{prefix}Resolve material or geometry warnings before staging. Šev\0左  🌐"
                )
            );
        }
    }

    #[test]
    fn late_material_failure_reports_only_its_own_warning_mask() {
        let alpha = [ad_import::ALPHA_WARNING.to_owned()];
        let missing = [
            ad_import::ALPHA_WARNING.to_owned(),
            "Missing UV0".to_owned(),
        ];
        let result = check_pieces(
            (0..32).map(|i| {
                if i == 31 {
                    (Some("Last"), missing.as_slice(), false)
                } else {
                    (Some("Approved"), alpha.as_slice(), true)
                }
            }),
            true,
            true,
        );
        assert_eq!(
            result.unwrap_err().detail,
            "Last · Resolve material or geometry warnings before staging. Missing UV0"
        );
    }

    #[test]
    fn opaque_export_requires_explicit_review_and_preserves_input_alpha() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/import");
        let mut d = ad_import::read(&root.join("panel.glb"))?;
        d.warnings.push(ad_import::ALPHA_WARNING.to_owned());
        d.materials[0].base = Some(d.textures.len());
        d.textures.push(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([31, 80, 174, 42]),
        ));
        let temp = tempfile::tempdir()?;
        assert!(
            check_materials(&d, false, "Cloth")
                .and_then(|checked| materials(
                    temp.path(),
                    checked,
                    &ad_project::edit::Layout::new(0)
                ))
                .is_err()
        );
        assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        materials(
            temp.path(),
            check_materials(&d, true, "Cloth")?,
            &ad_project::edit::Layout::new(0),
        )?;
        let rgb = image::open(temp.path().join("m0_base_color.png")).map_err(error)?;
        assert!(!rgb.color().has_alpha());
        assert_eq!(rgb.to_rgb8().get_pixel(0, 0).0, [31, 80, 174]);
        assert_eq!(d.textures.last().unwrap().get_pixel(0, 0).0[3], 42);
        assert!(check_materials(&d, false, "Cloth").is_err());
        d.warnings
            .push("Missing UV0. Geometry preview only.".to_string());
        assert!(check_materials(&d, true, "Cloth").is_err());
        Ok(())
    }

    #[test]
    fn packed_orm_includes_factors_once() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/import");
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
        let table = materials(
            temp.path(),
            check_materials(&d, false, "Cloth")?,
            &ad_project::edit::Layout::new(0),
        )?;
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
        let tinted = materials(dir.path(), check_materials(&d, false, "Cloth")?, &layout)?;
        assert_eq!(tinted[0]["color_linear"], json!(tint.color));
        let bytes = ad_interchange::checked_file(dir.path(), &tinted[0]["orm"])?;
        let img = image::load_from_memory(&bytes).map_err(error)?.to_rgb8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 32, 0]);
        assert_eq!(d.materials[0].roughness, 0.5);
        Ok(())
    }
}
