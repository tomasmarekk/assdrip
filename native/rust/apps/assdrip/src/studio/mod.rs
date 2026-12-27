mod accessory;
mod bind_pose;
mod closet;
#[cfg(test)]
mod commands;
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
mod tasks;
mod visibility;
mod wardrobe;
use crate::{author, bundle, export, scan, scene::Scene};
use ad_domain::kernel::studio as policy;
use ad_interchange::{Clip, Error, Profile, Result, load_clip};
use ad_project::{captures, catalog, edit::Placement, motion, unreal};
pub(super) use publish::Submission;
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

// Apply the budget to the open handle. Keep path and OS errors distinct
// from a changed length, which has a different diagnostic for each asset.
fn asset_bytes(path: &Path, max: u64, message: &str) -> Result<Vec<u8>> {
    ad_interchange::bounded_file(path, max).map_err(|e| match e.code {
        "AD_LIMIT" | "AD_LENGTH" => invalid(message),
        _ => e,
    })
}

// Retain the immutable preview at full precision. A preview from a different
// project, source mesh, body, revision or placement must never be accepted.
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
    // Preview and inspection workers borrow the same immutable points.
    // The accepted edit normally takes the Vec without a copy.
    points: Arc<Vec<glam::DVec3>>,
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
        self.gap == gap
            && self.hem == hem
            && self.pattern == cut
            && *placement == self.placement
            && self.current(piece)
    }

    fn current(&self, piece: &wardrobe::Piece) -> bool {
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
            && self.source.ptr_eq(&Arc::downgrade(&edit.draft))
            && piece
                .scene
                .profile
                .as_ref()
                .is_some_and(|p| self.body.ptr_eq(&Arc::downgrade(p)))
    }
}

// Compare object identity and the exact requested cut under the workspace
// lock. Blood chooses a slot only after validating the document and gap.
fn candidates(
    registered: Option<&CachedFit>,
    fitted: Option<&CachedFit>,
    piece: &wardrobe::Piece,
    placement: &Placement,
    hem: Option<f64>,
    cut: Option<pattern::Pattern>,
) -> policy::Candidates {
    use policy::Base;
    policy::Candidates {
        registered: registered
            .filter(|f| f.matches(piece, hem, cut, f.gap, &Placement::default()))
            .map(|f| {
                let base = match &f.basis {
                    None => Base::Points,
                    Some(FitBasis::Solved(_)) => Base::Accepted,
                    Some(FitBasis::Registered(_)) => Base::Registered,
                };
                (base, f.gap)
            }),
        fitted: fitted
            .filter(|f| f.matches(piece, hem, cut, f.gap, placement))
            .map(|f| f.gap),
    }
}

fn selected<T>(hit: policy::Hit, registered: Option<T>, fitted: Option<T>) -> Option<T> {
    match hit {
        policy::Hit::Miss => None,
        policy::Hit::Registered => registered,
        policy::Hit::Fitted => fitted,
    }
}

// Confirmation consumes both slots, even on a miss, but never before
// clearance succeeds. This leaves an invalid clearance retryable.
fn take_preview(
    hit: policy::Hit,
    registered: &mut Option<CachedFit>,
    fitted: &mut Option<CachedFit>,
) -> Option<Vec<glam::DVec3>> {
    selected(hit, registered.take(), fitted.take()).map(|fit| Arc::unwrap_or_clone(fit.points))
}

use ad_domain::kernel::dress::Outline as Surface;

// These scalar summaries belong to the last completed response. Layer IDs
// survive reorder. Project changes can reuse revision numbers, so the
// command plan must also permit reuse. No mesh or UI payload is retained.
type Surfaces = std::collections::HashMap<String, (ad_domain::Revision, bool, Surface)>;

fn layer_surface(surfaces: &mut Surfaces, piece: &wardrobe::Piece) -> Surface {
    let edit = piece.edit();
    let history = &edit.history;
    let layout = &history.current;
    let placed = layout.placement != Placement::default();
    if let Some(&(stamp, prior, cached)) = surfaces.get(&piece.id)
        && stamp == history.revision
        && prior == placed
    {
        return cached;
    }
    let points: &[_] = if layout.solved.is_some() {
        &[]
    } else {
        &piece.scene.garment_points
    };
    if let Some(summary) = ad_domain::kernel::dress::surface(
        points,
        Default::default(),
        &layout.movement,
        &edit.filename,
        placed,
    ) {
        surfaces.insert(piece.id.clone(), (history.revision, placed, summary));
        return summary;
    }
    // A failed summary cannot roll back an accepted edit. Retain the
    // display values, but do not grant separation or cache a failed read.
    surfaces.remove(&piece.id);
    Surface {
        flared: u32::from(!points.is_empty() && dress::flared(points)),
        movement: layout.movement.iter().filter(|&&b| b != 0).count() as u32,
        ..Default::default()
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
    surfaces: Surfaces,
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
    tasks: Arc<tasks::Tasks>,
    preview: Arc<live::Preview>,
    current: Arc<Mutex<Workspace>>,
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
// Use an exhaustive match rather than the memory layout of a data-bearing
// enum. Record the ID and optional flag of a single-layer command beside
// its name. The host resolves opaque IDs while holding the workspace lock.
macro_rules! command_names {
    (@key) => { None };
    (@key $id:ident) => { Some($id.as_str()) };
    (@option) => { false };
    (@option $option:ident) => { *$option };
    ($($name:ident $(($id:ident $(, $option:ident)?))?),* $(,)?) => {
        impl Action {
            fn command(&self) -> (&'static str, Option<&str>, bool) {
                match self {
                    $(Self::$name { $($id, $($option,)?)? .. } => (
                        stringify!($name),
                        command_names!(@key $($id)?),
                        command_names!(@option $($($option)?)?),
                    ),)*
                }
            }
        }
        #[cfg(test)]
        const COMMANDS: &[&str] = &[$(stringify!($name)),*];
    };
}
command_names! {
    Start, LoadMotions, Presets, Capture, ImportProject, Open, Add, ExtractItem(id),
    AttachRigid, WearAccessory, Gravity(id), SetFabricResponse(id), Detail(id), SetLayering(id),
    SetMaterials(id), ReviewMask(id), ApplyMask(id), SaveToLibrary, TryOn, New, RefreshAppearance,
    Switch, Motion, Rename(id), Show(id, visible), SaveOutfit, Wear, ForgetOutfit, Reorder,
    OpenAccessory, OpenCopy, Tailor(id), MoveLayer(id, down), Solo(id), Remove(id),
    AdjustFit(id, protect), Place(id), History(id), BeginBrush(id), EndBrush(id, discard),
    Brush(id), Fabric(id), Neckline(id), Solve(id), Scan(id), CheckOutfit, TransferMissing, Save,
    SaveCopy, Inspect, Index, BrowseWardrobe, Share, Publish, Reconnect, Exchange,
    Garments, ImportCaptures, CreateProject, Reveal, Stage(id), Report,
}

impl Action {
    fn plan(&self, ws: &Workspace, visibility: &mut Vec<u8>) -> Result<(policy::Command, bool)> {
        use Action::*;
        let w = &ws.wardrobe;
        let active = ws.brush_session.as_ref().map(|(id, _, _)| id.as_str());
        let (command, key, option) = self.command();
        let same = active.map(|current| key == Some(current));
        let mut members = &[][..];
        // Rename borrows a UTF-8 title. The three document actions borrow
        // the OS basename verbatim, including an unpaired Windows surrogate.
        let mut subject: &[u8] = &[];
        let mut operator = None;
        let mut edit = key.map_or_else(policy::StudioTransaction::default, |id| {
            w.layer_input(id, None, option)
        });
        match self {
            Gravity { revision, .. }
            | Detail { revision, .. }
            | SetFabricResponse { revision, .. }
            | SetLayering { revision, .. } => {
                if let Some(piece) = w.pieces.get(edit.index) {
                    let patch = piece.edit().history.propose(&mut edit, *revision);
                    match self {
                        Gravity { value, .. } => patch.gravity = *value,
                        Detail { value, .. } => patch.detail = *value,
                        SetFabricResponse { settings, .. } => patch.fabric = settings.record(),
                        SetLayering { settings, .. } => patch.layer = settings.record(),
                        _ => unreachable!(),
                    }
                }
            }
            Brush { stroke, .. } => {
                if let Some(piece) = w.pieces.get(edit.index) {
                    subject = stroke.tool.as_bytes();
                    let scene = &piece.scene;
                    operator = Some(policy::Operator::Stroke(stroke.input(
                        scene.garment().unwrap().skin.bones,
                        &piece.edit().history,
                        scene.clip.is_some(),
                    )));
                }
            }
            Start => {
                edit.count = w.pieces.len();
                if let Some(path) = &ws.initial {
                    edit.initial = 1;
                    subject = ad_import::Input::basename(path);
                }
                edit.profile = w.profile.is_some().into();
            }
            LoadMotions { stock, .. } | TryOn { source: stock, .. } => {
                edit.option = (*stock).into()
            }
            OpenCopy { request, .. } => edit = w.layer_input(&request.id, None, false),
            ImportProject { garments, .. } => edit.option = (!garments.is_empty()).into(),
            Open { path } => subject = ad_import::Input::basename(path),
            Add {
                path,
                copy,
                quality,
            } => {
                subject = ad_import::Input::basename(path);
                edit.copy = (*copy).into();
                edit.quality = match quality {
                    None => 0,
                    Some(ImportQuality::Original) => 1,
                    Some(ImportQuality::Copy { .. }) => 2,
                };
            }
            Capture { request, refit } => {
                edit.count = w.pieces.len();
                edit.asset = request.asset.is_some().into();
                edit.refit = (*refit).into();
            }
            Rename { name, .. } => subject = name.trim().as_bytes(),
            Reorder { id, target } => edit = w.layer_input(id, Some(target), false),
            Wear { name } | ForgetOutfit { name } => {
                (edit, members) = w.outfit_input(name);
            }
            TransferMissing {
                distance,
                visible_only,
            } => {
                edit.count = w.pieces.len();
                edit.option = (*visible_only).into();
                operator = Some(policy::Operator::Solver(("", *distance, 0)));
                visibility.extend(w.pieces.iter().map(|p| {
                    let weighted = p.scene.garment().is_some_and(|mesh| mesh.skin.bones > 0);
                    u8::from(p.visible) | (u8::from(weighted) << 1)
                }));
            }
            Solve {
                mode,
                distance,
                passes,
                ..
            } => {
                operator = Some(policy::Operator::Solver((
                    mode.as_str(),
                    *distance,
                    *passes,
                )));
            }
            _ => (),
        }
        edit.clip = w.clip.is_some().into();
        edit.missing = u8::from(ws.project.is_none())
            | (u8::from(ws.index.is_none()) << 1)
            | (u8::from(ws.scan.is_none()) << 2)
            | (u8::from(ws.engine.is_none()) << 3)
            | (u8::from(w.profile.is_none()) << 4);
        if matches!(self, Solo { .. } | Wear { .. }) {
            visibility.extend(w.pieces.iter().map(|p| u8::from(p.visible)));
        }
        policy::transaction(command, operator, same, edit, subject, members, visibility)
            .ok_or_else(|| invalid("Unable to validate this command."))
    }
}

/// Keep the concrete cut with its command until the layout boundary.
/// Preview and confirmation must use exactly the same one-based identity.
#[derive(Clone, Copy)]
pub(super) struct PatternSelection(pub Option<pattern::Pattern>);

impl From<PatternSelection> for u8 {
    fn from(selection: PatternSelection) -> Self {
        selection.0.map_or(0, |p| p.cut as u8 + 1)
    }
}

fn validate_names<const N: usize>(names: [&str; N]) -> Result<[String; N]> {
    ad_domain::kernel::layout::check_titles(0, 0, names.into_iter().map(|s| (s, None)))
        .map_err(invalid)?;
    Ok(names.map(|s| s.trim().to_owned()))
}

fn validate_name(s: &str) -> Result<String> {
    validate_names([s]).map(|[name]| name)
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
    fn preview(&self, placement: &Placement) -> Option<&CachedFit> {
        if *placement == Placement::default() {
            self.registered.as_ref()
        } else {
            self.fitted.as_ref()
        }
    }

    fn apply(&mut self, action: Action, stop: &AtomicBool, task: &TaskProgress) -> Result<Value> {
        use Action::*;
        use policy::Load;
        let mut surfaces = std::mem::take(&mut self.surfaces);
        let mut visibility = Vec::new();
        let (plan, reuse_surfaces) = action.plan(self, &mut visibility)?;
        // Clear before any possible edit. Even a failed command can have
        // changed an input. Only publish the index with a complete reply.
        if !reuse_surfaces {
            surfaces.clear();
        }
        if plan.refresh {
            self.metadata = None;
        }
        task.begin("");
        let progress = &task.count;
        let w = &mut self.wardrobe;
        let library = catalog::library()?;
        let missing_source = || invalid("Project sources changed during command dispatch.");
        let mut result = Value::Null;
        let mut starter = Value::Null;
        if !plan.stage.is_empty() {
            task.begin(plan.stage);
        }
        let mut message = plan.success;
        let tool = plan
            .tool
            .map_err(|detail| Error::new(plan.error_code, detail))?;
        // The selected scene cannot be replaced during a direct edit.
        let watch = plan
            .scene
            .filter(|_| plan.track_revision)
            .map(|i| (i, w.pieces[i].edit().history.revision));
        let target = plan.scene.and_then(|i| w.pieces.get_mut(i));
        let piece = move || target.ok_or_else(missing_source);
        // The admitted reader also selects the startup operation. Do not
        // submit a second command or re-snapshot the workspace for a project.
        let startup = matches!(action, Start);
        let action = if startup && let Load::Document(input) = plan.load {
            let path = self
                .initial
                .take()
                .ok_or_else(|| invalid("Missing startup file."))?;
            match input {
                ad_import::Input::Unreal => Inspect { path },
                _ => Open { path },
            }
        } else {
            action
        };
        match action {
            BeginBrush { id } => {
                let dirty = w.dirty;
                let outer = piece()?.history_mut().start_group();
                self.brush_session = Some((id, dirty, outer));
            }
            EndBrush { .. } => {
                let piece = piece()?;
                // Keep the entire group and redo chain until both meshes
                // of a discarded session can actually be displayed.
                let restored = self
                    .brush_session
                    .as_ref()
                    .filter(|_| plan.discard)
                    .map(|(_, _, parent)| piece.scene.prepare_frame(0, Some(&parent.current)))
                    .transpose()?;
                let (_, dirty, outer) = self.brush_session.take().ok_or_else(missing_source)?;
                let published = piece
                    .history_mut()
                    .finish_session(outer, plan.discard, dirty);
                if let Some(frame) = restored {
                    piece.scene.show_frame(frame);
                }
                w.dirty = published;
            }
            LoadMotions {
                stock,
                paths,
                browse,
            } => {
                result = creator::motions(
                    w.profile.as_deref().ok_or_else(missing_source)?,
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
            Capture { request, .. } => {
                let (installation, source) = match plan.load {
                    Load::Character => (
                        self.index.as_ref().map(|(p, _)| p),
                        self.project
                            .as_deref()
                            .zip(self.index.as_ref().map(|(_, i)| i)),
                    ),
                    Load::Preset => (self.engine.as_ref(), None),
                    _ => return Err(invalid("Cannot select a character source.")),
                };
                let installation = installation.ok_or_else(missing_source)?;
                let (next, msg) = creator::capture(&[request], installation, source, stop, task)?;
                if plan.refit {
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
                let (project, index) = self
                    .project
                    .as_deref()
                    .zip(self.index.as_ref())
                    .ok_or_else(missing_source)?;
                let requests = creator::import_characters(&index.1, &characters, clip, reference)?;
                let (mut next, mut summary) = if reference {
                    reference::import(&index.0, project, &requests[0], stop, progress)?
                } else {
                    creator::capture(&requests, &index.0, Some((project, &index.1)), stop, task)?
                };
                if let Some((stage, warning)) = plan.optional_garments {
                    task.begin(stage);
                    let result =
                        creator::garments(&mut next, project, index, &garments, stop, progress);
                    if stop.load(Ordering::Relaxed) {
                        return Err(invalid(
                            "Import cancelled. Imported profiles remain in My characters.",
                        ));
                    }
                    summary.push('\n');
                    summary.push_str(&result.unwrap_or_else(|e| warning + &e.detail));
                }
                *w = next;
                message = summary;
            }
            Start => {
                if plan.load == Load::Library {
                    if let Some((library, card)) = library::cards(catalog::BodyList::Startup)?.pop()
                    {
                        w.switch(catalog::reopen(&library, &card)?, card.name, stop)?;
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
            Open { path } => {
                let mut loaded = Wardrobe::open_as(&path, plan.load, plan.dirty)?;
                if startup
                    && let Some(name) = self.initial_clip.take()
                    && loaded.clip.as_ref().is_none_or(|clip| clip.id.0 != name)
                {
                    let profile = loaded
                        .profile
                        .as_ref()
                        .ok_or_else(|| invalid("Select a body for the requested clip."))?;
                    let entry = motion::select(
                        &library::for_profile(profile)?,
                        profile,
                        motion::ClipList::FirstNamed(&name),
                    )?
                    .pop()
                    .ok_or_else(|| invalid(format!("Clip {name} is unavailable for this body.")))?;
                    loaded.attach_clip(Some(Arc::new(load_clip(&entry.path, profile)?)));
                }
                *w = loaded;
            }
            SetFabricResponse { .. } | Gravity { .. } | Detail { .. } | SetLayering { .. } => {
                if let Some(patch) = plan.settings {
                    piece()?.history_mut().install_settings(patch);
                }
            }
            SetMaterials {
                revision, finishes, ..
            } => {
                materials::apply(piece()?, revision, finishes)?;
            }
            ReviewMask {
                automatic, fitted, ..
            } => {
                result = visibility::review(
                    w,
                    plan.scene.ok_or_else(missing_source)?,
                    automatic,
                    fitted,
                    stop,
                    task,
                )?;
            }
            ApplyMask {
                revision, spans, ..
            } => {
                visibility::apply(w, plan.scene.ok_or_else(missing_source)?, revision, spans)?;
            }
            SaveToLibrary { layer } => {
                result = json!(closet::save(
                    &library.with_file_name("Garments"),
                    w,
                    layer,
                    stop
                )?);
            }
            TryOn { key, source } => {
                closet::wear(&library.with_file_name("Garments"), w, &key, source, stop)?;
            }
            Add { path, quality, .. } => {
                let attach = |draft| Scene::from_draft(&path, w.profile.clone(), draft);
                let imported = match plan.load {
                    Load::Document(input) => Scene::open_as(&path, input, w.profile.clone()),
                    Load::Original => attach(ad_import::read_original(&path)?),
                    Load::Light => attach(ad_import::working_copy(&path, stop)?),
                    Load::Copy => {
                        let Some(ImportQuality::Copy { target }) = quality else {
                            return Err(invalid("Missing working copy settings."));
                        };
                        attach(ad_import::working_copy_with_progress(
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
                        )?)
                    }
                    _ => return Err(invalid("Cannot select a garment reader.")),
                };
                match imported {
                    Err(e) if matches!(plan.load, Load::Document(_)) => {
                        if let Some([original, geometry, textures, repair]) =
                            ad_import::copy_offer(e.code)
                        {
                            result = json!({
                                "offer":e.detail, "original":original, "geometry":geometry,
                                "textures":textures, "repair":repair
                            });
                        } else if e.code == "AD_SOURCE_DENSE" {
                            result = json!({"offer":e.detail,"dense":true});
                        } else {
                            return Err(e);
                        }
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
                    && let Some(first) = motion::preferred(&library, p, None)?
                {
                    next.attach_clip(Some(first));
                }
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
                let p = w.profile.as_ref().ok_or_else(missing_source)?;
                w.attach_clip(Some(Arc::new(load_clip(&path, p)?)));
            }
            Show { .. }
            | Solo { .. }
            | Reorder { .. }
            | MoveLayer { .. }
            | Remove { .. }
            | Wear { .. }
            | ForgetOutfit { .. } => {
                w.apply_layers(plan.change, "", &visibility)?;
            }
            Rename { name, .. } => w.apply_layers(plan.change, &name, &visibility)?,
            SaveOutfit { name } => w.save_outfit(&name)?,
            ExtractItem {
                revision,
                selection,
                ..
            } => {
                let p = piece()?;
                let (scene, label) = openings::extract(p, revision, &selection, stop)?;
                let name = format!("{} · {}", p.name, label);
                ad_geometry::check(stop).map_err(author::failure)?;
                w.add(scene)?.name = name;
                w.apply_layers(plan.change, "", &[])?;
            }
            AttachRigid {
                id,
                revision,
                joint,
                placement,
            } => {
                message = accessory::rigid(w, &id, revision, &joint, placement, stop)?;
            }
            WearAccessory {
                id,
                revision,
                accessory,
                placement,
                duplicate,
            } => {
                message = accessory::wear(w, &id, revision, accessory, placement, duplicate, stop)?;
            }
            OpenAccessory {
                request,
                expected,
                duplicate,
            } => {
                message = accessory::caps::open(w, request, expected, duplicate, stop)?;
            }
            OpenCopy {
                request,
                expected,
                distance,
            } => {
                let piece = self
                    .wardrobe
                    .pieces
                    .get(plan.scene.ok_or_else(missing_source)?)
                    .ok_or_else(missing_source)?;
                let points = request.points(self, piece)?;
                let name = format!("{} · Open", piece.name);
                let (scene, info) =
                    openings::build(piece, points, &request, expected, distance, stop)?;
                ad_geometry::check(stop).map_err(author::failure)?;
                let w = &mut self.wardrobe;
                w.add(scene)?.name = name;
                w.apply_layers(plan.change, "", &[])?;
                message = format!("Original layer hidden. {info}");
            }
            Tailor {
                auto_range,
                placement_only,
                revision,
                placement,
                dress,
                hem,
                pattern,
                ease,
                distance,
                ..
            } => {
                let piece = piece()?;
                let candidates = candidates(
                    self.registered.as_ref(),
                    self.fitted.as_ref(),
                    piece,
                    &placement,
                    hem,
                    pattern,
                );
                let (summary, check) = author::tailor(
                    &mut piece.scene,
                    placement,
                    policy::Tailoring {
                        requested: revision,
                        cut: PatternSelection(pattern),
                        auto_range,
                        placement_only,
                        candidates,
                        dress,
                        hem,
                        distance,
                        ease,
                    },
                    |hit, stage| {
                        let cached = take_preview(hit, &mut self.registered, &mut self.fitted);
                        task.begin(stage);
                        cached
                    },
                    stop,
                )?;
                message = summary;
                result = json!(check);
            }
            AdjustFit {
                id,
                ease,
                revision,
                placement,
                ..
            } => {
                let piece = piece()?;
                let proposal = FitPreview {
                    id,
                    revision,
                    hem: None,
                    pattern: None,
                    ease,
                    placement,
                };
                let admission =
                    proposal.admit(piece, self.registered.as_ref(), self.fitted.as_ref(), false)?;
                let cached = take_preview(admission.hit, &mut self.registered, &mut self.fitted);
                task.begin(admission.stage);
                message = author::apply(
                    &mut piece.scene,
                    author::Operation::Slide {
                        ease,
                        placement,
                        cached,
                        clip: w.clip.as_ref().filter(|_| plan.protect).cloned(),
                    },
                    stop,
                    &|label| task.begin(label),
                )?;
            }
            Place {
                placement, reset, ..
            } => {
                let scene = &mut piece()?.scene;
                let g = scene.edit.as_mut().unwrap();
                use ad_project::edit::PlacementMode;
                let mode = if reset {
                    PlacementMode::Reset
                } else {
                    PlacementMode::Studio
                };
                if g.history
                    .place(
                        g.draft.parts.len(),
                        None,
                        placement,
                        g.history.current.gap_mm,
                        mode,
                    )
                    .map_err(invalid)?
                {
                    // seek stages both meshes. Publish the history entry only
                    // once both the current frame and placement are usable.
                    if let Err(error) = scene.seek(0) {
                        scene.edit.as_mut().unwrap().history.cancel();
                        return Err(error);
                    }
                    scene.edit.as_mut().unwrap().history.commit();
                    w.dirty = true;
                }
            }
            Fabric { automatic, .. } => {
                crate::brushes::fabric_preset(&mut piece()?.scene, automatic)?
            }
            Brush { stroke, .. } => {
                message = crate::brushes::execute_stroke(
                    &mut piece()?.scene,
                    stroke,
                    plan.stroke.ok_or_else(missing_source)?,
                )?;
            }
            History { redo, .. } => {
                piece()?.scene.step_history(redo, 0)?;
            }
            Neckline { offset, ease, .. } => {
                message = author::apply(
                    &mut piece()?.scene,
                    author::Operation::Neckline { offset, ease },
                    stop,
                    &|_| {},
                )?;
            }
            Solve {
                distance, passes, ..
            } => {
                use author::Operation;
                use policy::Tool;
                let op = match tool {
                    Tool::Correct => Operation::Correct,
                    Tool::Conform => Operation::Conform,
                    Tool::Dress | Tool::DressPlaced => Operation::Dress {
                        align: tool == Tool::Dress,
                    },
                    Tool::Transfer => Operation::Transfer {
                        distance_mm: distance,
                        pin: vec![],
                    },
                    Tool::AdaptWeights => Operation::AdaptWeights(
                        w.clip.clone().ok_or_else(|| invalid("Choose a clip."))?,
                    ),
                    Tool::Refine => {
                        Operation::Refine(w.clip.clone().ok_or_else(|| invalid("Choose a clip."))?)
                    }
                    Tool::Smooth => Operation::Smooth {
                        passes,
                        part: None,
                        folds: w.clip.clone(),
                    },
                    Tool::Edit => return Err(invalid("Unknown tool.")),
                };
                message = author::apply(&mut piece()?.scene, op, stop, &|s| task.begin(s))?;
            }
            TransferMissing { distance, .. } => {
                message = author::transfer_selected(
                    w.pieces.iter_mut().map(|p| (p.name.as_str(), &mut p.scene)),
                    &visibility,
                    distance,
                    stop,
                    progress,
                )?;
            }
            Scan { .. } => result = scan::studio_report(&piece()?.scene, stop, progress)?,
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
                let path = self.project.as_ref().ok_or_else(missing_source)?;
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
                let (engine, _) = self.index.as_ref().ok_or_else(missing_source)?;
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
                let (project, index) = self
                    .project
                    .as_deref()
                    .zip(self.index.as_ref())
                    .ok_or_else(missing_source)?;
                message = creator::garments(w, project, index, &paths, stop, progress)?;
            }
            ImportCaptures { indices } => {
                let (_, list) = self.scan.as_ref().ok_or_else(missing_source)?;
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
            Stage { path, slug, .. } => {
                let piece = piece()?;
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
        let changed = watch
            .is_some_and(|(i, before)| self.wardrobe.pieces[i].edit().history.revision != before);
        let live = [self.registered.as_ref(), self.fitted.as_ref()].map(|slot| {
            slot.is_some_and(|fit| self.wardrobe.pieces.iter().any(|piece| fit.current(piece)))
        });
        let (dirty, [keep_origin, keep_drag]) =
            plan.completion.finish(self.wardrobe.dirty, changed, live);
        self.wardrobe.dirty = dirty;
        if !keep_origin {
            self.registered = None;
        }
        if !keep_drag {
            self.fitted = None;
        }
        let w = &self.wardrobe;
        let mut pieces = Vec::with_capacity(w.pieces.len());
        for p in &w.pieces {
            let g = p.edit();
            let m = p.scene.garment().unwrap();
            let surface = layer_surface(&mut surfaces, p);
            let materials:Vec<_>=export::styled(&g.draft,&g.history.current).iter().enumerate().map(|(i,m)|json!({"original":g.history.current.finishes.contains_key(&i).then(||materials::original(&g.draft.materials[i])),"color":m.color,"base":m.base,"normal":m.normal,"orm":m.orm,"roughness":m.roughness,"metallic":m.metallic,"name":m.name})).collect();
            let [can_undo, can_redo] = g.history.navigation();
            pieces.push(json!({"id":p.id,"name":p.name,"visible":p.visible,"revision":g.history.revision.0,"weighted":m.skin.bones>0,
                "canUndo":can_undo,"canRedo":can_redo,
                "neckline":p.neckline, "gravity":g.history.current.gravity,"detail":g.history.current.detail,
                "response":g.history.current.response,
                "clearance":g.history.current.gap_mm,
                "pairPossible":p.pair_possible,
                "sourceName":g.filename.rsplit(['/', '\\']).next(),
                "canSeparate":surface.separable != 0,
                "dress":surface.flared != 0,
                "layering":g.history.current.layering,
                "masked":!g.history.current.body_mask.is_empty(),
                "movement":surface.movement,
                "fit":g.history.current.solved.is_some(),"faces":m.faces.len(),"placement":g.history.current.placement,
                "opacityReview":g.draft.warnings.iter().any(|w|w==ad_import::ALPHA_WARNING),
                "materials":materials,"warnings":g.draft.warnings,"frozen":g.history.current.frozen.len()}));
        }
        // Keep the accepted operation and the listing failure separate.
        // Partial listings are not a cache entry. Retrying them must not
        // replay the command, particularly after a successful disk write.
        let mut warning = String::new();
        let metadata = match self.metadata.take() {
            Some(data) => data,
            None => Self::metadata(w, (!plan.require_lists).then_some(&mut warning))?,
        };
        let mut state = json!({"brushing":self.brush_session.as_ref().map(|(id,_,_)|id),"name":w.name,"pieces":null,"outfits":w.outfits,
            "previewKey":w.preview.as_ref().map(|v|&v.key),"saved":w.file.as_deref().map(Path::to_string_lossy),"dirty":w.dirty,"message":message,"result":null,"starter":starter});
        // Scan results already own the complete tree of frame markers.
        state["pieces"] = Value::Array(pieces);
        state["result"] = result;
        if let Value::Object(fields) = &metadata {
            state.as_object_mut().unwrap().extend(fields.clone());
        }
        if warning.is_empty() {
            self.metadata = Some(metadata);
        } else {
            // Non-interactive clients still consume a single diagnostic.
            state["actionMessage"] = Value::String(message.clone());
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(&warning);
            state["message"] = Value::String(message);
            state["libraryWarning"] = Value::String(warning);
        }
        self.surfaces = surfaces;
        Ok(state)
    }
    fn metadata(w: &Wardrobe, mut notice: Option<&mut String>) -> Result<Value> {
        let mut unavailable = |name: &str, error: Error| -> Result<Vec<Value>> {
            let Some(message) = notice.as_deref_mut() else {
                return Err(error);
            };
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(&format!("Could not list {name}. {}", error.detail));
            Ok(Vec::new())
        };
        let clips = if let Some(p) = &w.profile {
            match library::for_profile(p).and_then(|root| motion::list(&root, p)) {
                Ok(list) => list
                    .into_iter()
                    .map(|x| json!({"name":x.name,"path":x.path,"frames":x.frames}))
                    .collect(),
                Err(error) => unavailable("motions", error)?,
            }
        } else {
            vec![]
        };
        let cards = match library::cards(catalog::BodyList::All) {
            Ok(list) => list
                .into_iter()
                .map(|(library, card)| {
                    let meta = ad_interchange::read_metadata(&library.join(&card.hash).join("studio.json")).ok();
                    json!({"hash":card.hash,"thumbnail":meta.as_ref().and_then(|m|m["thumbnail"].as_str()),"name":meta.as_ref().and_then(|m|m["label"].as_str()).unwrap_or(&card.name),"origin":card.origin,"height_cm":card.height_cm,"engine":card.engine,"studio":meta.is_some(),"reference":card.project.starts_with("reference-")})
                })
                .collect(),
            Err(error) => unavailable("characters", error)?,
        };
        let profile = w.profile.as_ref().map(|p| {
            let source = wardrobe::profile_source(p);
            json!({"hash":p.hash,"bones":p.rig.0.len(),"arms":bind_pose::arms(&p.rig),"jointPositions":p.rig.0.iter().map(|b|(&b.name,b.bind.w_axis.truncate().to_array())).collect::<std::collections::BTreeMap<_,_>>(),"boneNames":p.rig.0.iter().map(|b|&b.name).collect::<Vec<_>>(),"faces":p.body.faces.len(),"name":source.name,"canConnect":source.character.is_some(),"skin":w.preview.is_some()||creator::skin_dir(p).is_some(),"hair":preview::has_hair(w,p),"canRefreshAppearance":preview::upgrade_dir(w).is_some(),"project":creator::linked(p).map(|p|p.0)})
        });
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
    let task = state.tasks.submit(action.command().0)?;
    tasks::worker(move || {
        let mut ws = state
            .current
            .try_lock()
            .map_err(|_| "Another edit is still in progress.")?;
        state.tasks.start(&task);
        if task.close_preset {
            state.preview.close();
        }
        ws.apply(action, &task.stop, &state.tasks.progress)
            .map_err(|e| e.detail)
    })
    .await
}
#[tauri::command]
fn stop_task(state: tauri::State<'_, Studio>) {
    state.tasks.cancel();
}
#[tauri::command]
fn progress(state: tauri::State<'_, Studio>) -> Value {
    let task = &state.tasks.progress;
    let stage = task.stage.lock().unwrap_or_else(|e| e.into_inner());
    json!({"stage":*stage,"count":task.count.load(Ordering::Relaxed)})
}
fn payload(w: &Wardrobe, id: &str, image: Option<usize>) -> Result<Vec<u8>> {
    use ad_domain::kernel::preview::{Upload, request};
    let (what, key) =
        request(id, image.is_some()).ok_or_else(|| invalid("Invalid scene request."))?;
    let body = || {
        w.profile
            .as_deref()
            .ok_or_else(|| invalid("No body selected."))
    };
    let index = || image.ok_or_else(|| invalid("Invalid material image."));
    match what {
        Upload::Hair => preview::groom(w, body()?),
        Upload::Skin => preview::texture(w, body()?, index()?),
        Upload::Body => {
            let mesh = &body()?.body;
            stream::surface(mesh, &mesh.positions, None)
        }
        Upload::Animation => {
            let rig = &body()?.rig;
            stream::palette(
                &w.clip.as_ref().ok_or_else(|| invalid("No clip."))?.samples,
                rig,
            )
        }
        Upload::Mask => {
            Ok(bytemuck::cast_slice(&w.get(key)?.edit().history.current.body_mask).to_vec())
        }
        Upload::Movement => Ok(w.get(key)?.edit().history.current.movement.to_vec()),
        Upload::Texture => {
            let textures = &w.get(key)?.edit().draft.textures;
            let tex = textures
                .get(index()?)
                .ok_or_else(|| invalid("Invalid material image."))?;
            Ok(preview::rgba(tex))
        }
        Upload::Garment => {
            let piece = w.get(key)?;
            stream::surface(
                piece.scene.garment().unwrap(),
                &piece.scene.garment_points,
                Some(&piece.edit().history.current.frozen),
            )
        }
    }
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
    let stop = state.tasks.submit("dress_preview")?.stop;
    let current = state.current.clone();
    tasks::worker(move || {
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
    fn admit(
        &self,
        piece: &wardrobe::Piece,
        registered: Option<&CachedFit>,
        fitted: Option<&CachedFit>,
        drag: bool,
    ) -> Result<policy::Admission> {
        let g = piece.edit();
        let candidates = candidates(
            registered,
            fitted,
            piece,
            &self.placement,
            self.hem,
            self.pattern,
        );
        let request = policy::Proposal {
            candidates,
            requested: self.revision,
            visible: piece.visible,
            ease: self.ease,
            drag: drag.then(|| policy::Drag {
                points: piece.scene.garment().unwrap().positions.len(),
                cut: PatternSelection(self.pattern).into(),
                hem: self.hem.is_some(),
            }),
        };
        g.history
            .admit_placement(g.draft.parts.len(), &self.placement, request)
            .map_err(|(code, detail)| Error::new(code, detail))
    }

    fn run(
        self,
        current: &Mutex<Workspace>,
        stop: &AtomicBool,
    ) -> std::result::Result<tauri::ipc::Response, String> {
        self.render(current, stop, |points| {
            ad_domain::kernel::layering::stack::encode(points, || stop.load(Ordering::Relaxed))
                .map(tauri::ipc::Response::new)
        })
    }

    fn render<T>(
        self,
        current: &Mutex<Workspace>,
        stop: &AtomicBool,
        encode: impl FnOnce(&[glam::DVec3]) -> std::result::Result<T, &'static str>,
    ) -> std::result::Result<T, String> {
        let origin = Placement::default();
        let cancelled = || stop.load(Ordering::Relaxed);
        const STALE: &str = "Garment changed during placement.";
        use policy::{Basis, Hit, Placing, Publication, Source};
        let placement = self.placement;
        let ws = current.lock().map_err(|_| "Please restart the editor.")?;
        let piece = ws.wardrobe.get(&self.id).map_err(|e| e.detail)?;
        let previous = ws.registered.as_ref();
        let admitted = self
            .admit(piece, previous, ws.fitted.as_ref(), true)
            .map_err(|e| e.detail)?;
        let gap = admitted.gap;
        // A bad clearance must be reported even when the worker is cancelled.
        if cancelled() {
            return Err(STALE.into());
        }
        let completion = admitted.completion;
        let hit = admitted.hit;
        let (points, pending) = if hit != Hit::Miss {
            let points = selected(hit, previous, ws.fitted.as_ref())
                .ok_or(STALE)?
                .points
                .clone();
            drop(ws);
            (points, None)
        } else {
            let profile = piece.scene.profile.clone().ok_or("Select a body.")?;
            let plan = admitted.on_miss()?;
            let g = piece.edit();
            let source = g.draft.clone();
            let solved = g
                .history
                .current
                .solved
                .as_ref()
                .map(|shape| shape.0.clone());
            let previous_gap = g.history.current.gap_mm / 1000.;
            let registered = previous
                .filter(|_| plan.source == Source::Cached)
                .map(|fit| fit.points.clone());
            let mut basis = if plan.basis == Basis::Retain {
                Some(previous.and_then(|fit| fit.basis.clone()).ok_or(STALE)?)
            } else {
                None
            };
            drop(ws);
            let cache = |placement, points, basis| CachedFit {
                solved: solved
                    .as_ref()
                    .map(|mesh| (Arc::downgrade(mesh), previous_gap)),
                basis,
                placement,
                source: Arc::downgrade(&source),
                body: Arc::downgrade(&profile),
                revision: self.revision,
                hem: self.hem,
                pattern: self.pattern,
                gap,
                points: Arc::new(points),
            };

            let delta = plan.delta;
            let anchors = |points: &[glam::DVec3]| {
                contour::PlacementBasis::prepare(profile.clone(), points, stop)
                    .map(Arc::new)
                    .map_err(|e| e.detail)
            };
            let mut points = match plan.source {
                Source::Manual | Source::Pattern => self.pattern.ok_or(STALE)?.preview(
                    &profile,
                    &source.mesh,
                    gap,
                    if plan.source == Source::Manual {
                        &placement
                    } else {
                        &origin
                    },
                    stop,
                ),
                Source::Dress => dress::preview(
                    &profile,
                    &source.mesh,
                    gap,
                    self.hem.ok_or(STALE)?,
                    &origin,
                    stop,
                ),
                Source::Cached => Ok(Arc::unwrap_or_clone(registered.ok_or(STALE)?)),
                Source::Solved => {
                    let mut points = solved.as_ref().ok_or(STALE)?.positions.clone();
                    if delta != 0. {
                        if plan.basis == Basis::Prepare {
                            basis = Some(FitBasis::Solved(anchors(&points)?));
                        }
                        if let Some(FitBasis::Solved(anchors)) = &basis {
                            anchors.clearance(&mut points, delta, stop)
                        } else {
                            contour::change_clearance(&profile, &mut points, delta, stop)
                        }
                        .map_err(|e| e.detail)?;
                    }
                    Ok(points)
                }
            }
            .map_err(|e| e.detail)?;
            let mut new_base = None;
            if plan.placing != Placing::Stay {
                match plan.placing {
                    Placing::Accepted => basis = Some(FitBasis::Solved(anchors(&points)?)),
                    Placing::Registered => basis = Some(FitBasis::Registered(anchors(&points)?)),
                    _ => {}
                }
                if plan.publish == Publication::Both {
                    new_base = Some(cache(origin, points.clone(), basis.clone()));
                }
                let mesh = solved.as_deref().unwrap_or(&source.mesh);
                match plan.placing {
                    Placing::Direct => {
                        contour::reposition(&profile, mesh, &mut points, &placement, stop)
                    }
                    _ => {
                        let (FitBasis::Registered(anchors) | FitBasis::Solved(anchors)) =
                            basis.as_ref().ok_or(STALE)?;
                        anchors.apply(mesh, &mut points, &placement, stop)
                    }
                }
                .map_err(|e| e.detail)?;
            }
            let fit = cache(placement, points, basis);
            (fit.points.clone(), Some((fit, plan.publish, new_base)))
        };

        // A hit retains only the encoded points, never a spatial index.
        // Require the same buffer in the same slot after releasing the lock.
        let response = encode(&points)?;
        let ws = &mut *current.lock().map_err(|_| "Restart the editor.")?;
        let piece = ws.wardrobe.get(&self.id).map_err(|_| STALE)?;
        let (fit, requested) = match &pending {
            None => (
                selected(hit, ws.registered.as_ref(), ws.fitted.as_ref())
                    .filter(|fit| Arc::ptr_eq(&points, &fit.points)),
                None,
            ),
            Some((fit, publish, _)) => (Some(fit), Some(*publish)),
        };
        let bound =
            fit.is_some_and(|fit| fit.matches(piece, self.hem, self.pattern, gap, &placement));
        let origin_live = requested == Some(Publication::Refresh)
            && ws
                .registered
                .as_ref()
                .is_some_and(|base| base.matches(piece, self.hem, self.pattern, gap, &origin));
        let accepted =
            completion.finish(cancelled(), piece.visible, bound, origin_live, requested)?;
        if let Some((mut fit, _, new_base)) = pending {
            let publish = accepted.ok_or(STALE)?;
            if publish == Publication::Origin {
                ws.registered = Some(fit);
            } else {
                let basis = fit.basis.take();
                if publish == Publication::Both {
                    ws.registered = Some(new_base.ok_or(STALE)?);
                } else if publish == Publication::Refresh {
                    ws.registered.as_mut().ok_or(STALE)?.basis = basis;
                }
                ws.fitted = Some(fit);
            }
        }
        Ok(response)
    }
}
fn encode_points(points: &[glam::DVec3]) -> Result<Vec<u8>> {
    ad_domain::kernel::layering::stack::encode(points, || false).map_err(invalid)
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
    tasks::worker(move || {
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
}
#[tauri::command]
async fn scene_data(
    state: tauri::State<'_, Studio>,
    id: String,
    image: Option<usize>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let current = state.current.clone();
    tasks::worker(move || {
        let ws = current.lock().map_err(|_| "Please restart the editor.")?;
        payload(&ws.wardrobe, &id, image)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.detail)
    })
    .await
}
#[tauri::command]
async fn pick(kind: String) -> std::result::Result<Option<PathBuf>, String> {
    tasks::worker(move || Ok(crate::pick_path(&kind, true, None))).await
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
/// Execute Blood's headless Studio plan under one workspace. OS pathname
/// checks precede any action. Later steps borrow the actual inventory, never
/// a re-parsed UI response or a second scan of the same project.
pub(super) fn batch(
    command: u32,
    actions: [u8; 4],
    engine: &Path,
    inputs: &[std::ffi::OsString],
) -> Result<()> {
    use Action::*;
    const INSPECT: u8 = 1;
    const INDEX: u8 = 2;
    const BROWSE: u8 = 3;
    const SHARE: u8 = 4;
    const PRESETS: u8 = 5;
    const CAPTURE: u8 = 6;
    const IMPORT: u8 = 7;
    const SAVE: u8 = 8;
    const OPEN: u8 = 9;
    const RECONNECT: u8 = 10;
    let bad = || invalid("Invalid Studio workflow.");
    // Check the full capability and operand shape before any I/O. Only
    // these transcripts authorize a write. Neither the command name nor
    // the installation can be rebound as an output directory.
    let (project, source, output, wear) = match (command, actions, inputs) {
        (2, [INSPECT, INDEX, BROWSE, SHARE], [p, s, out, wear @ ..]) if wear.len() <= 1 => {
            (Some(p), Some(s), out, wear.first())
        }
        (4, [INSPECT, INDEX, IMPORT, SAVE], [p, out]) => (Some(p), None, out, None),
        (5, [OPEN, RECONNECT, SAVE, 0], [s, p, out]) => (Some(p), Some(s), out, None),
        (7, [INSPECT, INDEX, CAPTURE, SAVE], [s, out, p]) => (Some(p), Some(s), out, None),
        (7, [PRESETS, CAPTURE, SAVE, 0], [s, out]) => (None, Some(s), out, None),
        _ => return Err(bad()),
    };
    let project = project.map(Path::new);
    let output = Path::new(output);
    let project_path = || project.ok_or_else(bad);
    let source_path = || source.map(Path::new).ok_or_else(bad);
    let parent = |path: &Path, message: &str| -> Result<PathBuf> {
        let directory = path.parent().ok_or_else(|| invalid(message))?;
        Ok(directory.canonicalize()?)
    };
    let linked = actions[0] == OPEN;
    if linked {
        let base = parent(output, "Choose a new folder.")?;
        if output.try_exists()? || base.starts_with(parent(project_path()?, "Select a project.")?) {
            return Err(invalid(
                "Choose an unused directory outside the shared collection.",
            ));
        }
    } else if actions.contains(&SAVE) {
        if output.try_exists()? {
            return Err(invalid("Choose a new wardrobe folder."));
        }
        if let Some(path) = project
            && parent(output, "Choose a separate output directory.")?
                .starts_with(parent(path, "Invalid project path.")?)
        {
            return Err(invalid(
                "Choose a wardrobe folder outside of your Unreal project.",
            ));
        }
    }
    let mut ws = Workspace::default();
    let task = TaskProgress::default();
    let cancel = AtomicBool::new(false);
    let mut last = Value::Null;
    let paths = |scan: &Option<(PathBuf, unreal::Inventory)>, kind: &str| -> Result<Vec<String>> {
        let (_, index) = scan
            .as_ref()
            .ok_or_else(|| invalid("No Unreal inventory."))?;
        let assets = index.assets.iter().filter(|a| a.kind == kind);
        Ok(assets.map(|a| a.path.clone()).collect())
    };
    for step in actions {
        let action = match step {
            INSPECT => Inspect {
                path: project_path()?.to_owned(),
            },
            INDEX => Index {
                installation: engine.to_owned(),
            },
            BROWSE => BrowseWardrobe {
                path: source_path()?.to_owned(),
            },
            SHARE => {
                let characters = paths(&ws.index, "MetaHumanCharacter")?;
                let items = paths(&ws.other, "MetaHumanWardrobeItem")?;
                let lookup = |word: &std::ffi::OsString| {
                    let name = word.to_string_lossy();
                    items.iter().position(|p| *p == name).ok_or_else(|| {
                        invalid("Specify the full /Game/... path of a Wardrobe Item.")
                    })
                };
                let active = wear.map(lookup).transpose()?;
                Share {
                    folder: output.to_owned(),
                    selection: share::Selection {
                        characters,
                        items,
                        external: true,
                        active,
                    },
                }
            }
            PRESETS => Presets {
                installation: Some(engine.to_owned()),
            },
            CAPTURE => {
                let value = source_path()?
                    .to_str()
                    .ok_or_else(|| invalid("Invalid source"))?;
                let request = creator::Character {
                    preset: project.is_none().then(|| value.to_owned()),
                    asset: project.map(|_| value.to_owned()),
                    clip: None,
                    measurements: Default::default(),
                    name: value.rsplit('/').next().unwrap_or(value).to_owned(),
                };
                Capture {
                    request,
                    refit: false,
                }
            }
            IMPORT => ImportProject {
                characters: paths(&ws.index, "MetaHumanCharacter")?,
                garments: paths(&ws.index, "MetaHumanWardrobeItem")?,
                clip: None,
                reference: false,
            },
            SAVE => Save {
                folder: Some(output.to_owned()),
            },
            OPEN => Open {
                path: source_path()?.to_owned(),
            },
            RECONNECT => Reconnect {
                project: project_path()?.to_owned(),
                installation: Some(engine.to_owned()),
            },
            _ => return Err(bad()),
        };
        let mut reply = ws.apply(action, &cancel, &task)?;
        let result = match step {
            SHARE => reply["result"].take(),
            SAVE if linked => {
                json!({"saved":reply["saved"],"profile":reply["profile"]["hash"],"motion":reply["clip"]["identity"],"outfits":reply["outfits"],"pieces":reply["pieces"].as_array().map(Vec::len)})
            }
            SAVE => {
                json!({"profile":last["profile"],"clip":last["clip"],"message":last.get("actionMessage").unwrap_or(&last["message"]),"items":last["pieces"].as_array().map(Vec::len),"wardrobe":reply["saved"]})
            }
            _ => {
                last = reply;
                continue;
            }
        };
        if let Some(warning) = reply["libraryWarning"].as_str() {
            eprintln!("{warning}");
        }
        println!("{result}");
        return Ok(());
    }
    Err(bad())
}

pub(super) fn export_fbx(file: &Path, folder: &Path) -> Result<()> {
    let w = Wardrobe::open(file)?;
    let value = fbx::write(&w, folder, &AtomicBool::new(false), &AtomicUsize::new(0))?;
    println!("{value}");
    Ok(())
}

pub(super) fn export_wardrobe(
    file: &Path,
    folder: &Path,
    values: &[std::ffi::OsString],
    flags: u8,
) -> Result<()> {
    let mut w = Wardrobe::open(file)?;
    let mut selection = publish::Selection {
        editable: flags & 8 != 0,
        opaque: flags & 1 != 0,
        visible_only: flags & 2 != 0,
        ..Default::default()
    };
    // The CLI owns this wardrobe. Drop hidden meshes before loading sizes.
    if selection.visible_only {
        w.retain_visible()?;
        if w.pieces.is_empty() {
            return Err(invalid("Show a layer before exporting."));
        }
    }
    selection.active = if flags & 16 != 0 {
        Some("combined".into())
    } else {
        w.pieces.iter().find(|p| p.visible).map(|p| p.id.clone())
    };
    if flags & 32 != 0 {
        selection.wearers = publish::peers(&w).into_iter().map(|p| p.hash).collect();
        if selection.wearers.is_empty() {
            return Err(invalid("No other characters from this import."));
        }
    } else if flags & 4 != 0 {
        selection.sizes = values.iter().map(PathBuf::from).collect();
    } else {
        selection.second = values.first().and_then(|v| v.to_str()).map(str::to_owned);
    }
    let result = publish::build(
        &w,
        folder,
        &selection,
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
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
            assert_eq!(*fit.as_ref().unwrap().points, expected);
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
        let base = current
            .lock()
            .unwrap()
            .registered
            .as_ref()
            .unwrap()
            .points
            .clone();
        run(old + 2., 2.)?;
        run(old + 2., 4.)?;
        let drag = current
            .lock()
            .unwrap()
            .fitted
            .as_ref()
            .unwrap()
            .points
            .clone();
        run(old + 2., 4.)?;
        {
            let ws = current.lock().unwrap();
            assert!(Arc::ptr_eq(&base, &ws.registered.as_ref().unwrap().points));
            assert!(Arc::ptr_eq(&drag, &ws.fitted.as_ref().unwrap().points));
            assert!(ws.fitted.as_ref().unwrap().basis.is_none());
        }
        run(old + 1., 0.)?;
        assert!(!Arc::ptr_eq(&accepted(), &initial));
        let mut stale = request(old + 1., 0.);
        stale.revision += 1;
        assert!(stale.run(&current, &stop).is_err());
        let cancelled = AtomicBool::new(true);
        let mut invalid_gap = request(31., 0.);
        invalid_gap.revision += 1;
        assert_eq!(
            invalid_gap.run(&current, &cancelled).err().as_deref(),
            Some("Garment changed during placement.")
        );
        assert_eq!(
            request(31., 0.).run(&current, &cancelled).err().as_deref(),
            Some("Choose a clearance between 1 and 30 mm.")
        );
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
    fn history_rejects_an_unrenderable_destination_without_moving_either_stack() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        for redo in [false, true] {
            let mut ws = Workspace::default();
            ws.wardrobe.add(Scene::import(&path, None)?)?;
            ws.wardrobe.dirty = false;
            let piece = &mut ws.wardrobe.pieces[0];
            let id = piece.id.clone();
            let before = piece.scene.garment_points.clone();
            let g = piece.scene.edit.as_mut().unwrap();
            Arc::get_mut(&mut g.draft).unwrap().parts[0].faces.end = usize::MAX;
            let h = &mut g.history;
            let valid = h.current.clone();
            let mut broken = valid.clone();
            broken.parts[0].scale = 2.;
            if !redo {
                h.current = broken.clone();
            }
            h.begin();
            h.current = if redo { broken.clone() } else { valid.clone() };
            h.commit();
            if redo {
                h.undo();
            }
            let revision = h.revision;
            let err = ws
                .apply(
                    Action::History { id, redo },
                    &AtomicBool::new(false),
                    &TaskProgress::default(),
                )
                .unwrap_err();
            assert_eq!(err.code, "AD_FIT");
            let piece = &ws.wardrobe.pieces[0];
            let h = &piece.edit().history;
            assert_eq!(h.revision, revision);
            assert_eq!(h.current, valid);
            assert_eq!(h.destination(redo), Some(&broken));
            assert!(!h.can_step(!redo));
            assert!(!ws.wardrobe.dirty);
            assert_eq!(piece.scene.garment_points, before);
        }
        Ok(())
    }

    #[test]
    fn failed_placement_does_not_publish_a_revision_or_clear_the_previous_frame() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.obj");
        let mut ws = Workspace::default();
        ws.wardrobe.add(Scene::import(&path, None)?)?;
        ws.wardrobe.dirty = false;
        let piece = &mut ws.wardrobe.pieces[0];
        let id = piece.id.clone();
        let before = piece.scene.garment_points.clone();
        let g = piece.scene.edit.as_mut().unwrap();
        // Loading also renders the garment. Introduce the invalid row only
        // after that frame has been accepted, then try a replacement.
        Arc::get_mut(&mut g.draft).unwrap().parts[0].faces.end = usize::MAX;
        g.history.current.parts[0].scale = 2.;
        let prior = g.history.current.clone();
        let revision = g.history.revision;
        let action = Action::Place {
            id,
            placement: Placement {
                scale: 1.5,
                ..Default::default()
            },
            reset: false,
        };
        let err = ws
            .apply(action, &AtomicBool::new(false), &TaskProgress::default())
            .unwrap_err();
        assert_eq!(err.code, "AD_FIT");
        let piece = &ws.wardrobe.pieces[0];
        let h = &piece.edit().history;
        assert!(!h.preview() && !h.can_step(false) && !ws.wardrobe.dirty);
        assert_eq!(h.revision, revision);
        assert_eq!(h.current, prior);
        assert_eq!(piece.scene.garment_points, before);
        Ok(())
    }

    #[test]
    fn separation_tracks_pending_placement_before_revision_changes() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/import/panel.glb");
        let mut piece = wardrobe::Piece::new(Scene::import(&path, None)?)?;
        let mut cache = Surfaces::new();
        assert_eq!(layer_surface(&mut cache, &piece).separable, 1);
        let history = &mut piece.scene.edit.as_mut().unwrap().history;
        let revision = history.revision;
        history.begin();
        history.current.placement.translation_mm[0] = 2.;
        assert_eq!(layer_surface(&mut cache, &piece).separable, 0);
        piece.scene.edit.as_mut().unwrap().history.cancel();
        assert_eq!(piece.edit().history.revision, revision);
        assert_eq!(layer_surface(&mut cache, &piece).separable, 1);
        Ok(())
    }

    #[test]
    fn surface_summaries_follow_the_piece_and_expire_on_error_and_edit() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let body = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut ws = Workspace {
            metadata: Some(Value::Null),
            ..Default::default()
        };
        for painted in [1, 2] {
            let mut scene = Scene::import(&root.join("vest.obj"), Some(body.clone()))?;
            author::batch(
                &mut scene,
                author::Operation::Transfer {
                    distance_mm: 20.,
                    pin: vec![],
                },
            )?;
            let mut movement = vec![0; scene.garment_points.len()];
            movement[..painted].fill(255);
            scene.edit.as_mut().unwrap().history.current.movement = movement.into();
            ws.wardrobe.add(scene)?;
        }
        let left = ws.wardrobe.pieces[0].id.clone();
        let right = ws.wardrobe.pieces[1].id.clone();
        let run = |ws: &mut Workspace, action| {
            ws.apply(action, &AtomicBool::new(false), &TaskProgress::default())
        };
        let show = || Action::Show {
            id: left.clone(),
            visible: true,
        };
        let state = run(&mut ws, show())?;
        assert_eq!(state["pieces"][0]["movement"], 1);
        assert_eq!(state["pieces"][1]["movement"], 2);
        let state = run(
            &mut ws,
            Action::MoveLayer {
                id: left.clone(),
                down: true,
            },
        )?;
        assert_eq!(state["pieces"][0]["id"], right);
        assert_eq!(state["pieces"][0]["movement"], 2);
        assert_eq!(state["pieces"][1]["movement"], 1);
        assert_eq!(ws.surfaces.len(), 2);

        let error = run(
            &mut ws,
            Action::Rename {
                id: left.clone(),
                name: " ".into(),
            },
        )
        .unwrap_err();
        assert_eq!(error.detail, "Choose a short, non-empty name.");
        assert!(ws.surfaces.is_empty());
        assert_eq!(run(&mut ws, show())?["pieces"][1]["movement"], 1);
        let state = run(
            &mut ws,
            Action::Fabric {
                id: left.clone(),
                automatic: false,
            },
        )?;
        assert_eq!(state["pieces"][1]["movement"], 0);
        let state = run(
            &mut ws,
            Action::History {
                id: left.clone(),
                redo: false,
            },
        )?;
        assert_eq!(state["pieces"][1]["movement"], 1);
        assert_eq!(
            ws.surfaces[&left].0,
            ws.wardrobe.get(&left)?.edit().history.revision
        );

        // A body or wardrobe replacement must never use the previous
        // geometry, even when the new document starts at the same revision.
        let switch = Action::Switch {
            hash: String::new(),
        };
        assert!(!switch.plan(&ws, &mut Vec::new())?.1);
        let temp = tempfile::tempdir()?;
        let (file, _) = ws
            .wardrobe
            .write_snapshot(Some(&temp.path().join("wardrobe")), &AtomicBool::new(false))?;
        let open = Action::Open { path: file };
        assert!(!open.plan(&ws, &mut Vec::new())?.1);
        let state = run(&mut ws, open)?;
        assert_eq!(state["pieces"][0]["movement"], 2);
        assert_eq!(state["pieces"][1]["movement"], 1);
        assert_eq!(ws.surfaces.len(), 2);
        assert!(!ws.surfaces.contains_key(&left));
        let profile = temp.path().join("profile.json");
        let mut data = ad_interchange::read_metadata(&root.join("profile.json"))?;
        data["profile_id"] = json!("2".repeat(32));
        std::fs::write(&profile, data.to_string())?;
        std::fs::copy(root.join("body.admesh"), temp.path().join("body.admesh"))?;
        let next = ad_interchange::load_profile(&profile)?;
        assert_ne!(next.hash, body.hash);
        let id = ws.wardrobe.pieces[0].id.clone();
        let before = ws.surfaces[&id].0;
        ws.wardrobe
            .switch(next, "Other body".into(), &AtomicBool::new(false))?;
        let state = run(
            &mut ws,
            Action::Show {
                id: id.clone(),
                visible: true,
            },
        )?;
        assert_ne!(ws.surfaces[&id].0, before);
        assert_eq!(state["pieces"][0]["revision"], ws.surfaces[&id].0.0);
        let state = run(&mut ws, Action::Open { path: profile })?;
        assert!(state["pieces"].as_array().unwrap().is_empty());
        assert!(ws.surfaces.is_empty());
        Ok(())
    }

    fn with_both_previews() -> Result<Workspace> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let body = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut scene = Scene::import(&root.join("vest.obj"), Some(body))?;
        author::batch(&mut scene, author::Operation::Fit)?;
        let mut workspace = Workspace {
            metadata: Some(Value::Null),
            ..Default::default()
        };
        workspace.wardrobe.add(scene)?;
        let piece = &workspace.wardrobe.pieces[0];
        let id = piece.id.clone();
        let revision = piece.edit().history.revision.0;
        let ease = piece.edit().history.current.gap_mm + 1.;
        let stop = AtomicBool::new(false);
        let current = Mutex::new(workspace);
        for y in [0., 2., 2.] {
            FitPreview {
                id: id.clone(),
                revision,
                hem: None,
                pattern: None,
                ease: Some(ease),
                placement: Placement {
                    translation_mm: [0., y, 0.],
                    ..Default::default()
                },
            }
            .run(&current, &stop)
            .map_err(invalid)?;
        }
        Ok(current.into_inner().unwrap())
    }

    #[test]
    fn preview_rechecks_the_exact_slot_and_cancellation_after_encoding() -> Result<()> {
        for origin in [true, false] {
            let ws = with_both_previews()?;
            let piece = &ws.wardrobe.pieces[0];
            let cached = if origin { &ws.registered } else { &ws.fitted }
                .as_ref()
                .unwrap();
            let id = piece.id.clone();
            let revision = piece.edit().history.revision.0;
            let placement = cached.placement;
            let ease = cached.gap * 1000.;
            let current = Mutex::new(ws);
            let stop = AtomicBool::new(false);
            for replace in [true, false] {
                let request = FitPreview {
                    id: id.clone(),
                    revision,
                    hem: None,
                    pattern: None,
                    ease: Some(ease),
                    placement,
                };
                let result = request.render(&current, &stop, |points| {
                    let mut ws = current
                        .try_lock()
                        .expect("encoding must release the workspace");
                    let slot = if origin {
                        &mut ws.registered
                    } else {
                        &mut ws.fitted
                    };
                    let cached = slot.as_mut().unwrap();
                    assert!(std::ptr::eq(points, cached.points.as_slice()));
                    if replace {
                        cached.points = Arc::new(points.to_vec());
                    } else {
                        stop.store(true, Ordering::Relaxed);
                    }
                    Ok(())
                });
                assert_eq!(result.unwrap_err(), "Garment changed during placement.");
                assert_eq!(
                    current.lock().unwrap().wardrobe.pieces[0]
                        .edit()
                        .history
                        .revision
                        .0,
                    revision
                );
            }
        }
        Ok(())
    }

    #[test]
    fn clearance_rejection_retains_previews_but_a_stale_binding_consumes_them() -> Result<()> {
        let mut ws = with_both_previews()?;
        let piece = &ws.wardrobe.pieces[0];
        let id = piece.id.clone();
        let revision = piece.edit().history.revision.0;
        let base = Arc::downgrade(&ws.registered.as_ref().unwrap().points);
        let placed = Arc::downgrade(&ws.fitted.as_ref().unwrap().points);
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let apply = |ws: &mut Workspace, mm: f64| {
            ws.apply(
                Action::Tailor {
                    auto_range: false,
                    placement_only: false,
                    id: id.clone(),
                    revision: revision + 1,
                    placement: Placement::default(),
                    dress: false,
                    hem: None,
                    pattern: None,
                    ease: Some(mm),
                    distance: 45.,
                },
                &stop,
                &task,
            )
            .unwrap_err()
        };
        let invalid = apply(&mut ws, 31.);
        assert_eq!(invalid.code, "AD_FIT");
        assert_eq!(invalid.detail, "Choose a clearance between 1 and 30 mm.");
        assert!(base.upgrade().is_some() && placed.upgrade().is_some());
        let stale = apply(&mut ws, 3.);
        assert_eq!(
            *task.stage.lock().unwrap(),
            "Fitting fabric and binding to the skeleton"
        );
        let mut matched = with_both_previews()?;
        matched.wardrobe.pieces[0].id = id.clone();
        let gap = matched.registered.as_ref().unwrap().gap;
        let rejected = apply(&mut matched, gap * 1000.);
        assert_eq!(rejected.detail, stale.detail);
        assert!(matched.fitted.is_none() && matched.registered.is_none());
        assert_eq!(
            *task.stage.lock().unwrap(),
            "Checking the fit and binding to the skeleton"
        );
        assert_eq!(stale.code, "AD_FIT");
        assert_eq!(
            stale.detail,
            "The placement is invalid or has changed. Reopen placement."
        );
        assert!(base.upgrade().is_none() && placed.upgrade().is_none());
        assert_eq!(ws.wardrobe.pieces[0].edit().history.revision.0, revision);
        Ok(())
    }

    #[test]
    fn removal_releases_both_previews_even_if_the_source_is_still_open() -> Result<()> {
        let mut ws = with_both_previews()?;
        let piece = &ws.wardrobe.pieces[0];
        let id = piece.id.clone();
        let draft = piece.edit().draft.clone();
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let base = Arc::downgrade(&ws.registered.as_ref().unwrap().points);
        let placed = Arc::downgrade(&ws.fitted.as_ref().unwrap().points);
        ws.apply(
            Action::Show {
                id: id.clone(),
                visible: false,
            },
            &stop,
            &task,
        )?;
        assert!(base.upgrade().is_some() && placed.upgrade().is_some());
        ws.apply(Action::Remove { id }, &stop, &task)?;
        assert!(base.upgrade().is_none() && placed.upgrade().is_none());
        assert_eq!(Arc::strong_count(&draft), 1);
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
                        let (copy, _) = openings::extract(
                            original,
                            original.edit().history.revision.0,
                            &choice,
                            &stop,
                        )?;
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
                write("points.bin", encode_points(&source.mesh.positions)?)?;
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
                        encode_points(&cut.register(&profile, &source.mesh, &stop)?)?,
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
                write("fit.bin", encode_points(&actual.positions)?)?;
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
                        write("open.bin", encode_points(&opened.positions)?)?;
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
                            points: Arc::new(actual.positions.clone()),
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
                        write("open.bin", encode_points(&opened.positions)?)?;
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
                encode_points(&mesh.positions)?,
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
            std::fs::write(output.join(format!("{name}-reg.bin")), encode_points(&raw)?)?;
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
            std::fs::write(path.join("draft.bin"), encode_points(&preview)?)?;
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
                points: Arc::new(preview.clone()),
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
            ("draft.bin", encode_points(&points)?),
            ("long.bin", encode_points(&longer)?),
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
        std::fs::write(output.join("adjusted.bin"), encode_points(&preview)?)?;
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
            points: Arc::new(preview.clone()),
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
