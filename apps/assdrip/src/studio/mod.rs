mod creator;
pub(crate) mod dress;
mod fbx;
mod library;
mod live;
mod look;
mod outfits;
mod preview;
mod publish;
mod reconnect;
mod reference;
mod share;
mod stream;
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
#[derive(Default)]
struct Workspace {
    wardrobe: Wardrobe,
    initial: Option<PathBuf>,
    initial_clip: Option<String>,
    scan: Option<(PathBuf, captures::List)>,
    project: Option<PathBuf>,
    index: Option<(PathBuf, unreal::Inventory)>,
    other: Option<(PathBuf, unreal::Inventory)>,
    engine: Option<PathBuf>,
    exported: Option<PathBuf>,
}
#[derive(Default, Clone)]
struct Studio {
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
#[serde(tag = "type", rename_all = "camelCase")]
enum Action {
    Start,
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
    },
    New {
        hash: String,
        name: String,
    },
    Switch {
        hash: String,
        distance: f64,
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
    Brush {
        id: String,
        stroke: crate::brushes::StudioStroke,
    },
    Fabric {
        id: String,
        automatic: bool,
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
    TransferMissing {
        distance: f64,
    },
    Save {
        folder: Option<PathBuf>,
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
        task.begin("");
        let progress = &task.count;
        let w = &mut self.wardrobe;
        let library = catalog::library()?;
        let mut result = Value::Null;
        let mut starter = Value::Null;
        let mut message = String::new();
        match action {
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
                        85.,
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
                        w.switch(
                            catalog::reopen(library, card)?,
                            card.name.clone(),
                            60.,
                            stop,
                        )?;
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
            Add { path } => {
                let scene = if Scene::is_garment(&path) {
                    Scene::import(&path, w.profile.clone())?
                } else {
                    Scene::open(&path)?
                };
                w.add(scene)?;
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
            Switch { hash, distance } => {
                let (library, card) = library::lookup(&hash)?;
                if !(1.0..=300.0).contains(&distance) {
                    return Err(invalid("Choose a transfer range from 1 to 300 mm."));
                }
                let label =
                    ad_interchange::read_metadata(&library.join(&card.hash).join("studio.json"))
                        .ok()
                        .and_then(|m| m["label"].as_str().map(str::to_owned));
                w.switch(
                    catalog::reopen(&library, &card)?,
                    label.unwrap_or(card.name),
                    distance,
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
                    "dress" | "dressPlaced" => Operation::Dress {
                        align: mode == "dress",
                    },
                    "transfer" => Operation::Transfer {
                        distance_mm: distance,
                        pin: vec![],
                    },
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
                message = author::apply(&mut w.get_mut(&id)?.scene, op, stop)?;
                w.dirty = true;
            }
            TransferMissing { distance } => {
                message = author::transfer_missing(
                    w.pieces.iter_mut().map(|p| (p.name.as_str(), &mut p.scene)),
                    distance,
                    stop,
                    progress,
                )?;
                w.dirty = true;
            }
            Scan { id } => result = scan::studio_report(&w.get(&id)?.scene, stop, progress)?,
            Save { folder } => {
                let file = w.save(folder.as_deref(), stop)?;
                message = format!("Wardrobe saved in {}", file.display());
            }
            Inspect { path } => result = inspect_project(&path, self, stop)?,
            Index { installation } => {
                let path = self
                    .project
                    .as_ref()
                    .ok_or_else(|| invalid("Choose a project."))?;
                let index = unreal::scan(path, &installation, stop, |n| {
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
                let mut other = unreal::scan(&path, engine, stop, |n| {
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
            Exchange { folder } => {
                result = fbx::write(w, &folder, stop, progress)?;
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
                result = publish::build(w, &folder, &selection, stop, progress)?;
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
                let request = export::stage_test(
                    piece
                        .scene
                        .snapshot()
                        .ok_or_else(|| invalid("Complete edits first."))?,
                    &piece.edit().draft,
                    &path,
                    &slug,
                    &[],
                )?;
                message = format!(
                    "Ready in Unreal Editor. Choose Tools > AssDrip > Build pending test job.\n{}",
                    request.display()
                );
            }
            Report { path } => message = export::read_report(&path)?,
        }
        let w = &self.wardrobe;
        let mut pieces = vec![];
        for p in &w.pieces {
            let g = p.edit();
            let m = p.scene.garment().unwrap();
            let materials:Vec<_>=g.draft.materials.iter().map(|m|json!({"color":m.color,"base":m.base,"normal":m.normal,"orm":m.orm,"roughness":m.roughness,"metallic":m.metallic,"name":m.name})).collect();
            pieces.push(json!({"id":p.id,"name":p.name,"visible":p.visible,"revision":g.history.revision.0,"weighted":m.skin.bones>0,
                "dress":g.history.current.solved.is_none() && dress::flared(&p.scene.garment_points),
                "movement":g.history.current.movement.iter().filter(|&&b|b!=0).count(),
                "fit":g.history.current.solved.is_some(),"faces":m.faces.len(),"placement":g.history.current.placement,
                "materials":materials,"warnings":g.draft.warnings,"frozen":g.history.current.frozen.len()}));
        }
        let clips = if let Some(p) = &w.profile {
            motion::list(&library::for_profile(p)?, p)?
                .into_iter()
                .map(|x| json!({"name":x.name,"path":x.path}))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let cards=library::cards()?.into_iter().map(|(library,card)|{
            let meta=ad_interchange::read_metadata(&library.join(&card.hash).join("studio.json")).ok();
            json!({"hash":card.hash,"name":meta.as_ref().and_then(|m|m["label"].as_str()).unwrap_or(&card.name),"origin":card.origin,"height_cm":card.height_cm,"engine":card.engine,"studio":meta.is_some(),"reference":card.project.starts_with("reference-")})
        }).collect::<Vec<_>>();
        let profile=w.profile.as_ref().map(|p|json!({"hash":p.hash,"bones":p.rig.0.len(),"boneNames":p.rig.0.iter().map(|b|&b.name).collect::<Vec<_>>(),"faces":p.body.faces.len(),"name":wardrobe::profile_name(p),"canConnect":reconnect::source_asset(p).is_some(),"skin":w.preview.is_some()||creator::skin_dir(p).is_some(),"project":creator::linked(p).map(|p|p.0)}));
        let clip=w.clip.as_ref().map(|c|json!({"identity":ad_interchange::sha256(&c.original.json),"name":c.id.0,"frames":c.samples.frames(),"fps":c.samples.rate_num as f64/c.samples.rate_den as f64}));
        Ok(
            json!({"name":w.name,"profile":profile,"pieces":pieces,"outfits":w.outfits,"clip":clip,"cards":cards,"clips":clips,"peers":publish::peers(w),
            "previewKey":w.preview.as_ref().map(|v|&v.key),"saved":w.file,"dirty":w.dirty,"message":message,"result":result,"starter":starter}),
        )
    }
}

#[tauri::command]
async fn dispatch(
    state: tauri::State<'_, Studio>,
    action: Action,
) -> std::result::Result<Value, String> {
    let state = state.inner().clone();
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
pub fn run(initial: Option<PathBuf>, initial_clip: Option<String>) {
    let state = Studio::default();
    state.current.lock().unwrap().initial = initial;
    state.current.lock().unwrap().initial_clip = initial_clip;
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            dispatch,
            pick,
            scene_data,
            stop_task,
            progress,
            live::preview_preset,
            live::close_preview
        ])
        .run(tauri::generate_context!())
        .expect("Could not start the AssDrip workspace");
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
) -> Result<()> {
    let w = Wardrobe::open(file)?;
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
            active: active.map(str::to_owned),
            second: second.map(str::to_owned),
            wearers,
            sizes,
            editable,
        },
        &AtomicBool::new(false),
        &AtomicUsize::new(0),
    )?;
    println!("{result}");
    Ok(())
}
