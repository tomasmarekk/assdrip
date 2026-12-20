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
}
#[derive(Default, Clone)]
struct Studio {
    current: Arc<Mutex<Workspace>>,
    stop: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Action {
    Start,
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
    Remove {
        id: String,
    },
    Place {
        id: String,
        placement: Placement,
    },
    History {
        id: String,
        redo: bool,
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
    Save {
        folder: Option<PathBuf>,
    },
    Inspect {
        path: PathBuf,
    },
    Index {
        installation: PathBuf,
    },
    ImportCaptures {
        indices: Vec<usize>,
    },
    CreateProject {
        installation: PathBuf,
        folder: PathBuf,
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
    workspace.scan = captures;
    let installation = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|_| {
            meta.association.starts_with("5.")
                && meta
                    .association
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
        })
        .map(|root| {
            root.join("Epic Games")
                .join(format!("UE_{}", meta.association))
        })
        .filter(|p| unreal::editor(p, &meta).is_ok());
    Ok(
        json!({"project":meta,"file":path,"installation":installation,"captures":list,"notes":notes}),
    )
}

impl Workspace {
    fn apply(
        &mut self,
        action: Action,
        stop: &AtomicBool,
        progress: &AtomicUsize,
    ) -> Result<Value> {
        use Action::*;
        let w = &mut self.wardrobe;
        let library = catalog::library()?;
        let mut result = Value::Null;
        let mut message = String::new();
        match action {
            Start => {
                if let Some(path) = self.initial.take() {
                    if crate::connect::is_project(&path) {
                        return self.apply(Inspect { path }, stop, progress);
                    }
                    let mut loaded = Wardrobe::open(&path)?;
                    if let Some(name) = self.initial_clip.take()
                        && loaded.clip.as_ref().is_none_or(|clip| clip.id.0 != name)
                    {
                        let profile = loaded
                            .profile
                            .as_ref()
                            .ok_or_else(|| invalid("Select a body for the requested clip."))?;
                        let entry = motion::list(&library, profile)?
                            .into_iter()
                            .find(|c| c.name == name)
                            .ok_or_else(|| {
                                invalid(format!("Clip {name} is unavailable for this body."))
                            })?;
                        loaded.attach_clip(Some(Arc::new(load_clip(&entry.path, profile)?)));
                    }
                    *w = loaded;
                } else if w.profile.is_none() && w.pieces.is_empty() {
                    let cards = catalog::list(&library)?;
                    if let Some(card) = cards.iter().find(|c| c.name == "Ada").or(cards.first()) {
                        w.switch(
                            catalog::reopen(&library, card)?,
                            card.name.clone(),
                            60.,
                            stop,
                        )?;
                        w.dirty = false;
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
                let card = catalog::list(&library)?
                    .into_iter()
                    .find(|c| c.hash == hash)
                    .ok_or_else(|| invalid("This preset is no longer available."))?;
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
                let card = catalog::list(&library)?
                    .into_iter()
                    .find(|c| c.hash == hash)
                    .ok_or_else(|| invalid("Reconnect that body preset."))?;
                if !(1.0..=300.0).contains(&distance) {
                    return Err(invalid("Choose a transfer range from 1 to 300 mm."));
                }
                w.switch(catalog::reopen(&library, &card)?, card.name, distance, stop)?;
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
            Remove { id } => {
                w.get(&id)?;
                w.pieces.retain(|p| p.id != id);
                w.dirty = true;
            }
            Rename { id, name } => {
                w.get_mut(&id)?.name = validate_name(&name)?;
                w.dirty = true;
            }
            Place { id, placement } => {
                let scene = &mut w.get_mut(&id)?.scene;
                let g = scene.edit.as_mut().unwrap();
                let mut layout = g.history.current.clone();
                layout.placement = placement;
                if !layout.valid(g.draft.parts.len()) {
                    return Err(invalid("Placement is outside supported limits."));
                }
                if layout.placement != g.history.current.placement {
                    g.history.begin();
                    layout.solved = None;
                    g.history.current = layout;
                    g.history.commit();
                    scene.seek(0)?;
                    w.dirty = true;
                }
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
                    "fit" => Operation::Fit,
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
                result = serde_json::to_value(unreal::scan(path, &installation, stop, |n| {
                    progress.store(n, Ordering::Relaxed)
                })?)
                .map_err(invalid)?;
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
            } => message = bundle::setup(&installation, &folder)?,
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
                "fit":g.history.current.solved.is_some(),"faces":m.faces.len(),"placement":g.history.current.placement,
                "materials":materials,"warnings":g.draft.warnings}));
        }
        let clips = if let Some(p) = &w.profile {
            motion::list(&library, p)?
                .into_iter()
                .map(|x| json!({"name":x.name,"path":x.path}))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let profile=w.profile.as_ref().map(|p|json!({"hash":p.hash,"bones":p.rig.0.len(),"faces":p.body.faces.len(),"name":wardrobe::profile_name(p)}));
        let clip=w.clip.as_ref().map(|c|json!({"identity":ad_interchange::sha256(&c.original.json),"name":c.id.0,"frames":c.samples.frames(),"fps":c.samples.rate_num as f64/c.samples.rate_den as f64}));
        Ok(
            json!({"name":w.name,"profile":profile,"pieces":pieces,"clip":clip,"cards":catalog::list(&library)?,"clips":clips,
            "saved":w.file,"dirty":w.dirty,"message":message,"result":result}),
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
        state.progress.store(0, Ordering::Relaxed);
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
fn progress(state: tauri::State<'_, Studio>) -> usize {
    state.progress.load(Ordering::Relaxed)
}
fn payload(w: &Wardrobe, id: &str, image: Option<usize>) -> Result<Vec<u8>> {
    if id == "body" || id == "animation" {
        let p = w
            .profile
            .as_ref()
            .ok_or_else(|| invalid("No body selected."))?;
        return if id == "body" {
            stream::surface(&p.body, &p.body.positions)
        } else {
            stream::palette(
                &w.clip.as_ref().ok_or_else(|| invalid("No clip."))?.samples,
                &p.rig,
            )
        };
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
    stream::surface(piece.scene.garment().unwrap(), &piece.scene.garment_points)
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
            dispatch, pick, scene_data, stop_task, progress
        ])
        .run(tauri::generate_context!())
        .expect("Could not start the AssDrip workspace");
}
