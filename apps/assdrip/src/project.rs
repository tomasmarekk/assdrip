use super::*;
use ad_project::storage::{DOCUMENT, Directory, Snapshot};
use std::{
    sync::{Arc, mpsc},
    time::Instant,
};

type Completed = Result<(Arc<Directory>, PathBuf)>;

struct Writing {
    rx: Receiver<Completed>,
    revision: u64,
    recovery: bool,
}
pub struct SaveState {
    id: String,
    pub opened: bool,
    folder: Option<Arc<Directory>>,
    backup: Option<Arc<Directory>>,
    saved: Option<u64>,
    backed_up: Option<u64>,
    last_revision: u64,
    first: Instant,
    last: Instant,
    writing: Option<Writing>,
    copy_only: bool,
    failure: Option<u64>,
    status: String,
}
impl SaveState {
    pub fn new(id: String) -> Self {
        let now = Instant::now();
        Self {
            id,
            opened: false,
            folder: None,
            backup: None,
            saved: None,
            backed_up: None,
            last_revision: 0,
            first: now,
            last: now,
            writing: None,
            copy_only: false,
            failure: None,
            status: "New garment".into(),
        }
    }
    pub fn reopen(id: String, path: &Path, revision: u64) -> Result<Self> {
        let mut s = Self::new(id);
        s.opened = true;
        s.last_revision = revision;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if path.file_name().is_some_and(|p| p == DOCUMENT) {
            match Directory::open(dir) {
                Ok(folder) => {
                    s.folder = Some(Arc::new(folder));
                    s.saved = Some(revision);
                    s.status = format!("Saved revision {revision}");
                }
                Err(e) => {
                    s.copy_only = true;
                    s.status = format!("Opened as a copy. {e}");
                }
            }
        } else {
            s.copy_only = true;
            s.status = format!("Recovered revision {revision}. Save a new copy.");
        }
        Ok(s)
    }
    fn changed(&self, revision: u64) -> bool {
        self.saved != Some(revision)
    }
    fn poll(&mut self, revision: u64, message: &mut String) -> bool {
        if let Some(task) = &self.writing {
            let result = match task.rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => Err(Error::new("AD_IO", "Writer stopped")),
            };
            let task = self.writing.take().unwrap();
            let rev = task.revision;
            match result {
                Ok((dir, path)) => {
                    if task.recovery {
                        if self.folder.is_none() {
                            self.backup = Some(dir);
                        }
                        self.backed_up = Some(rev);
                        self.status = format!("Recovery saved  ·  Rev {rev}");
                    } else {
                        self.folder = Some(dir);
                        self.saved = Some(rev);
                        self.copy_only = false;
                        self.status = format!("Saved revision {rev}");
                        *message = format!("Saved {}", path.display());
                    }
                    self.first = Instant::now();
                    self.failure = None;
                }
                Err(e) => {
                    self.status = "Save failed".into();
                    *message = e.to_string();
                    if task.recovery {
                        self.failure = Some(rev);
                    }
                }
            }
        }
        if self.last_revision != revision {
            if self.saved == Some(self.last_revision) || self.backed_up == Some(self.last_revision)
            {
                self.first = Instant::now();
            }
            self.last_revision = revision;
            self.last = Instant::now();
        }
        self.failure != Some(revision)
            && self.changed(revision)
            && self.backed_up != Some(revision)
            && (self.last.elapsed() >= Duration::from_secs(3)
                || self.first.elapsed() >= Duration::from_secs(30))
    }
}
fn recovery_root() -> Result<PathBuf> {
    Ok(catalog::library()?.with_file_name("Recovery"))
}

impl Scene {
    pub fn snapshot(&self) -> Option<Snapshot> {
        let g = self.edit.as_ref()?;
        if g.history.preview() {
            return None;
        }
        Some(Snapshot {
            item_id: g.save.id.clone(),
            revision: g.history.revision,
            main: g.filename.clone(),
            inputs: g.draft.inputs.clone(),
            topology: g.topology.clone(),
            layout: g.history.current.clone(),
            visible: self.garment_visible,
            profile: self.profile.clone(),
            clip: g.linked_clip.clone(),
        })
    }
}
impl Editor {
    pub fn guard_close(&mut self, ui: &Ui) {
        if self.close_allowed {
            return;
        }
        if ui.input(|i| i.viewport().close_requested())
            && (self.unsaved() || self.saving() || self.staging.busy())
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        }
        if !self.closing {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("closing"));
        let r = modal.show(ui.ctx(), |ui| {
            if self.saving() || self.staging.busy() {
                ui.label("Finishing project operation…");
                ui.spinner();
            } else if self.unsaved() {
                ui.heading("Save your garment before closing?");
                ui.label("Unsaved changes will be lost.");
                ui.horizontal(|ui| {
                    if ui.button("Keep editing").clicked() {
                        self.closing = false;
                    }
                    if ui.button("Save").clicked() {
                        self.write_project(ui, false, false);
                        if !self.saving() {
                            self.closing = false;
                        }
                    }
                    if ui.button("Discard and close").clicked() {
                        self.close_allowed = true;
                    }
                });
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
            } else {
                self.close_allowed = true;
            }
        });
        if r.should_close() {
            self.closing = false;
        }
        if self.close_allowed {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn edited(&self) -> Option<&scene::Garment> {
        self.scene.as_ref()?.edit.as_ref()
    }
    pub fn saving(&self) -> bool {
        self.repair.busy() || self.edited().is_some_and(|g| g.save.writing.is_some())
    }
    pub fn unsaved(&self) -> bool {
        self.edited()
            .is_some_and(|g| g.save.changed(g.history.revision.0))
    }
    pub(super) fn write_project(&mut self, ui: &Ui, recovery: bool, copy: bool) {
        let Some(scene) = &mut self.scene else { return };
        let Some(snapshot) = scene.snapshot() else {
            return;
        };
        let Some(g) = &mut scene.edit else { return };
        let state = &mut g.save;
        if state.writing.is_some() || g.history.preview() {
            return;
        }
        let existing = if copy {
            None
        } else if recovery {
            state.folder.clone().or_else(|| state.backup.clone())
        } else {
            state.folder.clone()
        };
        let mut target = None;
        if existing.is_none() && !recovery {
            let Some(parent) = rfd::FileDialog::new()
                .set_title("Choose the parent folder for a new AssDrip project")
                .pick_folder()
            else {
                return;
            };
            target = Some(parent.join(format!(
                "Garment-{}",
                &ad_project::storage::new_item_id()[..8]
            )));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        state.writing = Some(Writing {
            rx,
            revision: snapshot.revision.0,
            recovery,
        });
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let result = (|| -> Completed {
                let folder = if let Some(existing) = existing {
                    existing
                } else {
                    let path = if let Some(p) = target {
                        p
                    } else {
                        let root = recovery_root()?;
                        std::fs::create_dir_all(&root)?;
                        ad_interchange::check_entry(&root)?;
                        root.join(ad_project::storage::new_item_id())
                    };
                    Arc::new(Directory::create(&path)?)
                };
                let file = folder.save(&snapshot, recovery)?;
                Ok((folder, file))
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn project_buttons(&mut self, ui: &mut Ui) {
        if ui
            .button("Open")
            .on_hover_text("Open project, job or profile")
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(
                    "AssDrip, Unreal project or job",
                    &["assdrip", "uproject", "json"],
                )
                .pick_file()
        {
            self.open_async(ui, path);
        }
        let (save, copy) =
            ui.input(|i| (i.modifiers.ctrl && i.key_pressed(Key::S), i.modifiers.shift));
        let can_write = self.edited().is_some()
            && !self.saving()
            && self.loading.is_none()
            && self.staged.is_none();
        if can_write
            && (ui
                .button(if self.unsaved() { "Save *" } else { "Save" })
                .on_hover_text("Ctrl+S")
                .clicked()
                || save)
        {
            self.write_project(ui, false, copy);
        }
        ui.menu_button("Project", |ui| {
            self.staging.project_actions(ui);
            if can_write
                && let Some(scene) = &self.scene
                && !scene.synthetic()
            {
                self.staging.controls(ui, scene, &self.cards);
                ui.separator();
            }
            if let Some(g) = self.edited() {
                ui.label(&g.save.status);
                if let Some(dir) = g.save.folder.as_ref().or(g.save.backup.as_ref()) {
                    ui.weak(dir.path.display().to_string());
                }
            }
            if ui
                .add_enabled(can_write, egui::Button::new("Save a copy    Ctrl+Shift+S"))
                .clicked()
            {
                ui.close();
                self.write_project(ui, false, true);
            }
            if ui.button("Recover project…").clicked() {
                ui.close();
                let mut dialog =
                    rfd::FileDialog::new().add_filter("Recovery document", &["assdrip"]);
                if let Some(dir) = self
                    .edited()
                    .and_then(|g| {
                        g.save
                            .folder
                            .as_ref()
                            .or(g.save.backup.as_ref())
                            .map(|d| d.path.clone())
                    })
                    .or_else(|| recovery_root().ok())
                {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(path) = dialog.pick_file() {
                    self.open_async(ui, path);
                }
            }
        });
    }
    pub fn save_updates(&mut self, ui: &Ui) {
        let Some(g) = self.scene.as_mut().and_then(|s| s.edit.as_mut()) else {
            return;
        };
        let rev = g.history.revision.0;
        let due = g.save.poll(rev, &mut self.message);
        if g.save.changed(rev) && g.save.backed_up != Some(rev) && g.save.failure != Some(rev) {
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
        if due
            && !g.history.preview()
            && self.loading.is_none()
            && self.staged.is_none()
            && self.capture.is_none()
        {
            self.write_project(ui, true, false);
        }
    }
}
