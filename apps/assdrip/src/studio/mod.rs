mod accessory;
mod bind_pose;
mod closet;
pub(crate) mod contour;
#[cfg(test)]
mod corpus;
mod creator;
pub(crate) mod dress;
mod fbx;
mod fit_check;
mod layering;
mod library;
mod live;
mod look;
mod materials;
mod openings;
mod outfits;
pub(crate) mod pattern;
mod preview;
mod proximity;
mod publish;
mod reconnect;
mod reference;
mod share;
mod stack_check;
mod stream;
mod visibility;
mod wardrobe;
use crate::{author, bundle, export, scan, scene::Scene};
use ad_interchange::{Clip, Error, Profile, Result, load_clip};
use ad_project::{captures, catalog, edit::Placement, motion, unreal};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use wardrobe::Wardrobe;

fn invalid(message: impl ToString) -> Error {
    Error::new("AD_STUDIO", message)
}
// Keep the full precision solution inside Rust. A preview from a different
// project, source mesh, body, revision or placement must never be accepted.
// Retain at most one placement field per workspace, including dense
// garments. Larger imports still use the same uncached calculation.
const MAX_ANCHORS: usize = 500_000;
#[derive(Clone)]
enum FitBasis {
    Solved(Arc<contour::PlacementBasis>),
    Registered(Arc<contour::PlacementBasis>),
}

struct CachedFit {
    solved: Option<(std::sync::Weak<ad_domain::Mesh>, f64)>,
    basis: Option<FitBasis>,
    placement: Placement,
    source: std::sync::Weak<ad_import::Draft>,
    body: std::sync::Weak<Profile>,
    revision: u64,
    hem: Option<f64>,
    pattern: Option<pattern::Pattern>,
    gap: f64,
    points: Vec<glam::DVec3>,
}

impl CachedFit {
    fn matches(
        &self,
        piece: &wardrobe::Piece,
        hem: Option<f64>,
        cut: Option<pattern::Pattern>,
        gap: f64,
        placement: &Placement,
    ) -> bool {
        let edit = piece.edit();
        let same_shape = match (&self.solved, &edit.history.current.solved) {
            (None, None) => true,
            (Some((cached, prior)), Some(current)) => {
                cached.ptr_eq(&Arc::downgrade(&current.0))
                    && *prior == edit.history.current.gap_mm / 1000.
            }
            _ => false,
        };
        same_shape
            && self.revision == edit.history.revision.0
            && self.gap == gap
            && self.hem == hem
            && self.pattern == cut
            && *placement == self.placement
            && self.source.ptr_eq(&Arc::downgrade(&edit.draft))
            && piece
                .scene
                .profile
                .as_ref()
                .is_some_and(|p| self.body.ptr_eq(&Arc::downgrade(p)))
    }
}

#[derive(Default)]
struct Workspace {
    brush_session: Option<(String, bool, ad_project::edit::History)>,
    // Keep the registered solution for the next placement. Never integrate
    // successive edits from the last drag, which would accumulate drift.
    registered: Option<CachedFit>,
    fitted: Option<CachedFit>,
    metadata: Option<Value>,
    wardrobe: Wardrobe,
    initial: Option<PathBuf>,
    initial_clip: Option<String>,
    scan: Option<(PathBuf, captures::List)>,
    project: Option<PathBuf>,
    index: Option<(PathBuf, unreal::Inventory)>,
    other: Option<(PathBuf, unreal::Inventory)>,
    engine: Option<PathBuf>,
    exported: Option<PathBuf>,
    reviewed: Option<PathBuf>,
}
#[derive(Default, Clone)]
struct Studio {
    stack: Arc<Mutex<layering::StackPreview>>,
    proximity: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    fitting: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    inspection: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    preview: Arc<live::Preview>,
    current: Arc<Mutex<Workspace>>,
    stop: Arc<AtomicBool>,
    progress: Arc<TaskProgress>,
}

#[derive(Default)]
struct TaskProgress {
    count: AtomicUsize,
    stage: Mutex<String>,
}
impl TaskProgress {
    fn begin(&self, label: impl Into<String>) {
        let mut stage = self.stage.lock().unwrap_or_else(|e| e.into_inner());
        self.count.store(0, Ordering::Relaxed);
        *stage = label.into();
    }
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
enum ImportQuality {
    Original,
    Copy { target: usize },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Action {
    Start,
    LoadMotions {
        #[serde(default)]
        browse: bool,
        stock: bool,
        paths: Vec<String>,
    },
    Presets {
        installation: Option<PathBuf>,
    },
    Capture {
        request: creator::Character,
        #[serde(default)]
        refit: bool,
    },
    ImportProject {
        characters: Vec<String>,
        garments: Vec<String>,
        clip: Option<String>,
        #[serde(default)]
        reference: bool,
    },
    Open {
        path: PathBuf,
    },
    Add {
        path: PathBuf,
        #[serde(default)]
        copy: bool,
        #[serde(default)]
        quality: Option<ImportQuality>,
    },
    ExtractItem {
        id: String,
        revision: u64,
        #[serde(flatten)]
        selection: openings::Selection,
    },
    AttachRigid {
        id: String,
        revision: u64,
        joint: String,
        placement: Placement,
    },
    WearAccessory {
        id: String,
        revision: u64,
        accessory: accessory::Accessory,
        placement: Placement,
        duplicate: bool,
    },
    Gravity {
        id: String,
        revision: u64,
        value: u8,
    },
    SetFabricResponse {
        id: String,
        revision: u64,
        settings: ad_project::edit::FabricResponse,
    },
    Detail {
        id: String,
        revision: u64,
        value: u8,
    },
    SetLayering {
        id: String,
        revision: u64,
        settings: ad_project::edit::Layering,
    },
    SetMaterials {
        id: String,
        revision: u64,
        #[serde(deserialize_with = "materials::slots")]
        finishes: ad_project::edit::Finishes,
    },
    ReviewMask {
        id: String,
        automatic: bool,
        #[serde(default)]
        fitted: bool,
    },
    ApplyMask {
        id: String,
        revision: u64,
        spans: Vec<[u16; 3]>,
    },
    SaveToLibrary {
        layer: closet::CopyLayer,
    },
    TryOn {
        key: String,
        source: bool,
    },
    New {
        hash: String,
        name: String,
    },
    RefreshAppearance,
    Switch {
        hash: String,
    },
    Motion {
        path: PathBuf,
    },
    Rename {
        id: String,
        name: String,
    },
    Show {
        id: String,
        visible: bool,
    },
    SaveOutfit {
        name: String,
    },
    Wear {
        name: String,
    },
    ForgetOutfit {
        name: String,
    },
    Reorder {
        id: String,
        target: String,
    },
    OpenAccessory {
        request: accessory::caps::Request,
        expected: usize,
        duplicate: bool,
    },
    OpenCopy {
        request: openings::Request,
        expected: usize,
        distance: f64,
    },
    Tailor {
        #[serde(default, rename = "autoRange")]
        auto_range: bool,
        #[serde(default, rename = "placementOnly")]
        placement_only: bool,
        id: String,
        revision: u64,
        placement: Placement,
        dress: bool,
        hem: Option<f64>,
        pattern: Option<pattern::Pattern>,
        ease: Option<f64>,
        distance: f64,
    },
    MoveLayer {
        id: String,
        down: bool,
    },
    Solo {
        id: String,
    },
    Remove {
        id: String,
    },
    AdjustFit {
        ease: Option<f64>,
        #[serde(default)]
        protect: bool,
        id: String,
        revision: u64,
        placement: Placement,
    },
    Place {
        id: String,
        placement: Placement,
        #[serde(default)]
        reset: bool,
    },
    History {
        id: String,
        redo: bool,
    },
    BeginBrush {
        id: String,
    },
    EndBrush {
        id: String,
        discard: bool,
    },
    Brush {
        id: String,
        stroke: crate::brushes::StudioStroke,
    },
    Fabric {
        id: String,
        automatic: bool,
    },
    Neckline {
        ease: Option<f64>,
        id: String,
        offset: f64,
    },
    Solve {
        id: String,
        mode: String,
        distance: f64,
        passes: u8,
    },
    Scan {
        id: String,
    },
    CheckOutfit {
        profile: String,
        pieces: Vec<(String, u64)>,
    },
    TransferMissing {
        distance: f64,
        #[serde(default)]
        visible_only: bool,
    },
    Save {
        folder: Option<PathBuf>,
    },
    SaveCopy {
        folder: PathBuf,
    },
    Inspect {
        path: PathBuf,
    },
    Index {
        installation: PathBuf,
    },
    BrowseWardrobe {
        path: PathBuf,
    },
    Share {
        folder: PathBuf,
        #[serde(flatten)]
        selection: share::Selection,
    },
    Publish {
        folder: PathBuf,
        #[serde(flatten)]
        selection: publish::Selection,
    },
    Reconnect {
        project: PathBuf,
        installation: Option<PathBuf>,
    },
    Exchange {
        folder: PathBuf,
        #[serde(default)]
        visible_only: bool,
    },
    Garments {
        paths: Vec<String>,
    },
    ImportCaptures {
        indices: Vec<usize>,
    },
    CreateProject {
        installation: PathBuf,
        folder: PathBuf,
    },
    Reveal {
        target: String,
    },
    Stage {
        path: PathBuf,
        id: String,
        slug: String,
    },
    Report {
        path: PathBuf,
        expected: Option<String>,
    },
}
fn validate_name(s: &str) -> Result<String> {
    let s = s.trim();
    if s.is_empty() || s.len() > 128 || s.chars().any(char::is_control) {
        return Err(invalid("Choose a short, non-empty name."));
    }
    Ok(s.into())
}
fn inspect_project(path: &Path, workspace: &mut Workspace, stop: &AtomicBool) -> Result<Value> {
    let meta = unreal::inspect(path)?;
    let mut list = vec![];
    let mut notes = vec![];
    let captures = if meta.paired {
        match captures::discover(path, stop) {
            Ok(found) => {
                list = found
                    .profiles
                    .iter()
                    .map(|p| json!({"name":p.name,"hash":p.profile_hash,"clips":p.clips}))
                    .collect();
                notes = found.issues.clone();
                Some((path.to_owned(), found))
            }
            Err(e) => {
                notes.push(e.detail);
                None
            }
        }
    } else {
        None
    };
    workspace.project = Some(path.to_owned());
    workspace.index = None;
    workspace.other = None;
    workspace.scan = captures;
    // Prefer the bundled writer's engine for a compatible private copy. Never
    // load its plugin into the source project or rewrite the source version.
    let installation = meta
        .wardrobe
        .and_then(|_| creator::find_engine("5.9"))
        .filter(|p| unreal::editor(p, &meta).is_ok())
        .or_else(|| {
            creator::find_engine(&meta.association).filter(|p| unreal::editor(p, &meta).is_ok())
        });
    Ok(
        json!({"project":meta,"file":path,"installation":installation,"captures":list,"notes":notes}),
    )
}

impl Workspace {
    fn apply(&mut self, action: Action, stop: &AtomicBool, task: &TaskProgress) -> Result<Value> {
        use Action::*;
        // Local edits do not change the body, animation or external library.
        // Refresh on every project, capture, import and library operation.
        if !matches!(
            &action,
            Place { .. }
                | Tailor { .. }
                | Reorder { .. }
                | Show { .. }
                | MoveLayer { .. }
                | BeginBrush { .. }
                | EndBrush { .. }
                | Brush { .. }
                | Fabric { .. }
                | History { .. }
                | Neckline { .. }
                | Solve { .. }
                | Scan { .. }
                | CheckOutfit { .. }
                | Rename { .. }
                | Solo { .. }
                | Wear { .. }
                | SaveOutfit { .. }
                | Gravity { .. }
                | SetFabricResponse { .. }
                | Detail { .. }
                | SetLayering { .. }
                | SetMaterials { .. }
                | ReviewMask { .. }
                | ApplyMask { .. }
                | SaveToLibrary { .. }
                | TryOn { .. }
                | ForgetOutfit { .. }
                | Remove { .. }
        ) {
            self.metadata = None;
        }
        task.begin("");
        let progress = &task.count;
        let w = &mut self.wardrobe;
        let library = catalog::library()?;
        let mut result = Value::Null;
        let mut starter = Value::Null;
        let mut message = String::new();
        if let Some((active, _, _)) = &self.brush_session {
            match &action {
                Brush { id, .. }
                | Fabric { id, .. }
                | Gravity { id, .. }
                | SetFabricResponse { id, .. }
                | History { id, .. }
                | EndBrush { id, .. }
                    if id == active => {}
                _ => return Err(invalid("Finish or discard the brush session first.")),
            }
        }
        let gravity = matches!(&action, Gravity { .. });
        match action {
            BeginBrush { id } => {
                let dirty = w.dirty;
                let piece = w.get_mut(&id)?;
                if !piece.visible {
                    return Err(invalid("Show this garment before brushing."));
                }
                let outer = piece.scene.edit.as_mut().unwrap().history.start_group();
                self.brush_session = Some((id, dirty, outer));
            }
            EndBrush { id, discard } => {
                let scene = &mut w.get_mut(&id)?.scene;
                let (_, dirty, outer) = self
                    .brush_session
                    .take()
                    .ok_or_else(|| invalid("No active brush session."))?;
                let changed = scene
                    .edit
                    .as_mut()
                    .unwrap()
                    .history
                    .finish_group(outer, discard);
                if discard {
                    scene.seek(0)?;
                }
                w.dirty = dirty || changed;
            }
            LoadMotions {
                stock,
                paths,
                browse,
            } => {
                task.begin(if stock {
                    "Reading MetaHuman movements in Unreal"
                } else {
                    "Reading project animations in Unreal"
                });
                result = creator::motions(
                    w.profile
                        .as_deref()
                        .ok_or_else(|| invalid("Choose a character."))?,
                    stock,
                    &paths,
                    browse,
                    stop,
                    task,
                )?;
            }
            Presets { installation } => {
                let selected = installation.or_else(|| creator::find_engine("5.9"));
                if let Some(installation) = selected {
                    let options = creator::presets(&installation)?;
                    result = json!({"installation":installation,"names":options});
                    self.engine = Some(installation);
                }
            }
            Capture { request, refit } => {
                let source = if request.asset.is_some() {
                    self.project
                        .as_deref()
                        .zip(self.index.as_ref().map(|(_, i)| i))
                } else {
                    None
                };
                let installation = if request.asset.is_some() {
                    self.index.as_ref().map(|(p, _)| p)
                } else {
                    self.engine.as_ref()
                }
                .ok_or_else(|| invalid("Select a matching Unreal Engine installation."))?;
                let (next, msg) = creator::capture(&[request], installation, source, stop, task)?;
                if refit && !w.pieces.is_empty() {
                    task.begin("Fitting your wardrobe to the new character");
                    w.refit_to(
                        next.profile
                            .ok_or_else(|| invalid("Missing character profile."))?,
                        next.clip,
                        next.name,
                        stop,
                    )?;
                } else {
                    *w = next;
                }
                message = msg;
            }
            ImportProject {
                characters,
                garments,
                clip,
                reference,
            } => {
                let project = self
                    .project
                    .as_deref()
                    .ok_or_else(|| invalid("Choose a project."))?;
                let index = self
                    .index
                    .as_ref()
                    .ok_or_else(|| invalid("Scan the project first."))?;
                let requests = creator::selected_characters(&index.1, &characters, clip)?;
                let (mut next, mut summary) = if reference {
                    if requests.len() != 1
                        || !index
                            .1
                            .assets
                            .iter()
                            .any(|a| a.kind == "SkeletalMesh" && a.path == characters[0])
                    {
                        return Err(invalid("Select one skeletal mesh for a reference body."));
                    }
                    reference::import(&index.0, project, &requests[0], stop, progress)?
                } else {
                    creator::capture(&requests, &index.0, Some((project, &index.1)), stop, task)?
                };
                if !garments.is_empty() {
                    task.begin("Reading wardrobe items from a private copy");
                    let result =
                        creator::garments(&mut next, project, index, &garments, stop, progress);
                    if stop.load(Ordering::Relaxed) {
                        return Err(invalid(
                            "Import cancelled. Imported profiles remain in My characters.",
                        ));
                    }
                    summary.push('\n');
                    summary.push_str(
                        &result.unwrap_or_else(|e| {
                            format!("Could not add the garments. {}", e.detail)
                        }),
                    );
                }
                *w = next;
                message = summary;
            }
            Start => {
                if let Some(path) = self.initial.take() {
                    if crate::connect::is_project(&path) {
                        return self.apply(Inspect { path }, stop, task);
                    }
                    let mut loaded = Wardrobe::open(&path)?;
                    if let Some(name) = self.initial_clip.take()
                        && loaded.clip.as_ref().is_none_or(|clip| clip.id.0 != name)
                    {
                        let profile = loaded
                            .profile
                            .as_ref()
                            .ok_or_else(|| invalid("Select a body for the requested clip."))?;
                        let entry = motion::list(&library::for_profile(profile)?, profile)?
                            .into_iter()
                            .find(|c| c.name == name)
                            .ok_or_else(|| {
                                invalid(format!("Clip {name} is unavailable for this body."))
                            })?;
                        loaded.attach_clip(Some(Arc::new(load_clip(&entry.path, profile)?)));
                    }
                    *w = loaded;
                } else if w.profile.is_none() && w.pieces.is_empty() {
                    let cards = library::cards()?;
                    if let Some((library, card)) = cards.iter().min_by_key(|(library, c)| {
                        (
                            !library.join(&c.hash).join("studio.json").is_file(),
                            c.name != "Ada",
                        )
                    }) {
                        w.switch(catalog::reopen(library, card)?, card.name.clone(), stop)?;
                        w.dirty = false;
                    } else if let Some(installation) = creator::find_engine("5.9")
                        && bundle::compatible(&installation)
                        && let Ok(names) = creator::presets(&installation)
                        && !names.is_empty()
                    {
                        starter = json!({"installation":installation,"names":names});
                        self.engine = Some(installation);
                    }
                }
            }
            Open { path } => *w = Wardrobe::open(&path)?,
            SetFabricResponse {
                id,
                revision,
                settings,
            } => {
                let piece = w.get_mut(&id)?;
                let h = &mut piece.scene.edit.as_mut().unwrap().history;
                if !piece.visible || h.revision.0 != revision || h.preview() || !settings.valid() {
                    return Err(invalid(
                        "Choose an editable layer and check the fabric settings.",
                    ));
                }
                if h.current.response != settings {
                    h.begin();
                    h.current.response = settings;
                    h.commit();
                    w.dirty = true;
                }
            }
            Gravity {
                id,
                revision,
                value,
            }
            | Detail {
                id,
                revision,
                value,
            } => {
                let piece = w.get_mut(&id)?;
                let h = &mut piece.scene.edit.as_mut().unwrap().history;
                if !piece.visible
                    || h.revision.0 != revision
                    || h.preview()
                    || if gravity {
                        value > 200
                    } else {
                        !(1..=100).contains(&value)
                    }
                {
                    return Err(invalid("Choose an editable layer and check the value."));
                }
                if value
                    != if gravity {
                        h.current.gravity
                    } else {
                        h.current.detail
                    }
                {
                    h.begin();
                    if gravity {
                        h.current.gravity = value;
                    } else {
                        h.current.detail = value;
                    }
                    h.commit();
                    w.dirty = true;
                }
            }
            SetLayering {
                id,
                revision,
                settings,
            } => {
                layering::apply(w, &id, revision, settings)?;
            }
            SetMaterials {
                id,
                revision,
                finishes,
            } => {
                materials::apply(w, &id, revision, finishes)?;
                message = "Materials updated.".into();
            }
            ReviewMask {
                id,
                automatic,
                fitted,
            } => {
                result = visibility::review(w, &id, automatic, fitted, stop, task)?;
            }
            ApplyMask {
                id,
                revision,
                spans,
            } => {
                visibility::apply(w, &id, revision, spans)?;
                message = "Body visibility updated. Contact checks still use the full body.".into();
            }
            SaveToLibrary { layer } => {
                task.begin("Saving a copy to My garments");
                result = json!(closet::save(
                    &library.with_file_name("Garments"),
                    w,
                    layer,
                    stop
                )?);
                message = "Saved to My garments.".into();
            }
            TryOn { key, source } => {
                task.begin(if source {
                    "Opening the original garment"
                } else {
                    "Dressing your character"
                });
                closet::wear(&library.with_file_name("Garments"), w, &key, source, stop)?;
            }
            Add {
                path,
                copy,
                quality,
            } => {
                let prompt = quality.is_none() && !copy;
                let imported = if let Some(quality) = quality {
                    let draft = match quality {
                        ImportQuality::Original => {
                            task.begin("Importing full geometry");
                            ad_import::read_original(&path)?
                        }
                        ImportQuality::Copy { target } => {
                            task.begin("Preparing a working copy");
                            ad_import::working_copy_with_progress(
                                &path,
                                stop,
                                target,
                                |stage, percent| {
                                    let mut label =
                                        task.stage.lock().unwrap_or_else(|e| e.into_inner());
                                    let text = match stage {
                                        ad_import::CopyStage::Geometry => "Preparing geometry",
                                        ad_import::CopyStage::Textures => "Preparing textures",
                                        ad_import::CopyStage::Validate => "Checking working copy",
                                    };
                                    if *label != text {
                                        *label = text.into();
                                    }
                                    task.count.store(percent, Ordering::Relaxed);
                                },
                            )?
                        }
                    };
                    Scene::from_draft(&path, w.profile.clone(), draft)
                } else if copy {
                    task.begin("Preparing a lighter working copy");
                    let draft = ad_import::working_copy(&path, stop)?;
                    Scene::from_draft(&path, w.profile.clone(), draft)
                } else if Scene::is_garment(&path) {
                    Scene::import(&path, w.profile.clone())
                } else {
                    Scene::open(&path)
                };
                match imported {
                    Err(e)
                        if prompt
                            && matches!(
                                e.code,
                                "AD_COPY"
                                    | "AD_COPY_TEXTURES"
                                    | "AD_COPY_BOTH"
                                    | "AD_COPY_GEOMETRY"
                                    | "AD_REPAIR"
                            ) =>
                    {
                        result = json!({
                            "offer":e.detail, "original":e.code=="AD_COPY",
                            "geometry":matches!(e.code, "AD_COPY" | "AD_COPY_GEOMETRY" | "AD_COPY_BOTH"),
                            "textures":matches!(e.code, "AD_COPY_TEXTURES" | "AD_COPY_BOTH"),
                            "repair":e.code=="AD_REPAIR"
                        });
                    }
                    Err(e) if prompt && e.code == "AD_SOURCE_DENSE" => {
                        result = json!({"offer":e.detail,"dense":true});
                    }
                    other => {
                        let scene = other?;
                        if stop.load(Ordering::Relaxed) {
                            return Err(invalid("Import cancelled."));
                        }
                        w.add(scene)?;
                    }
                }
            }
            New { hash, name } => {
                let (library, card) = library::lookup(&hash)?;
                let p = catalog::reopen(&library, &card)?;
                let mut next = Wardrobe::from_profile(p, validate_name(&name)?);
                if let Some(p) = &next.profile
                    && let Some(first) = motion::list(&library, p)?.first()
                {
                    next.attach_clip(Some(Arc::new(load_clip(&first.path, p)?)));
                }
                next.dirty = true;
                *w = next;
            }
            RefreshAppearance => {
                let dir = preview::upgrade_dir(w)
                    .ok_or_else(|| invalid("No updated appearance for this character."))?;
                let fresh = preview::Preview::from_local(&dir)?;
                if stop.load(Ordering::Relaxed) || preview::upgrade_dir(w).as_ref() != Some(&dir) {
                    return Err(invalid("Appearance update cancelled."));
                }
                w.preview = Some(fresh);
                w.dirty = true;
                message = "Loaded the library appearance. Save to keep it in this wardrobe.".into();
            }
            Switch { hash } => {
                let (library, card) = library::lookup(&hash)?;
                let label =
                    ad_interchange::read_metadata(&library.join(&card.hash).join("studio.json"))
                        .ok()
                        .and_then(|m| m["label"].as_str().map(str::to_owned));
                w.switch(
                    catalog::reopen(&library, &card)?,
                    label.unwrap_or(card.name),
                    stop,
                )?;
            }
            Motion { path } => {
                let p = w
                    .profile
                    .as_ref()
                    .ok_or_else(|| invalid("Select a body."))?;
                w.attach_clip(Some(Arc::new(load_clip(&path, p)?)));
                w.dirty = true;
            }
            Show { id, visible } => {
                w.get_mut(&id)?.visible = visible;
                w.dirty = true;
            }
            SaveOutfit { name } => w.save_outfit(&name)?,
            Wear { name } => w.wear(&name)?,
            ForgetOutfit { name } => w.forget_outfit(&name)?,
            Reorder { id, target } => w.reorder(&id, &target)?,
            ExtractItem {
                id,
                revision,
                selection,
            } => {
                task.begin("Separating the selected item");
                let p = w.get(&id)?;
                accessory::validate(p, revision)?;
                let scene = openings::extract(p, &selection, stop)?;
                let name = format!("{} · {}", p.name, selection.label());
                ad_geometry::check(stop).map_err(author::failure)?;
                w.add(scene)?;
                w.pieces.last_mut().unwrap().name = name;
                w.get_mut(&id)?.visible = false;
                message = "Original hidden. Continue fitting the separate copy.".into();
                self.registered = None;
                self.fitted = None;
            }
            AttachRigid {
                id,
                revision,
                joint,
                placement,
            } => {
                task.begin("Attaching the rigid accessory");
                message = accessory::rigid(w, &id, revision, &joint, placement, stop)?;
                self.registered = None;
                self.fitted = None;
            }
            WearAccessory {
                id,
                revision,
                accessory,
                placement,
                duplicate,
            } => {
                task.begin("Attaching accessory to the skeleton");
                message = accessory::wear(w, &id, revision, accessory, placement, duplicate, stop)?;
                self.registered = None;
                self.fitted = None;
            }
            OpenAccessory {
                request,
                expected,
                duplicate,
            } => {
                task.begin("Opening and fitting an accessory copy");
                message = accessory::caps::open(w, request, expected, duplicate, stop)?;
                self.registered = None;
                self.fitted = None;
            }
            OpenCopy {
                request,
                expected,
                distance,
            } => {
                task.begin("Checking blocked openings and fitting a separate copy");
                let (piece, points) = request.source(self)?;
                let name = format!("{} · Open", piece.name);
                let (scene, info) =
                    openings::build(piece, points, &request, expected, distance, stop)?;
                ad_geometry::check(stop).map_err(author::failure)?;
                let w = &mut self.wardrobe;
                w.add(scene)?;
                w.pieces.last_mut().unwrap().name = name;
                w.get_mut(&request.id)?.visible = false;
                message = format!("Original layer hidden. {info}");
                self.registered = None;
                self.fitted = None;
            }
            Tailor {
                auto_range,
                placement_only,
                id,
                revision,
                placement,
                dress,
                hem,
                pattern,
                ease,
                distance,
            } => {
                let piece = w.get_mut(&id)?;
                if !piece.visible {
                    return Err(invalid("Show this garment first."));
                }
                let gap = author::clearance(ease, piece.edit().history.current.gap_mm / 1000.)?;
                let fit = if placement == Placement::default() {
                    &mut self.registered
                } else {
                    &mut self.fitted
                };
                let cached = fit
                    .take()
                    .filter(|fit| fit.matches(piece, hem, pattern, gap, &placement))
                    .map(|fit| fit.points);
                self.registered = None;
                self.fitted = None;
                task.begin(if placement_only {
                    "Checking placement without weights"
                } else if cached.is_some() {
                    "Checking the fit and binding to the skeleton"
                } else {
                    "Fitting fabric and binding to the skeleton"
                });
                let (summary, check) = author::tailor(
                    &mut piece.scene,
                    revision,
                    placement,
                    author::Tailoring {
                        auto_range,
                        placement_only,
                        cached,
                        dress,
                        hem,
                        distance,
                        pattern,
                        ease,
                    },
                    stop,
                )?;
                message = summary;
                result = json!(check);
                w.dirty = true;
            }
            MoveLayer { id, down } => w.move_layer(&id, down)?,
            Solo { id } => {
                w.get(&id)?;
                for p in &mut w.pieces {
                    let on = p.id == id;
                    w.dirty |= p.visible != on;
                    p.visible = on;
                }
            }
            Remove { id } => w.remove_layer(&id)?,
            Rename { id, name } => {
                w.get_mut(&id)?.name = validate_name(&name)?;
                w.dirty = true;
            }
            AdjustFit {
                ease,
                id,
                revision,
                placement,
                protect,
            } => {
                let clip = if protect { w.clip.clone() } else { None };
                let piece = w.get_mut(&id)?;
                let g = piece.edit();
                let mut layout = g.history.current.clone();
                let gap = author::clearance(ease, layout.gap_mm / 1000.)?;
                layout.placement = placement;
                if !piece.visible
                    || g.history.revision.0 != revision
                    || layout.solved.is_none()
                    || !layout.valid(g.draft.parts.len())
                    || (placement == Placement::default() && gap == layout.gap_mm / 1000.)
                {
                    return Err(invalid("Select a fitted garment and adjust its placement."));
                }
                if !layout.frozen.is_empty() {
                    return Err(invalid(
                        "Unfreeze the garment before moving the entire fit.",
                    ));
                }
                let fit = if placement == Placement::default() {
                    &mut self.registered
                } else {
                    &mut self.fitted
                };
                let cached = fit
                    .take()
                    .filter(|f| f.matches(piece, None, None, gap, &placement))
                    .map(|f| f.points);
                self.registered = None;
                self.fitted = None;
                task.begin("Preparing the adjustment");
                message = author::apply(
                    &mut piece.scene,
                    author::Operation::Slide {
                        ease,
                        placement,
                        cached,
                        clip,
                    },
                    stop,
                    &|label| task.begin(label),
                )?;
                w.dirty = true;
            }
            Place {
                id,
                placement,
                reset,
            } => {
                let scene = &mut w.get_mut(&id)?.scene;
                let g = scene.edit.as_mut().unwrap();
                let mut layout = g.history.current.clone();
                layout.placement = placement;
                if !layout.valid(g.draft.parts.len()) {
                    return Err(invalid("Placement is outside supported limits."));
                }
                if layout.solved.is_some() && !reset {
                    return Err(invalid("Confirm repositioning before clearing your fit."));
                }
                if layout.placement != g.history.current.placement || layout.solved.is_some() {
                    g.history.begin();
                    layout.solved = None;
                    layout.movement = Default::default();
                    layout.body_mask.clear();
                    g.history.current = layout;
                    g.history.commit();
                    scene.seek(0)?;
                    w.dirty = true;
                }
            }
            Fabric { id, automatic } => {
                let piece = w.get_mut(&id)?;
                if !piece.visible {
                    return Err(invalid("Show this garment first."));
                }
                let before = piece.edit().history.revision;
                crate::brushes::fabric_preset(&mut piece.scene, automatic)?;
                w.dirty |= before != piece.edit().history.revision;
            }
            Brush { id, stroke } => {
                let piece = w.get_mut(&id)?;
                if !piece.visible {
                    return Err(invalid("Show this garment before brushing."));
                }
                let revision = piece.edit().history.revision;
                message = crate::brushes::apply_stroke(&mut piece.scene, stroke)?;
                w.dirty |= revision != piece.edit().history.revision;
            }
            History { id, redo } => {
                let scene = &mut w.get_mut(&id)?.scene;
                let h = &mut scene.edit.as_mut().unwrap().history;
                let before = h.revision;
                if redo {
                    h.redo()
                } else {
                    h.undo()
                }
                if before != h.revision {
                    scene.seek(0)?;
                    w.dirty = true;
                }
            }
            Neckline { id, offset, ease } => {
                task.begin("Fitting the collar and shoulder straps");
                message = author::apply(
                    &mut w.get_mut(&id)?.scene,
                    author::Operation::Neckline { offset, ease },
                    stop,
                    &|_| {},
                )?;
                w.dirty = true;
            }
            Solve {
                id,
                mode,
                distance,
                passes,
            } => {
                use author::Operation;
                if !(1.0..=300.0).contains(&distance) || !(1..=16).contains(&passes) {
                    return Err(invalid("Invalid fitting parameters."));
                }
                let op = match mode.as_str() {
                    "fit" => Operation::Correct,
                    "conform" => Operation::Conform,
                    "dress" | "dressPlaced" => Operation::Dress {
                        align: mode == "dress",
                    },
                    "transfer" => Operation::Transfer {
                        distance_mm: distance,
                        pin: vec![],
                    },
                    "adaptWeights" => Operation::AdaptWeights(
                        w.clip.clone().ok_or_else(|| invalid("Choose a clip."))?,
                    ),
                    "refine" => {
                        Operation::Refine(w.clip.clone().ok_or_else(|| invalid("Choose a clip."))?)
                    }
                    "smooth" => Operation::Smooth {
                        passes,
                        part: None,
                        folds: w.clip.clone(),
                    },
                    _ => return Err(invalid("Unknown tool.")),
                };
                message = author::apply(&mut w.get_mut(&id)?.scene, op, stop, &|s| task.begin(s))?;
                w.dirty = true;
            }
            TransferMissing {
                distance,
                visible_only,
            } => {
                message = author::transfer_missing(
                    w.pieces
                        .iter_mut()
                        .filter(|p| !visible_only || p.visible)
                        .map(|p| (p.name.as_str(), &mut p.scene)),
                    distance,
                    stop,
                    progress,
                )?;
                w.dirty = true;
            }
            Scan { id } => result = scan::studio_report(&w.get(&id)?.scene, stop, progress)?,
            CheckOutfit { profile, pieces } => {
                result = stack_check::check(w, &profile, &pieces, stop, task)?;
            }
            Save { folder } => {
                let file = w.save(folder.as_deref(), stop)?;
                message = format!("Wardrobe saved in {}", file.display());
            }
            SaveCopy { folder } => {
                let (file, _) = w.write_snapshot(Some(&folder), stop)?;
                message = format!("Editable copy saved in {}", file.display());
            }
            Inspect { path } => result = inspect_project(&path, self, stop)?,
            Index { installation } => {
                let path = self
                    .project
                    .as_ref()
                    .ok_or_else(|| invalid("Choose a project."))?;
                let index = bundle::scan_project(path, &installation, stop, |n| {
                    progress.store(n, Ordering::Relaxed)
                })?;
                result = serde_json::to_value(&index).map_err(invalid)?;
                result["native"] = json!(bundle::compatible(&installation));
                result["shareVersion"] = json!(share::version(&installation).ok());
                self.index = Some((installation, index));
                self.other = None;
            }
            BrowseWardrobe { path } => {
                let (engine, _) = self
                    .index
                    .as_ref()
                    .ok_or_else(|| invalid("Scan the character project first."))?;
                share::version(engine)?;
                let mut other = bundle::scan_project(&path, engine, stop, |n| {
                    progress.store(n, Ordering::Relaxed)
                })?;
                other.assets.retain(|a| a.kind == "MetaHumanWardrobeItem");
                if other.assets.is_empty() {
                    return Err(invalid("No native Wardrobe Items found in this project."));
                }
                result = json!({"file":path,"assets":other.assets});
                self.other = Some((path, other));
            }
            Share { folder, selection } => {
                result = share::build(self, &folder, &selection, stop, task)?;
                self.exported = Some(folder.join("Wardrobe.uproject"));
                message = format!(
                    "Shared {} existing Wardrobe Items with {} character copies.",
                    selection.items.len(),
                    selection.characters.len()
                );
            }
            Exchange {
                folder,
                visible_only,
            } => {
                result = w.export_scope(visible_only, |view| {
                    fbx::write(view, &folder, stop, progress)
                })?;
                self.exported = Some(folder.join("meshes.json"));
            }
            Reconnect {
                project,
                installation,
            } => {
                let engine = installation
                    .or_else(|| creator::find_engine("5.9"))
                    .ok_or_else(|| invalid("Select a local UE installation."))?;
                message = reconnect::from_project(w, &project, &engine, stop, task)?;
            }
            Publish { folder, selection } => {
                result = w.export_scope(selection.visible_only, |view| {
                    publish::build(view, &folder, &selection, stop, task)
                })?;
                self.exported = Some(folder.join("Wardrobe.uproject"));
                message = format!(
                    "Saved an independent Unreal project with {} wardrobe items. Open Wardrobe.uproject to review the fit.",
                    result["wardrobe"].as_array().map_or(0, Vec::len)
                );
            }
            Garments { paths } => {
                let project = self
                    .project
                    .as_deref()
                    .ok_or_else(|| invalid("Choose a project."))?;
                let index = self
                    .index
                    .as_ref()
                    .ok_or_else(|| invalid("Scan the project first."))?;
                message = creator::garments(w, project, index, &paths, stop, progress)?;
            }
            ImportCaptures { indices } => {
                let (_, list) = self
                    .scan
                    .as_ref()
                    .ok_or_else(|| invalid("Refresh the project captures."))?;
                let mut clips = 0;
                for &i in &indices {
                    clips += list.copy(i, &library, true, stop)?;
                }
                message = format!("Imported {} bodies and {clips} clips.", indices.len());
            }
            CreateProject {
                installation,
                folder,
            } => {
                let path = bundle::create_project(&installation, &folder)?;
                result = inspect_project(&path, self, stop)?;
                message="Authoring project ready. Open its .uproject file to use Tools > AssDrip in Unreal Editor.".into();
            }
            Reveal { target } => {
                let file = match target.as_str() {
                    "studio" => w.profile.as_deref().and_then(creator::linked).map(|p| p.0),
                    "project" => self.project.clone(),
                    "export" => self.exported.clone(),
                    "report" => self.reviewed.clone(),
                    _ => None,
                }
                .ok_or_else(|| invalid("This folder is unavailable."))?;
                ad_interchange::check_entry(&file)?;
                if !file.is_absolute() || !file.is_file() {
                    return Err(invalid("The file is no longer available."));
                }
                // Only reveal known output paths. Never launch the selected game's executable.
                let windows = std::env::var_os("SystemRoot")
                    .ok_or_else(|| invalid("Windows Explorer is unavailable."))?;
                std::process::Command::new(PathBuf::from(windows).join("explorer.exe"))
                    .arg("/select,")
                    .arg(file)
                    .spawn()?;
            }
            Stage { path, id, slug } => {
                let piece = w.get(&id)?;
                let (_, pending) = export::stage_test(
                    piece
                        .scene
                        .snapshot()
                        .ok_or_else(|| invalid("Complete edits first."))?,
                    &piece.edit().draft,
                    &path,
                    &slug,
                    &[],
                )?;
                result = pending;
            }
            Report { path, expected } => {
                result = export::build_result(&path, expected.as_deref())?;
                if result["kind"] == "review" {
                    self.reviewed = Some(path);
                }
            }
        }
        let w = &self.wardrobe;
        let mut pieces = vec![];
        for p in &w.pieces {
            let g = p.edit();
            let m = p.scene.garment().unwrap();
            let materials:Vec<_>=export::styled(&g.draft,&g.history.current).iter().enumerate().map(|(i,m)|json!({"original":g.history.current.finishes.contains_key(&i).then(||materials::original(&g.draft.materials[i])),"color":m.color,"base":m.base,"normal":m.normal,"orm":m.orm,"roughness":m.roughness,"metallic":m.metallic,"name":m.name})).collect();
            pieces.push(json!({"id":p.id,"name":p.name,"visible":p.visible,"revision":g.history.revision.0,"weighted":m.skin.bones>0,
                "canUndo":g.history.can_step(false),"canRedo":g.history.can_step(true),
                "neckline":p.neckline, "gravity":g.history.current.gravity,"detail":g.history.current.detail,
                "response":g.history.current.response,
                "clearance":g.history.current.gap_mm,
                "pairPossible":p.pair_possible,
                "sourceName":g.filename.rsplit(['/', '\\']).next(),
                "canSeparate":g.history.current.placement==Placement::default() && g.filename.rsplit_once('.').is_some_and(|(_,extension)| extension.eq_ignore_ascii_case("glb")||extension.eq_ignore_ascii_case("gltf")),
                "dress":g.history.current.solved.is_none() && dress::flared(&p.scene.garment_points),
                "layering":g.history.current.layering,
                "masked":!g.history.current.body_mask.is_empty(),
                "movement":g.history.current.movement.iter().filter(|&&b|b!=0).count(),
                "fit":g.history.current.solved.is_some(),"faces":m.faces.len(),"placement":g.history.current.placement,
                "opacityReview":g.draft.warnings.iter().any(|w|w==ad_import::ALPHA_WARNING),
                "materials":materials,"warnings":g.draft.warnings,"frozen":g.history.current.frozen.len()}));
        }
        if self.metadata.is_none() {
            self.metadata = Some(Self::metadata(w)?);
        }
        let mut state = json!({"brushing":self.brush_session.as_ref().map(|(id,_,_)|id),"name":w.name,"pieces":pieces,"outfits":w.outfits,
            "previewKey":w.preview.as_ref().map(|v|&v.key),"saved":w.file,"dirty":w.dirty,"message":message,"result":result,"starter":starter});
        if let Some(Value::Object(metadata)) = &self.metadata {
            state.as_object_mut().unwrap().extend(metadata.clone());
        }
        Ok(state)
    }
    fn metadata(w: &Wardrobe) -> Result<Value> {
        let clips = if let Some(p) = &w.profile {
            motion::list(&library::for_profile(p)?, p)?
                .into_iter()
                .map(|x| json!({"name":x.name,"path":x.path,"frames":x.frames}))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let cards=library::cards()?.into_iter().map(|(library,card)|{
            let meta=ad_interchange::read_metadata(&library.join(&card.hash).join("studio.json")).ok();
            json!({"hash":card.hash,"thumbnail":meta.as_ref().and_then(|m|m["thumbnail"].as_str()),"name":meta.as_ref().and_then(|m|m["label"].as_str()).unwrap_or(&card.name),"origin":card.origin,"height_cm":card.height_cm,"engine":card.engine,"studio":meta.is_some(),"reference":card.project.starts_with("reference-")})
        }).collect::<Vec<_>>();
        let profile=w.profile.as_ref().map(|p|json!({"hash":p.hash,"bones":p.rig.0.len(),"arms":bind_pose::arms(&p.rig),"jointPositions":p.rig.0.iter().map(|b|(&b.name,b.bind.w_axis.truncate().to_array())).collect::<std::collections::BTreeMap<_,_>>(),"boneNames":p.rig.0.iter().map(|b|&b.name).collect::<Vec<_>>(),"faces":p.body.faces.len(),"name":wardrobe::profile_name(p),"canConnect":reconnect::source_asset(p).is_some(),"skin":w.preview.is_some()||creator::skin_dir(p).is_some(),"hair":preview::has_hair(w,p),"canRefreshAppearance":preview::upgrade_dir(w).is_some(),"project":creator::linked(p).map(|p|p.0)}));
        let clip=w.clip.as_ref().map(|c|json!({"identity":ad_interchange::sha256(&c.original.json),"name":c.id.0,"frames":c.samples.frames(),"fps":c.samples.rate_num as f64/c.samples.rate_den as f64}));
        Ok(
            json!({"profile":profile,"clip":clip,"cards":cards,"clips":clips,"peers":publish::peers(w)}),
        )
    }
}

#[tauri::command]
async fn dispatch(
    state: tauri::State<'_, Studio>,
    action: Action,
) -> std::result::Result<Value, String> {
    let state = state.inner().clone();
    if !matches!(
        action,
        Action::Show { .. } | Action::Reorder { .. } | Action::MoveLayer { .. }
    ) && let Some(old) = state
        .fitting
        .lock()
        .map_err(|_| "Restart the editor.")?
        .take()
    {
        old.store(true, Ordering::Relaxed);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut ws = state
            .current
            .try_lock()
            .map_err(|_| "Another edit is still in progress.")?;
        state.stop.store(false, Ordering::Relaxed);
        if matches!(
            action,
            Action::Capture { .. } | Action::Presets { .. } | Action::ImportProject { .. }
        ) {
            state.preview.close();
        }
        ws.apply(action, &state.stop, &state.progress)
            .map_err(|e| e.detail)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn stop_task(state: tauri::State<'_, Studio>) {
    state.stop.store(true, Ordering::Relaxed);
}
#[tauri::command]
fn progress(state: tauri::State<'_, Studio>) -> Value {
    let task = &state.progress;
    let stage = task.stage.lock().unwrap_or_else(|e| e.into_inner());
    json!({"stage":*stage,"count":task.count.load(Ordering::Relaxed)})
}
fn payload(w: &Wardrobe, id: &str, image: Option<usize>) -> Result<Vec<u8>> {
    if id == "groom" && image.is_none() {
        return preview::groom(
            w,
            w.profile
                .as_deref()
                .ok_or_else(|| invalid("No body selected."))?,
        );
    }
    if id == "body" || id == "animation" {
        let p = w
            .profile
            .as_ref()
            .ok_or_else(|| invalid("No body selected."))?;
        return if id == "body" {
            if let Some(i) = image {
                preview::texture(w, p, i)
            } else {
                stream::surface(&p.body, &p.body.positions, None)
            }
        } else {
            stream::palette(
                &w.clip.as_ref().ok_or_else(|| invalid("No clip."))?.samples,
                &p.rig,
            )
        };
    }
    if let Some(key) = id.strip_prefix("mask:") {
        return Ok(bytemuck::cast_slice(&w.get(key)?.edit().history.current.body_mask).to_vec());
    }
    if let Some(key) = id.strip_prefix("movement:") {
        return Ok(w.get(key)?.edit().history.current.movement.to_vec());
    }
    let piece = w.get(id)?;
    if let Some(i) = image {
        let tex = piece
            .edit()
            .draft
            .textures
            .get(i)
            .ok_or_else(|| invalid("Invalid material image."))?;
        let mut data = Vec::with_capacity(8 + tex.as_raw().len());
        data.extend_from_slice(&tex.width().to_le_bytes());
        data.extend_from_slice(&tex.height().to_le_bytes());
        data.extend_from_slice(tex.as_raw());
        return Ok(data);
    }
    stream::surface(
        piece.scene.garment().unwrap(),
        &piece.scene.garment_points,
        Some(&piece.edit().history.current.frozen),
    )
}
#[tauri::command]
async fn dress_preview(
    state: tauri::State<'_, Studio>,
    id: String,
    revision: u64,
    hem: Option<f64>,
    pattern: Option<pattern::Pattern>,
    ease: Option<f64>,
    placement: Option<Placement>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let placement = placement.unwrap_or_default();
    if let Some(old) = state
        .inspection
        .lock()
        .map_err(|_| "Restart the editor.")?
        .take()
    {
        old.store(true, Ordering::Relaxed);
    }
    let current = state.current.clone();
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(old) = state
        .fitting
        .lock()
        .map_err(|_| "Restart the editor.")?
        .replace(stop.clone())
    {
        old.store(true, Ordering::Relaxed);
    }
    tauri::async_runtime::spawn_blocking(move || {
        FitPreview {
            id,
            revision,
            hem,
            pattern,
            ease,
            placement,
        }
        .run(&current, &stop)
    })
    .await
    .map_err(|e| e.to_string())?
}

struct FitPreview {
    id: String,
    revision: u64,
    hem: Option<f64>,
    pattern: Option<pattern::Pattern>,
    ease: Option<f64>,
    placement: Placement,
}

impl FitPreview {
    fn run(
        self,
        current: &Mutex<Workspace>,
        stop: &AtomicBool,
    ) -> std::result::Result<tauri::ipc::Response, String> {
        let Self {
            id,
            revision,
            hem,
            pattern,
            ease,
            placement,
        } = self;
        let origin = Placement::default();
        let (profile, source, solved, gap, previous_gap, registered, mut basis) = {
            let ws = current.lock().map_err(|_| "Please restart the editor.")?;
            let piece = ws.wardrobe.get(&id).map_err(|e| e.detail)?;
            let g = piece.edit();
            let mut layout = g.history.current.clone();
            layout.placement = placement;
            if g.history.revision.0 != revision
                || !piece.visible
                || (layout.solved.is_some()
                    && (hem.is_some() || pattern.is_some() || !layout.frozen.is_empty()))
                || !layout.valid(g.draft.parts.len())
            {
                return Err("Garment changed during placement.".to_owned());
            }
            let gap =
                author::clearance(ease, g.history.current.gap_mm / 1000.).map_err(|e| e.detail)?;

            if stop.load(Ordering::Relaxed) {
                return Err("Garment changed during placement.".into());
            }
            let exact = if placement == origin {
                &ws.registered
            } else {
                &ws.fitted
            };
            if let Some(hit) = exact
                .as_ref()
                .filter(|fit| fit.matches(piece, hem, pattern, gap, &placement))
            {
                return Ok(tauri::ipc::Response::new(encode_points(&hit.points)));
            }
            // Only anchors on the immutable accepted shape survive a change
            // of clearance. Registered points depend on the exact gap.
            let previous = ws
                .registered
                .as_ref()
                .filter(|fit| fit.matches(piece, hem, pattern, fit.gap, &origin));
            let registered = previous
                .filter(|fit| fit.gap == gap)
                .map(|fit| fit.points.clone());
            let basis = previous.and_then(|fit| {
                if fit.gap == gap
                    || (layout.solved.is_some() && matches!(fit.basis, Some(FitBasis::Solved(_))))
                {
                    fit.basis.clone()
                } else {
                    None
                }
            });
            (
                piece.scene.profile.clone().ok_or("Select a body.")?,
                g.draft.clone(),
                layout.solved.map(|shape| shape.0),
                gap,
                g.history.current.gap_mm / 1000.,
                registered,
                basis,
            )
        };
        let cache = |placement, points, basis| CachedFit {
            solved: solved
                .as_ref()
                .map(|mesh| (Arc::downgrade(mesh), previous_gap)),
            basis,
            placement,
            source: Arc::downgrade(&source),
            body: Arc::downgrade(&profile),
            revision,
            hem,
            pattern,
            gap,
            points,
        };

        let manual = pattern.filter(|p| {
            matches!(p.cut, pattern::Cut::Placed | pattern::Cut::Exact) && hem.is_none()
        });
        let delta = gap - previous_gap;
        let shifted = solved.is_some() && delta.abs() >= 1e-9;
        let reused = registered.is_some();
        let mut points = if let Some(cut) = manual {
            cut.preview(&profile, &source.mesh, gap, &placement, stop)
                .map_err(|e| e.detail)?
        } else if let Some(points) = registered {
            points
        } else {
            match (hem, pattern) {
                (None, None) => solved
                    .as_ref()
                    .ok_or_else(|| invalid("Select a fitted garment."))
                    .and_then(|mesh| {
                        let mut points = mesh.positions.clone();
                        if shifted {
                            if let Some(FitBasis::Solved(anchors)) = &basis {
                                anchors.clearance(&mut points, delta, stop)?;
                            } else if points.len() <= MAX_ANCHORS {
                                let anchors = Arc::new(contour::PlacementBasis::prepare(
                                    profile.clone(),
                                    &points,
                                    stop,
                                )?);
                                anchors.clearance(&mut points, delta, stop)?;
                                basis = Some(FitBasis::Solved(anchors));
                            } else {
                                contour::change_clearance(&profile, &mut points, delta, stop)?;
                            }
                        }
                        Ok(points)
                    }),
                (Some(hem), None) => {
                    dress::preview(&profile, &source.mesh, gap, hem, &origin, stop)
                }
                (None, Some(cut)) => cut.preview(&profile, &source.mesh, gap, &origin, stop),
                _ => Err(invalid("Choose one garment style.")),
            }
            .map_err(|e| e.detail)?
        };
        let mut new_base = None;
        if manual.is_none() && placement != origin {
            // Build interpolation data only on first use. A registered
            // shape and an accepted mesh can require different anchors.
            if points.len() <= MAX_ANCHORS
                && (basis.is_none() || (shifted && matches!(basis, Some(FitBasis::Solved(_)))))
            {
                let anchors = Arc::new(
                    contour::PlacementBasis::prepare(profile.clone(), &points, stop)
                        .map_err(|e| e.detail)?,
                );
                basis = Some(if solved.is_some() && !shifted {
                    FitBasis::Solved(anchors)
                } else {
                    FitBasis::Registered(anchors)
                });
            }
            if !reused {
                new_base = Some(cache(origin, points.clone(), basis.clone()));
            }
            let mesh = solved.as_deref().unwrap_or(&source.mesh);
            if let Some(FitBasis::Registered(anchors) | FitBasis::Solved(anchors)) = &basis {
                anchors.apply(mesh, &mut points, &placement, stop)
            } else {
                contour::reposition(&profile, mesh, &mut points, &placement, stop)
            }
            .map_err(|e| e.detail)?;
        }
        let response = tauri::ipc::Response::new(encode_points(&points));
        let cache = cache(
            placement,
            points,
            if placement == origin {
                basis.clone()
            } else {
                None
            },
        );
        let mut ws = current.lock().map_err(|_| "Restart the editor.")?;
        if stop.load(Ordering::Relaxed)
            || !ws
                .wardrobe
                .get(&id)
                .is_ok_and(|p| cache.matches(p, hem, pattern, gap, &placement))
        {
            return Err("Garment changed during placement.".into());
        }
        if placement == Placement::default() {
            ws.registered = Some(cache);
        } else {
            if let Some(base) = new_base {
                ws.registered = Some(base);
            } else if reused
                && ws.registered.as_ref().is_some_and(|base| {
                    ws.wardrobe
                        .get(&id)
                        .is_ok_and(|p| base.matches(p, hem, pattern, gap, &origin))
                })
                && let Some(base) = &mut ws.registered
            {
                base.basis = basis;
            }
            ws.fitted = Some(cache);
        }
        Ok(response)
    }
}
fn encode_points(points: &[glam::DVec3]) -> Vec<u8> {
    points
        .iter()
        .flat_map(|p| p.as_vec3().to_array())
        .flat_map(f32::to_le_bytes)
        .collect()
}
// Simplify the immutable source without holding the editor lock.
#[tauri::command]
async fn detail_preview(
    state: tauri::State<'_, Studio>,
    id: String,
    revision: u64,
    value: u8,
) -> std::result::Result<tauri::ipc::Response, String> {
    let current = state.current.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let source = {
            let ws = current.lock().map_err(|_| "Please restart the editor.")?;
            let edit = ws.wardrobe.get(&id).map_err(|e| e.detail)?.edit();
            if edit.history.revision.0 != revision {
                return Err("This garment changed during optimization.".to_string());
            }
            edit.draft.clone()
        };
        let plan = ad_import::Reduction::new(&source.mesh, value).map_err(|e| e.detail)?;
        let (groups, indices) = plan.draw_indices();
        let mut bytes = Vec::with_capacity((groups.len() + indices.len()) * 4);
        bytes.extend_from_slice(bytemuck::cast_slice(groups));
        bytes.extend_from_slice(bytemuck::cast_slice(indices));
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn scene_data(
    state: tauri::State<'_, Studio>,
    id: String,
    image: Option<usize>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let current = state.current.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ws = current.lock().map_err(|_| "Please restart the editor.")?;
        payload(&ws.wardrobe, &id, image)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.detail)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn pick(kind: String) -> std::result::Result<Option<PathBuf>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dialog = rfd::FileDialog::new();
        match kind.as_str() {
            "projectParent" => dialog
                .set_title("Choose a parent folder for a new Unreal project")
                .pick_folder(),
            "engine" => dialog
                .set_title("Select the matching Unreal Engine installation")
                .pick_folder(),
            "wardrobe" => dialog
                .set_title("Choose a new wardrobe folder")
                .set_file_name("MyWardrobe")
                .save_file(),
            "exchange" => dialog
                .set_title("Create a new folder for skeletal meshes")
                .set_file_name("SkeletalMeshes")
                .save_file(),
            "size" => dialog
                .set_title("Choose another fitted size")
                .add_filter("Fitted wardrobe", &["adwardrobe"])
                .pick_file(),
            "export" => dialog
                .set_title("Create an independent Unreal project")
                .set_file_name("MyCollection")
                .save_file(),
            "studio" => dialog
                .set_title("Create an Unreal authoring project")
                .set_file_name("AssDripStudio")
                .save_file(),
            "project" => dialog
                .add_filter("Unreal project", &["uproject"])
                .pick_file(),
            "browse" => dialog
                .add_filter(
                    "Garment, wardrobe or Unreal project",
                    &[
                        "glb",
                        "gltf",
                        "obj",
                        "fbx",
                        "adwardrobe",
                        "assdrip",
                        "uproject",
                    ],
                )
                .pick_file(),
            "open" => dialog
                .add_filter(
                    "AssDrip wardrobe or project",
                    &["adwardrobe", "assdrip", "uproject"],
                )
                .pick_file(),
            "garment" => dialog
                .add_filter("Garment", &["glb", "gltf", "obj", "fbx", "assdrip"])
                .pick_file(),
            "motion" | "report" => dialog
                .add_filter("Unreal capture or result", &["json"])
                .pick_file(),
            _ => None,
        }
    })
    .await
    .map_err(|e| e.to_string())
}
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

/// Read through the very same asset provider that serves the desktop window.
/// Hashing the executable alone cannot catch an incomplete embedded frontend.
pub(super) fn check_interface() -> Result<()> {
    let app = context();
    let read = |key: &str| {
        app.assets()
            .get(&key.into())
            .filter(|data| !data.is_empty())
            .ok_or_else(|| Error::new("AD_BUNDLE", format!("Missing Studio asset {key}")))
    };
    let html = read("index.html")?;
    let html =
        std::str::from_utf8(&html).map_err(|_| Error::new("AD_BUNDLE", "Invalid Studio index"))?;
    let mut script = false;
    let mut style = false;
    for path in html.split('"').filter(|s| s.starts_with("/assets/")) {
        read(path)?;
        script |= path.ends_with(".js");
        style |= path.ends_with(".css");
    }
    if !script || !style || !html.contains("id=\"root\"") {
        return Err(Error::new("AD_BUNDLE", "Incomplete Studio entry point"));
    }
    Ok(())
}

#[test]
fn desktop_embeds_the_studio_entry_point_and_its_dependencies() {
    check_interface().unwrap();
}

pub fn run(initial: Option<PathBuf>, initial_clip: Option<String>) {
    let state = Studio::default();
    let preview = state.preview.clone();
    state.current.lock().unwrap().initial = initial;
    state.current.lock().unwrap().initial_clip = initial_clip;
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            dispatch,
            pick,
            scene_data,
            detail_preview,
            openings::blocked_openings,
            closet::garment_library,
            closet::garment_refit,
            closet::garment_thumbnail,
            proximity::body_distances,
            dress_preview,
            fit_check::fit_contacts,
            layering::layer_preview,
            layering::setup_spacing,
            accessory::accessory_preview,
            accessory::caps::blocked_accessory,
            stop_task,
            progress,
            live::preview_preset,
            live::close_preview
        ])
        .build(context())
        .expect("Could not start the AssDrip workspace")
        .run(move |_, event| preview.on_app_event(&event));
}

/// Batch entry point for creating a wardrobe through the same validated actions as the desktop.
pub(super) fn create_character(
    engine: &Path,
    source: Option<&Path>,
    output: &Path,
    project: Option<&Path>,
) -> Result<()> {
    if output.try_exists()? {
        return Err(invalid("Choose a new wardrobe folder."));
    }
    let mut ws = Workspace::default();
    let progress = TaskProgress::default();
    let cancel = AtomicBool::new(false);
    let mut dispatch = |action| ws.apply(action, &cancel, &progress);
    let mut index = Value::Null;
    if let Some(path) = project {
        if output
            .parent()
            .ok_or_else(|| invalid("Choose a separate output directory."))?
            .canonicalize()?
            .starts_with(
                path.parent()
                    .ok_or_else(|| invalid("Invalid project path."))?
                    .canonicalize()?,
            )
        {
            return Err(invalid(
                "Choose a wardrobe folder outside of your Unreal project.",
            ));
        }
        dispatch(Action::Inspect {
            path: path.to_owned(),
        })?;
        index = dispatch(Action::Index {
            installation: engine.to_owned(),
        })?;
    } else {
        dispatch(Action::Presets {
            installation: Some(engine.to_owned()),
        })?;
    }
    let result = if let Some(source) = source {
        let value = source.to_str().ok_or_else(|| invalid("Invalid source"))?;
        let request = creator::Character {
            preset: project.is_none().then(|| value.to_owned()),
            asset: project.map(|_| value.to_owned()),
            clip: None,
            measurements: Default::default(),
            name: value.rsplit('/').next().unwrap_or(value).to_owned(),
        };
        dispatch(Action::Capture {
            request,
            refit: false,
        })?
    } else {
        let assets = index["result"]["assets"]
            .as_array()
            .ok_or_else(|| invalid("No Unreal inventory."))?;
        let select = |kind: &str| {
            assets
                .iter()
                .filter(|a| a["kind"] == kind)
                .filter_map(|a| a["path"].as_str().map(str::to_owned))
                .collect()
        };
        dispatch(Action::ImportProject {
            characters: select("MetaHumanCharacter"),
            garments: select("MetaHumanWardrobeItem"),
            clip: None,
            reference: false,
        })?
    };
    let saved = dispatch(Action::Save {
        folder: Some(output.to_owned()),
    })?;
    println!(
        "{}",
        json!({"profile":result["profile"],"clip":result["clip"],"message":result["message"],"items":result["pieces"].as_array().map(Vec::len),"wardrobe":saved["saved"]})
    );
    Ok(())
}

/// Assign all native items from a second project to all the selected project's
/// MetaHuman Characters, using the same two inventories as the desktop.
pub(super) fn share_wardrobe(
    engine: &Path,
    project: &Path,
    source: &Path,
    out: &Path,
    wear: Option<&str>,
) -> Result<()> {
    let mut ws = Workspace::default();
    let task = TaskProgress::default();
    let cancel = AtomicBool::new(false);
    let mut run = |action| ws.apply(action, &cancel, &task);
    run(Action::Inspect {
        path: project.to_owned(),
    })?;
    let index = run(Action::Index {
        installation: engine.to_owned(),
    })?;
    let other = run(Action::BrowseWardrobe {
        path: source.to_owned(),
    })?;
    let assets = |data: &Value, kind: &str| {
        data["result"]["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["kind"] == kind)
            .filter_map(|a| a["path"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let characters = assets(&index, "MetaHumanCharacter");
    let items = assets(&other, "MetaHumanWardrobeItem");
    let active = wear
        .map(|name| {
            items
                .iter()
                .position(|p| p == name)
                .ok_or_else(|| invalid("Specify the full /Game/... path of a Wardrobe Item."))
        })
        .transpose()?;
    let result = run(Action::Share {
        folder: out.to_owned(),
        selection: share::Selection {
            characters,
            items,
            external: true,
            active,
        },
    })?;
    println!("{}", result["result"]);
    Ok(())
}

pub(super) fn export_fbx(file: &Path, folder: &Path) -> Result<()> {
    let w = Wardrobe::open(file)?;
    let value = fbx::write(&w, folder, &AtomicBool::new(false), &AtomicUsize::new(0))?;
    println!("{value}");
    Ok(())
}

pub(super) fn connect_wardrobe(
    engine: &Path,
    file: &Path,
    project: &Path,
    folder: &Path,
) -> Result<()> {
    let parent = folder
        .parent()
        .ok_or_else(|| invalid("Choose a new folder."))?
        .canonicalize()?;
    if folder.try_exists()?
        || parent.starts_with(
            project
                .parent()
                .ok_or_else(|| invalid("Select a project."))?
                .canonicalize()?,
        )
    {
        return Err(invalid(
            "Choose an unused directory outside the shared collection.",
        ));
    }
    let mut ws = Workspace::default();
    let cancel = AtomicBool::new(false);
    let task = TaskProgress::default();
    ws.apply(
        Action::Open {
            path: file.to_owned(),
        },
        &cancel,
        &task,
    )?;
    ws.apply(
        Action::Reconnect {
            project: project.to_owned(),
            installation: Some(engine.to_owned()),
        },
        &cancel,
        &task,
    )?;
    let saved = ws.apply(
        Action::Save {
            folder: Some(folder.to_owned()),
        },
        &cancel,
        &task,
    )?;
    println!(
        "{}",
        json!({"saved":saved["saved"],"profile":saved["profile"]["hash"],"motion":saved["clip"]["identity"],"outfits":saved["outfits"],"pieces":saved["pieces"].as_array().map(Vec::len)})
    );
    Ok(())
}
pub(super) fn export_wardrobe(
    file: &Path,
    folder: &Path,
    second: Option<&str>,
    sizes: Vec<PathBuf>,
    editable: bool,
    opaque: bool,
    visible_only: bool,
) -> Result<()> {
    let mut w = Wardrobe::open(file)?;
    if visible_only {
        w.retain_visible();
        if w.pieces.is_empty() {
            return Err(invalid("Show a layer before exporting."));
        }
    }
    let active = if second == Some("--visible") {
        Some("combined")
    } else {
        w.pieces.iter().find(|p| p.visible).map(|p| p.id.as_str())
    };
    let mut wearers = Vec::new();
    let second = if second == Some("--visible") {
        None
    } else if second == Some("--all-imported") {
        wearers = publish::peers(&w).into_iter().map(|p| p.hash).collect();
        if wearers.is_empty() {
            return Err(invalid("No other characters from this import."));
        }
        None
    } else {
        second
    };
    let result = publish::build(
        &w,
        folder,
        &publish::Selection {
            visible_only,
            active: active.map(str::to_owned),
            second: second.map(str::to_owned),
            wearers,
            sizes,
            editable,
            opaque,
        },
        &AtomicBool::new(false),
        &TaskProgress::default(),
    )?;
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    #[test]
    fn clearance_reuses_only_the_accepted_surface_and_repositions_without_drift() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let body = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(body.clone()))?;
        author::batch(&mut scene, author::Operation::Fit)?;
        let mut ws = Workspace::default();
        ws.wardrobe.profile = Some(body.clone());
        ws.wardrobe.add(scene)?;
        let piece = &ws.wardrobe.pieces[0];
        let id = piece.id.clone();
        let revision = piece.edit().history.revision.0;
        let old = piece.edit().history.current.gap_mm;
        let original = piece
            .edit()
            .history
            .current
            .solved
            .as_ref()
            .unwrap()
            .0
            .clone();
        let current = Mutex::new(ws);
        let stop = AtomicBool::new(false);
        let request = |mm, y| FitPreview {
            id: id.clone(),
            revision,
            hem: None,
            pattern: None,
            ease: Some(mm),
            placement: Placement {
                translation_mm: [0., y, 0.],
                ..Default::default()
            },
        };
        let run = |mm, y| -> Result<()> {
            let mut expected = original.positions.clone();
            contour::change_clearance(&body, &mut expected, mm / 1000. - old / 1000., &stop)?;
            let p = request(mm, y);
            contour::reposition(&body, &original, &mut expected, &p.placement, &stop)?;
            let _ = p.run(&current, &stop).map_err(invalid)?;
            let ws = current.lock().unwrap();
            let fit = if y == 0. { &ws.registered } else { &ws.fitted };
            assert_eq!(fit.as_ref().unwrap().points, expected);
            Ok(())
        };
        let accepted = || {
            let ws = current.lock().unwrap();
            let Some(FitBasis::Solved(a)) = &ws.registered.as_ref().unwrap().basis else {
                panic!("missing accepted shape");
            };
            a.clone()
        };
        run(old + 1., 0.)?;
        let initial = accepted();
        run(old + 2., 0.)?;
        assert!(Arc::ptr_eq(&accepted(), &initial));
        run(old + 2., 2.)?;
        run(old + 2., 4.)?;
        run(old + 2., 4.)?;
        run(old + 1., 0.)?;
        assert!(!Arc::ptr_eq(&accepted(), &initial));
        let mut stale = request(old + 1., 0.);
        stale.revision += 1;
        assert!(stale.run(&current, &stop).is_err());
        assert!(
            request(old + 1., 0.)
                .run(&current, &AtomicBool::new(true))
                .is_err()
        );
        let mut ws = current.lock().unwrap();
        let fit = ws.registered.take().unwrap();
        let piece = &mut ws.wardrobe.pieces[0];
        let matches = |piece: &wardrobe::Piece| {
            fit.matches(piece, None, None, fit.gap, &Placement::default())
        };
        assert!(matches(piece));
        piece.scene.edit.as_mut().unwrap().history.current.gap_mm += 1.;
        assert!(!matches(piece));
        piece.scene.edit.as_mut().unwrap().history.current.gap_mm = old;
        piece
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .solved
            .as_mut()
            .unwrap()
            .0 = Arc::new((*original).clone());
        assert!(!matches(piece));
        Ok(())
    }

    #[test]
    #[ignore = "Requires a fresh linked QA studio without Run in its library"]
    fn select_installed_motion() -> Result<()> {
        let hash = std::env::var("ASSDRIP_QA_HASH").map_err(invalid)?;
        let (root, card) = library::lookup(&hash)?;
        let profile = catalog::reopen(&root, &card)?;
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let before = motion::list(&root, &profile)?.len();
        let list = creator::motions(&profile, true, &[], true, &stop, &task)?;
        let entries = list["sequences"].as_array().unwrap();
        println!("{} stock entries", entries.len());
        let run = entries.iter().find(|e| e["name"] == "Run").unwrap();
        assert_eq!(run["status"], "compatible");
        assert!(list["imported"].as_array().unwrap().is_empty());
        assert_eq!(motion::list(&root, &profile)?.len(), before);
        let result = creator::motions(
            &profile,
            true,
            &[run["path"].as_str().unwrap().to_owned()],
            false,
            &stop,
            &task,
        )?;
        assert_eq!(result["failed"], json!([]));
        assert_eq!(result["imported"].as_array().unwrap().len(), 1);
        let clips = motion::list(&root, &profile)?;
        assert_eq!(clips.len(), before + 1);
        let entry = clips.iter().find(|x| x.name == "Run").unwrap();
        let sample = load_clip(&entry.path, &profile)?;
        println!(
            "Selected Run reloaded with {} frames",
            sample.samples.frames()
        );
        assert!(sample.samples.frames() > 0);
        Ok(())
    }
    #[test]
    #[ignore = "Requires a linked private UE 5.9 studio with the MetaHuman optional animation pack"]
    fn installed_motions() -> Result<()> {
        let hash = std::env::var("ASSDRIP_QA_HASH").map_err(invalid)?;
        let (root, card) = library::lookup(&hash)?;
        let profile = catalog::reopen(&root, &card)?;
        let result = creator::motions(
            &profile,
            true,
            &[],
            false,
            &AtomicBool::new(false),
            &TaskProgress::default(),
        )?;
        println!("Motion import {result}");
        let mut names = vec![];
        for entry in motion::list(&root, &profile)? {
            let clip = load_clip(&entry.path, &profile)?;
            println!("{} {} frames", entry.name, clip.samples.frames());
            assert!(clip.samples.frames() > 0);
            names.push(entry.name);
        }
        for label in ["Walk", "Run", "Stand", "Body_ROM"] {
            assert!(names.iter().any(|s| s == label), "{label}");
        }
        Ok(())
    }
    #[test]
    #[ignore = "Requires a saved sweater and the two buckle hits captured in Studio"]
    fn strap_attachments() -> Result<()> {
        let path = |name| std::env::var(name).map(PathBuf::from).map_err(invalid);
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        ws.apply(
            Action::Open {
                path: path("ASSDRIP_QA_SWEATER")?,
            },
            &stop,
            &task,
        )?;
        let hits: Vec<Value> =
            serde_json::from_slice(&std::fs::read(path("ASSDRIP_QA_HITS")?)?).map_err(invalid)?;
        assert_eq!(hits.len(), 2);
        let id = ws.wardrobe.pieces[0].id.clone();
        let key = format!("movement:{id}");
        let mut previous = payload(&ws.wardrobe, &key, None)?;
        for hit in hits {
            let piece = &ws.wardrobe.pieces[0];
            let rev = piece.edit().history.revision.0;
            let stroke = serde_json::from_value(json!({
                "revision":rev,"tool":"cord","radius":10.,"amount":1.,"weight":1.,"bone":0,
                "delta":[0.,0.,0.],"hits":[hit]
            }))
            .map_err(invalid)?;
            ws.apply(
                Action::Brush {
                    id: id.clone(),
                    stroke,
                },
                &stop,
                &task,
            )?;
            let mesh = ws.wardrobe.pieces[0].scene.garment().unwrap();
            let mask = payload(&ws.wardrobe, &key, None)?;
            let picked = hit["vertices"][0].as_u64().unwrap() as usize;
            let side = mesh.positions[picked].x.signum();
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for (i, p) in mesh.positions.iter().enumerate() {
                if p.x * side <= 0. {
                    assert_eq!(previous[i], mask[i]);
                    continue;
                }
                if mask[i] != 0 {
                    max = max.max(p.y);
                    min = min.min(p.y);
                }
            }
            println!("Cloth range {min:.3} to {max:.3} m");
            assert!(max - min > 0.28);
            assert!(mask.iter().filter(|&&m| m != 0).count() < 1000);
            previous = mask;
        }
        let dir = path("ASSDRIP_QA_OUTPUT")?;
        std::fs::create_dir(&dir)?;
        let saved = ws.apply(
            Action::Save {
                folder: Some(dir.join("Wardrobe")),
            },
            &stop,
            &task,
        )?;
        let restored = Wardrobe::open(Path::new(saved["saved"].as_str().unwrap()))?;
        assert_eq!(
            payload(
                &restored,
                &format!("movement:{}", restored.pieces[0].id),
                None
            )?,
            previous
        );
        println!(
            "{} moving points after reload",
            previous.iter().filter(|&&m| m != 0).count()
        );
        for (file, data) in [
            ("fitted.bin", payload(&ws.wardrobe, &id, None)?),
            ("fitted.json", serde_json::to_vec(&saved).unwrap()),
            ("movement.bin", previous),
            ("body.bin", payload(&restored, "body", None)?),
            ("animation.bin", payload(&restored, "animation", None)?),
            (
                "cloth-0.bin",
                payload(&restored, &restored.pieces[0].id, Some(0))?,
            ),
        ] {
            std::fs::write(dir.join(file), data)?;
        }
        Ok(())
    }
    #[test]
    #[ignore = "Requires the local sample dress, sweater and a Full Body profile with motion"]
    fn fabric_workflow() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let models = PathBuf::from(var("ASSDRIP_QA_MODELS")?);
        let output = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        for skirt in [true, false] {
            let mut ws = Workspace::default();
            let dir = output.join(if skirt { "skirt" } else { "straps" });
            std::fs::create_dir_all(&dir)?;
            ws.apply(
                Action::New {
                    hash: var("ASSDRIP_QA_HASH")?,
                    name: "Jelena".into(),
                },
                &stop,
                &task,
            )?;
            ws.apply(
                Action::Add {
                    copy: false,
                    quality: None,
                    path: if skirt {
                        PathBuf::from(var("ASSDRIP_QA_GARMENT")?)
                    } else {
                        models.join("oversized_sweater.glb")
                    },
                },
                &stop,
                &task,
            )?;
            let id = ws.wardrobe.pieces[0].id.clone();
            ws.apply(
                Action::Rename {
                    id: id.clone(),
                    name: if skirt {
                        "Gothic dress"
                    } else {
                        "Oversized sweater"
                    }
                    .into(),
                },
                &stop,
                &task,
            )?;
            ws.apply(
                Action::Tailor {
                    auto_range: false,
                    placement_only: false,
                    id: id.clone(),
                    revision: 0,
                    placement: Placement::default(),
                    dress: skirt,
                    hem: skirt.then_some(0.226),
                    distance: 85.,
                    ease: Some(3.),
                    pattern: (!skirt).then_some(pattern::Pattern {
                        cut: pattern::Cut::Sleeves,
                        low: 0.465,
                        high: 0.852,
                        cuff: 0.58,
                        match_rise: true,
                        straighten: 0.,
                        pose: None,
                        skip_correction: false,
                        sleeve_weights: false,
                        turns: 0,
                    }),
                },
                &stop,
                &task,
            )?;
            // Neither tailoring nor opening a fitted layer should author a
            // motion mask. Only the explicit strokes below release points.
            let pinned = |w: &Wardrobe| w.pieces[0].edit().history.current.movement.is_empty();
            assert!(pinned(&ws.wardrobe));
            let (path, _) = ws
                .wardrobe
                .write_snapshot(Some(&dir.join("Pinned")), &stop)?;
            assert!(pinned(&Wardrobe::open(&path)?));
            let mut previous = 0;
            let anchors = if skirt {
                vec![[0., 0.93, 0.12]]
            } else {
                vec![[0.108, 1.07, 0.113], [-0.091, 1.07, 0.122]]
            };
            for target in anchors {
                let piece = &ws.wardrobe.pieces[0];
                let m = piece.scene.garment().unwrap();
                let p = glam::DVec3::from_array(target);
                let face = m
                    .faces
                    .iter()
                    .min_by(|a, b| {
                        let d = |f: &ad_domain::Face| {
                            m.positions[f.vertices[0].0 as usize].distance_squared(p)
                        };
                        d(a).total_cmp(&d(b))
                    })
                    .unwrap();
                let hit = face.vertices.map(|id| id.0);
                let stroke = serde_json::from_value(serde_json::json!({
                    "revision":piece.edit().history.revision.0,"tool":if skirt{"hem"}else{"cord"},
                    "radius":10.,"amount":1.,"weight":1.,"bone":0,"delta":[0.,0.,0.],
                    "hits":[{"vertices":hit,"bary":[1.,0.,0.]}]
                }))
                .map_err(invalid)?;
                let state = ws.apply(
                    Action::Brush {
                        id: id.clone(),
                        stroke,
                    },
                    &stop,
                    &task,
                )?;
                let mask = payload(&ws.wardrobe, &format!("movement:{id}"), None)?;
                let n = mask.iter().filter(|&&w| w > 0).count();
                println!(
                    "{target:?} {hit:?} · {n} movable points · {}",
                    state["message"]
                );
                assert_eq!(mask[hit[0] as usize], 0);
                assert!(mask.contains(&255));
                if skirt {
                    assert!(n > 1000);
                } else {
                    assert!((40..450).contains(&(n - previous)));
                }
                previous = n;
            }
            let saved = ws.apply(
                Action::Save {
                    folder: Some(dir.join("Wardrobe")),
                },
                &stop,
                &task,
            )?;
            let w = Wardrobe::open(Path::new(saved["saved"].as_str().unwrap()))?;
            let mask = payload(&ws.wardrobe, &format!("movement:{id}"), None)?;
            assert_eq!(
                mask,
                payload(&w, &format!("movement:{}", w.pieces[0].id), None)?
            );
            for (file, data) in [
                ("fitted.bin", payload(&ws.wardrobe, &id, None)?),
                ("fitted.json", serde_json::to_vec(&saved).unwrap()),
                ("movement.bin", mask),
                ("body.bin", payload(&w, "body", None)?),
                ("animation.bin", payload(&w, "animation", None)?),
                ("cloth-0.bin", payload(&w, &w.pieces[0].id, Some(0))?),
            ] {
                std::fs::write(dir.join(file), data)?;
            }
        }
        Ok(())
    }
    // Load only the fitted geometry between cases. A collection of full
    // portable wardrobes would duplicate the body, motion and textures.
    #[test]
    #[ignore = "Requires local fitted wardrobes for the same body and its motion library"]
    fn motion_library_contacts() -> Result<()> {
        let cases: Vec<(String, PathBuf)> =
            serde_json::from_str(&std::env::var("ASSDRIP_QA_WARDROBES").map_err(invalid)?)
                .map_err(invalid)?;
        let stop = AtomicBool::new(false);
        let mut profile: Option<Arc<Profile>> = None;
        let mut models = Vec::new();
        let masked = std::env::var_os("ASSDRIP_QA_VISIBLE_BODY").is_some();
        let mut display = None;
        if masked {
            assert_eq!(cases.len(), 1);
        }
        for (name, path) in cases {
            let w = Wardrobe::open(&path)?;
            let p = w.profile.as_ref().unwrap();
            assert_eq!(profile.get_or_insert_with(|| p.clone()).hash, p.hash);
            let order = w.visible_layers();
            assert!(!order.is_empty());
            if masked {
                assert_eq!(order.len(), 1);
                let spans = &w.pieces[order[0]].edit().history.current.body_mask;
                assert!(!spans.is_empty());
                let visible = crate::mask::visible_body(p, spans)?;
                println!(
                    "Hidden body faces {}",
                    p.body.faces.len() - visible.faces.len()
                );
                display = Some(visible);
            }
            for (&idx, fitted) in order.iter().zip(layering::outfit(&w, &order, &stop)?) {
                let mut mesh = (*fitted).clone();
                mesh.corners = Vec::new();
                assert!(mesh.skin.bones > 0);
                let label = if order.len() == 1 {
                    name.clone()
                } else {
                    format!("{}-{idx}", name)
                };
                models.push((label, mesh));
            }
        }
        let p = profile.unwrap();
        let obstacle = display.as_ref().unwrap_or(&p.body);
        let limit = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(12);
        let entries = motion::list(&library::for_profile(&p)?, &p)?;
        assert!(!entries.is_empty());
        for entry in entries {
            let clip = load_clip(&entry.path, &p)?;
            let count = clip.samples.frames();
            assert!(count > 0);
            let mut hits = vec![vec![0usize; models.len()]; count];
            std::thread::scope(|scope| {
                for (i, chunk) in hits.chunks_mut(count.div_ceil(limit)).enumerate() {
                    let (p, stop, models, clip) = (&p, &stop, &models, &clip);
                    scope.spawn(move || {
                        let mut surface = ad_geometry::Surface::unsigned(obstacle, stop).unwrap();
                        let start = i * count.div_ceil(limit);
                        for (offset, row) in chunk.iter_mut().enumerate() {
                            let pose = clip.samples.frame(start + offset).unwrap();
                            let body = p.body.deform(&p.rig, pose).unwrap();
                            surface.set_pose(body, stop).unwrap();
                            for ((_, mesh), value) in models.iter().zip(row) {
                                let points = mesh.deform(&p.rig, pose).unwrap();
                                *value = match surface.crossed_faces_at(mesh, &points, stop) {
                                    Ok(faces) => faces.len(),
                                    Err(ad_geometry::Failure::PairLimit) => {
                                        // A fully bent pose can make the refitted bind BVH
                                        // too broad. Count each face once in smaller batches.
                                        let mut part = mesh.clone();
                                        mesh.faces
                                            .chunks(32_768)
                                            .map(|slice| {
                                                part.faces.clear();
                                                part.faces.extend_from_slice(slice);
                                                surface
                                                    .crossed_faces_at(&part, &points, stop)
                                                    .unwrap()
                                                    .len()
                                            })
                                            .sum()
                                    }
                                    Err(e) => panic!("Frame {} failed: {e:?}", start + offset),
                                };
                            }
                        }
                    });
                }
            });
            for (i, (name, mesh)) in models.iter().enumerate() {
                let frames = hits.iter().map(|row| row[i]).collect::<Vec<_>>();
                let row = json!({"case":name,"clip":entry.name,"faces":mesh.faces.len(),"contacts":frames});
                println!("MOTION {row}");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "Needs a saved local wardrobe and Walk or Run for its body"]
    fn garment_motion_contacts() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let wardrobe = Wardrobe::open(&path)?;
        let p = wardrobe.profile.as_ref().unwrap();
        let meshes = wardrobe
            .pieces
            .iter()
            .filter(|piece| piece.visible)
            .map(|piece| piece.scene.garment().unwrap())
            .collect::<Vec<_>>();
        assert!(!meshes.is_empty());
        let stop = AtomicBool::new(false);
        let mut surface = ad_geometry::Surface::build(&p.body, &stop).map_err(author::failure)?;
        let mut count = 0;
        for entry in motion::list(&library::for_profile(p)?, p)? {
            if !matches!(entry.name.as_str(), "Walk" | "Run") {
                continue;
            }
            let clip = load_clip(&entry.path, p)?;
            let mut hits = vec![0; clip.samples.frames()];
            let mut zones = [0usize; 5];
            let mut worst = 0.0_f64;
            let mut at = glam::DVec3::ZERO;

            for (frame, n) in hits.iter_mut().enumerate() {
                let pose = clip.samples.frame(frame).unwrap();
                let body = p.body.deform(&p.rig, pose).unwrap();
                surface.set_pose(body, &stop).map_err(author::failure)?;
                for m in &meshes {
                    let points = m.deform(&p.rig, pose).unwrap();
                    assert!(points.iter().all(|p| p.is_finite()));
                    let faces = surface
                        .crossed_faces_at(m, &points, &stop)
                        .map_err(author::failure)?;
                    *n += faces.len();
                    for f in faces {
                        let tri = m.faces[f.0 as usize].vertices;
                        let v = m.positions[tri[0].0 as usize];
                        zones[if v.x.abs() > 0.26 {
                            0
                        } else if v.x.abs() > 0.16 {
                            1
                        } else if v.y > 1.3 {
                            2
                        } else if v.y > 1.1 {
                            3
                        } else {
                            4
                        }] += 1;
                        for i in tri {
                            let q = points[i.0 as usize];
                            let hit = surface.nearest(q);
                            let depth = (hit.point - q).dot(hit.normal);
                            if depth > worst {
                                worst = depth;
                                at = v;
                            }
                        }
                    }
                }
            }
            println!(
                "{} · {} frames · {} with contacts · peak {:?} · {} crossed garment faces across frames",
                entry.name,
                hits.len(),
                hits.iter().filter(|v| **v > 0).count(),
                hits.iter().enumerate().max_by_key(|(_, n)| *n),
                hits.iter().sum::<usize>()
            );
            println!(
                "contact zones {zones:?}, largest sampled depth {:.2} mm at {at:.3}",
                1000. * worst
            );
            count += hits.len();
        }
        assert!(count > 0);
        Ok(())
    }

    #[test]
    #[ignore = "Requires a local profile and garment setup cases supplied through ASSDRIP_QA_CASES"]
    fn garment_setup_cases() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let root = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        std::fs::create_dir(&root)?;
        let models = PathBuf::from(var("ASSDRIP_QA_MODELS")?);
        let cases: Vec<(String, Option<pattern::Pattern>, Option<f64>, Placement)> =
            serde_json::from_str(&var("ASSDRIP_QA_CASES")?).unwrap();
        let mut errors = Vec::new();
        let anchors: std::collections::HashMap<String, String> =
            std::env::var("ASSDRIP_QA_ANCHORS")
                .ok()
                .map(|s| serde_json::from_str(&s).unwrap())
                .unwrap_or_default();
        for (index, (name, pattern, hem, placement)) in cases.into_iter().enumerate() {
            let time = std::time::Instant::now();
            let case = || -> Result<()> {
                let mut ws = Workspace::default();
                let path = root.join(index.to_string());
                std::fs::create_dir(&path)?;
                ws.apply(
                    Action::New {
                        hash: var("ASSDRIP_QA_HASH")?,
                        name: "Preview".into(),
                    },
                    &stop,
                    &task,
                )?;
                let add = |copy| Action::Add {
                    copy,
                    quality: None,
                    path: models.join(&name),
                };
                let mut raw = ws.apply(add(false), &stop, &task)?;
                if ws.wardrobe.pieces.is_empty() {
                    raw = ws.apply(add(true), &stop, &task)?;
                }
                if std::env::var("ASSDRIP_QA_SAVE").as_deref() == Ok(name.as_str()) {
                    ws.wardrobe.save(Some(&path.join("Source")), &stop)?;
                }
                if std::env::var("ASSDRIP_QA_SEPARATE").as_deref() == Ok(name.as_str()) {
                    let original = &ws.wardrobe.pieces[0];
                    let total = original.edit().draft.mesh.faces.len();
                    for positive in [false, true] {
                        let choice = openings::Selection::Side { axis: 2, positive };
                        let copy = openings::extract(original, &choice, &stop)?;
                        assert_eq!(
                            copy.edit.as_ref().unwrap().draft.mesh.faces.len() * 2,
                            total
                        );
                    }
                    raw = ws.apply(
                        Action::ExtractItem {
                            id: original.id.clone(),
                            revision: 0,
                            selection: openings::Selection::Side {
                                axis: 2,
                                positive: true,
                            },
                        },
                        &stop,
                        &task,
                    )?;
                    assert!(!ws.wardrobe.pieces[0].visible);
                }
                let piece = ws.wardrobe.pieces.last().unwrap();
                let id = piece.id.clone();
                let source = piece.edit().draft.clone();
                let profile = piece.scene.profile.clone().unwrap();
                println!(
                    "SOURCE {index} {name} {} faces ({:?})",
                    source.mesh.faces.len(),
                    time.elapsed()
                );
                let write = |file: &str, data: Vec<u8>| std::fs::write(path.join(file), data);
                write("raw.json", serde_json::to_vec(&raw).unwrap())?;
                write("raw.bin", payload(&ws.wardrobe, &id, None)?)?;
                write("body.bin", payload(&ws.wardrobe, "body", None)?)?;
                write("points.bin", encode_points(&source.mesh.positions))?;
                write(
                    "faces.idx",
                    source
                        .mesh
                        .faces
                        .iter()
                        .flat_map(|f| f.vertices.map(|i| i.0))
                        .flat_map(u32::to_le_bytes)
                        .collect(),
                )?;
                if pattern.is_none() && hem.is_none() {
                    return Ok(());
                }
                if let Some(cut) = pattern {
                    write(
                        "reg.bin",
                        encode_points(&cut.register(&profile, &source.mesh, &stop)?),
                    )?;
                }
                let action = if let Some(kind) =
                    anchors.get(&name).and_then(|s| s.strip_prefix('@'))
                {
                    Action::WearAccessory {
                        id: id.clone(),
                        revision: 0,
                        placement: Placement::default(),
                        duplicate: false,
                        accessory: accessory::Accessory {
                            mount: None,
                            kind: serde_json::from_value(json!(kind)).unwrap(),
                            turns: 0,
                            keep: false,
                            under_collar: false,
                        },
                    }
                } else if let Some(joint) = anchors.get(&name) {
                    Action::AttachRigid {
                        id: id.clone(),
                        revision: 0,
                        placement,
                        joint: joint.clone(),
                    }
                } else {
                    Action::Tailor {
                        auto_range: false,
                        placement_only: false,
                        id: id.clone(),
                        revision: 0,
                        placement,
                        dress: hem.is_some(),
                        hem,
                        distance: if pattern.is_some_and(|p| {
                            matches!(
                                p.cut,
                                pattern::Cut::Placed | pattern::Cut::Exact | pattern::Cut::Outfit
                            )
                        }) {
                            250.
                        } else {
                            150.
                        },
                        ease: Some(3.),
                        pattern,
                    }
                };
                let state = ws.apply(action, &stop, &task)?;
                let save_all = std::env::var_os("ASSDRIP_QA_SAVE_ALL").is_some();
                if save_all {
                    ws.wardrobe.save(Some(&path.join("Fitted")), &stop)?;
                }
                let actual = ws.wardrobe.get(&id)?.scene.garment().unwrap();
                write("fit.bin", encode_points(&actual.positions))?;
                write("fit.surf", payload(&ws.wardrobe, &id, None)?)?;
                write("fit.json", serde_json::to_vec(&state).unwrap())?;
                let active = state["pieces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["id"] == id)
                    .unwrap();
                assert_eq!(active["weighted"], true);
                assert_eq!(active["movement"], 0);
                assert_eq!(source.mesh.faces.len(), actual.faces.len());
                if anchors.get(&name).is_some_and(|s| !s.starts_with('@')) {
                    let matrix = placement.matrix(glam::DVec3::ZERO);
                    assert!(
                        source
                            .mesh
                            .positions
                            .iter()
                            .zip(&actual.positions)
                            .all(|(p, q)| matrix.transform_point3(*p) == *q)
                    );
                }
                let surface =
                    ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
                let crossed = surface
                    .crossed_faces(actual, &stop)
                    .map_err(author::failure)?;
                write(
                    "crossed.idx",
                    crossed.iter().flat_map(|f| f.0.to_le_bytes()).collect(),
                )?;
                let count = crossed.len();
                if let Some(kind) = anchors.get(&name).and_then(|s| s.strip_prefix('@'))
                    && matches!(kind, "gloves" | "left" | "right" | "pair")
                {
                    let mut request = accessory::caps::Request {
                        id: id.clone(),
                        revision: 0,
                        accessory: accessory::Accessory {
                            mount: None,
                            kind: serde_json::from_value(json!(kind)).unwrap(),
                            turns: 0,
                            keep: false,
                            under_collar: false,
                        },
                    };
                    let mask = request.mask(&profile, &source, &stop)?;
                    let expected = openings::count(&mask);
                    if expected > 0 {
                        let mut test = Workspace::default();
                        test.wardrobe.add(crate::scene::Scene::from_draft(
                            Path::new(&name),
                            Some(profile.clone()),
                            ad_import::from_inputs(&name, source.inputs.clone())?,
                        )?)?;
                        request.id = test.wardrobe.pieces[0].id.clone();
                        let result = test.apply(
                            Action::OpenAccessory {
                                request,
                                expected,
                                duplicate: false,
                            },
                            &stop,
                            &task,
                        )?;
                        let pieces = &test.wardrobe.pieces;
                        assert_eq!(pieces.len(), 2);
                        assert!(!pieces[0].visible && pieces[1].visible);
                        assert_eq!(pieces[0].edit().draft.mesh.positions, source.mesh.positions);
                        assert_eq!(result["pieces"][1]["weighted"], true);
                        assert_eq!(result["pieces"][1]["movement"], 0);
                        let opened = pieces[1].scene.garment().unwrap();
                        assert_eq!(opened.faces.len() + expected, source.mesh.faces.len());
                        let remaining = surface
                            .crossed_faces(opened, &stop)
                            .map_err(author::failure)?
                            .len();
                        println!("ACCESSORY {index} omit {expected} remaining {remaining}");
                        if kind == "gloves" {
                            let bones = opened
                                .skin
                                .influences
                                .iter()
                                .map(|influence| {
                                    profile.rig.0[influence.bone.0 as usize].name.as_str()
                                })
                                .collect::<std::collections::BTreeSet<_>>();
                            if name == "tactical_combat_gloves_3d_model.glb" {
                                for side in ["l", "r"] {
                                    for joint in [
                                        "index_metacarpal",
                                        "middle_02",
                                        "lowerarm_twist_01",
                                        "lowerarm_twist_02",
                                        "wrist_inner",
                                    ] {
                                        assert!(
                                            bones.contains(format!("{joint}_{side}").as_str()),
                                            "Gloves do not follow {joint}_{side}"
                                        );
                                    }
                                }
                            }
                            println!("Glove joints {bones:?}");
                        }
                        write("open.bin", encode_points(&opened.positions))?;
                        write(
                            "open.idx",
                            opened
                                .faces
                                .iter()
                                .flat_map(|f| f.vertices.map(|i| i.0))
                                .flat_map(u32::to_le_bytes)
                                .collect(),
                        )?;
                        test.wardrobe.attach_clip(ws.wardrobe.clip.clone());
                        if save_all
                            || std::env::var("ASSDRIP_QA_SAVE").as_deref() == Ok(name.as_str())
                        {
                            let path = test.wardrobe.save(Some(&path.join("Opened")), &stop)?;
                            let again = Wardrobe::open(&path)?;
                            assert_eq!(again.visible_layers().len(), 1);
                            assert_eq!(
                                again.pieces[1].scene.garment().unwrap().skin,
                                test.wardrobe.pieces[1].scene.garment().unwrap().skin
                            );
                        }
                    }
                }
                if let Some(pattern) = pattern
                    && !anchors.contains_key(&name)
                    && count > 0
                    && matches!(
                        pattern.cut,
                        pattern::Cut::Sleeves
                            | pattern::Cut::Placed
                            | pattern::Cut::Upper
                            | pattern::Cut::Outfit
                            | pattern::Cut::Legs
                    )
                {
                    let mask = openings::find(
                        &profile,
                        &source.mesh,
                        &actual.positions,
                        pattern.cut,
                        &stop,
                    )?
                    .mask;
                    let expected = openings::count(&mask);
                    if expected > 0 {
                        let mut original = Workspace::default();
                        original.wardrobe.add(crate::scene::Scene::from_draft(
                            std::path::Path::new(&name),
                            Some(profile.clone()),
                            ad_import::from_inputs(&name, source.inputs.clone())?,
                        )?)?;
                        original.wardrobe.attach_clip(ws.wardrobe.clip.clone());
                        let before = &original.wardrobe.pieces[0];
                        let cache = CachedFit {
                            solved: None,
                            basis: None,
                            placement,
                            source: Arc::downgrade(&before.edit().draft),
                            body: Arc::downgrade(&profile),
                            revision: 0,
                            hem: None,
                            pattern: Some(pattern),
                            gap: 0.003,
                            points: actual.positions.clone(),
                        };
                        if placement == Placement::default() {
                            original.registered = Some(cache);
                        } else {
                            original.fitted = Some(cache);
                        }
                        let request = openings::Request {
                            id: before.id.clone(),
                            revision: 0,
                            pattern,
                            placement,
                            ease: 3.,
                            auto_range: false,
                        };
                        let result = original.apply(
                            Action::OpenCopy {
                                request,
                                expected,
                                distance: if pattern.cut == pattern::Cut::Placed {
                                    250.
                                } else {
                                    150.
                                },
                            },
                            &stop,
                            &task,
                        )?;
                        let summary = &result["message"];
                        let pieces = &original.wardrobe.pieces;
                        assert_eq!(pieces.len(), 2);
                        assert!(!pieces[0].visible && pieces[1].visible);
                        assert_eq!(pieces[0].edit().draft.mesh.positions, source.mesh.positions);
                        assert_eq!(result["pieces"][1]["weighted"], true);
                        let copy = &pieces[1].scene;
                        let opened = copy.garment().unwrap();
                        let draft = &copy.edit.as_ref().unwrap().draft;
                        assert_eq!(opened.faces.len() + expected, source.mesh.faces.len());
                        let round_trip = ad_import::from_inputs(
                            &ws.wardrobe.pieces[0].edit().filename,
                            draft.inputs.clone(),
                        )?;
                        assert_eq!(round_trip.mesh.faces, draft.mesh.faces);
                        assert_eq!(round_trip.mesh.positions, draft.mesh.positions);
                        println!("OPEN {index} omit {expected} {summary}");
                        write("open.bin", encode_points(&opened.positions))?;
                        write(
                            "open.idx",
                            opened
                                .faces
                                .iter()
                                .flat_map(|f| f.vertices.map(|i| i.0))
                                .flat_map(u32::to_le_bytes)
                                .collect(),
                        )?;
                        if save_all
                            || std::env::var("ASSDRIP_QA_SAVE").as_deref() == Ok(name.as_str())
                        {
                            let path = original.wardrobe.save(Some(&path.join("Opened")), &stop)?;
                            let mut again = Wardrobe::open(&path)?;
                            let folder = path.parent().unwrap().join("VisibleFBX");
                            let report = again.export_scope(true, |view| {
                                fbx::write(view, &folder, &stop, &task.count)
                            })?;
                            assert_eq!(report["meshes"].as_array().unwrap().len(), 1);
                            assert_eq!(again.pieces.len(), 2);
                            assert_eq!(again.visible_layers().len(), 1);
                            assert!(!again.pieces[0].visible && again.pieces[1].visible);
                            assert_eq!(
                                again.pieces[1].scene.garment().unwrap().skin,
                                original.wardrobe.pieces[1].scene.garment().unwrap().skin
                            );
                        }
                    }
                }
                let mut gaps = actual
                    .positions
                    .iter()
                    .map(|&v| surface.nearest(v).distance * 1000.)
                    .collect::<Vec<_>>();
                gaps.sort_unstable_by(f64::total_cmp);
                println!(
                    "Median gap {:.2}, P90 {:.2}",
                    gaps[gaps.len() / 2],
                    gaps[gaps.len() * 9 / 10]
                );
                println!(
                    "FIT {index} {name} crossings {count} {:?} {}",
                    time.elapsed(),
                    state["message"]
                );
                Ok(())
            };
            if let Err(e) = case() {
                println!("FAILED {index} {name}: {}", e.detail);
                errors.push(name);
            }
        }
        assert!(errors.is_empty(), "{errors:?}");
        Ok(())
    }

    #[test]
    #[ignore = "Requires a local profile and six private outfit assets"]
    fn full_outfit() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let models = PathBuf::from(var("ASSDRIP_QA_MODELS")?);
        let output = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        std::fs::create_dir(&output)?;
        let mut ws = Workspace::default();
        ws.apply(
            Action::New {
                hash: var("ASSDRIP_QA_HASH")?,
                name: "Jelena · Suit".into(),
            },
            &stop,
            &task,
        )?;
        let profile = ws.wardrobe.profile.clone().unwrap();
        for b in &profile.rig.0 {
            if [
                "foot_l", "foot_r", "ball_l", "ball_r", "head", "neck_01", "spine_05", "spine_03",
                "hand_l", "hand_r",
            ]
            .contains(&b.name.as_str())
            {
                println!("{} {:?}", b.name, b.bind.w_axis.truncate());
            }
        }
        let dump = |label: &str, mesh: &ad_domain::Mesh| -> Result<()> {
            std::fs::write(
                output.join(format!("{label}.bin")),
                encode_points(&mesh.positions),
            )?;
            let indices = mesh
                .faces
                .iter()
                .flat_map(|f| f.vertices.map(|i| i.0))
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>();
            std::fs::write(output.join(format!("{label}.idx")), indices)?;
            Ok(())
        };
        dump("body", &profile.body)?;
        std::fs::write(
            output.join("body.surf"),
            stream::surface(&profile.body, &profile.body.positions, None)?,
        )?;
        std::fs::write(
            output.join("bones.json"),
            serde_json::to_vec(&profile.rig.0.iter().map(|b| &b.name).collect::<Vec<_>>()).unwrap(),
        )?;
        for entry in motion::list(&library::for_profile(&profile)?, &profile)? {
            if matches!(entry.name.as_str(), "Walk" | "Run" | "Body_ROM") {
                let clip = load_clip(&entry.path, &profile)?;
                std::fs::write(
                    output.join(format!("{}.palette", entry.name)),
                    stream::palette(&clip.samples, &profile.rig)?,
                )?;
            }
        }
        for name in [
            "03_Shirt",
            "04_Trousers",
            "05_Tie",
            "02_Jacket",
            "06_Fedora",
            "07_Oxford",
        ] {
            let time = std::time::Instant::now();
            let index = ws.wardrobe.pieces.len();
            let path = models.join(format!("{name}.glb"));
            ws.apply(
                Action::Add {
                    path,
                    copy: false,
                    quality: Some(if name == "05_Tie" {
                        ImportQuality::Original
                    } else {
                        ImportQuality::Copy { target: 150_000 }
                    }),
                },
                &stop,
                &task,
            )?;
            let piece = &ws.wardrobe.pieces[index];
            let id = piece.id.clone();
            let source = &piece.edit().draft.mesh;
            dump(name, source)?;
            println!(
                "{name} {} faces in {:?}",
                source.faces.len(),
                time.elapsed()
            );
            if !matches!(name, "03_Shirt" | "04_Trousers" | "02_Jacket") {
                let kind = match name {
                    "05_Tie" => accessory::Kind::Tie,
                    "06_Fedora" => accessory::Kind::Hat,
                    _ => accessory::Kind::Right,
                };
                let duplicate = kind == accessory::Kind::Right;
                let spec = accessory::Accessory {
                    mount: None,
                    kind,
                    keep: false,
                    under_collar: true,
                    turns: 0,
                };
                let state = ws.apply(
                    Action::WearAccessory {
                        id,
                        revision: 0,
                        accessory: spec,
                        placement: Placement::default(),
                        duplicate,
                    },
                    &stop,
                    &task,
                )?;
                for j in index..ws.wardrobe.pieces.len() {
                    let actual = ws.wardrobe.pieces[j].scene.garment().unwrap();
                    assert_eq!(state["pieces"][j]["weighted"], true);
                    assert_eq!(state["pieces"][j]["movement"], 0);
                    let surface = ad_geometry::Surface::build(&profile.body, &stop).unwrap();
                    println!(
                        "{} {} crossing faces",
                        ws.wardrobe.pieces[j].name,
                        surface.crossed_faces(actual, &stop).unwrap().len()
                    );
                    assert!(
                        surface.crossed_faces(actual, &stop).unwrap().is_empty(),
                        "{name}"
                    );
                    dump(&format!("{name}-fit{}", j - index), actual)?;
                }
                continue;
            }
            let legs = name == "04_Trousers";
            let cut = pattern::Pattern {
                cut: if legs {
                    pattern::Cut::Legs
                } else {
                    pattern::Cut::Sleeves
                },
                low: if legs { 0.052 } else { 0.465 },
                high: if legs { 0.57 } else { 0.852 },
                cuff: 0.58,
                match_rise: true,
                straighten: 0.,
                pose: None,
                skip_correction: false,
                sleeve_weights: false,
                turns: 0,
            };
            let raw = cut.register(&profile, source, &stop)?;
            std::fs::write(output.join(format!("{name}-reg.bin")), encode_points(&raw))?;
            let state = ws.apply(
                Action::Tailor {
                    auto_range: false,
                    placement_only: false,
                    id,
                    revision: 0,
                    placement: Placement::default(),
                    dress: false,
                    hem: None,
                    distance: 85.,
                    ease: Some(3.),
                    pattern: Some(cut),
                },
                &stop,
                &task,
            )?;
            println!("{name} {:?} {}", time.elapsed(), state["message"]);
            assert_eq!(state["pieces"][index]["weighted"], true);
            dump(
                &format!("{name}-fit"),
                ws.wardrobe.pieces[index].scene.garment().unwrap(),
            )?;
        }
        let w = &mut ws.wardrobe;
        let order = w
            .visible_layers()
            .into_iter()
            .filter(|&i| w.pieces[i].edit().history.current.solved.is_some())
            .collect::<Vec<_>>();
        let pair = layering::outfit(w, &[0, 3], &stop)?;
        dump("02_Jacket-shirt", &pair[1])?;
        let meshes = layering::outfit(w, &order, &stop)?;
        // Regression fixture only. Inspect physical surfaces before any
        // masking. Keep jacket-on-shirt separate from the complete stack.
        let check_coat = |coat: &ad_domain::Mesh, inside: &[Arc<ad_domain::Mesh>]| -> Result<()> {
            let skin = ad_geometry::Surface::build(&profile.body, &stop).unwrap();
            assert!(skin.crossed_faces(coat, &stop).unwrap().is_empty());
            for lower in inside {
                let surface = ad_geometry::Surface::build(lower, &stop).unwrap();
                let count = surface.crossed_faces(coat, &stop).unwrap().len();
                println!(
                    "Jacket intersections with {} faces below: {count}",
                    lower.faces.len()
                );
                assert_eq!(count, 0);
            }
            let mut gaps = coat
                .positions
                .iter()
                .filter(|p| p.x.abs() < 0.125 && p.y > 1.14 && p.y < 1.34)
                .map(|p| skin.nearest(*p).distance)
                .collect::<Vec<_>>();
            gaps.sort_unstable_by(f64::total_cmp);
            let median = gaps[gaps.len() / 2];
            let p90 = gaps[gaps.len() * 9 / 10];
            println!("Chest clearance median {median:.4} m, p90 {p90:.4} m");
            assert!(median < 0.036 && p90 < 0.054);
            Ok(())
        };
        check_coat(&pair[1], &pair[..1])?;
        let jacket = order.iter().position(|&i| i == 3).unwrap();
        check_coat(&meshes[jacket], &meshes[..jacket])?;
        if std::env::var_os("ASSDRIP_QA_COMPRESS").is_some() {
            let saved = w.pieces[3].edit().history.current.layering;
            for strength in [50, 100] {
                let piece = &mut w.pieces[3];
                let layout = &mut piece.scene.edit.as_mut().unwrap().history.current;
                layout.layering.tuck_in = true;
                layout.layering.tuck_strength = strength;
                let compact = layering::outfit(w, &order, &stop)?;
                for (mesh, &id) in compact.iter().zip(&order) {
                    dump(&format!("{}-snug{strength}", w.pieces[id].name), mesh)?;
                }
                println!("Tuck strength {strength}%");
                check_coat(&compact[jacket], &compact[..jacket])?;
            }
            w.pieces[3]
                .scene
                .edit
                .as_mut()
                .unwrap()
                .history
                .current
                .layering = saved;
        }
        for (mesh, i) in meshes.iter().zip(order) {
            let label = &w.pieces[i].name;
            dump(&format!("{label}-stack"), mesh)?;
            assert!(
                w.pieces[i]
                    .edit()
                    .history
                    .current
                    .movement
                    .iter()
                    .all(|&x| x == 0)
            );
            if matches!(label.as_str(), "02_Jacket" | "04_Trousers" | "03_Shirt") {
                std::fs::write(
                    output.join(format!("{label}.surf")),
                    stream::surface(mesh, &mesh.positions, None)?,
                )?;
            }
            if label == "02_Jacket" {
                let longest = mesh
                    .faces
                    .iter()
                    .map(|f| f.vertices.map(|v| mesh.positions[v.0 as usize]))
                    .flat_map(|[a, b, c]| [a.distance(b), b.distance(c), c.distance(a)])
                    .fold(0., f64::max);
                println!("longest jacket edge {longest:.4} m");
                assert!(longest < 0.1);
            }
        }
        // The group starts after fitting. Undo may not cross that
        // boundary and discard must restore the prior outer redo stack.
        let id = w.pieces[3].id.clone();
        let mut run = |a| ws.apply(a, &stop, &task);
        let start = run(Action::BeginBrush { id: id.clone() })?;
        assert_eq!(start["pieces"][3]["canUndo"], false);
        assert!(run(Action::Remove { id: id.clone() }).is_err());
        let mark = run(Action::Fabric {
            id: id.clone(),
            automatic: true,
        })?;
        assert!(mark["pieces"][3]["movement"].as_u64().unwrap() > 0);
        let undo = run(Action::History {
            id: id.clone(),
            redo: false,
        })?;
        assert_eq!(undo["pieces"][3]["movement"], 0);
        assert_eq!(undo["pieces"][3]["canUndo"], false);
        run(Action::History {
            id: id.clone(),
            redo: true,
        })?;
        let done = run(Action::EndBrush {
            id: id.clone(),
            discard: false,
        })?;
        assert_eq!(done["pieces"][3]["movement"], mark["pieces"][3]["movement"]);
        run(Action::History {
            id: id.clone(),
            redo: false,
        })?;
        run(Action::BeginBrush { id: id.clone() })?;
        run(Action::Fabric {
            id: id.clone(),
            automatic: true,
        })?;
        let discard = run(Action::EndBrush {
            id: id.clone(),
            discard: true,
        })?;
        assert_eq!(discard["pieces"][3]["movement"], 0);
        assert_eq!(discard["pieces"][3]["canRedo"], true);
        assert_eq!(discard["pieces"][3]["weighted"], true);
        let w = &mut ws.wardrobe;
        w.save_outfit("Suit")?;
        let file = w.save(Some(&output.join("Suit")), &stop)?;
        let reopened = Wardrobe::open(&file)?;
        assert_eq!(reopened.visible_layers().len(), 7);
        for (old, new) in w.pieces.iter().zip(&reopened.pieces) {
            assert_eq!(old.edit().topology, new.edit().topology);
            assert_eq!(
                old.edit().history.current.layering,
                new.edit().history.current.layering
            );
            assert_eq!(
                old.scene.garment().unwrap().skin,
                new.scene.garment().unwrap().skin
            );
        }
        let export = fbx::write(&reopened, &output.join("FBX"), &stop, &task.count)?;
        assert_eq!(export["meshes"].as_array().unwrap().len(), 7);
        Ok(())
    }

    #[test]
    #[ignore = "Requires dense GLB and private profile"]
    fn original_trousers() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let path = PathBuf::from(var("ASSDRIP_QA_GARMENT")?);
        let output = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        assert!(!output.exists());
        let hash = ad_interchange::sha256(&std::fs::read(&path)?);
        let mut ws = Workspace::default();
        ws.apply(
            Action::New {
                hash: var("ASSDRIP_QA_HASH")?,
                name: "Full detail".into(),
            },
            &stop,
            &task,
        )?;
        let add = |quality| Action::Add {
            path: path.clone(),
            copy: false,
            quality,
        };
        let offer = ws.apply(add(None), &stop, &task)?;
        assert_eq!(offer["result"]["original"], true);
        assert_eq!(offer["pieces"], json!([]));
        let raw = ws.apply(add(Some(ImportQuality::Original)), &stop, &task)?;
        let piece = &ws.wardrobe.pieces[0];
        let count = raw["pieces"][0]["faces"].as_u64().unwrap() as usize;
        assert!(count > 250_000);
        let points = piece.edit().draft.mesh.positions.len();
        let topology = piece.edit().draft.topology_hash();
        println!("Original has {count} triangles and {points} positions");
        let start = std::time::Instant::now();
        let result = ws.apply(
            Action::Tailor {
                auto_range: false,
                placement_only: false,
                id: piece.id.clone(),
                revision: 0,
                placement: Placement::default(),
                dress: false,
                hem: None,
                distance: 85.,
                ease: Some(3.),
                pattern: Some(pattern::Pattern {
                    cut: pattern::Cut::Legs,
                    low: 0.052,
                    high: 0.57,
                    cuff: 0.58,
                    match_rise: true,
                    straighten: 0.,
                    pose: None,
                    skip_correction: false,
                    sleeve_weights: false,
                    turns: 0,
                }),
            },
            &stop,
            &task,
        )?;
        println!("Fit {:?} {}", start.elapsed(), result["message"]);
        assert_eq!(result["pieces"][0]["weighted"], true);
        let item = &ws.wardrobe.pieces[0];
        assert_eq!(
            item.scene.garment().unwrap().faces,
            item.edit().draft.mesh.faces
        );
        let saved = ws.wardrobe.save(Some(&output), &stop)?;
        drop(ws);
        let restored = Wardrobe::open(&saved)?;
        let piece = &restored.pieces[0];
        let actual = piece.scene.garment().unwrap();
        ad_interchange::validate_mesh(actual)?;
        assert_eq!(actual.faces.len(), count);
        assert_eq!(actual.positions.len(), points);
        assert_eq!(piece.edit().draft.topology_hash(), topology);
        assert!(
            piece
                .edit()
                .draft
                .inputs
                .values()
                .any(|b| ad_interchange::sha256(b) == hash)
        );
        let folder = output.join("FBX");
        let result = fbx::write(&restored, &folder, &stop, &task.count)?;
        println!("Export {result}");
        assert_eq!(hash, ad_interchange::sha256(&std::fs::read(&path)?));
        Ok(())
    }

    #[test]
    #[ignore = "Requires dense static trousers and a local Full Body profile"]
    fn dense_trousers_working_copy() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let path = PathBuf::from(var("ASSDRIP_QA_GARMENT")?);
        let output = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        let source = ad_interchange::sha256(&std::fs::read(&path)?);
        let mut ws = Workspace::default();
        let mut run = |action| ws.apply(action, &stop, &task);
        run(Action::New {
            hash: var("ASSDRIP_QA_HASH")?,
            name: "Denim".into(),
        })?;
        let offered = run(Action::Add {
            path: path.clone(),
            copy: false,
            quality: None,
        })?;
        assert!(offered["result"]["offer"].is_string());
        assert_eq!(offered["pieces"], json!([]));
        let raw = run(Action::Add {
            path: path.clone(),
            copy: true,
            quality: None,
        })?;
        let layer = &raw["pieces"][0];
        let id = layer["id"].as_str().unwrap().to_owned();
        assert!(layer["faces"].as_u64().unwrap() <= 250_000);
        assert!(
            layer["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w.as_str().unwrap().starts_with("Working copy."))
        );
        println!("{} triangles after explicit import", layer["faces"]);
        let start = std::time::Instant::now();
        let fitted = run(Action::Tailor {
            auto_range: false,
            placement_only: false,
            id: id.clone(),
            revision: 0,
            placement: Placement::default(),
            dress: false,
            hem: None,
            distance: 85.,
            ease: Some(3.),
            pattern: Some(pattern::Pattern {
                cut: pattern::Cut::Legs,
                low: 0.052,
                high: 0.57,
                cuff: 0.58,
                match_rise: true,
                straighten: 0.,
                pose: None,
                skip_correction: false,
                sleeve_weights: false,
                turns: 0,
            }),
        })?;
        println!("{} · {:?}", fitted["message"], start.elapsed());
        assert_eq!(fitted["pieces"][0]["weighted"], true);
        let saved = ws.wardrobe.save(Some(&output), &stop)?;
        let restored = Wardrobe::open(&saved)?;
        let expected = ws.wardrobe.get(&id)?.scene.garment().unwrap();
        let actual = restored.pieces[0].scene.garment().unwrap();
        ad_interchange::validate_mesh(actual)?;
        assert_eq!(actual.positions, expected.positions);
        assert_eq!(actual.faces, expected.faces);
        assert_eq!(actual.skin.offsets, expected.skin.offsets);
        assert_eq!(
            restored.pieces[0].edit().draft.textures,
            ws.wardrobe.get(&id)?.edit().draft.textures
        );
        assert_eq!(source, ad_interchange::sha256(&std::fs::read(&path)?));
        let skin = ad_geometry::Surface::build(&restored.profile.as_ref().unwrap().body, &stop)
            .map_err(author::failure)?;
        let crossings = skin.crossed_faces(actual, &stop).map_err(author::failure)?;
        println!("{} crossing faces after reload", crossings.len());
        Ok(())
    }

    #[test]
    #[ignore = "Requires local wardrobe samples and the reference library"]
    fn pattern_workflow() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let models = PathBuf::from(var("ASSDRIP_QA_MODELS")?);
        let output = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        let hash = var("ASSDRIP_QA_HASH")?;
        for (name, cut, low, high) in [
            ("jacket", pattern::Cut::Sleeves, 0.465, 0.852),
            ("long_hoodie", pattern::Cut::Sleeves, 0.465, 0.852),
            ("oversized_sweater", pattern::Cut::Sleeves, 0.465, 0.852),
            ("revice_camo_jeans", pattern::Cut::Legs, 0.052, 0.57),
        ] {
            let mut workspace = Workspace::default();
            let path = output.join(name);
            std::fs::create_dir_all(&path)?;
            workspace.apply(
                Action::New {
                    hash: hash.clone(),
                    name: name.into(),
                },
                &stop,
                &task,
            )?;
            let raw = workspace.apply(
                Action::Add {
                    copy: false,
                    quality: None,
                    path: models.join(format!("{name}.glb")),
                },
                &stop,
                &task,
            )?;
            let piece = &workspace.wardrobe.pieces[0];
            let id = piece.id.clone();
            let pattern = pattern::Pattern {
                cut,
                low,
                high,
                cuff: 0.58,
                match_rise: true,
                straighten: 0.,
                pose: None,
                skip_correction: false,
                sleeve_weights: false,
                turns: 0,
            };
            let source = piece.edit().draft.clone();
            let profile = piece.scene.profile.clone().unwrap();
            let original = source.mesh.positions.clone();
            let preview =
                pattern.preview(&profile, &source.mesh, 0.003, &Placement::default(), &stop)?;
            std::fs::write(path.join("raw.json"), serde_json::to_vec(&raw).unwrap())?;
            std::fs::write(
                path.join("raw.bin"),
                payload(&workspace.wardrobe, &id, None)?,
            )?;
            std::fs::write(path.join("draft.bin"), encode_points(&preview))?;
            std::fs::write(
                path.join("body.bin"),
                payload(&workspace.wardrobe, "body", None)?,
            )?;
            for i in 0..source.textures.len() {
                std::fs::write(
                    path.join(format!("cloth-{i}.bin")),
                    payload(&workspace.wardrobe, &id, Some(i))?,
                )?;
            }
            let cache = CachedFit {
                solved: None,
                basis: None,
                placement: Placement::default(),
                revision: 0,
                body: Arc::downgrade(&profile),
                source: Arc::downgrade(&source),
                points: preview.clone(),
                pattern: Some(pattern),
                hem: None,
                gap: 0.003,
            };
            assert!(cache.matches(piece, None, Some(pattern), 0.003, &Placement::default()));
            assert!(!cache.matches(
                piece,
                None,
                Some(pattern::Pattern {
                    turns: 1,
                    ..pattern
                }),
                0.003,
                &Placement::default()
            ));
            assert!(!cache.matches(piece, None, Some(pattern), 0.016, &Placement::default()));
            assert!(!cache.matches(
                piece,
                None,
                Some(pattern::Pattern {
                    cuff: 0.66,
                    ..pattern
                }),
                0.003,
                &Placement::default()
            ));
            assert!(!cache.matches(
                piece,
                None,
                Some(pattern),
                0.003,
                &Placement {
                    scale: 1.04,
                    ..Default::default()
                }
            ));
            let scaled = Placement {
                factors: [0.9, 1., 0.9],
                ..Default::default()
            };
            let mut narrower = source.mesh.clone();
            narrower.positions = preview.clone();
            contour::reposition(
                &profile,
                &source.mesh,
                &mut narrower.positions,
                &scaled,
                &stop,
            )?;
            let skin =
                ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
            assert!(
                skin.crossed_faces(&narrower, &stop)
                    .map_err(author::failure)?
                    .is_empty(),
                "{name} scaled"
            );
            assert!(
                narrower
                    .positions
                    .iter()
                    .zip(&preview)
                    .any(|(a, b)| a.distance(*b) > 0.001)
            );
            workspace.registered = Some(cache);
            let start = std::time::Instant::now();
            let state = workspace.apply(
                Action::Tailor {
                    auto_range: false,
                    placement_only: false,
                    id: id.clone(),
                    revision: 0,
                    placement: Placement::default(),
                    dress: false,
                    hem: None,
                    distance: 85.,
                    ease: Some(3.),
                    pattern: Some(pattern),
                },
                &stop,
                &task,
            )?;
            println!(
                "{name} {} · accepted in {:?}",
                state["message"],
                start.elapsed()
            );
            assert!(workspace.registered.is_none());
            assert!(workspace.fitted.is_none());
            let w = &workspace.wardrobe;
            let m = w.pieces[0].scene.garment().unwrap();
            assert_eq!(m.positions, preview);
            assert_eq!(m.faces, source.mesh.faces);
            assert_eq!(original, source.mesh.positions);
            assert_eq!(m.skin.bones, profile.body.skin.bones);
            ad_interchange::validate_mesh(m)?;
            std::fs::write(
                path.join("fitted.json"),
                serde_json::to_vec(&state).unwrap(),
            )?;
            std::fs::write(path.join("fitted.bin"), payload(w, &id, None)?)?;
            let mut scanner = ad_geometry::contact::Scanner::new(&profile.body, m, 0.003, &stop)
                .map_err(author::failure)?;
            let report = scanner
                .measure(profile.body.positions.clone(), m.positions.clone(), &stop)
                .map_err(author::failure)?;
            assert_eq!(report.crossings, 0, "{name}");
            let surface =
                ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
            let mut gaps = m
                .positions
                .iter()
                .map(|&p| surface.nearest(p).distance)
                .collect::<Vec<_>>();
            gaps.sort_unstable_by(f64::total_cmp);
            println!(
                "{name} median {:.2} mm, p90 {:.2} mm",
                1000. * gaps[gaps.len() / 2],
                1000. * gaps[gaps.len() * 9 / 10]
            );
            if matches!(name, "long_hoodie" | "oversized_sweater") {
                assert!(gaps[gaps.len() / 2] < 0.013 && gaps[gaps.len() * 9 / 10] < 0.021);
                let peak = m
                    .faces
                    .iter()
                    .map(|f| {
                        let [a, b, c] = f.vertices.map(|i| m.positions[i.0 as usize]);
                        a.distance(b).max(b.distance(c)).max(c.distance(a))
                    })
                    .fold(0., f64::max);
                println!("{name} longest edge {:.2} mm", 1000. * peak);
                assert!(peak < 0.08);
                for sign in [-1., 1.] {
                    assert!(
                        m.positions
                            .iter()
                            .any(|v| sign * v.x > 0.4 && v.y < 1.035 && v.z > 0.095)
                    );
                }
            } else {
                assert!(gaps[gaps.len() / 2] < 0.012 && gaps[gaps.len() * 9 / 10] < 0.020);
            }
            if let Some(clip) = &w.clip {
                for frame in [0, 20, 40, 60, 91] {
                    if let Some(pose) = clip.samples.frame(frame) {
                        let r = scanner
                            .sample(&profile.rig, pose, &stop)
                            .map_err(author::failure)?;
                        println!(
                            "{name} walk {frame} · {} crossings · {:.2} mm depth",
                            r.crossings, r.depth_mm
                        );
                        if cut == pattern::Cut::Sleeves {
                            assert!(r.depth_mm < 9., "{name} frame {frame}");
                        } else if cut == pattern::Cut::Legs {
                            // Count both sides of the actual bend. Centred
                            // face samples alone can miss the shin crossing.
                            assert!(
                                scanner.crossing_faces().iter().all(|face| {
                                    m.faces[face.0 as usize]
                                        .vertices
                                        .iter()
                                        .all(|v| m.positions[v.0 as usize].y > 0.70)
                                }),
                                "Knee crossing in {name}, frame {frame}"
                            );
                        }
                    }
                }
            }
            let undo = workspace.apply(Action::History { id, redo: false }, &stop, &task)?;
            assert_eq!(undo["pieces"][0]["fit"], false);
        }
        Ok(())
    }

    #[test]
    #[ignore = "Requires a local profile with motion and four textured garments"]
    fn outfit_workflow() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let var = |name| std::env::var(name).map_err(invalid);
        let models = PathBuf::from(var("ASSDRIP_QA_MODELS")?);
        let output = PathBuf::from(var("ASSDRIP_QA_OUTPUT")?);
        let mut ws = Workspace::default();
        let mut run = |a| ws.apply(a, &stop, &task);
        run(Action::New {
            hash: var("ASSDRIP_QA_HASH")?,
            name: "Jelena".into(),
        })?;
        let looks = [
            ("revice_camo_jeans", "Camo jeans"),
            ("jacket", "Jacket"),
            ("long_hoodie", "Long hoodie"),
            ("oversized_sweater", "Oversized sweater"),
        ];
        for (index, (file, label)) in looks.into_iter().enumerate() {
            let state = run(Action::Add {
                copy: false,
                quality: None,
                path: models.join(format!("{file}.glb")),
            })?;
            let id = state["pieces"][index]["id"].as_str().unwrap().to_string();
            run(Action::Rename {
                id: id.clone(),
                name: label.into(),
            })?;
            let (cut, low, high) = if index == 0 {
                (pattern::Cut::Legs, 0.052, 0.57)
            } else {
                (pattern::Cut::Sleeves, 0.465, 0.852)
            };
            let state = run(Action::Tailor {
                auto_range: false,
                placement_only: false,
                id: id.clone(),
                revision: 0,
                placement: Placement::default(),
                dress: false,
                hem: None,
                distance: 85.,
                ease: Some(3.),
                pattern: Some(pattern::Pattern {
                    cut,
                    low,
                    high,
                    cuff: 0.58,
                    match_rise: true,
                    straighten: 0.,
                    pose: None,
                    skip_correction: false,
                    sleeve_weights: false,
                    turns: 0,
                }),
            })?;
            println!("{file} {}", state["message"]);
            assert_eq!(state["pieces"][index]["weighted"], true);
            if index != 0 {
                run(Action::SaveOutfit { name: label.into() })?;
                run(Action::Show { id, visible: false })?;
            }
        }
        let worn = run(Action::Wear {
            name: looks[1].1.into(),
        })?;
        let saved = run(Action::Save {
            folder: Some(output),
        })?;
        let mut w = Wardrobe::open(Path::new(saved["saved"].as_str().unwrap()))?;
        assert_eq!(w.visible_layers(), [0, 1]);
        assert_eq!(w.outfits.len(), 3);
        assert!(w.clip.is_some());
        assert_eq!(saved["clip"], worn["clip"]);
        for (i, (_, name)) in looks.into_iter().enumerate().skip(1) {
            w.wear(name)?;
            let layers = w.visible_layers();
            assert_eq!(layers, [0, i]);
            for order in [[0, i], [i, 0]] {
                let meshes = layering::outfit(&w, &order, &stop)?;
                assert_eq!(meshes.len(), 2);
                assert_eq!(
                    meshes[0].positions,
                    w.pieces[order[0]].scene.garment().unwrap().positions
                );
                for m in &meshes {
                    ad_interchange::validate_mesh(m)?;
                }
                for surface in [&*meshes[0], &w.profile.as_ref().unwrap().body] {
                    let mut scanner =
                        ad_geometry::contact::Scanner::new(surface, &meshes[1], 0.003, &stop)
                            .map_err(author::failure)?;
                    let report = scanner
                        .measure(
                            surface.positions.clone(),
                            meshes[1].positions.clone(),
                            &stop,
                        )
                        .map_err(author::failure)?;
                    assert_eq!(report.crossings, 0, "{name} · {order:?}");
                }
                println!("{name} · {order:?} clear of jeans and body");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "Requires a fitted dress with a chest-bound pendant and an authored hem"]
    fn rebind_saved_pendant() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        ws.apply(Action::Open { path }, &stop, &task)?;
        let p = &ws.wardrobe.pieces[0];
        let id = p.id.clone();
        let old = p.scene.garment().unwrap().clone();
        let mask = payload(&ws.wardrobe, &format!("movement:{id}"), None)?;
        assert!(mask.contains(&255));
        let update = || Action::Neckline {
            ease: None,
            id: id.clone(),
            offset: 0.,
        };
        let result = ws.apply(update(), &stop, &task)?;
        println!("{}", result["message"]);
        let next = ws.wardrobe.pieces[0].scene.garment().unwrap();
        assert_eq!(old.positions, next.positions);
        assert_ne!(old.skin, next.skin);
        for (i, &point) in old.positions.iter().enumerate() {
            if mask[i] > 0 || point.y < 1.3 || point.x.abs() > 0.1 {
                let v = ad_domain::VertexId(i as u32);
                assert_eq!(old.skin.at(v), next.skin.at(v));
            }
        }
        assert_eq!(
            payload(&ws.wardrobe, &format!("movement:{id}"), None)?,
            mask
        );
        assert!(ws.apply(update(), &stop, &task).is_err());
        ws.apply(Action::History { id, redo: false }, &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &old);
        Ok(())
    }

    #[test]
    #[ignore = "Requires a saved fitted garment and private profile"]
    fn adjust_saved_fit() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let output = PathBuf::from(std::env::var("ASSDRIP_QA_OUTPUT").map_err(invalid)?);
        assert!(!output.exists());
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        ws.apply(Action::Open { path }, &stop, &task)?;
        let p = &ws.wardrobe.pieces[0];
        let id = p.id.clone();
        let old = p.scene.garment().unwrap().clone();
        let layout = p.edit().history.current.clone();
        let rev = p.edit().history.revision.0;
        let mask = payload(&ws.wardrobe, &format!("movement:{id}"), None)?;
        let shift = std::env::var("ASSDRIP_QA_DELTA_MM")
            .map(|s| serde_json::from_str::<[f64; 3]>(&s).map_err(invalid))
            .unwrap_or(Ok([0., 4., 0.]))?;
        let adjust = |revision, y| Action::AdjustFit {
            ease: None,
            protect: true,
            id: id.clone(),
            revision,
            placement: Placement {
                translation_mm: [0., y, 0.],
                ..Default::default()
            },
        };
        let history = |redo| Action::History {
            id: id.clone(),
            redo,
        };
        assert!(ws.apply(adjust(rev + 1, 4.), &stop, &task).is_err());
        assert!(ws.apply(adjust(rev, 0.), &stop, &task).is_err());
        assert!(ws.apply(adjust(rev, f64::NAN), &stop, &task).is_err());
        assert!(
            ws.apply(adjust(rev, 4.), &AtomicBool::new(true), &task)
                .is_err()
        );
        let current = &mut ws.wardrobe.pieces[0]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current;
        current.frozen.insert(0);
        assert!(ws.apply(adjust(rev, 4.), &stop, &task).is_err());
        ws.wardrobe.pieces[0]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .frozen
            .remove(&0);
        assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &old);
        let result = ws.apply(
            Action::AdjustFit {
                ease: None,
                protect: true,
                id: id.clone(),
                revision: rev,
                placement: Placement {
                    translation_mm: shift,
                    ..Default::default()
                },
            },
            &stop,
            &task,
        )?;
        println!("{}", result["message"]);
        let next = ws.wardrobe.pieces[0].scene.garment().unwrap().clone();
        assert_ne!(old.positions, next.positions);
        assert_eq!(old.skin, next.skin);
        assert_eq!(old.faces, next.faces);
        let updated = &ws.wardrobe.pieces[0].edit().history.current;
        assert_eq!(updated.body_mask, layout.body_mask);
        assert_eq!(updated.movement, layout.movement);
        assert_eq!(updated.weight_locks, layout.weight_locks);
        assert_eq!(updated.placement, layout.placement);
        assert!(ws.apply(adjust(rev, 4.), &stop, &task).is_err());
        ws.apply(history(false), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &old);
        ws.apply(history(true), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &next);
        let saved = ws.apply(
            Action::Save {
                folder: Some(output),
            },
            &stop,
            &task,
        )?;
        let w = Wardrobe::open(Path::new(saved["saved"].as_str().unwrap()))?;
        assert_eq!(w.pieces[0].scene.garment().unwrap(), &next);
        assert_eq!(
            mask,
            payload(&w, &format!("movement:{}", w.pieces[0].id), None)?
        );
        println!(
            "{} vertices, {} movable",
            next.positions.len(),
            mask.iter().filter(|&&m| m != 0).count()
        );
        Ok(())
    }

    #[test]
    #[ignore = "Requires a local saved dress with a skirt mask and an older neckline"]
    fn refit_saved_neckline() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let output = PathBuf::from(std::env::var("ASSDRIP_QA_OUTPUT").map_err(invalid)?);
        assert!(!output.exists());
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        ws.apply(Action::Open { path }, &stop, &task)?;
        let p = &ws.wardrobe.pieces[0];
        let id = p.id.clone();
        let old = p.scene.garment().unwrap().clone();
        let mask = payload(&ws.wardrobe, &format!("movement:{id}"), None)?;
        assert!(mask.contains(&255));
        let refit = |offset| Action::Neckline {
            ease: None,
            id: id.clone(),
            offset,
        };
        if let Ok(ease) = std::env::var("ASSDRIP_QA_NECK_GAP") {
            let ease: f64 = ease.parse().map_err(|_| invalid("Invalid gap"))?;
            let gap = ws.wardrobe.pieces[0].edit().history.current.gap_mm;
            let update = |offset| Action::Neckline {
                id: id.clone(),
                ease: Some(ease),
                offset,
            };
            assert!(ws.apply(update(13.), &stop, &task).is_err());
            assert_eq!(ws.wardrobe.pieces[0].edit().history.current.gap_mm, gap);
            assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &old);
            let result = ws.apply(update(1.), &stop, &task)?;
            println!("{}", result["message"]);
            assert_eq!(ws.wardrobe.pieces[0].edit().history.current.gap_mm, ease);
            assert_eq!(
                mask,
                payload(&ws.wardrobe, &format!("movement:{id}"), None)?
            );
            ws.apply(
                Action::History {
                    id: id.clone(),
                    redo: false,
                },
                &stop,
                &task,
            )?;
            assert_eq!(ws.wardrobe.pieces[0].edit().history.current.gap_mm, gap);
            assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &old);
        }
        assert!(ws.apply(refit(13.), &stop, &task).is_err());
        let result = ws.apply(refit(0.), &stop, &task)?;
        println!("{}", result["message"]);
        let next = ws.wardrobe.pieces[0].scene.garment().unwrap().clone();
        assert_ne!(old.positions, next.positions);
        assert_eq!(old.faces, next.faces);
        for (i, &w) in mask.iter().enumerate() {
            if w > 0 || old.positions[i].y < 1.20 {
                assert_eq!(old.positions[i], next.positions[i]);
                let v = ad_domain::VertexId(i as u32);
                assert_eq!(old.skin.at(v), next.skin.at(v));
            }
        }
        let history = |redo| Action::History {
            id: id.clone(),
            redo,
        };
        ws.apply(history(false), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &old);
        ws.apply(history(true), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment().unwrap(), &next);
        assert!(ws.apply(refit(0.), &stop, &task).is_err());
        let saved = ws.apply(
            Action::Save {
                folder: Some(output),
            },
            &stop,
            &task,
        )?;
        let w = Wardrobe::open(Path::new(saved["saved"].as_str().unwrap()))?;
        assert_eq!(w.pieces[0].scene.garment().unwrap(), &next);
        assert_eq!(
            mask,
            payload(&w, &format!("movement:{}", w.pieces[0].id), None)?
        );
        Ok(())
    }

    #[test]
    #[ignore = "Requires a local library profile and a textured garment"]
    fn draft_workflow() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        let hash = std::env::var("ASSDRIP_QA_HASH").map_err(invalid)?;
        ws.apply(
            Action::New {
                hash,
                name: "Interaction".into(),
            },
            &stop,
            &task,
        )?;
        let state = ws.apply(
            Action::Add {
                copy: false,
                quality: None,
                path: std::env::var("ASSDRIP_QA_GARMENT").map_err(invalid)?.into(),
            },
            &stop,
            &task,
        )?;
        let output = PathBuf::from(std::env::var("ASSDRIP_QA_OUTPUT").map_err(invalid)?);
        std::fs::create_dir_all(&output)?;
        let p = &ws.wardrobe.pieces[0];
        let id = p.id.clone();
        let profile = p.scene.profile.as_deref().unwrap();
        let draft = &p.edit().draft.mesh;
        let points = dress::preview(profile, draft, 0.003, 0.226, &Placement::default(), &stop)?;
        // A small nearest-skin distance alone can mean that the collar has
        // attached to the chin. Measure its front edge against the neck too.
        let surface = ad_geometry::Surface::build(&profile.body, &stop).map_err(author::failure)?;
        let bottom = profile
            .body
            .positions
            .iter()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        let h = profile
            .body
            .positions
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max)
            - bottom;
        // Check the close contour separately from the free-standing frill,
        // whose tips must intentionally extend beyond the neck.
        let contour = dress::check_dress_contour(profile, draft, &points, &stop)?;
        for (lo, hi) in [(0.85, 0.89), (0.78, 0.85), (0.68, 0.78), (0.575, 0.68)] {
            let region = if lo >= 0.78 { &contour } else { &points };
            let mut distances = region
                .iter()
                .filter(|p| (lo..hi).contains(&((p.y - bottom) / h)))
                .map(|&p| surface.nearest(p).distance * 1000.)
                .collect::<Vec<_>>();
            distances.sort_unstable_by(f64::total_cmp);
            assert!(distances.len() > 100);
            let median = distances[distances.len() / 2];
            let p90 = distances[distances.len() * 9 / 10];
            println!("Height {lo}–{hi} · median {median:.2} mm · p90 {p90:.2} mm");
            assert!(median < 9.0 && p90 < 14.0);
        }
        // The narrow straps must pass over the shoulder without growing
        // into a cape even if a wider horizontal section is available.
        let width = |low: f64, high: f64| {
            points
                .iter()
                .filter(|p| (low..high).contains(&((p.y - bottom) / h)))
                .map(|p| p.x.abs())
                .fold(0., f64::max)
        };
        assert!(width(0.812, 0.855) < width(0.75, 0.80) * 1.12);
        let source_low = draft
            .positions
            .iter()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        let source_high = draft
            .positions
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max);
        let spread = points
            .iter()
            .zip(&draft.positions)
            .filter(|(_, p)| p.y > source_low + (source_high - source_low) * 0.90)
            .map(|(p, _)| p.x.abs())
            .fold(0., f64::max);
        assert!(
            (0.06..0.08).contains(&(spread / h)),
            "Shoulder span {spread} on body {h}"
        );
        let rim = points.iter().filter(|p| p.y > bottom + h * 0.85);
        assert!(rim.clone().any(|p| p.y > bottom + 0.88 * h && p.z < 0.));
        assert!(rim.clone().any(|p| p.z > 0.046 * h));
        assert!(
            rim.clone()
                .all(|p| p.z < 0.056 * h && p.y < bottom + 0.892 * h)
        );
        let mut probe = draft.clone();
        probe.positions.clone_from(&points);
        assert!(
            surface
                .crossed_faces(&probe, &stop)
                .map_err(author::failure)?
                .is_empty()
        );
        let neck = contour.iter().filter(|p| p.y > bottom + h * 0.85);
        assert!(
            neck.clone()
                .all(|p| p.z < 0.043 * h && p.y < bottom + h * 0.872)
        );
        assert!(neck.clone().any(|p| p.z > 0.02 * h));
        assert!(neck.clone().any(|p| p.z < -0.02 * h));
        let mut lifted = draft.clone();
        let lift = Placement {
            translation_mm: [0., 24., 0.],
            ..Default::default()
        };
        lifted.positions = dress::preview(profile, draft, 0.003, 0.226, &lift, &stop)?;
        assert!(
            surface
                .crossed_faces(&lifted, &stop)
                .map_err(author::failure)?
                .is_empty()
        );
        let longer = dress::preview(profile, draft, 0.003, 0.052, &Placement::default(), &stop)?;
        let min_y = |v: &[glam::DVec3]| v.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        assert!(min_y(&points) - min_y(&longer) > 0.20);
        for (file, data) in [
            ("draft.bin", encode_points(&points)),
            ("long.bin", encode_points(&longer)),
            ("raw.bin", payload(&ws.wardrobe, &id, None)?),
            ("raw.json", serde_json::to_vec(&state).unwrap()),
        ] {
            std::fs::write(output.join(file), data)?;
        }
        let tailor = |revision, placement| Action::Tailor {
            auto_range: false,
            placement_only: false,
            id: id.clone(),
            revision,
            placement,
            dress: true,
            hem: Some(0.226),
            pattern: None,
            ease: None,
            distance: 85.,
        };
        assert!(
            ws.apply(tailor(5, Placement::default()), &stop, &task)
                .is_err()
        );
        assert_eq!(ws.wardrobe.pieces[0].edit().history.revision.0, 0);
        let result = ws.apply(tailor(0, Placement::default()), &stop, &task)?;
        println!("{}", result["message"]);
        assert_eq!(result["pieces"][0]["weighted"], true);
        assert_eq!(result["pieces"][0]["neckline"], true);
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, points);
        std::fs::write(output.join("fitted.bin"), payload(&ws.wardrobe, &id, None)?)?;
        std::fs::write(
            output.join("fitted.json"),
            serde_json::to_vec(&result).unwrap(),
        )?;
        let undo = ws.apply(
            Action::History {
                id: id.clone(),
                redo: false,
            },
            &stop,
            &task,
        )?;
        assert_eq!(undo["pieces"][0]["fit"], false);
        let piece = &ws.wardrobe.pieces[0];
        let delta = Placement {
            translation_mm: [1., 2., 0.],
            ..Default::default()
        };
        let profile = piece.scene.profile.as_ref().unwrap();
        let source = &piece.edit().draft;
        let preview = dress::preview(profile, &source.mesh, 0.003, 0.226, &delta, &stop)?;
        std::fs::write(output.join("adjusted.bin"), encode_points(&preview))?;
        let cache = CachedFit {
            solved: None,
            basis: None,
            body: Arc::downgrade(profile),
            source: Arc::downgrade(source),
            revision: piece.edit().history.revision.0,
            placement: delta,
            hem: Some(0.226),
            pattern: None,
            gap: 0.003,
            points: preview.clone(),
        };
        assert!(cache.matches(piece, Some(0.226), None, 0.003, &delta));
        assert!(!cache.matches(piece, Some(0.052), None, 0.003, &delta));
        assert!(!cache.matches(piece, Some(0.226), None, 0.003, &Placement::default()));
        ws.fitted = Some(cache);
        let placed = ws.apply(
            tailor(
                undo["pieces"][0]["revision"].as_u64().unwrap(),
                Placement {
                    translation_mm: [1., 2., 0.],
                    ..Default::default()
                },
            ),
            &stop,
            &task,
        )?;
        println!("manual {}", placed["message"]);
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, preview);
        assert!(ws.fitted.is_none());
        assert!(
            (ws.wardrobe.pieces[0].scene.garment_points[0].y - points[0].y - 0.002).abs() < 1e-10
        );
        Ok(())
    }

    #[test]
    #[ignore = "Requires a local library profile and a textured garment"]
    fn repeated_placement() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        let hash = std::env::var("ASSDRIP_QA_HASH").map_err(invalid)?;
        ws.apply(
            Action::New {
                hash,
                name: "Interaction".into(),
            },
            &stop,
            &task,
        )?;
        let state = ws.apply(
            Action::Add {
                copy: false,
                quality: None,
                path: std::env::var("ASSDRIP_QA_GARMENT").map_err(invalid)?.into(),
            },
            &stop,
            &task,
        )?;
        let id = ws.wardrobe.pieces[0].id.clone();
        let image = payload(&ws.wardrobe, &id, Some(0))?;
        let vertices = payload(&ws.wardrobe, &id, None)?;
        println!("image {} bytes, mesh {} bytes", image.len(), vertices.len());
        let start = std::time::Instant::now();
        for index in 1..=12 {
            let placement = Placement {
                translation_mm: [0., index as f64 * 8., 0.],
                ..Default::default()
            };
            let changed = ws.apply(
                Action::Place {
                    id: id.clone(),
                    placement,
                    reset: false,
                },
                &stop,
                &task,
            )?;
            for k in ["profile", "cards", "clips", "clip", "peers"] {
                assert_eq!(changed[k], state[k]);
            }
            assert_eq!(changed["pieces"][0]["revision"], index);
            let current = &ws.wardrobe.pieces[0].scene;
            let source = &ws.wardrobe.pieces[0].edit().draft.mesh.positions;
            assert!(
                current.garment_points[0]
                    .distance(source[0] + glam::DVec3::Y * 0.008 * index as f64)
                    < 1e-8
            );
        }
        println!(
            "12 placement actions in {:?} excluding geometry, texture and IPC",
            start.elapsed()
        );
        Ok(())
    }
}
